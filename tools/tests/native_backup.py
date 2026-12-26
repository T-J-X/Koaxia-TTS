"""CI smoke test for the real --backup-voice process, including its private helper."""

import argparse
import json
import os
import shutil
import struct
import subprocess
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("app", "phonemes", "runtime"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="Koaxia backup (音) ") as work:
        root = Path(work).resolve()
        exe = stage(root, args.app, args.phonemes, args.runtime)
        check(exe, root / MODEL, success=True)
        check(exe, CHECKOUT / MODEL, success=False)
    print("Native backup voice passed with an empty PATH")


if __name__ == "__main__":
    main()
