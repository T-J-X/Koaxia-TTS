"""The Quit marker (a quit app keeps the voice down) and starting the worker past a venv's launcher on Windows."""

import os
import socket
import time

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


def test_the_server_engine_switch_chooses_the_supervisor():
    """ServerEngine (HKCU, then HKLM): "rust" runs Koaxia TTS.exe --server instead of this supervisor; the
    default, and anything else, keeps the Python one."""
    def reader(values):
        return lambda hive, name: values.get(hive) if name == "ServerEngine" else None

    assert not kafka_server.rust_supervisor_wanted(reader({}))
    assert kafka_server.rust_supervisor_wanted(reader({"HKEY_LOCAL_MACHINE": "rust"}))
    assert kafka_server.rust_supervisor_wanted(reader({"HKEY_CURRENT_USER": " Rust "}))
    assert not kafka_server.rust_supervisor_wanted(reader({"HKEY_CURRENT_USER": "python", "HKEY_LOCAL_MACHINE": "rust"}))
    assert not kafka_server.rust_supervisor_wanted(reader({"HKEY_LOCAL_MACHINE": "rusty"}))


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
