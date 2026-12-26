"""Compare paired sovits-say takes on the CPU and prepare a blind listening set.

    python tools/sovits_compare.py --pair BASELINE CANDIDATE [--pair ...] --out NEW_FOLDER

Each directory holds line0.wav, line1.wav, ... and report.json (or DIR.json beside DIR).
Use one pair of runs per seed. Keep everything in local scratch. See docs/SOVITS_COMPARE.md.
"""

from __future__ import annotations

import argparse
import csv
import json
import math
import random
import re
import secrets
import sys
import tempfile
import wave
from pathlib import Path

import numpy as np
from scipy.signal import resample_poly

if __package__:
    from . import compare_wavs
else:
    import compare_wavs

SR = compare_wavs.SR  # the game's rate, 24 kHz
FLAGS = ("device", "runtime_version", "threads", "fixed_cache", "int8", "fp16", "settings", "padded_decoder", "chunks")


class InvalidPair(Exception):
    """Only our own messages may reach the console. Paths and the reports themselves are private."""


def require(condition, message):
    if not condition:
        raise InvalidPair(message)


def words(text):
    return re.findall(r"[a-z0-9]+(?:'[a-z0-9]+)*", text.casefold().replace("’", "'"))


def word_errors(reference, heard):
    """Unit cost per insertion, deletion or substitution. Count within a line before pooling."""
    previous = list(range(len(heard) + 1))
    for i, ref in enumerate(reference, 1):
        row = [i]
        for j, got in enumerate(heard, 1):
            row.append(min(previous[j] + 1, row[-1] + 1, previous[j - 1] + (ref != got)))
        previous = row
    return previous[-1]


def read_run(folder, transcripts):
    reports = [p for p in (folder / "report.json", folder.with_name(folder.name + ".json")) if p.is_file()]
    require(len(reports) == 1, "expected exactly one report for the take directory")
    run = json.loads(reports[0].read_text(encoding="utf-8-sig"))
    require(not any(run.get(k) for k in ("error", "unfinished", "out_of_time")), "failed or incomplete run")
    require(type(run["seed"]) is int and run["seed"] >= 0, "record a fixed synthesis seed")
    lines = run["lines"]
    require(isinstance(lines, list) and lines, "no lines in report")
    require({p.name for p in folder.glob("line*.wav")} == {f"line{i}.wav" for i in range(len(lines))},
            "missing or extra take, use fresh input directories")
    for line in lines:
        require(isinstance(line["text"], str) and line["text"].strip(), "missing prompt")
        fragments = line["fragments"]
        require(isinstance(fragments, list) and fragments, "no fragments in report")
        for f in fragments:
            for key in ("ids", "tokens"):
                seq = f[key]
                require(isinstance(seq, list) and seq and all(type(x) is int for x in seq), "invalid phonemes or tokens")
    if transcripts:
        heard = (folder / "transcripts.txt").read_text(encoding="utf-8-sig").splitlines()
        require(len(heard) == len(lines), "expected one transcription per take")
        for line, text in zip(lines, heard):
            line["heard"] = words(text)
    return run


def paired_runs(pairs, transcripts):
    require(pairs, "supply at least one pair of runs")
    trials, seeds = [], set()
    prompts = flags = None
    for base, candidate in pairs:
        runs = [read_run(d, transcripts) for d in (base, candidate)]
        seed = runs[0]["seed"]
        require(seed == runs[1]["seed"], "synthesis seeds differ within a pair")
        require(seed not in seeds, "use one pair per synthesis seed")
        seeds.add(seed)
        for run in runs:
            texts = [line["text"] for line in run["lines"]]
            require(prompts is None or prompts == texts, "prompt count, order or text differs")
            prompts = texts
        current = {k: [run.get(k) for run in runs] for k in FLAGS}
        require(flags is None or flags == current, "settings changed between seeds")
        flags = current
        for i, (a, b) in enumerate(zip(runs[0]["lines"], runs[1]["lines"])):
            trials.append((seed, i, base, candidate, a, b))
    return trials, [k for k, (a, b) in flags.items() if a != b]


def read_take(folder, index, line):
    with wave.open(str(folder / f"line{index}.wav"), "rb") as f:
        rate, n = f.getframerate(), f.getnframes()
        require(f.getnchannels() == 1 and f.getsampwidth() == 2 and rate in (24000, 32000, 48000),
                "expected mono PCM16 at 24, 32 or 48 kHz")
        require(n >= rate // 25, "take is shorter than 40 ms")
        require(abs(n - rate * line["levels"]["seconds"]) <= 0.5, "take duration disagrees with report")
        pcm = np.frombuffer(f.readframes(n), dtype="<i2")
        require(len(pcm) == n, "truncated take")
        require(pcm.min() != pcm.max(), "silent or constant take")
    return rate, pcm.astype(np.float64) / 32768


def db(value):
    return round(20 * math.log10(max(value, 1e-9)), 4)


def pitch(wav):
    """Strongest local autocorrelation peak from 70 to 400 Hz in 40 ms, every 10 ms."""
    size = SR // 25
    frames = np.lib.stride_tricks.sliding_window_view(wav, size)[::SR // 100]
    frames = frames - frames.mean(axis=1, keepdims=True)
    spec = np.fft.rfft(frames, n=size * 2)
    ac = np.fft.irfft(np.abs(spec) ** 2)
    low, high = SR // 400, SR // 70
    mid = ac[:, low:high + 1]
    peaks = (mid > ac[:, low - 1:high]) & (mid >= ac[:, low + 1:high + 2])
    lag = np.argmax(np.where(peaks, mid, -np.inf), axis=1) + low
    voiced = (ac[:, 0] > size * 10 ** -4.5) & peaks.any(axis=1) & (ac[np.arange(len(ac)), lag] > ac[:, 0] / 2)
    hz = SR / lag[voiced]
    if not len(hz):
        return {"voiced_frames": 0, "median_hz": None, "spread_st": None}
    q10, median, q90 = np.percentile(hz, [10, 50, 90])
    return {"voiced_frames": len(hz), "median_hz": round(float(median), 2),
            "spread_st": round(12 * math.log2(q90 / q10), 3)}


def jumps(wav, rate, joins):
    """Compare sample steps at the reported joins with steps away from the joins."""
    if not joins:
        return None
    edges = [round(s * rate) for s in joins]
    require(edges == sorted(set(edges)) and 0 < edges[0] and edges[-1] < len(wav), "invalid chunk boundaries")
    diff = np.abs(np.diff(wav))
    radius = rate // 100

    def ratio(at):
        i = at - 1  # diff[i] is the step from sample at-1 to at
        local = diff[max(0, i - radius):i + radius + 1]
        return round(float(diff[i] / max(np.median(local), 1 / 32768)), 3)

    controls = [ratio(i) for i in np.linspace(1, len(diff), 100, dtype=int)
                if all(abs(i - edge) > radius for edge in edges)]
    return {"at_s": joins, "ratios": [ratio(i) for i in edges],
            "control_p95": round(float(np.percentile(controls, 95)), 3) if controls else None}


def describe(rate, pcm, line):
    # Distances and pitch use the same band for every system. Count saturation and joins before filtering.
    wav = resample_poly(pcm, SR, rate) if rate != SR else pcm
    rms = np.sqrt(np.mean(wav ** 2))
    require(rms > 0 and np.ptp(wav) > 0, "silent take")
    metrics = {"rate": rate, "samples": len(pcm), "seconds": len(pcm) / rate,
               "near_full_scale": int(np.count_nonzero(np.abs(pcm) >= 0.999)),
               "rms_dbfs": db(rms), "peak_dbfs": db(np.max(np.abs(wav))),
               "pauses": len(line["levels"]["pauses"]), "pitch": pitch(wav),
               "joins": jumps(pcm, rate, line.get("joins_s", []))}
    if "heard" in line:
        reference = words(line["text"])
        require(reference, "no English words to score in prompt")
        metrics.update(words=len(reference), word_errors=word_errors(reference, line["heard"]))
    return wav, metrics


def blind_wav(path, wav, target):
    gain = target / np.sqrt(np.mean(wav ** 2))
    with wave.open(str(path), "wb") as f:
        f.setparams((1, 2, SR, 0, "NONE", "not compressed"))
        f.writeframes(np.rint(wav * gain * 32768).astype("<i2").tobytes())
    return db(gain)


def measure(trial, number, swapped, listen, dtw):
    seed, i, base, candidate, a, b = trial
    sr_a, pcm_a = read_take(base, i, a)
    sr_b, pcm_b = read_take(candidate, i, b)
    wa, left = describe(sr_a, pcm_a, a)
    wb, right = describe(sr_b, pcm_b, b)
    with np.errstate(invalid="ignore", divide="ignore"):
        distances = compare_wavs.compare(wa, wb)
    if not math.isfinite(distances["log_mel_corr"]):
        distances["log_mel_corr"] = None  # one common prefix has constant log-mels
    if dtw:
        cells = (1 + len(wa) // compare_wavs.HOP) * (1 + len(wb) // compare_wavs.HOP)
        require(cells <= 4_000_000, "alignment matrix too large, run without --dtw")
        distances["dtw_mcd_db"] = round(compare_wavs.dtw_mcd(wa, wb), 4)

    # Match RMS for listening only. Never lift a take, and leave headroom for resampling overshoot.
    order = [(wa, left), (wb, right)]
    if swapped:
        order.reverse()
    target = min(np.sqrt(np.mean(w ** 2)) * min(1, 0.98 / np.max(np.abs(w))) for w, _ in order)
    for side, (wav, metrics) in zip("AB", order):
        metrics["listen_gain_db"] = blind_wav(listen / f"{number:03}-{side}.wav", wav, target)

    def equal(key):
        return [f[key] for f in a["fragments"]] == [f[key] for f in b["fragments"]]

    same_shape = sr_a == sr_b and len(pcm_a) == len(pcm_b)
    native_max_abs = float(np.max(np.abs(pcm_a - pcm_b))) if same_shape else None
    return {"trial": number, "line": i, "seed": seed, "candidate_side": "A" if swapped else "B",
            "same_phones": equal("ids"), "same_tokens": equal("tokens"),
            "same_pcm": native_max_abs == 0, "native_max_abs": native_max_abs,
            "baseline": left, "candidate": right, "distance_24k": distances}


def summarize(rows, changed, transcripts):
    summary = {"pairs": len(rows), "changed_fields": changed}
    for key in ("same_phones", "same_tokens", "same_pcm"):
        summary[key] = sum(row[key] for row in rows)
    for key in ("mcd_db", "log_mel_l1_db", "dtw_mcd_db"):
        if key in rows[0]["distance_24k"]:
            values = [row["distance_24k"][key] for row in rows]
            median, p95 = np.percentile(values, [50, 95])
            summary[key] = {"median": round(float(median), 4), "p95": round(float(p95), 4)}
    if transcripts:
        for side in ("baseline", "candidate"):
            errors = sum(row[side]["word_errors"] for row in rows)
            total = sum(row[side]["words"] for row in rows)
            summary[side] = {"errors": errors, "words": total, "wer": errors / total}
    return summary


def build(pairs, out, blind_seed, transcripts=False, dtw=False):
    out = out.resolve()
    require(not any((p / ".git").exists() or (p / "tools" / "make_kit.sh").is_file() for p in (out, *out.parents)),
            "use scratch outside every checkout")
    require(not out.exists(), "choose a new output directory")
    trials, changed = paired_runs(pairs, transcripts)
    rng = random.Random(blind_seed)
    rng.shuffle(trials)
    swaps = [False, True] * (len(trials) // 2)
    if len(trials) % 2:
        swaps.append(rng.choice([False, True]))
    rng.shuffle(swaps)

    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out.parent) as temp:
        stage = Path(temp) / "set"
        stage.mkdir(mode=0o700)
        listen = stage / "listen"
        listen.mkdir()
        rows = [measure(t, i, swap, listen, dtw) for i, (t, swap) in enumerate(zip(trials, swaps), 1)]
        with (listen / "ratings.csv").open("w", newline="", encoding="utf-8") as f:
            sheet = csv.writer(f)
            sheet.writerow(["trial", "clearer words", "more natural", "closer voice", "faults on A", "faults on B"])
            for row in rows:
                sheet.writerow([row["trial"], "", "", "", "", ""])
        summary = summarize(rows, changed, transcripts)
        report = {"summary": summary, "blind_seed": blind_seed, "trials": rows}
        (stage / "metrics.json").write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")
        stage.rename(out)
    return summary


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pair", action="append", nargs=2, required=True, type=Path, metavar=("BASELINE", "CANDIDATE"))
    ap.add_argument("--out", type=Path, required=True, help="new scratch directory outside every checkout")
    ap.add_argument("--blind-seed", type=int, help="replay a listening order from metrics.json")
    ap.add_argument("--transcripts", action="store_true", help="also score transcripts.txt in every input directory")
    ap.add_argument("--dtw", action="store_true", help="also compute time-aligned mel-cepstral distortion (slow)")
    args = ap.parse_args(argv)
    seed = args.blind_seed if args.blind_seed is not None else secrets.randbits(64)
    try:
        summary = build(args.pair, args.out, seed, args.transcripts, args.dtw)
    except InvalidPair as e:
        ap.error(str(e))
    except (OSError, EOFError, wave.Error, ValueError, KeyError, TypeError, AttributeError, OverflowError, RuntimeError):
        ap.error("check the reports, WAV files, transcripts and scratch permissions")
    print(json.dumps(summary))
    return 0


if __name__ == "__main__":
    sys.exit(main())
