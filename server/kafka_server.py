"""The TTS server of Koaxia TTS: keeps the voice model on the GPU and streams speech to the
Windows SAPI voice (bridge/) over 127.0.0.1.

    python kafka_server.py --checkpoint Qwen/Qwen3-TTS-12Hz-1.7B-Base --ref-audio refs/kafka_ref_clean.wav --ref-text refs/kafka_ref_clean.txt
    python kafka_server.py --checkpoint <fine-tuned custom_voice checkpoint folder>
    python kafka_server.py --stub              (a test tone, no model or GPU needed)
    ... --piper piper/en_US-kafka-medium.onnx  (Kafka's Piper voice speaks while Qwen cannot)

With --piper this process owns the port and speaks with the Piper voice on the CPU, and runs Qwen3-TTS
in a child process that it starts again when it stops (kafkatts/supervisor.py). Without it, this
process is the Qwen3-TTS server itself, as the child process is.

Koaxia TTS starts it when the app opens (at logon, hidden in the tray) with the paths the installer found
(install/install.ps1); its log goes to %LOCALAPPDATA%\\KafkaTTS\\server.log unless --log says otherwise
(the Qwen3-TTS child's to qwen.log).
"""

from __future__ import annotations

import argparse
import json
import logging
import logging.handlers
import os
import sys
import time
import traceback
from pathlib import Path
from typing import Any, Optional

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

DEFAULT_PORT = 41729


def default_log_path() -> Path:
    base = os.environ.get("LOCALAPPDATA") or os.path.expanduser("~/.local/state")
    return Path(base) / "KafkaTTS" / "server.log"


def ensure_writable_numba_cache() -> None:
    """When installed under read-only Program Files, numba (imported by librosa/qwen_tts) retries
    thousands of failed temp-file creates in site-packages and stalls startup for 10+ minutes.
    Point its cache to the writable user log directory before anything imports numba."""
    if os.environ.get("NUMBA_CACHE_DIR"):
        return
    try:
        cache_dir = default_log_path().with_name("numba_cache")
        cache_dir.mkdir(parents=True, exist_ok=True)
        os.environ["NUMBA_CACHE_DIR"] = str(cache_dir)
    except OSError:
        pass


def give_missing_streams_a_file() -> Path | None:
    """Run by the scheduled task with pythonw there is no console: sys.stdout and sys.stderr are None, and
    a library that writes there anyway fails. faster-qwen3-tts wraps sys.stdout to hide qwen_tts's
    flash-attn notice, and its wrapper's write() on None raised "'NoneType' object has no attribute
    'write'", which stopped the model loading on Windows. Point them at server_console.log next to the
    log instead (what libraries print is kept there). Returns that file, or None with a console."""
    if sys.stdout is not None and sys.stderr is not None:
        return None
    path: Path | None = default_log_path().with_name("server_console.log")
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.exists() and path.stat().st_size > 2_000_000:
            path.unlink()
        stream = open(path, "a", encoding="utf-8", errors="replace", buffering=1)
    except OSError:
        stream, path = open(os.devnull, "w", encoding="utf-8"), None
    if sys.stdout is None:
        sys.stdout = stream
    if sys.stderr is None:
        sys.stderr = stream
    return path


def boost_worker_priority() -> None:
    """Raise the Qwen worker process to ABOVE_NORMAL on Windows so a foreground game's CPU threads
    do not starve the tiny per-token CUDA graph dispatches."""
    if sys.platform != "win32":
        return
    try:
        import ctypes
        above_normal = 0x00008000
        ctypes.windll.kernel32.SetPriorityClass(ctypes.windll.kernel32.GetCurrentProcess(), above_normal)
    except Exception:  # noqa: BLE001
        pass


def note_startup_failure(text: str) -> None:
    """Appends why the server stopped to the default log. Run by the scheduled task with pythonw, it
    has no console: a failure before logging is set up (a package that will not import, a bad
    argument) would otherwise leave no trace at all."""
    try:
        path = default_log_path()
        path.parent.mkdir(parents=True, exist_ok=True)
        with open(path, "a", encoding="utf-8") as f:
            f.write(f"{time.strftime('%Y-%m-%d %H:%M:%S')} ERROR the server did not start: {text.strip()}\n")
    except OSError:
        pass


def positive(text: str) -> float:
    value = float(text)
    if not 0.25 <= value <= 4.0:
        raise argparse.ArgumentTypeError(f"{text} is not between 0.25 and 4")
    return value


def not_negative(text: str) -> float:
    value = float(text)
    if value < 0:
        raise argparse.ArgumentTypeError(f"{text} is negative")
    return value


class _TrackStore(argparse.Action):
    """Store option value and record `dest` in `namespace._explicit` for CLI-vs-file precedence."""

    def __call__(self, parser, namespace, values, option_string=None):
        setattr(namespace, self.dest, values)
        explicit = getattr(namespace, "_explicit", None)
        if explicit is None:
            explicit = set()
            setattr(namespace, "_explicit", explicit)
        explicit.add(self.dest)


def parse_args(argv=None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--checkpoint", help="Qwen3-TTS custom_voice checkpoint folder (config.json, model.safetensors, speech_tokenizer/)")
    p.add_argument("--stub", action="store_true", help="no model: answer with a test tone")
    p.add_argument("--stub-speed", type=float, default=4.0, help="stub generation speed, times real time")
    p.add_argument("--stub-load-s", type=float, default=0.0, help="the stub's load takes this long (tests)")
    p.add_argument("--stub-fail", action="store_true", help="the stub's load fails (tests)")
    p.add_argument("--piper", default=None,
                   help="Kafka's Piper voice (.onnx): speaks on the CPU whenever Qwen3-TTS cannot; Qwen3-TTS "
                        "then runs in a child process")
    p.add_argument("--worker", action="store_true", help=argparse.SUPPRESS)  # the child process (--piper)
    p.add_argument("--parent-pid", type=int, default=None, help=argparse.SUPPRESS)
    p.add_argument("--speaker", default="kafka", help="the fine-tuned speaker (custom_voice checkpoints)")
    p.add_argument("--ref-audio", default=None,
                   help="clone this clip's voice (with a Base model) instead of a fine-tuned speaker")
    p.add_argument("--ref-text", default=None,
                   help="the reference clip's transcript: a .txt file or the text itself (without it, only "
                        "the voice is cloned, not the delivery)")
    p.add_argument("--sentence-pause-ms", type=not_negative, default=None, help="silence between sentences")
    p.add_argument("--comma-pause-ms", type=not_negative, default=None,
                   help="pauses inside a sentence (one per comma, dash, ellipsis) are made at least this long")
    p.add_argument("--tempo", type=positive, default=None, help="speed of long sentences (below 1: slower)")
    p.add_argument("--tempo-min-chars", type=int, default=None, help="how long a sentence must be for --tempo")
    p.add_argument("--air-db", type=float, default=None, help="high shelf from --air-hz up (dB; 0: off)")
    p.add_argument("--air-hz", type=float, default=None)
    p.add_argument("--seed", type=int, default=1234, action=_TrackStore,
                   help="random seed set before each sentence, so a line comes out the same every time (-1: off)")
    p.add_argument("--consistency", default="consistent", choices=["consistent", "deterministic", "expressive"],
                   action=_TrackStore,
                   help="Qwen3-TTS sampling consistency preset (consistent, deterministic, expressive)")
    p.add_argument("--temperature", type=float, default=None, action=_TrackStore,
                   help="override talker sampling temperature (> 0)")
    p.add_argument("--top-k", type=int, default=None, action=_TrackStore,
                   help="override talker top-k sampling (>= 0)")
    p.add_argument("--top-p", type=float, default=None, action=_TrackStore,
                   help="override talker nucleus top-p sampling in (0, 1]")
    p.add_argument("--repetition-penalty", type=float, default=None, action=_TrackStore,
                   help="override talker repetition penalty (> 0)")
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=int(os.environ.get("KAFKA_TTS_PORT", DEFAULT_PORT)))
    p.add_argument("--device", default="cuda:0")
    p.add_argument("--dtype", default="bfloat16", choices=["bfloat16", "float16", "float32"])
    p.add_argument("--attn", default="sdpa", help="attn_implementation (sdpa; flash_attention_2 if flash-attn is installed)")
    p.add_argument("--backend", default="qwen", type=str.lower,
                   help="neural backend: qwen (Qwen3-TTS 1.7B/0.6B), luxtts (distilled ZipVoice) or the id of an "
                        "engine in server/engines (docs/ADD_AN_ENGINE.md)")
    p.add_argument("--engine", default="auto", choices=["auto", "fast", "hf"],
                   help="fast: faster-qwen3-tts's CUDA-graph loop; hf: qwen_tts's own generate(); "
                        "auto: fast when faster-qwen3-tts is installed and there is a CUDA GPU")
    p.add_argument("--no-stream", action="store_true", help="generate whole sentences (qwen_tts's own path)")
    p.add_argument("--first-frames", type=int, default=2, help="frames (80 ms each) before the first audio goes out, at least")
    p.add_argument("--chunk-frames", type=int, default=2, help="frames per audio chunk after the first")
    p.add_argument("--idle-unload-minutes", type=not_negative, default=0.0, action=_TrackStore,
                   help="free the GPU after this long without a line (0: never). The next line then reloads it. "
                        "Default: the saved choice, else 10 for Qwen3-TTS and off for LuxTTS")
    p.add_argument("--cache-mb", type=int, default=64,
                   help="memory for lines said before, replayed at once when repeated (0: off)")
    p.add_argument("--lexicon", default=str(HERE / "lexicon.txt"))
    p.add_argument("--log", default=None, help="log file (default %%LOCALAPPDATA%%\\KafkaTTS\\server.log)")
    p.add_argument("--verbose", action="store_true")
    args = p.parse_args(argv)
    if not args.stub and not args.checkpoint:
        p.error("--checkpoint is required (or --stub)")
    if args.backend not in ("qwen", "luxtts"):
        from kafkatts.engines import find_engine
        if find_engine(args.backend) is None:
            p.error(f"--backend: {args.backend!r} is not qwen, luxtts or an engine in server/engines")
    if args.ref_text:
        path = Path(args.ref_text)
        if path.is_file():
            args.ref_text = path.read_text(encoding="utf-8-sig").strip()
        elif path.suffix.lower() == ".txt" or (" " not in args.ref_text and ("/" in args.ref_text or "\\" in args.ref_text)):
            p.error(f"--ref-text: no such file {args.ref_text}")
    if args.ref_audio and not Path(args.ref_audio).is_file():
        p.error(f"--ref-audio: no such file {args.ref_audio}")
    if args.piper and not Path(args.piper).is_file():
        p.error(f"--piper: no such file {args.piper}")
    if args.host not in ("127.0.0.1", "localhost", "::1"):
        p.error("the server only listens on this PC (127.0.0.1)")
    if args.temperature is not None and args.temperature <= 0:
        p.error("--temperature must be positive")
    if args.top_k is not None and args.top_k < 0:
        p.error("--top-k must be >= 0")
    if args.top_p is not None and not 0.0 < args.top_p <= 1.0:
        p.error("--top-p must be in (0, 1]")
    if args.repetition_penalty is not None and args.repetition_penalty <= 0:
        p.error("--repetition-penalty must be positive")
    if not hasattr(args, "_explicit"):
        args._explicit = set()
    return args


def resolve_startup_voice_settings(
    args: argparse.Namespace,
    state_dir: Optional[Path] = None,
) -> tuple[str, int, dict[str, Any]]:
    """Resolve `(consistency, seed, gen_overrides)` with explicit CLI flags winning over voice-settings.json."""
    from kafkatts.backends import load_voice_settings

    saved = load_voice_settings(state_dir)
    explicit = getattr(args, "_explicit", set())
    consistency = args.consistency if "consistency" in explicit else saved["consistency"]
    seed = args.seed if "seed" in explicit else saved["seed"]
    overrides: dict[str, Any] = {}
    if args.temperature is not None:
        overrides["temperature"] = args.temperature
    if args.top_k is not None:
        overrides["top_k"] = args.top_k
    if args.top_p is not None:
        overrides["top_p"] = args.top_p
    if args.repetition_penalty is not None:
        overrides["repetition_penalty"] = args.repetition_penalty
    return consistency, int(seed), overrides


def resolve_startup_idle_unload_minutes(
    args: argparse.Namespace,
    state_dir: Optional[Path] = None,
) -> Optional[float]:
    """--idle-unload-minutes when given, else voice-settings.json's choice, else the model's default
    (10 minutes for Qwen3-TTS, off for LuxTTS: kafkatts.backends.resolve_idle_unload_minutes). The
    supervisor (--piper, not --worker) loads no model: with nothing chosen it gets None (automatic) and
    leaves the default to the worker, which knows its model."""
    from kafkatts.backends import resolve_idle_unload_minutes

    explicit = getattr(args, "_explicit", set())
    cli = float(args.idle_unload_minutes) if "idle_unload_minutes" in explicit else None
    supervisor_mode = bool(args.piper) and not args.worker
    return resolve_idle_unload_minutes(cli, state_dir, None if supervisor_mode else args.backend)


def startup_prosody(args: argparse.Namespace, engine: Any = None) -> Any:
    """The worker's prosody (kafkatts/prosody.py). The zero-shot clone rushes, so a line said from Kafka's clip
    gets the clone's pacing and air; a fine-tuned voice keeps its own, and so does an engine added by hand whose
    engine.json says "prosody": "plain". The command line's own values win over either."""
    from kafkatts.prosody import Prosody

    plain = engine is not None and engine.prosody == "plain"
    prosody = Prosody.for_clone() if args.ref_audio and not plain else Prosody()
    for name in ("sentence_pause_ms", "comma_pause_ms", "tempo", "tempo_min_chars", "air_db", "air_hz"):
        if getattr(args, name, None) is not None:
            setattr(prosody, name, getattr(args, name))
    return prosody


def build_cache_fingerprint(
    args: argparse.Namespace,
    prosody: Any,
    consistency: str,
    seed: int,
    gen_overrides: Optional[dict[str, Any]] = None,
) -> str:
    ov = json.dumps(gen_overrides or {}, sort_keys=True)
    fp = (
        f"{args.backend}|{args.checkpoint}|{args.speaker}|{args.ref_audio}|"
        f"{consistency}|{seed}|{ov}|{prosody}"
    )
    if not args.stub and args.backend not in ("qwen", "luxtts"):
        # An engine added by hand: its code and model files may change in place (docs/ADD_AN_ENGINE.md).
        from kafkatts.engines import find_engine, stamp
        engine = find_engine(args.backend)
        fp += f"|{stamp(engine)}" if engine is not None else ""
    return fp


def setup_logging(path: str | None, verbose: bool) -> Path:
    log_path = Path(path) if path else default_log_path()
    log_path.parent.mkdir(parents=True, exist_ok=True)
    handlers: list[logging.Handler] = [
        logging.handlers.RotatingFileHandler(log_path, maxBytes=2_000_000, backupCount=2, encoding="utf-8")]
    if sys.stderr is not None and getattr(sys.stderr, "isatty", lambda: False)():
        handlers.append(logging.StreamHandler())
    logging.basicConfig(level=logging.DEBUG if verbose else logging.INFO, handlers=handlers,
                        format="%(asctime)s %(levelname)s %(message)s")
    return log_path


def listen_error(log: logging.Logger, args: argparse.Namespace, exc: OSError) -> int:
    code = getattr(exc, "winerror", None)
    if code == 10013:
        why = ("Windows has reserved the port (Hyper-V, WSL or Docker): restart the PC, which may free it. If not, "
               "install again with a port outside the ranges that netsh interface ipv4 show excludedportrange "
               "protocol=tcp lists (install\\Install.cmd -Port NUMBER in the kit)")
    else:
        why = "is the server already running?"
    log.error("cannot listen on %s:%d (%s): %s", args.host, args.port, exc, why)
    return 2


# Which supervisor runs when ServerEngine is not set, or says something else, and whether the Rust one is reached over
# its pipe when Transport is not set. The app (app/core/src/launch.rs) and the bridge (bridge/src/client.rs) each have
# these defaults too, and must change with them: tests/switch_vectors.txt, which all three test against, holds them
# equal.
DEFAULT_SERVER_ENGINE = "rust"
DEFAULT_TRANSPORT = "pipe"
# Set to "python" by the app when the supervisor in Rust has just failed: this server then runs its own at once.
SUPERVISOR_ENV = "KAFKA_TTS_SUPERVISOR"
# A supervisor in Rust that fails this soon after its start (s) is taken to be unable to run on this PC, and the
# Python one runs instead (QUICK_FAILURE in app/core/src/launch.rs).
QUICK_FAILURE_S = 60.0
# Except when it ends with this code (PLACE_TAKEN in app/core/src/launch.rs): a server of this user runs already, or
# the port is not to be had. The Python one could not serve either, or would load the model a second time.
PLACE_TAKEN = 183
RUST_SUPERVISOR_EXE = "Koaxia TTS.exe"
# The app's name in the kit first, then the name earlier kits gave it (an install from before the rename still works)
RUST_SUPERVISOR_EXES = (RUST_SUPERVISOR_EXE, "True Kafka TTS.exe")


def _registry_value(hive_name: str, name: str) -> Optional[str]:
    try:
        import winreg
        hive = getattr(winreg, hive_name)
        with winreg.OpenKey(hive, r"SOFTWARE\KafkaTTS") as key:
            value, _ = winreg.QueryValueEx(key, name)
            return str(value)
    except (ImportError, OSError):
        return None


def _switch(name: str, values: tuple[str, str], default: str, read) -> str:
    """A switch: the player's value (HKCU SOFTWARE\\KafkaTTS) unless it is empty, else the machine's (HKLM); anything
    but one of `values` is the default."""
    chosen = ""
    for hive in ("HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE"):
        chosen = (read(hive, name) or "").strip().lower()
        if chosen:
            break
    return chosen if chosen in values else default


def rust_supervisor_wanted(read=_registry_value) -> bool:
    """The ServerEngine switch: the supervisor in Rust (Koaxia TTS.exe --server) runs instead of this one, unless a
    player saved "python", which keeps this one."""
    return _switch("ServerEngine", ("rust", "python"), DEFAULT_SERVER_ENGINE, read) == "rust"


def pipe_wanted(read=_registry_value) -> bool:
    """The Transport switch: the Rust supervisor serves a pipe that only this user can open, unless a player saved
    "http"."""
    return rust_supervisor_wanted(read) and _switch("Transport", ("pipe", "http"), DEFAULT_TRANSPORT, read) == "pipe"


def in_place_of_a_pipe(read=_registry_value, platform: str = sys.platform) -> bool:
    """Whether this supervisor runs where the one in Rust would have served its pipe. Only Windows has that pipe:
    anywhere else the Rust one serves the port alone, and nothing is kept from other accounts."""
    return platform == "win32" and pipe_wanted(read)


def rust_supervisor_command(argv: list[str], python: str, script: Path, exists=os.path.isfile) -> Optional[list[str]]:
    """The Rust supervisor's command line for this server's own `argv`, when its exe is in the kit (the folder
    above server/: Koaxia TTS.exe, or True Kafka TTS.exe of an earlier kit), else None."""
    folder = script.resolve().parent.parent
    for name in RUST_SUPERVISOR_EXES:
        exe = folder / name
        if exists(str(exe)):
            return [str(exe), "--server", "--python", python, str(script), *argv]
    return None


def exit_code_text(code: int) -> str:
    """A process's exit code as people look it up: a Windows error status in hex (0xC0000005)."""
    return str(code) if 0 <= code < 0x10000 else f"0x{code & 0xFFFFFFFF:08X}"


def forget_cut_short_load(record: Path, before: Optional[bytes]) -> None:
    """The model's worker notes in restarts.txt (kafkatts/httpd.py) that it is loading. When the server it belongs to
    ends meanwhile, that is no failed load: the record goes back to what it was, or the next worker would wait two
    minutes and call it an error. No record left: a load went well, and cleared it."""
    try:
        if not record.exists():
            return
        if before is None:
            record.unlink()
        else:
            record.write_bytes(before)
    except OSError:
        pass


def hand_over_to_rust(log: logging.Logger, argv: list[str], console: Path, *, wanted: Optional[bool] = None,
                      command_for=rust_supervisor_command, clock=time.monotonic) -> Optional[int]:
    """Unless the switch says "python" (and on Windows only): starts the Rust supervisor with this server's options and
    waits for it, so that whatever started this one (start-server.cmd, the task, Kafka Doctor) sees one server running
    and ending as before. Returns its exit code, or None when this one is to run: also when the Rust one fails within
    QUICK_FAILURE_S, so that a PC it cannot run on still has a voice. What it prints goes to `console`, which lies
    beside server.log and restarts.txt."""
    if not (sys.platform == "win32" and rust_supervisor_wanted() if wanted is None else wanted):
        return None
    if os.environ.get(SUPERVISOR_ENV, "").strip().lower() == "python":
        log.warning("the supervisor in Rust has just failed: running the Python one")
        return None
    command = command_for(argv, sys.executable, Path(__file__))
    if command is None:
        log.warning("the supervisor in Rust was to run, but %s is not in the kit: running the Python supervisor",
                    RUST_SUPERVISOR_EXE)
        return None
    import subprocess
    env = {k: v for k, v in os.environ.items() if k != "__PYVENV_LAUNCHER__"}
    record = console.with_name("restarts.txt")
    try:
        loads_before = record.read_bytes()
    except OSError:
        loads_before = None
    started = clock()
    try:
        with open(console, "ab") as out:
            proc = subprocess.Popen(command, creationflags=0x08000000 if sys.platform == "win32" else 0, env=env,
                                    stdin=subprocess.DEVNULL, stdout=out, stderr=out)  # CREATE_NO_WINDOW
    except OSError as exc:
        log.error("could not start the supervisor in Rust (%s): running the Python one", exc)
        return None
    log.info("the supervisor in Rust runs the server (pid %d)", proc.pid)
    for handler in logging.getLogger().handlers:
        handler.close()  # server.log is the Rust one's now: Windows would not let it move a file this process has open
    code = proc.wait()
    if code in (0, PLACE_TAKEN):
        return code
    lasted = clock() - started
    said = f"the supervisor in Rust ended after {lasted:.1f} s with exit code {exit_code_text(code)} (see {console.name})"
    if lasted < QUICK_FAILURE_S:
        log.error("%s: running the Python one", said)  # opens server.log again
        forget_cut_short_load(record, loads_before)
        return None
    log.error("%s", said)
    return code


def run_supervisor(args: argparse.Namespace, argv: list[str]) -> int:
    """The port, the Piper voice, and the active neural worker in a child process (kafkatts/supervisor.py)."""
    from kafkatts.models import ModelManager
    from kafkatts.supervisor import (PiperFallback, Supervisor, Worker, make_supervisor_server,
                                     replace_worker_model_args, worker_command, worker_log_path)
    from kafkatts.textnorm import LexiconFile

    log_path = setup_logging(args.log, args.verbose)
    log = logging.getLogger("kafkatts")
    python = sys.executable
    state_dir = Path(log_path).parent
    from kafkatts.launch import app_quit_requested, quit_flag_path

    def was_quit() -> bool:
        # Quit in the app: nothing starts the voice again until the app is opened (it removes the marker)
        if not app_quit_requested(state_dir):
            return False
        log.info("not starting: Koaxia TTS was quit (%s); opening the app starts the server", quit_flag_path(state_dir))
        return True

    if was_quit():
        return 0
    handed = hand_over_to_rust(log, argv, Path(log_path).with_name("server_console.log"))
    if handed is not None:
        return handed
    if was_quit():  # while the supervisor in Rust ran, and failed
        return 0
    consistency, seed, _ = resolve_startup_voice_settings(args, state_dir)
    idle_unload_minutes = resolve_startup_idle_unload_minutes(args, state_dir)
    explicit = getattr(args, "_explicit", set())
    bundled_ckpt = Path(args.checkpoint) if args.checkpoint and Path(args.checkpoint).is_dir() else None
    models = ModelManager(state_dir=state_dir, bundled_checkpoint=bundled_ckpt)
    base_command = worker_command(argv, str(Path(__file__).resolve()), python) + ["--log", str(worker_log_path(log_path))]
    if "consistency" not in explicit:
        base_command += ["--consistency", consistency]
    if "seed" not in explicit:
        base_command += ["--seed", str(seed)]
    if "idle_unload_minutes" not in explicit and idle_unload_minutes:
        base_command += ["--idle-unload-minutes", str(idle_unload_minutes)]
    if not args.stub:
        active_ckpt, active_backend = models.active_checkpoint_and_backend()
        command = replace_worker_model_args(base_command, active_ckpt, active_backend)
    else:
        command = base_command
    worker = Worker(command, cwd=str(HERE), console=Path(log_path).with_name("qwen_console.log"),
                    restarts_file=state_dir / "restarts.txt")  # the worker's own record (it logs beside us)
    sup = Supervisor(worker, PiperFallback(args.piper), LexiconFile(args.lexicon), models=models,
                     state_dir=state_dir, consistency=consistency, seed=seed,
                     idle_unload_minutes=idle_unload_minutes)
    # Here in place of the Rust one with its pipe: every account on the PC can ask the port, but not what was said
    sup.tells_last_line = not in_place_of_a_pipe()
    try:
        server = make_supervisor_server(sup, args.host, args.port)
    except OSError as exc:
        return listen_error(log, args, exc)
    log.info("listening on http://%s:%d (Piper fallback %s; active model %s in a child process, log %s)",
             args.host, args.port, args.piper, models.active_id, worker_log_path(log_path))
    sup.start()
    try:
        server.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        pass
    finally:
        sup.worker.stop()
        server.server_close()
    return 0


def main(argv=None) -> int:
    ensure_writable_numba_cache()
    raw = list(sys.argv[1:] if argv is None else argv)
    args = parse_args(raw)
    if args.piper and not args.worker:
        return run_supervisor(args, raw)
    from kafkatts.backends import QwenBackend, StubBackend
    from kafkatts.httpd import WORKER_KEY_ENV, PhraseCache, Service, make_server
    from kafkatts.textnorm import LexiconFile

    key = os.environ.pop(WORKER_KEY_ENV, None)  # taken out, so that nothing this process starts gets it
    log_path = setup_logging(args.log, args.verbose)
    log = logging.getLogger("kafkatts")
    state_dir = Path(log_path).parent
    consistency, seed, gen_overrides = resolve_startup_voice_settings(args, state_dir)
    idle_unload_minutes = resolve_startup_idle_unload_minutes(args, state_dir)
    engine = None  # an engine added by hand, when --backend names one
    if args.stub:
        backend = StubBackend(speed=args.stub_speed, load_s=args.stub_load_s, fail=args.stub_fail)
        backend.consistency = consistency
        backend.seed = seed
    elif args.backend == "luxtts":
        from kafkatts.luxtts import LuxTTSBackend, short_reference
        boost_worker_priority()
        lux_audio, lux_text = short_reference(args.ref_audio, args.ref_text)
        backend = LuxTTSBackend(args.checkpoint, ref_audio=lux_audio, ref_text=lux_text,
                                device=args.device, seed=seed)
        backend.consistency = consistency
    elif args.backend != "qwen":
        # An engine added by hand (kafkatts/engines.py): its Backend gets what LuxTTS's gets.
        from kafkatts.engines import backend_class, find_engine
        boost_worker_priority()
        engine = find_engine(args.backend)
        engine_class = backend_class(engine)
        backend = engine_class(args.checkpoint, ref_audio=args.ref_audio, ref_text=args.ref_text,
                               device=args.device, seed=seed)
        backend.consistency = consistency
    else:
        boost_worker_priority()
        backend = QwenBackend(args.checkpoint, speaker=args.speaker, device=args.device, dtype=args.dtype,
                              attn_implementation=args.attn, stream=not args.no_stream,
                              first_frames=args.first_frames, chunk_frames=args.chunk_frames, engine=args.engine,
                              ref_audio=args.ref_audio, ref_text=args.ref_text, seed=seed,
                              consistency=consistency, gen_overrides=gen_overrides)
    prosody = startup_prosody(args, engine)
    cache_fp = build_cache_fingerprint(args, prosody, consistency, seed, gen_overrides)
    cache_dir = (state_dir / "phrase_cache") if (not args.stub and args.cache_mb > 0) else None
    service = Service(backend, LexiconFile(args.lexicon), idle_unload_s=idle_unload_minutes * 60,
                      cache=PhraseCache(max_bytes=args.cache_mb << 20, disk_dir=cache_dir, fingerprint=cache_fp),
                      prosody=prosody, restarts_file=state_dir / "restarts.txt",
                      state_dir=state_dir, consistency=consistency, seed=seed,
                      cache_fingerprint_fn=lambda c, s: build_cache_fingerprint(args, prosody, c, s, gen_overrides),
                      text_rules=engine.text_rules if engine is not None else (),
                      engine_lexicon=LexiconFile(engine.lexicon) if engine is not None and engine.lexicon else None)
    try:
        server = make_server(service, args.host, args.port, key=key)
    except OSError as exc:
        return listen_error(log, args, exc)
    if args.parent_pid:
        from kafkatts.httpd import exit_for_restart
        from kafkatts.supervisor import watch_parent
        watch_parent(args.parent_pid, exit_for_restart)
    log.info("listening on http://%s:%d (backend %s, log %s)", args.host, args.port, backend.name, log_path)
    service.start_loading()
    try:
        server.serve_forever(poll_interval=0.5)
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    ensure_writable_numba_cache()
    console = give_missing_streams_a_file()
    try:
        from kafkatts.launch import die_on_crash
        die_on_crash()
        sys.exit(main())
    except SystemExit as exc:
        if exc.code not in (0, None) and console is not None:
            # A bad argument: argparse wrote its error (last line, after the usage) to the console file.
            sys.stderr.flush()
            lines = [line for line in console.read_text(encoding="utf-8", errors="replace").splitlines() if line.strip()]
            if lines and "error:" in lines[-1]:
                note_startup_failure(lines[-1])
        raise
    except BaseException:
        note_startup_failure(traceback.format_exc())
        raise
