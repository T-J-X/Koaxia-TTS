"""Self-contained LuxTTS (distilled 4-step ZipVoice + 24 kHz Vocos) backend.

Zero extra pip dependencies: uses the venv's existing PyTorch (CUDA/CPU), torchaudio,
soundfile, and piper_tts's bundled espeak-ng phonemizer. Clones from the short 4.75 s reference clip
(refs/kafka_ref_short.wav + .txt, see short_reference) in ~300 ms and ~530 MB VRAM.

Clause streaming (`LuxStream`, on by default): a sentence's first clause is made on its own and sent while the
rest is made, when the speed measured so far says the rest will be ready before the first clause has played
(no gap mid-sentence). Otherwise, and when the setting is off, the sentence is made whole, as before.
"""

from __future__ import annotations

import contextlib
import gc
import json
import logging
import math
import os
import threading
import time
from pathlib import Path
from typing import Optional

import numpy as np

from .backends import Backend
from .clauses import clause_splits, split_at
from .pacing import FRAME_RATE, SAMPLE_RATE, SAMPLES_PER_FRAME

log = logging.getLogger("kafkatts")

LUX_REQUIRED_FILES = ("config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin")

LUX_STREAM_VALUE = "LuxStream"
HOP = 256                  # samples per mel frame (24 kHz Vocos)
JOIN_GAP_MS = 140          # silence between a streamed clause and the rest (the pause shaper lengthens it)
JOIN_FADE_MS = 8           # fades at the cut edges, so a join never clicks
STREAM_MARGIN = 1.25       # safety factor on the predicted time to make the rest
STREAM_SLACK_S = 0.15      # a gap this short reads as a slightly longer comma pause


def _registry_value(hive_name: str, name: str) -> Optional[str]:
    try:
        import winreg
        hive = getattr(winreg, hive_name)
        with winreg.OpenKey(hive, r"SOFTWARE\KafkaTTS") as key:
            value, _ = winreg.QueryValueEx(key, name)
            return str(value)
    except (ImportError, OSError):
        return None


def lux_stream_setting(read=_registry_value, env=None) -> bool:
    """`LuxStream` (HKCU, then HKLM SOFTWARE\\KafkaTTS; `KAFKA_LUX_STREAM` in the environment wins): "0", "off",
    "false" or "no" makes every sentence whole, as before clause streaming. Anything else, or nothing, streams."""
    env = os.environ if env is None else env
    values = [env.get("KAFKA_LUX_STREAM")] + [read(h, LUX_STREAM_VALUE) for h in ("HKEY_CURRENT_USER", "HKEY_LOCAL_MACHINE")]
    for value in values:
        value = str(value or "").strip().lower()
        if value:
            return value not in ("0", "off", "false", "no")
    return True


def _edges(wav: np.ndarray, hop: int = 240, floor_db: float = -40.0, quiet: float = 0.003) -> tuple[int, int]:
    """First and last sample of sound in `wav` (10 ms frames above the PauseShaper's silence threshold)."""
    if len(wav) < hop:
        return 0, len(wav)
    frames = len(wav) // hop
    rms = np.sqrt(np.mean(wav[:frames * hop].reshape(frames, hop) ** 2, axis=1))
    level = max(quiet, float(np.max(np.abs(wav))) * 10 ** (floor_db / 20))
    loud = np.nonzero(rms > level)[0]
    if not len(loud):
        return 0, len(wav)
    return int(loud[0]) * hop, min(len(wav), (int(loud[-1]) + 1) * hop)


def join_head(wav: np.ndarray) -> np.ndarray:
    """A streamed first clause: its trailing silence cut to 20 ms with a fade, then JOIN_GAP_MS of silence."""
    _, end = _edges(wav)
    out = wav[:min(len(wav), end + int(0.02 * SAMPLE_RATE))].copy()
    fade = min(len(out), int(JOIN_FADE_MS / 1000 * SAMPLE_RATE))
    if fade:
        out[-fade:] *= np.cos(np.linspace(0.0, np.pi / 2, fade, dtype=np.float32)) ** 2
    return np.concatenate([out, np.zeros(int(JOIN_GAP_MS / 1000 * SAMPLE_RATE), dtype=np.float32)])


def join_rest(wav: np.ndarray) -> np.ndarray:
    """The rest of a streamed sentence: its leading silence cut to 10 ms with a fade in."""
    start, _ = _edges(wav)
    out = wav[max(0, start - int(0.01 * SAMPLE_RATE)):].copy()
    fade = min(len(out), int(JOIN_FADE_MS / 1000 * SAMPLE_RATE))
    if fade:
        out[:fade] *= np.sin(np.linspace(0.0, np.pi / 2, fade, dtype=np.float32)) ** 2
    return out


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
                 guidance_scale: float = 3.0, t_shift: float = 0.5, speed_scale: float = 1.15,
                 stream: Optional[bool] = None) -> None:
        super().__init__()
        self.stream = lux_stream_setting() if stream is None else bool(stream)
        # Wall seconds per mel frame the model processes (prompt plus line), from the lines made so far; the
        # warm-up gives the first. None until then: no streaming before the speed is known.
        self.frame_cost_s: Optional[float] = None
        # Split at the first clause whatever the pacing says (tools/lux_stream_check.py measures with it).
        self.stream_always = False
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
        # Restrict deserialization to weights and plain containers. This is defense in depth, not a security boundary. Both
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

    # ---------------------------------------------------------------------------------------- generation

    def _seed(self) -> None:
        import torch
        if self.seed is not None and self.seed >= 0:
            torch.manual_seed(self.seed)

    def _generate(self, ids: list[int]) -> np.ndarray:
        """One piece of text (its token ids) to 24 kHz samples, and the cost per frame noted."""
        import torch

        t0 = time.perf_counter()
        stream_ctx = torch.cuda.stream(self._hi_stream) if self._hi_stream is not None else contextlib.nullcontext()
        with torch.inference_mode(), stream_ctx:
            pred_features, _, _, _ = self.model.sample(
                tokens=[ids],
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
        self._note_cost(int(pred_features.shape[1]), time.perf_counter() - t0)
        return wav

    def _note_cost(self, line_frames: int, seconds: float) -> None:
        cost = seconds / max(1, self._prompt_frames() + line_frames)
        self.frame_cost_s = cost if self.frame_cost_s is None else 0.7 * self.frame_cost_s + 0.3 * cost

    def _prompt_frames(self) -> int:
        return int(self.prompt_features_lens[0]) if self.prompt_features_lens is not None else 0

    def _line_frames(self, n_tokens: int) -> int:
        """Mel frames the model makes for `n_tokens` (ZipVoice's duration rule: the prompt's frames per token)."""
        p, pt = self._prompt_frames(), max(1, len(self.prompt_tokens[0]) if self.prompt_tokens else 1)
        return int(math.ceil(p / pt * n_tokens / self.speed_scale))

    def plan_pieces(self, text: str, playback: float = 1.0, banked_s: float = 0.0) -> list[list[int]]:
        """The token ids to make, in order: the whole line, or (clause streaming) its first clause and then the
        rest. Splits at the earliest clause whose rest will be ready before the head (plus audio already
        queued) has played, by the speed measured so far, with STREAM_MARGIN; a gap of up to STREAM_SLACK_S is
        let pass. The rest's length is estimated from the whole line's tokens, so a line that stays whole costs
        one phonemizer call per candidate split and no more."""
        whole = self._text_to_ids(text)
        if not self.stream or (self.frame_cost_s is None and not self.stream_always):
            return [whole]
        for i in clause_splits(text):
            head, rest = split_at(text, i)
            head_ids = self._text_to_ids(head)
            head_s = self._line_frames(len(head_ids)) * HOP / SAMPLE_RATE / max(playback, 1e-3)
            rest_tokens = max(1, len(whole) - len(head_ids))
            rest_s = (self.frame_cost_s or 0.0) * (self._prompt_frames() + self._line_frames(rest_tokens)) * STREAM_MARGIN
            if self.stream_always or rest_s <= head_s + banked_s + STREAM_SLACK_S:
                return [head_ids, self._text_to_ids(rest)]
        return [whole]

    def say(self, text, emit, playback=1.0, banked_s=0.0, alive=None, max_wait_s=None):
        from .pacing import Cancelled

        with self.lock:
            if self.model is None or self.vocos is None:
                threading.Thread(target=self.ensure_loaded, daemon=True).start()
                raise RuntimeError("model not loaded")
            return self._say(text, emit, playback, banked_s, alive, Cancelled)

    def _say(self, text, emit, playback, banked_s, alive, cancelled):
        """The line, whole or as its first clause and then the rest (plan_pieces). Each piece is sent as soon as
        it is made, in order; the stats are the Python worker's usual ones (of the model's own audio and time,
        so the speed is the model's, joins and sending aside) plus "clauses" (1 or 2)."""
        if alive is not None and not alive():
            raise cancelled()
        t0 = time.perf_counter()
        pieces = self.plan_pieces(text, playback, banked_s)
        self._seed()
        first_ms = None
        made = 0          # samples the model made
        generating = 0.0  # seconds spent making them
        for index, ids in enumerate(pieces):
            if index and alive is not None and not alive():
                raise cancelled()  # hung up while the head played: the rest is not made
            t = time.perf_counter()
            wav = self._generate(ids)
            generating += time.perf_counter() - t
            made += len(wav)
            if alive is not None and not alive():
                raise cancelled()
            if len(pieces) > 1:
                wav = join_head(wav) if index == 0 else join_rest(wav)
            if first_ms is None:
                first_ms = int((time.perf_counter() - t0) * 1000)
            emit(wav)
        frames = max(1, int(round(made / SAMPLES_PER_FRAME)))
        self.speed.add(frames, generating)
        return {
            "frames": frames,
            "first_audio_ms": first_ms,
            "first_frame_ms": first_ms,
            "stopped": True,
            "speed": frames / FRAME_RATE / max(generating, 1e-6),
            "clauses": len(pieces),
        }
