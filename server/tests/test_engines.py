"""Engines added by hand (docs/ADD_AN_ENGINE.md, kafkatts/engines.py), proved with the stand-in that ships in
server/engines/tone: off by default; once enabled it is listed in GET /models, can be picked, and the model
worker speaks with it and names it in /health."""

import json
import socket
import struct
import sys
import threading
import time
import http.client
from pathlib import Path

import pytest

from kafkatts import engines, supervisor
from kafkatts.models import ModelManager, catalog
from kafkatts.supervisor import PiperFallback, Supervisor, Worker, make_supervisor_server
from kafkatts.textnorm import LexiconFile

ROOT = Path(__file__).resolve().parents[2]
SERVER_DIR = ROOT / "server"
SERVER = SERVER_DIR / "kafka_server.py"
TONE = SERVER_DIR / "engines" / "tone"
GOOD = {"id": "demo", "name": "Demo", "module": "demo_backend", "class": "DemoBackend"}


def write_engine(root: Path, folder: str, manifest, module: str = "demo_backend") -> Path:
    d = root / folder
    d.mkdir(parents=True)
    (d / "engine.json").write_text(manifest if isinstance(manifest, str) else json.dumps(manifest), encoding="utf-8")
    (d / f"{module}.py").write_text("from kafkatts.backends import Backend\nclass DemoBackend(Backend):\n"
                                    "    def __init__(self, checkpoint, **kw):\n        super().__init__()\n",
                                    encoding="utf-8")
    return d


def test_the_stand_in_ships_turned_off():
    raw = json.loads((TONE / "engine.json").read_text(encoding="utf-8"))
    assert raw["enabled"] is False
    assert [e.id for e in engines.all_engines(env={})] == ["tone"]
    assert engines.enabled_engines(env={}) == []
    assert [e.id for e in engines.enabled_engines(env={engines.ENABLE_ENV: "tone"})] == ["tone"]


def test_an_engine_json_is_checked_and_a_bad_one_is_skipped(tmp_path):
    write_engine(tmp_path, "a", dict(GOOD, enabled=True))
    write_engine(tmp_path, "b", "{ not json")
    write_engine(tmp_path, "c", dict(GOOD, id="qwen"))            # a curated backend's name
    write_engine(tmp_path, "d", dict(GOOD, id="Bad Id"))
    write_engine(tmp_path, "e", dict(GOOD, module="missing"))
    write_engine(tmp_path, "f", dict(GOOD, paths=["../outside"]))
    write_engine(tmp_path, "g", dict(GOOD))                       # the same id as a: the first folder keeps it
    write_engine(tmp_path, "h", dict(GOOD, id="other", vram_gb=-1))
    assert [(e.id, e.folder.name) for e in engines.all_engines(tmp_path, env={})] == [("demo", "a")]
    assert engines.enabled_engines(tmp_path, env={})[0].badge == "ADDED ENGINE"


def test_the_backend_class_is_imported_from_the_engine_folder_with_its_paths_first(tmp_path):
    d = write_engine(tmp_path, "a", dict(GOOD, paths=["deps"]))
    (d / "deps").mkdir()
    engine = engines.all_engines(tmp_path, env={})[0]
    try:
        cls = engines.backend_class(engine)
        assert cls.__name__ == "DemoBackend"
        assert sys.path[0] == str(d / "deps")
    finally:
        sys.path.remove(str(d / "deps"))
    (d / "demo_backend.py").write_text("class DemoBackend:\n    pass\n", encoding="utf-8")
    with pytest.raises(TypeError):
        engines.backend_class(engine)


def test_an_enabled_engine_is_a_model_the_server_lists_and_can_pick(tmp_path, monkeypatch):
    monkeypatch.delenv(engines.ENABLE_ENV, raising=False)
    assert "tone" not in [m.id for m in catalog()]
    assert "tone" not in [m["id"] for m in ModelManager(state_dir=tmp_path).list_models()]
    monkeypatch.setenv(engines.ENABLE_ENV, "tone")
    models = ModelManager(state_dir=tmp_path)
    row = next(m for m in models.list_models() if m["id"] == "tone")
    assert row["name"] == "Stand-in tone" and row["backend"] == "tone"
    assert row["installed"] is True and row["can_delete"] is False and row["active"] is False
    # The same keys as a curated model's row, which is what the Models tab draws (app/core/tests/stand_in_engine.rs).
    curated = next(m for m in models.list_models() if m["id"] == "luxtts")
    assert sorted(row) == sorted(curated)
    assert (row["repo"], row["download_pct"], row["download_status"], row["download_error"]) == ("engines/tone", 100, "", "")
    spec = models.resolve_spec_by_id("tone")
    assert models.resolve_path(spec) == TONE
    assert models.check_activatable(spec) == (True, "")
    assert models.delete_model("tone")[0] is False
    assert models.start_download(spec)[0] is False
    models.save_active_id("tone")
    assert ModelManager(state_dir=tmp_path).active_checkpoint_and_backend() == (str(TONE), "tone")


def speak(port: int, text: str) -> tuple[int, str, float]:
    body = json.dumps({"text": text}).encode()
    sock = socket.create_connection(("127.0.0.1", port), timeout=30)
    sock.sendall(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                 + f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    data = b""
    while chunk := sock.recv(65536):
        data += chunk
    sock.close()
    head, _, rest = data.partition(b"\r\n\r\n")
    lines = head.decode().split("\r\n")
    voice = next((x.split(":", 1)[1].strip() for x in lines[1:] if x.lower().startswith("x-kafka-voice:")), "")
    samples, pos = 0, 0
    while pos + 4 <= len(rest):
        (n,) = struct.unpack_from("<I", rest, pos)
        pos += 4 + n
        if n == 0:
            break
        samples += n // 2
    return int(lines[0].split()[1]), voice, samples / 24000


def get(port: int, path: str) -> dict:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    conn.request("GET", path)
    out = json.loads(conn.getresponse().read())
    conn.close()
    return out


def test_the_supervisor_lists_picks_and_speaks_with_the_stand_in(tmp_path, monkeypatch):
    """The Python supervisor, its HTTP port, and a real model worker started on the stand-in exactly as the
    supervisor starts one after POST /model (--backend tone --checkpoint <its folder>)."""
    monkeypatch.setenv(engines.ENABLE_ENV, "tone")
    monkeypatch.setattr(supervisor, "POLL_S", 0.2)
    models = ModelManager(state_dir=tmp_path)
    models.save_active_id("tone")
    command = [sys.executable, str(SERVER), "--worker", "--backend", "tone", "--checkpoint", str(TONE),
               "--ref-audio", str(ROOT / "refs" / "kafka_ref_clean.wav"), "--log", str(tmp_path / "w.log")]
    sup = Supervisor(Worker(command, cwd=str(SERVER_DIR)), PiperFallback(None), LexiconFile(SERVER_DIR / "lexicon.txt"),
                     models=models, state_dir=tmp_path, idle_unload_minutes=None)
    server = make_supervisor_server(sup, "127.0.0.1", 0)
    port = server.server_address[1]
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    sup.start()
    try:
        listed = get(port, "/models")
        rows = listed["models"] if isinstance(listed, dict) else listed
        tone = next(m for m in rows if m["id"] == "tone")
        assert tone["active"] is True and tone["installed"] is True
        until = time.monotonic() + 60
        while not (sup.worker.ready and (sup.worker.snapshot or {}).get("state") == "ready"):
            assert time.monotonic() < until, (tmp_path / "w.log").read_text(errors="replace")[-2000:]
            time.sleep(0.1)
        assert (sup.worker.snapshot or {}).get("backend") == "stand-in tone"
        status, voice, seconds = speak(port, "Hello there, Trailblazer.")
        assert status == 200 and seconds > 0.5, (status, voice, (tmp_path / "w.log").read_text(errors="replace")[-3000:])
        assert voice != "piper"
    finally:
        sup.worker.stop()
        server.shutdown()
        server.server_close()


def test_the_worker_refuses_a_backend_that_is_no_engine(tmp_path):
    import subprocess
    proc = subprocess.run([sys.executable, str(SERVER), "--worker", "--backend", "nothing", "--checkpoint", str(tmp_path),
                           "--log", str(tmp_path / "w.log")], capture_output=True, text=True, timeout=60)
    assert proc.returncode == 2 and "server/engines" in proc.stderr
