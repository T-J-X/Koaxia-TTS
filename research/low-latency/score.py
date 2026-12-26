"""Offline intelligibility and signal checks. Nothing is uploaded or saved by default.

Input folders have line0.wav through line5.wav in the order of the repo's six
sentences. Report totals before rounding. No prompts, VAD, fine tuning, or word
substitutions for names. Use the same frozen recognizer for every arm.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

LINES = Path(__file__).resolve().parents[2] / "app/sovits/tests/data/lines.txt"
ASR_REV = "d1d751a5f8271d482d14ca55d9e2deeebbae577f"
ASR_SHA = "62b2a45b05ee59acb4a5341b33ee35e041395d378d418a18acfe4c9e768ee37a"


def edits(ref, hyp):
    """Unit-cost Levenshtein distance on either words or characters."""
    row = list(range(len(hyp) + 1))
    for i, a in enumerate(ref, 1):
        nxt = [i]
        for j, b in enumerate(hyp, 1):
            nxt.append(min(nxt[-1] + 1, row[j] + 1, row[j-1] + (a != b)))
        row = nxt
    return row[-1]


def pitch_span(x):
    """10th to 90th percentile spread of voiced 40 ms windows in semitones (16 kHz)."""
    if x.size < 640:
        return None
    y = np.lib.stride_tricks.sliding_window_view(x, 640)[::160]
    y = y - y.mean(axis=1, keepdims=True)
    acf = np.fft.irfft(np.abs(np.fft.rfft(y, n=1280))**2, n=1280)
    lag = acf[:, 40:229].argmax(axis=1) + 40
    voiced = (acf[np.arange(len(lag)), lag] > acf[:, 0] * 0.5) & (acf[:, 0] > 640 * 1e-5)
    if voiced.sum() < 3:
        return None
    lo, hi = np.percentile(16000 / lag[voiced], [10, 90])
    return round(12 * math.log2(hi/lo), 3)


class Speaker:
    """Optional CosyVoice2 CAM++ proxy. The clip is never uploaded or logged."""

    def __init__(self, path):
        import onnxruntime as ort
        import torch
        with path.open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != (
                    "a6ac6a63997761ae2997373e2ee1c47040854b4b759ea41ec48e4e42df0f4d73"):
                raise ValueError("expected the pinned CAM++ graph")
        opts = ort.SessionOptions()
        opts.intra_op_num_threads = 1
        torch.set_num_threads(1)
        self.graph = ort.InferenceSession(str(path), opts, providers=["CPUExecutionProvider"])
        clip, sr = sf.read(LINES.parents[4] / "refs/kafka_ref_short.wav", dtype="float32")
        self.ref = self.embed(resample_poly(clip, 16000, sr))

    def embed(self, audio):
        import torch
        import torchaudio.compliance.kaldi as kaldi
        features = kaldi.fbank(torch.from_numpy(audio[None, :]), num_mel_bins=80,
                               dither=0, sample_frequency=16000)
        features -= features.mean(dim=0, keepdim=True)
        feed = {self.graph.get_inputs()[0].name: features.numpy()[None, :, :]}
        vec = self.graph.run(None, feed)[0].ravel()
        norm = np.linalg.norm(vec)
        if not np.isfinite(norm) or norm < 1e-8:
            raise ValueError("invalid speaker embedding")
        return vec / norm


def score(model, normalizer, line, path, *, transcript=False, speaker=None):
    x, rate = sf.read(path, dtype="float32")
    if x.ndim != 1 or rate < 8000 or x.size == 0 or not np.isfinite(x).all():
        raise ValueError("expected finite, nonempty mono speech")
    audio = resample_poly(x, 16000, rate)
    segments, _ = model.transcribe(audio, language="en", beam_size=5, temperature=0,
                                   condition_on_previous_text=False, vad_filter=False)
    ref, hyp = normalizer(line).strip(), normalizer(" ".join(s.text for s in segments)).strip()
    a, b = ref.replace(" ", ""), hyp.replace(" ", "")
    out = dict(words=len(ref.split()), word_errors=edits(ref.split(), hyp.split()),
               chars=len(a), char_errors=edits(a, b), seconds=len(x)/rate,
               pitch_span_st=pitch_span(audio), peak=float(np.max(np.abs(x))),
               near_clip=int(np.count_nonzero(np.abs(x) >= 0.999)),
               rms_db=round(float(20*np.log10(max(np.mean(x**2)**0.5, 1e-8))), 3))
    if speaker is not None:
        out["ref_cosine"] = float(speaker.embed(audio) @ speaker.ref)
    if transcript:
        out.update(reference=ref, hypothesis=hyp)
    return out


def summary(rows):
    if not rows:
        raise ValueError("no lines")
    counts = {key: sum(x[key] for x in rows) for key in
              ("words", "word_errors", "chars", "char_errors", "near_clip")}
    return dict(**counts, wer=counts["word_errors"]/counts["words"],
                cer=counts["char_errors"]/counts["chars"], lines=rows)


def load(folder, threads):
    from faster_whisper import WhisperModel
    from transformers.models.whisper.english_normalizer import EnglishTextNormalizer

    with (folder / "model.bin").open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != ASR_SHA:
            raise ValueError("expected the pinned small.en recognizer")
    return (WhisperModel(str(folder), device="cpu", compute_type="int8",
                         cpu_threads=threads, local_files_only=True),
            EnglishTextNormalizer({}))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("model", type=Path)
    p.add_argument("takes", nargs="+", type=Path)
    p.add_argument("--speaker", type=Path, help="optional pinned CAM++ graph")
    p.add_argument("--threads", type=int, default=2)
    p.add_argument("--pattern", default="line{}.wav", help="one numeric placeholder for the line")
    p.add_argument("--start", type=int, default=0)
    p.add_argument("--transcript", action="store_true", help="print normalized text for offline inspection")
    a = p.parse_args()
    model, normalizer = load(a.model, a.threads)
    speaker = Speaker(a.speaker) if a.speaker is not None else None
    lines = LINES.read_text(encoding="utf-8").splitlines()
    for takes in a.takes:
        rows = [score(model, normalizer, line, takes / a.pattern.format(i+a.start), transcript=a.transcript, speaker=speaker)
                for i, line in enumerate(lines)]
        print(json.dumps(summary(rows), allow_nan=False), flush=True)


if __name__ == "__main__":
    main()
