"""The voice worker that is the server's own exe (app/core/src/server/voice_worker.rs, `--voice-worker`), started, asked
and replaced by the real Rust supervisor, with the voice that hums. Its answers one by one: voice_worker/tests.rs."""

import json
import os
import socket
import struct
import subprocess
import time

import pytest

from kafkatts.backends import StubBackend
from kafkatts.httpd import Service
from kafkatts.textnorm import LexiconFile
from supervisors import call, kill_pid, make_voice, pid_alive, rust_exe, skip_unless_available, start, wait_for
from test_models import _make_fake_model
from test_supervisor import speak

TIMINGS = {"poll": 0.2, "restart_again": 0.5, "restart_first": 0.5, "parent_look": 0.2, "exit_after_failure": 1}


@pytest.fixture()
def run(tmp_path, monkeypatch):
    """A Rust supervisor that starts with the voice it speaks itself."""
    skip_unless_available("rust")
    started = []

    def make(*options):
        folder = tmp_path / f"s{len(started)}"
        voice = make_voice(folder / "a-voice", folder / "state")
        sup = start("rust", folder, monkeypatch, worker=options, checkpoint=voice, voice=voice, timings=TIMINGS)
        started.append(sup)
        return sup

    yield make
    for sup in started:
        sup.stop()


def ready(sup):
    return wait_for(lambda: (lambda h: h if h and h["state"] == "ready" else None)(sup.health()), 30, "the voice")


def log_of(sup) -> str:
    return (sup.state_dir / "qwen.log").read_text(encoding="utf-8")


def test_a_line_goes_through_the_server_to_the_worker_and_back(run):
    sup = run("--stub-speed", "20")
    h = ready(sup)
    assert h["backend"] == "sovits-v2pro (stub)" and h["model_id"] == "sovits-v2pro"
    argv = sup.worker_argv()
    assert os.path.samefile(argv[0], rust_exe()) and argv[1] == "--voice-worker"
    status, voice, seconds, ended = speak(sup.port, "This line is said by the exe itself.")
    assert (status, voice, ended) == (200, "qwen", True) and 2 < seconds < 3
    assert speak(sup.port, "...") == (200, "qwen", 0, True)
    wait_for(lambda: sup.health()["lines"] == 2, 5, "the worker's own count")  # as of the server's last look
    assert sup.health()["lines_by_voice"]["qwen"] == 2


def test_health_has_the_keys_of_the_python_worker(run):
    """The keys are the server's public API: the window, the Setup Guide and the installer read them."""
    sup = run()
    ready(sup)
    ours = json.loads(call(sup.worker_port, "GET", "/health")[2])
    assert list(ours) == list(Service(StubBackend(), LexiconFile(None)).health())


def test_a_line_that_wow_no_longer_wants_stops_at_the_next_token(run):
    sup = run("--stub-speed", "1")
    ready(sup)
    text = "This line would go on for a very long time if anyone still wanted to hear it. " * 4  # 22 s
    body = json.dumps({"text": text, "rate": 0}).encode()
    sock = socket.create_connection(("127.0.0.1", sup.port), timeout=10)
    sock.sendall(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                 + f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    assert b"200 OK" in sock.recv(4096)
    hung_up = time.monotonic()
    sock.close()
    wait_for(lambda: "stopped by the client" in log_of(sup), 5, "the line to stop")
    assert time.monotonic() - hung_up < 2
    # The voice is free: the next line does not wait for the rest of that one.
    asked = time.monotonic()
    assert speak(sup.port, "Next.")[1:] == ("qwen", 0.4, True)
    assert time.monotonic() - asked < 2
    wait_for(lambda: sup.health()["lines"] == 1, 5, "the one line that was said")
    assert sup.worker_starts == 1


def test_the_worker_ends_with_the_server(run):
    sup = run()
    ready(sup)
    pid = sup.worker_pid
    kill_pid(sup.proc.pid)  # killed, so it cannot end the worker itself
    sup.proc.wait(10)
    wait_for(lambda: not pid_alive(pid), 10, "the worker to end")


def test_a_failed_load_is_told_and_a_fresh_worker_started(run):
    sup = run("--stub-fail")
    h = wait_for(lambda: (lambda x: x if x and x["state"] == "error" else None)(sup.health()), 20, "the load to fail")
    assert "told to fail" in h["error"]
    wait_for(lambda: sup.worker_starts >= 2, 20, "a second worker")
    assert "exit code 3" in sup.log_text()


def test_the_program_follows_the_model_that_is_picked(tmp_path, monkeypatch):
    skip_unless_available("rust")
    kit = _make_fake_model(tmp_path / "bundled" / "Qwen--Qwen3-TTS-12Hz-1.7B-Base", "qwen-1.7b")
    (kit / "config.json").write_text('{"model_type": "qwen3_tts", "tts_model_type": "base"}', encoding="ascii")
    options = ("--stub", "--stub-speed", "20", "--ref-text", "Hello there.")
    sup = start("rust", tmp_path, monkeypatch, worker=options, checkpoint=kit, voice=make_voice(tmp_path / "a-voice"),
                timings=TIMINGS)
    try:
        assert ready(sup)["backend"] == "stub"  # Python's
        before = sup.worker_argv()
        for model, backend in (("sovits-v2pro", "sovits-v2pro (stub)"), ("qwen-1.7b", "stub")):
            assert sup.post("/model", {"id": model})[1]["action"] == "switched"
            wait_for(lambda: (lambda h: (h.get("state"), h.get("backend")))(sup.health() or {}) == ("ready", backend),
                     30, backend)
            assert speak(sup.port, "Who is this?")[1:] == ("qwen", pytest.approx(0.9, abs=0.2), True)
            argv = sup.worker_argv()
            assert ("--voice-worker" in argv) == (model == "sovits-v2pro") != ("--worker" in argv)
            for option in options:
                assert option in argv
        assert argv[:3] == before[:3]
        assert [m["id"] for m in sup.get("/models")[1]["models"] if m["active"]] == ["qwen-1.7b"]
    finally:
        sup.stop()


def test_the_key_comes_from_the_environment_and_is_not_logged(tmp_path):
    """As with the Python worker: no other account can read the environment, but a command line anyone can."""
    skip_unless_available("rust")
    with socket.socket() as free:
        free.bind(("127.0.0.1", 0))
        port = free.getsockname()[1]
    key = "secret-of-this-start"
    env = dict(os.environ, KAFKA_TTS_WORKER_KEY=key, LOCALAPPDATA=str(tmp_path))
    proc = subprocess.Popen([str(rust_exe()), "--voice-worker", "--port", str(port), "--log", str(tmp_path / "qwen.log")],
                            env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def ask(headers, path="/health", body=None):
        return call(port, "POST" if body else "GET", path, body, headers)

    def listening():
        assert proc.poll() is None, "the worker ended"
        try:
            return ask({})
        except OSError:
            return None

    try:
        assert wait_for(listening, 20, "the worker to listen")[0] == 403
        assert ask({"X-Kafka-Key": key + "x"}, "/speak", {"text": "Hello."})[0] == 403
        wait_for(lambda: b'"ready"' in ask({"X-Kafka-Key": key})[2], 10, "the voice")
        status, _, sound = ask({"X-Kafka-Key": key}, "/speak", {"text": "Hello."})
        assert status == 200 and sound.endswith(struct.pack("<I", 0)) and len(sound) > 1000
    finally:
        proc.kill()
        proc.wait()
    assert key not in (tmp_path / "qwen.log").read_text(encoding="utf-8")


@pytest.mark.parametrize("options", [(), ("--port", "none")], ids=["no-port", "bad-port"])
def test_bad_options_end_it_with_code_2(tmp_path, options):
    skip_unless_available("rust")
    env = dict(os.environ, LOCALAPPDATA=str(tmp_path))
    done = subprocess.run([str(rust_exe()), "--voice-worker", *options, "--log", str(tmp_path / "qwen.log")],
                          env=env, timeout=20)
    assert done.returncode == 2
