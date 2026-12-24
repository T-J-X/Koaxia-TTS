"""Tests for the Kafka model catalog, active-model persistence, and Supervisor hot-swap API."""

import http.client
import json
import time
from pathlib import Path

from kafkatts.models import CATALOG, ModelManager, get_spec
from kafkatts.supervisor import replace_worker_model_args


def _make_fake_model(folder: Path, spec_id: str) -> Path:
    spec = get_spec(spec_id)
    assert spec is not None
    for rel in spec.required_files:
        p = folder / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(b"ok")
    return folder


def test_model_manager_resolution_persistence_and_delete(tmp_path):
    bundled = _make_fake_model(tmp_path / "bundled" / "Qwen--Qwen3-TTS-12Hz-1.7B-Base", "qwen-1.7b")
    state = tmp_path / "state"
    mm = ModelManager(state_dir=state, bundled_checkpoint=bundled)

    assert mm.active_id == "qwen-1.7b"
    rows = {m["id"]: m for m in mm.list_models()}
    assert set(rows.keys()) == {m.id for m in CATALOG}
    assert rows["qwen-1.7b"]["installed"] is True
    assert rows["qwen-1.7b"]["active"] is True
    assert rows["qwen-1.7b"]["can_delete"] is False
    assert rows["luxtts"]["installed"] is False

    # Download (simulate) LuxTTS into user storage and switch to it
    lux_dir = _make_fake_model(mm.user_folder(get_spec("luxtts")), "luxtts")
    assert mm.resolve_path(get_spec("luxtts")) == lux_dir
    mm.save_active_id("luxtts")

    # Fresh manager reloads persisted active choice across restart
    mm2 = ModelManager(state_dir=state, bundled_checkpoint=bundled)
    assert mm2.active_id == "luxtts"
    ckpt, backend = mm2.active_checkpoint_and_backend()
    assert Path(ckpt) == lux_dir
    assert backend == "luxtts"

    # Cannot delete active model; switch back and delete succeeds
    ok, _ = mm2.delete_model("luxtts")
    assert not ok
    mm2.save_active_id("qwen-1.7b")
    ok, _ = mm2.delete_model("luxtts")
    assert ok
    assert not lux_dir.exists()


def test_a_pick_only_the_rust_server_knows_leaves_the_kits_model(tmp_path):
    (tmp_path / "active-model.json").write_text('{"model_id": "sovits-v2pro"}', encoding="ascii")
    assert ModelManager(state_dir=tmp_path).active_id == "qwen-1.7b"
    assert "sovits-v2pro" in (tmp_path / "active-model.json").read_text(encoding="ascii")  # for the Rust one again


def test_replace_worker_model_args():
    argv = ["python", "kafka_server.py", "--worker", "--checkpoint", "old_dir", "--backend=qwen", "--port", "0"]
    out = replace_worker_model_args(argv, "new_lux", "luxtts")
    assert "old_dir" not in out
    assert "--backend=qwen" not in out
    assert out[-4:] == ["--checkpoint", "new_lux", "--backend", "luxtts"]


def _health(port):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
    conn.request("GET", "/health")
    h = json.loads(conn.getresponse().read().decode())
    conn.close()
    return h


def test_supervisor_models_endpoints_and_hot_swap(tmp_path, supervisors):
    bundled = _make_fake_model(tmp_path / "bundled" / "Qwen--Qwen3-TTS-12Hz-1.7B-Base", "qwen-1.7b")
    state = tmp_path / "state"
    mm = ModelManager(state_dir=state, bundled_checkpoint=bundled)
    _make_fake_model(mm.user_folder(get_spec("luxtts")), "luxtts")

    sup = supervisors(models=True, checkpoint=bundled, state_dir=state,
                      worker=("--stub", "--checkpoint", str(bundled), "--backend", "qwen"))
    port = sup.port
    # Wait for initial stub worker ready
    deadline = time.monotonic() + 20.0
    first_pid = None
    while time.monotonic() < deadline:
        h = _health(port)
        if h.get("state") == "ready":
            first_pid = (h.get("worker") or {}).get("pid")
            assert h.get("model_id") == "qwen-1.7b"
            break
        time.sleep(0.2)
    assert first_pid is not None

    # GET /models
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
    conn.request("GET", "/models")
    r = conn.getresponse()
    assert r.status == 200
    data = json.loads(r.read().decode())
    conn.close()
    assert data["active_id"] == "qwen-1.7b"
    assert len(data["models"]) == len(CATALOG)

    # POST /model -> hot-swap to luxtts: must offload old worker PID and start a new one
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    body = json.dumps({"id": "luxtts"}).encode()
    conn.request("POST", "/model", body=body, headers={"Content-Type": "application/json"})
    r = conn.getresponse()
    assert r.status == 200
    res = json.loads(r.read().decode())
    conn.close()
    assert res["action"] == "switched"

    # Wait for replacement worker ready with a NEW PID
    deadline = time.monotonic() + 20.0
    new_pid = None
    while time.monotonic() < deadline:
        h = _health(port)
        pid = (h.get("worker") or {}).get("pid")
        if h.get("state") == "ready" and pid and pid != first_pid:
            new_pid = pid
            assert h.get("model_id") == "luxtts"
            break
        time.sleep(0.2)
    assert new_pid is not None and new_pid != first_pid
    argv = sup.worker_argv()
    assert "--backend" in argv and "luxtts" in argv


def test_hf_active_id_persistence_and_custom_voice_guard(tmp_path, supervisors):
    bundled = _make_fake_model(tmp_path / "bundled" / "Qwen--Qwen3-TTS-12Hz-1.7B-Base", "qwen-1.7b")
    (bundled / "config.json").write_text(json.dumps({"model_type": "qwen3_tts", "tts_model_type": "base"}), encoding="utf-8")
    state = tmp_path / "state"
    mm = ModelManager(state_dir=state, bundled_checkpoint=bundled)

    # Fresh state: list_models() stays strictly CATALOG
    assert [m["id"] for m in mm.list_models()] == [m.id for m in CATALOG]

    # Install a community Qwen Base HF model and persist hf:<owner>/<repo>
    hf_base = mm.models_dir / "SomeOrg--My-Qwen-Base"
    hf_base.mkdir(parents=True)
    (hf_base / "config.json").write_text(json.dumps({"model_type": "qwen3_tts", "tts_model_type": "base"}), encoding="utf-8")
    (hf_base / "model.safetensors").write_bytes(b"weights")

    spec_base = mm.resolve_spec_by_id("hf:SomeOrg/My-Qwen-Base")
    assert spec_base is not None
    ok, err = mm.check_activatable(spec_base)
    assert ok and err == ""
    mm.save_active_id(spec_base.id)

    # Reload across restart
    mm2 = ModelManager(state_dir=state, bundled_checkpoint=bundled)
    assert mm2.active_id == "hf:SomeOrg/My-Qwen-Base"
    ckpt, backend = mm2.active_checkpoint_and_backend()
    assert Path(ckpt) == hf_base
    assert backend == "qwen"
    assert [m["id"] for m in mm2.list_models()] == [m.id for m in CATALOG]

    # Install a CustomVoice HF model: must be blocked from 1-click hot-swap so --ref-audio never crashes
    hf_cv = mm2.models_dir / "Qwen--Qwen3-TTS-12Hz-1.7B-CustomVoice"
    hf_cv.mkdir(parents=True)
    (hf_cv / "config.json").write_text(json.dumps({"model_type": "qwen3_tts", "tts_model_type": "custom_voice"}), encoding="utf-8")
    (hf_cv / "model.safetensors").write_bytes(b"weights")

    spec_cv = mm2.resolve_spec_by_id("hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice")
    assert spec_cv is not None
    ok_cv, err_cv = mm2.check_activatable(spec_cv)
    assert not ok_cv and "custom_voice" in err_cv

    sup = supervisors(models=True, checkpoint=bundled, state_dir=state, fake_worker="pass", start_worker=False)
    status, payload = _post(sup.port, "/model", {"id": "hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice"})
    assert status == 400 and payload["ok"] is False and "custom_voice" in payload["error"]
    assert _get(sup.port, "/models")["active_id"] == "hf:SomeOrg/My-Qwen-Base"

    # Delete non-active HF model succeeds
    status, payload = _post(sup.port, "/model/delete", {"id": "hf:Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice"})
    assert status == 200 and payload["ok"] is True and not hf_cv.exists()


def _post(port, path, body):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("POST", path, body=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
        r = conn.getresponse()
        return r.status, json.loads(r.read().decode())
    finally:
        conn.close()


def _get(port, path):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("GET", path)
        return json.loads(conn.getresponse().read().decode())
    finally:
        conn.close()
