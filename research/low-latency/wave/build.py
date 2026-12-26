"""Build the optional FP32 CPU layout from a verified public V2 Pro split.

Set KAFKA_SOVITS_MODEL and SPEECH_GRAPHS to the export and original split.
Use a fresh scratch directory. Only wave.onnx changes.
"""

from __future__ import annotations

import argparse
from collections import Counter
import os
from pathlib import Path
import shutil
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import measure
import prepare


def expand(model):
    """Lift NCW to NC1W throughout the generator. Leave its public interface as NCW."""
    import onnx
    from onnx import helper

    graph = model.graph
    kinds = Counter(n.op_type for n in graph.node)
    if (len(model.opset_import) != 1 or model.opset_import[0].domain
            or not 17 <= model.opset_import[0].version <= 20
            or any(n.domain for n in graph.node)
            or kinds != {"Conv": 92, "ConvTranspose": 5, "LeakyRelu": 86, "Add": 56,
                         "Constant": 5, "Div": 5, "Tanh": 1, "Cast": 1}):
        raise ValueError("expected the V2 Pro waveform generator")
    if ([v.name for v in graph.output] != ["audio"] or len(graph.input) != 2
            or any(len(v.type.tensor_type.shape.dim) != 3 or v.type.tensor_type.elem_type != onnx.TensorProto.FLOAT
                   for v in (*graph.input, *graph.output))):
        raise ValueError("expected two NCW inputs and one NCW audio output")
    weights = {x.name: x for x in graph.initializer}
    if any(x.external_data for x in weights.values()):
        raise ValueError("expected self-contained weights")
    onnx.checker.check_model(model)
    nodes = list(graph.node)
    del graph.node[:]
    # Cached shape inferences have rank three. Infer again from the lifted graph.
    del graph.value_info[:]
    axis = "height_axis"
    graph.initializer.append(helper.make_tensor(axis, onnx.TensorProto.INT64, [1], [2]))
    expanded = {v.name: v.name + "_in" for v in graph.input}
    for source, dest in expanded.items():
        graph.node.append(helper.make_node("Unsqueeze", [source, axis], [dest], name=dest))
    for node in nodes:
        for i, source in enumerate(node.input):
            if source in expanded:
                node.input[i] = expanded[source]
        if node.output[0] == "audio":
            node.output[0] = "audio_out"
        if node.op_type in ("Conv", "ConvTranspose"):
            weight = weights.get(node.input[1])
            if weight is None or len(weight.dims) != 3 or weight.data_type != onnx.TensorProto.FLOAT:
                raise ValueError("expected distinct three-dimensional FP32 kernels")
            # [out, in, K] or [in, out, K] becomes [*, *, 1, K] without moving bytes.
            weight.dims.insert(2, 1)
            for attr in node.attribute:
                if attr.name in ("dilations", "strides", "kernel_shape") and len(attr.ints) == 1:
                    attr.ints.insert(0, 1)
                elif attr.name == "pads" and len(attr.ints) == 2:
                    attr.ints[:] = [0, attr.ints[0], 0, attr.ints[1]]
                elif attr.name != "group":
                    raise ValueError("unexpected 1-D convolution attribute")
        graph.node.append(node)
    graph.node.append(helper.make_node("Squeeze", ["audio_out", axis], ["audio"], name="audio_squeeze"))
    onnx.checker.check_model(model, full_check=True)


def build(destination: Path, trim: bool = False, stages: tuple[int, ...] = ()) -> None:
    import onnx

    source = prepare.outside_checkout(Path(os.environ["SPEECH_GRAPHS"]))
    export = prepare.outside_checkout(Path(os.environ["KAFKA_SOVITS_MODEL"]))
    dest = prepare.outside_checkout(destination)
    if dest.exists():
        raise ValueError("choose a fresh output directory")
    hashes = measure.verify(["pipeline"], "fp32")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        stage = Path(tmp) / "verified"
        stage.mkdir()
        for name in ("speaker.onnx", "language.onnx", "acoustic.onnx", "source.sha256"):
            shutil.copyfile(source / name, stage / name)
        model = onnx.load(source / "wave.onnx", load_external_data=False)
        expand(model)
        onnx.save(model, stage / "wave.onnx")
        del model
        error = prepare.verify(export / "vits.onnx", stage)
        if trim or stages:
            from crop import add_trims, verify_crop

            full = Path(tmp) / "full.onnx"
            (stage / "wave.onnx").rename(full)
            model = onnx.load(full)
            add_trims(model)
            if stages:
                from spectral import factor

                factor(model, stages)
            onnx.save(model, stage / "wave.onnx")
            del model
            count, drift = verify_crop(full, stage / "wave.onnx")
            print(f"{count} trim probes passed, max |sample error| = {drift:.6g}")
        digest = measure.sha(stage / "wave.onnx")
        stage.rename(dest)
    print(f"4 probes passed, max |sample error| = {error:.6g}")
    print(f"wave sha256 {hashes['wave']} -> {digest}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--trim", action="store_true", help="also crop unused context inside the CPU generator")
    spectral = parser.add_mutually_exclusive_group()
    spectral.add_argument("--spectral", dest="stages", action="store_const", const=(0, 1),
                          help="crop and factor wide convolutions in stages 0 and 1")
    spectral.add_argument("--spectral-stage1", dest="stages", action="store_const", const=(1,),
                          help="crop and factor stage 1 only for comparison")
    args = parser.parse_args()
    build(args.destination, args.trim, args.stages or ())
