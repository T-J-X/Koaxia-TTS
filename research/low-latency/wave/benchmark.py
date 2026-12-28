"""Linux CPU microbenchmark for the optional V2 Pro waveform layout.

Use the export, split and fixtures in KAFKA_SOVITS_MODEL, SPEECH_GRAPHS and
KAFKA_SOVITS_FIXTURES. Pass the directory produced by build.py. Only the
generator call is timed. Workers never run inference concurrently.
"""

from __future__ import annotations

import argparse
from contextlib import ExitStack, contextmanager
import hashlib
import json
from multiprocessing import get_context
import os
from pathlib import Path
import sys
import time

import numpy as np
import onnxruntime as ort

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from measure import PUBLIC_PROMPT, rank, sha, verify
from prepare import outside_checkout

# Seed, offset, latent frames, discarded left and right frames. Integer keys
# are timed window sizes. The other cases are correctness checks only.
LAYOUT = {"full": (1234, 0, 190, 0, 0), 19: (1234, 0, 19, 0, 0),
          64: (1240, 42, 64, 0, 0), "tail": (1241, 103, 19, 0, 0)}
TRIMMED = {"full": LAYOUT["full"], 19: (1234, 0, 19, 0, 3), 28: (1240, 42, 28, 8, 3),
           64: (1240, 42, 64, 8, 3), 12: (1241, 178, 12, 8, 0)}
TOLERANCE = 5e-3


def session(graph, threads):
    settings = ort.SessionOptions()
    settings.intra_op_num_threads = threads
    return ort.InferenceSession(str(graph), settings, providers=["CPUExecutionProvider"])


def fixture(split: Path, plan):
    """Run the public acoustic graph once per seed. Only seed 1234 has a PyTorch reference."""
    import torch

    torch.set_num_threads(1)
    root = outside_checkout(Path(os.environ["KAFKA_SOVITS_FIXTURES"]))
    data = json.loads((root / "lines.json").read_bytes())
    if (hashlib.sha256(str(data["prompt"]).encode("ascii")).hexdigest() != PUBLIC_PROMPT
            or data["source"] != "tools/export_sovits_onnx.py --fixtures" or data["seed"] != 1234):
        raise ValueError("use the public parity fixture")
    line = data["lines"][0]
    frames = 2 * len(line["semantic"])
    if frames != 190:
        raise ValueError("expected the 95-token fixture")
    ge = np.fromfile(root / "ge.f32", dtype="<f4").reshape(1, 1024, 1)
    voice = session(split / "speaker.onnx", 1).run(None, {"ge": ge})
    phones = np.array([line["ids"]], dtype=np.int64)
    text = session(split / "language.onnx", 1).run(None, {"phones": phones})
    acoustic = session(split / "acoustic.onnx", 1)
    latents = {}
    for seed in sorted({spec[0] for spec in plan.values()}):
        torch.manual_seed(seed)
        noise = torch.randn(1, 192, frames).numpy()
        values = [np.array([line["semantic"]], dtype=np.int64), noise, np.array(0.5, np.float32),
                  *voice[:-1], *text]
        feed = {p.name: v for p, v in zip(acoustic.get_inputs(), values, strict=True)}
        z, = acoustic.run(None, feed)
        for key, (which, offset, count, skip, hold) in plan.items():
            if seed == which:
                block = np.ascontiguousarray(z[:, :, offset:offset + count])
                latents[key] = (block, voice[-1], np.array([skip, hold], dtype=np.int64))
    return latents, np.fromfile(root / "line0.f32", dtype="<f4")


def peak():
    with Path("/proc/self/status").open() as f:
        return next(int(s.split()[1]) / 1024 for s in f if s.startswith("VmHWM:"))


def worker(connection, graph, latents, threads, cropped):
    before = time.perf_counter()
    model = session(graph, threads)
    connection.send({"load_ms": 1000 * (time.perf_counter() - before), "load_peak_mib": peak()})
    inputs = model.get_inputs()
    if cropped and (len(inputs) != 3 or inputs[2].name != "trim_frames"
                    or inputs[2].shape != [2] or inputs[2].type != "tensor(int64)"):
        raise ValueError("expected input trim_frames as two int64 values")
    feeds = {k: {p.name: v for p, v in zip(inputs, values if cropped else values[:2], strict=True)}
             for k, values in latents.items()}
    while True:
        key = connection.recv()
        if key is None:
            return
        feed = feeds[key]
        cpu = time.process_time_ns()
        start = time.perf_counter_ns()
        result, = model.run(None, feed)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        work = (time.process_time_ns() - cpu) / 1e6
        z, _, (skip, hold) = latents[key]
        frames = z.shape[-1]
        if not cropped:
            # Charge the control for synthesis only. Slice after stopping the timer.
            if result.shape != (1, 1, frames * 640):
                raise ValueError("wrong waveform size")
            result = result[:, :, skip * 640:(frames - hold) * 640]
        if result.shape != (1, 1, (frames - skip - hold) * 640):
            raise ValueError("wrong retained sample count")
        connection.send((elapsed, work, peak(), result.ravel()))


@contextmanager
def connected(graph, latents, threads, cropped):
    # Fresh processes keep the two arenas and the acoustic setup out of each other's peak.
    context = get_context("spawn")
    pipe, child = context.Pipe()
    process = context.Process(target=worker, args=(child, graph, latents, threads, cropped))
    process.start()
    child.close()
    try:
        yield pipe
    finally:
        try:
            if process.is_alive():
                pipe.send(None)
        except BrokenPipeError:
            pass
        pipe.close()
        process.join(10)
        if process.is_alive():
            process.terminate()
            process.join()
        if process.exitcode:
            raise RuntimeError("wave worker failed")


def compare(a, b):
    if a.shape != b.shape or not (np.isfinite(a).all() and np.isfinite(b).all()):
        raise ValueError("invalid waveform")
    maximum = float(np.max(np.abs(a - b)))
    rms = float(np.linalg.norm(a - b) / max(np.linalg.norm(a), 1e-9))
    if maximum >= TOLERANCE:
        raise ValueError(f"waveform drift {maximum}")
    return {"max_abs": maximum, "relative_rms": rms}


def bench(graphs, latents, reference, threads, rounds, trim):
    windows = [key for key in latents if isinstance(key, int)]
    timing = {name: {n: [] for n in windows} for name in graphs}
    report = {"threads": threads, "checks": {}, "warm": timing, "startup": {}}
    with ExitStack() as stack:
        pipes = {}
        for name, graph in graphs.items():
            pipes[name] = stack.enter_context(connected(graph, latents, threads, trim and name == "candidate"))
            report["startup"][name] = pipes[name].recv()
        # A full take first checks the public reference. Also check short and mid-line windows.
        for key in latents:
            samples = []
            for name, pipe in pipes.items():
                pipe.send(key)
                elapsed, _, _, result = pipe.recv()
                if key == "full":
                    report["startup"][name]["first_full_ms"] = elapsed
                    report["startup"][name]["pytorch"] = compare(reference, result)
                samples.append(result)
            report["checks"][key] = compare(*samples)
        for _ in range(rounds):
            for key in windows:
                samples = []
                for name, pipe in pipes.items():
                    pipe.send(key)
                    elapsed, work, rss, result = pipe.recv()
                    samples.append(result)
                    timing[name][key].append((elapsed, work, rss))
                compare(*samples)
    report["paired"] = {}
    for count in windows:
        pairs = list(zip(timing["baseline"][count], timing["candidate"][count], strict=True))
        report["paired"][count] = {
            "candidate_wall_wins": sum(b[0] < a[0] for a, b in pairs),
            "median_wall_reduction": rank([1.0 - b[0] / a[0] for a, b in pairs], 50),
        }
    for arm in timing.values():
        for count, values in arm.items():
            elapsed, work, rss = zip(*values)
            arm[count] = {"n": len(values), "peak_mib_including_full": max(rss)}
            if len(values) > 1:
                cut = len(values) // 2
                arm[count]["half_medians_ms"] = [rank(group, 50) for group in (elapsed[:cut], elapsed[cut:])]
            for metric, points in (("wall_ms", elapsed), ("cpu_ms", work)):
                arm[count][metric] = [rank(points, p) for p in (50, 95)]
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--threads", nargs="+", default=[1, 2], type=int, choices=range(1, 5))
    parser.add_argument("--rounds", type=int, default=20, choices=range(1, 101))
    parser.add_argument("--trim", action="store_true", help="candidate accepts trim_frames")
    args = parser.parse_args()
    plan = TRIMMED if args.trim else LAYOUT
    split = outside_checkout(Path(os.environ["SPEECH_GRAPHS"]))
    candidate = outside_checkout(args.candidate)
    hashes = verify(["pipeline"], "fp32")
    for key in ("speaker", "language", "acoustic"):
        if sha(candidate / f"{key}.onnx") != hashes[key]:
            raise ValueError("unexpected changes outside the generator")
    graphs = {"baseline": split / "wave.onnx", "candidate": candidate / "wave.onnx"}
    metadata = {"ort": ort.__version__, "affinity": sorted(os.sched_getaffinity(0)),
                "sha256": {key: sha(graph) for key, graph in graphs.items()}}
    if len(set(metadata["sha256"].values())) != 2:
        raise ValueError("expected distinct wave graphs")
    metadata["cases"] = plan
    latents, reference = fixture(split, plan)
    print(json.dumps(metadata), flush=True)
    for threads in args.threads:
        print(json.dumps(bench(graphs, latents, reference, threads, args.rounds, args.trim)), flush=True)


if __name__ == "__main__":
    main()
