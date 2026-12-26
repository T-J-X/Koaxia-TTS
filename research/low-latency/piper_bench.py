"""Measure the existing Piper worker across its framed pipe. Linux build host only.

This is an additional process boundary compared with the in-process Rust
experiments. Use the caller's CPU affinity. The existing worker chooses its own
thread count, bundled Piper voice and resampler.
"""
from __future__ import annotations

import hashlib
import io
import json
import os
from pathlib import Path
import select
import struct
import subprocess
import sys
import time
import wave

from measure import ROOT, SUITES, text_sha
from prepare import outside_checkout


def read_exact(stream, n, deadline=None):
    data = bytearray()
    while len(data) < n:
        left = 30 if deadline is None else min(30, deadline - time.perf_counter())
        if left <= 0 or not select.select([stream], [], [], left)[0]:
            raise TimeoutError("worker pipe timeout")
        part = os.read(stream.fileno(), n - len(data))
        if not part:
            raise EOFError("worker disconnected")
        data += part
    return bytes(data)


def frame(stream):
    size, = struct.unpack("<I", read_exact(stream, 4))
    if size > 24000:
        raise ValueError("oversized worker reply")
    return read_exact(stream, size)


def ticks(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def pcm_metrics(chunks, arrivals):
    if not chunks or any(len(c) % 2 for c in chunks):
        raise ValueError("invalid PCM")
    pcm = b"".join(chunks)
    window = 480
    counts = [len(c)//2 for c in chunks]
    first = arrivals[0]
    total = 0
    wait = 0
    for at, n in zip(arrivals, counts, strict=True):
        wait = max(wait, at - first - total/24)
        total += n
    for start in range(0, total, window):
        within = min(total - start, window)
        values = struct.unpack_from(f"<{within}h", pcm, 2*start)
        target = within * 32767**2 * 10**-4.5
        if sum(x*x for x in values) > target:
            energy = 0
            for offset, x in enumerate(values):
                energy += x*x
                if energy > target:
                    break
            break
    else:
        raise ValueError("silent reply")
    seen = 0
    for at, n in zip(arrivals, counts, strict=True):
        seen += n
        if seen >= start + within:
            active = at
            break
    return pcm, dict(first_ms=first, active_ms=active, prebuffer_ms=wait, onset_ms=start//24,
                     energy_sample=start+offset,
                     samples=total, chunks=counts, arrivals=list(zip(arrivals, counts, strict=True)))


def run(dest, rounds, initial, suite):
    lines = SUITES[suite]
    out = outside_checkout(dest)
    out.mkdir()
    model = ROOT / "piper/en_US-kafka-medium.onnx"
    start = time.perf_counter()
    proc = subprocess.Popen([sys.executable, "-m", "kafkatts.piper_proc", "--piper", model],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0, cwd=ROOT / "server")
    try:
        if json.loads(frame(proc.stdout)).get("state") != "ready":
            raise RuntimeError("Piper failed to load")
        load_ms = 1000 * (time.perf_counter() - start)
        takes = []
        for r in range(rounds+1):
            for i in (range(len(lines)) if rounds else [initial]):
                chunks, arrivals = [], []
                req = json.dumps({"id": len(takes), "text": lines[i], "speed": 1.0}) + "\n"
                cpu = ticks(proc.pid)
                t = time.perf_counter()
                proc.stdin.write(req.encode())
                while data := frame(proc.stdout):
                    arrivals.append(1000 * (time.perf_counter() - t))
                    chunks.append(data)
                status = json.loads(frame(proc.stdout))
                wall_ms = 1000 * (time.perf_counter() - t)
                cpu = ticks(proc.pid)-cpu
                pcm, metrics = pcm_metrics(chunks, arrivals)
                if not status.get("ok") or status["samples"] != metrics["samples"]:
                    raise ValueError("incomplete Piper take")
                encoded = io.BytesIO()
                with wave.open(encoded, "wb") as w:
                    w.setparams((1, 2, 24000, 0, "NONE", ""))
                    w.writeframes(pcm)
                wav = encoded.getvalue()
                if r <= 1:
                    name = ("cold-" if not r else "") + f"line{i}.wav"
                    (out / name).write_bytes(wav)
                takes.append(dict(line=i, round=r, wall_ms=wall_ms, cpu_ticks=cpu, **metrics,
                                  wav_sha256=hashlib.sha256(wav).hexdigest(), tokens_sha256=None,
                                  tokens=None, step_ms=None, prefill_ms=None, condition_ms=None, decoder_ms=None))
        status = Path(f"/proc/{proc.pid}/status").read_text().splitlines()
        peak = next(int(s.split()[1])/1024 for s in status if s.startswith("VmHWM:"))
        proc.stdin.close()
        if proc.wait(timeout=10):
            raise RuntimeError("worker exited abnormally")
        report = dict(mode="piper", device="CPU", load_ms=load_ms, peak_rss_mib=peak, takes=takes,
                      suite=suite, lines_sha256=text_sha(lines))
        (out / "report.json").write_text(json.dumps(report, allow_nan=False), encoding="utf-8")
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()
        proc.stdin.close()
        proc.stdout.close()


if __name__ == "__main__":
    run(Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]), sys.argv[4] if len(sys.argv) == 5 else "parity")
