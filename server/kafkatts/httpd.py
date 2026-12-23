"""The local HTTP server the SAPI bridge talks to.

Listens on 127.0.0.1 only. Endpoints:

GET  /health  ->  200 {"state": "ready"|"loading"|"idle"|"error", "sample_rate": 24000, ...}
POST /speak   {"text": "...", "rate": 0}  ->
     200, Content-Type application/x-kafka-pcm, X-Sample-Rate 24000, then the body is a series
     of frames: a 4-byte little-endian length, then that many bytes of 16-bit mono PCM. A frame
     of length 0 ends the line; a connection that closes without it means the line failed
     part way. 503 while the model loads (the bridge then speaks the line with its fallback
     voice). The bridge hangs up to stop a line (skip): the server checks for that every frame
     and stops generating.

Audio is written to the socket by a thread of its own, so generation never waits on the
client: SAPI takes audio at playback speed and would otherwise slow the GPU's work (and its
speed measurement) to real time.
"""

from __future__ import annotations

import hmac
import json
import logging
import os
from pathlib import Path
import queue
from collections import OrderedDict
import select
import socket
import struct
import sys
import threading
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Callable, Optional

import numpy as np

from .backends import (
    CONSISTENCY_PRESET_ORDER,
    CONSISTENCY_PRESETS,
    DEFAULT_CONSISTENCY,
    DEFAULT_SEED,
    Backend,
    gpu_lost,  # noqa: F401 - gpu_lost is used here and by the tests
    save_voice_settings,
)
from .guard import from_browser, health_for_page, refusal, refusal_to_log
from .hardware import detect_hardware
from .pacing import SAMPLE_RATE, Cancelled
from .prosody import HighShelf, PauseShaper, Prosody
from .stretch import Wsola, rate_to_speed
from .textnorm import LexiconFile, apply_text_rules, normalize, split_sentences

log = logging.getLogger("kafkatts")


def exit_for_restart() -> None:
    """Ends the process at once. The bridge finds the port closed on the next line and starts a fresh
    server (start-server.cmd), which gets a new CUDA context."""
    logging.shutdown()
    os._exit(3)

MAX_BODY = 64 * 1024
# The bridge gives up on a line that brings no audio in 6 s (FirstAudioMs) and speaks it with its
# fallback voice; the first audio goes out by this time whatever the pacing would like.
FIRST_AUDIO_BY_S = 4.5
END = struct.pack("<I", 0)


# Load tries are counted in a record next to server.log ("<tries> <unix time> <logon session>"),
# written as each load starts and removed after a good one, so that a crash, a hang and a failure all
# count. While earlier tries did not end well, a fresh server waits before loading: FIRST_RETRY_WAIT_S,
# doubling up to MAX_RETRY_WAIT_S (a GPU that is switched off, a bad model file, a driver too old).
# Forgotten an hour after the last try, and at a new logon or boot: "update the driver and restart the
# PC" must not be answered with a half-hour wait.
FIRST_RETRY_WAIT_S = 120.0
MAX_RETRY_WAIT_S = 1800.0
RESTARTS_FORGOTTEN_AFTER_S = 3600.0
# After a failed load the server exits this long after (so /health shows why for a moment).
EXIT_AFTER_FAILURE_S = 15.0
# A load that takes longer than this has hung (1 to 8 minutes is normal); time asleep does not count.
LOAD_DEADLINE_S = 1200.0
WATCH_INTERVAL_S = 15.0


def windows_session() -> tuple[str, Optional[float]]:
    """This process's logon session id (a new one after signing out, a shutdown, which signs out even
    with Fast Startup, or a restart) and the unix time Windows booted. ("", None) elsewhere, or when
    Windows does not say."""
    if sys.platform != "win32":
        return "", None
    try:
        import ctypes
        from ctypes import wintypes
        kernel32, advapi32 = ctypes.WinDLL("kernel32"), ctypes.WinDLL("advapi32")
        kernel32.GetCurrentProcess.restype = wintypes.HANDLE
        kernel32.GetTickCount64.restype = ctypes.c_ulonglong
        kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
        advapi32.OpenProcessToken.argtypes = [wintypes.HANDLE, wintypes.DWORD, ctypes.POINTER(wintypes.HANDLE)]
        advapi32.GetTokenInformation.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p,
                                                 wintypes.DWORD, ctypes.POINTER(wintypes.DWORD)]
        boot = time.time() - kernel32.GetTickCount64() / 1000.0  # the tick count goes on in sleep
        token = wintypes.HANDLE()
        if not advapi32.OpenProcessToken(kernel32.GetCurrentProcess(), 0x0008, ctypes.byref(token)):  # TOKEN_QUERY
            return "", boot
        try:
            stats, size = ctypes.create_string_buffer(64), wintypes.DWORD()  # TOKEN_STATISTICS: 56 bytes
            if not advapi32.GetTokenInformation(token, 10, stats, len(stats), ctypes.byref(size)):
                return "", boot
        finally:
            kernel32.CloseHandle(token)
        low, high = struct.unpack_from("<Ii", stats.raw, 8)  # AuthenticationId, after TokenId
        return f"{high & 0xFFFFFFFF:x}-{low:x}", boot
    except Exception:  # noqa: BLE001 - without it the record is only forgotten after an hour
        return "", None


def earlier_failed_tries(record: Optional[Path], now: Optional[float] = None,
                         session: tuple[str, Optional[float]] = ("", None)) -> int:
    """How many load tries in a row did not end in a good load: those on the record from the last hour,
    this logon session and this boot."""
    now = time.time() if now is None else now
    logon, boot = session
    try:
        parts = record.read_text(encoding="ascii").split() if record is not None else []
        tried_at = float(parts[1])
        if (now - tried_at < RESTARTS_FORGOTTEN_AFTER_S
                and (parts[2] if len(parts) > 2 else "") == logon
                and (boot is None or tried_at > boot - 60)):  # the clock may have moved a little
            return max(0, int(parts[0]))
    except (OSError, ValueError, IndexError):
        pass
    return 0


def retry_wait(failed: int) -> float:
    """How long a fresh server waits before loading after `failed` tries that did not end well."""
    return 0.0 if failed <= 0 else min(FIRST_RETRY_WAIT_S * 2 ** min(failed - 1, 16), MAX_RETRY_WAIT_S)


def note_load_try(record: Optional[Path], failed: int, now: Optional[float] = None,
                  session: tuple[str, Optional[float]] = ("", None)) -> None:
    """Notes in `record` that a load starts now, after `failed` tries that did not end well. Written
    as the load starts, not before a wait: a server stopped while it waits (a restart) tried nothing."""
    if record is None:
        return
    now = time.time() if now is None else now
    try:
        record.parent.mkdir(parents=True, exist_ok=True)
        record.write_text(f"{failed + 1} {now:.0f} {session[0]}".rstrip() + "\n", encoding="ascii")
    except OSError:
        pass


def to_pcm16(samples: np.ndarray) -> bytes:
    samples = np.asarray(samples, dtype=np.float32)
    return (np.clip(samples, -1.0, 1.0) * 32767.0).astype("<i2").tobytes()


def frame(payload: bytes) -> bytes:
    return struct.pack("<I", len(payload)) + payload


# The most PCM one frame carries: half a second. The bridge takes a frame of more than 4 MiB (87 s) for a lost
# place in the stream (bridge/src/client.rs MAX_FRAME), and a whole sentence said at once (LuxTTS, Qwen3-TTS
# without streaming, Piper, an engine added by hand that cannot stream) stretched to SAPI's slowest rate can pass
# that, so longer audio goes out as several frames.
MAX_FRAME_BYTES = SAMPLE_RATE // 2 * 2


def frames(pcm: bytes) -> bytes:
    """`pcm` (16-bit samples) as frames of at most MAX_FRAME_BYTES; nothing for no samples (an empty frame
    would end the line)."""
    return b"".join(frame(pcm[i:i + MAX_FRAME_BYTES]) for i in range(0, len(pcm), MAX_FRAME_BYTES))


class Writer:
    """Writes to the client from a thread of its own, and tells whether the client is still there."""

    def __init__(self, wfile, sock: socket.socket):
        self.wfile = wfile
        self.sock = sock
        self.failed = False
        self.queue: "queue.Queue[bytes | None]" = queue.Queue()
        self.thread = threading.Thread(target=self._run, name="kafkatts-writer", daemon=True)
        self.thread.start()

    def _run(self) -> None:
        while True:
            data = self.queue.get()
            if data is None:
                return
            if self.failed:
                continue
            try:
                self.wfile.write(data)
                self.wfile.flush()
            except OSError:
                self.failed = True

    def write(self, data: bytes) -> None:
        if self.failed:
            raise BrokenPipeError("the client hung up")
        self.queue.put(data)

    def alive(self) -> bool:
        """False once the client has closed the connection (it sends nothing after its request,
        so a readable socket means it hung up)."""
        if self.failed:
            return False
        try:
            readable, _, _ = select.select([self.sock], [], [], 0)
            if not readable:
                return True
            return self.sock.recv(1, socket.MSG_PEEK) != b""
        except (BlockingIOError, InterruptedError):
            return True
        except (OSError, ValueError):
            return False

    def finish(self, timeout: float = 120.0) -> None:
        self.queue.put(None)
        self.thread.join(timeout)


class PhraseCache:
    """Lines said before, as they were said (after cleaning, at the same rate): raid chat repeats
    itself ("inc", "pull in 3", "ty"), and a repeat then starts at once without the GPU.
    When `disk_dir` is given, entries also persist on disk across PC restarts (keyed by `fingerprint`
    so switching models, reference clips or prosody never serves stale audio)."""

    def __init__(self, max_bytes: int = 64 << 20, max_line_bytes: int = 15 * SAMPLE_RATE * 2,
                 disk_dir: Optional[Path] = None, fingerprint: str = ""):
        self.max_bytes = max_bytes
        self.max_line_bytes = max_line_bytes
        self.disk_dir = Path(disk_dir) if disk_dir is not None else None
        self.fingerprint = fingerprint
        self.lines: "OrderedDict[tuple, bytes]" = OrderedDict()
        self.size = 0
        self.hits = 0
        self.lock = threading.Lock()
        if self.disk_dir is not None and self.max_bytes > 0:
            try:
                self.disk_dir.mkdir(parents=True, exist_ok=True)
            except OSError:
                self.disk_dir = None

    def _disk_path(self, key: tuple) -> Optional[Path]:
        if self.disk_dir is None:
            return None
        import hashlib
        digest = hashlib.sha256(f"{self.fingerprint}|{key[0]}|{key[1]}".encode("utf-8")).hexdigest()[:32]
        return self.disk_dir / f"{digest}.pcm"

    def _prune_disk(self) -> None:
        if self.disk_dir is None:
            return
        try:
            files = sorted(self.disk_dir.glob("*.pcm"), key=lambda p: p.stat().st_mtime)
            total = sum(p.stat().st_size for p in files)
            while total > self.max_bytes and files:
                victim = files.pop(0)
                sz = victim.stat().st_size
                victim.unlink(missing_ok=True)
                total -= sz
        except OSError:
            pass

    def get(self, key: tuple) -> Optional[bytes]:
        with self.lock:
            pcm = self.lines.get(key)
            if pcm is not None:
                self.lines.move_to_end(key)
                self.hits += 1
                return pcm
        path = self._disk_path(key)
        if path is not None and path.is_file():
            try:
                pcm = path.read_bytes()
                if pcm and len(pcm) <= self.max_line_bytes:
                    try:
                        os.utime(path, None)
                    except OSError:
                        pass
                    with self.lock:
                        if key not in self.lines:
                            self.lines[key] = pcm
                            self.size += len(pcm)
                            while self.size > self.max_bytes and self.lines:
                                _, old = self.lines.popitem(last=False)
                                self.size -= len(old)
                        self.hits += 1
                    return pcm
            except OSError:
                pass
        return None

    def put(self, key: tuple, pcm: bytes) -> None:
        if self.max_bytes <= 0 or not pcm or len(pcm) > self.max_line_bytes:
            return
        with self.lock:
            if key in self.lines:
                return
            self.lines[key] = pcm
            self.size += len(pcm)
            while self.size > self.max_bytes and self.lines:
                _, old = self.lines.popitem(last=False)
                self.size -= len(old)
        path = self._disk_path(key)
        if path is not None and not path.exists():
            try:
                tmp = path.with_suffix(".tmp")
                tmp.write_bytes(pcm)
                os.replace(tmp, path)
                self._prune_disk()
            except OSError:
                pass

    def reset_fingerprint(self, fingerprint: str) -> None:
        with self.lock:
            if fingerprint == self.fingerprint:
                return
            self.fingerprint = fingerprint
            self.lines.clear()
            self.size = 0


class Service:
    """What the handler needs: the backend, the lexicon, the phrase cache, the idle timer."""

    def __init__(self, backend: Backend, lexicon: LexiconFile, idle_unload_s: float = 0.0,
                 cache: Optional[PhraseCache] = None, prosody: Optional[Prosody] = None,
                 on_gpu_lost: Optional[Callable[[], None]] = None, restarts_file: Optional[Path] = None,
                 state_dir: Optional[Path] = None, consistency: Optional[str] = None,
                 seed: Optional[int] = None,
                 cache_fingerprint_fn: Optional[Callable[[str, int], str]] = None,
                 text_rules: tuple = (), engine_lexicon: Optional[LexiconFile] = None):
        self.backend = backend
        # An engine added by hand: its own rules and lexicon, on top of lexicon.txt (engine.json, engines.py)
        self.text_rules = tuple(text_rules)
        self.engine_lexicon = engine_lexicon
        self.on_gpu_lost = on_gpu_lost or exit_for_restart
        self.restarts_file = restarts_file
        self.state_dir = Path(state_dir) if state_dir is not None else (
            restarts_file.parent if restarts_file is not None else None
        )
        self.consistency = str(consistency or getattr(backend, "consistency", DEFAULT_CONSISTENCY))
        self.seed = int(seed if seed is not None else (getattr(backend, "seed", DEFAULT_SEED) or DEFAULT_SEED))
        self.cache_fingerprint_fn = cache_fingerprint_fn
        # How long the last good load took, kept next to the log: how long a load now will take, roughly
        # (Test Kafka Voice shows a countdown).
        self.load_time_file = restarts_file.with_name("last-load.txt") if restarts_file is not None else None
        self.last_load_s: Optional[float] = None
        try:
            if self.load_time_file is not None:
                self.last_load_s = float(self.load_time_file.read_text(encoding="ascii").split()[0])
        except (OSError, ValueError, IndexError):
            pass
        self.prosody = prosody or Prosody()
        self.lexicon = lexicon
        self.idle_unload_s = idle_unload_s
        self.cache = cache if cache is not None else PhraseCache()
        self._base_cache_fp = self.cache.fingerprint
        self.last_used = time.monotonic()
        self.lines = 0
        threading.Thread(target=self._watch, name="kafkatts-watch", daemon=True).start()
        backend.on_load_done = self._load_done
        if backend.state == "error":  # failed before this service existed
            self._exit_later()

    def _load_done(self, ok: bool) -> None:
        if ok and self.backend.load_s is not None:
            self.last_load_s = self.backend.load_s
            try:
                if self.load_time_file is not None:
                    self.load_time_file.write_text(f"{self.last_load_s:.1f}\n", encoding="ascii")
            except OSError:
                pass
        if ok:
            # The idle time counts from a usable model, not from the process start (a load can take
            # longer than a short idle time: the model would go again at once)
            self.last_used = time.monotonic()
            if self.restarts_file is not None:
                try:
                    self.restarts_file.unlink()
                except OSError:
                    pass
        else:
            self._exit_later()

    def start_loading(self) -> None:
        """The first load of this process: at once, or after a wait while earlier servers' loads did
        not end well (see earlier_failed_tries). Waiting holds the port, so the voice does not start
        another server meanwhile; /health says why and when."""
        session = windows_session()
        failed = earlier_failed_tries(self.restarts_file, session=session)
        wait = retry_wait(failed)
        b = self.backend

        def load() -> None:
            note_load_try(self.restarts_file, failed, session=session)
            b.ensure_loaded(background=True)

        if wait <= 0:
            load()
            return
        at = time.strftime("%H:%M", time.localtime(time.time() + wait))
        b.state, b.error = "error", (f"{failed} earlier {'try' if failed == 1 else 'tries'} did not load (a crash, a hang or an "
                                     f"error: see qwen.log); trying again at {at}")
        log.warning("%s", b.error)
        timer = threading.Timer(wait, load)
        timer.daemon = True
        timer.start()

    def _exit_later(self) -> None:
        """After a failed load: exit shortly, so that the port closes and the bridge's next line (or
        the scheduled task's next run) starts a fresh server. A server that stayed up broken was never
        replaced: the bridge only starts one when nothing answers on the port. A fresh process is also
        the only cure when CUDA broke (a driver reset or update, CUDA not ready at logon). The exit runs
        on a timer, so no reply is in flight; the fresh server waits first if loads keep failing."""
        def exit_now() -> None:
            log.error("the server exits after a failed load (%s) so that a fresh one can try again",
                      self.backend.error)
            self.on_gpu_lost()

        timer = threading.Timer(EXIT_AFTER_FAILURE_S, exit_now)
        timer.daemon = True
        timer.start()

    def _watch(self) -> None:
        last = time.monotonic()
        while True:
            time.sleep(WATCH_INTERVAL_S)
            now = time.monotonic()
            b = self.backend
            slept = now - last - WATCH_INTERVAL_S
            last = now
            since = b.loading_since
            if slept > 60 and since is not None:
                # The PC slept (time.monotonic counts sleep on Windows): what the load lived through of
                # it does not count. A load that started on waking gets nothing added.
                b.loading_since = since + min(slept, max(0.0, now - since))
            if (b.state == "loading" and b.loading_since is not None
                    and now - b.loading_since > LOAD_DEADLINE_S):
                # A load that hangs (a driver stall, a sleeping laptop GPU) would hold the port for good.
                log.error("loading has taken over %.0f minutes: the server exits so that a fresh one can try",
                          LOAD_DEADLINE_S / 60)
                self.on_gpu_lost()
                return
            if (self.idle_unload_s > 0 and b.state == "ready"
                    and now - self.last_used > self.idle_unload_s):
                b.unload()

    def health(self) -> dict:
        b = self.backend
        since = b.loading_since
        loading_s = round(time.monotonic() - since) if b.state == "loading" and since is not None else None
        return {"state": b.state, "error": b.error, "backend": b.name, "sample_rate": b.sample_rate,
                "loading_s": loading_s, "last_load_s": round(self.last_load_s) if self.last_load_s else None,
                "speed": round(b.speed.value, 3), "lines": self.lines, "cached_lines": len(self.cache.lines),
                "cache_hits": self.cache.hits,
                "consistency": getattr(b, "consistency", self.consistency),
                "seed": getattr(b, "seed", self.seed),
                "idle_unload_minutes": round(self.idle_unload_s / 60.0, 2)}

    def voice_settings(self) -> dict:
        return {
            "consistency": getattr(self.backend, "consistency", self.consistency),
            "seed": getattr(self.backend, "seed", self.seed),
            "idle_unload_minutes": round(self.idle_unload_s / 60.0, 2),
            "presets": list(CONSISTENCY_PRESET_ORDER),
        }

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
            idle_val = round(self.idle_unload_s / 60.0, 2) if idle_unload_minutes is None else float(idle_unload_minutes)
            if idle_val < 0.0:
                raise ValueError("negative")
        except (TypeError, ValueError):
            return 400, {"ok": False, "error": f"invalid idle_unload_minutes '{idle_unload_minutes}'"}
        old_cons = self.consistency
        old_seed = self.seed
        self.consistency = cons
        self.seed = seed_val
        self.idle_unload_s = idle_val * 60.0
        self.backend.consistency = cons
        self.backend.seed = seed_val
        if cons != old_cons or seed_val != old_seed:
            if self.cache_fingerprint_fn is not None:
                new_fp = self.cache_fingerprint_fn(cons, seed_val)
            else:
                new_fp = f"{self._base_cache_fp}|vs:{cons}:{seed_val}"
            self.cache.reset_fingerprint(new_fp)
            refresh = getattr(self.backend, "refresh_sampling_graphs", None)
            if callable(refresh):
                refresh()
        if self.state_dir is not None:
            # An idle unload not chosen in this request is not saved: one never chosen stays automatic
            # (each model's own default when the next process starts).
            save_voice_settings(self.state_dir, cons, seed_val, None if idle_unload_minutes is None else idle_val)
        return 200, {
            "ok": True,
            "consistency": cons,
            "seed": seed_val,
            "idle_unload_minutes": idle_val,
            "restarting": False,
        }

    def unload(self) -> dict:
        b = self.backend
        if b.state == "ready":
            b.unload()
            return {"ok": True, "state": "unloaded", "backend_state": b.state}
        if b.state == "idle":
            return {"ok": True, "state": "unloaded", "backend_state": b.state}
        return {"ok": True, "state": b.state, "backend_state": b.state}

    def speak(self, text: str, rate: int, write, alive=None, clean: bool = False) -> dict:
        """Normalises and splits the text, then streams each sentence through `write(bytes)`.
        `alive()`: false once the client hung up (generation stops). `clean`: the supervisor has already
        normalised the text with the lexicon (as it does for every voice), so it is said as given."""
        self.last_used = time.monotonic()
        clean = text if clean else normalize(text, self.lexicon.get())
        if self.engine_lexicon is not None:
            clean = " ".join(self.engine_lexicon.get().apply(clean).split())
        clean = apply_text_rules(clean, self.text_rules)
        sentences = split_sentences(clean, min_chars=0 if "split_at_periods" in self.text_rules else 24)
        playback = rate_to_speed(rate)
        prosody = self.prosody
        sent_samples = 0
        first_audio_at: Optional[float] = None
        started = time.perf_counter()
        info: dict = {"text": clean, "sentences": len(sentences), "frames": 0}
        key = (clean, max(-10, min(10, int(rate))))
        cached = self.cache.get(key) if clean else None
        if cached is not None:
            write(frames(cached))
            write(END)
            self.lines += 1
            info.update(cached=True, first_audio_ms=int((time.perf_counter() - started) * 1000))
            info["total_ms"] = info["first_audio_ms"]
            return info
        said: list[bytes] = []
        air = HighShelf(prosody.air_db, prosody.air_hz)

        def send(samples: np.ndarray) -> None:
            nonlocal sent_samples, first_audio_at
            if not len(samples):
                return
            samples = air.push(samples)
            if first_audio_at is None:
                first_audio_at = time.perf_counter()
            pcm = to_pcm16(samples)
            write(frames(pcm))
            said.append(pcm)
            sent_samples += len(samples)

        for index, sentence in enumerate(sentences):
            if index:
                send(np.zeros(int(prosody.sentence_pause_ms / 1000 * SAMPLE_RATE / playback), dtype=np.float32))
            # SAPI's rate, and for long sentences the prosody's tempo: both by time stretch.
            speed = playback * prosody.tempo_for(sentence)
            stretch = Wsola(speed)
            shaper = PauseShaper(prosody.pause_targets(sentence), min_gap_ms=prosody.min_gap_ms,
                                 lead_ms=prosody.lead_ms, tail_ms=prosody.tail_ms)

            def emit(samples: np.ndarray, stretch=stretch, shaper=shaper) -> None:
                send(stretch.push(shaper.push(samples)))

            banked = 0.0
            if first_audio_at is not None:
                banked = max(0.0, sent_samples / SAMPLE_RATE - (time.perf_counter() - first_audio_at))
            first = first_audio_at is None
            stats = self.backend.say(sentence, emit, playback=speed, banked_s=banked, alive=alive,
                                     max_wait_s=max(0.5, FIRST_AUDIO_BY_S - (time.perf_counter() - started)) if first else None)
            send(stretch.push(shaper.flush()))
            send(stretch.flush())
            info["frames"] += stats.get("frames", 0)
            info.setdefault("first_audio_ms", stats.get("first_audio_ms"))
            info.setdefault("speed", stats.get("speed"))
            if not stats.get("stopped", True):
                info["cut_off"] = True
        write(END)
        if not info.get("cut_off"):
            self.cache.put(key, b"".join(said))
        self.lines += 1
        self.last_used = time.monotonic()
        info["total_ms"] = int((time.perf_counter() - started) * 1000)
        return info


# A worker started by the Rust supervisor in pipe mode (Transport pipe): any account on the PC can reach its port, so
# the supervisor puts a key into its environment, which other accounts cannot read, and sends it with every call.
# Without a key (the Python supervisor, and Transport http) nothing is asked for.
WORKER_KEY_ENV = "KAFKA_TTS_WORKER_KEY"
KEY_HEADER = "X-Kafka-Key"


class Handler(BaseHTTPRequestHandler):
    server_version = "KafkaTTS/1.0"
    protocol_version = "HTTP/1.1"
    service: Service  # set on the class by make_server
    key: Optional[str] = None  # as service: what a call has to carry (KEY_HEADER)

    def log_message(self, fmt, *args):  # route http.server's own log through logging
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

    def _refused(self, method: str, route: str) -> bool:
        refused = refusal(method, route, self.headers)
        if refused is None and self.key is not None and not hmac.compare_digest(
                (self.headers.get(KEY_HEADER) or "").encode("utf-8", "replace"), self.key.encode("utf-8")):
            refused = 403, "only the TTS server that started this worker may call it"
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
        route = self.path.split("?")[0]
        if self._refused("GET", route):
            return
        if route == "/health":
            health = self.service.health()
            if from_browser(self.headers):
                self._json(200, health_for_page(health), cors=True)
            else:
                self._json(200, health)
        elif route == "/hardware":
            self._json(200, detect_hardware())
        elif route == "/voice-settings":
            self._json(200, self.service.voice_settings())
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self):
        route = self.path.split("?")[0]
        if self._refused("POST", route):
            return
        if route == "/voice-settings":
            try:
                length = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                length = -1
            if not 0 < length <= MAX_BODY:
                self._json(400, {"ok": False, "error": "bad Content-Length"})
                return
            try:
                req = json.loads(self.rfile.read(length).decode("utf-8"))
                if not isinstance(req, dict):
                    raise ValueError("expected JSON object")
            except (ValueError, UnicodeDecodeError):
                self._json(400, {"ok": False, "error": "bad JSON"})
                return
            status, payload = self.service.set_voice_settings(
                consistency=req.get("consistency"),
                seed=req.get("seed"),
                idle_unload_minutes=req.get("idle_unload_minutes"),
            )
            self._json(status, payload)
            return
        if route == "/unload":
            try:
                length = int(self.headers.get("Content-Length", "0"))
            except ValueError:
                length = 0
            if 0 < length <= MAX_BODY:
                self.rfile.read(length)
            self._json(200, self.service.unload())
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
        try:
            request = json.loads(self.rfile.read(length).decode("utf-8"))
            text = str(request.get("text", ""))
            rate = int(request.get("rate", 0))
            # From a supervisor: the line is already cleaned with the lexicon (supervisor.py speak_body).
            clean = request.get("clean") is True
        except (ValueError, UnicodeDecodeError, AttributeError):
            self._json(400, {"error": "bad JSON"})
            return
        backend = self.service.backend
        if backend.state != "ready":
            backend.ensure_loaded_soon()  # after an idle unload, or now and then after an error
            self._json(503, {"error": f"model {backend.state}", **self.service.health()})
            return

        self.send_response(200)
        self.send_header("Content-Type", "application/x-kafka-pcm")
        self.send_header("X-Sample-Rate", str(SAMPLE_RATE))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        writer = Writer(self.wfile, self.connection)
        started = time.perf_counter()
        lost = False
        try:
            info = self.service.speak(text, rate, writer.write, writer.alive, clean=clean)
            log.info("line %r: %s", text[:80], json.dumps({k: v for k, v in info.items() if k != "text"}))
        except (Cancelled, BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            log.info("line %r stopped by the client after %.0f ms", text[:80], (time.perf_counter() - started) * 1000)
        except Exception as exc:  # noqa: BLE001 - the client sees a line without its end frame
            log.exception("line %r failed", text[:80])
            lost = gpu_lost(exc) and backend.cuda_broken()
            if lost:
                # /health would go on saying 'ready' while every line fails.
                backend.state, backend.error = "error", f"GPU lost: {type(exc).__name__}: {exc}"
        finally:
            writer.finish()
        if lost:
            log.error("the GPU was lost (a driver reset or update?): the server exits so the next line starts a fresh one")
            self.service.on_gpu_lost()


class Server(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = False  # a second server on the same port must fail, not share it


def make_server(service: Service, host: str = "127.0.0.1", port: int = 41729, key: Optional[str] = None) -> Server:
    """`key`: every call has to carry it (WORKER_KEY_ENV)."""
    handler = type("BoundHandler", (Handler,), {"service": service, "key": key or None})
    return Server((host, port), handler)
