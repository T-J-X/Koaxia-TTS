"""Alternating CPU measurement for the standalone Rust research binary.

For each mode run all six lines as a discarded warm-up, then N passes of all
six. Restart the engine for the next mode and the next block. For cold starts
launch a separate process for each mode and line. No concurrent inference.
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import subprocess
import sys

from prepare import outside_checkout

ROOT = Path(__file__).resolve().parents[2]
LINES = (ROOT / "app/sovits/tests/data/lines.txt").read_text(encoding="utf-8").splitlines()
SUITES = {"parity": LINES, **{name: Path(__file__).with_name(f"{name}.txt").read_text(encoding="utf-8").splitlines()
                              for name in ("challenge", "prosody")}}
MODES = ("sentence", "chunks", "split", "serial", "pipeline", "adaptive", "staged", "lux", "piper")
PUBLIC_PROMPT = "d89dccaa0b5615edb6760366f5bd604051e41aaf9a16c09b02ff5649a544c6b3"


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def text_sha(lines):
    return hashlib.sha256("\n".join(lines).encode("utf-8")).hexdigest()


def verify(modes, quant):
    """Check reference token IDs and record the loaded asset hashes.

    This does not authenticate the source checkpoints. Verify those before
    export using the pinned upstream manifests.
    """
    hashes = {}
    if "piper" in modes:
        for name in ("en_US-kafka-medium.onnx", "en_US-kafka-medium.onnx.json"):
            hashes[name] = sha(ROOT / "piper" / name)
    if "lux" in modes:
        lux = outside_checkout(Path(os.environ["KAFKA_LUX_ONNX"]))
        suffix = "_int8.onnx" if quant == "int8" else ".onnx"
        for filename in ("tokens.txt", "luxtts-onnx.json",
                         *(part + suffix for part in ("text_encoder", "fm_decoder", "vocos"))):
            hashes[filename] = sha(lux / filename)
        hashes["ref"] = sha(ROOT / "refs/kafka_ref_short.wav")
    if not set(modes) - {"lux", "piper"}:
        return hashes
    path = outside_checkout(Path(os.environ["KAFKA_SOVITS_MODEL"]))
    voice = json.loads((path / "voice.json").read_bytes())
    prompt = hashlib.sha256(str(voice["prompt"]).encode("ascii")).hexdigest()
    script = (ROOT / "refs/kafka_ref_short.txt").read_text(encoding="utf-8").strip()
    if prompt != PUBLIC_PROMPT or voice["clips"] != 1 or voice["transcript"].strip() != script:
        raise ValueError("use the default public reference export")
    gpt = "t2s_int8.onnx" if quant == "int8" else "t2s.onnx"
    hashes.update({n: sha(path / n) for n in (gpt, "vits.onnx", "voice.json", "sovits-onnx.json")})
    if set(modes) - {"sentence", "chunks", "lux", "piper"}:
        split = outside_checkout(Path(os.environ["SPEECH_GRAPHS"]))
        if (split / "source.sha256").read_text(encoding="ascii").strip() != hashes["vits.onnx"]:
            raise ValueError("the split graphs belong to a different export")
        for name in ("speaker", "language", "acoustic", "wave"):
            hashes[name] = sha(split / f"{name}.onnx")
    return hashes


def rank(values, pct):
    """Nearest-rank percentiles, even for small cold-start sets."""
    if not values or not 0 < pct <= 100 or not all(math.isfinite(x) for x in values):
        raise ValueError("invalid percentiles")
    return sorted(values)[math.ceil(len(values) * pct / 100) - 1]


def playout(arrivals, energy_sample, hold_ms):
    """Replay a 24 kHz receiver with a fixed 10 ms callback and startup hold.

    Each packet can first be consumed at the tick at or after its arrival.
    Copy any available samples, pad short callbacks with zeros, never skip
    source samples. Count no silence after the final sample. This can be
    calculated once per packet without simulating the individual samples.
    """
    start = arrivals[0][0] + hold_ms
    content = cursor = 0
    active = None
    for at, size in arrivals:
        eligible = 240 * math.ceil((at - start - 1e-9) / 10)
        cursor = max(cursor, eligible)
        offset = energy_sample - content
        if 0 <= offset < size:
            active = start + (cursor + offset) / 24
        content += size
        cursor += size
    if active is None:
        raise ValueError("no onset within the take")
    return active, (cursor - content) / 24


def row(report, take, block, cold, hz):
    """Cold time includes engine load, excluding process spawn and OS page-cache flush."""
    first = take["first_ms"]
    gap = take["prebuffer_ms"]
    wall = take["wall_ms"]
    if not (0 <= first <= take["active_ms"] <= wall and 0 <= gap <= wall - first + 1e-6):
        raise ValueError("invalid timing")
    samples = sum(take["chunks"])
    if samples <= 0 or take["samples"] != samples or sum(n for _, n in take["arrivals"]) != samples:
        raise ValueError("sample accounting mismatch")
    arrivals = take["arrivals"]
    if (min(take["chunks"]) < 1 or arrivals[0][0] != first or arrivals[-1][0] > wall
            or any(a[0] > b[0] for a, b in zip(arrivals, arrivals[1:]))
            or any(not math.isfinite(at) or not 1 <= n <= 12000 for at, n in arrivals)):
        raise ValueError("invalid arrival sequence")
    sent = 0
    extra = 0
    for at, size in arrivals:
        extra = max(extra, at - first - sent / 24)
        sent += size
    if not math.isclose(gap, extra, abs_tol=1e-6):
        raise ValueError("extra buffer differs from the arrival trace")
    load = report["load_ms"] if cold else 0
    stage = take.get("initial")
    stages = ("fill_ms", "acoustic_ms", "wave_ms")
    if stage and (not 0 < stage["codes"] <= take["tokens"]
                  or not all(0 <= stage[k] <= first for k in stages)
                  or sum(stage[k] for k in stages) > first + 1e-6):
        raise ValueError("invalid first block timing")
    playback = {}
    if not 0 <= take["energy_sample"] - 24 * take["onset_ms"] < 480:
        raise ValueError("energy crossing outside the active window")
    for hold in (0, 80):
        onset, dry = playout(arrivals, take["energy_sample"], hold)
        playback[f"onset_{hold}_ms"] = onset + load
        playback[f"dry_{hold}_ms"] = dry
    cpu = take["cpu_ticks"]
    seconds = samples / 24000
    return {
        "mode": report["mode"], "block": block, "round": take["round"], "line": take["line"],
        "load_ms": report["load_ms"], "first_ms": first + load,
        "active_ms": take["active_ms"] + load, "prebuffer_ms": gap,
        "playable_ms": first + load + gap + take["onset_ms"], **playback,
        "wall_ms": wall + load, "rtf": wall / 1000 / seconds, "seconds": seconds,
        "cpu_s_per_s": None if cpu is None else cpu / hz / seconds,
        "peak_mib": report["peak_rss_mib"], "samples": samples, "pieces": len(take["chunks"]),
        "wave_ms": take.get("wave_ms") or None,
        **{f"initial_{k}": stage[k] if stage else None for k in ("codes", *stages)},
        **{k: take[k] for k in ("tokens", "prefill_ms", "step_ms", "condition_ms", "decoder_ms",
                                "tokens_sha256", "wav_sha256")},
    }


def parity(rows):
    """Record all mismatches. Never mix unrelated utterances into an A/B claim."""
    def keyed(mode):
        return {(r["block"], r["round"], r["line"]): r for r in rows if r["mode"] == mode}
    modes = {r["mode"] for r in rows} - {"lux", "piper"}
    ref = next((m for m in ("sentence", "pipeline", "staged", "split", "serial") if m in modes), None)
    if ref is None:
        return {}
    baseline = keyed(ref)
    checks = {}
    for mode in sorted(modes - {ref}):
        arm = keyed(mode)
        if arm.keys() != baseline.keys():
            raise ValueError("missing paired takes")
        checks[mode] = {"n": len(arm), "reference": ref}
        for field in ("tokens_sha256", "samples", "wav_sha256"):
            failures = [(k, a[field], baseline[k][field]) for k, a in arm.items()
                        if a[field] != baseline[k][field]]
            checks[mode][field] = len(failures)
            if mode != "chunks" and field == "samples" and failures:
                raise ValueError(f"{mode} lost or gained samples, see takes.csv")
            if field == "tokens_sha256" and failures:
                raise ValueError(f"{mode} changed the tokens, see takes.csv")
    return checks


def summarize(rows):
    grouped = {}
    for r in rows:
        grouped.setdefault(r["mode"], []).append(r)
    out = {}
    for mode, group in grouped.items():
        stats = {}
        for k in ("first_ms", "active_ms", "playable_ms", "prebuffer_ms", "wall_ms",
                  "onset_0_ms", "dry_0_ms", "onset_80_ms", "dry_80_ms",
                  "initial_codes", "initial_fill_ms", "initial_acoustic_ms", "initial_wave_ms",
                  "rtf", "cpu_s_per_s", "load_ms", "peak_mib", "step_ms", "decoder_ms", "wave_ms"):
            vals = [r[k] for r in group if r[k] is not None]
            if vals:
                stats[k] = [round(rank(vals, p), 4) for p in (50, 95, 100)]
        stats.update(n=len(group), gaps=sum(r["prebuffer_ms"] > 0 for r in group),
                     gaps_after_80_ms=sum(r["prebuffer_ms"] > 80 for r in group),
                     underruns_0=sum(r["dry_0_ms"] > 0 for r in group),
                     underruns_80=sum(r["dry_80_ms"] > 0 for r in group),
                     over_4800_ms=sum(r["first_ms"] > 4800 for r in group),
                     aggregate_rtf=round(sum(r["rtf"] * r["seconds"] for r in group) /
                                         sum(r["seconds"] for r in group), 5),
                     wav_variants=len({(r["line"], r["wav_sha256"]) for r in group}),
                     token_variants=len({(r["line"], r["tokens_sha256"]) for r in group}))
        out[mode] = stats
    return out


def run(a):
    dest = outside_checkout(a.dest)
    lines = SUITES[a.suite]
    binary = a.bin.resolve(strict=True) if set(a.modes) - {"piper"} else None
    hashes = verify(a.modes, a.quant)
    if binary:
        hashes["binary"] = sha(binary)
    dest.mkdir(parents=True)
    hz = os.sysconf("SC_CLK_TCK")
    setup = dict(modes=a.modes, threads=a.threads, hashes=hashes, quant=a.quant, rounds=a.rounds,
                 blocks=a.blocks, cold=a.cold, seed=a.seed, first=a.first, ticks_per_second=hz,
                 affinity=sorted(os.sched_getaffinity(0)), lines=len(lines),
                 suite=a.suite, lines_sha256=text_sha(lines))
    (dest / "setup.json").write_text(json.dumps(setup, indent=2), encoding="utf-8")
    all_rows = []
    with (dest / "takes.csv").open("x", newline="", encoding="utf-8") as f:
        writer = None
        for block in range(a.blocks):
            for initial in range(len(lines) if a.cold else 1):
                for mode in a.modes:
                    out = dest / f"{mode}-{block}-{initial}"
                    print(out.name, flush=True)
                    if mode == "piper":
                        args = [sys.executable, Path(__file__).with_name("piper_bench.py"),
                                out, str(a.rounds), str(initial), a.suite]
                    else:
                        args = [binary, mode, a.quant, str(a.threads), str(a.rounds), out,
                                str(a.seed), str(a.first), str(initial), a.suite]
                    with (dest / f"{out.name}.log").open("xb") as log:
                        subprocess.run(args, check=True, stdout=log, stderr=subprocess.STDOUT,
                                       timeout=180 + 50 * len(lines) * a.rounds)
                    report = json.loads((out / "report.json").read_bytes())
                    if report["mode"] != mode or report["device"] != "CPU":
                        raise ValueError("unexpected backend")
                    if report["suite"] != a.suite or report["lines_sha256"] != setup["lines_sha256"]:
                        raise ValueError("binary and benchmark texts differ")
                    if mode != "piper" and (report["int8"] != (a.quant == "int8")
                                            or report["seed"] != a.seed or report["threads"] != a.threads
                                            or report["first_tokens"] != a.first):
                        raise ValueError("unexpected engine settings")
                    got = [(t["round"], t["line"]) for t in report["takes"]]
                    expected = [(0, initial)] if a.cold else [
                        (r, i) for r in range(a.rounds + 1) for i in range(len(lines))]
                    if got != expected:
                        raise ValueError("incomplete or out-of-order results")
                    for t in report["takes"]:
                        if a.cold or t["round"] > 0:
                            item = row(report, t, block, a.cold, hz)
                            if writer is None:
                                writer = csv.DictWriter(f, fieldnames=list(item))
                                writer.writeheader()
                            writer.writerow(item)
                            all_rows.append(item)
                    f.flush()
    final = verify(a.modes, a.quant)
    if binary:
        final["binary"] = sha(binary)
    if final != hashes:
        raise ValueError("benchmark inputs or executable changed during the comparison")
    checks = parity(all_rows)
    (dest / "parity.json").write_text(json.dumps(checks, indent=2), encoding="utf-8")
    summary = summarize(all_rows)
    for group, count in (("line", len(lines)), ("block", a.blocks)):
        detail = [summarize([r for r in all_rows if r[group] == i]) for i in range(count)]
        (dest / f"{group}s.json").write_text(json.dumps(detail, indent=2, allow_nan=False), encoding="utf-8")
    (dest / "summary.json").write_text(json.dumps(summary, indent=2, allow_nan=False), encoding="utf-8")
    for mode, stats in summary.items():
        print(mode, stats["n"], "first / playable / e2e ms, RTF, RSS MiB (p50, p95, max)",
              *(stats.get(k) for k in ("first_ms", "playable_ms", "wall_ms", "rtf", "peak_mib")))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("dest", type=Path)
    p.add_argument("--bin", type=Path, default=Path("target/release/speech-hybrid"))
    p.add_argument("--modes", nargs="+", choices=MODES, default=["sentence", "chunks", "pipeline"])
    p.add_argument("--threads", type=int, default=2, choices=range(1, 5))
    p.add_argument("--seed", type=int, default=1234)
    p.add_argument("--quant", choices=["int8", "fp32"], default="int8")
    p.add_argument("--first", type=int, default=9)
    p.add_argument("--rounds", type=int, default=20)
    p.add_argument("--blocks", type=int, default=2)
    p.add_argument("--cold", action="store_true", help="one line per fresh process, every line per block")
    p.add_argument("--suite", choices=SUITES, default="parity")
    a = p.parse_args()
    if a.cold:
        a.rounds = 0
    if not (1 <= a.blocks <= 100 and (a.cold or 1 <= a.rounds <= 100)):
        p.error("use 1–100 warm passes and blocks")
    if len(set(a.modes)) != len(a.modes) or not 8 <= a.first <= 48 or not 0 <= a.seed < 2**64:
        p.error("use distinct modes, 8–48 initial tokens and a u64 seed")
    if a.threads < 2 and set(a.modes) & {"pipeline", "adaptive", "staged"}:
        p.error("overlap needs two or more threads")
    run(a)


if __name__ == "__main__":
    main()
