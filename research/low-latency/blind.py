"""Build a private, level-matched A/B pack from three paired warm runs.

Each parent contains two <mode>-0-0 directories made by measure.py. Compare
one change at a time. Give the listener only the listen/ directory. Do not
commit the pack, key, ratings or takes.
"""
from __future__ import annotations

import argparse
import csv
import json
from pathlib import Path
import random

import numpy as np
import soundfile as sf
from scipy.signal import resample_poly

from measure import SUITES, sha, text_sha
from prepare import outside_checkout


def match(a, b):
    """Match active RMS; back both gains down equally to keep peaks below -1 dBFS."""
    def level(x):
        if not len(x) or not np.isfinite(x).all():
            raise ValueError("invalid signal")
        frames = np.pad(x, (0, (-len(x)) % 480)).reshape(-1, 480)
        powers = np.mean(frames.astype(np.float64)**2, axis=1)
        active = powers[powers > 10**-4.5]
        if not len(active):
            raise ValueError("silent signal")
        return np.sqrt(active.mean())
    pair = (a / level(a), b / level(b))
    scale = min(10**(-23/20), 10**(-1/20) / max(np.max(np.abs(x)) for x in pair))
    return tuple(x*scale for x in pair)


def read(folder, i, report, replay):
    path = folder / f"line{i}.wav"
    if replay:
        warm, = [t for t in report["runs"] if t["cycle"] == 0 and t["line"] == i]
    else:
        warm, = [t for t in report["takes"] if t["round"] == 1 and t["line"] == i]
    if sha(path) != warm["wav_sha256"]:
        raise ValueError("take does not match report")
    x, rate = sf.read(path, dtype="float32")
    if x.ndim != 1 or rate != (report["sample_rate"] if replay else 24000):
        raise ValueError("expected mono speech at the reported rate")
    return resample_poly(x, 24000, rate) if rate != 24000 else x


def settings(reports, suite, replay):
    a, b = reports
    if replay:
        if (suite != "parity" or a["variant"] == b["variant"] or a["device"] != "CPU"
                or len(a["inputs_sha256"]) != 64
                or any(a[k] != b[k] for k in ("threads", "seed", "settings", "device", "inputs_sha256"))):
            raise ValueError("use paired decoder replays with identical inputs")
        for report in reports:
            if report["sample_rate"] != (32000 if report["variant"] == "pro" else 48000):
                raise ValueError("unexpected replay sample rate")
        return ("replay", a["variant"], b["variant"], b["threads"], b["settings"])
    if any(r.get("suite") != suite or r.get("lines_sha256") != text_sha(SUITES[suite]) for r in reports):
        raise ValueError("use the same measured lines for both arms")
    if (a["mode"] != "sentence" or a["int8"] or a["device"] != "CPU"
            or any(a[k] != b[k] for k in ("device", "threads", "seed", "ort"))):
        raise ValueError("use paired CPU takes with a full-precision sentence baseline")
    return (b["mode"], b["int8"], b["first_tokens"], b["threads"], b["ort"])


def build(dest, pairs, rng, suite="parity", replay=False):
    lines = SUITES[suite]
    data, seeds, comparison = [], set(), None
    filename = "timings.json" if replay else "report.json"
    for pair in pairs:
        folders = [outside_checkout(f) for f in pair]
        reports = [json.loads((p / filename).read_bytes()) for p in folders]
        current = settings(reports, suite, replay)
        if comparison is not None and current != comparison:
            raise ValueError("hold the candidate and its settings fixed across seeds")
        comparison = current
        seed = reports[0]["seed"]
        seeds.add(seed)
        for i in range(len(lines)):
            signals = [read(p, i, r, replay) for p, r in zip(folders, reports, strict=True)]
            data.append((i, seed, match(*signals)))
    # The sampler and waveform RNG initialize from only the low 32 bits.
    if len(pairs) != 3 or len({seed & 0xFFFFFFFF for seed in seeds}) != 3:
        raise ValueError("use three different 32-bit seeds")
    # Half the lines per seed have the baseline first. Shuffle trial order too.
    trials = []
    for seed in sorted(seeds):
        order = [0, 1] * (len(lines)//2)
        rng.shuffle(order)
        trials.extend((i, s, signals, order[i]) for i, s, signals in data if s == seed)
    rng.shuffle(trials)
    dest = outside_checkout(dest)
    dest.mkdir(mode=0o700, parents=True)
    listen = dest / "listen"
    listen.mkdir(mode=0o700)
    key = []
    with (listen / "ratings.csv").open("x", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["trial", "side", "words_heard", "naturalness_1_5", "reference_match_1_5",
                    "rhythm_1_5", "click_or_gap_time", "preference_A_B_tie", "notes"])
        for k, (i, seed, signals, flip) in enumerate(trials, 1):
            for side, signal in zip(("A", "B"), (signals[flip], signals[1-flip]), strict=True):
                sf.write(listen / f"{k:02}-{side}.wav", signal, 24000, subtype="PCM_16")
                w.writerow([k, side] + [""]*7)
            key.append(dict(trial=k, line=i, seed=seed, baseline="AB"[flip]))
    (dest / "key.json").write_text(json.dumps(dict(candidate=comparison, key=key, suite=suite), indent=2),
                                   encoding="utf-8")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("dest", type=Path)
    p.add_argument("--pair", nargs=2, required=True, action="append", type=Path)
    p.add_argument("--suite", choices=SUITES, default="parity")
    p.add_argument("--replay", action="store_true", help="use V5 decoder replay folders")
    args = p.parse_args()
    build(args.dest, args.pair, random.SystemRandom(), args.suite, args.replay)
