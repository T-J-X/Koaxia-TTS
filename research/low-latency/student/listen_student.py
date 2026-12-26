"""Create six private, level-matched A/B pairs from synthetic student experiments."""

import argparse
import csv
import json
import random
import secrets
import sys
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

from experiment import LINES, digest, fresh, outside_checkout

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
try:
    from blind import match
finally:
    sys.path.pop(0)


def read_takes(folder):
    folder = outside_checkout(folder)
    meta = json.loads((folder / "audio.json").read_bytes())
    if meta["lines_sha256"] != digest(LINES) or len(meta["wav_sha256"]) != 6:
        raise ValueError("Expected the same six benchmark lines")
    teacher = meta["model_sha256"] is None
    prefix, rate = ("teacher", 16000) if teacher else ("line", 24000)
    takes = []
    for i, expected in enumerate(meta["wav_sha256"], 1):
        path = (folder / f"{prefix}{i}.wav").resolve(strict=True)
        if path.parent != folder or digest(path) != expected:
            raise ValueError("Modified or misplaced take")
        info = sf.info(path)
        if (info.channels != 1 or info.samplerate != rate or info.subtype != "PCM_16"
                or not 0 < info.frames <= rate * 180):
            raise ValueError("Unexpected take format or length")
        samples, _ = sf.read(path, dtype="float32")
        takes.append(resample_poly(samples, 3, 2) if teacher else samples)
    return meta, takes


def build(control, candidate, dest, seed=None):
    left, a = read_takes(control)
    right, b = read_takes(candidate)
    if right["model_sha256"] is None:
        raise ValueError("The candidate must be a student take")
    if left["model_sha256"] is not None:
        changes = int(left["model_sha256"] != right["model_sha256"])
        changes += len(set(left["options"]) ^ set(right["options"]))
        if changes != 1:
            raise ValueError("Compare one model or rendering setting at a time")
    if all(np.array_equal(x, y) for x, y in zip(a, b, strict=True)):
        raise ValueError("Identical signals have no listening comparison")

    # Save the seed only with the answer key. A fresh invocation draws a
    # new order. The private key can reproduce that order for a rerun.
    seed = secrets.randbits(64) if seed is None else seed
    rng = random.Random(seed)
    sides = [0, 1] * 3
    rng.shuffle(sides)
    trials = [(i, side, match(a[i], b[i])) for i, side in enumerate(sides)]
    rng.shuffle(trials)
    folder = fresh(dest)
    listen = fresh(folder / "listen")
    key = []
    with (listen / "ratings.csv").open("x", newline="", encoding="utf-8") as handle:
        writer = csv.writer(handle)
        writer.writerow(["trial", "side", "words_heard", "naturalness_1_5", "rhythm_1_5",
                         "click_or_gap_time", "preference_A_B_tie", "notes"])
        for trial, (i, flip, signals) in enumerate(trials, 1):
            for offset, side in enumerate("AB"):
                sf.write(listen / f"{trial:02}-{side}.wav", signals[flip ^ offset], 24000, subtype="PCM_16")
                writer.writerow([trial, side] + [""] * 6)
            key.append(dict(trial=trial, line=i + 1, control="AB"[flip]))
    private = dict(seed=seed, control=left, candidate=right, trials=key)
    (folder / "key.json").write_text(json.dumps(private, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("control", type=Path, help="training output or one student take folder")
    parser.add_argument("candidate", type=Path, help="student take folder")
    parser.add_argument("dest", type=Path, help="new external private folder")
    parser.add_argument("--seed", type=int, help="replay the order from a private answer key")
    args = parser.parse_args()
    build(args.control, args.candidate, args.dest, args.seed)
