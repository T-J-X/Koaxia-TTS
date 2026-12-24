"""Export LuxTTS (distilled 4-step ZipVoice + 24 kHz Vocos) to ONNX for the Rust engine, and check it.

    python tools/export_luxtts_onnx.py --checkpoint <LuxTTS folder> --out <onnx folder> [--verify] [--int8]
    python tools/export_luxtts_onnx.py --random-weights tiny --out <folder> --verify --fixtures <folder>

The checkpoint folder is the one the kit downloads from YatharthS/LuxTTS (config.json, tokens.txt, model.pt,
vocoder/vocos.bin; `server/kafkatts/models.py` keeps it in %LOCALAPPDATA%\\KafkaTTS\\models\\YatharthS--LuxTTS).
`--download` fetches those four files from Hugging Face into --checkpoint first.

It writes three graphs, split where the k2-fsa ZipVoice export splits (same input and output names, so the
Rust engine also runs upstream's text_encoder.onnx and fm_decoder.onnx):

- text_encoder.onnx: tokens (1, S) int64, prompt_tokens (1, P) int64, prompt_features_len () int64,
  speed () float -> text_condition (1, T, 100). It holds the token embedding, the text Zipformer and the
  duration rule of `ZipVoice.forward_text_inference_ratio_duration` (each token gets the same share of the
  frames; the remainder goes to the padding token).
- fm_decoder.onnx: t () float, x, text_condition, speech_condition (N, T, 100), guidance_scale () float ->
  v (N, T, 100). One solver step; the 4-step anchored Euler loop runs in the caller.
- vocos.onnx: features (N, T, 100) as the solver makes them -> spec_re, spec_im (N, 513, T): the Vocos
  backbone and head up to the complex spectrum. The inverse STFT runs in the caller (ONNX has no ISTFT).

Plus tokens.txt and luxtts-onnx.json (sample rate, STFT and solver settings) beside them.

--verify runs one line through PyTorch (`kafkatts.luxtts.LuxTTSBackend`, the kit's own path, on the CPU) and
through the ONNX graphs with the same noise, and prints the largest absolute error of the text condition,
the mel features and the audio. --fixtures writes that line's inputs and outputs for the Rust parity test
(`app/lux/tests/parity.rs`, KAFKA_LUX_FIXTURES). --random-weights builds a model of the right shapes with random
weights ("full": LuxTTS's own sizes, "tiny": small, for tests) when the real weights are not to hand.
"""

from __future__ import annotations

import argparse
import copy
import json
import math
import os
import shutil
import sys
import time
from pathlib import Path

os.environ.setdefault("NUMBA_CACHE_DIR", str(Path.home() / ".cache" / "numba"))

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "server"))

import numpy as np  # noqa: E402
import torch  # noqa: E402

LUX_FILES = ("config.json", "tokens.txt", "model.pt", "vocoder/vocos.bin")
HF_REPO = "YatharthS/LuxTTS"
SAMPLE_RATE = 24000
N_FFT = 1024
HOP = 256
FEAT_DIM = 100
FEAT_SCALE = 0.1
OPSET = 17
GRAPHS = ("text_encoder", "fm_decoder", "vocos")  # as kafka_lux::config::GRAPHS
# The line the fixtures stream (LuxStream): a first clause, then the rest.
STREAM_LINE = "Before you leave, take this map and show it to the guard at the eastern gate."
# The longest input the graphs take, in frames (at 24000 / 256 frames a second: about 85 s, prompt included).
# The relative-position tables are built to this size before tracing; a longer trace would rebuild them in
# the graph from the example's length and bake that length in.
MAX_FRAMES = 8000

# LuxTTS's own config.json "model" block, for --random-weights full.
FULL_CONFIG = {
    "fm_decoder_downsampling_factor": [1, 2, 4, 2, 1],
    "fm_decoder_num_layers": [2, 2, 4, 4, 4],
    "fm_decoder_cnn_module_kernel": [31, 15, 7, 15, 31],
    "fm_decoder_feedforward_dim": 1536,
    "fm_decoder_num_heads": 4,
    "fm_decoder_dim": 512,
    "text_encoder_num_layers": 4,
    "text_encoder_feedforward_dim": 512,
    "text_encoder_cnn_module_kernel": 9,
    "text_encoder_num_heads": 4,
    "text_encoder_dim": 192,
    "query_head_dim": 32,
    "value_head_dim": 12,
    "pos_head_dim": 4,
    "pos_dim": 48,
    "time_embed_dim": 192,
    "text_embed_dim": 192,
    "feat_dim": FEAT_DIM,
}
TINY_CONFIG = {
    "fm_decoder_downsampling_factor": [1, 2, 1],
    "fm_decoder_num_layers": [1, 1, 1],
    "fm_decoder_cnn_module_kernel": [7, 5, 7],
    "fm_decoder_feedforward_dim": 96,
    "fm_decoder_num_heads": 2,
    "fm_decoder_dim": 64,
    "text_encoder_num_layers": 1,
    "text_encoder_feedforward_dim": 64,
    "text_encoder_cnn_module_kernel": 5,
    "text_encoder_num_heads": 2,
    "text_encoder_dim": 32,
    "query_head_dim": 8,
    "value_head_dim": 4,
    "pos_head_dim": 2,
    "pos_dim": 16,
    "time_embed_dim": 32,
    "text_embed_dim": 32,
    "feat_dim": FEAT_DIM,
}
# For --random-weights: pad, BOS, EOS, space, then the symbols espeak-ng's en-us voice gives.
RANDOM_TOKENS = "_^$ !'(),-.:;?abcdefhijklmnopqrstuvwxyzæçðøħŋœǀǁǂǃɐɑɒɓɔɕɖɗɘəɚɛɜɞɟɠɡɢɣɤɥɦɧɨɪɫɬɭɮɯɰɱɲɳɴɵɶɸɹɺɻɽɾʀʁʂʃʄʈʉʊʋʌʍʎʏʐʑʒʔʕʘʙʛʜʝʟʡʢʲˈˌːˑ˞βθχᵻⱱ"


# ---------------------------------------------------------------------------------------------- model loading


def download(checkpoint: Path) -> None:
    from huggingface_hub import hf_hub_download

    checkpoint.mkdir(parents=True, exist_ok=True)
    for rel in LUX_FILES:
        if not (checkpoint / rel).is_file():
            print(f"downloading {rel}")
            hf_hub_download(HF_REPO, rel, local_dir=str(checkpoint))


def make_random_checkpoint(folder: Path, size: str, seed: int = 7) -> Path:
    """A LuxTTS folder with random weights of the right shapes (no download)."""
    from kafkatts.luxtts import _build_vocos_24k
    from kafkatts.zipvoice_arch.zipvoice_distill import ZipVoiceDistill

    folder.mkdir(parents=True, exist_ok=True)
    (folder / "vocoder").mkdir(exist_ok=True)
    cfg = FULL_CONFIG if size == "full" else TINY_CONFIG
    (folder / "config.json").write_text(json.dumps({"model": cfg, "feature": {"sampling_rate": SAMPLE_RATE,
                                                                            "type": "vocos"}}), encoding="utf-8")
    (folder / "tokens.txt").write_text("".join(f"{ch}\t{i}\n" for i, ch in enumerate(RANDOM_TOKENS)),
                                       encoding="utf-8")
    torch.manual_seed(seed)
    model = ZipVoiceDistill(**cfg, vocab_size=len(RANDOM_TOKENS), pad_id=0)
    with torch.no_grad():
        # Default init leaves some scales at zero or one; jitter everything so every weight matters.
        for p in model.parameters():
            p.add_(torch.randn_like(p) * 0.05)
    torch.save({"model": model.state_dict()}, folder / "model.pt")
    vocos = _build_vocos_24k()
    with torch.no_grad():
        for p in vocos.parameters():
            p.add_(torch.randn_like(p) * 0.02)
    torch.save(vocos.state_dict(), folder / "vocoder" / "vocos.bin")
    return folder


def load_backend(checkpoint: Path, ref_audio: Path, ref_text: str):
    """The kit's own LuxTTS backend, on the CPU (the reference the ONNX graphs are checked against)."""
    from kafkatts.luxtts import LuxTTSBackend

    backend = LuxTTSBackend(str(checkpoint), ref_audio=str(ref_audio), ref_text=ref_text, device="cpu")
    backend.load()
    return backend


# ------------------------------------------------------------------------------------------------- wrappers


class TextEncoder(torch.nn.Module):
    """Tokens and prompt tokens -> the text condition, one embedding per output frame (batch 1)."""

    def __init__(self, model):
        super().__init__()
        self.model = model
        self.pad_id = int(model.pad_id)

    def forward(self, tokens, prompt_tokens, prompt_features_len, speed):
        cat = torch.cat([prompt_tokens, tokens], dim=1)  # (1, n)
        # pad_labels appends one padding token, which the encoder masks out.
        cat = torch.cat([cat, torch.zeros_like(cat[:, :1]) + self.pad_id], dim=1)  # (1, n + 1)
        n = torch.ones_like(cat[0]).sum() - 1  # tokens without the pad, as a traced tensor
        positions = torch.cumsum(torch.ones_like(cat[0]), 0) - 1  # 0 .. n
        padding_mask = (positions >= n).unsqueeze(0)
        embed = self.model.embed(cat)
        embed = self.model.text_encoder(x=embed, t=None, padding_mask=padding_mask)  # (1, n + 1, 100)

        # forward_text_inference_ratio_duration, in float32 as torch does it there.
        prompt_len = prompt_features_len.reshape(1)
        n_prompt = torch.ones_like(prompt_tokens[0]).sum().reshape(1)
        n_text = torch.ones_like(tokens[0]).sum().reshape(1)
        extra = torch.ceil(prompt_len.float() / n_prompt.float() * n_text.float() / speed.reshape(1))
        num_frames = prompt_len + extra.long()  # (1,)

        # prepare_avg_tokens_durations + get_tokens_index: every token gets num_frames // n frames, the
        # remaining frames get the padding token (index n).
        avg = num_frames // n
        frames = torch.arange(num_frames[0], dtype=torch.long)  # 0 .. num_frames - 1
        index = torch.where(avg > 0, torch.minimum(frames // torch.clamp(avg, min=1), n), n)
        return embed.index_select(1, index)


class FmDecoder(torch.nn.Module):
    """One flow-matching step: the velocity at time t (DistillDiffusionModel: guidance is an input embedding)."""

    def __init__(self, model):
        super().__init__()
        self.model = model

    def forward(self, t, x, text_condition, speech_condition, guidance_scale):
        return self.model.forward_fm_decoder(t=t, xt=x, text_condition=text_condition,
                                             speech_condition=speech_condition, padding_mask=None,
                                             guidance_scale=guidance_scale)


class Vocos(torch.nn.Module):
    """Solver features (N, T, 100) -> the complex spectrum (N, 513, T) that the inverse STFT turns to audio."""

    def __init__(self, vocos):
        super().__init__()
        self.vocos = vocos

    def forward(self, features):
        x = self.vocos.backbone(features.permute(0, 2, 1) / FEAT_SCALE)
        x = self.vocos.head.out(x).transpose(1, 2)
        mag, phase = x.chunk(2, dim=1)
        mag = torch.clamp(torch.exp(mag), max=1e2)
        return mag * torch.cos(phase), mag * torch.sin(phase)


# --------------------------------------------------------------------------------------------------- export


def _export(module, args, path: Path, input_names, output_names, dynamic_axes) -> None:
    with torch.no_grad():
        torch.onnx.export(module, args, str(path), input_names=input_names, output_names=output_names,
                          dynamic_axes=dynamic_axes, opset_version=OPSET, do_constant_folding=True, dynamo=False)


def extend_positions(model, frames: int = MAX_FRAMES) -> None:
    from kafkatts.zipvoice_arch.zipformer import CompactRelPositionalEncoding

    for module in model.modules():
        if isinstance(module, CompactRelPositionalEncoding):
            module.extend_pe(torch.zeros(frames))


def export(backend, out: Path, cfg: dict) -> None:
    """Traces copies of the backend's model and vocoder: the backend stays as the kit loads it, for verify()."""
    out.mkdir(parents=True, exist_ok=True)
    model = copy.deepcopy(backend.model).eval()
    extend_positions(model)
    p = backend.prompt_features.size(1)
    tokens = torch.tensor([backend._text_to_ids("Hello there.")], dtype=torch.long)
    prompt_tokens = torch.tensor(backend.prompt_tokens, dtype=torch.long)
    t0 = time.perf_counter()
    _export(TextEncoder(model), (tokens, prompt_tokens, torch.tensor(p, dtype=torch.long),
                                 torch.tensor(1.0)), out / "text_encoder.onnx",
            ["tokens", "prompt_tokens", "prompt_features_len", "speed"], ["text_condition"],
            {"tokens": {1: "S"}, "prompt_tokens": {1: "P"}, "text_condition": {1: "T"}})
    x = torch.randn(1, p + 40, FEAT_DIM)
    _export(FmDecoder(model), (torch.tensor(0.5), x, x.clone(), x.clone(), torch.tensor(3.0)),
            out / "fm_decoder.onnx", ["t", "x", "text_condition", "speech_condition", "guidance_scale"], ["v"],
            {name: {0: "N", 1: "T"} for name in ("x", "text_condition", "speech_condition", "v")})
    _export(Vocos(copy.deepcopy(backend.vocos).eval()), (torch.randn(1, 40, FEAT_DIM) * FEAT_SCALE,), out / "vocos.onnx",
            ["features"], ["spec_re", "spec_im"],
            {"features": {0: "N", 1: "T"}, "spec_re": {0: "N", 2: "T"}, "spec_im": {0: "N", 2: "T"}})
    shutil.copyfile(Path(backend.checkpoint) / "tokens.txt", out / "tokens.txt")
    (out / "luxtts-onnx.json").write_text(json.dumps({
        "format": 1,
        "sample_rate": SAMPLE_RATE, "n_fft": N_FFT, "hop_length": HOP, "n_mels": FEAT_DIM,
        "feat_scale": FEAT_SCALE, "num_steps": backend.num_steps, "guidance_scale": backend.guidance_scale,
        "t_shift": backend.t_shift, "speed": backend.speed_scale, "target_rms": backend._target_rms,
        "pad_id": int(model.pad_id), "language": "en-us", "max_frames": MAX_FRAMES, "model": cfg,
    }, indent=2) + "\n", encoding="utf-8")
    print(f"exported to {out} in {time.perf_counter() - t0:.1f} s: "
          + ", ".join(f"{f.name} {f.stat().st_size / 1e6:.1f} MB" for f in sorted(out.glob("*.onnx"))))


def quantize_int8(out: Path) -> None:
    from onnxruntime.quantization import QuantType, quantize_dynamic

    for name in GRAPHS:
        src, dst = out / f"{name}.onnx", out / f"{name}_int8.onnx"
        quantize_dynamic(str(src), str(dst), weight_type=QuantType.QInt8)
        print(f"int8: {dst.name} {dst.stat().st_size / 1e6:.1f} MB")


# ------------------------------------------------------------------------------- the ONNX path, in numpy


def time_steps(num_steps: int, t_shift: float) -> np.ndarray:
    ts = np.linspace(0.0, 1.0, num_steps + 1, dtype=np.float32)
    return (np.float32(t_shift) * ts / (np.float32(1.0) + np.float32(t_shift - 1.0) * ts)).astype(np.float32)


def istft(re: np.ndarray, im: np.ndarray) -> np.ndarray:
    """torch.istft(n_fft=1024, hop=256, hann window, center=True) for one (513, T) spectrum."""
    frames = re.shape[1]
    window = (0.5 - 0.5 * np.cos(2.0 * np.pi * np.arange(N_FFT) / N_FFT)).astype(np.float32)
    time_frames = np.fft.irfft(re.T + 1j * im.T, n=N_FFT, axis=1).astype(np.float32) * window
    total = N_FFT + HOP * (frames - 1)
    out = np.zeros(total, dtype=np.float32)
    env = np.zeros(total, dtype=np.float32)
    for i in range(frames):
        out[i * HOP:i * HOP + N_FFT] += time_frames[i]
        env[i * HOP:i * HOP + N_FFT] += window * window
    half = N_FFT // 2
    return out[half:total - half] / env[half:total - half]


class OnnxLux:
    def __init__(self, folder: Path, suffix: str = ""):
        import onnxruntime as ort

        self.te, self.fm, self.voc = (ort.InferenceSession(str(folder / f"{g}{suffix}.onnx")) for g in GRAPHS)

    def text_condition(self, tokens, prompt_tokens, prompt_len, speed) -> np.ndarray:
        return self.te.run(None, {"tokens": np.array([tokens], dtype=np.int64),
                                  "prompt_tokens": np.array([prompt_tokens], dtype=np.int64),
                                  "prompt_features_len": np.array(prompt_len, dtype=np.int64),
                                  "speed": np.array(speed, dtype=np.float32)})[0]

    def solve(self, text_condition, prompt_features, noise, num_steps, guidance, t_shift) -> np.ndarray:
        p = prompt_features.shape[1]
        speech = np.zeros_like(text_condition)
        speech[:, :p] = prompt_features
        x = noise
        ts = time_steps(num_steps, t_shift)
        for step in range(num_steps):
            t, t_next = ts[step], ts[step + 1]
            v = self.fm.run(None, {"t": np.array(t, dtype=np.float32), "x": x, "text_condition": text_condition,
                                   "speech_condition": speech,
                                   "guidance_scale": np.array(guidance, dtype=np.float32)})[0]
            x1 = x + (np.float32(1.0) - t) * v
            x0 = x - t * v
            x = (np.float32(1.0) - t_next) * x0 + t_next * x1 if step < num_steps - 1 else x1
        return x[:, p:]

    def vocode(self, features) -> np.ndarray:
        re, im = self.voc.run(None, {"features": features})
        return istft(re[0], im[0])


# --------------------------------------------------------------------------------------------------- verify


def max_err(a, b) -> float:
    a = np.asarray(a, dtype=np.float32)
    b = np.asarray(b, dtype=np.float32)
    if a.shape != b.shape:
        raise AssertionError(f"shapes differ: {a.shape} vs {b.shape}")
    return float(np.max(np.abs(a - b))) if a.size else 0.0


def finish_audio(wav: np.ndarray, prompt_rms: float, target_rms: float) -> np.ndarray:
    wav = np.clip(wav, -1.0, 1.0)
    if prompt_rms < target_rms:
        wav = wav * np.float32(prompt_rms / target_rms)
    return wav.astype(np.float32)


def verify(backend, onnx_dir: Path, text: str, seed: int = 1234, suffix: str = "",
           fixtures: Path | None = None) -> dict:
    """One line through PyTorch (the kit's path) and through ONNX with the same noise; the largest errors."""
    model, vocos = backend.model, backend.vocos
    tokens = backend._text_to_ids(text)
    prompt_tokens = backend.prompt_tokens[0]
    p = int(backend.prompt_features_lens[0])
    with torch.inference_mode():
        py_tc, _ = model.forward_text_inference_ratio_duration(
            tokens=[tokens], prompt_tokens=[prompt_tokens], prompt_features_lens=backend.prompt_features_lens,
            speed=backend.speed_scale)
        torch.manual_seed(seed)
        t_py = time.perf_counter()
        py_feat, _, _, _ = model.sample(tokens=[tokens], prompt_tokens=[prompt_tokens],
                                        prompt_features=backend.prompt_features,
                                        prompt_features_lens=backend.prompt_features_lens,
                                        speed=backend.speed_scale, t_shift=backend.t_shift, duration="predict",
                                        num_step=backend.num_steps, guidance_scale=backend.guidance_scale)
        py_wav_raw = vocos.decode(py_feat.permute(0, 2, 1) / FEAT_SCALE).squeeze(0)
        t_py = time.perf_counter() - t_py
        torch.manual_seed(seed)
        noise = torch.randn(1, py_tc.shape[1], FEAT_DIM).numpy()
    py_wav = finish_audio(py_wav_raw.numpy(), backend.prompt_rms, backend._target_rms)

    lux = OnnxLux(onnx_dir, suffix)
    t_ox = time.perf_counter()
    tc = lux.text_condition(tokens, prompt_tokens, p, backend.speed_scale)
    feat = lux.solve(tc, backend.prompt_features.numpy(), noise, backend.num_steps, backend.guidance_scale,
                     backend.t_shift)
    wav = finish_audio(lux.vocode(feat), backend.prompt_rms, backend._target_rms)
    t_ox = time.perf_counter() - t_ox
    # The inverse STFT on its own, against torch's, on the PyTorch spectrum.
    with torch.inference_mode():
        re, im = (a[0].numpy() for a in Vocos(vocos)(py_feat))
    istft_err = max_err(istft(re, im), py_wav_raw.numpy())

    result = {
        "text": text, "tokens": len(tokens), "frames": int(feat.shape[1]), "samples": int(wav.shape[0]),
        "text_condition_err": max_err(tc, py_tc.numpy()),
        "mel_err": max_err(feat, py_feat.numpy()),
        "audio_err": max_err(wav, py_wav),
        "istft_err": istft_err,
        "audio_rms": float(np.sqrt(np.mean(py_wav ** 2))) if py_wav.size else 0.0,
        "torch_s": round(t_py, 3), "onnx_s": round(t_ox, 3),
    }
    if fixtures is not None:
        write_fixtures(fixtures, backend, text, tokens, prompt_tokens, p, noise, py_tc.numpy(),
                       py_feat.numpy(), py_wav, re, im, py_wav_raw.numpy(), seed)
    return result


def write_fixtures(folder: Path, backend, text, tokens, prompt_tokens, p, noise, tc, feat, wav, re, im,
                   wav_raw, seed) -> None:
    """Inputs and PyTorch outputs of one line, as raw little-endian arrays plus fixture.json, for Rust."""
    folder.mkdir(parents=True, exist_ok=True)
    arrays = {
        "prompt_features": backend.prompt_features.numpy()[0], "noise": noise[0], "text_condition": tc[0],
        "features": feat[0], "audio": wav, "spec_re": re, "spec_im": im, "audio_raw": wav_raw,
    }
    from kafkatts.phonemize_stdio import phonemes as to_phonemes  # the rule the Rust engine's helper uses

    # The reference clip at 44.1 kHz, and the prompt features the backend makes from it (it resamples to 24 kHz):
    # the Rust engine's resampler is checked against torchaudio's on this.
    import soundfile as sf
    import torchaudio

    clip, rate = sf.read(str(backend.ref_audio), dtype="float32")
    clip_44k = torchaudio.functional.resample(torch.from_numpy(clip).unsqueeze(0), rate, 44100)[0].numpy()
    sf.write(str(folder / "ref_44k.wav"), clip_44k, 44100, subtype="FLOAT")
    clip_44k = sf.read(str(folder / "ref_44k.wav"), dtype="float32")[0]
    arrays["ref_44k_to_24k"] = torchaudio.functional.resample(torch.from_numpy(clip_44k).unsqueeze(0), 44100,
                                                              24000)[0].numpy()
    arrays["prompt_features_44k"] = load_backend(Path(backend.checkpoint), folder / "ref_44k.wav",
                                                 backend.ref_text).prompt_features.numpy()[0]
    # A streamed take (LuxStream, split at the first clause): the Rust engine's say_streaming must match it.
    from kafkatts.clauses import clause_splits, split_at
    from kafkatts.pacing import Cancelled

    head, rest = split_at(STREAM_LINE, clause_splits(STREAM_LINE)[0])
    saved = (backend.stream, backend.stream_always, backend.seed)
    backend.stream, backend.stream_always, backend.seed = True, True, seed
    try:
        pieces: list = []
        backend._say(STREAM_LINE, pieces.append, 1.0, 0.0, None, Cancelled)
    finally:
        backend.stream, backend.stream_always, backend.seed = saved
    arrays["stream_audio"] = np.concatenate(pieces)
    stream = {"text": STREAM_LINE, "pieces": [len(p) for p in pieces],
              "phonemes": {t: to_phonemes(backend.phonemizer, t) for t in (STREAM_LINE, head, rest)}}
    for name, arr in arrays.items():
        np.ascontiguousarray(arr, dtype="<f4").tofile(folder / f"{name}.f32")
    (folder / "fixture.json").write_text(json.dumps({
        "text": text, "phonemes": to_phonemes(backend.phonemizer, text), "tokens": tokens,
        "ref_text": backend.ref_text, "ref_phonemes": to_phonemes(backend.phonemizer, backend.ref_text),
        "prompt_tokens": prompt_tokens, "prompt_features_len": p, "prompt_rms": backend.prompt_rms, "seed": seed,
        "stream": stream,
    }, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")


# ------------------------------------------------------------------------------------------------------ main


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--checkpoint", type=Path, help="LuxTTS folder (config.json, tokens.txt, model.pt, vocoder/)")
    ap.add_argument("--download", action="store_true", help=f"fetch the checkpoint from {HF_REPO} first")
    ap.add_argument("--random-weights", choices=("full", "tiny"), help="random weights of the right shapes")
    ap.add_argument("--out", type=Path, required=True, help="where the .onnx files go")
    ap.add_argument("--ref-audio", type=Path, default=ROOT / "refs" / "kafka_ref_short.wav")
    ap.add_argument("--ref-text", type=Path, default=ROOT / "refs" / "kafka_ref_short.txt")
    ap.add_argument("--verify", action="store_true", help="compare one line against the PyTorch path")
    ap.add_argument("--text", default="Hello there, Trailblazer. Shall we take a little walk?")
    ap.add_argument("--fixtures", type=Path, help="write the verify line's inputs and outputs for Rust")
    ap.add_argument("--int8", action="store_true", help="also write dynamically quantized *_int8.onnx")
    args = ap.parse_args(argv)

    torch.set_num_threads(max(1, os.cpu_count() or 1))
    if args.random_weights:
        checkpoint = make_random_checkpoint(args.out / "random-checkpoint", args.random_weights)
    elif args.checkpoint:
        checkpoint = args.checkpoint
        if args.download:
            download(checkpoint)
    else:
        local = Path(os.environ.get("LOCALAPPDATA", "")) / "KafkaTTS" / "models" / "YatharthS--LuxTTS"
        if not local.is_dir():
            ap.error("give --checkpoint (with --download to fetch it) or --random-weights")
        checkpoint = local
    ref_text = args.ref_text.read_text(encoding="utf-8").strip() if args.ref_text.is_file() else ""
    backend = load_backend(checkpoint, args.ref_audio, ref_text)
    cfg = json.loads((Path(checkpoint) / "config.json").read_text(encoding="utf-8"))["model"]
    export(backend, args.out, cfg)
    if args.int8:
        quantize_int8(args.out)
    if args.verify or args.fixtures:
        res = verify(backend, args.out, args.text, fixtures=args.fixtures)
        print(json.dumps(res, indent=1))
        if args.int8:
            print("int8:", json.dumps(verify(backend, args.out, args.text, suffix="_int8"), indent=1))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
