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
import statistics
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

LINES = Path(__file__).resolve().parents[2] / "app/sovits/tests/data/lines.txt"
SUITES = {"parity": LINES, **{name: Path(__file__).with_name(f"{name}.txt") for name in ("challenge", "prosody")}}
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


def pitch_track(x):
    """Crude pitch in voiced 40 ms windows at 16 kHz. No reference transcript."""
    if x.size < 640:
        return np.empty(0)
    y = np.lib.stride_tricks.sliding_window_view(x, 640)[::160]
    y = y - y.mean(axis=1, keepdims=True)
    acf = np.fft.irfft(np.abs(np.fft.rfft(y, n=1280))**2, n=1280)
    lag = acf[:, 40:229].argmax(axis=1) + 40
    voiced = (acf[np.arange(len(lag)), lag] > acf[:, 0] * 0.5) & (acf[:, 0] > 640 * 1e-5)
    return 16000 / lag[voiced]


def pitch_span(x):
    """10th to 90th percentile spread of voiced windows in semitones."""
    track = pitch_track(x)
    if len(track) < 3:
        return None
    lo, hi = np.percentile(track, [10, 90])
    return round(12 * math.log2(hi/lo), 3)


def end_movement(x):
    """Compare the last fifth with the middle fifth of the voiced windows."""
    track = pitch_track(x)
    n = len(track) // 5
    if n < 3:
        return None
    return round(12 * math.log2(np.median(track[-n:])/np.median(track[2*n:3*n])), 3)


def contrasts(lines, rows):
    """Subtract the statement from the marked reading of the same words."""
    if len(lines) % 2 or len(lines) != len(rows):
        raise ValueError("incomplete prosody pairs")
    out = []
    for i in range(0, len(lines), 2):
        plain, marked = lines[i:i+2]
        if plain[-1] != "." or marked[-1] not in "?!" or plain[:-1] != marked[:-1]:
            raise ValueError("mismatched prosody pair")
        a, b = rows[i:i+2]
        delta = {field: None if a[field] is None or b[field] is None else round(b[field]-a[field], 4)
                 for field in ("seconds", "pitch_span_st", "end_movement_st", "rms_db")}
        out.append(dict(line=i, punctuation=marked[-1], delta=delta))
    return out


def joins(audio, lengths):
    """Screen 24 kHz piece boundaries for transient outliers.

    Compare the strongest adjacent-sample change within half a millisecond
    of each cut with the 99th percentile in the neighboring 20 ms on each
    side. Exclude the center from the denominator and bound it below by
    -60 dBFS. Return raw ratios. No claim about audible clicks follows.
    """
    if not lengths or sum(lengths) != len(audio) or min(lengths) <= 0:
        raise ValueError("unexpected window lengths")
    delta = np.abs(np.diff(audio, prepend=audio[0]))
    ratios = []
    for i in np.cumsum(lengths)[:-1]:
        left, right = max(0, i-12), min(len(delta), i+13)
        surrounding = np.concatenate([delta[max(0, i-480):left], delta[right:i+481]])
        if not len(surrounding):
            raise ValueError("no adjacent audio")
        base = max(float(np.percentile(surrounding, 99)), 0.001)
        ratios.append(round(float(delta[left:right].max())/base, 4))
    return ratios


def check_joins(folder, rows):
    report = json.loads((folder / "report.json").read_bytes())
    for i, row in enumerate(rows):
        take, = [t for t in report["takes"] if t["round"] == 1 and t["line"] == i]
        path = folder / f"line{i}.wav"
        with path.open("rb") as f:
            if hashlib.file_digest(f, "sha256").hexdigest() != take["wav_sha256"]:
                raise ValueError("WAV does not match measured take")
        audio, rate = sf.read(path, dtype="float32")
        if rate != 24000:
            raise ValueError("expected 24 kHz delivery")
        row["join_ratios"] = joins(audio, take["chunks"])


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
    def recognize(audio):
        segments, _ = model.transcribe(audio, language="en", beam_size=5, temperature=0,
                                       condition_on_previous_text=False, vad_filter=False)
        return " ".join(s.text for s in segments)

    return measure(recognize, normalizer, line, path, transcript=transcript, speaker=speaker)


def errors(normalize, line, raw, transcript=False):
    ref, hyp = normalize(line).strip(), normalize(raw).strip()
    a, b = ref.replace(" ", ""), hyp.replace(" ", "")
    out = dict(words=len(ref.split()), word_errors=edits(ref.split(), hyp.split()),
               chars=len(a), char_errors=edits(a, b))
    if transcript:
        out.update(reference=ref, hypothesis=hyp)
    return out


def measure(recognize, normalizer, line, path, *, transcript=False, speaker=None, min_samples=1):
    """Give each recognizer and the signal checks the same 16 kHz input."""
    x, rate = sf.read(path, dtype="float32")
    if x.ndim != 1 or rate < 8000 or x.size == 0 or not np.isfinite(x).all():
        raise ValueError("expected finite, nonempty mono speech")
    audio = resample_poly(x, 16000, rate)
    if len(audio) < min_samples:
        raise ValueError("audio is shorter than the recognizer's minimum input")
    out = errors(normalizer, line, recognize(audio), transcript)
    out.update(seconds=len(x)/rate,
               pitch_span_st=pitch_span(audio), end_movement_st=end_movement(audio), peak=float(np.max(np.abs(x))),
               near_clip=int(np.count_nonzero(np.abs(x) >= 0.999)),
               rms_db=round(float(20*np.log10(max(np.mean(x**2)**0.5, 1e-8))), 3))
    if speaker is not None:
        out["ref_cosine"] = float(speaker.embed(audio) @ speaker.ref)
    return out


def summary(rows):
    if not rows:
        raise ValueError("no lines")
    counts = {key: sum(x[key] for x in rows) for key in
              ("words", "word_errors", "chars", "char_errors", "near_clip")}
    measures = {}
    for key in ("pitch_span_st", "ref_cosine", "rms_db"):
        values = [r[key] for r in rows if r.get(key) is not None]
        if values:
            measures[f"median_{key}"] = statistics.median(values)
    ratios = [x for row in rows for x in row.get("join_ratios", [])]
    if ratios:
        measures.update(joins=len(ratios), max_join_ratio=max(ratios))
    return dict(**counts, **measures, wer=counts["word_errors"]/counts["words"],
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


def checked_paths(folder, suite, pattern, start):
    """Match saved waveforms to one complete pass of the requested text."""
    script = SUITES[suite]
    lines = script.read_text(encoding="utf-8").splitlines()
    paths = [folder / pattern.format(i+start) for i in range(len(lines))]
    if len(set(paths)) != len(lines):
        raise ValueError("expected distinct takes")
    report = folder / "report.json"
    expected = None
    if report.is_file():
        meta = json.loads(report.read_bytes())
        lines_sha = hashlib.sha256("\n".join(lines).encode("utf-8")).hexdigest()
        if meta.get("complete") is False:
            raise ValueError("incomplete model run")
        if meta.get("lines_sha256") != lines_sha or meta.get("suite") != suite:
            raise ValueError("text and takes do not match")
        expected = meta.get("wav_sha256")
        if expected is None:
            r = 0 if pattern == "cold-line{}.wav" else 1
            expected = [t["wav_sha256"] for t in meta["takes"] if t["round"] == r]
            if [t["line"] for t in meta["takes"] if t["round"] == r] != list(range(len(lines))):
                raise ValueError("incomplete or out-of-order measured pass")
    elif suite != "parity":
        raise ValueError("extra suites require measured takes")
    elif (folder / "timings.json").is_file():
        data = json.loads((folder / "timings.json").read_bytes())
        rows = [r for r in data["runs"] if r["cycle"] == 0]
        if [t["line"] for t in rows] != list(range(len(lines))):
            raise ValueError("incomplete or out-of-order replay")
        expected = [r["wav_sha256"] for r in rows]
    elif (folder / "audio.json").is_file():
        data = json.loads((folder / "audio.json").read_bytes())
        if data["lines_sha256"] != hashlib.sha256(script.read_bytes()).hexdigest():
            raise ValueError("student text and takes do not match")
        expected = data["wav_sha256"]
    if expected is not None:
        if len(expected) != len(paths):
            raise ValueError("missing take hashes")
        for path, digest in zip(paths, expected, strict=True):
            with path.open("rb") as f:
                if hashlib.file_digest(f, "sha256").hexdigest() != digest:
                    raise ValueError("take does not match the renderer report")
    return paths


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("model", type=Path)
    p.add_argument("takes", nargs="+", type=Path)
    p.add_argument("--joins", action="store_true", help="also screen measured Rust window boundaries")
    p.add_argument("--speaker", type=Path, help="optional pinned CAM++ graph")
    p.add_argument("--threads", type=int, default=2)
    p.add_argument("--suite", choices=SUITES, default="parity")
    p.add_argument("--pattern", default="line{}.wav", help="one numeric placeholder for the line")
    p.add_argument("--start", type=int, default=0)
    p.add_argument("--transcript", action="store_true", help="print normalized text for offline inspection")
    a = p.parse_args()
    if a.joins and (a.pattern != "line{}.wav" or a.start != 0):
        p.error("--joins expects the Rust measurement layout")
    model, normalizer = load(a.model, a.threads)
    speaker = Speaker(a.speaker) if a.speaker is not None else None
    lines = SUITES[a.suite].read_text(encoding="utf-8").splitlines()
    for takes in a.takes:
        paths = checked_paths(takes, a.suite, a.pattern, a.start)
        rows = [score(model, normalizer, line, path, transcript=a.transcript, speaker=speaker)
                for line, path in zip(lines, paths, strict=True)]
        if a.joins:
            check_joins(takes, rows)
        result = summary(rows)
        if a.suite == "prosody":
            result["contrasts"] = contrasts(lines, rows)
        print(json.dumps(result, allow_nan=False), flush=True)


if __name__ == "__main__":
    main()
