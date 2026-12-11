"""The supervisor: Kafka's Piper voice speaks whenever Qwen3-TTS cannot, and the Qwen3-TTS worker (a
real child process, the stub backend) is started again when it stops, without the port going down."""

import http.client
import json
import os
import socket
import struct
import sys
import threading
import time
from pathlib import Path

import pytest

from kafkatts import supervisor
from kafkatts.supervisor import FrameEnd, PiperFallback, Supervisor, Worker, make_supervisor_server, worker_command
from kafkatts.textnorm import LexiconFile

ROOT = Path(__file__).resolve().parents[2]
SERVER = ROOT / "server" / "kafka_server.py"
VOICE = ROOT / "piper" / "en_US-kafka-medium.onnx"

try:
    supervisor._import_piper()
    HAVE_PIPER = VOICE.is_file()
except ImportError:
    HAVE_PIPER = False
need_piper = pytest.mark.skipif(not HAVE_PIPER and not os.environ.get("KAFKA_TTS_REQUIRE_PIPER"),
                                reason="piper-tts or the voice is missing")


def speak(port, text, rate=0):
    """Returns (status, voice header, seconds of audio, whether the end frame came)."""
    body = json.dumps({"text": text, "rate": rate}).encode()
    sock = socket.create_connection(("127.0.0.1", port), timeout=30)
    sock.sendall(f"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {len(body)}\r\n\r\n".encode() + body)
    data = b""
    while True:
        chunk = sock.recv(65536)
        if not chunk:
            break
        data += chunk
    sock.close()
    head, _, rest = data.partition(b"\r\n\r\n")
    lines = head.decode().split("\r\n")
    headers = {k.lower(): v.strip() for k, v in (line.split(":", 1) for line in lines[1:])}
    samples, pos, ended = 0, 0, False
    while pos + 4 <= len(rest):
        (n,) = struct.unpack_from("<I", rest, pos)
        pos += 4
        if n == 0:
            ended = True
            break
        samples += n // 2
        pos += n
    return int(lines[0].split()[1]), headers.get("x-kafka-voice"), samples / 24000, ended


def health(port):
    return supervisor.get_health(port, timeout=5)


def wait_for(check, seconds, what):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        value = check()
        if value:
            return value
        time.sleep(0.2)
    raise AssertionError(f"timed out waiting for {what}")


@pytest.fixture()
def run(tmp_path, monkeypatch):
    monkeypatch.setattr(supervisor, "POLL_S", 0.2)
    monkeypatch.setattr(supervisor, "RESTART_AGAIN_S", 0.5)
    monkeypatch.setattr(supervisor, "RESTART_FIRST_S", 0.5)
    started = []

    def start(*stub_options, piper=True):
        command = [sys.executable, str(SERVER), "--worker", "--stub", "--stub-speed", "20",
                   "--log", str(tmp_path / "qwen.log"), *stub_options]
        sup = Supervisor(Worker(command, cwd=str(SERVER.parent)),
                         PiperFallback(str(VOICE) if piper else None), LexiconFile(tmp_path / "lexicon.txt"))
        server = make_supervisor_server(sup, "127.0.0.1", 0)
        threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
        sup.start()
        started.append((sup, server))
        return server.server_address[1], sup

    yield start
    for sup, server in started:
        sup.worker.stop()
        server.shutdown()
        server.server_close()


@need_piper
def test_piper_speaks_while_qwen_loads_then_qwen_takes_over(run):
    port, sup = run("--stub-load-s", "12")   # long enough that Piper is surely ready first, on a busy runner too
    wait_for(lambda: sup.piper.state == "ready", 30, "Piper")
    h = health(port)
    assert h["state"] == "loading" and h["voice"] == "piper"
    status, voice, seconds, ended = speak(port, "Hello Louis, Qwen is still loading.")
    assert (status, voice, ended) == (200, "piper", True)
    assert 1.0 < seconds < 6.0
    assert health(port)["loading_s"] is not None  # Test Kafka Voice counts down with it
    wait_for(lambda: health(port)["state"] == "ready", 40, "Qwen (stub) ready")
    assert health(port)["last_load_s"] is not None
    status, voice, seconds, ended = speak(port, "Now Qwen says this.")
    assert (status, voice, ended) == (200, "qwen", True)
    h = health(port)
    assert h["voice"] == "qwen" and h["lines_by_voice"] == {"qwen": 1, "piper": 1}
    assert h["last_line"]["voice"] == "qwen"


@need_piper
def test_rate_makes_piper_faster(run):
    port, sup = run("--stub-load-s", "60")
    wait_for(lambda: sup.piper.state == "ready", 30, "Piper")
    _, _, normal, _ = speak(port, "The quick brown fox jumps over the lazy dog.")
    _, _, fast, _ = speak(port, "The quick brown fox jumps over the lazy dog.", rate=10)
    assert fast < normal * 0.7


@need_piper
def test_a_failed_load_leaves_piper_speaking_and_the_worker_is_started_again(run):
    port, sup = run("--stub-fail")
    wait_for(lambda: sup.piper.state == "ready", 30, "Piper")
    h = wait_for(lambda: (lambda x: x if x and x["state"] == "error" else None)(health(port)), 30, "the load to fail")
    assert "told to fail" in h["error"]
    status, voice, _, ended = speak(port, "Qwen failed, Piper speaks.")
    assert (status, voice, ended) == (200, "piper", True)
    # The worker exits 15 s after the failed load (httpd.EXIT_AFTER_FAILURE_S) and is started again.
    wait_for(lambda: sup.worker.starts >= 2, 40, "a second worker")
    assert "exit code 3" in (sup.worker.last_error or "") or sup.worker.proc is not None
    status, voice, _, ended = speak(port, "Still Piper.")
    assert (status, voice, ended) == (200, "piper", True)


@need_piper
def test_a_killed_worker_is_replaced_and_lines_go_on(run):
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready" and sup.piper.state == "ready", 30, "Qwen (stub) and Piper ready")
    first = sup.worker.proc.pid
    sup.worker.proc.kill()
    status, voice, _, ended = speak(port, "The worker died just now.")
    assert status == 200 and ended and voice in ("piper", "qwen")
    wait_for(lambda: sup.worker.proc is not None and sup.worker.proc.pid != first and health(port)["state"] == "ready",
             30, "a new worker ready")
    assert speak(port, "Back on Qwen.")[1] == "qwen"


def post_json(port, path, body):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("POST", path, body=json.dumps(body).encode(), headers={"Content-Type": "application/json"})
        return json.loads(conn.getresponse().read())
    finally:
        conn.close()


def test_free_vram_ends_the_worker_until_the_next_line(run):
    """Dropping the model alone leaves the worker's CUDA context (400-500 MB) and PyTorch's RAM: Free
    VRAM now ends the whole process, and nothing starts it again until a line comes."""
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    proc, starts = sup.worker.proc, sup.worker.starts
    assert post_json(port, "/unload", {}) == {"ok": True, "state": "unloaded", "ended_pid": proc.pid}
    assert proc.poll() is not None
    time.sleep(1.0)  # five watch ticks: a stopped worker would be started again by now
    h = health(port)
    assert (h["state"], h["parked"], h["error"]) == ("idle", True, None)
    assert sup.worker.proc is None and sup.worker.starts == starts
    assert post_json(port, "/unload", {})["ended_pid"] is None  # again: nothing left to end

    speak(port, "Wake up.")  # Piper says this one (without Piper the bridge's Windows voice does)
    wait_for(lambda: health(port)["state"] == "ready", 30, "a new worker ready")
    assert sup.worker.proc.pid != proc.pid and sup.worker.starts == starts + 1
    assert speak(port, "Back on Qwen.")[1] == "qwen"


def test_a_worker_that_unloaded_after_its_idle_time_is_ended_too(run):
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    proc = sup.worker.proc
    # What the worker does by itself once the idle time has passed (httpd.Service._watch). The supervisor can
    # see "unloaded" in the worker's health and end it before this reply is fully written: a cut reply is fine.
    try:
        assert post_json(sup.worker.port, "/unload", {})["state"] == "unloaded"
    except (http.client.IncompleteRead, ConnectionError):
        pass
    wait_for(lambda: proc.poll() is not None and sup.worker.parked, 15, "the idle worker to be ended")
    assert health(port)["state"] == "idle"


def test_an_idle_worker_a_line_just_reached_is_left_to_load(run):
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    assert speak(port, "One line.")[1] == "qwen"
    proc = sup.worker.proc
    post_json(sup.worker.port, "/unload", {})
    time.sleep(1.0)
    assert sup.worker.proc is proc and proc.poll() is None and not sup.worker.parked


def test_a_parked_worker_starts_again_for_a_new_model_but_not_for_new_voice_settings(tmp_path):
    worker = Worker([sys.executable, "-c", "pass"])
    worker.park("test")
    worker.replace_argv([sys.executable, "-c", "pass", "--seed", "7"])  # what a stability change does
    assert worker.parked and worker.next_start == 0.0
    worker.tick()
    assert worker.proc is None and worker.health()["state"] == "idle"
    assert worker.unpark("a model was picked") and not worker.parked
    assert not worker.unpark("again")


def test_without_piper_lines_wait_for_qwen(run):
    port, sup = run("--stub-load-s", "60", piper=False)
    wait_for(lambda: health(port) is not None, 10, "the port")
    status, _, _, _ = speak(port, "Nobody can say this yet.")
    assert status == 503  # the bridge then uses its Windows fallback voice
    assert health(port)["piper"]["state"] == "off"


def test_a_worker_that_dies_at_once_is_started_again_later_and_later(tmp_path, monkeypatch):
    monkeypatch.setattr(supervisor, "RESTART_FIRST_S", 10.0)
    w = Worker([sys.executable, "-c", "raise SystemExit(7)"])
    w.start()
    w.proc.wait(10)
    w.tick()
    # next_start is (the tick's clock) + wait; Windows' clock can read the same again just after, and then the
    # float sum minus that reading is a hair over the wait (20.000000000000004), so allow a microsecond over
    first_wait = w.next_start - time.monotonic()
    assert 8 < first_wait <= 10 + 1e-6 and "exit code 7" in w.last_error
    assert w.health()["state"] == "error" and "starting it again in" in w.health()["error"]
    w.next_start = 0
    w.tick()   # starts it
    w.proc.wait(10)
    w.tick()
    assert 18 < w.next_start - time.monotonic() <= 20 + 1e-6


def test_worker_command_drops_the_supervisors_options():
    argv = ["--checkpoint", "C:\\m", "--piper", "p.onnx", "--port", "41729", "--log=x.log", "--ref-audio", "r.wav"]
    assert worker_command(argv, "kafka_server.py", "pythonw.exe") == [
        "pythonw.exe", "kafka_server.py", "--worker", "--checkpoint", "C:\\m", "--ref-audio", "r.wav"]


def test_frame_end_is_found_across_chunks():
    data = struct.pack("<I", 3) + b"abc" + struct.pack("<I", 2) + b"de" + struct.pack("<I", 0)
    for cut in range(len(data)):
        end = FrameEnd()
        end.feed(data[:cut])
        assert not end.done
        end.feed(data[cut:])
        assert end.done


def test_resample_keeps_the_length_in_time():
    import numpy as np
    out = supervisor.resample(np.zeros(22050, dtype=np.float32), 22050)
    assert abs(len(out) - 24000) <= 1


class _StalledWorker:
    """A worker that answers 200 and then gives its audio only after `delay` seconds."""

    def __init__(self, delay):
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

        class H(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *a):
                pass

            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                self.send_response(200)
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.flush()
                time.sleep(delay)
                try:
                    self.wfile.write(struct.pack("<I", 4) + b"\0\0\0\0" + struct.pack("<I", 0))
                except OSError:
                    pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()


class _Alive:
    pid = 1
    killed = False

    def poll(self):
        return None

    def kill(self):
        self.killed = True


@need_piper
def test_a_worker_with_no_audio_in_time_leaves_the_line_to_piper_before_the_bridge_gives_up(tmp_path):
    fake = _StalledWorker(delay=20)
    w = Worker(["unused"])
    w.proc, w.port, w.snapshot = _Alive(), fake.server.server_address[1], {"state": "ready"}
    piper = PiperFallback(str(VOICE))
    piper.load()
    sup = Supervisor(w, piper, LexiconFile(tmp_path / "lexicon.txt"))
    server = make_supervisor_server(sup, "127.0.0.1", 0)
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
        for n in range(supervisor.SLOW_LINES_TO_RESTART):
            started = time.monotonic()
            status, voice, seconds, ended = speak(server.server_address[1], "Hello there.")
            assert (status, voice, ended) == (200, "piper", True) and seconds > 0.3
            assert time.monotonic() - started < 6.0  # the bridge's FirstAudioMs
        assert w.proc.killed  # three slow lines in a row: the stuck worker is ended
    finally:
        server.shutdown()
        server.server_close()
        fake.server.shutdown()


def test_a_worker_that_resets_while_taking_a_line_does_not_leave_the_caller_waiting(tmp_path, monkeypatch):
    """On Windows a worker killed a moment ago can still accept the connection and then reset it while the
    line goes over. That is the worker failing, not the bridge hanging up: the caller must get an answer."""
    real_connect = socket.create_connection

    class ResettingWorker:
        def sendall(self, _data):
            raise ConnectionResetError(10054, "An existing connection was forcibly closed by the remote host")

        def close(self):
            pass

    class Alive:
        pid = 1

        def poll(self):
            return None

    worker = Worker([sys.executable, "-c", "pass"])
    worker.port = 1  # never dialled for real: the fake below answers for it
    worker.proc, worker.snapshot = Alive(), {"state": "ready"}
    monkeypatch.setattr(supervisor.socket, "create_connection",
                        lambda address, *a, **k: ResettingWorker() if address[1] == worker.port else real_connect(address, *a, **k))
    sup = Supervisor(worker, PiperFallback(None), LexiconFile(tmp_path / "lexicon.txt"))
    server = make_supervisor_server(sup, "127.0.0.1", 0)
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    try:
        body = json.dumps({"text": "The worker died just now.", "rate": 0}).encode()
        sock = real_connect(("127.0.0.1", server.server_address[1]), timeout=5)
        sock.sendall(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                     + f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
        reply = sock.recv(65536)  # before the fix: nothing came, and this timed out
        sock.close()
        assert reply.startswith(b"HTTP/1.1 503"), reply[:80]
    finally:
        server.shutdown()
        server.server_close()


@need_piper
def test_piper_says_ready_only_after_its_warm_up_line(monkeypatch):
    """The bridge speaks the moment /health shows Piper ready and waits 3 s for first audio (sapi_smoke.ps1). A slow
    PC's first synthesis (onnxruntime's set-up) once took 2 s, and Piper said 'ready' before that warm-up: the first
    real line queued behind it and the bridge gave up. Here the first synthesis is made 2.5 s slow."""
    real_import = supervisor._import_piper

    def slow_first_synthesis():
        piper = real_import()
        real_load = piper.PiperVoice.load

        class Voice:
            def __init__(self, voice):
                self._voice, self._cold = voice, True

            def __getattr__(self, name):
                return getattr(self._voice, name)

            def synthesize(self, *args, **kwargs):
                if self._cold:
                    self._cold = False
                    time.sleep(2.5)
                yield from self._voice.synthesize(*args, **kwargs)

        class Piper:
            SynthesisConfig = piper.SynthesisConfig

            class PiperVoice:
                @staticmethod
                def load(*args, **kwargs):
                    return Voice(real_load(*args, **kwargs))

        return Piper

    monkeypatch.setattr(supervisor, "_import_piper", slow_first_synthesis)
    piper = PiperFallback(str(VOICE))
    loader = threading.Thread(target=piper.load, daemon=True)
    loader.start()
    deadline = time.monotonic() + 60
    while piper.state not in ("ready", "error") and time.monotonic() < deadline:
        time.sleep(0.01)
    assert piper.state == "ready", piper.error
    asked, first = time.monotonic(), []
    piper.say("Piper speaks while Qwen loads.", 1.0, lambda _pcm: first or first.append(time.monotonic()))
    loader.join(30)
    assert first and first[0] - asked < 1.0, "the first line waited behind Piper's warm-up"


class _Ending:
    """A worker process that ends when told to."""
    pid = 4242

    def __init__(self):
        self.ended = False

    def poll(self):
        return 1 if self.ended else None

    def kill(self):
        self.ended = True

    def wait(self, timeout=None):
        return 1


@pytest.mark.parametrize("before", [None, b"2 1700000000 logon\n"])
def test_a_worker_ended_on_purpose_while_it_loads_leaves_no_failed_try(tmp_path, before):
    """The worker notes a load try as it starts loading and clears it only after a good load. Free VRAM
    now (or a model pick) during a load is not a failed load: the next worker must not wait minutes."""
    record = tmp_path / "restarts.txt"
    if before is not None:
        record.write_bytes(before)
    worker = Worker([sys.executable, "-c", "pass"], restarts_file=record)
    worker.tries_before = before            # what start() read before the process ran
    worker.proc = _Ending()
    record.write_text("3 1700000100 logon\n")  # the worker started loading: one more try noted
    assert worker.park("Free VRAM now") == 4242
    assert (record.read_bytes() if record.exists() else None) == before


def test_a_worker_that_loaded_keeps_its_cleared_record_when_ended(tmp_path):
    record = tmp_path / "restarts.txt"
    worker = Worker([sys.executable, "-c", "pass"], restarts_file=record)
    worker.tries_before = b"1 1700000000 logon\n"
    worker.proc, worker.ever_ready = _Ending(), True   # the good load deleted the record
    worker.park("Free VRAM now")
    assert not record.exists()


def test_the_idle_watch_does_not_park_a_worker_that_was_replaced_or_sent_a_line(tmp_path):
    worker = Worker([sys.executable, "-c", "pass"])
    old, new = _Ending(), _Ending()
    worker.proc = new                       # a model pick swapped it after the watch looked
    assert worker.park("idle", idle=old) is None and not worker.parked and not new.ended
    worker.line_came()                      # a line just came
    assert worker.park("idle", idle=new) is None and not worker.parked
