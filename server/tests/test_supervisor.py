"""The supervisor: Kafka's Piper voice speaks whenever Qwen3-TTS cannot, and the Qwen3-TTS worker (a
real child process, the stub backend) is started again when it stops, without the port going down."""

import http.client
import json
import logging
import os
import socket
import struct
import sys
import threading
import time
from pathlib import Path

import pytest

from kafkatts import supervisor
from kafkatts.supervisor import FrameEnd, PiperFallback, Worker, worker_command
from supervisors import pid_alive, wait_for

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


TIMINGS = {"poll": 0.2, "restart_again": 0.5, "restart_first": 0.5}


@pytest.fixture()
def run(supervisors):
    """Starts a supervisor of the test's kind (Python or Rust, supervisors.py) with the stub worker."""

    def start(*stub_options, piper=True):
        sup = supervisors(worker=("--stub", "--stub-speed", "20", *stub_options), piper=piper, timings=TIMINGS)
        return sup.port, sup

    return start


@need_piper
def test_piper_speaks_while_qwen_loads_then_qwen_takes_over(run):
    port, sup = run("--stub-load-s", "12")   # long enough that Piper is surely ready first, on a busy runner too
    wait_for(lambda: sup.piper_state == "ready", 30, "Piper")
    h = health(port)
    assert h["state"] == "loading" and h["voice"] == "piper"
    status, voice, seconds, ended = speak(port, "Hello there, Qwen3-TTS is still loading.")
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
def test_a_piper_process_that_ends_while_qwen_is_ready_is_started_again(run, supervisor_kind):
    """The Rust supervisor runs Piper in a process of its own (kafkatts.piper_proc). One that ends while Qwen3-TTS
    speaks is started again then, not left for the next line Qwen3-TTS cannot say (that line would get a 503 and
    the Windows voice). Also when nobody asks how it is: with the app closed, only WoW's lines come."""
    if supervisor_kind != "rust":
        pytest.skip("the Python supervisor runs Piper in its own process")
    psutil = pytest.importorskip("psutil")
    port, sup = run()
    wait_for(lambda: sup.piper_state == "ready" and health(port)["state"] == "ready", 40, "Piper and Qwen (stub)")

    def piper_pids():
        pids = []
        for p in psutil.Process(sup.proc.pid).children(recursive=True):
            try:
                if p.status() != psutil.STATUS_ZOMBIE and "kafkatts.piper_proc" in " ".join(p.cmdline()):
                    pids.append(p.pid)
            except psutil.Error:
                pass  # it ended meanwhile
        return pids

    (old,) = piper_pids()
    psutil.Process(old).kill()
    wait_for(lambda: len(piper_pids()) == 1 and old not in piper_pids(), 40, "a new Piper process, unasked")
    wait_for(lambda: sup.piper_state == "ready", 40, "it is ready")
    assert health(port)["voice"] == "qwen"


@need_piper
def test_rate_makes_piper_faster(run):
    port, sup = run("--stub-load-s", "60")
    wait_for(lambda: sup.piper_state == "ready", 30, "Piper")
    _, _, normal, _ = speak(port, "The quick brown fox jumps over the lazy dog.")
    _, _, fast, _ = speak(port, "The quick brown fox jumps over the lazy dog.", rate=10)
    assert fast < normal * 0.7


@need_piper
def test_a_failed_load_leaves_piper_speaking_and_the_worker_is_started_again(run):
    port, sup = run("--stub-fail")
    wait_for(lambda: sup.piper_state == "ready", 30, "Piper")
    h = wait_for(lambda: (lambda x: x if x and x["state"] == "error" else None)(health(port)), 30, "the load to fail")
    assert "told to fail" in h["error"]
    status, voice, _, ended = speak(port, "Qwen failed, Piper speaks.")
    assert (status, voice, ended) == (200, "piper", True)
    # The worker exits 15 s after the failed load (httpd.EXIT_AFTER_FAILURE_S) and is started again.
    wait_for(lambda: sup.worker_starts >= 2, 40, "a second worker")
    h = health(port)
    assert "exit code 3" in (h.get("error") or "") or h["worker"]["pid"] is not None
    status, voice, _, ended = speak(port, "Still Piper.")
    assert (status, voice, ended) == (200, "piper", True)


@need_piper
def test_a_killed_worker_is_replaced_and_lines_go_on(run):
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready" and sup.piper_state == "ready", 30, "Qwen (stub) and Piper ready")
    first = sup.worker_pid
    sup.kill_worker()
    status, voice, _, ended = speak(port, "The worker died just now.")
    assert status == 200 and ended and voice in ("piper", "qwen")
    wait_for(lambda: sup.worker_pid not in (None, first) and health(port)["state"] == "ready",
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
    pid, starts = sup.worker_pid, sup.worker_starts
    assert post_json(port, "/unload", {}) == {"ok": True, "state": "unloaded", "ended_pid": pid}
    assert not pid_alive(pid)
    time.sleep(1.0)  # five watch ticks: a stopped worker would be started again by now
    h = health(port)
    assert (h["state"], h["parked"], h["error"]) == ("idle", True, None)
    assert h["worker"]["pid"] is None and sup.worker_starts == starts
    assert post_json(port, "/unload", {})["ended_pid"] is None  # again: nothing left to end

    speak(port, "Wake up.")  # Piper says this one (without Piper the bridge's Windows voice does)
    wait_for(lambda: health(port)["state"] == "ready", 30, "a new worker ready")
    assert sup.worker_pid != pid and sup.worker_starts == starts + 1
    assert speak(port, "Back on Qwen.")[1] == "qwen"


def test_a_worker_that_unloaded_after_its_idle_time_is_ended_too(run):
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    pid = sup.worker_pid
    # What the worker does by itself once the idle time has passed (httpd.Service._watch). The supervisor can
    # see "unloaded" in the worker's health and end it before this reply is fully written: a cut reply is fine.
    try:
        assert post_json(sup.worker_port, "/unload", {})["state"] == "unloaded"
    except (http.client.IncompleteRead, ConnectionError, json.JSONDecodeError):
        pass
    wait_for(lambda: not pid_alive(pid) and sup.parked, 15, "the idle worker to be ended")
    assert health(port)["state"] == "idle"


def test_an_idle_worker_a_line_just_reached_is_left_to_load(run):
    port, sup = run()
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    assert speak(port, "One line.")[1] == "qwen"
    pid = sup.worker_pid
    post_json(sup.worker_port, "/unload", {})
    time.sleep(1.0)
    assert sup.worker_pid == pid and pid_alive(pid) and not sup.parked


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


@need_piper
def test_a_worker_with_no_audio_in_time_leaves_the_line_to_piper_before_the_bridge_gives_up(supervisors):
    """A worker that answers 200 and then gives its audio only after 20 s (fake_worker.py, stalled)."""
    sup = supervisors(fake_worker="stalled:20", piper=True, timings=TIMINGS)
    wait_for(lambda: (health(sup.port) or {}).get("state") == "ready" and sup.piper_state == "ready", 30,
             "the worker and Piper ready")
    first = sup.worker_pid
    for n in range(supervisor.SLOW_LINES_TO_RESTART):
        started = time.monotonic()
        status, voice, seconds, ended = speak(sup.port, "Hello there.")
        assert (status, voice, ended) == (200, "piper", True) and seconds > 0.3
        assert time.monotonic() - started < 6.0  # the bridge's FirstAudioMs
    # three slow lines in a row: the stuck worker is ended
    wait_for(lambda: not pid_alive(first), 10, "the stuck worker to be ended")


def test_a_long_line_taken_over_starts_with_a_short_part():
    """Piper makes a whole sentence before any of it plays, and a line taken over has a second left (HURRY_CHARS)."""
    from kafkatts.supervisor import HURRY_CHARS, in_a_hurry
    pull = "so we pull the first pack to the left behind the pillar and wait for the patrol to walk past us"
    rest = "then the hunter drops a trap on the healer because it will chain pull the room"
    # A short line, and a long one whose first sentence is short, as they are
    for text in ("Hello there.", f"Hello there. S{pull[1:]} {rest}", f"ready? {pull} {rest}", f"lvl 80. 5 of us {pull} {rest}", "x" * 300):
        assert in_a_hurry(text) == [text]
    # Chat has few capitals, and Piper ends no sentence at a full stop before a small letter, nor at an ellipsis
    for head in ("ok. ", "thanks. ", "so... ", "So... So ", "well\u2026 ", "8 p.m. is fine. "):
        assert len(in_a_hurry(f"{head}{pull} {rest}")) == 2, head
    # At the last pause that fits; else before a word that joins two halves; else between two words
    assert in_a_hurry(f"ok, {pull}, {rest}") == [f"ok, {pull}, {rest}"[:59], f"ok, {pull}, {rest}"[60:]]
    assert in_a_hurry("Pull left, behind the pillar, " + rest + " " + pull)[0] == "Pull left, behind the pillar,"
    assert in_a_hurry(f"{pull} {rest}") == [pull[:55], f"{pull} {rest}"[56:]]
    assert pull[55:60] == " and "
    plain = "the big blue dragon hit our tank very hard last night near its own lair " * 3
    first, second = in_a_hurry(plain.strip())
    assert first.endswith("the big blue") and len(first) <= HURRY_CHARS and f"{first} {second}" == plain.strip()
    # No part is a mark alone, which Piper reads out ("exclamation")
    lone = "does anybody from the old guild go to the big raid tonight with us in the frozen north ok !"
    assert len(lone) > HURRY_CHARS and in_a_hurry(lone) == [lone]


@need_piper
def test_a_first_sentence_is_one_to_piper_too():
    """Where in_a_hurry leaves a long line whole for its short first sentence, Piper must end one there as well, or its
    first audio waits for the whole line."""
    from kafkatts.supervisor import _import_piper, in_a_hurry
    voice = _import_piper().PiperVoice.load(str(VOICE))
    rest = "pull the first pack to the left behind the pillar and wait for the patrol to walk past us and the healer"
    whole = 0
    for word in ("ok", "Ok", "thanks", "Dr", "vs", "e.g", "8 p.m", "lvl 80", "GG"):
        for mark in (".", "..", "...", "\u2026", "!", "?", "?!", ".)", '."', "!)", ",", ":", " -", " !"):
            for following in ("we", "We", "5 of us", '"We', "(we", "I", "i"):
                text = f"{word}{mark} {following} {rest}"
                if len(in_a_hurry(text)) == 1:
                    whole += 1
                    assert len(voice.phonemize(text)) > 1, text
    assert whole > 200, whole


@need_piper
def test_piper_hurries_with_a_line_it_takes_over(supervisors):
    """Its first audio comes after the first part, not after the whole sentence."""
    line = ("so we pull the first pack to the left behind the pillar and wait for the patrol to walk past us and then the "
            "hunter drops a trap on the healer while the mage sheeps the big one")
    sup = supervisors(fake_worker="reset", piper=True, timings=TIMINGS)
    wait_for(lambda: (health(sup.port) or {}).get("state") == "ready" and sup.piper_state == "ready", 30,
             "the worker and Piper ready")
    assert piper_parts(sup.port, line) == 2
    # Piper's own line (no model has a voice yet): whole, as it reads best
    sup = supervisors(worker=("--stub", "--stub-load-s", "600"), piper=True)
    wait_for(lambda: sup.piper_state == "ready", 30, "Piper")
    assert piper_parts(sup.port, line) == 1


def piper_parts(port, text):
    """In how many parts Piper makes a line. Each part goes out in half-second frames and ends with a shorter one."""
    body = json.dumps({"text": text, "rate": 0}).encode()
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
    conn.request("POST", "/speak", body=body, headers={"Content-Type": "application/json"})
    reply = conn.getresponse()
    assert (reply.status, reply.getheader("X-Kafka-Voice")) == (200, "piper")
    sizes = []
    while True:
        (size,) = struct.unpack("<I", reply.read(4))
        if size == 0:
            conn.close()
            assert sum(sizes) > 24000 * 5, sizes
            return sum(1 for n in sizes if n != max(sizes))
        reply.read(size)
        sizes.append(size // 2)


LINE = "|cff00ff00brb|r, ty {rt8}"           # WoW markup and two lexicon rules (server/lexicon.txt)
SAID = "be right back, thank you skull"     # what every voice is given


@need_piper
def test_one_lexicon_for_every_voice(supervisors, supervisor_kind, tmp_path, caplog):
    """Owner, 15 Dec: one lexicon applied the same way whatever the model. The supervisor cleans the line once
    (markup, then lexicon.txt) and gives that same text to the worker (Qwen3-TTS, LuxTTS, an engine added by hand:
    whatever it runs) marked clean, so the worker does not clean it again, and to Piper."""
    caplog.set_level(logging.INFO, logger="kafkatts")
    record = tmp_path / "worker-got.jsonl"
    sup = supervisors(fake_worker=f"record:{record}", piper=True, timings=TIMINGS)
    wait_for(lambda: (health(sup.port) or {}).get("state") == "ready", 30, "the worker ready")
    status, voice, _, ended = speak(sup.port, LINE, rate=3)
    assert (status, voice, ended) == (200, "qwen", True)
    assert [json.loads(x) for x in record.read_text(encoding="utf-8").splitlines()] == [
        {"text": SAID, "rate": 3, "clean": True}]
    # The same line said by Piper (the worker fails before any audio): the same text.
    sup = supervisors(fake_worker="reset", piper=True, timings=TIMINGS)
    wait_for(lambda: (health(sup.port) or {}).get("state") == "ready" and sup.piper_state == "ready", 30,
             "the worker and Piper ready")
    status, voice, seconds, ended = speak(sup.port, LINE)
    assert (status, voice, ended) == (200, "piper", True) and seconds > 0.5
    log = sup.log_text() if supervisor_kind == "rust" else caplog.text
    assert f": piper, " in log and f"said as {SAID!r}" in log, log[-2000:]


def test_a_worker_that_resets_while_taking_a_line_does_not_leave_the_caller_waiting(supervisors):
    """On Windows a worker killed a moment ago can still accept the connection and then reset it while the
    line goes over. That is the worker failing, not the bridge hanging up: the caller must get an answer."""
    sup = supervisors(fake_worker="reset", piper=False, timings=TIMINGS)
    wait_for(lambda: (health(sup.port) or {}).get("state") == "ready", 30, "the worker ready")
    body = json.dumps({"text": "The worker died just now.", "rate": 0}).encode()
    sock = socket.create_connection(("127.0.0.1", sup.port), timeout=5)
    sock.sendall(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                 + f"Content-Length: {len(body)}\r\n\r\n".encode() + body)
    reply = sock.recv(65536)  # before the fix: nothing came, and this timed out
    sock.close()
    assert reply.startswith(b"HTTP/1.1 503"), reply[:80]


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


# ---- voice settings and Free VRAM over HTTP (from test_consistency.py, which needs torch) ----------------

def test_supervisor_voice_settings_persist_restart_the_worker_and_unload(run):
    """The supervisor's endpoints persist voice-settings.json, restart the worker on its new command line, and
    /unload answers cleanly."""
    from kafkatts.backends import load_voice_settings

    port, sup = run(piper=False)
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    first, starts = sup.worker_pid, sup.worker_starts
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    conn.request("POST", "/voice-settings",
                 body=json.dumps({"consistency": "deterministic", "seed": 777, "idle_unload_minutes": 5.0}).encode(),
                 headers={"Content-Type": "application/json"})
    r = conn.getresponse()
    assert r.status == 200
    res = json.loads(r.read().decode())
    conn.close()
    assert res == {
        "ok": True,
        "consistency": "deterministic",
        "seed": 777,
        "idle_unload_minutes": 5.0,
        "restarting": True,
        "resting": False,
    }
    # The worker was started again, once, on its new command line
    wait_for(lambda: sup.worker_pid not in (None, first) and health(port)["state"] == "ready", 30, "the new worker")
    assert sup.worker_starts == starts + 1
    argv = sup.worker_argv()
    assert "--consistency" in argv and "deterministic" in argv
    assert "--seed" in argv and "777" in argv
    assert "--idle-unload-minutes" in argv and "5.0" in argv
    assert load_voice_settings(sup.state_dir) == {
        "consistency": "deterministic",
        "seed": 777,
        "idle_unload_minutes": 5.0,
    }
    # Model swap preserves --idle-unload-minutes across replace_worker_model_args
    swapped = supervisor.replace_worker_model_args(argv, "new_ckpt", "qwen")
    assert "--idle-unload-minutes" in swapped and "5.0" in swapped

    h = health(port)
    assert h["consistency"] == "deterministic" and h["seed"] == 777 and h["idle_unload_minutes"] == 5.0

    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    conn.request("POST", "/unload", body=b"", headers={"Content-Length": "0", "Content-Type": "application/json"})
    u_res = json.loads(conn.getresponse().read().decode())
    conn.close()
    assert u_res["ok"] is True and u_res["state"] == "unloaded"

    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    conn.request("POST", "/voice-settings", body=json.dumps({"consistency": "invalid_preset"}).encode(),
                 headers={"Content-Type": "application/json"})
    assert conn.getresponse().status == 400
    conn.close()


def test_supervisor_unload_ends_the_live_worker(run):
    """Free VRAM now ends the worker process, not just its model: the CUDA context and PyTorch's RAM
    go too. It stays down (parked) until a line comes."""
    port, sup = run(piper=False)
    wait_for(lambda: health(port)["state"] == "ready", 30, "Qwen (stub) ready")
    pid = sup.worker_pid
    assert post_json(port, "/unload", {}) == {"ok": True, "state": "unloaded", "ended_pid": pid}
    assert not pid_alive(pid) and sup.parked and health(port)["worker"]["pid"] is None
    assert health(port)["state"] == "idle" and health(port)["voice"] == "none"
