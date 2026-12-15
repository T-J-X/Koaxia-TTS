"""The stand-in engine: the worked example of docs/ADD_AN_ENGINE.md, built step by step as the guide says.

It hums a tone shaped like speech instead of speaking, needs no model, no GPU and no packages of its own, and
ships turned off ("enabled": false in engine.json). CI turns it on (KAFKA_TTS_ENABLE_ENGINES=tone) to prove that
an engine added this way shows up in GET /models on both supervisors, in the Models tab, and speaks through the
model worker.
"""

from __future__ import annotations

import math
import time
import wave
from pathlib import Path
from typing import Optional

import numpy as np

from kafkatts.backends import Backend
from kafkatts.pacing import FRAME_RATE, SAMPLE_RATE, SAMPLES_PER_FRAME, Cancelled

FRAMES_PER_CHUNK = 4  # 4 frames of 80 ms: about a third of a second of audio per emit


class ToneBackend(Backend):
    name = "stand-in tone"  # what /health says as "backend" (the Health tab names the loaded engine from it)

    # Step 1: the constructor takes what the worker gives every engine (kafka_server.py --worker).
    def __init__(self, checkpoint: str, ref_audio: Optional[str] = None, ref_text: Optional[str] = None,
                 device: str = "cuda:0", seed: Optional[int] = 1234) -> None:
        super().__init__()
        self.checkpoint = checkpoint  # the engine's "weights" folder from engine.json
        self.ref_audio = ref_audio    # refs/kafka_ref_clean.wav (or the player's own clip)
        self.ref_text = ref_text or ""
        self.device = device
        self.seed = seed
        self.pitch_hz: Optional[float] = None

    # Step 2: load the model and the reference clip. A real engine loads its weights onto `device` here.
    def load(self) -> None:
        if not Path(self.checkpoint, "engine.json").is_file():
            raise FileNotFoundError(f"the stand-in's folder is not {self.checkpoint}")
        seconds = 0.0
        if self.ref_audio and Path(self.ref_audio).is_file():
            with wave.open(str(self.ref_audio)) as w:
                seconds = w.getnframes() / float(w.getframerate())
        # Something from the clip, so the voice depends on it as a real engine's would.
        self.pitch_hz = 180.0 + 4.0 * (seconds % 10.0)

    # Step 3: speak one sentence as 24 kHz mono float32 PCM in chunks of whole 80 ms frames, through emit().
    # The lock (from Backend) keeps two lines, or a line and an unload, off the model at once.
    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None) -> dict:
        with self.lock:
            return self._say(text, emit, alive)

    def _say(self, text, emit, alive) -> dict:
        if self.pitch_hz is None:
            raise RuntimeError("say() before load()")
        t0 = time.perf_counter()
        frames = max(5, int(math.ceil(len(text) / 14.0 * FRAME_RATE)))
        first_audio_ms = None
        phase, sent = 0.0, 0
        for start in range(0, frames, FRAMES_PER_CHUNK):
            if alive is not None and not alive():
                raise Cancelled()  # the client hung up: stop at once
            n = min(FRAMES_PER_CHUNK, frames - start) * SAMPLES_PER_FRAME
            t = (np.arange(n) + sent) / SAMPLE_RATE
            pitch = self.pitch_hz + 25.0 * np.sin(2 * np.pi * 0.7 * t)
            phases = phase + 2 * np.pi * np.cumsum(pitch) / SAMPLE_RATE
            phase = float(phases[-1])
            envelope = 0.2 * (0.55 + 0.45 * np.sin(2 * np.pi * 4.0 * t)) ** 2
            emit((envelope * np.sin(phases)).astype(np.float32))
            if first_audio_ms is None:
                first_audio_ms = int((time.perf_counter() - t0) * 1000)
            sent += n
        elapsed = max(time.perf_counter() - t0, 1e-6)
        self.speed.add(frames, elapsed)
        return {"frames": frames, "first_audio_ms": first_audio_ms or 0, "stopped": True,
                "speed": frames / FRAME_RATE / elapsed}

    # Step 4: free everything load() took (VRAM above all). The worker calls it on an idle unload or a failed load.
    def release(self) -> None:
        self.pitch_hz = None
