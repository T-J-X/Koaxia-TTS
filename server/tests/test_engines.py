"""Engines added by hand (docs/ADD_AN_ENGINE.md, kafkatts/engines.py), proved with the stand-in that ships in
server/engines/tone: off by default; once enabled it is listed in GET /models, can be picked, and the model
worker speaks with it and names it in /health."""

import json
import socket
import struct
import sys
import time
from pathlib import Path

import pytest

from kafkatts import engines
from kafkatts.models import ModelManager, catalog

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
    write_engine(tmp_path, "c2", dict(GOOD, id="sovits-v2pro"))   # the one that only the Rust server can start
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


def test_both_supervisors_list_pick_and_speak_with_the_stand_in(supervisors, supervisor_kind, tmp_path, monkeypatch):
    """The Python supervisor and the Rust one (ServerEngine = rust) read the same server/engines: the stand-in is
    in GET /models, the worker each starts on it (--backend tone --checkpoint <its folder>) loads it and names it
    in /health, a line is spoken with it, and the server never removes or downloads it."""
    monkeypatch.setenv(engines.ENABLE_ENV, "tone")
    state = tmp_path / "s0" / "state"
    state.mkdir(parents=True)
    (state / "active-model.json").write_text(json.dumps({"model_id": "tone"}), encoding="utf-8")
    sup = supervisors(worker=("--checkpoint", str(TONE)), models=True)  # the active model (tone) replaces it
    status, listed = sup.get("/models")
    assert status == 200
    rows = listed["models"] if isinstance(listed, dict) else listed
    tone = next(m for m in rows if m["id"] == "tone")
    assert (tone["name"], tone["backend"], tone["installed"], tone["active"], tone["can_delete"]) == (
        "Stand-in tone", "tone", True, True, False)
    assert sorted(tone) == sorted(next(m for m in rows if m["id"] == "luxtts"))
    until = time.monotonic() + 90
    while (sup.health() or {}).get("state") != "ready":
        assert time.monotonic() < until, (sup.health(), (state / "qwen.log").read_text(errors="replace")[-2000:])
        time.sleep(0.2)
    assert sup.health()["backend"] == "stand-in tone"
    status, voice, seconds = speak(sup.port, "Hello there, Trailblazer.")
    assert status == 200 and seconds > 0.5, (status, voice, (state / "qwen.log").read_text(errors="replace")[-3000:])
    assert voice != "piper"
    status, body = sup.post("/model", {"id": "tone"})
    assert status == 200 and body["action"] == "already_active", body
    status, body = sup.post("/model/delete", {"id": "tone"})
    assert status == 400 and "engine added by hand" in body["message"], body


def test_a_disabled_engine_is_not_listed(supervisors, monkeypatch):
    monkeypatch.delenv(engines.ENABLE_ENV, raising=False)
    sup = supervisors(models=True)
    status, listed = sup.get("/models")
    rows = listed["models"] if isinstance(listed, dict) else listed
    assert status == 200 and "tone" not in [m["id"] for m in rows]


def test_the_worker_refuses_a_backend_that_is_no_engine(tmp_path):
    import subprocess
    proc = subprocess.run([sys.executable, str(SERVER), "--worker", "--backend", "nothing", "--checkpoint", str(tmp_path),
                           "--log", str(tmp_path / "w.log")], capture_output=True, text=True, timeout=60)
    assert proc.returncode == 2 and "server/engines" in proc.stderr


def test_the_phrase_cache_forgets_an_engines_lines_when_its_code_or_files_change(tmp_path, monkeypatch):
    """The worker keeps lines said before on disk, keyed by the backend and its folder; an engine's code and
    model files change in place while it is being made (docs/ADD_AN_ENGINE.md), so they are in the key too."""
    import os
    import kafka_server
    from kafkatts.prosody import Prosody

    d = write_engine(tmp_path, "demo", dict(GOOD, required_files=["model.pth"]))
    (d / "model.pth").write_bytes(b"one")
    monkeypatch.setattr(engines, "ENGINES_DIR", tmp_path)
    args = kafka_server.parse_args(["--backend", "demo", "--checkpoint", str(d)])
    fp = lambda: kafka_server.build_cache_fingerprint(args, Prosody(), "consistent", 1234, {})
    first = fp()
    assert fp() == first
    (d / "model.pth").write_bytes(b"retrained")
    second = fp()
    assert second != first
    module = d / "demo_backend.py"
    module.write_text(module.read_text(encoding="utf-8") + "# edited\n", encoding="utf-8")
    os.utime(module, ns=(module.stat().st_atime_ns, module.stat().st_mtime_ns + 1_000_000_000))
    assert fp() not in (first, second)


def test_an_engines_text_rules_lexicon_and_prosody_are_checked(tmp_path):
    """The same checks as app/core/src/server/engines.rs, so both supervisors list the same engines."""
    write_engine(tmp_path, "i", dict(GOOD, id="i", text_rules=["initials", "shout"]))
    write_engine(tmp_path, "j", dict(GOOD, id="j", prosody="loud"))
    write_engine(tmp_path, "k", dict(GOOD, id="k", lexicon="../lexicon.txt"))
    write_engine(tmp_path, "l", dict(GOOD, id="l", text_rules=["initials", "plain_punctuation", "split_at_periods"],
                                     prosody="plain", lexicon="words.txt"))
    write_engine(tmp_path, "m", dict(GOOD, id="m"))
    found = {e.id: e for e in engines.all_engines(tmp_path, env={})}
    assert sorted(found) == ["l", "m"]
    assert found["l"].text_rules == ("initials", "plain_punctuation", "split_at_periods")
    assert (found["l"].prosody, found["l"].lexicon) == ("plain", tmp_path / "l" / "words.txt")
    assert (found["m"].text_rules, found["m"].prosody, found["m"].lexicon) == ((), "clone", None)


def test_the_worker_gives_an_engine_its_own_rules_on_top_of_the_shared_lexicon(tmp_path):
    """Every engine gets the line as the supervisor cleaned it with lexicon.txt; an engine's text_rules and
    lexicon come on top, in its worker only, and "split_at_periods" says each sentence on its own."""
    import kafka_server
    from kafkatts.backends import StubBackend
    from kafkatts.httpd import Service
    from kafkatts.textnorm import LexiconFile

    shared = tmp_path / "lexicon.txt"
    shared.write_text("ty = thank you\n", encoding="utf-8")
    own = tmp_path / "words.txt"
    own.write_text("breakroom = break room\n", encoding="utf-8")
    backend = StubBackend(speed=200.0, first_delay=0.0)
    backend.ensure_loaded(background=False)
    plain = Service(backend, LexiconFile(shared))
    sovits_like = Service(backend, LexiconFile(shared), engine_lexicon=LexiconFile(own),
                          text_rules=("initials", "plain_punctuation", "split_at_periods"))
    line = "ty LGD: breakroom now! Go."
    assert plain.speak(line, 0, lambda _b: None)["text"] == "thank you LGD: breakroom now! Go."
    info = sovits_like.speak(line, 0, lambda _b: None)
    assert info["text"] == "thank you L G D, break room now. Go."
    assert info["sentences"] == 2   # "Go." is not joined to the sentence before it
    assert sovits_like.speak("thank you, LGD", 0, lambda _b: None, clean=True)["text"] == "thank you, L G D"  # no comma to end a line

    args = kafka_server.parse_args(["--checkpoint", str(tmp_path), "--ref-audio", str(ROOT / "refs" / "kafka_ref_clean.wav")])
    clone = kafka_server.startup_prosody(args)
    assert clone.tempo < 1.0 and clone.air_db > 0
    plain_engine = engines.Engine(**{**engines.all_engines(env={})[0].__dict__, "prosody": "plain"})
    assert kafka_server.startup_prosody(args, plain_engine).tempo == 1.0
    assert kafka_server.startup_prosody(args, engines.all_engines(env={})[0]).tempo == clone.tempo


def test_the_gpt_sovits_worked_example_in_the_guide_runs(tmp_path):
    """docs/ADD_AN_ENGINE.md's worked example, taken from the guide as it stands: its engine.json is a good one
    with the owner's settings, and its sovits_backend.py says lines through a stand-in GPT-SoVITS api_v2 server
    (POST /tts, a 32 kHz WAV back) at 24 kHz in whole frames, and fails to load when no server is there."""
    import io
    import re
    import threading
    import wave
    from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

    import numpy as np
    from kafkatts.httpd import Service
    from kafkatts.pacing import SAMPLES_PER_FRAME
    from kafkatts.textnorm import LexiconFile

    guide = (ROOT / "docs" / "ADD_AN_ENGINE.md").read_text(encoding="utf-8")
    example = guide.split("## Worked example: GPT-SoVITS v2 Pro", 1)[1].split("\n## ", 1)[0]
    folder = tmp_path / "sovits"
    folder.mkdir()
    (folder / "engine.json").write_text(re.search(r"```json\n(.*?)```", example, re.S).group(1), encoding="utf-8")
    (folder / "sovits_backend.py").write_text(re.search(r"```python\n(.*?)```", example, re.S).group(1),
                                              encoding="utf-8")
    (folder / "lexicon.txt").write_text("breakroom = break room\n", encoding="utf-8")
    (engine,) = engines.all_engines(tmp_path, env={})
    assert (engine.id, engine.prosody, engine.enabled, engines.is_installed(engine)) == ("sovits", "plain", True, True)
    assert engine.text_rules == ("initials", "plain_punctuation", "split_at_periods")
    cls = engines.backend_class(engine)
    module = sys.modules[cls.__module__]
    assert (module.HOST, module.PORT, module.SETTINGS["text_split_method"]) == ("127.0.0.1", 9880, "cut4")

    asked = []

    class Tts(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            asked.append((self.path, json.loads(self.rfile.read(int(self.headers["Content-Length"])))))
            buf = io.BytesIO()
            with wave.open(buf, "wb") as w:
                w.setnchannels(1), w.setsampwidth(2), w.setframerate(32000)
                w.writeframes((np.sin(np.arange(48000) / 10.0) * 8000).astype("<i2").tobytes())  # 1.5 s
            self.send_response(200)
            self.send_header("Content-Type", "audio/wav")
            self.send_header("Content-Length", str(len(buf.getvalue())))
            self.end_headers()
            self.wfile.write(buf.getvalue())

    server = ThreadingHTTPServer(("127.0.0.1", 0), Tts)
    backend = cls(str(engine.weights), ref_audio="refs/primary.wav", ref_text="Its transcript.")
    # Nothing there yet: a port that is held and not listened on. The next number after the server's is no such port:
    # Windows hands them out in turn, so the connection that is to fail gets it for its own end, and reaches itself.
    with socket.socket() as held:
        held.bind(("127.0.0.1", 0))
        module.PORT = held.getsockname()[1]
        with pytest.raises(RuntimeError, match="no GPT-SoVITS api_v2 server"):
            backend.load()
    module.PORT = server.server_address[1]
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
        backend.ensure_loaded(background=False)
        assert backend.state == "ready"
        shared = tmp_path / "lexicon.txt"
        shared.write_text("ty = thank you\n", encoding="utf-8")
        service = Service(backend, LexiconFile(shared), text_rules=engine.text_rules,
                          engine_lexicon=LexiconFile(engine.lexicon))
        out = []
        info = service.speak("ty LGD: breakroom now! Go.", 0, out.append)
    finally:
        server.shutdown()
        server.server_close()
    assert [path for path, _ in asked] == ["/tts", "/tts"]
    assert [body["text"] for _, body in asked] == ["thank you L G D, break room now.", "Go."]
    assert (asked[0][1]["ref_audio_path"], asked[0][1]["prompt_text"]) == ("refs/primary.wav", "Its transcript.")
    frames = 2 * -(-36000 // SAMPLES_PER_FRAME)  # 1.5 s at 24 kHz, padded to whole frames, twice
    assert info["frames"] == frames and sum(len(b) for b in out) > frames * SAMPLES_PER_FRAME * 2
