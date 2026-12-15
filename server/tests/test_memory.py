"""Memory: one model resident at a time, and none in the supervisor (docs/ALPHA_TODO.md section 5).

The model lives in the worker, a child process: a swap ends that process (its RAM and VRAM go with it)
and starts a new one on the new model. The supervisor itself never imports torch or builds a backend.
Also the idle unload default: 10 minutes for a GPU model (Qwen3-TTS), off for LuxTTS, unless chosen.

The swap runs real worker processes (kafka_server.py --worker --stub) under a Supervisor, in a fresh
interpreter, so that what the supervisor's process holds is not mixed up with what this test run imported.
"""

from __future__ import annotations

import gc
import json
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
SERVER_DIR = HERE.parent
SERVER = SERVER_DIR / "kafka_server.py"
# What a model in this process would have brought in.
MODEL_MODULES = ("torch", "transformers", "qwen_tts", "faster_qwen3_tts", "zipvoice", "kafkatts.luxtts",
                 "kafkatts.streaming", "kafkatts.zipvoice_arch")


def _install_fake_models(models_dir: Path) -> None:
    """Qwen3-TTS 0.6B Base and LuxTTS, complete as far as ModelManager can tell (the stub worker never
    reads them)."""
    qwen = models_dir / "Qwen--Qwen3-TTS-12Hz-0.6B-Base"
    qwen.mkdir(parents=True)
    (qwen / "config.json").write_text('{"tts_model_type": "base"}', encoding="utf-8")
    (qwen / "model.safetensors").write_bytes(b"weights")
    lux = models_dir / "YatharthS--LuxTTS"
    (lux / "vocoder").mkdir(parents=True)
    for rel in ("config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin"):
        (lux / rel).write_bytes(b"x")


def _our_processes(children) -> list:
    """The supervisor's running children that are programs of ours. Windows gives every console program started
    hidden (CREATE_NO_WINDOW) a console host of its own, conhost.exe: that is Windows', not a model holder."""
    import psutil
    out = []
    for c in children:
        try:
            if c.is_running() and c.status() != psutil.STATUS_ZOMBIE and c.name().lower() != "conhost.exe":
                out.append(c)
        except psutil.Error:
            pass  # ended while being looked at
    return out


def _swap_twice(work: str) -> None:
    """Runs in a fresh interpreter (see test_a_model_swap_ends_the_old_worker_and_the_supervisor_holds_no_model):
    a Supervisor with a real stub worker, swapped to Qwen 0.6B and then LuxTTS. Prints what it saw as JSON."""
    from kafkatts import supervisor
    from kafkatts.backends import Backend
    from kafkatts.models import ModelManager
    from kafkatts.supervisor import PiperFallback, Supervisor, Worker, make_supervisor_server
    from kafkatts.textnorm import LexiconFile

    supervisor.POLL_S = 0.2
    root = Path(work)
    _install_fake_models(root / "models")
    command = [sys.executable, str(SERVER), "--worker", "--stub", "--stub-speed", "20", "--backend", "qwen",
               "--log", str(root / "qwen.log")]
    sup = Supervisor(Worker(command, cwd=str(SERVER_DIR)), PiperFallback(None), LexiconFile(SERVER_DIR / "lexicon.txt"),
                     models=ModelManager(state_dir=root), state_dir=root, idle_unload_minutes=None)
    server = make_supervisor_server(sup, "127.0.0.1", 0)
    threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True).start()
    sup.start()

    def ready_worker():
        until = time.monotonic() + 120
        while time.monotonic() < until:
            if sup.worker.ready and (sup.worker.snapshot or {}).get("state") == "ready":
                return sup.worker.proc
            time.sleep(0.1)
        raise AssertionError("the stub worker did not get ready")

    seen = {"workers": [], "old_exit_codes": [], "answers": [], "idle": [], "children": []}
    try:
        proc = ready_worker()
        seen["workers"].append(proc.pid)
        seen["idle"].append(sup.health()["idle_unload_minutes"])
        for model_id in ("qwen-0.6b", "luxtts"):
            old = proc
            status, body = sup.select_model(model_id)
            seen["answers"].append([status, body.get("action"), body.get("error")])
            seen["old_exit_codes"].append(old.poll())  # select_model returns once the old worker is gone
            proc = ready_worker()
            seen["workers"].append(proc.pid)
            seen["idle"].append(sup.health()["idle_unload_minutes"])
            try:
                import psutil
                kids = _our_processes(psutil.Process().children(recursive=True))
                seen["children"].append(sorted(c.pid for c in kids))
                seen.setdefault("children_names", []).append(sorted(c.name() for c in kids))
            except ImportError:
                seen["children"].append(None)
        gc.collect()
        seen["model_modules"] = sorted(m for m in sys.modules
                                       if any(m == x or m.startswith(x + ".") for x in MODEL_MODULES))
        seen["backends"] = [type(o).__name__ for o in gc.get_objects() if isinstance(o, Backend)]
        seen["argv_tail"] = sup.worker.argv[-4:]
    finally:
        sup.worker.stop()
        server.shutdown()
        server.server_close()
    print("RESULT " + json.dumps(seen))


def _swap_twice_over_http(tmp_path, supervisors) -> dict:
    """The same swap against the Rust supervisor, over its HTTP API (it never imports Python at all)."""
    import psutil

    from supervisors import call, pid_alive, wait_for

    root = tmp_path / "state"
    _install_fake_models(root / "models")
    sup = supervisors(models=True, state_dir=root, timings={"poll": 0.2},
                      worker=("--stub", "--stub-speed", "20", "--backend", "qwen"))

    def ready_worker():
        h = wait_for(lambda: (lambda x: x if x and x.get("state") == "ready" and x["worker"]["pid"] else None)(sup.health()),
                     120, "the stub worker ready")
        return h["worker"]["pid"]

    def idle():
        return json.loads(call(sup.port, "GET", "/health")[2])["idle_unload_minutes"]

    seen = {"workers": [], "old_exit_codes": [], "answers": [], "idle": [], "children": []}
    pid = ready_worker()
    seen["workers"].append(pid)
    seen["idle"].append(idle())
    for model_id in ("qwen-0.6b", "luxtts"):
        old = pid
        status, _, data = call(sup.port, "POST", "/model", {"id": model_id})
        body = json.loads(data)
        seen["answers"].append([status, body.get("action"), body.get("error")])
        seen["old_exit_codes"].append(None if pid_alive(old) else 0)  # /model returns once the old worker is gone
        pid = wait_for(lambda: (lambda p: p if p and p != old else None)(ready_worker()), 120, "a new worker")
        seen["workers"].append(pid)
        seen["idle"].append(idle())
        kids = _our_processes(psutil.Process(sup.proc.pid).children(recursive=True))
        seen["children"].append(sorted(c.pid for c in kids))
        seen.setdefault("children_names", []).append(sorted(c.name() for c in kids))
    seen["model_modules"], seen["backends"] = [], []  # no Python in the Rust supervisor at all
    seen["argv_tail"] = sup.worker_argv()[-4:]
    return seen


def test_a_model_swap_ends_the_old_worker_and_the_supervisor_holds_no_model(tmp_path, supervisor_kind, supervisors):
    if supervisor_kind == "rust":
        pytest.importorskip("psutil")
        seen = _swap_twice_over_http(tmp_path, supervisors)
    else:
        code = (f"import sys; sys.path[:0] = [{str(SERVER_DIR)!r}, {str(HERE)!r}]; "
                f"import test_memory; test_memory._swap_twice({str(tmp_path)!r})")
        proc = subprocess.run([sys.executable, "-c", code], cwd=str(SERVER_DIR), capture_output=True, text=True,
                              timeout=600)
        assert proc.returncode == 0, proc.stdout[-3000:] + proc.stderr[-3000:]
        line = next(x for x in proc.stdout.splitlines() if x.startswith("RESULT "))
        seen = json.loads(line[len("RESULT "):])

    assert [a[:2] for a in seen["answers"]] == [[200, "switched"], [200, "switched"]], seen["answers"]
    # Each swap ended the old worker before it returned, and a new process took over.
    assert all(code is not None for code in seen["old_exit_codes"]), seen
    assert len(set(seen["workers"])) == 3, seen["workers"]
    for pids, current in zip(seen["children"], seen["workers"][1:]):
        if pids is not None:  # psutil is there: the one child is the current worker, the old ones are gone
            assert pids == [current], (pids, current)
    # The supervisor never loaded a model: no torch, no model package, no backend object.
    assert seen["model_modules"] == [], seen["model_modules"]
    assert seen["backends"] == [], seen["backends"]
    assert seen["argv_tail"][-2:] == ["--backend", "luxtts"]
    # Idle unload, never chosen: the worker gives Qwen3-TTS 10 minutes and LuxTTS none.
    assert seen["idle"] == [10.0, 10.0, 0.0], seen["idle"]


# ---- the idle unload default ------------------------------------------------------------------------

def test_idle_unload_default_is_10_minutes_for_qwen_and_off_for_luxtts(tmp_path):
    import kafka_server
    from kafkatts.backends import (GPU_IDLE_UNLOAD_MINUTES, default_idle_unload_minutes, load_voice_settings,
                                   resolve_idle_unload_minutes, save_voice_settings)

    assert GPU_IDLE_UNLOAD_MINUTES == 10.0
    assert default_idle_unload_minutes("qwen") == 10.0 and default_idle_unload_minutes("luxtts") == 0.0
    state = tmp_path / "state"

    def startup(*argv):
        return kafka_server.resolve_startup_idle_unload_minutes(kafka_server.parse_args(list(argv)), state)

    piper = tmp_path / "voice.onnx"
    piper.write_bytes(b"onnx")
    # Nothing chosen: by the worker's model; the supervisor (no model of its own) leaves it to the worker.
    assert startup("--stub") == 10.0
    assert startup("--stub", "--backend", "luxtts") == 0.0
    assert startup("--checkpoint", "ckpt", "--backend", "luxtts", "--worker") == 0.0
    assert startup("--stub", "--piper", str(piper)) is None
    assert resolve_idle_unload_minutes(None, state, None) is None
    # Given on the command line: that, for any model.
    assert startup("--stub", "--backend", "luxtts", "--idle-unload-minutes", "3") == 3.0
    assert startup("--stub", "--piper", str(piper), "--idle-unload-minutes", "0") == 0.0
    # Saving consistency or seed alone chooses nothing: still automatic.
    save_voice_settings(state, "expressive", 7)
    assert load_voice_settings(state)["idle_unload_minutes"] is None
    assert json.loads((state / "voice-settings.json").read_text(encoding="utf-8")) == {"consistency": "expressive", "seed": 7}
    assert startup("--stub", "--backend", "luxtts") == 0.0 and startup("--stub") == 10.0
    # Saved (Voice Studio's setting): that, for any model, until the command line says otherwise.
    save_voice_settings(state, "expressive", 7, 0.0)
    assert startup("--stub") == 0.0 and startup("--stub", "--piper", str(piper)) == 0.0
    save_voice_settings(state, "consistent", 7)  # a later save without it keeps the choice
    assert startup("--stub", "--backend", "luxtts") == 0.0
    save_voice_settings(state, "consistent", 7, 25)
    assert startup("--stub", "--backend", "luxtts") == 25.0
    assert startup("--stub", "--idle-unload-minutes", "2") == 2.0


def _idle_unload_over_http(tmp_path, supervisors):
    """The same rules against the Rust supervisor, over its HTTP API: what the worker is started with is read
    from its command line."""
    pytest.importorskip("psutil")
    from kafkatts.backends import load_voice_settings
    from supervisors import call, wait_for

    root = tmp_path / "state"
    _install_fake_models(root / "models")
    sup = supervisors(models=True, state_dir=root, timings={"poll": 0.2},
                      worker=("--stub", "--stub-speed", "20", "--backend", "qwen"))

    def get(path):
        return json.loads(call(sup.port, "GET", path)[2])

    def post(path, body):
        status, _, data = call(sup.port, "POST", path, body)
        return status, json.loads(data)

    def new_worker(old):
        h = wait_for(lambda: (lambda x: x if x and x.get("state") == "ready" and x["worker"]["pid"] not in (None, old)
                              else None)(sup.health()), 60, "a new worker")
        return h["worker"]["pid"]

    pid = new_worker(None)
    vs = get("/voice-settings")
    assert vs["idle_unload_minutes"] == 10.0 and vs["idle_unload_auto"] is True
    assert post("/model", {"id": "luxtts"})[0] == 200
    pid = new_worker(pid)
    assert get("/voice-settings")["idle_unload_minutes"] == 0.0

    # A new preset restarts the worker; the idle unload stays automatic: not saved, not on its command line.
    status, body = post("/voice-settings", {"consistency": "expressive"})
    assert status == 200 and body["restarting"] is True and body["idle_unload_minutes"] == 0.0
    pid = new_worker(pid)
    assert "--idle-unload-minutes" not in sup.worker_argv()
    assert load_voice_settings(root)["idle_unload_minutes"] is None
    assert post("/model", {"id": "qwen-0.6b"})[0] == 200
    pid = new_worker(pid)
    assert get("/voice-settings")["idle_unload_minutes"] == 10.0

    # Chosen (even 0, "never"): saved, on the worker's command line, and kept across swaps.
    status, body = post("/voice-settings", {"idle_unload_minutes": 0})
    assert status == 200 and body["idle_unload_minutes"] == 0.0 and body["restarting"] is False
    assert get("/voice-settings")["idle_unload_auto"] is False
    assert load_voice_settings(root)["idle_unload_minutes"] == 0.0
    assert post("/model", {"id": "luxtts"})[0] == 200
    pid = new_worker(pid)
    argv = sup.worker_argv()
    assert argv[argv.index("--idle-unload-minutes") + 1] == "0.0"
    assert get("/voice-settings")["idle_unload_minutes"] == 0.0
    status, body = post("/voice-settings", {"consistency": "deterministic"})
    assert body["idle_unload_minutes"] == 0.0
    pid = new_worker(pid)
    assert "--idle-unload-minutes" in sup.worker_argv()

    # A supervisor started with a value (the command line or the saved choice) is not automatic.
    fixed = supervisors(fake_worker="pass", idle_unload_minutes=4.0, worker=("--stub", "--backend", "luxtts"))
    vs = json.loads(call(fixed.port, "GET", "/voice-settings")[2])
    assert vs["idle_unload_minutes"] == 4.0 and vs["idle_unload_auto"] is False


def test_supervisor_idle_unload_follows_the_model_until_chosen(tmp_path, supervisor_kind, supervisors):
    if supervisor_kind == "rust":
        _idle_unload_over_http(tmp_path, supervisors)
        return
    from kafkatts.backends import load_voice_settings
    from kafkatts.supervisor import PiperFallback, Supervisor, Worker, replace_worker_model_args
    from kafkatts.textnorm import LexiconFile

    replaced = []
    worker = Worker(["python", "kafka_server.py", "--worker", "--checkpoint", "ckpt", "--backend", "qwen"])
    worker.replace_argv = lambda new_argv: (replaced.append(new_argv), setattr(worker, "argv", list(new_argv)))
    sup = Supervisor(worker, PiperFallback(None), LexiconFile(SERVER_DIR / "lexicon.txt"), state_dir=tmp_path,
                     idle_unload_minutes=None)
    vs = sup.voice_settings()
    assert vs["idle_unload_minutes"] == 10.0 and vs["idle_unload_auto"] is True
    assert sup.health()["idle_unload_minutes"] == 10.0  # no worker answer yet: the same rule
    worker.argv = replace_worker_model_args(worker.argv, "lux", "luxtts")
    assert sup.voice_settings()["idle_unload_minutes"] == 0.0

    # A new preset restarts the worker; the idle unload stays automatic: not saved, not on its command line.
    status, body = sup.set_voice_settings(consistency="expressive")
    assert status == 200 and body["restarting"] is True and body["idle_unload_minutes"] == 0.0
    assert "--idle-unload-minutes" not in replaced[-1]
    assert load_voice_settings(tmp_path)["idle_unload_minutes"] is None
    worker.argv = replace_worker_model_args(worker.argv, "qwen06", "qwen")
    assert sup.voice_settings()["idle_unload_minutes"] == 10.0

    # Chosen (even 0, "never"): saved, on the worker's command line, and kept across swaps.
    status, body = sup.set_voice_settings(idle_unload_minutes=0)
    assert status == 200 and body["idle_unload_minutes"] == 0.0 and body["restarting"] is False
    assert sup.voice_settings()["idle_unload_auto"] is False
    assert load_voice_settings(tmp_path)["idle_unload_minutes"] == 0.0
    assert worker.argv[worker.argv.index("--idle-unload-minutes") + 1] == "0.0"
    swapped = replace_worker_model_args(worker.argv, "lux", "luxtts")
    assert "--idle-unload-minutes" in swapped
    worker.argv = swapped
    assert sup.voice_settings()["idle_unload_minutes"] == 0.0
    status, body = sup.set_voice_settings(consistency="deterministic")
    assert body["idle_unload_minutes"] == 0.0 and "--idle-unload-minutes" in replaced[-1]

    # A Supervisor made with a value (the command line or the saved choice) is not automatic.
    fixed = Supervisor(Worker(["python", "kafka_server.py", "--backend", "luxtts"]), PiperFallback(None),
                       LexiconFile(SERVER_DIR / "lexicon.txt"), idle_unload_minutes=4.0)
    assert fixed.voice_settings()["idle_unload_minutes"] == 4.0 and fixed.voice_settings()["idle_unload_auto"] is False


@pytest.mark.parametrize("given", [None, 3.0])
def test_worker_saves_idle_unload_only_when_chosen(tmp_path, given):
    from kafkatts.backends import StubBackend, load_voice_settings
    from kafkatts.httpd import Service
    from kafkatts.textnorm import LexiconFile

    backend = StubBackend()
    backend.ensure_loaded(background=False)
    svc = Service(backend, LexiconFile(SERVER_DIR / "lexicon.txt"), idle_unload_s=600.0, state_dir=tmp_path)
    status, body = svc.set_voice_settings(consistency="expressive", idle_unload_minutes=given)
    assert status == 200
    assert body["idle_unload_minutes"] == (10.0 if given is None else given)
    assert load_voice_settings(tmp_path)["idle_unload_minutes"] == given
