"""Linux CPU competition on the same cores. Omit DEST for a probe-only trial."""
from __future__ import annotations

import argparse
from contextlib import contextmanager, nullcontext
import json
import os
from pathlib import Path
import subprocess
import sys
from threading import Timer
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import measure


@contextmanager
def child(command, timeout, **pipes):
    """Bound a stalled progress read and reap both processes on any error."""
    with subprocess.Popen(command, **pipes) as proc:
        timer = Timer(timeout, proc.kill)
        timer.start()
        try:
            yield proc
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()


def probe(a):
    return child([a.probe, str(a.work)], 3600, stdin=subprocess.PIPE, stdout=subprocess.PIPE)


def start(task):
    task.stdin.write(b"1")
    task.stdin.flush()


def stop(task):
    data, _ = task.communicate(timeout=10)  # EOF stops the workload
    if task.returncode:
        raise RuntimeError("periodic workload failed")
    header, *rows = data.splitlines()
    period, duration, checksum = map(int, header.split())
    ticks = [tuple(map(int, line.split())) for line in rows]
    if not ticks or period <= 0 or duration <= 0 or any(not 0 <= w <= r or s < 0 for w, r, s in ticks):
        raise ValueError("invalid periodic trial")
    return dict(period_ns=period, seconds=duration / 1e9, checksum=checksum, ticks=ticks)


def alone(a):
    with probe(a) as task:
        start(task)
        time.sleep(a.seconds)
        return stop(task)


def periodic(trials):
    period, = {t["period_ns"] for t in trials}
    ticks = [row for trial in trials for row in trial["ticks"]]
    skipped = sum(s for _, _, s in ticks)
    late = sum(r > period for _, r, _ in ticks)

    def spread(values):
        return [round(measure.rank(values, p) / 1e6, 4) for p in (50, 95, 99, 100)]

    return dict(period_ns=period, seconds=sum(t["seconds"] for t in trials),
                checksums=[t["checksum"] for t in trials], completed=len(ticks),
                late=late, skipped=skipped, missed_pct=100 * (late + skipped) / (len(ticks) + skipped),
                wake_ms=spread([w for w, _, _ in ticks]), response_ms=spread([r for _, r, _ in ticks]),
                work_ms=spread([r - w for w, r, _ in ticks]))


def speech(a, mode, block, loaded):
    label = mode + ("+task" if loaded else "")
    folder = a.dest / f"{label}-{block}"
    print(folder.name, flush=True)
    cmd = [a.bin, mode, "int8", "3", str(a.rounds), folder, "1234", str(a.first), "0"]
    last = len(measure.LINES) - 1
    warm = f"round 0, line {last},".encode()
    end = f"round {a.rounds}, line {last},".encode()
    began = finished = False
    ticks = None
    with probe(a) if loaded else nullcontext() as task:
        with child(cmd, 180 + 300 * a.rounds, stderr=subprocess.PIPE) as worker:
            for line in worker.stderr:
                if line.startswith(warm):
                    began = True
                    if task:
                        start(task)
                elif line.startswith(end) and began:
                    finished = True
                    if task:
                        ticks = stop(task)
            if worker.wait() or not finished:
                raise RuntimeError(f"{label} failed or did not report the warm interval")
    report = json.loads((folder / "report.json").read_bytes())
    if report["lines_sha256"] != measure.text_sha(measure.LINES):
        raise ValueError("binary and benchmark texts differ")
    if (report["mode"], report["device"], report["int8"], report["threads"],
            report["seed"], report["first_tokens"]) != (mode, "CPU", True, 3, 1234, a.first):
        raise ValueError("unexpected worker settings")
    expected = [(r, i) for r in range(a.rounds + 1) for i in range(last + 1)]
    if [(t["round"], t["line"]) for t in report["takes"]] != expected:
        raise ValueError("incomplete or out-of-order takes")
    hz = os.sysconf("SC_CLK_TCK")
    rows = [dict(measure.row(report, t, block, False, hz), mode=label)
            for t in report["takes"] if t["round"]]
    if any(r["cpu_s_per_s"] is None or r["peak_mib"] is None for r in rows):
        raise ValueError("missing Linux process counters")
    if loaded and ticks["seconds"] * 1000 < 0.99 * sum(r["wall_ms"] for r in rows):
        raise ValueError("periodic workload missed part of the warm interval")
    return report["ort"], rows, ticks


def summary(rows, loads):
    if any(len({(r["tokens_sha256"], r["samples"]) for r in rows if r["line"] == i}) != 1
           for i in range(len(measure.LINES))):
        raise ValueError("token or sample mismatch between repeated or paired takes")
    stats = measure.summarize(rows)
    return dict(parity=measure.parity(rows), speech=stats,
                periodic={mode: periodic(trials) for mode, trials in loads.items()})


def run(a):
    a.dest = measure.outside_checkout(a.dest)
    a.bin = a.bin.resolve(strict=True)
    hashes = measure.verify(a.modes, "int8")
    hashes.update(binary=measure.sha(a.bin), probe=measure.sha(a.probe))
    a.dest.mkdir(parents=True)
    all_rows, loads, blocks, versions = [], {}, [], set()
    for block in range(a.blocks):
        rows, current = [], {"alone": [alone(a)]}
        for mode in a.modes:
            for loaded in (False, True):
                version, results, trial = speech(a, mode, block, loaded)
                versions.add(version)
                rows.extend(results)
                if trial:
                    current[mode] = [trial]
        blocks.append(summary(rows, current))
        all_rows.extend(rows)
        for label, trials in current.items():
            loads.setdefault(label, []).extend(trials)
    ort, = versions
    if hashes["binary"] != measure.sha(a.bin) or hashes["probe"] != measure.sha(a.probe):
        raise ValueError("a benchmark binary changed during the run")
    setup = dict(modes=a.modes, work=a.work, seconds=a.seconds, first=a.first, seed=1234,
                 threads=3, affinity=sorted(os.sched_getaffinity(0)), rounds=a.rounds,
                 blocks=a.blocks, ort=ort, quant="int8", hashes=hashes)
    result = dict(setup=setup, blocks=blocks, **summary(all_rows, loads))
    (a.dest / "summary.json").write_text(json.dumps(result, indent=2, allow_nan=False), encoding="utf-8")
    return result


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("dest", type=Path, nargs="?")
    p.add_argument("--probe", type=Path, required=True)
    p.add_argument("--bin", type=Path, default=Path("target/release/speech-hybrid"))
    p.add_argument("--modes", nargs="+", choices=["sentence", "pipeline", "adaptive", "staged"],
                   default=["sentence", "pipeline"])
    p.add_argument("--rounds", type=int, default=20)
    p.add_argument("--blocks", type=int, default=2)
    p.add_argument("--work", type=int, default=1_000_000)
    p.add_argument("--first", type=int, default=12)
    p.add_argument("--seconds", type=int, default=20, help="task-alone control duration")
    a = p.parse_args()
    if "sentence" not in a.modes or len(set(a.modes)) != len(a.modes):
        p.error("include sentence and use each mode once")
    if not (1 <= a.blocks <= 100 and 1 <= a.rounds <= 100 and 8 <= a.first <= 48
            and 1 <= a.work <= 10_000_000 and 1 <= a.seconds <= 600):
        p.error("invalid rounds, blocks, token count, work count or control duration")
    a.probe = a.probe.resolve(strict=True)
    print(json.dumps(run(a) if a.dest else periodic([alone(a)]), indent=2, allow_nan=False))
