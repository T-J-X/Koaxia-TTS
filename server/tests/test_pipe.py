"""R2: the Rust supervisor with `Transport` pipe (Windows). Every route goes over the named pipe, one /speak after
another on the same open pipe, TCP answers only GET /health, and the model worker's port nobody but the supervisor.
One server per user, and one also when another account has the port.
The bridge's side has its own tests (bridge/src/pipe.rs), and bridge/tests/sapi_pipe.ps1 runs the two together with
the files players get; the pipe's security (only this user, first instance, no remote clients) is tested in
app/core/src/win/pipe.rs. The Python supervisor has no pipe: these run only against the Rust one.
"""

from __future__ import annotations

import json
import os
import struct
import subprocess
import sys

import pytest

from kafka_server import PLACE_TAKEN
from supervisors import LEXICON, SERVER, SERVER_DIR, call, make_voice, rust_exe, skip_unless_available, start, wait_for

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="named pipes are Windows only")


def read_exact(pipe, n: int) -> bytes:
    out = b""
    while len(out) < n:
        chunk = pipe.read(n - len(out))
        if not chunk:
            raise EOFError(f"the pipe ended after {len(out)} of {n} bytes")
        out += chunk
    return out


def read_head(pipe) -> tuple[int, dict]:
    raw = b""
    while not raw.endswith(b"\r\n\r\n"):
        raw += read_exact(pipe, 1)
    lines = raw.decode("latin-1").split("\r\n")
    headers = {}
    for line in lines[1:]:
        if ":" in line:
            name, value = line.split(":", 1)
            headers[name.strip().lower()] = value.strip()
    return int(lines[0].split()[1]), headers


def speak(pipe, text: str, connection: str = "keep-alive") -> tuple[int, dict, int]:
    """One /speak on an open pipe: (status, headers, samples); the frames are read to their end frame."""
    body = json.dumps({"text": text, "rate": 0}).encode()
    pipe.write(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1:41729\r\nContent-Type: application/json\r\n"
               b"Content-Length: %d\r\nConnection: %s\r\n\r\n%s" % (len(body), connection.encode(), body))
    status, headers = read_head(pipe)
    samples = 0
    if status == 200:
        while True:
            (length,) = struct.unpack("<I", read_exact(pipe, 4))
            if length == 0:
                break
            read_exact(pipe, length)
            samples += length // 2
    return status, headers, samples


@pytest.mark.parametrize("own_voice", [False, True], ids=["python-worker", "own-worker"])
def test_everything_goes_over_the_pipe_and_tcp_answers_only_health(tmp_path, monkeypatch, own_voice):
    name = rf"\\.\pipe\KafkaTTS-test-{os.getpid()}"
    monkeypatch.setenv("KAFKA_TTS_TEST_TRANSPORT", "pipe")
    monkeypatch.setenv("KAFKA_TTS_TEST_PIPE", name)
    if own_voice:
        voice = make_voice(tmp_path / "a-voice", tmp_path / "state")
        sup = start("rust", tmp_path, monkeypatch, worker=("--stub-speed", "20"), checkpoint=voice, voice=voice)
    else:
        sup = start("rust", tmp_path, monkeypatch)
    try:
        port = sup.port
        wait_for(lambda: (sup.health() or {}).get("state") == "ready", 60, "the stub worker over TCP /health")
        # TCP: /health yes, anything else no
        status, _, _ = call(port, "GET", "/models")
        assert status == 403
        status, _, _ = call(port, "POST", "/speak", {"text": "hi"})
        assert status == 403
        assert "over its pipe" in sup.log_text()
        # The model worker behind it has a port too: it answers only the server that started it
        assert sup.worker_port and sup.worker_port != port
        for method, path, body in (("GET", "/health", None), ("POST", "/speak", {"text": "hi"}),
                                   ("POST", "/voice-settings", {"seed": 7}), ("POST", "/unload", {})):
            assert call(sup.worker_port, method, path, body)[0] == 403, path

        # The pipe: a JSON route, then two lines on one open pipe
        with open(name, "r+b", buffering=0) as pipe:
            pipe.write(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            status, headers = read_head(pipe)
            assert status == 200 and headers["connection"] == "close"
            health = json.loads(read_exact(pipe, int(headers["content-length"])))
            assert health["state"] == "ready"
        with open(name, "r+b", buffering=0) as pipe:
            for text in ("Hello Yourname.", "And again, on the same pipe."):
                status, headers, samples = speak(pipe, text)
                assert (status, headers["connection"], headers["x-kafka-voice"]) == (200, "keep-alive", "qwen")
                assert samples > 0
        # A client that asks to close gets the close after its line
        with open(name, "r+b", buffering=0) as pipe:
            status, headers, samples = speak(pipe, "Just this one.", connection="close")
            assert (status, headers["connection"]) == (200, "close") and samples > 0
            assert pipe.read(1) == b""
    finally:
        sup.stop()


def health_over(name: str) -> dict:
    with open(name, "r+b", buffering=0) as pipe:
        pipe.write(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        status, headers = read_head(pipe)
        assert status == 200
        return json.loads(read_exact(pipe, int(headers["content-length"])))


def run_server(folder, port: int):
    """The Rust server on `port` by hand (supervisors.start waits for it to listen there): (process, its log)."""
    skip_unless_available("rust")
    folder.mkdir()
    log = folder / "server.log"
    exe = rust_exe()
    command = [str(exe), *([] if "kafka_supervisor" in exe.name else ["--server"]), "--python", sys.executable,
               str(SERVER), "--stub", "--port", str(port), "--log", str(log), "--lexicon", str(LEXICON)]
    return subprocess.Popen(command, cwd=str(SERVER_DIR), env=dict(os.environ, LOCALAPPDATA=str(folder)),
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL), log


def test_one_server_per_user_and_one_also_without_the_port(tmp_path, monkeypatch):
    name = rf"\\.\pipe\KafkaTTS-test-port-{os.getpid()}"
    monkeypatch.setenv("KAFKA_TTS_TEST_TRANSPORT", "pipe")
    monkeypatch.setenv("KAFKA_TTS_TEST_PIPE", name)
    # Port 135 stands for a port that another account's server has: on every PC a Windows service listens there
    first, log = run_server(tmp_path / "first", 135)
    try:
        def ready():
            assert first.poll() is None, log.read_text(encoding="utf-8")
            try:
                return health_over(name)["state"] == "ready"
            except FileNotFoundError:
                return False
        wait_for(ready, 60, "the server over its pipe")
        text = log.read_text(encoding="utf-8")
        assert "another account has it. The TTS server runs without it, over its pipe" in text
        assert "listening on" not in text
        assert "for this user; without the port" in text
        # A second server of this user does not join it, whatever port it asks for, and no Python one is to replace it
        second, second_log = run_server(tmp_path / "second", 0)
        assert second.wait(30) == PLACE_TAKEN
        assert "this user's server is running already" in second_log.read_text(encoding="utf-8")
        assert health_over(name)["state"] == "ready"
    finally:
        first.kill()
        first.wait(10)


def test_a_server_of_this_user_on_the_port_is_not_doubled(tmp_path, monkeypatch):
    """Started before the setting said pipe, it serves the port alone: a second one with the pipe would load the model
    a second time. (The app and Quit end the first; what the voice or the task starts must not run beside it.)"""
    monkeypatch.setenv("KAFKA_TTS_TEST_TRANSPORT", "http")
    sup = start("rust", tmp_path, monkeypatch)
    try:
        monkeypatch.setenv("KAFKA_TTS_TEST_TRANSPORT", "pipe")
        monkeypatch.setenv("KAFKA_TTS_TEST_PIPE", rf"\\.\pipe\KafkaTTS-test-double-{os.getpid()}")
        second, log = run_server(tmp_path / "second", sup.port)
        assert second.wait(30) == PLACE_TAKEN
        assert "is the server already running?" in log.read_text(encoding="utf-8")
    finally:
        sup.stop()
