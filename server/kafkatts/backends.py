"""Where the speech comes from: the fine-tuned Qwen3-TTS model, or a test tone (--stub).

A backend turns one sentence into audio, calling `emit(float32 samples at 24 kHz)` as it goes.
Only one sentence is generated at a time (one GPU); the server serialises requests.
"""

from __future__ import annotations

import gc
import json
import logging
import math
import os
import threading
import time
from pathlib import Path
from typing import Any, Callable, Optional

import numpy as np

from .pacing import FRAME_RATE, SAMPLE_RATE, SAMPLES_PER_FRAME, Pacer, SpeedMeter, frame_cap

log = logging.getLogger("kafkatts")

# After a failed load, a line asks for another try at most this often: a load that fails the same way
# each time (VRAM full while WoW runs) would otherwise start over on every raid line.
RETRY_AFTER_ERROR_S = 600.0

DEFAULT_CONSISTENCY = "consistent"
DEFAULT_SEED = 1234
DEFAULT_IDLE_UNLOAD_MINUTES = 0.0   # off: what a Supervisor or Service built without a choice uses
# Free the GPU after this long without a line, when nobody chose otherwise (--idle-unload-minutes, or
# /voice-settings, saved in voice-settings.json): only for a model that holds GPU memory worth freeing.
# Qwen3-TTS holds 2 to 4 GB of VRAM and reloads in about 15 s (Piper says the line meanwhile); LuxTTS
# holds about 0.5 GB and reloads in under 2 s, so it stays loaded.
GPU_IDLE_UNLOAD_MINUTES = 10.0
CONSISTENCY_PRESET_ORDER: tuple[str, ...] = ("deterministic", "consistent", "expressive")
CONSISTENCY_PRESETS: dict[str, dict[str, Any]] = {
    "consistent": {
        "do_sample": True,
        "temperature": 0.45,
        "top_k": 20,
        "top_p": 0.80,
        "repetition_penalty": 1.08,
        "subtalker_dosample": True,
        "subtalker_temperature": 0.35,
        "subtalker_top_k": 15,
        "subtalker_top_p": 0.80,
    },
    "deterministic": {
        "do_sample": False,
        "temperature": 1.0,
        "top_k": 1,
        "top_p": 1.0,
        "repetition_penalty": 1.08,
        "subtalker_dosample": False,
        "subtalker_temperature": 1.0,
        "subtalker_top_k": 1,
        "subtalker_top_p": 1.0,
    },
    "expressive": {
        "do_sample": True,
        "temperature": 0.9,
        "top_k": 50,
        "top_p": 1.0,
        "repetition_penalty": 1.05,
        "subtalker_dosample": True,
        "subtalker_temperature": 0.9,
        "subtalker_top_k": 50,
        "subtalker_top_p": 1.0,
    },
}


def resolve_sampling_config(
    consistency: str = DEFAULT_CONSISTENCY,
    overrides: Optional[dict[str, Any]] = None,
) -> dict[str, Any]:
    key = str(consistency or DEFAULT_CONSISTENCY).strip().lower()
    if key not in CONSISTENCY_PRESETS:
        raise ValueError(
            f"unknown consistency preset {consistency!r}; expected one of {', '.join(CONSISTENCY_PRESET_ORDER)}"
        )
    merged: dict[str, Any] = dict(CONSISTENCY_PRESETS[key])
    for k, v in (overrides or {}).items():
        if v is not None:
            merged[k] = v
    if merged.get("do_sample") is False:
        merged["temperature"] = 1.0
        merged["top_p"] = 1.0
    if merged.get("subtalker_dosample") is False:
        merged["subtalker_temperature"] = 1.0
        merged["subtalker_top_p"] = 1.0
    return merged


def default_state_dir() -> Path:
    base = os.environ.get("LOCALAPPDATA") or os.path.expanduser("~/.local/state")
    return Path(base) / "KafkaTTS"


def default_idle_unload_minutes(backend: Optional[str]) -> float:
    """The idle unload a backend gets when nobody chose one: GPU_IDLE_UNLOAD_MINUTES for Qwen3-TTS
    ("qwen"), off (0) for LuxTTS and anything else."""
    return GPU_IDLE_UNLOAD_MINUTES if str(backend or "").strip().lower() == "qwen" else 0.0


def saved_idle_unload_minutes(state_dir: Optional[Path] = None) -> Optional[float]:
    """The idle unload saved in voice-settings.json, or None when none was ever chosen."""
    return load_voice_settings(state_dir)["idle_unload_minutes"]


def resolve_idle_unload_minutes(
    cli_minutes: Optional[float],
    state_dir: Optional[Path],
    backend: Optional[str],
) -> Optional[float]:
    """The idle unload a process starts with: --idle-unload-minutes when given, else the saved choice,
    else the default for `backend` (default_idle_unload_minutes). With no backend (the supervisor, which
    does not load a model) and nothing chosen: None, automatic, so the worker picks by its own model."""
    if cli_minutes is not None:
        return float(cli_minutes)
    saved = saved_idle_unload_minutes(state_dir)
    if saved is not None:
        return float(saved)
    return default_idle_unload_minutes(backend) if backend else None


def load_voice_settings(state_dir: Optional[Path] = None) -> dict[str, Any]:
    """voice-settings.json, with defaults for what it lacks. "idle_unload_minutes" is None when none was
    ever chosen: then each model gets its own default (default_idle_unload_minutes)."""
    root = Path(state_dir) if state_dir is not None else default_state_dir()
    path = root / "voice-settings.json"
    consistency = DEFAULT_CONSISTENCY
    seed = DEFAULT_SEED
    idle_unload_minutes: Optional[float] = None
    try:
        if path.is_file():
            data = json.loads(path.read_text(encoding="utf-8"))
            if isinstance(data, dict):
                cand = str(data.get("consistency") or "").strip().lower()
                if cand in CONSISTENCY_PRESETS:
                    consistency = cand
                if data.get("seed") is not None:
                    seed = int(data["seed"])
                if data.get("idle_unload_minutes") is not None:
                    idle_val = float(data["idle_unload_minutes"])
                    if idle_val >= 0.0:
                        idle_unload_minutes = idle_val
    except Exception:  # noqa: BLE001
        pass
    return {"consistency": consistency, "seed": seed, "idle_unload_minutes": idle_unload_minutes}


def save_voice_settings(
    state_dir: Optional[Path],
    consistency: str,
    seed: int,
    idle_unload_minutes: Optional[float] = None,
) -> dict[str, Any]:
    key = str(consistency or "").strip().lower()
    if key not in CONSISTENCY_PRESETS:
        raise ValueError(
            f"unknown consistency preset {consistency!r}; expected one of {', '.join(CONSISTENCY_PRESET_ORDER)}"
        )
    seed_val = int(seed)
    root = Path(state_dir) if state_dir is not None else default_state_dir()
    if idle_unload_minutes is None:
        # Not chosen now: keep an earlier choice, and when there is none stay automatic (no key written,
        # so a later switch between Qwen3-TTS and LuxTTS still gets that model's default).
        idle_val = load_voice_settings(root)["idle_unload_minutes"]
    else:
        idle_val = float(idle_unload_minutes)
        if idle_val < 0.0:
            raise ValueError("idle_unload_minutes must be >= 0")
    payload: dict[str, Any] = {"consistency": key, "seed": seed_val}
    if idle_val is not None:
        payload["idle_unload_minutes"] = idle_val
    try:
        root.mkdir(parents=True, exist_ok=True)
        path = root / "voice-settings.json"
        tmp = path.with_suffix(".tmp")
        tmp.write_text(json.dumps(payload, indent=2), encoding="utf-8")
        os.replace(tmp, path)
    except OSError:
        pass
    return {**payload, "idle_unload_minutes": idle_val}


def gpu_lost(exc: BaseException) -> bool:
    """Whether a failed line may have lost the GPU (a driver reset or update): worth asking
    Backend.cuda_broken, which decides. Running out of memory is not: the next line may fit."""
    text = f"{type(exc).__name__}: {exc}"
    if "out of memory" in text.lower():
        return False
    return (type(exc).__name__ == "AcceleratorError"
            or any(s in text for s in ("CUDA error", "CUBLAS_STATUS", "CUDNN_STATUS", "CUDA driver",
                                       "NVIDIA driver", "No CUDA GPUs", "CUDA unknown error")))

Emit = Callable[[np.ndarray], None]


class Backend:
    name = "backend"
    sample_rate = SAMPLE_RATE
    consistency = DEFAULT_CONSISTENCY
    seed: Optional[int] = DEFAULT_SEED

    def __init__(self) -> None:
        self.state = "idle"          # idle -> loading -> ready (or error)
        self.error: Optional[str] = None
        self.speed = SpeedMeter(initial=1.0)
        self.lock = threading.Lock()  # one generation at a time
        self._load_lock = threading.Lock()
        self._failed_at: Optional[float] = None  # time.monotonic() of the last failed load
        self.loading_since: Optional[float] = None  # time.monotonic() when the current load began
        self.load_s: Optional[float] = None  # how long the last good load took (with its warm-up)
        self._warm_in_ram: bool = False
        # Set by the HTTP service, called when a load ends (True: ready). With it, a failed load is
        # not retried in this process: the service exits it so that a fresh one tries again.
        self.on_load_done: Optional[Callable[[bool], None]] = None

    # -- lifecycle -----------------------------------------------------------------------
    def ensure_loaded(self, background: bool = True) -> None:
        """Starts loading if nothing is loaded; returns at once when `background`."""
        with self._load_lock:
            if self.state in ("loading", "ready"):
                return
            self.state, self.error = "loading", None
            self.loading_since = time.monotonic()
        if background:
            threading.Thread(target=self._load_guarded, name="kafkatts-load", daemon=True).start()
        else:
            self._load_guarded()

    def ensure_loaded_soon(self) -> None:
        """For a line that found no model: load after an idle unload. After a failed load, never
        when a service exits the process for a fresh one (on_load_done), else once RETRY_AFTER_ERROR_S
        has passed."""
        if self.state == "error" and (self.on_load_done is not None or (
                self._failed_at is not None and time.monotonic() - self._failed_at < RETRY_AFTER_ERROR_S)):
            return
        self.ensure_loaded()

    def cuda_broken(self) -> bool:
        """Whether this backend needs CUDA and CUDA cannot work in this process any more."""
        return False

    def _can_warm_offload(self) -> bool:
        return False

    def offload_to_ram(self) -> None:
        pass

    def reload_from_ram(self) -> None:
        self.load()

    def _load_guarded(self) -> None:
        try:
            started = time.perf_counter()
            if self._warm_in_ram:
                self.reload_from_ram()
                self._warm_in_ram = False
            else:
                self.load()
            self.warm_up()
            self.load_s = time.perf_counter() - started
            if self.on_load_done is not None:
                self.on_load_done(True)
            self.state = "ready"
            log.info("%s ready in %.1f s (speed %.2fx real time)", self.name, time.perf_counter() - started,
                     self.speed.value)
        except BaseException as exc:  # noqa: BLE001 - reported through /health (a library's SystemExit too)
            log.exception("loading failed")
            # Free what did load (a model that failed its warm-up), or the next try loads a
            # second copy next to it.
            with self.lock:
                self._warm_in_ram = False
                self.release()
            self._failed_at = time.monotonic()
            self.state, self.error = "error", f"{type(exc).__name__}: {exc}"
            if self.on_load_done is not None:
                self.on_load_done(False)

    def unload(self, full: bool = False) -> None:
        with self.lock:
            self.state = "idle"  # first, so no new line starts on a model being freed
            if not full and self._can_warm_offload():
                try:
                    self.offload_to_ram()
                    self._warm_in_ram = True
                    log.info("%s offloaded VRAM to host RAM (warm idle)", self.name)
                    return
                except Exception:  # noqa: BLE001 - fall back to full release
                    log.exception("warm RAM offload failed; performing full release")
            self._warm_in_ram = False
            self.release()
        log.info("%s unloaded (idle)", self.name)

    def load(self) -> None:
        raise NotImplementedError

    def release(self) -> None:
        pass

    def warm_up(self) -> None:
        pass

    # -- speech --------------------------------------------------------------------------
    def say(self, text: str, emit: Emit, playback: float = 1.0, banked_s: float = 0.0, alive=None,
            max_wait_s: Optional[float] = None) -> dict:
        """One sentence. `banked_s`: seconds of audio already sent and not yet played, which
        cover part of this sentence's generation time. `alive()`: false once the client hung
        up. `max_wait_s`: send the first audio by then, whatever the pacing says."""
        raise NotImplementedError


class StubBackend(Backend):
    """A hummed tone shaped like speech, generated at `speed` times real time. For testing the
    bridge and the install without a GPU or model."""

    name = "stub"

    def __init__(self, speed: float = 4.0, first_delay: float = 0.05, load_s: float = 0.0, fail: bool = False) -> None:
        super().__init__()
        self.stub_speed = speed
        self.first_delay = first_delay
        self.load_s = load_s
        self.fail = fail

    def load(self) -> None:
        time.sleep(self.load_s)
        if self.fail:
            raise RuntimeError("the stub was told to fail (--stub-fail)")

    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None):
        from .pacing import Cancelled

        seconds = max(0.4, len(text) / 14.0)
        frames = int(math.ceil(seconds * FRAME_RATE))
        t0 = time.perf_counter()
        time.sleep(self.first_delay)
        phase = 0.0
        sent = 0
        for start in range(0, frames, 4):
            if alive is not None and not alive():
                raise Cancelled()
            n = min(4, frames - start) * SAMPLES_PER_FRAME
            t = (np.arange(n) + sent) / SAMPLE_RATE
            pitch = 200.0 + 25.0 * np.sin(2 * np.pi * 0.7 * t)
            phases = phase + 2 * np.pi * np.cumsum(pitch) / SAMPLE_RATE
            phase = float(phases[-1])
            envelope = 0.25 * (0.55 + 0.45 * np.sin(2 * np.pi * 4.0 * t)) ** 2
            emit((envelope * np.sin(phases)).astype(np.float32))
            sent += n
            time.sleep(n / SAMPLE_RATE / self.stub_speed)
        elapsed = time.perf_counter() - t0
        self.speed.add(frames, elapsed)
        return {"frames": frames, "first_audio_ms": int(self.first_delay * 1000), "stopped": True,
                "speed": frames / FRAME_RATE / max(elapsed, 1e-6)}


class QwenBackend(Backend):
    name = "qwen3-tts"

    def __init__(self, checkpoint: str, speaker: str = "kafka", device: str = "cuda:0", dtype: str = "bfloat16",
                 attn_implementation: Optional[str] = None, stream: bool = True, first_frames: int = 3,
                 chunk_frames: int = 4, attn_context: int = 72, conv_context: int = 8,
                 gen_overrides: Optional[dict] = None, engine: str = "auto",
                 ref_audio: Optional[str] = None, ref_text: Optional[str] = None, seed: Optional[int] = 1234,
                 consistency: str = DEFAULT_CONSISTENCY) -> None:
        """ref_audio (and its transcript ref_text): clone that voice with a Base model, as
        qwen_tts's generate_voice_clone() does, instead of a fine-tuned speaker."""
        super().__init__()
        self.seed = seed       # set before every sentence: the same line comes out the same
        cons_key = str(consistency or DEFAULT_CONSISTENCY).strip().lower()
        if cons_key not in CONSISTENCY_PRESETS:
            raise ValueError(f"unknown consistency preset {consistency!r}")
        self.consistency = cons_key
        self.ref_audio = ref_audio
        self.ref_text = ref_text
        self.clone = None      # the voice-clone prompt, made once at load
        if engine not in ("auto", "fast", "hf"):
            raise ValueError(f"engine must be auto, fast or hf, not {engine!r}")
        self.engine = engine
        self.checkpoint = checkpoint
        self.speaker = speaker
        self.device = device
        self.dtype = dtype
        self.attn_implementation = attn_implementation
        self.stream = stream
        self.first_frames = first_frames
        self.chunk_frames = chunk_frames
        self.attn_context = attn_context
        self.conv_context = conv_context
        self.gen_overrides = gen_overrides or {}
        self.tts = None
        self.fast = None       # a FasterQwen3TTS when its CUDA-graph loop is in use
        self.decoder = None
        self._hi_stream = None # high-priority CUDA stream so fullscreen games do not starve decode steps

    def cuda_broken(self) -> bool:
        """After a driver reset (TDR) or update every CUDA call in this process fails, and a CUDA
        start that failed (the driver still starting after logon) is remembered for the life of the
        process: only a new process can load then. A failure that only lacked memory (out of memory,
        a cuBLAS or cuDNN handle that did not fit while WoW fills the card) is not that: with the
        model freed, a tiny operation still runs. Call it with the model released or idle."""
        if not self.device.startswith("cuda"):
            return False
        try:
            import torch
        except Exception:  # noqa: BLE001 - a broken install, not the GPU: a new process fails the same way
            return False
        try:
            if not torch.cuda.is_available():
                return True
            torch.ones(1, device=self.device).add_(1).item()
            return False
        except Exception as exc:  # noqa: BLE001
            return "out of memory" not in str(exc).lower()

    def effective_gen_overrides(self) -> dict[str, Any]:
        return resolve_sampling_config(self.consistency, self.gen_overrides)

    def _build_fast_graphs(self, fast, rebuild_talker: bool = False) -> None:
        import torch

        talker = fast.model.model.talker
        talker_config = fast.model.model.config.talker_config
        predictor = talker.code_predictor
        pred_config = predictor.model.config
        dtype_val = getattr(torch, self.dtype)

        if rebuild_talker or (hasattr(fast, "predictor_graph") and fast.predictor_graph is not None):
            sampling = self.effective_gen_overrides()
            try:
                from faster_qwen3_tts.predictor_graph import PredictorGraph
            except ImportError:
                PredictorGraph = type(fast.predictor_graph) if fast.predictor_graph is not None else None
            if PredictorGraph is not None:
                fast.predictor_graph = PredictorGraph(
                    predictor,
                    pred_config,
                    talker_config.hidden_size,
                    device=self.device,
                    dtype=dtype_val,
                    do_sample=bool(sampling.get("subtalker_dosample", True)),
                    top_k=int(sampling.get("subtalker_top_k", 50)),
                    top_p=float(sampling.get("subtalker_top_p", 1.0)),
                    temperature=float(sampling.get("subtalker_temperature", 0.9)),
                )
        if rebuild_talker:
            try:
                from faster_qwen3_tts.talker_graph import TalkerGraph
            except ImportError:
                TalkerGraph = None
            if TalkerGraph is not None:
                fast.talker_graph = TalkerGraph(
                    talker.model,
                    talker_config,
                    device=self.device,
                    dtype=dtype_val,
                    max_seq_len=768,
                )
            fast._warmed_up = False

    def _load_fast(self):
        """faster-qwen3-tts (CUDA graphs: several times the speed of qwen_tts's own loop), or
        None when it is not installed or there is no CUDA, for engine "auto"."""
        import torch
        if self.engine == "hf":
            return None
        try:
            from faster_qwen3_tts import FasterQwen3TTS
        except ImportError:
            if self.engine == "fast":
                raise
            log.info("faster-qwen3-tts is not installed: using qwen_tts's own generation loop")
            return None
        if not torch.cuda.is_available() or not self.device.startswith("cuda"):
            if self.engine == "fast":
                raise RuntimeError("the fast engine needs a CUDA GPU")
            return None
        log.info("loading %s on %s (%s) with faster-qwen3-tts", self.checkpoint, self.device, self.dtype)
        fast = FasterQwen3TTS.from_pretrained(self.checkpoint, device=self.device, dtype=getattr(torch, self.dtype),
                                              attn_implementation=self.attn_implementation or "sdpa",
                                              max_seq_len=768)
        self._build_fast_graphs(fast, rebuild_talker=False)
        return fast

    def _can_warm_offload(self) -> bool:
        return self.tts is not None

    def _move_clone_tensors(self, target_device: str) -> None:
        import torch
        if not self.clone:
            return
        for item in self.clone:
            for attr in ("ref_code", "ref_spk_embedding"):
                val = getattr(item, attr, None)
                if isinstance(val, torch.Tensor):
                    setattr(item, attr, val.to(target_device))

    def offload_to_ram(self) -> None:
        import torch
        if self.fast is not None:
            # Critical: drop CUDA graphs & StaticCache buffers before moving weights off GPU.
            self.fast.predictor_graph = None
            self.fast.talker_graph = None
            self.fast._warmed_up = False
        if self.tts is not None and getattr(self.tts, "model", None) is not None:
            if hasattr(self.tts.model, "to"):
                self.tts.model.to("cpu")
            st = getattr(self.tts.model, "speech_tokenizer", None)
            st_mod = getattr(st, "model", None)
            if st_mod is not None and hasattr(st_mod, "to"):
                st_mod.to("cpu")
        self._move_clone_tensors("cpu")
        if self.decoder is not None:
            self.decoder.device = torch.device("cpu")
        self._hi_stream = None
        gc.collect()
        if torch.cuda.is_available():
            torch.cuda.empty_cache()

    def refresh_sampling_graphs(self) -> None:
        """Rebuild and recapture PredictorGraph when consistency/seed changes on a live backend."""
        with self.lock:
            if self.fast is None or getattr(self.fast, "predictor_graph", None) is None:
                return
            self._build_fast_graphs(self.fast, rebuild_talker=False)
            pg = getattr(self.fast, "predictor_graph", None)
            if pg is not None and getattr(self.fast, "_warmed_up", False) and hasattr(pg, "capture"):
                pg.capture(num_warmup=3)

    def reload_from_ram(self) -> None:
        import torch
        if self.tts is None or getattr(self.tts, "model", None) is None:
            self.load()
            return
        non_blocking = self.device.startswith("cuda") and torch.cuda.is_available()
        if hasattr(self.tts.model, "to"):
            self.tts.model.to(self.device, non_blocking=non_blocking)
        st = getattr(self.tts.model, "speech_tokenizer", None)
        st_mod = getattr(st, "model", None)
        if st_mod is not None and hasattr(st_mod, "to"):
            st_mod.to(self.device, non_blocking=non_blocking)
        self._move_clone_tensors(self.device)
        if non_blocking:
            torch.cuda.synchronize(self.device)
        if self.decoder is not None:
            try:
                self.decoder.device = next(self.decoder.decoder.parameters()).device
            except Exception:  # noqa: BLE001
                self.decoder.device = torch.device(self.device)
        self._hi_stream = None
        if self.device.startswith("cuda") and torch.cuda.is_available():
            try:
                self._hi_stream = torch.cuda.Stream(device=self.device, priority=-1)
            except Exception:  # noqa: BLE001
                self._hi_stream = None
        if self.fast is not None:
            self._build_fast_graphs(self.fast, rebuild_talker=True)

    def load(self) -> None:
        # Model-manager downloads and both supervisors converge here. Validate
        # local shard paths again before either Qwen loader reads the index.
        checkpoint = Path(self.checkpoint)
        if checkpoint.is_dir():
            from .models import validate_local_weight_indexes
            validate_local_weight_indexes(checkpoint)

        import torch

        from .streaming import StreamingDecoder

        self.fast = self._load_fast()
        if self.fast is not None:
            tts = self.fast.model  # the qwen_tts model underneath, for the speech decoder and checks
            self.name = "qwen3-tts (fast, CUDA graphs)"
        else:
            from qwen_tts.inference.qwen3_tts_model import Qwen3TTSModel

            kwargs = {"dtype": getattr(torch, self.dtype), "device_map": self.device}
            if self.attn_implementation:
                kwargs["attn_implementation"] = self.attn_implementation
            log.info("loading %s on %s (%s)", self.checkpoint, self.device, self.dtype)
            tts = Qwen3TTSModel.from_pretrained(self.checkpoint, **kwargs)
            self.name = "qwen3-tts"
        self._prepare_voice(tts)
        self.tts = tts
        self.decoder = StreamingDecoder(tts.model.speech_tokenizer.model.decoder,
                                        attn_context=self.attn_context, conv_context=self.conv_context)
        self._hi_stream = None
        if self.device.startswith("cuda") and torch.cuda.is_available():
            try:
                self._hi_stream = torch.cuda.Stream(device=self.device, priority=-1)
            except Exception:  # noqa: BLE001 - fall back to default stream on older drivers
                self._hi_stream = None

    def _prepare_voice(self, tts) -> None:
        """Checks the model fits the voice asked for; makes the voice-clone prompt once."""
        kind = tts.model.tts_model_type
        if self.ref_audio:
            if kind != "base":
                raise ValueError(f"cloning a reference clip needs a Base model; {self.checkpoint} is {kind!r}")
            log.info("cloning %s (%s)", self.ref_audio, "with its transcript" if self.ref_text else "voice only")
            self.clone = tts.create_voice_clone_prompt(ref_audio=str(self.ref_audio), ref_text=self.ref_text or None,
                                                       x_vector_only_mode=not self.ref_text)
            self.name += ", cloning a reference clip"
        else:
            if kind != "custom_voice":
                raise ValueError(f"{self.checkpoint} is a {kind!r} model: give it a reference clip (--ref-audio)")
            speakers = tts.get_supported_speakers() or []
            if speakers and self.speaker.lower() not in speakers:
                raise ValueError(f"speaker {self.speaker!r} not in this checkpoint (it has {', '.join(speakers)})")

    def release(self) -> None:
        self._warm_in_ram = False
        self.tts = None
        self.fast = None
        self.clone = None
        self.decoder = None
        self._hi_stream = None
        gc.collect()
        try:
            import torch
            if torch.cuda.is_available():
                torch.cuda.empty_cache()
        except Exception:  # noqa: BLE001
            pass

    def warm_up(self) -> None:
        # The first generation compiles kernels and sizes caches (and, with the fast engine,
        # captures its CUDA graphs); do it before a real line waits.
        try:
            for text in ("Warming up.", "Hello there, how does this sound?"):
                self.say(text, lambda _wav: None)
        except Exception:
            if self.fast is None or self.engine == "fast":
                raise
            # CUDA graphs did not work on this card/driver: qwen_tts's own loop on the same model.
            log.exception("the fast engine failed to warm up: using qwen_tts's own generation loop")
            self.fast = None
            self.name = "qwen3-tts"
            for text in ("Warming up.", "Hello there, how does this sound?"):
                self.say(text, lambda _wav: None)

    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None):
        from .streaming import stream_line, stream_line_fast, whole_line

        cap = frame_cap(text)
        if self.fast is not None:
            cap = min(cap, 520)  # fits comfortably inside max_seq_len=768 alongside the reference prompt
        with self.lock:
            if self.tts is None or self._warm_in_ram or self.state == "idle":
                # Unloaded (in RAM or fully released) between the ready check and here: load again for
                # the next line. The client gets no audio and speaks this one with its fallback voice.
                threading.Thread(target=self.ensure_loaded, daemon=True).start()
                raise RuntimeError("model not loaded")
            import contextlib
            import torch

            t0 = time.perf_counter()
            if self.seed is not None and self.seed >= 0:
                torch.manual_seed(self.seed)
            stream_ctx = torch.cuda.stream(self._hi_stream) if self._hi_stream is not None else contextlib.nullcontext()
            with stream_ctx:
                if not self.stream:
                    wav = whole_line(self.tts, text, self.speaker, max_frames=cap, clone=self.clone,
                                     gen_overrides=self.effective_gen_overrides())
                    emit(wav)
                    frames = int(len(wav) / SAMPLES_PER_FRAME)
                    elapsed = time.perf_counter() - t0
                    self.speed.add(frames, elapsed)
                    return {"frames": frames, "first_audio_ms": int(elapsed * 1000), "stopped": frames < cap - 1,
                            "speed": frames / FRAME_RATE / max(elapsed, 1e-6)}
                from .pacing import estimate_frames
                # banked_s is seconds as heard (after the rate change); the pacer counts frames of the
                # model's own speech. margin=1.12 starts audio faster without risking stutter at >1.15x.
                pacer = Pacer(est_frames=estimate_frames(text), prior_speed=self.speed.value, playback=playback,
                              first_frames=self.first_frames, margin=1.12,
                              banked_frames=int(banked_s * FRAME_RATE * playback),
                              max_wait_s=max_wait_s)
                overrides = self.effective_gen_overrides()
                if self.fast is not None:
                    sampling = {**(self.tts.generate_defaults or {}), **overrides}
                    stats = stream_line_fast(self.fast, text, self.speaker, emit, pacer, self.decoder,
                                             chunk_frames=self.chunk_frames, max_frames=cap, sampling=sampling,
                                             alive=alive, clone=self.clone)
                else:
                    stats = stream_line(self.tts, text, self.speaker, emit, pacer, self.decoder,
                                        chunk_frames=self.chunk_frames, max_frames=cap,
                                        gen_overrides=overrides, alive=alive, clone=self.clone)
            self.speed.add(stats.frames, stats.generate_s)
            return {"frames": stats.frames, "first_audio_ms": int(stats.first_audio_s * 1000),
                    "first_frame_ms": int(stats.first_frame_s * 1000), "stopped": stats.stopped,
                    "speed": stats.frames / FRAME_RATE / max(stats.generate_s, 1e-6)}
