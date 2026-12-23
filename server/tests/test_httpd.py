"""The HTTP protocol end to end, with the stub backend on a real socket."""

import http.client
import json
import os
import socket
import struct
import subprocess
import sys
import threading
import time
from pathlib import Path

import numpy as np
import pytest

from kafkatts.backends import Backend, StubBackend
from kafkatts import backends
from kafkatts import httpd
from kafkatts.httpd import Service, earlier_failed_tries, gpu_lost, make_server, note_load_try, retry_wait
from kafkatts.textnorm import LexiconFile


@pytest.fixture(autouse=True)
def no_logon_session(monkeypatch):
    # Records written by these tests carry no logon session; on Windows the real one would not match.
    monkeypatch.setattr(httpd, "windows_session", lambda: ("", None))


@pytest.fixture()
def serve(tmp_path):
    servers = []

    def start(backend: Backend, lexicon_text: str = "Yourname = Your Name\n", **service_options):
        path = tmp_path / "lexicon.txt"
        path.write_text(lexicon_text, encoding="utf-8")
        service = Service(backend, LexiconFile(path), **service_options)
        server = make_server(service, "127.0.0.1", 0)
        threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
        servers.append(server)
        return server.server_address[1], service

    yield start
    for server in servers:
        server.shutdown()
        server.server_close()


def request(port, method, path, body=None):
    sock = socket.create_connection(("127.0.0.1", port), timeout=10)
    data = json.dumps(body).encode() if body is not None else b""
    head = f"{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {len(data)}\r\n"
    if body is not None:
        head += "Content-Type: application/json\r\n"
    sock.sendall(head.encode() + b"\r\n" + data)
    return sock


def read_response(sock):
    buf = b""
    while b"\r\n\r\n" not in buf:
        chunk = sock.recv(4096)
        if not chunk:
            break
        buf += chunk
    head, _, rest = buf.partition(b"\r\n\r\n")
    lines = head.decode().split("\r\n")
    status = int(lines[0].split()[1])
    headers = {k.lower(): v.strip() for k, v in (line.split(":", 1) for line in lines[1:])}
    return status, headers, rest


def read_all(sock, rest):
    data = rest
    while True:
        chunk = sock.recv(65536)
        if not chunk:
            return data
        data += chunk


def parse_frames(body):
    frames, pos, ended = [], 0, False
    while pos + 4 <= len(body):
        (n,) = struct.unpack_from("<I", body, pos)
        pos += 4
        if n == 0:
            ended = True
            break
        frames.append(body[pos:pos + n])
        pos += n
    return frames, ended


def wait_ready(backend):
    for _ in range(100):
        if backend.state == "ready":
            return
        time.sleep(0.02)
    raise AssertionError(backend.state)


def test_health_and_speak_stream(serve):
    backend = StubBackend(speed=50.0, first_delay=0.0)
    backend.ensure_loaded(background=False)
    port, service = serve(backend)
    status, headers, rest = read_response(request(port, "GET", "/health"))
    assert status == 200
    sock = request(port, "POST", "/speak", {"text": "Hello Yourname, this is a test.", "rate": 0})
    status, headers, rest = read_response(sock)
    assert status == 200
    assert headers["x-sample-rate"] == "24000"
    frames, ended = parse_frames(read_all(sock, rest))
    assert ended and len(frames) > 2
    samples = sum(len(f) for f in frames) // 2
    assert samples == pytest.approx(24000 * len("Hello Your Name, this is a test.") / 14.0, rel=0.25)
    assert service.lines == 1


def test_rate_shortens_audio(serve):
    backend = StubBackend(speed=50.0, first_delay=0.0)
    backend.ensure_loaded(background=False)
    port, _ = serve(backend)
    lengths = {}
    for rate in (0, 10):
        sock = request(port, "POST", "/speak", {"text": "A line of about forty characters here.", "rate": rate})
        _, _, rest = read_response(sock)
        frames, ended = parse_frames(read_all(sock, rest))
        assert ended
        lengths[rate] = sum(len(f) for f in frames)
    assert lengths[10] == pytest.approx(lengths[0] / 2.5, rel=0.02)


def test_long_audio_goes_out_as_frames_of_half_a_second():
    pcm = (bytes(range(250)) * 1000)[:httpd.MAX_FRAME_BYTES * 5 // 2]  # two whole frames and half of one
    body = httpd.frames(pcm) + httpd.END
    frames, ended = parse_frames(body)
    assert ended and b"".join(frames) == pcm
    assert [len(f) for f in frames] == [httpd.MAX_FRAME_BYTES, httpd.MAX_FRAME_BYTES, len(pcm) - 2 * httpd.MAX_FRAME_BYTES]
    assert httpd.frames(b"") == b""  # no samples, no frame: an empty one would end the line


class WholeSentenceBackend(Backend):
    """Says each sentence in one emit at the end, as an engine that cannot stream does (docs/ADD_AN_ENGINE.md)."""
    name = "whole sentence"

    def load(self) -> None:
        pass

    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None) -> dict:
        emit(np.full(3 * 24000, 0.25, dtype=np.float32))
        return {"frames": 3 * 12, "first_audio_ms": 0, "stopped": True, "speed": 1.0}


def test_a_sentence_said_at_once_is_sent_in_small_frames(serve):
    # At SAPI's slowest rate a whole sentence said at once can pass the bridge's 4 MiB frame limit
    # (bridge/src/client.rs MAX_FRAME): the worker splits it.
    backend = WholeSentenceBackend()
    backend.ensure_loaded(background=False)
    port, _ = serve(backend)
    sock = request(port, "POST", "/speak", {"text": "One sentence, said at once.", "rate": -10})
    status, _, rest = read_response(sock)
    frames, ended = parse_frames(read_all(sock, rest))
    assert status == 200 and ended
    assert max(len(f) for f in frames) <= httpd.MAX_FRAME_BYTES
    assert sum(len(f) for f in frames) // 2 > 3 * 24000 * 2  # stretched to the slow rate, none lost


def test_a_line_the_supervisor_cleaned_is_said_as_given(serve, monkeypatch):
    """The supervisor applies the lexicon once for every voice and sends the line with "clean": true; the
    worker then says it as given. A worker run on its own (no "clean") still cleans the line itself."""
    backend = StubBackend(speed=50.0, first_delay=0.0)
    backend.ensure_loaded(background=False)
    port, service = serve(backend, "ty = thank you\n")
    said = []
    real = service.speak
    monkeypatch.setattr(service, "speak", lambda *a, **k: said.append(real(*a, **k)["text"]) or {})
    for body in ({"text": "ty |cffff0000all|r", "rate": 0},
                 {"text": "ty all", "rate": 0, "clean": True},
                 {"text": "ty all", "rate": 0, "clean": "yes"}):
        sock = request(port, "POST", "/speak", body)
        _, _, rest = read_response(sock)
        assert parse_frames(read_all(sock, rest))[1]
    assert said == ["thank you all", "ty all", "thank you all"]


def test_empty_text_ends_at_once(serve):
    backend = StubBackend(speed=50.0)
    backend.ensure_loaded(background=False)
    port, _ = serve(backend)
    sock = request(port, "POST", "/speak", {"text": ":) !!!"})
    status, _, rest = read_response(sock)
    assert status == 200
    frames, ended = parse_frames(read_all(sock, rest))
    assert ended and frames == []


class SlowLoad(StubBackend):
    def load(self):
        time.sleep(0.5)


def test_503_while_loading(serve):
    backend = SlowLoad(speed=50.0)
    port, _ = serve(backend)
    backend.ensure_loaded(background=True)
    status, _, rest = read_response(request(port, "POST", "/speak", {"text": "hi"}))
    assert status == 503
    wait_ready(backend)
    status, _, _ = read_response(request(port, "POST", "/speak", {"text": "hi"}))
    assert status == 200


def test_idle_backend_loads_on_first_request(serve):
    backend = StubBackend(speed=50.0)
    port, _ = serve(backend)
    status, _, _ = read_response(request(port, "POST", "/speak", {"text": "hi"}))
    assert status == 503  # the line goes to the fallback voice, the model starts loading
    wait_ready(backend)


def test_bad_requests(serve):
    backend = StubBackend()
    backend.ensure_loaded(background=False)
    port, _ = serve(backend)
    sock = socket.create_connection(("127.0.0.1", port), timeout=5)
    sock.sendall(b"POST /speak HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 5\r\n\r\n{bad}")
    assert read_response(sock)[0] == 400
    assert read_response(request(port, "GET", "/nope"))[0] == 404
    sock = socket.create_connection(("127.0.0.1", port), timeout=5)
    sock.sendall(b"POST /speak HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 999999999\r\n\r\n")
    assert read_response(sock)[0] == 400


def test_client_hangup_stops_the_line(serve):
    said = []

    class Counting(StubBackend):
        def say(self, text, emit, playback=1.0, banked_s=0.0):
            said.append(text)
            return super().say(text, emit, playback, banked_s)

    backend = Counting(speed=5.0, first_delay=0.0)
    backend.ensure_loaded(background=False)
    port, service = serve(backend)
    text = " ".join(f"This is sentence number {i} of a long message." for i in range(8))
    sock = request(port, "POST", "/speak", {"text": text})
    read_response(sock)
    sock.close()
    time.sleep(2.0)
    assert len(said) < 8
    assert service.lines == 0
    # The server still answers afterwards.
    status, _, _ = read_response(request(port, "GET", "/health"))
    assert status == 200


def test_hangup_during_the_hold_frees_the_gpu(serve):
    seen = {}

    class Holding(StubBackend):
        """Makes frames without sending any (a slow GPU's hold), watching for the hang-up."""

        def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None):
            from kafkatts.pacing import Cancelled
            started = time.perf_counter()
            seen["max_wait_s"] = max_wait_s
            while time.perf_counter() - started < 5.0:
                if not alive():
                    seen["noticed_after"] = time.perf_counter() - started
                    raise Cancelled()
                time.sleep(0.02)
            return {"frames": 0}

    backend = Holding()
    backend.ensure_loaded(background=False)
    port, _ = serve(backend)
    sock = request(port, "POST", "/speak", {"text": "A long line that a slow GPU holds back."})
    read_response(sock)
    time.sleep(0.3)
    sock.close()
    time.sleep(1.0)
    assert seen["noticed_after"] < 0.8
    assert 4.0 < seen["max_wait_s"] <= 4.5


def test_stub_server_needs_no_torch():
    # The --stub server (CI's SAPI check, trying the bridge without a GPU) runs without torch.
    import subprocess
    import sys
    from pathlib import Path
    code = ("import sys; sys.modules['torch'] = None; "
            "import kafkatts.httpd, kafkatts.backends, kafkatts.textnorm, kafkatts.stretch; print('ok')")
    server_dir = Path(__file__).resolve().parents[1]
    result = subprocess.run([sys.executable, "-c", code], cwd=server_dir, capture_output=True, text=True)
    assert result.stdout.strip() == "ok", result.stderr


def test_repeated_line_comes_from_the_cache(serve):
    said = []

    class Counting(StubBackend):
        def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None):
            said.append(text)
            return super().say(text, emit, playback, banked_s, alive, max_wait_s)

    backend = Counting(speed=50.0, first_delay=0.0)
    backend.ensure_loaded(background=False)
    port, service = serve(backend)
    bodies = []
    for text, rate in (("Pull in three!", 0), ("Pull   in three!!", 0), ("Pull in three!", 4)):
        sock = request(port, "POST", "/speak", {"text": text, "rate": rate})
        _, _, rest = read_response(sock)
        frames, ended = parse_frames(read_all(sock, rest))
        assert ended
        bodies.append(b"".join(frames))
    # The second is the same line once cleaned (spaces, "!!"): from the cache, the same audio.
    # The third is at another rate: generated again.
    assert said == ["Pull in three!", "Pull in three!"]
    assert bodies[0] == bodies[1] and len(bodies[2]) < len(bodies[0])
    assert service.cache.hits == 1


def test_cache_evicts_oldest_and_skips_long_lines():
    from kafkatts.httpd import PhraseCache
    cache = PhraseCache(max_bytes=10, max_line_bytes=6)
    cache.put(("a", 0), b"1234")
    cache.put(("b", 0), b"5678")
    cache.put(("too long", 0), b"1234567")
    assert cache.get(("a", 0)) == b"1234"  # now the newest
    cache.put(("c", 0), b"9999")
    assert cache.get(("b", 0)) is None and cache.get(("a", 0)) == b"1234" and cache.get(("c", 0)) == b"9999"
    assert cache.get(("too long", 0)) is None
    off = PhraseCache(max_bytes=0)
    off.put(("a", 0), b"12")
    assert off.get(("a", 0)) is None


def test_server_options_are_checked(tmp_path, capsys):
    import kafka_server
    with pytest.raises(SystemExit):
        kafka_server.parse_args(["--stub", "--tempo", "0"])
    with pytest.raises(SystemExit):
        kafka_server.parse_args(["--stub", "--comma-pause-ms", "-5"])
    with pytest.raises(SystemExit):
        kafka_server.parse_args(["--stub", "--ref-audio", str(tmp_path / "missing.wav")])
    wav = tmp_path / "ref.wav"
    wav.write_bytes(b"RIFF")
    with pytest.raises(SystemExit):
        kafka_server.parse_args(["--stub", "--ref-audio", str(wav), "--ref-text", str(tmp_path / "missing.txt")])
    text = tmp_path / "ref.txt"
    text.write_text("Before I joined the Stellaron Hunters.\n", encoding="utf-8")
    args = kafka_server.parse_args(["--stub", "--ref-audio", str(wav), "--ref-text", str(text)])
    assert args.ref_text == "Before I joined the Stellaron Hunters."
    args = kafka_server.parse_args(["--stub", "--ref-audio", str(wav), "--ref-text", "Him and/or her, said plainly."])
    assert args.ref_text == "Him and/or her, said plainly."


def test_a_lost_gpu_ends_the_server():
    # After a driver reset every CUDA call fails the same way, while /health would still say ready.
    assert gpu_lost(RuntimeError("CUDA error: unspecified launch failure"))
    assert gpu_lost(type("AcceleratorError", (RuntimeError,), {})("CUDA error: the launch timed out and was terminated"))
    assert gpu_lost(RuntimeError("CUDA driver initialization failed, you might not have a CUDA gpu."))
    assert gpu_lost(RuntimeError("Found no NVIDIA driver on your system."))
    assert not gpu_lost(RuntimeError("CUDA out of memory. Tried to allocate 20.00 MiB"))
    assert not gpu_lost(ValueError("bad text"))


def test_a_line_that_loses_the_gpu_exits_for_a_fresh_server(serve):
    class Lost(StubBackend):
        def say(self, text, emit, **kwargs):
            raise RuntimeError("CUDA error: unspecified launch failure")

        def cuda_broken(self):
            return True  # the probe fails too: the driver was reset

    exits = []
    backend = Lost(speed=50.0)
    backend.ensure_loaded(background=False)
    port, service = serve(backend, on_gpu_lost=lambda: exits.append(1))
    sock = request(port, "POST", "/speak", {"text": "Pull in three."})
    status, _, rest = read_response(sock)
    read_all(sock, rest)
    deadline = time.time() + 5
    while not exits and time.time() < deadline:
        time.sleep(0.02)
    assert exits == [1]
    assert service.health()["state"] == "error" and "GPU lost" in service.health()["error"]


def test_a_failed_load_ends_the_server_for_a_fresh_one(serve, monkeypatch, tmp_path):
    # A server that stayed up broken was never replaced: the voice starts one only when nothing answers
    # on the port. Out of memory beside WoW, a package that broke, CUDA gone: the server exits shortly
    # after (no reply in flight) and lines meanwhile get the backup voice without reloading here.
    class Failing(StubBackend):
        loads = 0

        def load(self):
            Failing.loads += 1
            raise RuntimeError("CUDA out of memory while loading")

    monkeypatch.setattr(httpd, "EXIT_AFTER_FAILURE_S", 0.4)
    exits = []
    backend = Failing(speed=50.0)
    port, service = serve(backend, on_gpu_lost=lambda: exits.append(1), restarts_file=tmp_path / "restarts.txt")
    service.start_loading()  # as kafka_server.py does once it listens
    deadline = time.time() + 5
    while backend.state != "error" and time.time() < deadline:
        time.sleep(0.02)
    for _ in range(3):
        status, _, _ = read_response(request(port, "POST", "/speak", {"text": "hi"}))
        assert status == 503
    assert exits == [] and Failing.loads == 1
    deadline = time.time() + 5
    while not exits and time.time() < deadline:
        time.sleep(0.02)
    assert exits == [1] and Failing.loads == 1
    assert (tmp_path / "restarts.txt").read_text().split()[0] == "1"  # the next server waits first


def test_after_failed_tries_a_fresh_server_waits_before_loading(serve, monkeypatch, tmp_path):
    # A crash, a hang or a failure each leave a try on the record; the next server waits, holding the
    # port (so the voice does not start yet another) and saying why in /health.
    record = tmp_path / "restarts.txt"
    record.write_text(f"2 {time.time():.0f}\n")
    monkeypatch.setattr(httpd, "FIRST_RETRY_WAIT_S", 0.2)
    backend = StubBackend(speed=50.0)
    port, service = serve(backend, restarts_file=record)
    service.start_loading()
    health = service.health()
    assert health["state"] == "error" and "2 earlier tries" in health["error"] and "trying again at" in health["error"]
    status, _, _ = read_response(request(port, "POST", "/speak", {"text": "hi"}))
    assert status == 503 and backend.state == "error"  # a line does not cut the wait short
    # The record goes in the load's done callback, just after the state turns ready: wait for both
    deadline = time.time() + 5
    while (backend.state != "ready" or record.exists()) and time.time() < deadline:
        time.sleep(0.02)
    assert backend.state == "ready" and not record.exists()


@pytest.mark.parametrize("tries, said", [(1, "1 earlier try did not load"), (2, "2 earlier tries did not load")])
def test_the_wait_says_how_many_tries_failed_and_where_to_read_why(serve, monkeypatch, tmp_path, tries, said):
    # The app, Kafka Doctor and the voice test show these words; this process writes its errors to qwen.log.
    record = tmp_path / "restarts.txt"
    record.write_text(f"{tries} {time.time():.0f}\n")
    monkeypatch.setattr(httpd, "FIRST_RETRY_WAIT_S", 30.0)
    _, service = serve(StubBackend(speed=50.0), restarts_file=record)
    service.start_loading()
    error = service.health()["error"]
    assert error.startswith(said) and "see qwen.log" in error


def test_a_load_that_failed_before_the_service_also_ends_it(serve, monkeypatch):
    class Failing(StubBackend):
        def load(self):
            raise SystemExit(1)  # a library giving up: once left the state at 'loading' for good

    monkeypatch.setattr(httpd, "EXIT_AFTER_FAILURE_S", 0.0)
    exits = []
    backend = Failing(speed=50.0)
    backend.ensure_loaded(background=False)
    assert backend.state == "error"
    serve(backend, on_gpu_lost=lambda: exits.append(1))
    deadline = time.time() + 5
    while not exits and time.time() < deadline:
        time.sleep(0.02)
    assert exits == [1]


def test_a_hung_load_ends_the_server(serve, monkeypatch):
    release = threading.Event()

    class Hung(StubBackend):
        def load(self):
            release.wait(10)

    monkeypatch.setattr(httpd, "LOAD_DEADLINE_S", 0.2)
    monkeypatch.setattr(httpd, "WATCH_INTERVAL_S", 0.05)
    exits = []
    backend = Hung(speed=50.0)
    serve(backend, on_gpu_lost=lambda: exits.append(1))
    backend.ensure_loaded()
    deadline = time.time() + 5
    while not exits and time.time() < deadline:
        time.sleep(0.02)
    release.set()
    assert exits == [1]


def test_a_good_load_forgets_earlier_restarts(serve, tmp_path):
    record = tmp_path / "restarts.txt"
    record.write_text("3 1700000000\n")
    backend = StubBackend(speed=50.0)
    serve(backend, restarts_file=record)
    backend.ensure_loaded(background=False)
    assert backend.state == "ready" and not record.exists()


def test_the_last_good_load_time_is_kept_for_the_next_server(serve, tmp_path):
    record = tmp_path / "restarts.txt"
    backend = StubBackend(speed=50.0, load_s=0.3)
    _, service = serve(backend, restarts_file=record)
    assert service.health()["last_load_s"] is None
    backend.ensure_loaded(background=True)
    time.sleep(0.1)
    assert service.health()["loading_s"] is not None
    wait_ready(backend)
    time.sleep(0.05)
    assert (tmp_path / "last-load.txt").exists() and service.health()["loading_s"] is None
    _, again = serve(StubBackend(), restarts_file=record)
    assert again.last_load_s is not None and again.last_load_s >= 0.3


def test_a_line_that_runs_short_of_gpu_memory_keeps_the_server(serve):
    # cuBLAS could not get its handle while WoW filled the card: CUDA itself still works.
    class Full(StubBackend):
        def say(self, text, emit, **kwargs):
            raise RuntimeError("CUDA error: CUBLAS_STATUS_ALLOC_FAILED when calling `cublasCreate(handle)`")

    exits = []
    backend = Full(speed=50.0)
    backend.ensure_loaded(background=False)
    port, service = serve(backend, on_gpu_lost=lambda: exits.append(1))
    sock = request(port, "POST", "/speak", {"text": "Pull in three."})
    read_all(sock, read_response(sock)[2])
    time.sleep(0.2)
    assert exits == [] and service.health()["state"] == "ready"


def test_retries_back_off_while_loads_keep_failing(tmp_path):
    # A GPU switched off or a bad model file: a reload every few minutes all evening would be a waste.
    record = tmp_path / "restarts.txt"
    session = ("0-3e7", 500.0)
    waits = []
    for i in range(7):
        now = 1000.0 + 300 * i
        failed = earlier_failed_tries(record, now=now, session=session)
        waits.append(retry_wait(failed))
        note_load_try(record, failed, now=now, session=session)
    assert waits == [0.0, 120.0, 240.0, 480.0, 960.0, 1800.0, 1800.0]
    assert record.read_text().split() == ["7", "2800", "0-3e7"]
    assert earlier_failed_tries(record, now=2800.0 + 3601, session=session) == 0  # an hour without one
    assert earlier_failed_tries(None) == 0
    note_load_try(None, 3)  # no record: nothing to write
    record.write_text("garbage")
    assert earlier_failed_tries(record, now=0.0) == 0


def test_signing_out_or_restarting_forgets_failed_tries(tmp_path):
    # "Update the NVIDIA driver and restart the PC" must not meet a half-hour wait at logon.
    record = tmp_path / "restarts.txt"
    note_load_try(record, 4, now=5000.0, session=("0-3e7", 1000.0))
    assert earlier_failed_tries(record, now=5100.0, session=("0-3e7", 1000.0)) == 5
    assert earlier_failed_tries(record, now=5100.0, session=("0-9a1", 1000.0)) == 0  # a new logon
    assert earlier_failed_tries(record, now=5100.0, session=("0-3e7", 5070.0)) == 0  # booted since
    assert earlier_failed_tries(record, now=5100.0, session=("0-3e7", 5030.0)) == 5  # the clock moved a little
    record.write_text("2 5000\n")  # written by the previous version
    assert earlier_failed_tries(record, now=5100.0, session=("0-3e7", 1000.0)) == 0
    assert earlier_failed_tries(record, now=5100.0) == 2  # not on Windows


def test_a_server_stopped_while_it_waits_tried_nothing(serve, tmp_path):
    # A restart while the server waits: the next one must not count that as another failed load.
    record = tmp_path / "restarts.txt"
    record.write_text(f"1 {time.time():.0f}\n")
    before = record.read_text()
    backend = StubBackend(speed=50.0)
    port, service = serve(backend, restarts_file=record)
    service.start_loading()  # waits FIRST_RETRY_WAIT_S (2 minutes): the test ends long before
    assert backend.state == "error" and record.read_text() == before


def test_time_asleep_is_not_load_time(serve, monkeypatch):
    # A laptop that sleeps through a load: time.monotonic counts the sleep on Windows.
    release = threading.Event()

    class Slow(StubBackend):
        def load(self):
            release.wait(10)

    clock = [1000.0]
    monkeypatch.setattr(httpd.time, "monotonic", lambda: clock[0])
    monkeypatch.setattr(httpd, "WATCH_INTERVAL_S", 0.05)
    monkeypatch.setattr(httpd, "LOAD_DEADLINE_S", 600.0)
    exits = []
    backend = Slow(speed=50.0)
    serve(backend, on_gpu_lost=lambda: exits.append(1))
    backend.ensure_loaded()
    backend.loading_since = clock[0]
    time.sleep(0.2)
    clock[0] += 3600.0  # an hour asleep
    time.sleep(0.3)
    release.set()
    assert exits == []


def test_a_load_started_on_waking_still_has_a_deadline(serve, monkeypatch):
    # The waiting server's timer and the watch both wake with the PC: the sleep belongs to no load.
    release = threading.Event()

    class Hung(StubBackend):
        def load(self):
            release.wait(10)

    clock = [1000.0]
    monkeypatch.setattr(httpd.time, "monotonic", lambda: clock[0])
    monkeypatch.setattr(httpd, "WATCH_INTERVAL_S", 0.05)
    monkeypatch.setattr(httpd, "LOAD_DEADLINE_S", 600.0)
    exits = []
    backend = Hung(speed=50.0)
    serve(backend, on_gpu_lost=lambda: exits.append(1))
    time.sleep(0.2)
    clock[0] += 8 * 3600.0  # a night asleep, then the load starts before the watch's next look
    backend.ensure_loaded()
    backend.loading_since = clock[0]
    time.sleep(0.3)
    for _ in range(70):  # 700 s awake, in steps the watch does not take for sleep
        clock[0] += 10.0
        time.sleep(0.06)
        if exits:
            break
    release.set()
    assert exits == [1]


def test_cuda_broken_probe():
    from kafkatts.backends import QwenBackend
    assert not QwenBackend("x", device="cpu").cuda_broken()  # no GPU wanted
    torch = pytest.importorskip("torch")
    if not torch.cuda.is_available():
        assert QwenBackend("x", device="cuda:0").cuda_broken()


def test_without_a_service_a_failed_load_is_retried_now_and_then(monkeypatch):
    class Full(StubBackend):
        loads = 0

        def load(self):
            Full.loads += 1
            if Full.loads == 1:
                raise RuntimeError("CUDA out of memory. Tried to allocate 20.00 MiB")

    backend = Full(speed=50.0)
    backend.ensure_loaded(background=False)
    backend.ensure_loaded_soon()
    assert backend.state == "error" and Full.loads == 1  # not on every line
    monkeypatch.setattr(backends, "RETRY_AFTER_ERROR_S", 0.0)
    backend.ensure_loaded_soon()
    deadline = time.time() + 5
    while backend.state != "ready" and time.time() < deadline:
        time.sleep(0.02)
    assert backend.state == "ready"


def test_phrase_cache_persists_to_disk_and_respects_fingerprint(tmp_path):
    from kafkatts.httpd import PhraseCache

    cache_dir = tmp_path / "phrase_cache"
    c1 = PhraseCache(max_bytes=1024 * 1024, disk_dir=cache_dir, fingerprint="modelA|ref1")
    c1.put(("good game everyone", 0), b"\x01\x02" * 400)

    # Fresh instance (simulating server reboot) hits disk cache immediately.
    c2 = PhraseCache(max_bytes=1024 * 1024, disk_dir=cache_dir, fingerprint="modelA|ref1")
    assert c2.get(("good game everyone", 0)) == b"\x01\x02" * 400
    assert c2.hits == 1

    # Different model/ref fingerprint misses cleanly (never serves stale voice audio).
    c3 = PhraseCache(max_bytes=1024 * 1024, disk_dir=cache_dir, fingerprint="modelB|ref2")
    assert c3.get(("good game everyone", 0)) is None


ROUTES = (("GET", "/health", None), ("GET", "/voice-settings", None), ("GET", "/nothing", None),
          ("POST", "/voice-settings", {"seed": 7}), ("POST", "/unload", {}), ("POST", "/speak", {"text": "Hello."}))


def ask_with_key(port, method, path, body=None, key=None):
    headers = {} if key is None else {httpd.KEY_HEADER: key}
    data = None if body is None else json.dumps(body)
    if data is not None:
        headers["Content-Type"] = "application/json"
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request(method, path, body=data, headers=headers)
        reply = conn.getresponse()
        return reply.status, reply.read()
    finally:
        conn.close()


def test_a_worker_with_a_key_answers_only_its_supervisor(tmp_path):
    """Pipe mode (Transport pipe): any account on the PC can reach the worker's port, so the Rust supervisor gives it a
    key. Without the key nothing is answered, said, changed or unloaded."""
    backend = StubBackend(speed=50)
    service = Service(backend, LexiconFile(None), state_dir=tmp_path, seed=1234)
    server = make_server(service, "127.0.0.1", 0, key="k" * 32)
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    port = server.server_address[1]
    service.start_loading()
    wait_ready(backend)
    try:
        for key in (None, "", "k" * 31, "k" * 33, "\u00e9" * 32):
            for method, path, body in ROUTES:
                status, answer = ask_with_key(port, method, path, body, key)
                assert status == 403, (key, method, path)
                assert b"health" not in answer and b"seed" not in answer
        assert service.seed == 1234 and backend.state == "ready" and service.lines == 0
        got = [ask_with_key(port, method, path, body, "k" * 32)[0] for method, path, body in ROUTES[:4]]
        assert got == [200, 200, 404, 200] and service.seed == 7
        status, answer = ask_with_key(port, "POST", "/speak", {"text": "Hello."}, "k" * 32)
        assert status == 200 and answer.endswith(struct.pack("<I", 0)) and len(answer) > 1000
    finally:
        server.shutdown()
        server.server_close()


def test_what_the_worker_starts_does_not_get_the_key(tmp_path, monkeypatch):
    import kafka_server
    seen = {}

    def no_port(service, host, port, key=None):
        seen.update(key=key, env=os.environ.get(httpd.WORKER_KEY_ENV))
        raise OSError("not in this test")

    monkeypatch.setenv(httpd.WORKER_KEY_ENV, "secret-of-this-start")
    monkeypatch.setattr(httpd, "make_server", no_port)
    assert kafka_server.main(["--worker", "--stub", "--log", str(tmp_path / "qwen.log")]) == 2
    assert seen == {"key": "secret-of-this-start", "env": None}


def test_the_key_comes_from_the_environment_and_is_not_logged(tmp_path):
    """kafka_server.py --worker as the Rust supervisor starts it: the key is in its environment (no other account can
    read that), not on its command line."""
    script = Path(httpd.__file__).resolve().parent.parent / "kafka_server.py"
    with socket.socket() as free:
        free.bind(("127.0.0.1", 0))
        port = free.getsockname()[1]
    env = dict(os.environ, KAFKA_TTS_WORKER_KEY="secret-of-this-start", LOCALAPPDATA=str(tmp_path))
    proc = subprocess.Popen([sys.executable, str(script), "--worker", "--stub", "--port", str(port),
                             "--log", str(tmp_path / "qwen.log")], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        until = time.monotonic() + 20
        while True:
            try:
                assert ask_with_key(port, "GET", "/health")[0] == 403
                break
            except OSError:
                assert time.monotonic() < until and proc.poll() is None, "the worker did not listen"
                time.sleep(0.1)
        assert ask_with_key(port, "GET", "/health", key="secret-of-this-start")[0] == 200
    finally:
        proc.kill()
        proc.wait()
    assert "secret-of-this-start" not in (tmp_path / "qwen.log").read_text(encoding="utf-8")
