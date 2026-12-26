"""Compare public decoder runs. This is a signal check, never a listening verdict."""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

import numpy as np
import onnxruntime as ort
import soundfile as sf
import torch
import torchaudio

sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "tools"))
import compare_wavs


def check_pro(pcm, sr, reference):
    other, rate = sf.read(reference, dtype="float32")
    if sr != rate or pcm.shape != other.shape:
        raise ValueError("Unexpected Rust baseline shape")
    error = float(np.max(np.abs(pcm - other)))
    if not error <= 0.005:
        raise ValueError(f"Pro replay exceeds the Rust parity tolerance ({error})")

    def resample(x):
        return torchaudio.functional.resample(torch.from_numpy(x), sr, compare_wavs.SR).numpy()

    result = compare_wavs.compare(resample(other), resample(pcm))
    return {"max_abs_native": error, "at_24k": result}


def playback(rows, rate):
    """Earliest possible starts with and without a stall, given the replayed arrivals."""
    first = np.array([r["first_s"] for r in rows])
    continuous = first + np.array([r["playout_deficit_s"] for r in rows])
    gaps = [max(0.0, t - r["first_s"] - n / rate) for r in rows for t, n in r["arrivals"][1:2]]
    return {"first_within_4_8": int((first <= 4.8).sum()),
            "continuous_within_4_8": int((continuous <= 4.8).sum()),
            "continuous_start_median_s": float(np.median(continuous)),
            "continuous_start_p95_s": float(np.percentile(continuous, 95)),
            "first_gaps_s": gaps}


def vectors(folder, speaker, ref, rust):
    report = json.loads((folder / "timings.json").read_text(encoding="utf-8"))
    runs = {r["line"]: r for r in report["runs"] if r["cycle"] == 0}
    scores, joins, controls, pro_errors = [], [], [], []
    if not runs:
        raise ValueError("No measured takes")
    for i, row in sorted(runs.items()):
        path = folder / f"line{i}.wav"
        if hashlib.sha256(path.read_bytes()).hexdigest() != row["wav_sha256"]:
            raise ValueError("The saved take differs from its report")
        pcm, sr = sf.read(path, dtype="float32")
        if sr != report["sample_rate"] or pcm.ndim != 1 or len(pcm) != round(row["audio_s"] * sr):
            raise ValueError("Unexpected audio shape")
        if rust is not None and report["variant"] == "pro":
            pro_errors.append(check_pro(pcm, sr, rust / f"line{i}.wav"))
        wav = torchaudio.functional.resample(torch.from_numpy(pcm)[None], sr, 16000)
        fbank = torchaudio.compliance.kaldi.fbank(wav, num_mel_bins=80, sample_frequency=16000, dither=0)
        emb, = speaker.run(None, {"fbank": fbank[None].numpy()})
        vector = emb.ravel().astype(np.float64)
        scores.append(float(ref @ vector / (np.linalg.norm(ref) * np.linalg.norm(vector))))
        delta = np.abs(np.diff(pcm))
        radius = round(0.01 * sr)
        boundaries = [pos + offset for pos in row["joins"] for offset in (0, round(0.04 * sr))]

        def ratio(sample):
            local = np.median(delta[sample - radius:sample + radius])
            return float(delta[sample - 1] / max(local, 1 / 32768))

        joins.extend(ratio(pos) for pos in boundaries)
        controls.extend(ratio(pos) for pos in np.linspace(radius, len(pcm) - radius, 100, dtype=int)
                        if all(abs(pos - edge) > radius for edge in boundaries))
    print(json.dumps({"variant": report["variant"], "line_ids": sorted(runs), "speaker_cosines": scores,
                      "pro_parity": pro_errors, "playback": playback(list(runs.values()), report["sample_rate"]),
                      "median_cosine": float(np.median(scores)), "boundary_jump_ratios": joins,
                      "control_p95": float(np.percentile(controls, 95))}, allow_nan=False))
    inputs = report["seed"], report["inputs_sha256"]
    return inputs, {i: row["fp32_sha256"] for i, row in runs.items()}, bool(pro_errors)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("onnx", type=Path)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("takes", nargs="+", type=Path)
    parser.add_argument("--exact", action="store_true", help="require identical float PCM fingerprints")
    parser.add_argument("--rust", type=Path, help="also check Pro's WAVs against sovits-say --out")
    args = parser.parse_args()
    torch.set_num_threads(2)
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 2
    speaker = ort.InferenceSession(str(args.onnx / "sv.onnx"), opts, providers=["CPUExecutionProvider"])
    with np.load(args.fixtures / "ref.npz", allow_pickle=False) as data:
        ref = data["sv_emb"].ravel().astype(np.float64)
    inputs, hashes, checked = zip(*(vectors(folder, speaker, ref, args.rust) for folder in args.takes))
    if args.rust is not None and not any(checked):
        raise ValueError("--rust requires a Pro replay")
    if len(set(inputs)) != 1:
        raise ValueError("Input tokens or seeds differ")
    if args.exact and (len(hashes) < 2 or any(h != hashes[0] for h in hashes)):
        raise ValueError("Expected two or more runs with identical lines and float PCM fingerprints")


if __name__ == "__main__":
    main()
