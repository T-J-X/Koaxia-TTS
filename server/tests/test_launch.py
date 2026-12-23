"""The Quit marker (a quit app keeps the voice down) and starting the worker past a venv's launcher on Windows."""

import logging
import os
import socket
import subprocess
import sys
import time
from pathlib import Path

import pytest

import kafka_server
from kafkatts import launch
from kafkatts.launch import QUIT_FLAG_NAME, app_quit_requested, direct_python, quit_flag_path

VENV = r"C:\Program Files\KafkaTTS\venv\Scripts\pythonw.exe"
BASE = r"C:\Python312\pythonw.exe"


def test_quit_flag_lives_next_to_the_logs(tmp_path):
    assert quit_flag_path(tmp_path) == tmp_path / "app-quit.flag"
    assert not app_quit_requested(tmp_path)
    (tmp_path / QUIT_FLAG_NAME).write_text("", encoding="ascii")
    assert app_quit_requested(tmp_path)


def test_a_server_started_after_quit_exits_at_once_without_taking_the_port(tmp_path, caplog):
    caplog.set_level("INFO", logger="kafkatts")
    (tmp_path / QUIT_FLAG_NAME).write_text("", encoding="ascii")
    (tmp_path / "voice.onnx").write_bytes(b"")  # never loaded: the server stops before Piper
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    started = time.monotonic()
    code = kafka_server.main(["--stub", "--piper", str(tmp_path / "voice.onnx"), "--port", str(port),
                              "--log", str(tmp_path / "server.log")])
    assert code == 0 and time.monotonic() - started < 10
    assert "Koaxia TTS was quit" in caplog.text
    with socket.socket() as s:  # it never listened
        s.bind(("127.0.0.1", port))


def test_direct_python_skips_the_venv_launcher_on_windows():
    command, env = direct_python([VENV, "kafka_server.py", "--worker"], platform="win32", executable=VENV,
                                 base_executable=r"C:\Python312\python.exe", environ={"PATH": "x"},
                                 exists=lambda p: p.lower() == BASE.lower())
    assert command == [BASE, "kafka_server.py", "--worker"]  # pythonw stays pythonw: no console window
    assert env == {"PATH": "x", "__PYVENV_LAUNCHER__": VENV}


def test_direct_python_falls_back_to_the_base_executable_named_by_python():
    command, env = direct_python([VENV, "a.py"], platform="win32", executable=VENV,
                                 base_executable=r"C:\Python312\python.exe", environ={},
                                 exists=lambda p: p.lower().endswith("python.exe"))
    assert command[0] == r"C:\Python312\python.exe" and env["__PYVENV_LAUNCHER__"] == VENV


def test_direct_python_leaves_the_command_alone_when_it_cannot_help():
    cmd = [VENV, "a.py"]
    # not Windows
    assert direct_python(cmd, platform="linux", executable=VENV, base_executable=BASE) == (cmd, None)
    # not in a venv
    assert direct_python([BASE, "a.py"], platform="win32", executable=BASE, base_executable=BASE,
                         exists=lambda p: True) == ([BASE, "a.py"], None)
    # another program
    assert direct_python(["piper.exe"], platform="win32", executable=VENV, base_executable=BASE,
                         exists=lambda p: True) == (["piper.exe"], None)
    # the base interpreter is gone
    assert direct_python(cmd, platform="win32", executable=VENV, base_executable=BASE,
                         exists=lambda p: False) == (cmd, None)


def test_the_worker_is_started_through_direct_python(monkeypatch, tmp_path):
    from kafkatts import supervisor

    seen = {}

    class FakePopen:
        pid = 4242

        def __init__(self, command, **kwargs):
            seen["command"], seen["env"] = command, kwargs.get("env")

        def poll(self):
            return None

    monkeypatch.setattr(supervisor.subprocess, "Popen", FakePopen)
    monkeypatch.setattr(supervisor, "direct_python", lambda c: (["BASE"] + c[1:], {"__PYVENV_LAUNCHER__": c[0]}))
    worker = supervisor.Worker(["VENV", "kafka_server.py", "--worker"], cwd=str(tmp_path))
    worker.start()
    assert seen["command"][0] == "BASE" and seen["command"][1:3] == ["kafka_server.py", "--worker"]
    assert seen["env"] == {"__PYVENV_LAUNCHER__": "VENV"}


def test_the_marker_name_is_the_same_in_every_script():
    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(launch.__file__))))
    for rel in ("install/common.ps1",):
        with open(os.path.join(root, rel), encoding="ascii") as f:
            assert QUIT_FLAG_NAME in f.read(), rel


def test_the_server_engine_switch_means_what_it_means_everywhere():
    """ServerEngine (HKCU, then HKLM): "rust" runs Koaxia TTS.exe --server instead of this supervisor. The table is
    the one the app's and the bridge's tests read (tests/switch_vectors.txt)."""
    path = Path(__file__).parent / "switch_vectors.txt"
    rows = [line for line in path.read_text(encoding="ascii").splitlines() if line.strip() and not line.strip().startswith("#")]
    assert len(rows) >= 19
    for row in rows:
        cells = [None if cell.strip() == "-" else cell.strip().strip('"') for cell in row.split("|")]
        values = {"HKEY_CURRENT_USER": cells[0], "HKEY_LOCAL_MACHINE": cells[1]}
        wanted = kafka_server.rust_supervisor_wanted(lambda hive, name: values[hive] if name == "ServerEngine" else None)
        assert ("rust" if wanted else "python") == cells[4], row


def hand_over(tmp_path, code: str, clock=time.monotonic):
    """hand_over_to_rust with the switch on "rust" and a Python program (`code`) for Koaxia TTS.exe: its answer, what
    server.log then says, and what the console file holds. The log is written as the server writes it."""
    log_path, console = tmp_path / "server.log", tmp_path / "server_console.log"
    root = logging.getLogger()
    before = root.handlers[:]
    root.handlers[:] = []
    kafka_server.setup_logging(str(log_path), False)
    try:
        log = logging.getLogger("kafkatts")
        answer = kafka_server.hand_over_to_rust(
            log, [], console, wanted=True, clock=clock,
            command_for=lambda argv, python, script: [sys.executable, "-c", code, str(log_path)])
        log.info("the line after")
    finally:
        for handler in root.handlers:
            handler.close()
        root.handlers[:] = before
    return answer, log_path.read_text(encoding="utf-8"), console.read_text(encoding="utf-8") if console.exists() else ""


def test_a_rust_supervisor_that_fails_at_once_gives_way_to_the_python_one(tmp_path):
    answer, log, console = hand_over(tmp_path, "import sys; print('why it failed', file=sys.stderr); sys.exit(3)")
    assert answer is None, "this supervisor runs"
    assert "exit code 3 (see server_console.log): running the Python one" in log
    assert "why it failed" in console


def test_a_rust_supervisor_that_cannot_be_started_gives_way_too(tmp_path, monkeypatch):
    log = logging.getLogger("kafkatts")
    for command in (None, [str(tmp_path / "not there.exe"), "--server"]):
        assert kafka_server.hand_over_to_rust(log, [], tmp_path / "c.log", wanted=True,
                                              command_for=lambda *a: command) is None
    # The app saw it fail and says so: it is not tried once more
    monkeypatch.setenv("KAFKA_TTS_SUPERVISOR", "python")
    assert kafka_server.hand_over_to_rust(log, [], tmp_path / "c.log", wanted=True,
                                          command_for=lambda *a: pytest.fail("tried again")) is None


def test_a_rust_supervisor_that_ran_ends_as_the_server_did(tmp_path):
    assert hand_over(tmp_path, "pass")[0] == 0
    # It ran for a while and then stopped: whatever started this server decides, as when the Python one stops
    times = iter([0.0, 61.0])
    answer, log, _ = hand_over(tmp_path, "import sys; sys.exit(3)", clock=lambda: next(times))
    assert answer == 3
    assert "ended after 61.0 s with exit code 3" in log and "running the Python one" not in log


def test_the_rust_supervisor_can_move_a_full_log_while_this_process_waits(tmp_path):
    """Windows moves no file that a process has open: server.log would grow past its 2 MB for as long as the
    launcher waited. The launcher lets go of it, and opens it again to say how it ended."""
    answer, log, console = hand_over(tmp_path, "import os, sys; os.rename(sys.argv[1], sys.argv[1] + '.1'); sys.exit(1)")
    assert answer is None and "Error" not in console, console
    assert "runs the server" in (tmp_path / "server.log.1").read_text(encoding="utf-8")
    assert "exit code 1" in log and "the line after" in log and "runs the server" not in log


def test_exit_codes_read_as_people_look_them_up():
    assert [kafka_server.exit_code_text(c) for c in (0, 2, 3221225477, -1073741819, -9)] == [
        "0", "2", "0xC0000005", "0xC0000005", "0xFFFFFFF7"]


def test_quit_while_the_rust_supervisor_was_failing_starts_nothing(tmp_path, monkeypatch):
    log = tmp_path / "server.log"
    voice = tmp_path / "voice.onnx"
    voice.write_bytes(b"")

    def failed_meanwhile(*args, **kwargs):
        quit_flag_path(tmp_path).write_text("quit")
        return None

    monkeypatch.setattr(kafka_server, "hand_over_to_rust", failed_meanwhile)
    monkeypatch.setattr(kafka_server, "resolve_startup_voice_settings", lambda *a: pytest.fail("it started"))
    argv = ["--stub", "--piper", str(voice), "--log", str(log)]
    assert kafka_server.main(argv) == 0


def test_the_rust_supervisor_gets_this_servers_own_options(tmp_path):
    script = tmp_path / "kit" / "server" / "kafka_server.py"
    exe = tmp_path / "kit" / "Koaxia TTS.exe"
    old = tmp_path / "kit" / "True Kafka TTS.exe"
    argv = ["--checkpoint", "C:\\m", "--piper", "p.onnx", "--port", "41729"]
    assert kafka_server.rust_supervisor_command(argv, "pythonw.exe", script, exists=lambda p: False) is None
    assert kafka_server.rust_supervisor_command(argv, "pythonw.exe", script, exists=lambda p: p == str(exe)) == [
        str(exe), "--server", "--python", "pythonw.exe", str(script), *argv]
    # An install from before the rename (Koaxia TTS) has the app as True Kafka TTS.exe
    assert kafka_server.rust_supervisor_command(argv, "pythonw.exe", script, exists=lambda p: p == str(old)) == [
        str(old), "--server", "--python", "pythonw.exe", str(script), *argv]
    # Both there: the new name
    assert kafka_server.rust_supervisor_command(argv, "pythonw.exe", script, exists=lambda p: True)[0] == str(exe)


def test_a_crash_in_the_piper_process_leaves_a_trace():
    """The Rust supervisor runs Piper in a process of its own: a native crash there (onnxruntime) must end it at once
    and say where in its console file, as in the server's own process."""
    code = ("import faulthandler, sys; from kafkatts import piper_proc; piper_proc.main(['--piper', 'none.onnx']); "
            "sys.stderr.write('trace on' if faulthandler.is_enabled() else 'trace off')")
    done = subprocess.run([sys.executable, "-c", code], cwd=Path(kafka_server.__file__).parent, timeout=90,
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    assert done.stderr.endswith(b"trace on"), done.stderr[-2000:]
