"""Compare public decoder runs. This is a signal check, never a listening verdict."""

from __future__ import annotations

import argparse
import hashlib
import io
import math
import json
import re
import sys
from pathlib import Path

import numpy as np
import onnxruntime as ort
import soundfile as sf
import torch
import torchaudio

sys.path.insert(0, str(Path(__file__).resolve().parent))
import format3
from replay import DEFAULTS, VELVET, VARIANTS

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


def nearest(seconds):
    """Rank the original seconds, including exact deadline ties in both inclusive counts."""
    ordered = np.sort(seconds)
    return {"p50": float(ordered[(len(ordered) * 50 - 1) // 100]),
            "p95": float(ordered[(len(ordered) * 95 - 1) // 100]),
            "at_least_4_8": int((ordered >= 4.8).sum()),
            "equal_4_8": int((ordered == 4.8).sum())}


def uninterrupted(row, rate):
    """Derive the ideal start from recorded blocks, including every later sentence."""
    first, elapsed, duration, deficit = (row[k] for k in ("first_s", "elapsed_s", "audio_s", "playout_deficit_s"))
    if (any(type(x) not in (float, int) or not math.isfinite(x) for x in (first, elapsed, duration, deficit))
            or not 0 < first <= elapsed or duration <= 0 or deficit < 0):
        raise ValueError("Invalid decoder replay timing")
    arrivals = row["arrivals"]
    if not arrivals or tuple(arrivals[0]) != (first, 0):
        raise ValueError("Missing first arrival")
    previous, offset, start = first, -1, first
    for at, pos in arrivals:
        if (type(at) not in (float, int) or not previous <= at <= elapsed
                or type(pos) is not int or not offset < pos < round(duration * rate)):
            raise ValueError("Invalid arrival order, time or position")
        start = max(start, at - pos / rate)
        previous, offset = at, pos
    if not math.isclose(start - first, deficit, rel_tol=1e-12, abs_tol=1e-10):
        raise ValueError("Replay deficit disagrees with block arrivals")
    return start


def playback(rows, rate, *, warm=False):
    """Earliest possible starts with and without a stall, given the replayed arrivals."""
    if not rows:
        raise ValueError("No decoder takes")
    continuous = np.array([uninterrupted(row, rate) for row in rows])
    first = np.array([r["first_s"] for r in rows])
    gaps = [max(0.0, t - r["first_s"] - n / rate) for r in rows for t, n in r["arrivals"][1:2]]
    return {"first_within_4_8": int((first <= 4.8).sum()),
            "continuous_within_4_8": int((continuous <= 4.8).sum()),
            "continuous_start_median_s": float(np.median(continuous)),
            "continuous_start_p95_s": float(np.percentile(continuous, 95)),
            "warm_nearest_rank": {"n": len(first), "first_s": nearest(first),
                                  "continuous_start_s": nearest(continuous)} if warm else None,
            "first_gaps_s": gaps}


def vectors(folder, speaker, ref, rust):
    report = json.loads((folder / "timings.json").read_text(encoding="utf-8"))
    version, fixture = report.get("decoder_format", 2), report.get("fixture_sha256")
    if type(version) is not int or version not in (2, 3):
        raise ValueError("Unknown decoder report")
    # Historical format 2 reports predate both fields. Current reports always
    # bind the fixture, including those created from a format 2 export.
    if ("decoder_format" in report or "fixture_sha256" in report) and (
            "decoder_format" not in report or type(fixture) is not str or not re.fullmatch("[a-f0-9]{64}", fixture)
    ):
        raise ValueError("Invalid replay fixture receipt")
    if any(type(r["cycle"]) is not int or r["cycle"] < 0 or type(r["line"]) is not int
           or not 0 <= r["line"] < 6 for r in report["runs"]):
        raise ValueError("Invalid measured slot")
    affinity = report["cpu_affinity"]
    if (report["device"] != "CPU" or type(report["threads"]) is not int or not 1 <= report["threads"] <= 8
            or type(affinity) is not list or not affinity or any(type(k) is not int or k < 0 for k in affinity)
            or affinity != sorted(set(affinity)) or report["variant"] not in VARIANTS
            or not (report["settings"] == DEFAULTS or version == 3 and report["settings"] == VELVET)
            or type(report["seed"]) is not int or report["seed"] not in (1234, 1235, 1236)
            or not re.fullmatch("[a-f0-9]{64}", report["inputs_sha256"])
            or report["sample_rate"] != (32000 if report["variant"] == "pro" else 48000)):
        raise ValueError("Invalid decoder inputs")
    initial = [r for r in report["runs"] if r["cycle"] == 0]
    runs = {r["line"]: r for r in initial}
    if len(initial) != len(runs):
        raise ValueError("Ambiguous initial cycle")
    scores, joins, controls, pro_errors = [], [], [], []
    if not runs:
        raise ValueError("No measured takes")
    warmup = report.get("warmup")
    if warmup is not None and (not isinstance(warmup, dict) or type(warmup.get("line")) is not int
                               or warmup["line"] != initial[0]["line"]):
        raise ValueError("Invalid warm-up line")
    if warmup is not None:
        uninterrupted(warmup, report["sample_rate"])
    for slot, row in enumerate(report["runs"]):
        cycle, index = divmod(slot, len(initial))
        expected = initial[index]
        digest = row.get("fp32_sha256")
        if cycle:
            uninterrupted(row, report["sample_rate"])
        if (row["cycle"] != cycle or row["line"] != expected["line"] or type(digest) is not str
                or not re.fullmatch("[a-f0-9]{64}", digest) or digest != expected["fp32_sha256"]
                or row["audio_s"] != expected["audio_s"]):
            raise ValueError("Missing or inconsistent replay cycle or float samples")
    if len(report["runs"]) % len(initial):
        raise ValueError("Partial replay cycle")
    for i, row in sorted(runs.items()):
        saved = (folder / f"line{i}.wav").read_bytes()
        if hashlib.sha256(saved).hexdigest() != row["wav_sha256"]:
            raise ValueError("The saved take differs from its report")
        pcm, sr = sf.read(io.BytesIO(saved), dtype="float32")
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
    result = {"variant": report["variant"], "line_ids": sorted(runs), "speaker_cosines": scores,
              "pro_parity": pro_errors, "playback": playback(initial, report["sample_rate"], warm=warmup is not None),
              "median_cosine": float(np.median(scores)), "boundary_jump_ratios": joins,
              "control_p95": float(np.percentile(controls, 95))}
    inputs = (report["seed"], report["inputs_sha256"], version, fixture,
              report["settings"], tuple(runs), warmup is not None, report["threads"], tuple(affinity))
    return inputs, {i: row["fp32_sha256"] for i, row in runs.items()}, bool(pro_errors), result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("onnx", type=Path)
    parser.add_argument("fixtures", type=Path)
    parser.add_argument("takes", nargs="+", type=Path)
    parser.add_argument("--receipt", type=Path, help="required for the separate format 3 speaker graph")
    parser.add_argument("--exact", action="store_true", help="require identical float PCM fingerprints")
    parser.add_argument("--rust", type=Path, help="also check Pro's WAVs against sovits-say --out")
    args = parser.parse_args()
    torch.set_num_threads(2)
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 2
    version = json.loads((args.onnx / "sovits-onnx.json").read_bytes()).get("format")
    if type(version) is not int or version not in (2, 3) or (version == 3) != bool(args.receipt):
        raise ValueError("Expected a known export and a receipt only for format 3")
    fixture_path = args.fixtures / "ref.npz"
    fixture = fixture_path.read_bytes()
    if version == 3:
        # The approved voice folder is closed to extra graphs.
        format3.public(args.onnx)
        receipt = json.loads(args.receipt.read_bytes())
        graph = (args.fixtures / "sv.onnx").read_bytes()
        if (receipt["legacy_manifest"] != format3.LEGACY or receipt["reference_manifest"] != format3.REFERENCE
                or receipt["voice_sha256"] != format3.sha(args.onnx / "voice.json")
                or receipt["fixture_sha256"] != hashlib.sha256(fixture).hexdigest()
                or receipt["speaker_sha256"] != hashlib.sha256(graph).hexdigest()):
            raise ValueError("Changed speaker graph, reference or public voice")
    else:
        graph = str(args.onnx / "sv.onnx")
    speaker = ort.InferenceSession(graph, opts, providers=["CPUExecutionProvider"])
    with np.load(io.BytesIO(fixture), allow_pickle=False) as data:
        ref = data["sv_emb"].ravel().astype(np.float64)
    inputs, hashes, checked, results = zip(*(vectors(folder, speaker, ref, args.rust) for folder in args.takes))
    if args.rust is not None and not any(checked):
        raise ValueError("--rust requires a Pro replay")
    if (len(set(inputs)) != 1 or inputs[0][2] != version
            or inputs[0][3] is not None and inputs[0][3] != hashlib.sha256(fixture).hexdigest()):
        raise ValueError("Different inputs, format, reference, settings, measured lines, warm-up or CPU assignment")
    if fixture_path.read_bytes() != fixture:
        raise ValueError("Reference fixture changed during comparison")
    if args.exact and (len(hashes) < 2 or any(h != hashes[0] for h in hashes)):
        raise ValueError("Expected two or more runs with identical lines and float PCM fingerprints")
    # Serialize every arm before writing any result, even if a late score is non-finite.
    print("\n".join(json.dumps(result, allow_nan=False) for result in results))


if __name__ == "__main__":
    main()
