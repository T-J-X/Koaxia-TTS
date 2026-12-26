"""Split a verified public V2 Pro decoder without editing the export or baking in a voice.

The dependencies of each tensor determine whether it is constant for a voice,
a sentence, or a window. Only the final split (immediately before upsampling)
depends on a layer name. Refuse unfamiliar layouts and verify all four parts
against the original graph before publishing the directory.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import tempfile
from pathlib import Path


def outside_checkout(path: Path) -> Path:
    path = path.resolve()
    if any((p / "tools/make_kit.sh").is_file() or (p / ".git/HEAD").is_file() or
           (p / ".git").is_file() for p in (path, *path.parents)):
        raise ValueError("use a scratch path outside any checkout")
    return path


def boundaries(graph):
    """Find each conditioning value at its first use by a changing tensor."""
    deps = {x.name: {x.name} for x in graph.input}
    if set(deps) != {"codes", "ge", "phones", "noise", "noise_scale"}:
        raise ValueError("expected a V2 Pro decoder")
    by_source = {"ge": [], "phones": []}
    latent = []
    for node in graph.node:
        inputs = [deps.get(x, set()) for x in node.input]
        downstream = set().union(*inputs)
        for name in node.output:
            deps[name] = downstream
        for name, origins in zip(node.input, inputs):
            for source, cut in by_source.items():
                if origins == {source} and downstream != origins and name not in cut:
                    cut.append(name)
        if node.name == "/dec/conv_pre/Conv":
            latent.append(node.input[0])
    if (len(latent), len(by_source["ge"]), len(by_source["phones"])) != (1, 18, 2):
        raise ValueError("unfamiliar V2 Pro conditioning layout")
    return by_source["ge"], by_source["phones"], latent[0]


def split(source: Path, dest: Path) -> None:
    import onnx

    graph = onnx.load(source, load_external_data=False)
    if any(x.external_data for x in graph.graph.initializer):
        raise ValueError("expected the self-contained decoder")
    onnx.checker.check_model(graph)
    voice, text, latent = boundaries(graph.graph)
    extractor = onnx.utils.Extractor(onnx.shape_inference.infer_shapes(graph))
    for name, ins, outs in (
        ("speaker", ["ge"], voice),
        ("language", ["phones"], text),
        ("acoustic", ["codes", "noise", "noise_scale", *voice[:-1], *text], [latent]),
        ("wave", [latent, voice[-1]], ["audio"]),
    ):
        part = extractor.extract_model(ins, outs)
        onnx.checker.check_model(part)
        onnx.save(part, dest / f"{name}.onnx")


def verify(source: Path, dest: Path) -> float:
    """Probe different sizes with the same voice and the same noise on both paths."""
    import numpy as np
    import onnxruntime as ort

    rng = np.random.default_rng(1234)
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1

    def session(path):
        return ort.InferenceSession(str(path), opts, providers=["CPUExecutionProvider"])

    whole = session(source)
    speaker, language, acoustic, wave = (session(dest / f"{x}.onnx") for x in
                                         ("speaker", "language", "acoustic", "wave"))
    ge = rng.normal(0, 0.25, (1, 1024, 1)).astype(np.float32)
    voice = speaker.run(None, {"ge": ge})
    largest = 0.0
    for tokens, count in ((12, 19), (53, 90), (122, 49), (15, 19)):
        phones = rng.integers(0, 150, (1, count), dtype=np.int64)
        cond = language.run(None, {"phones": phones})
        frames = int(tokens * 2 / 0.95) + 1
        feed = {"codes": rng.integers(0, 1024, (1, tokens), dtype=np.int64),
                "noise": rng.standard_normal((1, 192, frames), dtype=np.float32),
                "noise_scale": np.array(0.5, dtype=np.float32)}
        ref, = whole.run(None, dict(feed, ge=ge, phones=phones))
        ctx = [*voice[:-1], *cond]
        feed.update({x.name: v for x, v in zip(acoustic.get_inputs()[3:], ctx, strict=True)})
        z, = acoustic.run(None, feed)
        made, = wave.run(None, {x.name: v for x, v in zip(wave.get_inputs(), [z, voice[-1]], strict=True)})
        if ref.shape != made.shape or made.size != frames * 640:
            raise ValueError("wrong sample count")
        error = float(np.max(np.abs(made - ref)))
        if not np.isfinite(error) or error >= 5e-3:
            raise ValueError(f"split graph drift {error}")
        largest = max(largest, error)
    return largest


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("export", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    folder = outside_checkout(args.export)
    dest = outside_checkout(args.destination)
    if dest.exists():
        raise ValueError("choose a fresh output directory")
    cfg = json.loads((folder / "sovits-onnx.json").read_bytes())
    if (cfg["format"], cfg["version"], cfg["gin_channels"], cfg["inter_channels"]) != (2, "v2Pro", 1024, 192):
        raise ValueError("only format 2 V2 Pro is supported")
    model = folder / "vits.onnx"
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        stage = Path(tmp) / "verified"
        stage.mkdir()
        split(model, stage)
        error = verify(model, stage)
        with model.open("rb") as f:
            digest = hashlib.file_digest(f, "sha256").hexdigest()
        (stage / "source.sha256").write_text(digest + "\n", encoding="ascii")
        stage.rename(dest)
    print(f"4 probes passed, max |sample error| = {error:.6g}")


if __name__ == "__main__":
    main()
