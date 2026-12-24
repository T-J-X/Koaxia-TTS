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
from kafkatts.httpd import Service, earlier_failed_tries, note_load_try, windows_session
from kafkatts.textnorm import LexiconFile
from supervisors import call, kill_pid, make_voice, pid_alive, rust_exe, skip_unless_available, start, wait_for
from test_models import _make_fake_model
from test_supervisor import speak

TIMINGS = {"poll": 0.2, "restart_again": 0.5, "restart_first": 0.5, "parent_look": 0.2, "exit_after_failure": 1,
           "watch": 0.2}


@pytest.fixture()
def run(tmp_path, monkeypatch):
    """A Rust supervisor that starts with the voice it speaks itself."""
    skip_unless_available("rust")
    started = []

    def make(*options, idle=None, piper=False, **timings):
        folder = tmp_path / f"s{len(started)}"
        voice = make_voice(folder / "a-voice", folder / "state")
        sup = start("rust", folder, monkeypatch, worker=options, checkpoint=voice, voice=voice, timings={**TIMINGS, **timings},
                    idle_unload_minutes=idle, piper=piper)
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
    # WoW's speed setting goes all the way: 28 letters are 2 s at her own pace.
    assert speak(sup.port, "Hello there this is a line x", 10) == (200, "qwen", 0.8, True)
    wait_for(lambda: sup.health()["lines"] == 3, 5, "the worker's own count")  # as of the server's last look
    assert sup.health()["lines_by_voice"]["qwen"] == 3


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


def test_a_line_said_before_lasts_over_a_restart_but_not_over_another_voice(run):
    sup = run("--stub-speed", "2")
    ready(sup)
    text = "Everybody stands behind the pillar when the second wave comes down."  # 4.8 s, so 2.4 s to make

    def says(hits):
        asked = time.monotonic()
        assert speak(sup.port, text) == (200, "qwen", pytest.approx(4.8, abs=0.1), True)
        took = time.monotonic() - asked
        assert json.loads(call(sup.worker_port, "GET", "/health")[2])["cache_hits"] == hits
        return took

    def another_worker():
        starts = sup.worker_starts
        sup.kill_worker()
        wait_for(lambda: sup.worker_starts > starts, 20, "a fresh worker")
        ready(sup)

    assert says(hits=0) > 2 and says(hits=1) < 1
    another_worker()
    assert says(hits=1) < 1
    (sup.state_dir.parent / "a-voice" / "voice.json").write_text('{"other": 1}', encoding="ascii")
    another_worker()
    assert says(hits=0) > 2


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
    # The second one waits, and Python reads the record as Rust wrote it.
    h = wait_for(lambda: (lambda x: x if x and "trying again at" in (x["error"] or "") else None)(sup.health()), 20,
                 "the wait")
    assert h["state"] == "error" and h["error"].startswith("1 earlier try did not load")
    assert earlier_failed_tries(sup.state_dir / "restarts.txt", session=windows_session()) == 1


def test_a_picked_model_does_not_wait_for_the_failed_loads_of_another(tmp_path, monkeypatch):
    skip_unless_available("rust")
    kit = _make_fake_model(tmp_path / "bundled" / "Qwen--Qwen3-TTS-12Hz-1.7B-Base", "qwen-1.7b")
    (kit / "config.json").write_text('{"model_type": "qwen3_tts", "tts_model_type": "base"}', encoding="ascii")
    record = tmp_path / "state" / "restarts.txt"
    voice = make_voice(tmp_path / "a-voice", tmp_path / "state")
    note_load_try(record, 4, session=windows_session())  # as Python writes it
    sup = start("rust", tmp_path, monkeypatch, worker=("--stub", "--stub-speed", "20", "--ref-text", "Hello."),
                checkpoint=kit, voice=voice, timings=TIMINGS)

    def waits():
        return "5 earlier tries did not load" in ((sup.health() or {}).get("error") or "")

    try:
        for waiting, picked in (("sovits-v2pro", "qwen-1.7b"), ("qwen-1.7b", "sovits-v2pro")):
            wait_for(waits, 30, f"{waiting} to wait")
            assert sup.health()["model_id"] == waiting
            assert sup.post("/model", {"id": waiting})[1]["action"] == "switched"  # the same one again: it still waits
            wait_for(waits, 30, f"{waiting} to wait again")
            assert sup.post("/model", {"id": picked})[1]["action"] == "switched"
            ready(sup)
            wait_for(lambda: not record.exists(), 5, "a clean record")
            if picked == "qwen-1.7b":
                # Now its own loads fail, and the other is picked.
                note_load_try(record, 4, session=windows_session())
                sup.kill_worker()
    finally:
        sup.stop()


def test_it_rests_after_its_time_and_the_next_line_starts_it_again(run):
    sup = run("--device", "card", "--stub-speed", "20", idle=0.05)  # 3 s
    ready(sup)
    pid = sup.worker_pid
    wait_for(lambda: sup.parked and not pid_alive(pid), 15, "the worker to be ended")
    assert sup.health()["state"] == "idle"
    assert speak(sup.port, "Wake up.")[0] == 503  # no backup voice in this test
    ready(sup)
    assert speak(sup.port, "Wake up.")[:2] == (200, "qwen")
    assert not (sup.state_dir / "restarts.txt").exists()


@pytest.mark.parametrize("options, minutes", [(("--device", "card",), 10.0), ((), 0.0)], ids=["card", "processor"])
def test_with_no_choice_only_a_card_is_freed(run, options, minutes):
    sup = run(*options)
    ready(sup)
    settings = sup.get("/voice-settings")[1]
    assert (settings["idle_unload_minutes"], settings["idle_unload_auto"]) == (minutes, True)
    assert sup.health()["idle_unload_minutes"] == minutes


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


def test_health_says_why_the_voice_is_not_on_a_graphics_card(run):
    """In `worker.status`, which the window already shows; the keys stay the same (B4.1 reads it)."""
    why = "DirectML: the graphics card has too little memory"
    told, plain = run("--device", f"cpu: {why}"), run()
    a, b = ready(told), ready(plain)
    assert a["worker"]["status"] == why and b["worker"].get("status") != why
    assert list(a) == list(b) and "device_reason" not in a
    assert f"does not run on a graphics card: {why}" in log_of(told)


@pytest.fixture()
def rested(run, tmp_path):
    """One that has said a line, rests, and takes `next_load` seconds to come back; the last time it took `load`.
    Her first sound comes after 0.08 s: one that comes at once would be from the cache."""
    def make(load, next_load, *options):
        sup = run("--stub-speed", "0.5", *options, piper=True, first_audio=2.5)
        wait_for(lambda: sup.piper_state == "ready", 60, "the backup voice")
        voice_file = tmp_path / "s0" / "a-voice" / "voice.json"

        def rest():
            sup.post("/unload")
            wait_for(lambda: sup.parked, 10, "the rest")

        ready(sup)
        rest()
        voice_file.write_text(json.dumps({"stub_load_s": load}), encoding="ascii")
        speak(sup.port, "This one wakes her, and nobody knew how long that takes.")
        ready(sup)
        assert speak(sup.port, "And hers.")[1] == "qwen"
        rest()
        voice_file.write_text(json.dumps({"stub_load_s": next_load}), encoding="ascii")
        return sup

    return make


def timed(sup, text):
    begun = time.monotonic()
    return *speak(sup.port, text)[:2], time.monotonic() - begun


def test_after_a_rest_the_first_line_waits_for_her_when_she_is_back_in_time(rested):
    sup = rested(0.8, 0.8)
    status, voice, took = timed(sup, "Back.")
    assert (status, voice) == (200, "qwen") and took > 0.8


def test_the_backup_voice_has_the_first_line_at_once_when_her_load_takes_too_long(rested):
    sup = rested(3, 3)
    status, voice, took = timed(sup, "She is not back for this one.")
    assert (status, voice) == (200, "piper") and took < 2
    ready(sup)
    assert speak(sup.port, "Now.")[1] == "qwen"


def test_the_backup_voice_steps_in_when_her_load_takes_longer_than_last_time(rested):
    sup = rested(0.5, 6)
    status, voice, took = timed(sup, "She was quicker the last time.")
    assert (status, voice) == (200, "piper") and 2 < took < 5
    # One line has waited for this load: the next does not.
    status, voice, took = timed(sup, "And this one does not wait.")
    assert (status, voice) == (200, "piper") and took < 1.5
    # They did not get to her, so they are no slow lines of hers, and the load goes on.
    pid = sup.worker_pid
    assert ready(sup)["worker"]["pid"] == pid


def test_a_line_that_is_hung_up_while_it_waits_for_her_is_not_said(rested):
    sup = rested(0.5, 6)
    before = sup.health()["lines_by_voice"]
    body = json.dumps({"text": "Nobody waits for this one."}).encode()
    with socket.create_connection(("127.0.0.1", sup.port), timeout=10) as sock:
        sock.sendall(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                     b"Content-Length: %d\r\n\r\n" % len(body) + body)
        time.sleep(0.3)
    time.sleep(3)  # past the time it would have waited
    assert sup.health()["lines_by_voice"] == before
    assert "Nobody waits for this one" not in sup.log_text(), "the backup voice was asked for it"
