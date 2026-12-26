"""Measure the release-mode Rust child, including both directions of the pipe, on Linux."""

import argparse
import hashlib
import json
import math
import os
import select
import statistics
import struct
import subprocess
import time
import wave
from contextlib import contextmanager
from pathlib import Path

from experiment import LINES, fresh


RATE = 24_000
CLOCK = time.perf_counter_ns


@contextmanager
def worker(binary, model, mode):
    process = subprocess.Popen([binary, model, mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0)
    try:
        yield process
        process.stdin.close()
        if process.wait(timeout=5) != 0:
            raise ValueError("Student did not exit cleanly")
    finally:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=5)
        process.stdin.close()
        process.stdout.close()


def read_exact(fd, count, deadline):
    data = bytearray()
    while len(data) < count:
        remaining = (deadline - CLOCK()) / 1e9
        if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
            raise TimeoutError("No complete reply in 10 seconds")
        piece = os.read(fd, count - len(data))
        if not piece:
            raise EOFError("Student exited before the end frame")
        data.extend(piece)
    return data


def take(worker, line, start):
    """Capture arrival time after each complete frame. Do signal analysis only after the end."""
    fd = worker.stdout.fileno()
    deadline = start + 10_000_000_000
    if worker.stdin.write(line) != len(line):
        raise OSError("Incomplete request")
    data, arrivals = bytearray(), []
    while True:
        size = int.from_bytes(read_exact(fd, 4, deadline), "little")
        if size == 0:
            break
        if size % 2 or size > 960 or len(data) + size > 2 * RATE * 180:
            raise ValueError("Invalid PCM frame or runaway output")
        packet = read_exact(fd, size, deadline)
        arrivals.append(((CLOCK() - start) / 1e6, len(data), size))
        data.extend(packet)
    end_ms = (CLOCK() - start) / 1e6
    for active_ms, offset, size in arrivals:
        samples = list(struct.iter_unpack("<h", data[offset:offset + size]))
        if sum(v * v for (v,) in samples) / len(samples) >= 32768 ** 2 * 10 ** (-45 / 10):
            break
    else:
        raise ValueError("No frame reached -45 dBFS RMS")
    leading = offset / (2 * RATE) * 1000
    # Earliest possible playback start with no starvation on this arrival trace.
    # This offline bound is not a measurement of a sound device.
    ready = max(t - pos / (2 * RATE) * 1000 for t, pos, _ in arrivals)
    duration = len(data) / (2 * RATE)
    return bytes(data), dict(first_ms=arrivals[0][0], active_ms=active_ms, leading_ms=leading,
                             playout_onset_ms=ready + leading, extra_buffer_ms=ready - arrivals[0][0],
                             end_ms=end_ms, rtf=end_ms / (1000 * duration), seconds=duration)


def peak_mib(worker):
    # ru_maxrss can include pre-exec parent memory. Read the child's own high-water mark.
    status = Path(f"/proc/{worker.pid}/status").read_text()
    return int(next(row for row in status.splitlines() if row.startswith("VmHWM:")).split()[1]) / 1024


def cpu_ns(worker):
    # This child has one thread. Use its actual scheduled time for the complete
    # warm block, excluding warm-up and time waiting on the pipe.
    return int(Path(f"/proc/{worker.pid}/schedstat").read_text().split()[0])


def teacher_block(lines, repeats, block):
    """Native 16 kHz teacher throughput only, never an audio-parity comparison."""
    from teacher import Teacher

    teacher = Teacher()
    rows = []
    for iteration in range(repeats + 1):
        for i, line in enumerate(lines, 1):
            text = line.rstrip(b"\n")
            cpu_start = time.thread_time_ns()
            start = CLOCK()
            utt = teacher.synth(text, teacher.voice)
            if not utt:
                raise ValueError("Cannot synthesize teacher baseline")
            try:
                wav = teacher.wave(utt).contents
                if wav.rate != 16000 or wav.channels != 1 or wav.size <= 0:
                    raise ValueError("Unexpected teacher format")
                duration = wav.size / wav.rate
            finally:
                teacher.delete(utt)
            elapsed = (CLOCK() - start) / 1e6
            cpu = (time.thread_time_ns() - cpu_start) / 1e9
            if iteration:
                rows.append(dict(block=block, line=i, native_ms=elapsed, seconds=duration,
                                 rtf=elapsed / (1000 * duration), cpu_s=cpu))
    return rows


def summarize(rows, *, teacher=False):
    result = {"n": len(rows)}
    fields = ("native_ms", "rtf") if teacher else ("first_ms", "active_ms", "playout_onset_ms", "end_ms", "rtf")
    for field in fields:
        values = sorted(row[field] for row in rows)
        p95 = values[math.ceil(len(values) * .95) - 1]
        result[field] = {"p50": statistics.median(values), "p95": p95}
    if teacher:
        result["cpu_s_per_audio_s"] = sum(r["cpu_s"] for r in rows) / sum(r["seconds"] for r in rows)
    else:
        result["peak_mib"] = max(row["peak_mib"] for row in rows)
        result["max_extra_buffer_ms"] = max(row["extra_buffer_ms"] for row in rows)
    return result


def run(binary, model, repeats, out, include_teacher=False, compare_burst=False):
    modes = ("stream", "burst") if compare_burst else ("buffered", "stream")
    lines = [line + b"\n" for line in LINES.read_bytes().splitlines()]
    reference, rows, cpu, teacher = {}, [], {}, []

    def capture(proc, mode, state, block, line_id, start=None):
        pcm, metrics = take(proc, lines[line_id], start if start is not None else CLOCK())
        if reference.setdefault(line_id, pcm) != pcm:
            raise ValueError(f"PCM mismatch, line {line_id + 1}, {mode}, {state}")
        if state != "warmup":
            rows.append(dict(state=state, mode=mode, block=block, line=line_id + 1, peak_mib=peak_mib(proc), **metrics))

    # A fresh process for every cold line. No disk cache flushing.
    for r in range(repeats):
        for i in range(len(lines)):
            for mode in modes:
                start = CLOCK()
                with worker(binary, model, mode) as proc:
                    capture(proc, mode, "cold", r, i, start)
    # Four independent sessions A, B, A, B. Warm every line once before the measured repeats.
    for block in range(2):
        for mode in modes:
            with worker(binary, model, mode) as proc:
                for i in range(len(lines)):
                    capture(proc, mode, "warmup", block, i)
                t0 = cpu_ns(proc)
                for _ in range(repeats):
                    for i in range(len(lines)):
                        capture(proc, mode, "warm", block, i)
                cpu[mode, block] = (cpu_ns(proc) - t0) / 1e9
                if cpu[mode, block] <= 0:
                    raise ValueError("No CPU runtime in the child’s Linux schedstat")
        if include_teacher:
            teacher.extend(teacher_block(lines, repeats, block))

    for i, pcm in reference.items():
        with wave.open(str(out / f"line{i + 1}.wav"), "wb") as wav:
            wav.setparams((1, 2, RATE, 0, "NONE", ""))
            wav.writeframes(pcm)
    result = {"model_sha256": hashlib.sha256(model.read_bytes()).hexdigest(),
              "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
              "lines_sha256": hashlib.sha256(LINES.read_bytes()).hexdigest()}
    for state in ("cold", "warm"):
        for mode in modes:
            group = [r for r in rows if r["state"] == state and r["mode"] == mode]
            name = f"{state}_{mode}"
            result[name] = summarize(group)
            if state == "warm":
                result[name]["blocks"] = []
                for b in range(2):
                    subset = [r for r in group if r["block"] == b]
                    cpu_ratio = cpu[mode, b] / sum(r["seconds"] for r in subset)
                    result[name]["blocks"].append(dict(**summarize(subset), cpu_s_per_audio_s=cpu_ratio))
            print(name, json.dumps(result[name]), flush=True)
            result[name]["lines"] = [summarize([r for r in group if r["line"] == i + 1]) for i in range(len(lines))]
    if teacher:
        control = summarize(teacher, teacher=True)
        control["blocks"] = [summarize([r for r in teacher if r["block"] == b], teacher=True) for b in range(2)]
        result["teacher"] = control
        print("teacher", json.dumps(control), flush=True)
        (out / "teacher.json").write_text(json.dumps(teacher, indent=2) + "\n", encoding="utf-8")
    (out / "takes.json").write_text(json.dumps(rows, indent=2) + "\n", encoding="utf-8")
    (out / "summary.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("model", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--repeats", type=int, default=20)
    parser.add_argument("--include-teacher", action="store_true", help="time native 16 kHz teacher calls separately")
    parser.add_argument("--compare-burst", action="store_true",
                        help="compare immediate frames against a first frame then groups of four")
    args = parser.parse_args()
    if not 1 <= args.repeats <= 100:
        parser.error("--repeats must be between 1 and 100")
    run(args.binary.resolve(), args.model.resolve(), args.repeats, fresh(args.out), args.include_teacher,
        args.compare_burst)
