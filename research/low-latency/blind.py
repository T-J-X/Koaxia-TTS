"""Build a private, level-matched A/B pack from three paired warm runs.

Use measure.py's <mode>-0-0 directories for regular and layout comparisons.
Layout pairs come from separate parents with their own setup.json files.
Give the listener only the listen/ directory. Do not commit the pack, key,
ratings or takes.
"""
from __future__ import annotations

import argparse
import csv
import json
from pathlib import Path
import random
import re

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


def read(folder, i, report, replay, layout=False):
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
    if layout and len(x) != warm["samples"]:
        raise ValueError("saved waveform length differs from the measured sample count")
    return resample_poly(x, 24000, rate) if rate != 24000 else x


def is_digest(value):
    return isinstance(value, str) and value != "0"*64 and re.fullmatch("[0-9a-f]{64}", value) is not None


def layout_take(take):
    """Check both waveform joins and the smaller transport packet boundaries."""
    packets = [size for _, size in take["arrivals"]]
    chunks = take["chunks"]
    samples, codes = take["samples"], take["initial"]["codes"]
    if (not is_digest(take["tokens_sha256"]) or not is_digest(take["wav_sha256"])
            or any(type(n) is not int or n <= 0 for n in (samples, codes, take["tokens"], take["sentences"]))
            or codes > take["tokens"] or any(type(n) is not int or n < 1 for n in (*chunks, *packets))
            or any(n > 12000 for n in packets) or sum(chunks) != samples or sum(packets) != samples):
        raise ValueError("invalid layout take")
    return take["tokens_sha256"], take["tokens"], take["sentences"], codes, samples, chunks, packets


def layout_arm(folder, report, suite):
    """Tie the report to its parent measurement, retaining only settings fixed across seeds."""
    setup = json.loads((folder.parent / "setup.json").read_bytes())
    mode, threads, first = report["mode"], report["threads"], report["first_tokens"]
    seed, runtime = report["seed"], report["ort"]
    quant = "int8" if report["int8"] else "fp32"
    fields = dict(threads=threads, first=first, quant=quant, seed=seed,
                  lines=len(SUITES[suite]), suite=suite, lines_sha256=report["lines_sha256"])
    if (mode not in ("staged", "pipeline") or report["device"] != "CPU" or type(report["int8"]) is not bool
            or type(seed) is not int or not 0 <= seed < 2**64 or type(threads) is not int or not 2 <= threads <= 4
            or type(first) is not int or not 8 <= first <= 48 or not isinstance(runtime, str) or not runtime
            or setup["cold"] is not False or mode not in setup["modes"] or not setup["affinity"]
            or any(setup[k] != v for k, v in fields.items())):
        raise ValueError("use matched warm staged or pipeline CPU runs and their original setup")
    rounds = setup["rounds"]
    if type(rounds) is not int or not 1 <= rounds <= 100:
        raise ValueError("expected warm layout runs")
    expected = [(r, i) for r in range(rounds+1) for i in range(fields["lines"])]
    if [(t["round"], t["line"]) for t in report["takes"]] != expected:
        raise ValueError("incomplete or out-of-order layout takes")
    hashes = dict(setup["hashes"])
    wave = hashes.pop("wave")
    semantic = "t2s_int8.onnx" if report["int8"] else "t2s.onnx"
    required = {semantic, "vits.onnx", "voice.json", "sovits-onnx.json", "speaker", "language", "acoustic", "binary"}
    if (not required.issubset(hashes) or not all(map(is_digest, hashes.values()))
            or not is_digest(wave) or wave in hashes.values()):
        raise ValueError("expected complete layout input hashes and a waveform graph digest")
    return (mode, quant, first, threads, runtime, setup["affinity"], hashes), wave


def layout_settings(folders, reports, suite):
    a, b = reports
    try:
        (left, wave_a), (right, wave_b) = (layout_arm(f, r, suite) for f, r in zip(folders, reports, strict=True))
        if left != right or wave_a == wave_b or a["seed"] != b["seed"]:
            raise ValueError("only the waveform graph may differ between layout arms")
        for x, y in zip(a["takes"], b["takes"], strict=True):
            if layout_take(x) != layout_take(y):
                raise ValueError("layout token, sample count or boundary mismatch")
    except (KeyError, TypeError, FileNotFoundError) as exc:
        raise ValueError("missing or malformed layout measurement") from exc
    # Keep the ordered graph identities in the private key. Round count can
    # vary by seed because only the first warm pass has saved listening WAVs.
    return ("layout", *left, wave_a, wave_b)


def settings(reports, suite, replay, layout_folders=None):
    a, b = reports
    if replay and layout_folders is not None:
        raise ValueError("choose either replay or layout")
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
    if layout_folders is not None:
        return layout_settings(layout_folders, reports, suite)
    if (a["mode"] != "sentence" or a["int8"] or a["device"] != "CPU"
            or any(a[k] != b[k] for k in ("device", "threads", "seed", "ort"))):
        raise ValueError("use paired CPU takes with a full-precision sentence baseline")
    return (b["mode"], b["int8"], b["first_tokens"], b["threads"], b["ort"])


def build(dest, pairs, rng, suite="parity", replay=False, layout=False):
    if replay and layout:
        raise ValueError("choose either replay or layout")
    lines = SUITES[suite]
    data, seeds, comparison = [], set(), None
    filename = "timings.json" if replay else "report.json"
    for pair in pairs:
        folders = [outside_checkout(f) for f in pair]
        reports = [json.loads((p / filename).read_bytes()) for p in folders]
        current = settings(reports, suite, replay, folders if layout else None)
        if comparison is not None and current != comparison:
            raise ValueError("hold the candidate and its settings fixed across seeds")
        comparison = current
        seed = reports[0]["seed"]
        seeds.add(seed)
        for i in range(len(lines)):
            signals = [read(p, i, r, replay, layout) for p, r in zip(folders, reports, strict=True)]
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
    answer = dest / "key.json"
    answer.touch(mode=0o600, exist_ok=False)
    answer.write_text(json.dumps(dict(candidate=comparison, key=key, suite=suite), indent=2), encoding="utf-8")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("dest", type=Path)
    p.add_argument("--pair", nargs=2, required=True, action="append", type=Path)
    p.add_argument("--suite", choices=SUITES, default="parity")
    variant = p.add_mutually_exclusive_group()
    variant.add_argument("--replay", action="store_true", help="use V5 decoder replay folders")
    variant.add_argument("--layout", action="store_true", help="compare only the waveform graph at fixed windows")
    args = p.parse_args()
    build(args.dest, args.pair, random.SystemRandom(), args.suite, args.replay, args.layout)
