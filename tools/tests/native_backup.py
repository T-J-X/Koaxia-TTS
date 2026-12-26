"""Check --backup-voice, time supervisor rescues or compare test app scheduling."""

import argparse
import datetime
import hashlib
import json
import os
import platform
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from pathlib import Path
from time import perf_counter_ns


MODEL = Path("piper/en_US-kafka-medium.onnx")
CHECKOUT = Path(__file__).resolve().parents[2]


def stage(root, app, phonemes, runtime):
    exe = root / "Koaxia TTS.exe"
    shutil.copy2(app, exe)
    for name in (("onnxruntime.dll", "DirectML.dll") if os.name == "nt" else ("libonnxruntime.so",)):
        shutil.copy2(runtime / name, root / name)
    helper = "koaxia-phonemes.exe" if os.name == "nt" else "koaxia-phonemes"
    folder = root / "phonemes"
    folder.mkdir()
    shutil.copy2(phonemes / helper, folder / helper)
    shutil.copytree(phonemes / "espeak-ng-data", folder / "espeak-ng-data")
    (root / MODEL).parent.mkdir()
    for name in (MODEL, MODEL.with_suffix(".onnx.json")):
        shutil.copy2(CHECKOUT / name, root / name)
    return exe


def frame(pipe):
    header = pipe.read(4)
    if len(header) != 4:
        raise AssertionError("worker closed before the next frame")
    length, = struct.unpack("<I", header)
    if length > 24_000:  # 500 ms at 24 kHz and 16 bits. Status messages are much smaller.
        raise AssertionError(f"unexpected frame length {length}")
    data = pipe.read(length)
    if len(data) != length:
        raise AssertionError("worker stopped inside a frame")
    return data


def line(worker, number, text, hurry=False, timed=False):
    request = json.dumps({"id": number, "text": text, "speed": 1.0, "hurry": hurry}).encode() + b"\n"
    pcm = bytearray()
    samples = 0
    sound = None
    sent = perf_counter_ns()
    worker.stdin.write(request)
    worker.stdin.flush()
    while data := frame(worker.stdout):
        if len(data) % 2:
            raise AssertionError("incomplete 16-bit sample")
        if sound is None and any(data):
            sound = perf_counter_ns()
        samples += len(data) // 2
        if timed:
            pcm.extend(data)
    status = json.loads(frame(worker.stdout))
    end = perf_counter_ns()
    if "\0" in text:
        if samples or status.get("ok") is not False or "null" not in status.get("error", "").lower():
            raise AssertionError(f"bad line produced {samples} samples and {status}")
    elif sound is None or samples < 2400 or status != {"ok": True, "samples": samples}:
        raise AssertionError(f"expected sound, received {samples} samples and {status}")
    elif timed:
        return {"sent": sent, "sound": sound - sent, "end": end - sent}, pcm
    else:
        print(f"Line {number} returned {samples} samples of nonzero PCM")


@contextmanager
def backup_child(exe, model, success=True, mode=None):
    argv = [exe, "--backup-voice", "--piper", model]
    env = dict(os.environ, PATH="", ORT_DYLIB_PATH="unused", ESPEAK_DATA_PATH="unused")
    if mode:
        key = "KAFKA_TTS_TEST_BACKUP_SPIN"
        env.pop(key, None)
        if mode != "default":
            env[key] = mode
    start = perf_counter_ns()
    with subprocess.Popen(argv, cwd=exe.parent, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        timer = threading.Timer(240 if mode else 180, worker.kill)
        timer.start()
        try:
            yield worker, start
            worker.stdin.close()
            code = worker.wait(timeout=15)
            if code != (0 if success else 1) or worker.stdout.read(1):
                raise AssertionError(f"unexpected output or exit code {code} after EOF")
        finally:
            timer.cancel()
            if worker.poll() is None:
                worker.kill()


def ready(worker):
    hello = json.loads(frame(worker.stdout))
    if hello != {"state": "ready"}:
        raise AssertionError(f"unexpected greeting {hello}")
    return perf_counter_ns()


def check(exe, model, success):
    with backup_child(exe, model, success) as (worker, _):
        if success:
            ready(worker)
            line(worker, 1, "Welcome back.")
            line(worker, 2, "bad\0line")
            line(worker, 3, "The gate is open and the road ahead of us is clear. Follow me!", hurry=True)
        else:
            hello = json.loads(frame(worker.stdout))
            if hello.get("state") != "error" or not hello.get("error"):
                raise AssertionError(f"worker accepted a model outside its install: {hello}")


def release_test():
    # Run the release integration test from the staged kit. Its children inherit
    # an empty PATH, while Cargo itself keeps the build environment.
    name = "native_backup_latency"
    result = subprocess.run(
        ["cargo", "test", "--release", "--locked", "-p", "kafka_app_core",
         "--test", name, "--no-run", "--message-format=json-render-diagnostics"],
        cwd=CHECKOUT / "app", check=True, stdout=subprocess.PIPE,
    )
    targets = []
    for line in result.stdout.splitlines():
        row = json.loads(line)
        if row["reason"] == "compiler-artifact" and row["target"]["name"] == name and row["executable"]:
            targets.append(Path(row["executable"]))
    target, = targets
    return target.resolve(strict=True)


def spread(rows, key):
    values = sorted(row[key] / 1e6 for row in rows)
    p95 = values[(95 * len(values) + 99) // 100 - 1]
    return f"{statistics.median(values):.1f} / {p95:.1f}"


def report(data, runtime, stalled):
    # Check nanoseconds before rounding anything for display. No trial is
    # retried, discarded or replaced with a warm-up or idle observation.
    loaded = data["loaded"]
    limit = 1_200_000_000
    overlap = sum(r["overlap"] > 0 for r in loaded)
    ahead = sum(r["before_ready"] for r in loaded)
    within = sum(r["sound"] <= limit for r in loaded)
    passed = len(loaded) == overlap == 100 and within >= 95
    date = datetime.datetime.now(datetime.timezone.utc).date()
    cores = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
    with runtime.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()[:16]
    lines = [
        "### B3.4 native backup rescue",
        "",
        f"[measured] {date} UTC, {platform.system()} {platform.machine()}, "
        f"{cores} logical CPUs, release supervisor, CPU FP32, two inference threads, public backup, "
        f"rate 0, ORT SHA-256 prefix `{digest}`.",
        "The six lines from `app/sovits/tests/data/lines.txt` cycle in order. The test primary resets every request. "
        "Times start at the POST on an open loopback socket and include the reset, handover and real backup audio.",
        f"Fresh backup process to ready including warm-up took {data['cold']/1e6:.1f} ms. "
        f"The first rescue after ready took {data['warm'][0]['sound']/1e6:.1f} ms to sound.",
        "",
        "Median / p95 in ms. The first sound requires a complete frame with nonzero PCM. "
        "Full RTT includes the line end and EOF. Each reply also needs 200 ms of PCM and at least one "
        "sample above 64 counts in magnitude.",
        "",
        "| Condition | Lines | Header RTT | First sound | Full RTT | Within 1200 ms |",
        "|---|---:|---:|---:|---:|---:|",
    ]
    cases = [("Warm-up", data["warm"]), ("Idle", data["idle"]),
             ("One busy CPU thread", data["pressure"]), ("Fresh Piper load", loaded)]
    # Show where the misses are. These are the same 100 measured rescues.
    cases.extend((f"Fresh Piper load, line {i + 1}", loaded[i::6]) for i in range(6))
    if data["sovits"]:
        cases.append(("Public SoVITS CPU load", [data["sovits"]]))
    for title, rows in cases:
        lines.append(f"| {title} | {len(rows)} | {spread(rows, 'headers')} | {spread(rows, 'sound')} | "
                     f"{spread(rows, 'end')} | {sum(r['sound'] <= limit for r in rows)} |")
    lines.extend([
        "",
        "Each of the 100 trials starts another native Piper process, loads its own ONNX session and warms up. "
        f"Load to ready took {spread(loaded, 'load')} ms. "
        f"{overlap}/100 loads overlapped the wait from backup header to sound "
        f"({spread(loaded, 'overlap')} ms). In {ahead}/100 trials sound arrived by the time the other voice reported ready.",
        "",
        f"First frame above 64 counts on those same loaded lines, median / p95 {spread(loaded, 'signal')} ms. "
        f"{sum(r['signal'] <= limit for r in loaded)}/100 reached that signal within 1200 ms.",
        "",
        f"**{'Pass' if passed else 'Fail'}** with {within}/100 within 1200 ms. "
        "[code] This check requires 95/100 on time and 100/100 verified overlaps.",
        "This measures delivery to a test client. SAPI playback and the owner's listening comparison remain open.",
    ])
    if data["sovits"]:
        row = data["sovits"]
        lines.append(f"Separate public SoVITS diagnostic (25 ms health polling) took {row['load']/1e6:.1f} ms "
                     f"to load, overlapping {row['overlap']/1e6:.1f} ms from backup header to sound.")
    else:
        lines.append("The competing model in this run was Piper. SoVITS load was untested.")
    if not (stalled["budget"] == 4_800_000_000 <= stalled["headers"] <= stalled["sound"]
            <= stalled["signal"] <= stalled["end"]):
        raise AssertionError("invalid stall timings")
    room = 6_000_000_000 - stalled["signal"]
    lines.extend([
        "",
        "### Separate full wait for a stalled primary",
        "",
        "One fresh supervisor, a warm backup and no competing load. The primary was set to wait 20 s "
        "after its headers. The same request clock includes the entire primary wait.",
        f"First line, in ms from send. Budget {stalled['budget']/1e6:.1f}, backup header {stalled['headers']/1e6:.1f}, "
        f"first nonzero PCM {stalled['sound']/1e6:.1f}, first frame above 64 counts {stalled['signal']/1e6:.1f}, "
        f"end {stalled['end']/1e6:.1f}. Margin from the stronger frame to 6 s was {room/1e6:+.1f} ms.",
        "This test client starts its clock after connecting. It excludes SAPI and connection setup. "
        "The bridge can accept an earlier sample, even zero, and checks its deadline while waiting.",
        "This single diagnostic is outside the 100 reset trials. Investigate any negative margin before release.",
    ])
    if room < 0:
        lines.append("**The stronger signal arrived after six seconds on the stalled line.**")
    text = "\n".join(lines) + "\n"
    print(text, flush=True)
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a", encoding="utf-8") as summary:
            summary.write(text)
    if not passed:
        raise AssertionError("B3.4 rescue timing or load overlap failed")


def latency(root, sovits):
    test = release_test()
    state = root / "state"
    state.mkdir()
    env = dict(os.environ, PATH="", ORT_DYLIB_PATH="unused", ESPEAK_DATA_PATH="unused",
               LOCALAPPDATA=str(state), USERPROFILE=str(state), HOME=str(state),
               BACKUP_BENCH_PYTHON=sys.executable, KAFKA_TTS_FAKE_WORKER="reset")
    env.pop("BACKUP_BENCH_SOVITS", None)
    if sovits:
        env["BACKUP_BENCH_SOVITS"] = str(sovits.resolve(strict=True))
    subprocess.run([test, "--ignored", "--exact", "native_backup_latency", "--nocapture"],
                   cwd=root, env=env, check=True, timeout=900)
    # A single full wait on the unmodified deadline, in a fresh supervisor.
    env["KAFKA_TTS_FAKE_WORKER"] = "stalled:20"
    subprocess.run([test, "--ignored", "--exact", "native_backup_stall", "--nocapture"],
                   cwd=root, env=env, check=True, timeout=130)
    report(json.loads((root / "latency.json").read_bytes()),
           root / ("onnxruntime.dll" if os.name == "nt" else "libonnxruntime.so"),
           json.loads((root / "stall.json").read_bytes()))


def seed_test_copy(model):
    # An unseeded Piper graph draws different noise in every process.
    import onnx

    if model.samefile(CHECKOUT / MODEL):
        raise AssertionError("expected an independent copy of the backup model")
    graph = onnx.load(model, load_external_data=False)
    noise = [node for node in graph.graph.node if node.op_type == "RandomNormalLike"]
    if len(noise) != 2 or any(a.name == "seed" for node in noise for a in node.attribute):
        raise AssertionError("expected two unseeded noise sources")
    for seed, node in enumerate(noise, 1234):
        node.attribute.append(onnx.helper.make_attribute("seed", float(seed)))
    onnx.save_model(graph, model)


def schedule_trial(exe, mode, voice, number, text, pool):
    # Read readiness concurrently. Reading after the line would assume overlap.
    with backup_child(exe, exe.parent / MODEL, mode=mode) as (loader, start):
        greeting = pool.submit(ready, loader)
        row, pcm = line(voice, number, text, hurry=True, timed=True)
        loaded = greeting.result(timeout=30)
        row["load"] = loaded - start
        row["overlap"] = max(0, min(loaded - row["sent"], row["sound"]))
        return row, pcm


def scheduling(exe):
    model = exe.parent / MODEL
    # Reject an ordinary build instead of comparing two identical defaults.
    with backup_child(exe, model, success=False, mode="invalid") as (probe, _):
        if json.loads(frame(probe.stdout)) != {"state": "error", "error": "invalid backup scheduling test"}:
            raise AssertionError("--scheduling needs the test-hooks executable")
    seed_test_copy(model)
    texts = (CHECKOUT / "app/sovits/tests/data/lines.txt").read_text(encoding="utf-8").splitlines()
    if len(texts) != 6:
        raise AssertionError("expected the six rescue lines")
    cold = {"default": [], "off": []}
    idle, busy = [], []
    # Swap process startup and speaking order for each text on the second pass.
    for modes in (("default", "off"), ("off", "default")):
        scheduling_pass(exe, modes, texts, cold, idle, busy)
    scheduling_report(cold, idle, busy)


def scheduling_pass(exe, modes, texts, cold, idle, busy):
    voices = {}
    with ExitStack() as stack, ThreadPoolExecutor(max_workers=1) as pool:
        for mode in modes:
            voice, start = stack.enter_context(backup_child(exe, exe.parent / MODEL, mode=mode))
            cold[mode].append((ready(voice) - start) / 1e6)
            voices[mode] = voice
        # The children get the same warm-up, text, noise streams and request order.
        for cycle, rows in enumerate((idle, busy)):
            for i, text in enumerate(texts):
                number = cycle * len(texts) + i + 1
                pair, audio = {}, {}
                for mode in (modes if i % 2 == 0 else reversed(modes)):
                    if cycle:
                        pair[mode], audio[mode] = schedule_trial(exe, mode, voices[mode], number, text, pool)
                    else:
                        pair[mode], audio[mode] = line(voices[mode], number, text, hurry=True, timed=True)
                if audio["default"] != audio["off"]:
                    raise AssertionError(f"PCM differed on request {number}, line {i + 1}, order {modes}")
                rows.append(pair)


def scheduling_report(cold, idle, busy):
    cores = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else os.cpu_count()
    lines = [
        "### Backup CPU scheduling diagnostic (test app)",
        "",
        f"{platform.system()}, {cores} logical CPUs, two inference threads per process. "
        f"All {len(idle) + len(busy)} pairs matched byte for byte with noise seeds 1234 and 1235 in the test copy. "
        "Two passes reversed the startup and speaking order for each line. "
        "Each competing Piper load used the same setting as the speaking child.",
        f"Startup through warm-up to ready took {cold['default'][0]:.1f} and {cold['default'][1]:.1f} ms by default "
        f"and {cold['off'][0]:.1f} and {cold['off'][1]:.1f} ms with intra-op spinning off.",
        "",
        "Median / p95 in ms from the request on the worker pipe to the first complete nonzero PCM frame "
        "and final status. Timing is descriptive. The release supervisor check runs separately.",
        "",
        "| Condition | Spinning | Lines | First sound | Full RTT | Load to ready | Overlap to sound |",
        "|---|---|---:|---:|---:|---:|---:|",
    ]
    for label, pairs in (("Idle", idle), ("Fresh Piper load", busy)):
        for mode in ("default", "off"):
            rows = [pair[mode] for pair in pairs]
            load = spread(rows, "load") if pairs is busy else "-"
            overlap = spread(rows, "overlap") if pairs is busy else "-"
            lines.append(f"| {label} | {mode} | {len(rows)} | {spread(rows, 'sound')} | "
                         f"{spread(rows, 'end')} | {load} | {overlap} |")
    both = sum(all(row["overlap"] > 0 for row in pair.values()) for pair in busy)
    full = sum(all(row["overlap"] == row["sound"] for row in pair.values()) for pair in busy)
    lines.extend(["", f"Both loads overlapped the wait for sound in {both}/{len(busy)} pairs. "
                  f"Both lasted through first sound in {full}/{len(busy)} pairs."])
    for label, pairs in (("Idle", idle), ("Loaded", busy)):
        diff = [pair["default"]["sound"] - pair["off"]["sound"] for pair in pairs]
        lines.append(f"{label} paired median first sound (default minus off) was {statistics.median(diff)/1e6:+.1f} ms.")
    text = "\n".join(lines) + "\n"
    print(text, flush=True)
    if path := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(path, "a", encoding="utf-8") as summary:
            summary.write(text)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("app", "phonemes", "runtime"):
        parser.add_argument("--" + name, type=Path, required=True)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--latency", action="store_true", help="run the supervisor rescue benchmark")
    mode.add_argument("--scheduling", action="store_true", help="compare paired backup CPU settings in the test app")
    parser.add_argument("--sovits", type=Path, help="also try one load of the public kit's SoVITS folder")
    args = parser.parse_args()
    if args.sovits and not args.latency:
        parser.error("--sovits requires --latency")
    with tempfile.TemporaryDirectory(prefix="Koaxia backup (音) ") as work:
        root = Path(work).resolve()
        exe = stage(root, args.app, args.phonemes, args.runtime)
        if args.latency:
            latency(root, args.sovits)
            return
        if args.scheduling:
            scheduling(exe)
            return
        check(exe, root / MODEL, success=True)
        check(exe, CHECKOUT / MODEL, success=False)
    print("Native backup voice passed with an empty PATH")


if __name__ == "__main__":
    main()
