"""Remove only context that cannot contribute to the requested PCM interval."""

from __future__ import annotations

import onnx
from onnx import helper


def support(graph):
    """Context in samples at each intermediate resolution.

    For stride s, kernel s + 2p and padding p, transposed convolution
    contributes to output m from inputs i with 0 <= m - i*s + p < s + 2p.
    Around a stride-aligned interval, r output positions need ceil((r+p)/s)
    input positions on each side. Parallel residual paths need the maximum.
    """
    if any(node.op_type not in {"Conv", "ConvTranspose", "Div", "LeakyRelu", "Add", "Constant",
                                 "Tanh", "Cast", "Unsqueeze", "Squeeze"} for node in graph.node):
        raise ValueError("compute receptive fields on the full original or lifted graph")
    needed = {"audio": 0}
    after_stage = {}
    for node in reversed(graph.node):
        output = node.output[0]
        radius = needed[output]
        if node.op_type == "Div":
            after_stage[output] = radius
        if node.op_type in ("Conv", "ConvTranspose"):
            attrs = {attr.name: list(attr.ints) for attr in node.attribute}
            pads = attrs["pads"]
            kernel = attrs["kernel_shape"][-1]
            dilation = attrs["dilations"][-1]
            stride = attrs["strides"][-1]
            pad = pads[-1]
            if pads not in ([pad, pad], [0, pad, 0, pad]) or stride <= 0:
                raise ValueError("expected symmetric width padding")
            if node.op_type == "Conv":
                if stride != 1 or (kernel - 1) * dilation != 2 * pad:
                    raise ValueError("expected length-preserving convolution")
                radius += pad
            else:
                if dilation != 1 or kernel != stride + 2 * pad or "output_padding" in attrs:
                    raise ValueError("unexpected transposed convolution phase")
                radius = (radius + pad + stride - 1) // stride
        for source in node.input:
            needed[source] = max(radius, needed.get(source, 0))
    if list(reversed(after_stage.values())) != [15, 55, 46, 32, 3]:
        raise ValueError("unexpected V2 Pro receptive fields")
    return after_stage, needed[graph.input[0].name]


def margins(graph):
    return support(graph)[0]


def add_trims(model):
    """Input trim_frames = [skip, hold] in latent frames. Return only committed PCM."""
    graph = model.graph
    support = margins(graph)
    original = list(graph.node)
    del graph.node[:]
    del graph.value_info[:]
    graph.input.append(helper.make_tensor_value_info("trim_frames", onnx.TensorProto.INT64, [2]))
    constants = {}

    def scalar(value):
        if value not in constants:
            name = f"trim_c_{value}"
            graph.initializer.append(helper.make_tensor(name, onnx.TensorProto.INT64, [1], [value]))
            constants[value] = name
        return constants[value]

    def op(kind, inputs, output, **attrs):
        graph.node.append(helper.make_node(kind, inputs, [output], name=output, **attrs))
        return output

    scale, previous, dropped = 1, 1, None
    for node in original:
        if node.op_type == "ConvTranspose":
            scale *= next(a.ints[-1] for a in node.attribute if a.name == "strides")
        target = node.output[0]
        # Leave the last three samples of context to the final convolution.
        if not ((target in support and scale < 640) or target == "audio"):
            graph.node.append(node)
            continue
        margin = support.get(target, 0)
        prefix = f"trim_{scale}_"
        node.output[0] = prefix + "before"
        graph.node.append(node)
        # Work in absolute coordinates, then subtract what earlier stages
        # already dropped. Both endpoints remain on the original phase.
        total = op("Mul", ["trim_frames", scalar(scale)], prefix + "target")
        if margin:
            total = op("Sub", [total, scalar(margin)], prefix + "excess")
            total = op("Max", [total, scalar(0)], prefix + "available")
        cut = total
        if dropped is not None:
            old = op("Mul", [dropped, scalar(scale // previous)], prefix + "previous")
            cut = op("Sub", [total, old], prefix + "additional")
        left = op("Gather", [cut, scalar(0)], prefix + "left", axis=0)
        right = op("Gather", [cut, scalar(1)], prefix + "right", axis=0)
        size = op("Shape", [node.output[0]], prefix + "size", start=-1)
        end = op("Sub", [size, right], prefix + "end")
        op("Slice", [node.output[0], left, end, scalar(-1)], target)
        dropped, previous = total, scale
    if scale != 640:
        raise ValueError("wrong samples per latent frame")
    onnx.checker.check_model(model, full_check=True)


def verify_crop(full, cropped):
    """Unequal and one-sided crops, one remaining frame and repeated sizes."""
    import numpy as np
    import onnxruntime as ort

    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    control, candidate = (ort.InferenceSession(str(p), opts, providers=["CPUExecutionProvider"])
                          for p in (full, cropped))
    rng = np.random.default_rng(1234)
    voice = rng.standard_normal((1, 512, 1), dtype=np.float32) * 0.1
    worst = 0.0
    probes = ((19, 0, 3), (28, 8, 3), (64, 8, 3), (9, 8, 0), (1, 0, 0),
              (19, 7, 11), (4, 0, 3), (12, 8, 3), (19, 1, 1), (19, 0, 0))
    for frames, skip, hold in probes:
        z = rng.standard_normal((1, 192, frames), dtype=np.float32)
        feed = {p.name: v for p, v in zip(control.get_inputs(), (z, voice), strict=True)}
        original, = control.run(None, feed)
        kept = original[:, :, skip * 640:(frames - hold) * 640]
        actual, = candidate.run(None, dict(feed, trim_frames=np.array([skip, hold], dtype=np.int64)))
        if actual.shape != kept.shape or actual.shape != (1, 1, (frames - skip - hold) * 640):
            raise ValueError("wrong number of committed samples")
        error = float(np.max(np.abs(kept - actual)))
        if not np.isfinite(error) or error >= 5e-3:
            raise ValueError(f"cropped waveform drift {error}")
        worst = max(worst, error)
    return len(probes), worst
