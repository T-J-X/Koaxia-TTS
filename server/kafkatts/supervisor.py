"""The server that is always there: it owns the port, speaks with Kafka's Piper voice (CPU) whenever
Qwen3-TTS cannot, and runs Qwen3-TTS in a child process (the worker) that it starts again when it
stops.

    bridge ──HTTP 127.0.0.1:41729──▶ supervisor ──▶ worker (kafka_server.py --worker, Qwen on the GPU)
                                        └──▶ Piper (in this process, CPU)

Why a child process: a failed or hung load, or a lost GPU, is cured only by a fresh process (a new
CUDA context). The worker keeps every rule it had as the whole server (it exits after a failed load,
after a load that hangs for 20 minutes, after losing the GPU; it waits before loading while earlier
tries keep failing, a record forgotten at a new logon or boot), and this process starts it again,
backing off when it dies at once. Lines go to the worker when it is ready, to Piper otherwise,
and to Piper too when the worker fails before a line's first audio. The bridge's own fallback (a
Windows voice) is left for when this process is not running at all.

GET /health answers for both: "state" and "error" are Qwen's (what the installer and Doctor wait
for), "voice" is who speaks the next line ("qwen", "piper" or "none"), "piper" is the fallback's
state, and "lines_by_voice" and "last_line" say who spoke.
"""

from __future__ import annotations

import http.client
import json
import select
import logging
import os
import re
import socket
import struct
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from typing import Callable, Optional

import numpy as np

from .backends import (
    CONSISTENCY_PRESET_ORDER,
    CONSISTENCY_PRESETS,
    DEFAULT_CONSISTENCY,
    DEFAULT_IDLE_UNLOAD_MINUTES,
    DEFAULT_SEED,
    default_idle_unload_minutes,
    save_voice_settings,
)
from .clauses import clause_splits, split_at
from .guard import from_browser, health_for_page, refusal, refusal_to_log
from .hardware import detect_hardware
from .httpd import END, MAX_BODY, Server, Writer, frames, to_pcm16
from .launch import direct_python
from .pacing import SAMPLE_RATE, Cancelled
from .stretch import rate_to_speed
from .textnorm import LexiconFile, normalize

log = logging.getLogger("kafkatts")

# How often the worker's /health is read (also how soon a ready worker takes lines).
POLL_S = 1.0
# A worker that is alive but has not answered /health for this long is stuck: it is ended.
UNANSWERED_S = 90.0
# A worker that stops within this time of starting, never ready, died at once (a package that will
# not import, a crash at start): it is started again after RESTART_FIRST_S, doubling up to RESTART_MAX_S.
# One that ran longer (a failed load, which takes minutes) is started again after RESTART_AGAIN_S: its
# own record of failed tries (restarts.txt) makes it wait before loading.
DIED_AT_ONCE_S = 60.0
RESTART_FIRST_S = 10.0
RESTART_MAX_S = 600.0
RESTART_AGAIN_S = 2.0
# The worker's reply. Its first audio is due 4.5 s after the line came (httpd.FIRST_AUDIO_BY_S); the
# bridge gives up at 6 s and speaks with the Windows voice. So without audio from the worker by
# FIRST_AUDIO_S, Piper says the line, in time. Once audio flows, a gap of STALL_S ends the line (the
# bridge waits 10 s). After SLOW_LINES_TO_RESTART such lines in a row the worker is stuck: it is ended.
FIRST_AUDIO_S = 4.8
STALL_S = 10.0
SLOW_LINES_TO_RESTART = 3
# How often a line waiting on the worker looks whether the bridge hung up (a skipped line frees the GPU).
LOOK_S = 0.25
# A worker that let its model go after the idle time is ended (parked) to free its CUDA context and
# RAM too, but not within this long of a line: that line has set it loading again.
LINE_WAKES_S = 30.0


# ---- Piper ----------------------------------------------------------------------------------------

def _import_piper():
    try:
        import piper_tts as piper  # newer piper-tts
    except ImportError:
        import piper  # piper-tts 1.9 ('piper', renamed 'piper_tts' later)
    if not hasattr(piper, "PiperVoice"):
        raise ImportError("piper-tts package is not installed")
    return piper


def resample(samples: np.ndarray, rate_in: int, rate_out: int = SAMPLE_RATE) -> np.ndarray:
    """Piper speaks at 22050 Hz, the bridge takes 24000 Hz."""
    if rate_in == rate_out or not len(samples):
        return samples.astype(np.float32)
    try:
        from math import gcd

        from scipy.signal import resample_poly
        g = gcd(rate_out, rate_in)
        return resample_poly(samples, rate_out // g, rate_in // g).astype(np.float32)
    except ImportError:  # without scipy: linear, still clean at these rates
        n = int(round(len(samples) * rate_out / rate_in))
        x = np.linspace(0, len(samples) - 1, n)
        return np.interp(x, np.arange(len(samples)), samples).astype(np.float32)


# A line taken over from a model that gave no audio in time (FIRST_AUDIO_S) has about a second left before the bridge
# gives up. Piper makes a whole sentence before any of it plays: 0.5 s for a full chat line on a free CPU, several
# times that beside a busy game. So the first part of such a line is kept to this many characters.
HURRY_CHARS = 90
# Where Piper (espeak-ng) ends a sentence: at ! and ?, at a full stop only before a capital or a number, and never at an
# ellipsis. In doubt it is no end: the line then gets a cut it did not need, not a first part that takes too long.
_SENTENCE_END = re.compile(r"(?:[!?]|(?<!\.)\.(?=[\"')\]]*\s+[\"'(\[]*[A-Z0-9À-ÖØ-Þ]))[\"')\]]*\s")
_BEFORE_A_JOINER = re.compile(r"\s(?=(?:and|but|or|so|then|because|while|when|if|until|before|after|which|who|that)\s)", re.I)


def in_a_hurry(text: str, most: int = HURRY_CHARS) -> list[str]:
    """`text` as it is when its first sentence is short enough, else in two parts, the first at most `most` characters:
    cut where a reader pauses (clauses.py), else before a word that joins two halves, else between two words."""
    end = _SENTENCE_END.search(text)
    if (end.start() if end else len(text)) < most:
        return [text]
    cut = max((i for i in clause_splits(text) if i <= most), default=0) \
        or max((m.start() for m in _BEFORE_A_JOINER.finditer(text, most // 3, most)), default=0) \
        or text.rfind(" ", 0, most)
    if cut <= 0 or not re.search(r"\w", text[cut:]):  # Piper reads a "!" that stands alone out by its name
        return [text]
    return list(split_at(text, cut))


class PiperFallback:
    """Kafka's Piper voice: loads in about half a second, runs on the CPU, many times real time."""

    name = "piper"

    def __init__(self, model: Optional[str]):
        self.model = model
        self.state = "idle" if model else "off"
        self.error: Optional[str] = None if model else "no Piper voice given (--piper)"
        self.voice = None
        self.lock = threading.Lock()

    def load(self) -> None:
        if not self.model:
            return
        self.state = "loading"
        try:
            piper = _import_piper()
            started = time.perf_counter()
            self.voice = piper.PiperVoice.load(self.model)
            self.config_cls = piper.SynthesisConfig
            # The first line runs onnxruntime's set-up: do it now, not while someone waits. Say "ready" only
            # after it, so the first real line never queues behind the warm-up (on a slow PC that took 2 s,
            # longer than the bridge waits for first audio).
            self.say("Ready.", 1.0, lambda _pcm: None)
            self.state = "ready"
            log.info("Piper fallback voice ready in %.1f s (%s)", time.perf_counter() - started, self.model)
        except BaseException as exc:  # noqa: BLE001 - reported through /health
            log.exception("the Piper fallback voice did not load")
            self.state, self.error = "error", f"{type(exc).__name__}: {exc}"

    def say(self, text: str, speed: float, write: Callable[[bytes], None],
            alive: Optional[Callable[[], bool]] = None, hurry: bool = False) -> int:
        """Speaks cleaned text, a sentence at a time, as 24 kHz frames through `write`. Returns samples sent.
        `hurry`: the bridge has waited long already, so a long first sentence is said in two parts (`in_a_hurry`)."""
        voice = self.voice
        base = voice.config.length_scale or 1.0
        cfg = self.config_cls(length_scale=base / max(0.4, speed))
        sent = 0
        with self.lock:
            for part in in_a_hurry(text) if hurry else [text]:
                for chunk in voice.synthesize(part, syn_config=cfg):
                    if alive is not None and not alive():
                        raise Cancelled()
                    samples = resample(chunk.audio_float_array.astype(np.float32), chunk.sample_rate)
                    if len(samples):
                        write(frames(to_pcm16(samples)))
                        sent += len(samples)
        return sent


# ---- the worker (Qwen3-TTS in a child process) ----------------------------------------------------

def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def get_health(port: int, timeout: float = 2.0) -> Optional[dict]:
    try:
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
        try:
            conn.request("GET", "/health")
            reply = conn.getresponse()
            return json.loads(reply.read().decode("utf-8")) if reply.status == 200 else None
        finally:
            conn.close()
    except (OSError, ValueError, http.client.HTTPException):
        return None


class KillWithMe:
    """On Windows, a job object that ends the worker when this process ends however it ends (a crash
    too): an orphaned worker would hold a second copy of the model on the GPU. The worker also watches
    this process itself (--parent-pid), which covers other systems."""

    def __init__(self) -> None:
        self.job = None
        if sys.platform != "win32":
            return
        try:
            import ctypes
            from ctypes import wintypes

            class IoCounters(ctypes.Structure):
                _fields_ = [(n, ctypes.c_ulonglong) for n in ("r", "w", "o", "rb", "wb", "ob")]

            class Basic(ctypes.Structure):
                _fields_ = [("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64),
                            ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
                            ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", wintypes.DWORD),
                            ("Affinity", ctypes.c_size_t), ("PriorityClass", wintypes.DWORD),
                            ("SchedulingClass", wintypes.DWORD)]

            class Extended(ctypes.Structure):
                _fields_ = [("BasicLimitInformation", Basic), ("IoInfo", IoCounters),
                            ("ProcessMemoryLimit", ctypes.c_size_t), ("JobMemoryLimit", ctypes.c_size_t),
                            ("PeakProcessMemoryUsed", ctypes.c_size_t), ("PeakJobMemoryUsed", ctypes.c_size_t)]

            k32 = ctypes.WinDLL("kernel32", use_last_error=True)
            k32.CreateJobObjectW.restype = wintypes.HANDLE
            k32.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
            k32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
            job = k32.CreateJobObjectW(None, None)
            info = Extended()
            info.BasicLimitInformation.LimitFlags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if job and k32.SetInformationJobObject(job, 9, ctypes.byref(info), ctypes.sizeof(info)):  # Extended info
                self.job, self.k32 = job, k32
        except Exception:  # noqa: BLE001 - the worker's own watch still ends it
            log.exception("no job object for the worker")

    def add(self, proc: subprocess.Popen) -> None:
        if self.job is not None:
            try:
                self.k32.AssignProcessToJobObject(self.job, int(proc._handle))  # noqa: SLF001
            except Exception:  # noqa: BLE001
                log.exception("could not tie the worker to this process")


class Worker:
    """Starts the worker, watches it, and starts it again when it stops."""

    def __init__(self, argv: list[str], cwd: Optional[str] = None, console: Optional[Path] = None,
                 restarts_file: Optional[Path] = None):
        self.argv = argv           # the command, without --port and --parent-pid
        self.cwd = cwd
        self.console = console     # what the worker and its libraries print, and where it crashed
        # The worker's own record of loads that did not end well (httpd.note_load_try). A worker this
        # side ends on purpose while it loads did not fail: its try is taken off the record again.
        self.restarts_file = restarts_file
        self.tries_before: Optional[bytes] = None
        self.proc: Optional[subprocess.Popen] = None
        self.port = 0
        self.started_at = 0.0
        self.answered_at = 0.0
        self.snapshot: Optional[dict] = None   # its last /health
        self.last_error: Optional[str] = None  # the last error it reported, or how it stopped
        self.last_cause: Optional[str] = None  # the last error it reported itself
        self.slow_lines = 0                    # lines in a row it gave no audio for in time
        self.next_start = 0.0                  # time.monotonic() of the next start, while it is down
        self.quick_deaths = 0
        self.starts = 0
        self.ever_ready = False
        self.parked = False                    # ended on purpose to free all its memory; the next line starts it
        self.line_at = 0.0                     # time.monotonic() of the last line that came in
        self.stopping = False
        self.wake = threading.Event()
        self.kill_with_me = KillWithMe()
        self.lock = threading.Lock()

    @property
    def ready(self) -> bool:
        """Lines go to it: loaded, or unloaded after idle time (the line it is sent loads it again, and
        Piper says that one)."""
        proc, s = self.proc, self.snapshot  # read once: park() and replace_argv() clear them from other threads
        return bool(proc is not None and proc.poll() is None and s and s.get("state") in ("ready", "idle"))

    def line_was_slow(self, slow: bool) -> None:
        self.slow_lines = self.slow_lines + 1 if slow else 0
        if self.slow_lines >= SLOW_LINES_TO_RESTART:
            proc = self.proc
            log.error("Qwen3-TTS gave no audio in time for %d lines in a row: ending it", self.slow_lines)
            self.slow_lines = 0
            if proc is not None and proc.poll() is None:
                proc.kill()

    def start(self) -> None:
        self.port = free_port()
        command = self.argv + ["--port", str(self.port), "--parent-pid", str(os.getpid())]
        flags = 0x08000000 if sys.platform == "win32" else 0  # CREATE_NO_WINDOW
        out = subprocess.DEVNULL
        if self.console is not None:
            try:
                if self.console.exists() and self.console.stat().st_size > 2_000_000:
                    self.console.unlink()
                out = open(self.console, "ab")
            except OSError:
                out = subprocess.DEVNULL
        # On Windows, past the venv's launcher: one worker process in Task Manager, not two (kafkatts/launch.py)
        command, env = direct_python(command)
        try:
            self.tries_before = self.restarts_file.read_bytes() if self.restarts_file is not None else None
        except OSError:
            self.tries_before = None
        try:
            self.proc = subprocess.Popen(command, cwd=self.cwd, creationflags=flags, env=env,
                                         stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT)
        finally:
            if out is not subprocess.DEVNULL:
                out.close()  # the child has its own handle
        self.kill_with_me.add(self.proc)
        self.started_at = self.answered_at = time.monotonic()
        self.snapshot = None
        self.slow_lines = 0
        self.ever_ready = False
        self.starts += 1
        log.info("started the Qwen3-TTS worker (pid %d, port %d)", self.proc.pid, self.port)

    def end_on_purpose(self, proc: subprocess.Popen, was_ready: bool) -> None:
        """End a worker this side chose to end (a model swap, Free VRAM now, idle time). One ended
        while it loaded did not fail to load: its try comes off the record, or the next worker would
        wait minutes before loading and show an error meanwhile."""
        proc.kill()
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            return  # still going: it may yet write the record, so leave it be
        if was_ready or self.restarts_file is None:
            return  # a good load already cleared the record
        try:
            if self.tries_before is None:
                self.restarts_file.unlink(missing_ok=True)
            else:
                self.restarts_file.write_bytes(self.tries_before)
        except OSError:
            pass

    def replace_argv(self, new_argv: list[str]) -> None:
        """Swap the worker's command line and terminate the running worker immediately so 100% of
        its GPU VRAM and RAM is reclaimed before the new model starts."""
        with self.lock:
            self.argv = list(new_argv)
            proc = self.proc
            was_ready = self.ever_ready
            self.proc = None
            self.snapshot = None
            self.last_error = None
            self.last_cause = None
            self.ever_ready = False
            self.quick_deaths = 0
            self.next_start = 0.0
        if proc is not None and proc.poll() is None:
            log.info("offloading previous worker (pid %d) for model switch", proc.pid)
            self.end_on_purpose(proc, was_ready)
        self.wake.set()

    def park(self, why: str, idle: Optional[subprocess.Popen] = None) -> Optional[int]:
        """End the worker and leave it down until unpark(): its model, its CUDA context and the
        PyTorch it imported all go, so it holds 0 VRAM and 0 RAM. Returns the pid it ended.
        `idle`: the process the watch found idle; nothing is done if, since, it was replaced, parked
        or sent a line (each of those happens on another thread)."""
        with self.lock:
            if idle is not None and (self.proc is not idle or self.parked
                                     or time.monotonic() - self.line_at <= LINE_WAKES_S):
                return None
            proc, was_ready = self.proc, self.ever_ready
            self.proc, self.snapshot = None, None
            self.parked = True
            self.slow_lines = 0
        if proc is None or proc.poll() is not None:
            return None
        log.info("ending the Qwen3-TTS worker (pid %d) to free all of its memory (%s); "
                 "the next line starts it again", proc.pid, why)
        self.end_on_purpose(proc, was_ready)
        return proc.pid

    def line_came(self) -> None:
        """Every line: an idle worker the line reaches starts loading again, so it is not ended for
        being idle for a while after; a parked one is started again (Piper says this line)."""
        with self.lock:
            self.line_at = time.monotonic()
        self.unpark("a line came")

    def unpark(self, why: str) -> bool:
        """Start a parked worker again. False when it was not parked."""
        with self.lock:
            if not self.parked:
                return False
            self.parked = False
            self.next_start = 0.0
            self.quick_deaths = 0
            self.last_error = self.last_cause = None  # a fresh start on purpose: old trouble is not news
        log.info("starting the Qwen3-TTS worker again: %s", why)
        self.wake.set()
        return True

    def stop(self) -> None:
        self.stopping = True
        self.wake.set()
        proc = self.proc
        if proc is not None and proc.poll() is None:
            proc.kill()
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                pass

    def run(self) -> None:
        """The watch loop (a thread of its own)."""
        while not self.stopping:
            try:
                self.tick()
            except Exception:  # noqa: BLE001 - the watch must go on
                log.exception("watching the worker failed")
            self.wake.wait(POLL_S)
            self.wake.clear()

    def tick(self) -> None:
        now = time.monotonic()
        with self.lock:
            proc = self.proc
            if proc is None:
                if not self.parked and now >= self.next_start:
                    self.start()
                return
            port = self.port
        code = proc.poll()
        if code is not None:
            with self.lock:
                if self.proc is not proc:
                    return
                lived = now - self.started_at
                if not self.ever_ready and lived < DIED_AT_ONCE_S:
                    wait = min(RESTART_FIRST_S * 2 ** self.quick_deaths, RESTART_MAX_S)
                    self.quick_deaths += 1
                else:
                    wait = RESTART_AGAIN_S
                why = (self.snapshot or {}).get("error") or self.last_cause
                self.last_error = (f"{why}; " if why else "") + f"the voice model's process stopped (exit code {code})"
                log.warning("%s after %.0f s: starting it again in %.0f s", self.last_error, lived, wait)
                self.proc, self.snapshot = None, None
                self.next_start = now + wait
            return
        health = get_health(port)
        with self.lock:
            if self.proc is not proc:
                return
            if health is not None:
                self.snapshot, self.answered_at = health, now
                if health.get("state") == "ready":
                    if not self.ever_ready:
                        log.info("neural worker is ready: lines go to it now")
                    self.ever_ready, self.quick_deaths = True, 0
                if health.get("error"):
                    self.last_error = self.last_cause = str(health["error"])[:300]
                # It loaded, then let its model go after the idle time: end it too, so its CUDA
                # context and PyTorch's RAM go as well. (Not before its first load: "idle" then means
                # it is waiting to try loading again.)
                idled = (self.ever_ready and health.get("state") == "idle"
                         and now - self.line_at > LINE_WAKES_S)
            elif now - self.answered_at > UNANSWERED_S:
                log.error("the worker process has not answered for %.0f s: ending it", now - self.answered_at)
                proc.kill()
                return
            else:
                return
        if idled:
            self.park("its model was unloaded after the idle time", idle=proc)

    def health(self) -> dict:
        """Qwen's part of /health."""
        now = time.monotonic()
        proc, snap = self.proc, self.snapshot
        info = {"pid": proc.pid if proc is not None else None, "starts": self.starts}
        if proc is None and self.parked:
            return {"state": "idle", "error": None, "parked": True,
                    "worker": {**info, "status": "ended to free memory; the next line starts it"}}
        if proc is None and self.next_start <= now and self.last_error is None:
            # About to start (the next watch tick, within POLL_S): not an error
            return {"state": "loading", "error": None, "loading_s": 0, "worker": {**info, "status": "starting"}}
        if proc is None:
            wait = max(0, int(self.next_start - now))
            return {"state": "error", "error": f"{self.last_error or 'not started yet'}; starting it again in {wait} s",
                    "worker": info}
        if snap is None:
            return {"state": "loading", "error": None, "loading_s": round(now - self.started_at),
                    "worker": {**info, "status": "starting"}}
        return {**snap, "worker": info}


# ---- the HTTP side ---------------------------------------------------------------------------------

class FrameEnd:
    """Follows the frames a reply carries, to tell whether its end frame came."""

    def __init__(self) -> None:
        self.buf = b""
        self.left = 0      # bytes of the current frame's payload still to come
        self.done = False

    def feed(self, data: bytes) -> None:
        i = 0
        while i < len(data) and not self.done:
            if self.left:
                take = min(self.left, len(data) - i)
                self.left -= take
                i += take
                continue
            need = 4 - len(self.buf)
            self.buf += data[i:i + need]
            i += need
            if len(self.buf) == 4:
                (length,) = struct.unpack("<I", self.buf)
                self.buf = b""
                if length == 0:
                    self.done = True
                self.left = length


class Supervisor:
    def __init__(self, worker: Worker, piper: PiperFallback, lexicon: LexiconFile, models=None,
                 state_dir: Optional[Path] = None, consistency: str = DEFAULT_CONSISTENCY,
                 seed: int = DEFAULT_SEED, idle_unload_minutes: Optional[float] = DEFAULT_IDLE_UNLOAD_MINUTES):
        """idle_unload_minutes None: nobody chose one, so each model gets its own default
        (default_idle_unload_minutes: 10 minutes for Qwen3-TTS, off for LuxTTS), also after a swap."""
        self.worker = worker
        self.piper = piper
        self.lexicon = lexicon
        self.models = models
        self.state_dir = Path(state_dir) if state_dir is not None else (
            models.state_dir if models is not None else None
        )
        self.consistency = str(consistency or DEFAULT_CONSISTENCY).strip().lower()
        self.seed = int(seed)
        self.idle_unload_auto = idle_unload_minutes is None
        self.idle_unload_minutes = 0.0 if idle_unload_minutes is None else float(idle_unload_minutes)
        self.started = time.time()
        self.lines_by_voice = {"qwen": 0, "piper": 0}
        self.last_line: Optional[dict] = None
        self.tells_last_line = True  # in /health; not where the pipe was to keep it from the PC's other accounts
        self.lock = threading.Lock()

    def start(self) -> None:
        threading.Thread(target=self.piper.load, name="kafkatts-piper", daemon=True).start()
        threading.Thread(target=self.worker.run, name="kafkatts-worker", daemon=True).start()

    def voice(self) -> str:
        if self.worker.ready:
            return "qwen"
        return "piper" if self.piper.state == "ready" else "none"

    def health(self) -> dict:
        qwen = self.worker.health()
        extra = {}
        if self.models is not None:
            spec = self.models.active_spec()
            extra = {
                "model_id": spec.id,
                "model_name": spec.name,
                "downloading_model": self.models.downloading_summary(),
            }
        return {**qwen, **extra, "sample_rate": SAMPLE_RATE, "voice": self.voice(),
                "piper": {"state": self.piper.state, "error": self.piper.error},
                "lines_by_voice": dict(self.lines_by_voice),
                "last_line": self.last_line if self.tells_last_line else None,
                "supervisor": {"pid": os.getpid(), "since": int(self.started)},
                "consistency": qwen.get("consistency", self.consistency),
                "seed": qwen.get("seed", self.seed),
                "idle_unload_minutes": qwen.get("idle_unload_minutes", self.effective_idle_unload_minutes())}

    def active_backend(self) -> str:
        """The worker's --backend (what replace_worker_model_args last set), "qwen" when it has none."""
        backend = "qwen"
        argv = list(self.worker.argv)
        for i, arg in enumerate(argv):
            if arg == "--backend" and i + 1 < len(argv):
                backend = argv[i + 1]
            elif arg.startswith("--backend="):
                backend = arg.split("=", 1)[1]
        return backend

    def effective_idle_unload_minutes(self) -> float:
        """What the worker uses: the chosen value, or (automatic) its model's default, as the worker
        itself works it out from the same --backend."""
        if self.idle_unload_auto:
            return default_idle_unload_minutes(self.active_backend())
        return self.idle_unload_minutes

    def voice_settings(self) -> dict:
        return {
            "consistency": self.consistency,
            "seed": self.seed,
            "idle_unload_minutes": self.effective_idle_unload_minutes(),
            "idle_unload_auto": self.idle_unload_auto,
            "presets": list(CONSISTENCY_PRESET_ORDER),
        }

    def _post_worker_json(self, path: str, body: dict) -> Optional[dict]:
        with self.worker.lock:
            proc = self.worker.proc
            port = self.worker.port
        if proc is None or proc.poll() is not None or not port:
            return None
        try:
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                raw = json.dumps(body).encode("utf-8")
                conn.request("POST", path, body=raw, headers={"Content-Type": "application/json"})
                resp = conn.getresponse()
                data = resp.read().decode("utf-8", "replace")
                return json.loads(data) if resp.status == 200 else None
            finally:
                conn.close()
        except (OSError, ValueError, http.client.HTTPException):
            return None

    def set_voice_settings(
        self,
        consistency: Optional[str] = None,
        seed: Optional[int] = None,
        idle_unload_minutes: Optional[float] = None,
    ) -> tuple[int, dict]:
        cons = str(consistency if consistency is not None else self.consistency).strip().lower()
        if cons not in CONSISTENCY_PRESETS:
            return 400, {
                "ok": False,
                "error": f"unknown consistency '{consistency}'; expected one of {', '.join(CONSISTENCY_PRESET_ORDER)}",
            }
        try:
            seed_val = int(self.seed if seed is None else seed)
        except (TypeError, ValueError):
            return 400, {"ok": False, "error": f"invalid seed '{seed}'"}
        try:
            # None: not chosen in this request. An automatic idle unload stays automatic (not saved, not
            # put on the worker's command line), so a later model swap still gets that model's default.
            chosen = None if idle_unload_minutes is None else float(idle_unload_minutes)
            if chosen is not None and chosen < 0.0:
                raise ValueError("negative")
        except (TypeError, ValueError):
            return 400, {"ok": False, "error": f"invalid idle_unload_minutes '{idle_unload_minutes}'"}

        need_restart = (cons != self.consistency) or (seed_val != self.seed)
        self.consistency = cons
        self.seed = seed_val
        if chosen is not None:
            self.idle_unload_minutes, self.idle_unload_auto = chosen, False
        idle_val = self.effective_idle_unload_minutes()
        if self.state_dir is not None:
            save_voice_settings(self.state_dir, cons, seed_val, chosen)
        new_argv = replace_worker_voice_args(
            self.worker.argv, cons, seed_val,
            idle_unload_minutes=None if self.idle_unload_auto else self.idle_unload_minutes,
            preserve_sampling=(not need_restart),
        )
        if need_restart:
            self.worker.replace_argv(new_argv)
            log.info(
                "updated voice settings (consistency=%s, seed=%d, idle_unload=%.2f min), restarting worker",
                cons, seed_val, idle_val,
            )
        else:
            with self.worker.lock:
                self.worker.argv = list(new_argv)
            if chosen is not None:
                self._post_worker_json("/voice-settings", {"idle_unload_minutes": chosen})
                log.info("updated idle_unload_minutes=%.2f min on worker", chosen)
        return 200, {
            "ok": True,
            "consistency": cons,
            "seed": seed_val,
            "idle_unload_minutes": idle_val,
            # Resting (parked), it stays down: the new settings apply when the next line wakes it
            "restarting": need_restart and not self.worker.parked,
            "resting": self.worker.parked,
        }

    def unload_vram(self) -> tuple[int, dict]:
        """Free VRAM now: end the worker, not just its model. A worker that only drops its model
        still holds a 400-500 MB CUDA context and PyTorch's RAM."""
        pid = self.worker.park("Free VRAM now")
        return 200, {"ok": True, "state": "unloaded", "ended_pid": pid}

    def wake(self) -> tuple[int, dict]:
        """Start a resting worker without a line (Kafka Doctor checks that the voice loads)."""
        woke = self.worker.unpark("asked to wake")
        return 200, {"ok": True, "woke": woke}

    def wake_for_line(self) -> None:
        """A line came: a parked worker is started again (Piper says this line)."""
        self.worker.line_came()

    def switch_to_model(self, spec) -> None:
        """Persist `spec` as active and offload + restart the worker on it (100% VRAM reclaimed)."""
        if self.models is None:
            return
        local = self.models.resolve_path(spec)
        if local is None:
            raise FileNotFoundError(f"model {spec.id} is not installed yet")
        self.models.save_active_id(spec.id)
        new_argv = replace_worker_model_args(self.worker.argv, str(local), spec.backend)
        self.worker.replace_argv(new_argv)
        self.worker.unpark(f"{spec.id} was picked")
        log.info("switched active model to %s (%s -> %s)", spec.id, spec.backend, local)

    def select_model(self, model_id: str) -> tuple[int, dict]:
        if self.models is None:
            return 400, {"ok": False, "error": "model switching is not enabled in this mode"}
        spec = self.models.resolve_spec_by_id(model_id)
        if spec is None:
            return 400, {"ok": False, "error": f"unknown model '{model_id}'"}
        local = self.models.resolve_path(spec)
        if local is not None:
            ok_act, reason = self.models.check_activatable(spec)
            if not ok_act:
                return 400, {"ok": False, "error": reason, "models": self.models.list_models()}
            if self.models.active_id.lower() == spec.id.lower() and self.worker.ready:
                return 200, {"ok": True, "action": "already_active", "model": spec.id,
                             "models": self.models.list_models()}
            self.switch_to_model(spec)
            return 200, {"ok": True, "action": "switched", "model": spec.id,
                         "models": self.models.list_models()}
        if spec.id.startswith("hf:"):
            return 400, {"ok": False, "error": f"model {spec.repo} is not downloaded yet; use /hf/download first",
                         "models": self.models.list_models()}
        ok, msg = self.models.start_download(spec, on_ready=self.switch_to_model)
        if not ok:
            return 409, {"ok": False, "error": msg, "models": self.models.list_models()}
        return 202, {"ok": True, "action": "downloading", "message": msg, "model": spec.id,
                     "models": self.models.list_models()}

    def delete_model(self, model_id: str) -> tuple[int, dict]:
        if self.models is None:
            return 400, {"ok": False, "error": "model management is not enabled in this mode"}
        ok, msg = self.models.delete_model(model_id)
        return (200 if ok else 400), {"ok": ok, "message": msg, "models": self.models.list_models()}

    def said(self, voice: str, text: str) -> None:
        with self.lock:
            self.lines_by_voice[voice] = self.lines_by_voice.get(voice, 0) + 1
            self.last_line = {"voice": voice, "at": round(time.time(), 1), "text": text[:60]}


class SupervisorHandler(BaseHTTPRequestHandler):
    server_version = "KafkaTTS/2.0"
    protocol_version = "HTTP/1.1"
    sup: Supervisor  # set on the class by make_supervisor_server

    def log_message(self, fmt, *args):
        log.debug("%s - %s", self.address_string(), fmt % args)

    def _json(self, status: int, body: dict, cors: bool = False) -> None:
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        if cors:
            self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(data)
        self.close_connection = True

    def _audio_headers(self, voice: str) -> None:
        self.send_response(200)
        self.send_header("Content-Type", "application/x-kafka-pcm")
        self.send_header("X-Sample-Rate", str(SAMPLE_RATE))
        self.send_header("X-Kafka-Voice", voice)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

    def _refused(self, method: str, route: str) -> bool:
        refused = refusal(method, route, self.headers)
        if refused is None:
            return False
        status, reason = refused
        held = refusal_to_log()
        if held is not None:
            log.warning("refused %s %s (Host %r, Origin %r): %s%s", method, route, self.headers.get("Host"),
                        self.headers.get("Origin"), reason, f" ({held} more refused since the last note)" if held else "")
        self._skip_body()
        self._json(status, {"ok": False, "error": reason})
        return True

    def _skip_body(self, limit: int = 64 * 1024) -> None:
        # Read what the refused request sent before answering it: closing a socket with unread data makes
        # Windows reset the connection, and the caller then never sees the refusal.
        try:
            length = min(max(int(self.headers.get("Content-Length", "0")), 0), limit)
            while length > 0:
                chunk = self.rfile.read(min(length, 8192))
                if not chunk:
                    break
                length -= len(chunk)
        except (ValueError, OSError):
            pass

    def do_GET(self):
        parsed = urllib.parse.urlparse(self.path)
        route = parsed.path
        if self._refused("GET", route):
            return
        if route == "/health":
            health = self.sup.health()
            if from_browser(self.headers):
                self._json(200, health_for_page(health), cors=True)
            else:
                self._json(200, health)
        elif route == "/hardware":
            models_dir = self.sup.models.models_dir if self.sup.models is not None else None
            self._json(200, detect_hardware(models_dir))
        elif route == "/models":
            models_dir = self.sup.models.models_dir if self.sup.models is not None else None
            hw = detect_hardware(models_dir)
            if self.sup.models is None:
                self._json(200, {"models": [], "active_id": None, "hardware": hw})
            else:
                self._json(200, {"models": self.sup.models.list_models(),
                                 "active_id": self.sup.models.active_id, "hardware": hw})
        elif route == "/hf/search":
            from .models import search_hf_models
            qs = urllib.parse.parse_qs(parsed.query)
            q = (qs.get("q") or [""])[0]
            try:
                limit = int((qs.get("limit") or ["15"])[0])
            except ValueError:
                limit = 15
            mm = self.sup.models
            hw = detect_hardware(mm.models_dir if mm is not None else None)
            installed = mm.installed_hf_repos() if mm is not None else set()
            active_repo = mm.active_spec().repo if mm is not None else None
            dl = mm.downloading_summary() if mm is not None else None
            dl_repo = dl.get("repo") if dl else None
            dl_pct = int(dl.get("pct") or 0) if dl else 0
            try:
                results = search_hf_models(
                    q, hw, limit=limit, installed_repos=installed,
                    active_repo=active_repo, downloading_repo=dl_repo, download_pct=dl_pct,
                )
                self._json(200, {"ok": True, "query": q, "hardware": hw, "results": results})
            except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
                self._json(502, {"ok": False, "query": q, "hardware": hw, "results": [],
                                 "error": f"Hugging Face search failed: {exc}"})
        elif route == "/hf/status":
            if self.sup.models is None:
                self._json(200, {"downloading": False, "repo": None, "pct": 0,
                                 "status": "", "error": "", "installed_hf": []})
            else:
                self._json(200, self.sup.models.hf_status())
        elif route == "/voice-settings":
            self._json(200, self.sup.voice_settings())
        else:
            self._json(404, {"error": "not found"})

    def _read_json_body(self, allow_empty: bool = False) -> tuple[Optional[dict], Optional[str]]:
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            return None, "bad Content-Length"
        if length == 0 and allow_empty:
            return {}, None
        if not 0 < length <= MAX_BODY:
            return None, "bad Content-Length"
        try:
            req = json.loads(self.rfile.read(length).decode("utf-8"))
            if not isinstance(req, dict):
                return None, "bad JSON"
            return req, None
        except (ValueError, UnicodeDecodeError):
            return None, "bad JSON"

    def do_POST(self):
        route = urllib.parse.urlparse(self.path).path
        if self._refused("POST", route):
            return
        if route in ("/model", "/model/delete"):
            req, err = self._read_json_body()
            if err is not None or req is None:
                self._json(400, {"ok": False, "error": err or "bad JSON"})
                return
            model_id = str(req.get("id") or "")
            status, payload = self.sup.select_model(model_id) if route == "/model" else self.sup.delete_model(model_id)
            self._json(status, payload)
            return
        if route == "/hf/download":
            req, err = self._read_json_body()
            if err is not None or req is None:
                self._json(400, {"ok": False, "error": err or "bad JSON"})
                return
            if self.sup.models is None:
                self._json(400, {"ok": False, "error": "model management is not enabled in this mode"})
                return
            status, payload = self.sup.models.start_hf_download(str(req.get("repo") or ""))
            self._json(status, payload)
            return
        if route == "/hf/cancel":
            _, err = self._read_json_body(allow_empty=True)
            if err is not None:
                self._json(400, {"ok": False, "error": err})
                return
            cancelled = self.sup.models.cancel_download() if self.sup.models is not None else False
            self._json(200, {"ok": True, "cancelled": cancelled})
            return
        if route == "/voice-settings":
            req, err = self._read_json_body()
            if err is not None or req is None:
                self._json(400, {"ok": False, "error": err or "bad JSON"})
                return
            status, payload = self.sup.set_voice_settings(
                consistency=req.get("consistency"),
                seed=req.get("seed"),
                idle_unload_minutes=req.get("idle_unload_minutes"),
            )
            self._json(status, payload)
            return
        if route in ("/unload", "/wake"):
            _, err = self._read_json_body(allow_empty=True)
            if err is not None:
                self._json(400, {"ok": False, "error": err})
                return
            status, payload = self.sup.unload_vram() if route == "/unload" else self.sup.wake()
            self._json(status, payload)
            return
        if route != "/speak":
            self._json(404, {"error": "not found"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = -1
        if not 0 < length <= MAX_BODY:
            self._json(400, {"error": "bad Content-Length"})
            return
        body = self.rfile.read(length)
        try:
            request = json.loads(body.decode("utf-8"))
            text = str(request.get("text", ""))
            rate = int(request.get("rate", 0))
        except (ValueError, UnicodeDecodeError, AttributeError):
            self._json(400, {"error": "bad JSON"})
            return
        sup = self.sup
        # One lexicon for every voice: the line is cleaned here, once (WoW markup, then lexicon.txt), and the same
        # text goes to whichever voice says it: the worker (Qwen3-TTS, LuxTTS or an engine added by hand), which
        # is told not to clean it again, or Piper.
        clean = normalize(text, sup.lexicon.get())
        said_as = f", said as {clean[:80]!r}" if clean != text else ""
        sup.wake_for_line()
        voice = sup.voice()
        if voice == "none":
            self._json(503, {"error": "no voice ready yet", **sup.health()})
            return
        started = time.perf_counter()
        headers_sent = False
        if voice == "qwen":
            outcome, headers_sent = self._relay(speak_body(clean, rate), time.monotonic(), lambda: sup.said("qwen", text))
            if outcome == "said":
                log.info("line %r: qwen, %.0f ms%s", text[:80], (time.perf_counter() - started) * 1000, said_as)
                return
            if outcome in ("stopped", "broken"):
                # Nothing more will be written: close, so a caller still listening is never left waiting
                self.close_connection = True
                return
            if sup.piper.state != "ready":  # Qwen failed before any audio, and no Piper to take it
                if not headers_sent:
                    self._json(503, {"error": "Qwen3-TTS failed and the Piper voice is not ready", **sup.health()})
                return
            log.warning("line %r: Qwen3-TTS failed before its first audio (%s): Piper says it", text[:80], outcome)
        if not headers_sent:
            self._audio_headers("piper")
        writer = Writer(self.wfile, self.connection)
        try:
            seconds = 0.0
            if clean:
                seconds = sup.piper.say(clean, rate_to_speed(rate), writer.write, writer.alive,
                                        hurry=voice == "qwen") / SAMPLE_RATE
            # Counted before the end frame goes out: once the bridge has it, /health already names the line
            sup.said("piper", text)
            writer.write(END)
            log.info("line %r: piper, %.1f s of speech in %.0f ms%s", text[:80], seconds,
                     (time.perf_counter() - started) * 1000, said_as)
        except (Cancelled, BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            log.info("line %r stopped by the client", text[:80])
        except Exception:  # noqa: BLE001 - the client sees a line without its end frame
            log.exception("line %r failed in Piper", text[:80])
        finally:
            writer.finish()

    def _client_gone(self) -> bool:
        """Whether the bridge hung up (it sends nothing after its request: readable means closed)."""
        try:
            readable, _, _ = select.select([self.connection], [], [], 0)
            return bool(readable) and self.connection.recv(1, socket.MSG_PEEK) == b""
        except (BlockingIOError, InterruptedError):
            return False
        except (OSError, ValueError):
            return True

    def _relay(self, body: bytes, started: float, on_end: Callable[[], None]) -> tuple[str, bool]:
        """Passes the line to the worker and its audio back as it comes. Our reply's headers go out with
        the first audio, so until then Piper can still take the line. Returns (outcome, whether the
        headers went out): "said"; "stopped" (the bridge hung up); "broken" (the worker failed after
        audio had gone out); or why it failed before any audio. on_end runs just before the end frame
        goes on to the bridge, so the line is on record before the bridge can ask about it."""
        worker = self.sup.worker
        try:
            sock = socket.create_connection(("127.0.0.1", worker.port), timeout=2)
        except OSError as exc:
            return f"no answer: {exc}", False
        try:
            sock.sendall(b"POST /speak HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                         + f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n".encode() + body)
        except OSError as exc:
            # The worker, not the bridge: on Windows one killed a moment ago can accept and then reset
            sock.close()
            return f"no answer: {exc}", False
        writer: Optional[Writer] = None
        try:
            head, data = b"", b""
            end = FrameEnd()
            last = time.monotonic()
            while True:
                now = time.monotonic()
                if writer is None and now - started > FIRST_AUDIO_S:
                    worker.line_was_slow(True)
                    return f"no audio within {FIRST_AUDIO_S:.0f} s", False
                if writer is not None and now - last > STALL_S:
                    log.error("Qwen3-TTS stalled for %.0f s in a line", STALL_S)
                    return "broken", True
                if (not writer.alive()) if writer is not None else self._client_gone():
                    return "stopped", writer is not None
                readable, _, _ = select.select([sock], [], [], LOOK_S)
                if not readable:
                    continue
                try:
                    chunk = sock.recv(65536)
                except OSError as exc:
                    chunk, why = b"", str(exc)
                else:
                    why = "it closed the line"
                if not chunk:
                    if writer is not None:
                        log.error("Qwen3-TTS ended a line without its end (%s)", why)
                        return "broken", True
                    return f"no audio: {why}", False
                last = time.monotonic()
                if not head:
                    data += chunk
                    if b"\r\n\r\n" not in data:
                        continue
                    head, _, data = data.partition(b"\r\n\r\n")
                    status = head.split(b" ", 2)[1] if head.count(b" ") >= 1 else b"?"
                    if status != b"200":
                        return f"it answered {status.decode('ascii', 'replace')}", False
                    if not data:
                        continue
                    chunk = data
                if writer is None:
                    self._audio_headers("qwen")
                    writer = Writer(self.wfile, self.connection)
                    worker.line_was_slow(False)
                end.feed(chunk)
                if end.done:
                    on_end()
                writer.write(chunk)
                if end.done:
                    return "said", True
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            return "stopped", writer is not None
        finally:
            if writer is not None:
                writer.finish()
            sock.close()


def make_supervisor_server(sup: Supervisor, host: str, port: int) -> Server:
    handler = type("BoundSupervisorHandler", (SupervisorHandler,), {"sup": sup})
    return Server((host, port), handler)


def watch_parent(pid: int, on_gone: Callable[[], None], interval: float = 2.0) -> None:
    """For the worker: ends it when the supervisor that started it is gone."""
    def alive() -> bool:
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
            os.kill(pid, 0)
            return True
        except OSError:
            return False

    def loop() -> None:
        while True:
            time.sleep(interval)
            if not alive():
                log.error("the server that started this worker has gone: the worker exits")
                on_gone()
                return

    threading.Thread(target=loop, name="kafkatts-parent", daemon=True).start()


def speak_body(clean: str, rate: int) -> bytes:
    """The worker's /speak request for a line the supervisor has already cleaned with the lexicon."""
    return json.dumps({"text": clean, "rate": rate, "clean": True}).encode()


def worker_command(argv: list[str], script: str, python: str) -> list[str]:
    """The worker's command line: this server's own options, without those that are the supervisor's."""
    drop = {"--piper", "--port", "--log", "--parent-pid", "--host"}
    out, skip = [], False
    for arg in argv:
        if skip:
            skip = False
            continue
        name = arg.split("=", 1)[0]
        if name in drop:
            skip = "=" not in arg
            continue
        if name == "--worker":
            continue
        out.append(arg)
    return [python, script, "--worker"] + out


def replace_worker_model_args(argv: list[str], checkpoint: str, backend: str) -> list[str]:
    """Return a copy of worker `argv` with `--checkpoint` and `--backend` replaced cleanly."""
    drop = {"--checkpoint", "--backend"}
    out, skip = [], False
    for arg in argv:
        if skip:
            skip = False
            continue
        name = arg.split("=", 1)[0]
        if name in drop:
            skip = "=" not in arg
            continue
        out.append(arg)
    return out + ["--checkpoint", str(checkpoint), "--backend", str(backend)]


def replace_worker_voice_args(
    argv: list[str],
    consistency: str,
    seed: int,
    idle_unload_minutes: Optional[float] = None,
    preserve_sampling: bool = False,
) -> list[str]:
    """Return a copy of worker `argv` with consistency/seed/idle-unload args updated cleanly."""
    drop = {"--consistency", "--seed"}
    if idle_unload_minutes is not None:
        drop.add("--idle-unload-minutes")
    if not preserve_sampling:
        drop.update({"--temperature", "--top-k", "--top-p", "--repetition-penalty"})
    out, skip = [], False
    for arg in argv:
        if skip:
            skip = False
            continue
        name = arg.split("=", 1)[0]
        if name in drop:
            skip = "=" not in arg
            continue
        out.append(arg)
    extra = ["--consistency", str(consistency), "--seed", str(int(seed))]
    if idle_unload_minutes is not None:
        extra += ["--idle-unload-minutes", str(float(idle_unload_minutes))]
    return out + extra


def worker_log_path(server_log: Path) -> Path:
    return Path(server_log).with_name("qwen.log")
