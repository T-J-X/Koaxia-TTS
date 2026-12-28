"""The two supervisors the server tests run against: the Python one (kafkatts/supervisor.py, in this process) and
the Rust one (Koaxia TTS.exe --server, app/core/src/server, a process of its own). A test takes the
`supervisor_kind` fixture ("python" or "rust") and starts one with `start(kind, ...)`; what it gets back answers
the same questions either way: its port, its /health, the worker's pid and port, Piper's state.

The Rust supervisor is the exe named by KAFKA_TTS_RUST_SUPERVISOR (Koaxia TTS.exe, run with --server), or
the test build app/target/debug/kafka_supervisor that `cargo build -p kafka_app_core --features test-hooks
--bin kafka_supervisor` makes. Without either its tests are skipped, unless KAFKA_TTS_REQUIRE_RUST is set (CI).
It reads the test stand-ins only when built with the test-hooks feature: shorter times (KAFKA_TTS_TEST_TIMINGS),
a Hugging Face server (KAFKA_TTS_TEST_HF_ENDPOINT), the hardware (KAFKA_TTS_TEST_HARDWARE) and the free disk
space (KAFKA_TTS_TEST_DISK_FREE). The Python one gets the same through monkeypatch. KAFKA_TTS_TEST_VOICE is a voice
folder for the model that only the Rust one has.
"""

from __future__ import annotations

import http.client
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Optional

import pytest

HERE = Path(__file__).resolve().parent
SERVER_DIR = HERE.parent
ROOT = SERVER_DIR.parent
SERVER = SERVER_DIR / "kafka_server.py"
FAKE_WORKER = HERE / "fake_worker.py"
VOICE = ROOT / "piper" / "en_US-kafka-medium.onnx"
LEXICON = SERVER_DIR / "lexicon.txt"
KINDS = ("python", "rust")


def rust_exe() -> Optional[Path]:
    named = os.environ.get("KAFKA_TTS_RUST_SUPERVISOR")
    if named:
        return Path(named)
    suffix = ".exe" if sys.platform == "win32" else ""
    built = ROOT / "app" / "target" / "debug" / f"kafka_supervisor{suffix}"
    return built if built.is_file() else None


def skip_unless_available(kind: str) -> None:
    if kind == "rust" and rust_exe() is None:
        if os.environ.get("KAFKA_TTS_REQUIRE_RUST"):
            pytest.fail("the Rust supervisor is required (KAFKA_TTS_REQUIRE_RUST) but was not found")
        pytest.skip("the Rust supervisor is not built (cargo build -p kafka_app_core --features test-hooks)")


def pid_alive(pid: Optional[int]) -> bool:
    """Whether a process runs (a zombie, ended but not yet waited for, does not)."""
    if not pid:
        return False
    if sys.platform == "win32":
        import ctypes
        k32 = ctypes.WinDLL("kernel32")
        handle = k32.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not handle:
            return False
        try:
            code = ctypes.c_ulong()
            return bool(k32.GetExitCodeProcess(handle, ctypes.byref(code))) and code.value == 259  # STILL_ACTIVE
        finally:
            k32.CloseHandle(handle)
    try:
        with open(f"/proc/{pid}/stat", encoding="ascii") as f:
            return f.read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError:
        pass
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def kill_pid(pid: int) -> None:
    try:
        os.kill(pid, signal.SIGTERM if sys.platform == "win32" else signal.SIGKILL)  # TerminateProcess on Windows
    except OSError:
        pass


def call(port: int, method: str, path: str, body=None, headers=None, timeout: float = 10.0):
    """(status, headers, body bytes)."""
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
            headers = {"Content-Type": "application/json", **(headers or {})}
        conn.request(method, path, body=body, headers=headers or {})
        reply = conn.getresponse()
        return reply.status, dict(reply.getheaders()), reply.read()
    finally:
        conn.close()


class Running:
    """One supervisor under test."""

    kind: str
    port: int
    state_dir: Path

    def health(self, timeout: float = 5.0) -> Optional[dict]:
        try:
            status, _, data = call(self.port, "GET", "/health", timeout=timeout)
        except (OSError, http.client.HTTPException):
            return None
        return json.loads(data) if status == 200 else None

    def get(self, path: str):
        status, _, data = call(self.port, "GET", path)
        return status, json.loads(data)

    def post(self, path: str, body: Optional[dict] = None):
        status, _, data = call(self.port, "POST", path, {} if body is None else body)
        return status, json.loads(data)

    def _worker(self) -> dict:
        return (self.health() or {}).get("worker") or {}

    @property
    def worker_pid(self) -> Optional[int]:
        return self._worker().get("pid")

    @property
    def worker_starts(self) -> int:
        return int(self._worker().get("starts") or 0)

    @property
    def piper_state(self) -> str:
        return ((self.health() or {}).get("piper") or {}).get("state")

    @property
    def parked(self) -> bool:
        return bool((self.health() or {}).get("parked"))

    @property
    def worker_port(self) -> int:
        raise NotImplementedError

    def worker_argv(self) -> list[str]:
        raise NotImplementedError

    def kill_worker(self) -> None:
        kill_pid(self.worker_pid)

    def stop(self) -> None:
        raise NotImplementedError


class PythonSupervisor(Running):
    kind = "python"

    def __init__(self, sup, server, state_dir: Path):
        self.sup, self.server, self.state_dir = sup, server, state_dir
        self.port = server.server_address[1]

    @property
    def worker_port(self) -> int:
        return self.sup.worker.port

    @property
    def piper_state(self) -> str:
        return self.sup.piper.state

    @property
    def parked(self) -> bool:
        return self.sup.worker.parked

    @property
    def worker_starts(self) -> int:
        return self.sup.worker.starts

    def worker_argv(self) -> list[str]:
        return list(self.sup.worker.argv)

    def stop(self) -> None:
        self.sup.worker.stop()
        self.server.shutdown()
        self.server.server_close()


class RustSupervisor(Running):
    kind = "rust"

    def __init__(self, proc: subprocess.Popen, log: Path, state_dir: Path):
        self.proc, self.log, self.state_dir = proc, log, state_dir
        self.port = 0
        until = time.monotonic() + 30
        while time.monotonic() < until:
            m = re.search(r"listening on http://[^:]+:(\d+)", self.log_text())
            if m:
                self.port = int(m.group(1))
                return
            if proc.poll() is not None:
                raise AssertionError(f"the Rust supervisor stopped (exit code {proc.returncode}): {self.log_text()[-2000:]}")
            time.sleep(0.05)
        raise AssertionError("the Rust supervisor did not listen: " + self.log_text()[-2000:])

    def log_text(self) -> str:
        try:
            return self.log.read_text(encoding="utf-8", errors="replace")
        except OSError:
            return ""

    def _worker_start(self) -> tuple[list[str], int]:
        """Read what the Rust supervisor gave the current child, independent of the model name in the log."""
        import psutil
        pid = self.worker_pid
        if not pid:
            raise AssertionError("expected a live voice worker")
        argv = psutil.Process(pid).cmdline()
        # Worker::start appends these four arguments after the model's own options.
        if len(argv) < 4 or argv[-4] != "--port" or argv[-2:] != ["--parent-pid", str(self.proc.pid)]:
            raise AssertionError(f"worker {pid} does not have this supervisor's launch arguments")
        port = int(argv[-3])
        if not 1 <= port <= 65535:
            raise AssertionError(f"worker {pid} has no listening port")
        return argv[:-4], port

    @property
    def worker_port(self) -> int:
        return self._worker_start()[1]

    def worker_argv(self) -> list[str]:
        """The model arguments, without the port and parent PID added on each start."""
        return self._worker_start()[0]

    def stop(self) -> None:
        # Quit in the app leaves the marker: the supervisor ends its worker and Piper and exits.
        (self.state_dir / "app-quit.flag").write_text("", encoding="ascii")
        try:
            self.proc.wait(10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(10)


def make_voice(folder: Path, state: Optional[Path] = None) -> Path:
    """A voice folder for `start(voice=...)`, with nothing in it that a stub would read. `state`: also the model that a
    supervisor with that state folder starts with."""
    folder.mkdir(parents=True)
    (folder / "voice.json").write_text("{}", encoding="ascii")
    if state is not None:
        state.mkdir(parents=True, exist_ok=True)
        (state / "active-model.json").write_text(json.dumps({"model_id": "sovits-v2pro"}), encoding="ascii")
    return folder


def start(kind: str, tmp_path: Path, monkeypatch=None, *, worker: tuple = ("--stub", "--stub-speed", "20"),
          piper: bool = False, fake_worker: Optional[str] = None, models: bool = False,
          checkpoint: Optional[Path] = None, timings: Optional[dict] = None, hf_endpoint: Optional[str] = None,
          hardware: Optional[dict] = None, disk_free: Optional[int] = None, start_worker: bool = True,
          idle_unload_minutes: Optional[float] = None, state_dir: Optional[Path] = None,
          voice: Optional[Path] = None) -> Running:
    """Starts a supervisor of `kind` with a worker of `kind`'s own making: kafka_server.py --worker with the
    options in `worker`, or fake_worker.py in mode `fake_worker`. Its logs and state go in `tmp_path/state`.
    `start_worker=False` (Python only): the worker is never started, as a Supervisor without start().
    `voice`: a voice folder (`make_voice`) for the model that only the Rust one lists and speaks with itself."""
    skip_unless_available(kind)
    state = state_dir or tmp_path / "state"
    state.mkdir(parents=True, exist_ok=True)
    script = FAKE_WORKER if fake_worker else SERVER
    env_fake = {"KAFKA_TTS_FAKE_WORKER": fake_worker} if fake_worker else {}
    if kind == "python":
        from kafkatts import models as models_mod
        from kafkatts import supervisor
        from kafkatts.models import ModelManager
        from kafkatts.supervisor import PiperFallback, Supervisor, Worker, make_supervisor_server
        from kafkatts.textnorm import LexiconFile

        assert monkeypatch is not None
        for name, value in (timings or {}).items():
            monkeypatch.setattr(supervisor, name.upper() + "_S" if name != "slow_lines_to_restart" else name.upper(), value)
        for k, v in env_fake.items():
            monkeypatch.setenv(k, v)
        if hf_endpoint is not None:
            monkeypatch.setattr(models_mod, "HF_ENDPOINT", hf_endpoint)
        if hardware is not None:
            monkeypatch.setattr(supervisor, "detect_hardware", lambda *_a, **_k: hardware)
        if disk_free is not None:
            monkeypatch.setattr(models_mod.shutil, "disk_usage", lambda _p: type("U", (), {"free": disk_free})())
        command = [sys.executable, str(script), "--worker", *worker, "--log", str(state / "qwen.log")]
        mm = ModelManager(state_dir=state, bundled_checkpoint=checkpoint) if models else None
        if mm is not None and not fake_worker and "--stub" not in worker:
            from kafkatts.supervisor import replace_worker_model_args
            ckpt, backend = mm.active_checkpoint_and_backend()
            command = replace_worker_model_args(command, ckpt, backend)
        sup = Supervisor(Worker(command, cwd=str(SERVER_DIR)), PiperFallback(str(VOICE) if piper else None),
                         LexiconFile(LEXICON), models=mm, state_dir=state, idle_unload_minutes=idle_unload_minutes)
        server = make_supervisor_server(sup, "127.0.0.1", 0)
        threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
        if start_worker:
            sup.start()
        elif piper:
            threading.Thread(target=sup.piper.load, daemon=True).start()
        return PythonSupervisor(sup, server, state)

    exe = rust_exe()
    command = [str(exe)]
    if "kafka_supervisor" not in exe.name:
        command.append("--server")
    command += ["--python", sys.executable, str(script), *worker, "--port", "0", "--log", str(state / "server.log"),
                "--lexicon", str(LEXICON)]
    if checkpoint is not None and "--checkpoint" not in worker:
        command += ["--checkpoint", str(checkpoint)]
    if piper:
        command += ["--piper", str(VOICE)]
    if idle_unload_minutes is not None:
        command += ["--idle-unload-minutes", str(idle_unload_minutes)]
    env = dict(os.environ, **env_fake)
    env["PYTHONPATH"] = os.pathsep.join([str(SERVER_DIR), env.get("PYTHONPATH", "")]).rstrip(os.pathsep)
    env["LOCALAPPDATA"] = str(tmp_path)  # nothing of the real install's is read or written
    env.setdefault("KAFKA_TTS_TEST_TRANSPORT", "http")
    if timings:
        env["KAFKA_TTS_TEST_TIMINGS"] = ",".join(f"{k}={v}" for k, v in timings.items())
    if voice is not None:
        env["KAFKA_TTS_TEST_VOICE"] = str(voice)
    if hf_endpoint is not None:
        env["KAFKA_TTS_TEST_HF_ENDPOINT"] = hf_endpoint
    if hardware is not None:
        env["KAFKA_TTS_TEST_HARDWARE"] = json.dumps(hardware)
    if disk_free is not None:
        env["KAFKA_TTS_TEST_DISK_FREE"] = str(disk_free)
    proc = subprocess.Popen(command, cwd=str(SERVER_DIR), env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=open(state / "stderr.txt", "wb"))
    return RustSupervisor(proc, state / "server.log", state)


@pytest.fixture(params=KINDS)
def supervisor_kind(request):
    skip_unless_available(request.param)
    return request.param


@pytest.fixture()
def supervisors(tmp_path, monkeypatch, supervisor_kind):
    """`supervisors(**options)` starts one of this test's kind (more than one: each in its own folder); all are
    stopped after the test."""
    started: list[Running] = []

    def make(**options):
        folder = tmp_path / f"s{len(started)}"
        sup = start(supervisor_kind, folder, monkeypatch, **options)
        started.append(sup)
        return sup

    yield make
    for sup in started:
        sup.stop()


def wait_for(check, seconds, what):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        value = check()
        if value:
            return value
        time.sleep(0.1)
    raise AssertionError(f"timed out waiting for {what}")
