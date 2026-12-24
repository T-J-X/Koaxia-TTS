"""Tests for R3 hardware detection, Hugging Face TTS search/compatibility, and cancelable downloads."""

from __future__ import annotations

import http.client
import json
import subprocess
import sys
import threading
import time
from pathlib import Path

from kafkatts import hardware, models
from kafkatts.models import (
    CATALOG,
    classify_runtime_support,
    evaluate_hf_compat,
    search_hf_models,
    validate_hf_repo,
)
from fake_hf import FakeHF
from supervisors import make_voice


def test_hardware_does_not_import_torch():
    server_dir = Path(__file__).resolve().parents[1]
    code = (
        "import sys; sys.modules['torch'] = None; "
        "from kafkatts import hardware; "
        "assert 'torch' not in sys.modules or sys.modules['torch'] is None; "
        "print('ok')"
    )
    proc = subprocess.run([sys.executable, "-c", code], cwd=server_dir, capture_output=True, text=True)
    assert proc.returncode == 0 and proc.stdout.strip() == "ok", proc.stderr


def test_hardware_detection_nvidia_smi_and_wmi_fallback(monkeypatch, tmp_path):
    class FakeProc:
        def __init__(self, returncode, stdout):
            self.returncode = returncode
            self.stdout = stdout

    def fake_run(cmd, **kwargs):
        if cmd[0] == "nvidia-smi":
            return FakeProc(0, "NVIDIA GeForce RTX 4080, 16384, 12288, 560.94\n")
        raise AssertionError(f"unexpected subprocess {cmd}")

    monkeypatch.setattr(hardware.subprocess, "run", fake_run)
    hw = hardware.detect_hardware(tmp_path / "missing_subdir" / "models")
    assert hw["gpu"]["name"] == "NVIDIA GeForce RTX 4080"
    assert hw["gpu"]["vram_total_gb"] == 16.0
    assert hw["gpu"]["vram_free_gb"] == 12.0
    assert hw["gpu"]["cuda_available"] is True
    assert hw["gpu"]["driver"] == "560.94"
    assert hw["gpu"]["count"] == 1
    assert hw["cpu"]["logical_threads"] >= 1
    assert hw["ram"]["total_gb"] > 0
    assert hw["disk_free_gb"] > 0

    # Fallback when nvidia-smi is absent
    def fake_run_wmi(cmd, **kwargs):
        if cmd[0] == "nvidia-smi":
            raise FileNotFoundError("no nvidia-smi")
        return FakeProc(0, json.dumps({"Name": "AMD Radeon RX 7900", "AdapterRAM": 4293918720, "DriverVersion": "31.0"}))

    monkeypatch.setattr(hardware.subprocess, "run", fake_run_wmi)
    monkeypatch.setattr(hardware.sys, "platform", "win32")
    hw_wmi = hardware.detect_hardware(tmp_path)
    assert hw_wmi["gpu"]["name"] == "AMD Radeon RX 7900"
    assert hw_wmi["gpu"]["cuda_available"] is False
    assert hw_wmi["gpu"]["vram_total_gb"] > 3.9


def test_hf_compat_classification_and_unknown_size_guard():
    hw_16gb = {
        "gpu": {"name": "RTX 4080", "vram_total_gb": 16.0, "vram_free_gb": 12.0, "cuda_available": True},
        "ram": {"total_gb": 32.0, "available_gb": 24.0},
    }
    hw_cpu = {
        "gpu": {"name": "Integrated", "vram_total_gb": 0.0, "vram_free_gb": 0.0, "cuda_available": False},
        "ram": {"total_gb": 32.0, "available_gb": 16.0},
    }

    # Missing file sizes and safetensors.total -> SIZE UNKNOWN (never false-positive FITS VRAM)
    unknown = evaluate_hf_compat({"id": "org/mystery-tts", "siblings": [{"rfilename": "model.safetensors"}]}, hw_16gb)
    assert unknown["weights_gb"] is None
    assert unknown["est_vram_gb"] is None
    assert unknown["compat_level"] == "unknown"
    assert unknown["compat_label"] == "SIZE UNKNOWN"

    # safetensors.total fallback (2B params -> ~3.73 GB BF16 -> ~5.06 GB VRAM -> fits 16 GB)
    st_fit = evaluate_hf_compat({"id": "org/qwen-2b", "safetensors": {"total": 2_000_000_000}}, hw_16gb)
    assert st_fit["weights_gb"] is not None
    assert st_fit["compat_level"] == "fits"

    # Tight with WoW (10 GB weights -> ~12.9 GB VRAM on 16 GB GPU -> >72% <=95%)
    tight = evaluate_hf_compat(
        {"id": "org/big-tts", "siblings": [{"rfilename": "model.safetensors", "size": 10 * 1024 ** 3}]},
        hw_16gb,
    )
    assert tight["compat_level"] == "tight"

    # CPU-only when no CUDA (0.3 GB ONNX / lightweight model -> 0-VRAM CPU)
    cpu_light = evaluate_hf_compat(
        {"id": "rhasspy/piper-en", "tags": ["onnx"], "siblings": [{"rfilename": "voice.onnx", "size": int(0.08 * 1024 ** 3)}]},
        hw_cpu,
    )
    assert cpu_light["compat_level"] == "cpu_only"
    assert cpu_light["lightweight"] is True and cpu_light["zero_vram"] is True
    assert "0-vram" in cpu_light["compat_reason"].lower()

    # Heavier non-lightweight model on CPU -> cpu_only
    cpu_fit = evaluate_hf_compat(
        {"id": "org/small-tts", "siblings": [{"rfilename": "model.pt", "size": 1 * 1024 ** 3}]},
        hw_cpu,
    )
    assert cpu_fit["compat_level"] == "cpu_only"
    assert cpu_fit["lightweight"] is False and cpu_fit["zero_vram"] is False

    # Lightweight 0.3 GB Kokoro/ONNX on 16 GB GPU -> distinguishes 0-VRAM vs CUDA context + weights + KV cache
    gpu_light = evaluate_hf_compat(
        {"id": "hexgrad/Kokoro-82M", "siblings": [{"rfilename": "kokoro.onnx", "size": int(0.3 * 1024 ** 3)}]},
        hw_16gb,
    )
    assert gpu_light["compat_level"] == "fits"
    assert gpu_light["lightweight"] is True and gpu_light["zero_vram"] is True
    assert "0-vram" in gpu_light["compat_label"].lower()
    assert "cuda context" in gpu_light["compat_reason"].lower()

    # Too large (exceeds both VRAM and RAM)
    huge = evaluate_hf_compat(
        {"id": "org/huge-tts", "siblings": [{"rfilename": "model.safetensors", "size": 40 * 1024 ** 3}]},
        hw_16gb,
    )
    assert huge["compat_level"] == "too_large"

    # Gated -> GATED / too_large
    gated = evaluate_hf_compat(
        {"id": "org/gated-tts", "gated": "manual", "siblings": [{"rfilename": "model.safetensors", "size": 1024 ** 3}]},
        hw_16gb,
    )
    assert gated["compat_level"] == "too_large" and gated["compat_label"] == "GATED"


def test_runtime_support_classification():
    assert classify_runtime_support("YatharthS/LuxTTS")[0] == "native_luxtts"
    assert classify_runtime_support("Qwen/Qwen3-TTS-12Hz-1.7B-Base", tags=["qwen3_tts"])[0] == "native_qwen"
    assert classify_runtime_support("Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice", tags=["qwen3_tts"])[0] == "external_only"
    assert classify_runtime_support("hexgrad/Kokoro-82M", tags=["kokoro"])[0] == "external_only"


def test_hf_search_endpoint_and_offline_502(supervisors, supervisor_kind, tmp_path):
    hw_16gb = {
        "gpu": {"name": "RTX 4080", "vram_total_gb": 16.0, "vram_free_gb": 12.0, "cuda_available": True, "driver": "560", "count": 1},
        "cpu": {"name": "Ryzen 7", "physical_cores": 8, "logical_threads": 16},
        "ram": {"total_gb": 32.0, "available_gb": 24.0},
        "disk_free_gb": 120.0,
    }

    sample_hf = [
        {
            "id": "Qwen/Qwen3-TTS-12Hz-0.6B-Base",
            "author": "Qwen",
            "downloads": 50000,
            "likes": 400,
            "tags": ["text-to-speech", "qwen3_tts"],
            "gated": False,
            "siblings": [{"rfilename": "model.safetensors", "size": int(1.4 * 1024 ** 3)}],
        },
        {
            "id": "hexgrad/Kokoro-82M",
            "author": "hexgrad",
            "downloads": 90000,
            "likes": 900,
            "tags": ["text-to-speech"],
            "gated": False,
            "siblings": [{"rfilename": "kokoro.pth", "size": int(0.3 * 1024 ** 3)}],
        },
    ]
    hf = FakeHF(lambda path: (200, json.dumps(sample_hf).encode("utf-8")))
    sup = supervisors(models=True, hardware=hw_16gb, hf_endpoint=hf.endpoint, fake_worker="pass", start_worker=False,
                      voice=make_voice(tmp_path / "a-voice"))
    port = sup.port

    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    conn.request("GET", "/hardware")
    r_hw = conn.getresponse()
    assert r_hw.status == 200
    assert json.loads(r_hw.read().decode())["gpu"]["name"] == "RTX 4080"
    conn.close()

    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    conn.request("GET", "/models")
    r_mod = conn.getresponse()
    assert r_mod.status == 200
    d_mod = json.loads(r_mod.read().decode())
    # The one difference between the two lists: the Python server could not start a voice the exe speaks itself.
    own = ["sovits-v2pro"] if supervisor_kind == "rust" else []
    assert [m["id"] for m in d_mod["models"]] == [m.id for m in CATALOG] + own
    assert d_mod["hardware"]["gpu"]["vram_total_gb"] == 16.0
    conn.close()

    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    conn.request("GET", "/hf/search?q=qwen&limit=10")
    r_s = conn.getresponse()
    assert r_s.status == 200
    d_s = json.loads(r_s.read().decode())
    conn.close()
    assert d_s["ok"] is True and d_s["query"] == "qwen"
    assert len(d_s["results"]) == 2
    assert d_s["results"][0]["runtime_support"] == "native_qwen"
    assert d_s["results"][0]["compat_level"] == "fits"
    assert d_s["results"][1]["runtime_support"] == "external_only"
    assert "pipeline_tag=text-to-speech" in hf.urls[0] and "full=true" in hf.urls[0]

    # Offline -> 502 JSON without crashing
    hf.close()
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    conn.request("GET", "/hf/search?q=qwen")
    r_off = conn.getresponse()
    assert r_off.status == 502
    d_off = json.loads(r_off.read().decode())
    conn.close()
    assert d_off["ok"] is False and d_off["results"] == []


def _post(port, path, body):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    try:
        conn.request("POST", path, body=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
        r = conn.getresponse()
        return r.status, json.loads(r.read().decode())
    finally:
        conn.close()


def _hf_status(port):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        conn.request("GET", "/hf/status")
        return json.loads(conn.getresponse().read().decode())
    finally:
        conn.close()


def _wait_download_done(port, seconds=5.0):
    deadline = time.monotonic() + seconds
    while _hf_status(port)["downloading"] and time.monotonic() < deadline:
        time.sleep(0.05)
    return _hf_status(port)


def test_hf_download_security_locking_progress_and_cancel(supervisors):
    hf = FakeHF(lambda path: (404, b"{}"))
    common = dict(models=True, hf_endpoint=hf.endpoint, fake_worker="pass", start_worker=False)

    # 3. Insufficient disk space -> 400 (a supervisor that sees 1 GB free)
    small = supervisors(disk_free=1024 ** 3, **common)
    hf.app = lambda path: (200, json.dumps({"siblings": [{"rfilename": "model.safetensors", "size": 500 * 1024 ** 3}]}).encode())
    status, payload = _post(small.port, "/hf/download", {"repo": "owner/too-big"})
    assert status == 400 and "disk space" in payload["error"].lower()

    # The rest with plenty of room
    sup = supervisors(disk_free=500 * 1024 ** 3, **common)
    port = sup.port
    models_dir = sup.state_dir / "models"

    # 1. Invalid repo & path traversal checks
    for bad in ("badrepo", "../evil", "a/../../evil", "a/b/c", ". /x"):
        status, payload = _post(port, "/hf/download", {"repo": bad})
        assert status == 400 and payload["ok"] is False

    # Traversal inside HF siblings list
    hf.app = lambda path: (200, json.dumps({"siblings": [{"rfilename": "../../etc/passwd", "size": 10}]}).encode())
    status, payload = _post(port, "/hf/download", {"repo": "owner/traversal-test"})
    assert status == 400 and "traversal" in payload["error"].lower()

    # 2. HTTP 401/403 gated repo error
    hf.app = lambda path: (403, b"Forbidden")
    status, payload = _post(port, "/hf/download", {"repo": "owner/gated-repo"})
    assert status == 403 and payload.get("gated") is True and payload.get("needs_login") is True

    # 4. Streaming download with shared lock 409 + cancel mid-stream + .part cleanup
    first_chunk_sent = threading.Event()
    allow_second_chunk = threading.Event()

    def stream_hf(path):
        if path.startswith("/api/models/"):
            meta = {"siblings": [{"rfilename": "config.json", "size": 10}, {"rfilename": "model.safetensors", "size": 2 << 20}]}
            return 200, json.dumps(meta).encode()
        if path.endswith("config.json"):
            return 200, b'{"tts_model_type":"base"}'
        return 200, [b"A" * (1 << 20), first_chunk_sent.set, lambda: allow_second_chunk.wait(5), b"B" * 16]

    hf.app = stream_hf
    status, _ = _post(port, "/hf/download", {"repo": "owner/slow-repo"})
    assert status == 202

    assert first_chunk_sent.wait(5)

    # Curated /model download AND second /hf/download must both be 409 while busy
    assert _post(port, "/hf/download", {"repo": "owner/other"})[0] == 409
    assert _post(port, "/model", {"id": "luxtts"})[0] == 409

    # Cancel active download
    status, body = _post(port, "/hf/cancel", {})
    assert status == 200 and body["cancelled"] is True
    allow_second_chunk.set()

    assert not _wait_download_done(port)["downloading"]
    # Ensure zero .part files remain
    dl_dir = models_dir / "owner--slow-repo"
    assert list(dl_dir.rglob("*.part")) == []

    # 5. Full successful download -> atomic os.replace & appears in installed_hf
    def fast_hf(path):
        if path.startswith("/api/models/"):
            meta = {"siblings": [{"rfilename": "config.json", "size": 25}, {"rfilename": "model.safetensors", "size": 12}]}
            return 200, json.dumps(meta).encode()
        if path.endswith("config.json"):
            return 200, b'{"tts_model_type":"base"}'
        return 200, b"modelweights"

    hf.app = fast_hf
    assert _post(port, "/hf/download", {"repo": "owner/good-qwen"})[0] == 202

    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        st = _hf_status(port)
        if not st["downloading"] and any(x["repo"] == "owner/good-qwen" for x in st["installed_hf"]):
            break
        time.sleep(0.05)
    st = _hf_status(port)
    assert any(x["repo"] == "owner/good-qwen" and x["runtime_support"] == "native_qwen" for x in st["installed_hf"])
    assert (models_dir / "owner--good-qwen" / "model.safetensors").read_bytes() == b"modelweights"
    assert list((models_dir / "owner--good-qwen").rglob("*.part")) == []
    hf.close()


def test_is_hf_complete_rejects_partial_multishard_and_in_flight(tmp_path):
    from kafkatts.models import is_hf_complete

    # 1. Multi-shard model.safetensors.index.json missing shard 2 -> incomplete
    d_idx = tmp_path / "owner--sharded"
    d_idx.mkdir()
    (d_idx / "config.json").write_text('{"tts_model_type":"base"}', encoding="utf-8")
    (d_idx / "model.safetensors.index.json").write_text(
        json.dumps({"weight_map": {"a": "model-00001-of-00002.safetensors", "b": "model-00002-of-00002.safetensors"}}),
        encoding="utf-8",
    )
    (d_idx / "model-00001-of-00002.safetensors").write_bytes(b"shard1")
    assert is_hf_complete(d_idx) is False

    # Completing shard 2 makes it complete
    (d_idx / "model-00002-of-00002.safetensors").write_bytes(b"shard2")
    assert is_hf_complete(d_idx) is True

    # 2. In-flight .kafka_downloading marker (cancelled mid-multi-file download) -> incomplete
    (d_idx / ".kafka_downloading").write_text("owner/sharded", encoding="utf-8")
    assert is_hf_complete(d_idx) is False
    (d_idx / ".kafka_downloading").unlink()
    assert is_hf_complete(d_idx) is True

    # 3. Any leftover .part file -> incomplete
    (d_idx / "extra.safetensors.part").write_bytes(b"partial")
    assert is_hf_complete(d_idx) is False


def test_is_hf_complete_rejects_partial_multishard_and_in_flight(tmp_path):
    from kafkatts.models import is_hf_complete

    # 1. Multi-shard model.safetensors.index.json missing shard 2 -> incomplete
    d_idx = tmp_path / "owner--sharded"
    d_idx.mkdir()
    (d_idx / "config.json").write_text('{"tts_model_type":"base"}', encoding="utf-8")
    (d_idx / "model.safetensors.index.json").write_text(
        json.dumps({"weight_map": {"a": "model-00001-of-00002.safetensors", "b": "model-00002-of-00002.safetensors"}}),
        encoding="utf-8",
    )
    (d_idx / "model-00001-of-00002.safetensors").write_bytes(b"shard1")
    assert is_hf_complete(d_idx) is False

    # Completing shard 2 makes it complete
    (d_idx / "model-00002-of-00002.safetensors").write_bytes(b"shard2")
    assert is_hf_complete(d_idx) is True

    # 2. In-flight .kafka_downloading marker (cancelled mid-multi-file download) -> incomplete
    (d_idx / ".kafka_downloading").write_text("owner/sharded", encoding="utf-8")
    assert is_hf_complete(d_idx) is False
    (d_idx / ".kafka_downloading").unlink()
    assert is_hf_complete(d_idx) is True

    # 3. Any leftover .part file -> incomplete
    (d_idx / "extra.safetensors.part").write_bytes(b"partial")
    assert is_hf_complete(d_idx) is False


def test_a_failed_download_is_only_on_the_card_of_its_own_model(supervisors):
    """/models has the error at the model the download was for. A model that nobody asked for does not say that its
    download failed, with the other one's reason and size, and neither does any when one from the search failed."""
    hf = FakeHF(lambda path: (404, b"{}"))
    sup = supervisors(models=True, hf_endpoint=hf.endpoint, disk_free=500 * 1024 ** 3, fake_worker="pass",
                      start_worker=False)

    def failed():
        return [m["id"] for m in sup.get("/models")[1]["models"] if m["download_error"]]

    assert failed() == []
    for model in ("qwen-0.6b", "luxtts"):
        assert _post(sup.port, "/model", {"id": model})[0] == 202
        assert "404" in _wait_download_done(sup.port)["error"]
        assert failed() == [model]
    assert _post(sup.port, "/hf/download", {"repo": "owner/not-there"})[0] == 502
    assert "404" in _hf_status(sup.port)["error"]
    assert failed() == []


def test_hf_download_of_a_gated_repo_says_it_needs_a_login(supervisors):
    """A gated repository's details come without a login, with "gated": "manual" (or "auto"), and then
    every file answers 401. /hf/download must refuse at once with words the Models tab can show, not
    accept the download and fail half way with a bare HTTP error."""

    file_requests = []

    def gated_hf(path):
        if path.startswith("/api/models/"):
            meta = {"id": "owner/gated-tts", "gated": "manual",
                    "siblings": [{"rfilename": "config.json", "size": 25}, {"rfilename": "model.safetensors", "size": 12}]}
            return 200, json.dumps(meta).encode()
        file_requests.append(path)
        return 401, b"Unauthorized"

    hf = FakeHF(gated_hf)
    sup = supervisors(models=True, hf_endpoint=hf.endpoint, disk_free=500 * 1024 ** 3, fake_worker="pass",
                      start_worker=False)
    port = sup.port
    models_dir = sup.state_dir / "models"
    status, body = _post(port, "/hf/download", {"repo": "owner/gated-tts"})
    assert status == 403
    assert body["ok"] is False and body["gated"] is True and body["needs_login"] is True
    assert body["reason"] == models.NEEDS_HF_LOGIN and body["repo"] == "owner/gated-tts"
    assert body["url"] == "https://huggingface.co/owner/gated-tts"
    assert "needs a Hugging Face login" in body["error"] and "owner/gated-tts" in body["error"]
    assert file_requests == []  # refused before any file was asked for
    assert not (models_dir / "owner--gated-tts").exists()

    st = _hf_status(port)
    assert st["downloading"] is False and st["needs_login"] is True
    assert st["error_kind"] == models.NEEDS_HF_LOGIN and "needs a Hugging Face login" in st["error"]

    # A private repository (or one whose details do not say "gated") that answers 401 on a file: the
    # background download ends with the same words in /hf/status, and leaves no partial files.
    def private_files(path):
        if path.startswith("/api/models/"):
            return 200, json.dumps({"siblings": [{"rfilename": "model.safetensors", "size": 12}]}).encode()
        return 401, b"Unauthorized"

    hf.app = private_files
    status, payload = _post(port, "/hf/download", {"repo": "owner/private-tts"})
    assert status == 202
    st = _wait_download_done(port)
    assert st["downloading"] is False and st["needs_login"] is True
    assert "owner/private-tts needs a Hugging Face login" in st["error"]
    assert list((models_dir / "owner--private-tts").rglob("*.part")) == []

    # The next download starts clean: no stale login error.
    hf.app = lambda path: ((200, json.dumps({"siblings": [{"rfilename": "config.json", "size": 2}]}).encode())
                           if path.startswith("/api/models/") else (200, b"{}"))
    assert _post(port, "/hf/download", {"repo": "owner/open-tts"})[0] == 202
    st = _hf_status(port)
    assert st["error_kind"] == "" and st["needs_login"] is False
    st = _wait_download_done(port)
    assert st["needs_login"] is False  # whatever else this stand-in repository lacks
    hf.close()


def test_ram_from_proc_meminfo_without_psutil(tmp_path):
    meminfo = tmp_path / "meminfo"
    meminfo.write_text("MemTotal:       16384000 kB\nMemFree:         1000000 kB\nMemAvailable:    8192000 kB\n")
    ram = hardware._ram_via_proc_meminfo(str(meminfo))
    assert ram == {"total_gb": 15.62, "available_gb": 7.81}
    assert hardware._ram_via_proc_meminfo(str(tmp_path / "missing")) is None


def test_a_repo_name_ending_in_a_dot_is_still_taken(supervisors):
    """The repo rule is the 0.12 one in both supervisors: names that end in "." pass validation (only ".", ".." and
    ".." inside a part are refused), so such a download goes on to Hugging Face instead of a 400."""
    hf = FakeHF(lambda path: (404, b"{}"))
    sup = supervisors(models=True, hf_endpoint=hf.endpoint, disk_free=500 * 1024 ** 3, fake_worker="pass",
                      start_worker=False)
    for repo in ("foo./bar", "foo/bar."):
        status, payload = _post(sup.port, "/hf/download", {"repo": repo})
        assert status != 400, (repo, payload)
        assert "invalid" not in payload.get("error", "") and "unsafe" not in payload.get("error", ""), payload
    for bad in ("./bar", "foo/..", "a..b/c"):
        status, payload = _post(sup.port, "/hf/download", {"repo": bad})
        assert status == 400 and payload["ok"] is False, (bad, payload)
    hf.close()
