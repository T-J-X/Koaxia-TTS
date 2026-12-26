"""Check --backup-voice and its helper, or time the supervisor rescuing real lines."""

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
from pathlib import Path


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


def line(worker, number, text, hurry=False):
    request = {"id": number, "text": text, "speed": 1.0, "hurry": hurry}
    worker.stdin.write(json.dumps(request).encode() + b"\n")
    worker.stdin.flush()
    samples = 0
    nonzero = False
    while data := frame(worker.stdout):
        if len(data) % 2:
            raise AssertionError("incomplete 16-bit sample")
        samples += len(data) // 2
        nonzero |= any(data)
    status = json.loads(frame(worker.stdout))
    if "\0" in text:
        if samples or status.get("ok") is not False or "null" not in status.get("error", "").lower():
            raise AssertionError(f"bad line produced {samples} samples and {status}")
    elif not nonzero or samples < 2400 or status != {"ok": True, "samples": samples}:
        raise AssertionError(f"expected sound, received {samples} samples and {status}")
    else:
        print(f"Line {number} returned {samples} samples of nonzero PCM")


def check(exe, model, success):
    # Read ready before sending a line. Keep diagnostics off the protocol pipe.
    argv = [exe, "--backup-voice", "--piper", model]
    env = dict(os.environ, PATH="", ORT_DYLIB_PATH="unused", ESPEAK_DATA_PATH="unused")
    with subprocess.Popen(argv, cwd=exe.parent, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as worker:
        timer = threading.Timer(180, worker.kill)
        timer.start()
        try:
            hello = json.loads(frame(worker.stdout))
            if success:
                if hello != {"state": "ready"}:
                    raise AssertionError(f"unexpected greeting {hello}")
                line(worker, 1, "Welcome back.")
                line(worker, 2, "bad\0line")
                line(worker, 3, "The gate is open and the road ahead of us is clear. Follow me!", hurry=True)
            elif hello.get("state") != "error" or not hello.get("error"):
                raise AssertionError(f"worker accepted a model outside its install: {hello}")
            worker.stdin.close()
            code = worker.wait(timeout=15)
            if code != (0 if success else 1) or worker.stdout.read(1):
                raise AssertionError(f"unexpected output or exit code {code} after EOF")
        finally:
            timer.cancel()
            if worker.poll() is None:
                worker.kill()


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


def report(data, runtime):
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
        "Full RTT includes the line end and EOF.",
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
    report(json.loads((root / "latency.json").read_bytes()),
           root / ("onnxruntime.dll" if os.name == "nt" else "libonnxruntime.so"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("app", "phonemes", "runtime"):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--latency", action="store_true", help="run the supervisor rescue benchmark")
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
        check(exe, root / MODEL, success=True)
        check(exe, CHECKOUT / MODEL, success=False)
    print("Native backup voice passed with an empty PATH")


if __name__ == "__main__":
    main()
