"""Check window seams while holding the entire public latent sequence fixed."""

import argparse
import json
import os
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort

from benchmark import LAYOUT, TOLERANCE, compare, fixture, session
from crop import support
from measure import sha, verify
from prepare import outside_checkout

STRIDE = 640
# Same emitted boundaries in both comparisons. The inputs overlap, outputs do not.
CUTS = (0, 16, 33, 57, 82, 114, 145, 172, 190)


def render(model, z, voice, start, stop, past, future):
    first, end = max(0, start - past), min(z.shape[2], stop + future)
    left, right = start - first, end - stop
    values = (np.ascontiguousarray(z[:, :, first:end]), voice)
    inputs = model.get_inputs()
    if len(inputs) == 3:
        if inputs[2].name != "trim_frames" or inputs[2].type != "tensor(int64)" or inputs[2].shape != [2]:
            raise ValueError("unexpected crop input")
        values += (np.array([left, right], dtype=np.int64),)
    y, = model.run(None, {arg.name: val for arg, val in zip(inputs, values, strict=True)})
    if len(inputs) == 2:
        y = y[:, :, left * STRIDE:(end - first - right) * STRIDE]
    if y.shape != (1, 1, (stop - start) * STRIDE) or not np.isfinite(y).all():
        raise ValueError("invalid waveform")
    return y.ravel()


def probe(graph, z, voice, pytorch, radius):
    model = session(graph, 1)
    whole = render(model, z, voice, 0, CUTS[-1], 0, 0)
    report = {"sha256": sha(graph), "whole_vs_pytorch": compare(pytorch, whole)}
    joins = np.array(CUTS[1:-1]) * STRIDE
    for past, future in ((8, 3), (radius, radius)):
        pieces = [render(model, z, voice, a, b, past, future) for a, b in zip(CUTS, CUTS[1:])]
        error = np.concatenate(pieces) - whole
        # Subtract the reference slope so real high-frequency speech is not
        # counted as a join artifact. These are pre-resample 32 kHz samples.
        jumps = np.abs(error[joins] - error[joins - 1])
        maximum = float(np.max(np.abs(error)))
        report[f"{past}/{future}"] = {
            "max_abs": maximum,
            "relative_rms": float(np.linalg.norm(error) / np.linalg.norm(whole)),
            "max_jump_error": float(jumps.max()),
            "jumps_over_tolerance": int(np.sum(jumps >= TOLERANCE)),
        }
        if past == future == radius and maximum >= TOLERANCE:
            raise ValueError(f"full-context waveform drift {maximum}")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--trim", type=Path, help="also test the lifted and cropped graph directory")
    args = parser.parse_args()
    split = outside_checkout(Path(os.environ["SPEECH_GRAPHS"]))
    hashes = verify(["pipeline"], "fp32")
    graph = split / "wave.onnx"
    _, radius = support(onnx.load(graph, load_external_data=False).graph)
    if radius != 11:
        raise ValueError("unexpected latent context")
    latents, pytorch = fixture(split, {"full": LAYOUT["full"]})
    z, voice, _ = latents["full"]
    report = {"ort": ort.__version__, "input_radius": radius, "joins": len(CUTS) - 2,
              "original": probe(graph, z, voice, pytorch, radius)}
    if args.trim:
        folder = outside_checkout(args.trim)
        if any(sha(folder / f"{part}.onnx") != hashes[part] for part in ("speaker", "language", "acoustic")):
            raise ValueError("mismatched model")
        report["trimmed"] = probe(folder / "wave.onnx", z, voice, pytorch, radius)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
