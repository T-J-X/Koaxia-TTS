"""Tests for R3 hardware detection, Hugging Face TTS search/compatibility, and cancelable downloads."""

from __future__ import annotations

import http.client
import io
import json
import subprocess
import sys
import threading
import time
import urllib.error
from pathlib import Path

from kafkatts import hardware, models
from kafkatts.models import (
    CATALOG,
    ModelManager,
    classify_runtime_support,
    evaluate_hf_compat,
    search_hf_models,
    validate_hf_repo,
)
from kafkatts.supervisor import PiperFallback, Supervisor, Worker, make_supervisor_server
from kafkatts.textnorm import LexiconFile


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


def test_hf_search_endpoint_and_offline_502(monkeypatch, tmp_path):
    hw_16gb = {
        "gpu": {"name": "RTX 4080", "vram_total_gb": 16.0, "vram_free_gb": 12.0, "cuda_available": True, "driver": "560", "count": 1},
        "cpu": {"name": "Ryzen 7", "physical_cores": 8, "logical_threads": 16},
        "ram": {"total_gb": 32.0, "available_gb": 24.0},
        "disk_free_gb": 120.0,
    }
    monkeypatch.setattr("kafkatts.supervisor.detect_hardware", lambda *_a, **_kw: hw_16gb)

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

    seen_urls = []

    class FakeResp(io.BytesIO):
        def __enter__(self):
            return self

        def __exit__(self, *args):
            self.close()

    def fake_urlopen(req, timeout=10):
        seen_urls.append(req.full_url)
        return FakeResp(json.dumps(sample_hf).encode("utf-8"))

    monkeypatch.setattr(models.urllib.request, "urlopen", fake_urlopen)

    mm = ModelManager(state_dir=tmp_path / "state")
    sup = Supervisor(Worker(["unused"]), PiperFallback(None), LexiconFile(Path(__file__).resolve().parents[1] / "lexicon.txt"), models=mm)
    srv = make_supervisor_server(sup, "127.0.0.1", 0)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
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
        assert [m["id"] for m in d_mod["models"]] == [m.id for m in CATALOG]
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
        assert "pipeline_tag=text-to-speech" in seen_urls[0] and "full=true" in seen_urls[0]

        # Offline -> 502 JSON without crashing
        def fail_urlopen(req, timeout=10):
            raise urllib.error.URLError("offline")

        monkeypatch.setattr(models.urllib.request, "urlopen", fail_urlopen)
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("GET", "/hf/search?q=qwen")
        r_off = conn.getresponse()
        assert r_off.status == 502
        d_off = json.loads(r_off.read().decode())
        conn.close()
        assert d_off["ok"] is False and d_off["results"] == []
    finally:
        srv.shutdown()
        srv.server_close()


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


def test_hf_download_security_locking_progress_and_cancel(monkeypatch, tmp_path):
    mm = ModelManager(state_dir=tmp_path / "state")

    # 1. Invalid repo & path traversal checks
    for bad in ("badrepo", "../evil", "a/../../evil", "a/b/c", ". /x"):
        status, payload = mm.start_hf_download(bad)
        assert status == 400 and payload["ok"] is False

    # Traversal inside HF siblings list
    class FakeResp(io.BytesIO):
        def __enter__(self):
            return self

        def __exit__(self, *args):
            self.close()

    monkeypatch.setattr(
        models.urllib.request,
        "urlopen",
        lambda req, timeout=10: FakeResp(json.dumps({"siblings": [{"rfilename": "../../etc/passwd", "size": 10}]}).encode()),
    )
    status, payload = mm.start_hf_download("owner/traversal-test")
    assert status == 400 and "traversal" in payload["error"].lower()

    # 2. HTTP 401/403 gated repo error
    def gated_urlopen(req, timeout=10):
        raise urllib.error.HTTPError(req.full_url, 403, "Forbidden", {}, None)

    monkeypatch.setattr(models.urllib.request, "urlopen", gated_urlopen)
    status, payload = mm.start_hf_download("owner/gated-repo")
    assert status == 403 and payload.get("gated") is True and payload.get("needs_login") is True

    # 3. Insufficient disk space -> 400
    monkeypatch.setattr(
        models.urllib.request,
        "urlopen",
        lambda req, timeout=10: FakeResp(json.dumps({"siblings": [{"rfilename": "model.safetensors", "size": 500 * 1024 ** 3}]}).encode()),
    )
    monkeypatch.setattr(models.shutil, "disk_usage", lambda _p: type("U", (), {"free": 1024 ** 3})())
    status, payload = mm.start_hf_download("owner/too-big")
    assert status == 400 and "disk space" in payload["error"].lower()

    # Restore disk_usage to plenty
    monkeypatch.setattr(models.shutil, "disk_usage", lambda _p: type("U", (), {"free": 500 * 1024 ** 3})())

    # 4. Streaming download with shared lock 409 + cancel mid-stream + .part cleanup
    first_chunk_sent = threading.Event()
    allow_second_chunk = threading.Event()

    class SlowChunkStream:
        def __init__(self):
            self.step = 0

        def read(self, n):
            self.step += 1
            if self.step == 1:
                first_chunk_sent.set()
                return b"A" * (1 << 20)
            allow_second_chunk.wait(5)
            return b"B" * 16

        def __enter__(self):
            return self

        def __exit__(self, *args):
            pass

    def stream_urlopen(req, timeout=10):
        if "api/models/" in req.full_url:
            meta = {"siblings": [{"rfilename": "config.json", "size": 10}, {"rfilename": "model.safetensors", "size": 2 << 20}]}
            return FakeResp(json.dumps(meta).encode())
        if req.full_url.endswith("config.json"):
            return FakeResp(b'{"tts_model_type":"base"}')
        return SlowChunkStream()

    monkeypatch.setattr(models.urllib.request, "urlopen", stream_urlopen)
    sup = Supervisor(Worker(["unused"]), PiperFallback(None), LexiconFile(Path(__file__).resolve().parents[1] / "lexicon.txt"), models=mm)
    srv = make_supervisor_server(sup, "127.0.0.1", 0)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("POST", "/hf/download", body=json.dumps({"repo": "owner/slow-repo"}).encode(),
                     headers={"Content-Type": "application/json"})
        r1 = conn.getresponse()
        assert r1.status == 202
        conn.close()

        assert first_chunk_sent.wait(5)

        # Curated /model download AND second /hf/download must both be 409 while busy
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("POST", "/hf/download", body=json.dumps({"repo": "owner/other"}).encode(),
                     headers={"Content-Type": "application/json"})
        assert conn.getresponse().status == 409
        conn.close()

        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("POST", "/model", body=json.dumps({"id": "luxtts"}).encode(),
                     headers={"Content-Type": "application/json"})
        assert conn.getresponse().status == 409
        conn.close()

        # Cancel active download
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("POST", "/hf/cancel", body=b"{}", headers={"Content-Type": "application/json"})
        rc = conn.getresponse()
        assert rc.status == 200 and json.loads(rc.read().decode())["cancelled"] is True
        conn.close()
        allow_second_chunk.set()

        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline:
            st = mm.hf_status()
            if not st["downloading"]:
                break
            time.sleep(0.05)
        assert not mm.hf_status()["downloading"]
        # Ensure zero .part files remain
        dl_dir = mm.models_dir / "owner--slow-repo"
        assert list(dl_dir.rglob("*.part")) == []

        # 5. Full successful download -> atomic os.replace & appears in installed_hf
        def fast_urlopen(req, timeout=10):
            if "api/models/" in req.full_url:
                meta = {"siblings": [{"rfilename": "config.json", "size": 25}, {"rfilename": "model.safetensors", "size": 12}]}
                return FakeResp(json.dumps(meta).encode())
            if req.full_url.endswith("config.json"):
                return FakeResp(b'{"tts_model_type":"base"}')
            return FakeResp(b"modelweights")

        monkeypatch.setattr(models.urllib.request, "urlopen", fast_urlopen)
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("POST", "/hf/download", body=json.dumps({"repo": "owner/good-qwen"}).encode(),
                     headers={"Content-Type": "application/json"})
        assert conn.getresponse().status == 202
        conn.close()

        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline:
            st = mm.hf_status()
            if not st["downloading"] and any(x["repo"] == "owner/good-qwen" for x in st["installed_hf"]):
                break
            time.sleep(0.05)
        st = mm.hf_status()
        assert any(x["repo"] == "owner/good-qwen" and x["runtime_support"] == "native_qwen" for x in st["installed_hf"])
        assert (mm.models_dir / "owner--good-qwen" / "model.safetensors").read_bytes() == b"modelweights"
        assert list((mm.models_dir / "owner--good-qwen").rglob("*.part")) == []
    finally:
        srv.shutdown()
        srv.server_close()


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


def test_hf_download_of_a_gated_repo_says_it_needs_a_login(monkeypatch, tmp_path):
    """A gated repository's details come without a login, with "gated": "manual" (or "auto"), and then
    every file answers 401. /hf/download must refuse at once with words the Models tab can show, not
    accept the download and fail half way with a bare HTTP error."""

    class FakeResp(io.BytesIO):
        def __enter__(self):
            return self

        def __exit__(self, *args):
            self.close()

    file_requests = []

    def gated_hf(req, timeout=10):
        if "api/models/" in req.full_url:
            meta = {"id": "owner/gated-tts", "gated": "manual",
                    "siblings": [{"rfilename": "config.json", "size": 25}, {"rfilename": "model.safetensors", "size": 12}]}
            return FakeResp(json.dumps(meta).encode())
        file_requests.append(req.full_url)
        raise urllib.error.HTTPError(req.full_url, 401, "Unauthorized", {}, None)

    monkeypatch.setattr(models.urllib.request, "urlopen", gated_hf)
    monkeypatch.setattr(models.shutil, "disk_usage", lambda _p: type("U", (), {"free": 500 * 1024 ** 3})())
    mm = ModelManager(state_dir=tmp_path / "state")
    sup = Supervisor(Worker(["unused"]), PiperFallback(None), LexiconFile(Path(__file__).resolve().parents[1] / "lexicon.txt"), models=mm)
    srv = make_supervisor_server(sup, "127.0.0.1", 0)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("POST", "/hf/download", body=json.dumps({"repo": "owner/gated-tts"}).encode(),
                     headers={"Content-Type": "application/json"})
        resp = conn.getresponse()
        body = json.loads(resp.read().decode())
        conn.close()
        assert resp.status == 403
        assert body["ok"] is False and body["gated"] is True and body["needs_login"] is True
        assert body["reason"] == models.NEEDS_HF_LOGIN and body["repo"] == "owner/gated-tts"
        assert body["url"] == "https://huggingface.co/owner/gated-tts"
        assert "needs a Hugging Face login" in body["error"] and "owner/gated-tts" in body["error"]
        assert file_requests == []  # refused before any file was asked for
        assert not (mm.models_dir / "owner--gated-tts").exists()

        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request("GET", "/hf/status")
        st = json.loads(conn.getresponse().read().decode())
        conn.close()
        assert st["downloading"] is False and st["needs_login"] is True
        assert st["error_kind"] == models.NEEDS_HF_LOGIN and "needs a Hugging Face login" in st["error"]
    finally:
        srv.shutdown()
        srv.server_close()

    # A private repository (or one whose details do not say "gated") that answers 401 on a file: the
    # background download ends with the same words in /hf/status, and leaves no partial files.
    def private_files(req, timeout=10):
        if "api/models/" in req.full_url:
            return FakeResp(json.dumps({"siblings": [{"rfilename": "model.safetensors", "size": 12}]}).encode())
        raise urllib.error.HTTPError(req.full_url, 401, "Unauthorized", {}, None)

    monkeypatch.setattr(models.urllib.request, "urlopen", private_files)
    status, payload = mm.start_hf_download("owner/private-tts")
    assert status == 202
    deadline = time.monotonic() + 5.0
    while mm.hf_status()["downloading"] and time.monotonic() < deadline:
        time.sleep(0.05)
    st = mm.hf_status()
    assert st["downloading"] is False and st["needs_login"] is True
    assert "owner/private-tts needs a Hugging Face login" in st["error"]
    assert list((mm.models_dir / "owner--private-tts").rglob("*.part")) == []

    # The next download starts clean: no stale login error.
    monkeypatch.setattr(models.urllib.request, "urlopen",
                        lambda req, timeout=10: FakeResp(json.dumps({"siblings": [{"rfilename": "config.json", "size": 2}]}).encode())
                        if "api/models/" in req.full_url else FakeResp(b"{}"))
    assert mm.start_hf_download("owner/open-tts")[0] == 202
    assert mm.hf_status()["error_kind"] == "" and mm.hf_status()["needs_login"] is False
    deadline = time.monotonic() + 5.0
    while mm.hf_status()["downloading"] and time.monotonic() < deadline:
        time.sleep(0.05)
    assert mm.hf_status()["needs_login"] is False  # whatever else this stand-in repository lacks


def test_ram_from_proc_meminfo_without_psutil(tmp_path):
    meminfo = tmp_path / "meminfo"
    meminfo.write_text("MemTotal:       16384000 kB\nMemFree:         1000000 kB\nMemAvailable:    8192000 kB\n")
    ram = hardware._ram_via_proc_meminfo(str(meminfo))
    assert ram == {"total_gb": 15.62, "available_gb": 7.81}
    assert hardware._ram_via_proc_meminfo(str(tmp_path / "missing")) is None
