"""Measure cancellation, supersession or incremental input over Rust worker pipes.

Input and observations stay in memory. The first request includes process
creation. The cancel measurement ends at a wire acknowledgement, not native
call return. The replacement time includes any wait on the interrupted model.
"""
from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import time

from measure import LINES, rank, sha, verify
from piper_bench import pcm_metrics, read_exact

HEADER = struct.Struct("<QI")
CANCELLED = 0xFFFFFFFF
TEXT_PART = 1 << 31
MAX_BYTES = 2*24000*60  # generous limit for these two fixed test lines
TIMEOUT = 90


def send(proc, request, text):
    body = text.encode("utf-8")
    proc.stdin.write(HEADER.pack(request, len(body)) + body)
    proc.stdin.flush()


def read(proc, request, deadline):
    current, size = HEADER.unpack(read_exact(proc.stdout, HEADER.size, deadline))
    if current != request:
        raise ValueError("unexpected request ID")
    if size == CANCELLED:
        return None
    if size > 24000 or size % 2:
        raise ValueError("bad PCM frame or worker error")
    return read_exact(proc.stdout, size, deadline)


def elapsed(start):
    return 1000*(time.perf_counter() - start)


def drain(proc, request, start):
    parts, arrivals = [], []
    total = 0
    while True:
        data = read(proc, request, start + TIMEOUT)
        if data is None:
            raise ValueError("active request was cancelled")
        if not data:
            break
        total += len(data)
        if total > MAX_BYTES:
            raise ValueError("excess PCM for test line")
        arrivals.append(elapsed(start))
        parts.append(data)
    wall = elapsed(start)
    pcm, metrics = pcm_metrics(parts, arrivals)
    return hashlib.sha256(pcm).digest(), dict(first_ms=metrics["first_ms"],
                active_ms=metrics["active_ms"], wall_ms=wall,
                extra_ms=metrics["prebuffer_ms"], samples=metrics["samples"],
                playable_ms=metrics["first_ms"] + metrics["prebuffer_ms"] + metrics["onset_ms"])


def part(proc, request, data):
    proc.stdin.write(HEADER.pack(request, len(data) | TEXT_PART) + data)
    proc.stdin.flush()


def percentiles(rows):
    return {arm: {k: [round(rank([r[k] for r in group], p), 4) for p in (50, 95, 100)]
                  for k in group[0]} for arm, group in rows.items()}


def incremental(proc, rounds, delay, t0):
    """Keep the client draining audio while the simulated source waits.

    Both arms use the same text parser, phrase boundaries and sampler.
    Compare buffering until the full line arrives with sending a prefix
    through the first byte of the second sentence immediately.
    """
    full = LINES[0].encode()
    boundary = full.index(b". ") + 3
    part(proc, 1, full)
    part(proc, 1, b"")
    expected, warmup = drain(proc, 1, t0)
    rows = dict(buffered=[], incremental=[])

    def write(request, early, t):
        if early:
            part(proc, request, full[:boundary])
        time.sleep(max(0, delay/1000 - (time.perf_counter() - t)))
        ready = elapsed(t)
        part(proc, request, full[boundary:] if early else full)
        part(proc, request, b"")
        return ready, elapsed(t)

    with ThreadPoolExecutor(max_workers=1) as sender:
        for i in range(2*rounds):
            early = i % 2 == 1
            request = i + 2
            t = time.perf_counter()
            sent = sender.submit(write, request, early, t)
            actual, stats = drain(proc, request, t)
            if actual != expected:
                raise ValueError("incremental text changed the resulting PCM")
            ready, end = sent.result()
            rows["incremental" if early else "buffered"].append(
                dict(suffix_ready_ms=ready, end_input_ms=end, **stats))
    return dict(delay_ms=delay, warmup=warmup, line=0, prefix_bytes=boundary,
                comparison=percentiles(rows),
                before_suffix={arm: {key: sum(r[key] < r["suffix_ready_ms"] for r in group)
                                     for key in ("first_ms", "active_ms", "playable_ms")}
                               for arm, group in rows.items()})


def interrupt(proc, rounds, start):
    send(proc, 1, LINES[0])
    expected, launch = drain(proc, 1, start)
    rows = {"cancel": [], "supersede": []}
    for i in range(2*rounds):
        old = 2*i + 2
        deadline = time.perf_counter() + TIMEOUT
        send(proc, old, LINES[-1])
        if not read(proc, old, deadline):
            raise ValueError("no first block on the long line")
        explicit = i % 2 == 0
        start = time.perf_counter()
        if explicit:
            send(proc, old, "")
        else:
            send(proc, old+1, LINES[0])
        discarded = 0
        while (stale := read(proc, old, start + TIMEOUT)) is not None:
            if not stale:
                raise ValueError("long line completed before cancellation")
            discarded += len(stale)//2
            if discarded * 2 > MAX_BYTES:
                raise ValueError("excess PCM after cancellation")
        ack = elapsed(start)
        if explicit:
            # A broken cancel must fail even without a replacement.
            send(proc, old+1, LINES[0])
        send(proc, old, "")  # delayed cancel must not interrupt the replacement
        audio, stats = drain(proc, old+1, start)
        if audio != expected:
            raise ValueError("replacement payload differs from clean synthesis")
        rows["cancel" if explicit else "supersede"].append(
            dict(ack_ms=ack, discarded_samples=discarded, **stats))
    return dict(launch=launch, replacement=percentiles(rows))


def run(binary, threads, rounds, first, mode="pipeline", feed_ms=0):
    hashes = verify([mode], "int8")
    hashes["binary"] = sha(binary)
    start = time.perf_counter()
    proc = subprocess.Popen([binary, mode, "int8", str(threads), "pipe", "1234", str(first)],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        result = incremental(proc, rounds, feed_ms, start) if feed_ms else interrupt(proc, rounds, start)
        proc.stdin.close()
        if proc.wait(timeout=10):
            raise RuntimeError("worker exited abnormally")
        return dict(n_per_mode=rounds, first_tokens=first, seed=1234, hashes=hashes, mode=mode,
                    threads=threads, affinity=sorted(os.sched_getaffinity(0)), quant="int8",
                    order=["p50", "p95", "max"], **result)
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        proc.stdin.close()
        proc.stdout.close()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("--threads", type=int, choices=[2, 3, 4], default=3)
    p.add_argument("--mode", choices=["pipeline", "staged"], default="pipeline")
    p.add_argument("--rounds", type=int, choices=range(1, 101), default=20)
    p.add_argument("--first", type=int, default=9, choices=range(8, 49))
    p.add_argument("--feed-ms", type=int, default=0, help="delay the suffix to test incremental text instead")
    a = p.parse_args()
    if not 0 <= a.feed_ms <= 8000:
        p.error("delay must be 0–8000 ms, below the text timeout")
    print(json.dumps(run(a.binary.resolve(strict=True), a.threads, a.rounds, a.first, a.mode, a.feed_ms)))
