"""Self-contained LuxTTS (distilled 4-step ZipVoice + 24 kHz Vocos) backend.

Zero extra pip dependencies: uses the venv's existing PyTorch (CUDA/CPU), torchaudio,
soundfile, and piper_tts's bundled espeak-ng phonemizer. Clones from the short 4.75 s reference clip
(refs/kafka_ref_short.wav + .txt, see short_reference) in ~300 ms and ~530 MB VRAM.
"""

from __future__ import annotations

import contextlib
import gc
import json
import logging
import threading
import time
from pathlib import Path
from typing import Optional

import numpy as np

from .backends import Backend
from .pacing import FRAME_RATE, SAMPLE_RATE, SAMPLES_PER_FRAME

log = logging.getLogger("kafkatts")

LUX_REQUIRED_FILES = ("config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin")


def _build_vocos_24k():
    import torch
    import torch.nn as nn

    class ConvNeXtBlock(nn.Module):
        def __init__(self, dim: int = 512, intermediate_dim: int = 1536):
            super().__init__()
            self.dwconv = nn.Conv1d(dim, dim, kernel_size=7, padding=3, groups=dim)
            self.norm = nn.LayerNorm(dim, eps=1e-6)
            self.pwconv1 = nn.Linear(dim, intermediate_dim)
            self.act = nn.GELU()
            self.pwconv2 = nn.Linear(intermediate_dim, dim)
            self.gamma = nn.Parameter(torch.ones(dim))

        def forward(self, x):
            residual = x
            x = self.dwconv(x).transpose(1, 2)
            x = self.gamma * self.pwconv2(self.act(self.pwconv1(self.norm(x))))
            return residual + x.transpose(1, 2)

    class VocosBackbone(nn.Module):
        def __init__(self):
            super().__init__()
            self.embed = nn.Conv1d(100, 512, kernel_size=7, padding=3)
            self.norm = nn.LayerNorm(512, eps=1e-6)
            self.convnext = nn.ModuleList([ConvNeXtBlock() for _ in range(8)])
            self.final_layer_norm = nn.LayerNorm(512, eps=1e-6)

        def forward(self, x):
            x = self.norm(self.embed(x).transpose(1, 2)).transpose(1, 2)
            for block in self.convnext:
                x = block(x)
            return self.final_layer_norm(x.transpose(1, 2))

    class ISTFTHead(nn.Module):
        def __init__(self):
            super().__init__()
            self.out = nn.Linear(512, 1026)
            self.register_buffer("window", torch.hann_window(1024), persistent=False)

        def forward(self, x):
            x = self.out(x).transpose(1, 2)
            mag, phase = x.chunk(2, dim=1)
            mag = torch.clamp(torch.exp(mag), max=1e2)
            spec = mag * (torch.cos(phase) + 1j * torch.sin(phase))
            return torch.istft(spec, n_fft=1024, hop_length=256, win_length=1024, window=self.window, center=True)

    class Vocos24k(nn.Module):
        def __init__(self):
            super().__init__()
            self.backbone = VocosBackbone()
            self.head = ISTFTHead()

        @torch.inference_mode()
        def decode(self, features):
            return self.head(self.backbone(features))

    return Vocos24k()


# LuxTTS clones Kafka from a 4 to 5 s clip (the owner's decision of 2026-12-14): the model's prompt is the
# clip's frames, so a clip half as long roughly halves its CPU time. Qwen3-TTS keeps the 9.5 s clip.
FULL_REFERENCE = "kafka_ref_clean.wav"
SHORT_REFERENCE = "kafka_ref_short.wav"


def short_reference(ref_audio: Optional[str], ref_text: Optional[str]) -> tuple[Optional[str], Optional[str]]:
    """The clip and transcript LuxTTS uses: the kit's short clip (refs/kafka_ref_short.wav and its .txt) when it
    was given the kit's 9.5 s clip and the short one sits beside it; any other clip as given."""
    if not ref_audio or Path(ref_audio).name.lower() != FULL_REFERENCE:
        return ref_audio, ref_text
    short = Path(ref_audio).with_name(SHORT_REFERENCE)
    text = short.with_suffix(".txt")
    if not (short.is_file() and text.is_file()):
        return ref_audio, ref_text
    return str(short), text.read_text(encoding="utf-8-sig").strip()


class LuxTTSBackend(Backend):
    name = "LuxTTS Turbo (4-step flow matching)"

    def __init__(self, checkpoint: str, ref_audio: Optional[str] = None, ref_text: Optional[str] = None,
                 device: str = "cuda:0", seed: Optional[int] = 1234, num_steps: int = 4,
                 guidance_scale: float = 3.0, t_shift: float = 0.5, speed_scale: float = 1.15) -> None:
        super().__init__()
        self.checkpoint = str(checkpoint)
        self.ref_audio = ref_audio
        self.ref_text = ref_text or ""
        self.device = device
        self.seed = seed
        self.num_steps = num_steps
        self.guidance_scale = guidance_scale
        self.t_shift = t_shift
        self.speed_scale = speed_scale
        self.model = None
        self.vocos = None
        self.phonemizer = None
        self.token2id: dict[str, int] = {}
        self.prompt_tokens: list[list[int]] = []
        self.prompt_features = None
        self.prompt_features_lens = None
        self.prompt_rms: float = 0.1
        self._hi_stream = None
        self._target_rms = 0.1
        self._runtime_device = "cpu"

    def _text_to_ids(self, text: str) -> list[int]:
        ids: list[int] = []
        for sent in self.phonemizer.phonemize("en-us", text):
            for ch in sent:
                tid = self.token2id.get(ch)
                if tid is not None:
                    ids.append(tid)
        if not ids:
            ids.append(self.token2id.get(" ", 3))
        return ids

    def cuda_broken(self) -> bool:
        if not self._runtime_device.startswith("cuda"):
            return False
        try:
            import torch
            if not torch.cuda.is_available():
                return True
            torch.ones(1, device=self._runtime_device).add_(1).item()
            return False
        except Exception as exc:  # noqa: BLE001
            return "out of memory" not in str(exc).lower()

    def load(self) -> None:
        import soundfile as sf
        import torch
        import torchaudio
        from piper_tts.phonemize_espeak import EspeakPhonemizer

        from .zipvoice_arch.zipvoice_distill import ZipVoiceDistill

        root = Path(self.checkpoint)
        for rel in LUX_REQUIRED_FILES:
            if not (root / rel).is_file():
                raise FileNotFoundError(f"LuxTTS checkpoint is missing {rel} in {root}")
        if not self.ref_audio or not Path(self.ref_audio).is_file():
            raise FileNotFoundError(f"LuxTTS requires a reference clip (--ref-audio): {self.ref_audio}")

        use_cuda = self.device.startswith("cuda") and torch.cuda.is_available()
        self._runtime_device = self.device if use_cuda else "cpu"
        dev = torch.device(self._runtime_device)
        log.info("loading LuxTTS from %s on %s", root, self._runtime_device)

        token2id: dict[str, int] = {}
        for line in (root / "tokens.txt").read_text(encoding="utf-8").splitlines():
            if "\t" in line:
                tok, tid = line.rstrip("\r\n").split("\t")
                token2id[tok] = int(tid)
        self.token2id = token2id
        self.phonemizer = EspeakPhonemizer()

        cfg = json.loads((root / "config.json").read_text(encoding="utf-8"))
        model = ZipVoiceDistill(**cfg["model"], vocab_size=len(token2id), pad_id=token2id["_"])
        # weights_only: tensors and plain containers only, so a changed file cannot run code when it is read. Both
        # files at the pinned commit (models.py CATALOG) hold just an OrderedDict of float tensors.
        ckpt = torch.load(str(root / "model.pt"), map_location="cpu", weights_only=True)
        sd_m = ckpt["model"] if isinstance(ckpt, dict) and "model" in ckpt else ckpt
        model.load_state_dict(sd_m, strict=True)
        model = model.to(dev).eval()

        vocos = _build_vocos_24k()
        sd_v = torch.load(str(root / "vocoder" / "vocos.bin"), map_location="cpu", weights_only=True)
        if isinstance(sd_v, dict) and "state_dict" in sd_v:
            sd_v = sd_v["state_dict"]
        vocos.load_state_dict(
            {k: v for k, v in sd_v.items() if k.startswith("backbone.") or k.startswith("head.")},
            strict=False,
        )
        vocos = vocos.to(dev).eval()

        wav_np, sr = sf.read(str(self.ref_audio), dtype="float32")
        if wav_np.ndim > 1:
            wav_np = wav_np.mean(axis=1)
        wav_t = torch.from_numpy(wav_np).unsqueeze(0)
        if sr != SAMPLE_RATE:
            wav_t = torchaudio.functional.resample(wav_t, sr, SAMPLE_RATE)
        rms = float(torch.sqrt(torch.mean(wav_t ** 2)).item())
        if rms > 0.0 and rms < self._target_rms:
            wav_t = wav_t * (self._target_rms / rms)
        mel_fn = torchaudio.transforms.MelSpectrogram(
            sample_rate=SAMPLE_RATE, n_fft=1024, hop_length=256, n_mels=100, center=True, power=1,
        )
        mel = mel_fn(wav_t).clamp(min=1e-7).log()
        num_frames = int(round(wav_t.shape[1] / 256.0))
        if mel.shape[-1] > num_frames:
            mel = mel[:, :, :num_frames]

        self.prompt_rms = rms if rms > 0.0 else self._target_rms
        self.prompt_features = (mel.squeeze(0).t().unsqueeze(0) * 0.1).to(dev)
        self.prompt_features_lens = torch.tensor([self.prompt_features.size(1)], device=dev)
        self.prompt_tokens = [self._text_to_ids(self.ref_text or "Hello.")]
        self.model = model
        self.vocos = vocos
        self._hi_stream = None
        if use_cuda:
            try:
                self._hi_stream = torch.cuda.Stream(device=self._runtime_device, priority=-1)
            except Exception:  # noqa: BLE001
                self._hi_stream = None
        self.name = f"LuxTTS Turbo ({'GPU' if use_cuda else 'CPU'})"

    def release(self) -> None:
        self.model = None
        self.vocos = None
        self.prompt_features = None
        self.prompt_features_lens = None
        self._hi_stream = None
        gc.collect()
        try:
            import torch
            if torch.cuda.is_available():
                torch.cuda.empty_cache()
        except Exception:  # noqa: BLE001
            pass

    def warm_up(self) -> None:
        for text in ("Warming up.", "Hello there, how does this sound?"):
            self.say(text, lambda _wav: None)

    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None):
        from .pacing import Cancelled

        with self.lock:
            if self.model is None or self.vocos is None:
                threading.Thread(target=self.ensure_loaded, daemon=True).start()
                raise RuntimeError("model not loaded")
            if alive is not None and not alive():
                raise Cancelled()
            import torch

            t0 = time.perf_counter()
            if self.seed is not None and self.seed >= 0:
                torch.manual_seed(self.seed)
            toks = [self._text_to_ids(text)]
            stream_ctx = torch.cuda.stream(self._hi_stream) if self._hi_stream is not None else contextlib.nullcontext()
            with torch.inference_mode(), stream_ctx:
                pred_features, _, _, _ = self.model.sample(
                    tokens=toks,
                    prompt_tokens=self.prompt_tokens,
                    prompt_features=self.prompt_features,
                    prompt_features_lens=self.prompt_features_lens,
                    speed=self.speed_scale,
                    t_shift=self.t_shift,
                    duration="predict",
                    num_step=self.num_steps,
                    guidance_scale=self.guidance_scale,
                )
                wav_t = self.vocos.decode(pred_features.permute(0, 2, 1) / 0.1).squeeze(0).clamp(-1.0, 1.0)
                if self.prompt_rms < self._target_rms:
                    wav_t = wav_t * (self.prompt_rms / self._target_rms)
                wav = wav_t.detach().cpu().numpy().astype(np.float32, copy=False)
            if alive is not None and not alive():
                raise Cancelled()
            elapsed = time.perf_counter() - t0
            emit(wav)
            frames = max(1, int(round(len(wav) / SAMPLES_PER_FRAME)))
            self.speed.add(frames, elapsed)
            return {
                "frames": frames,
                "first_audio_ms": int(elapsed * 1000),
                "first_frame_ms": int(elapsed * 1000),
                "stopped": True,
                "speed": frames / FRAME_RATE / max(elapsed, 1e-6),
            }
