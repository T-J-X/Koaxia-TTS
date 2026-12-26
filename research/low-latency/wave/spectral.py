"""Optional FP32 factorization of wide V2 Pro residual convolutions at export."""

from collections import Counter
import re

import numpy as np
import onnx
from onnx import helper, numpy_helper


def basis(kernel, block):
    """Real transforms for a block of valid cross-correlation outputs."""
    n = block + kernel - 1
    positions = np.arange(n, dtype=np.float64)
    analysis, weights, synthesis = [], [], []
    for frequency in range(n // 2 + 1):
        phase = 2 * np.pi * frequency * positions / n
        c, s = np.cos(phase), np.sin(phase)
        if frequency == 0 or 2 * frequency == n:
            analysis.append(c)
            weights.append(c[:kernel])
            synthesis.append(c[:block] / n)
        else:
            # Multiply the input DFT by the conjugate kernel DFT. Three
            # real products ac, bd and (a+b)(c+d) recover both components
            # of (a+ib)(c+id). Fold their recombination into the inverse.
            analysis.extend((c, -s, c - s))
            weights.extend((c[:kernel], s[:kernel], (c + s)[:kernel]))
            synthesis.extend((2 / n) * row[:block] for row in (c + s, -c + s, -s))

    # Bilinearity reduces the identity to every input/kernel impulse pair.
    matrices = tuple(map(np.asarray, (analysis, weights, synthesis)))
    expected = np.arange(n)[:, None, None] == np.arange(kernel)[:, None] + np.arange(block)
    for dtype, tolerance in ((np.float64, 1e-12), (np.float32, 4e-6)):
        got = np.einsum("fi,fj,fo->ijo", *(a.astype(dtype) for a in matrices))
        if not np.allclose(got, expected, atol=tolerance, rtol=0):
            raise ValueError("invalid cross-correlation basis")
    return matrices


def targets(graph, stages):
    """Require intact stride-sized tiles and distinct FP32 parameters."""
    if stages not in ((0, 1), (1,)) or len(graph.input) != 3 or graph.input[2].name != "trim_frames":
        raise ValueError("use the lifted and cropped V2 Pro generator")
    trim = graph.input[2].type.tensor_type
    if trim.elem_type != onnx.TensorProto.INT64 or [d.dim_value for d in trim.shape.dim] != [2]:
        raise ValueError("expected trim_frames as two int64 values")
    params = {p.name: p for p in graph.initializer}
    uses = Counter(value for node in graph.node for value in node.input)
    selected, alignment = {}, {}
    for node in graph.node:
        output = node.output[0]
        attrs = {a.name: helper.get_attribute_value(a) for a in node.attribute}
        if node.op_type == "ConvTranspose":
            step = attrs["strides"][-1]
            if (attrs["kernel_shape"][-1] != step + 2 * attrs["pads"][-1]
                    or attrs["dilations"] != [1, 1] or "output_padding" in attrs or "output_shape" in attrs):
                raise ValueError("unknown upsampling alignment")
            alignment[output] = step
        elif node.op_type in ("Conv", "LeakyRelu", "Cast"):
            # add_trims has already checked that these preserve the width.
            alignment[output] = alignment.get(node.input[0])
        elif node.op_type == "Add" and all(alignment.get(v) == alignment.get(node.input[0]) for v in node.input):
            alignment[output] = alignment.get(node.input[0])

        match = re.fullmatch(r"/dec/resblocks\.(\d+)/convs[12]\.\d+/Conv", node.name)
        if not match or int(match[1]) // 3 not in stages:
            continue
        if node.op_type != "Conv" or node.domain:
            raise ValueError("expected standard ONNX convolutions")
        stage = int(match[1]) // 3
        kernel = attrs["kernel_shape"][-1]
        if kernel not in (7, 11) or attrs["dilations"] != [1, 1]:
            continue
        block, channels = (10, 8)[stage], 256 >> stage
        if (len(node.input) != 3 or alignment.get(node.input[0]) != block
                or attrs["strides"] != [1, 1] or attrs["pads"] != [0, kernel // 2, 0, kernel // 2]
                or "auto_pad" in attrs or attrs.get("group", 1) != 1 or attrs["kernel_shape"] != [1, kernel]):
            raise ValueError("unfamiliar residual convolution or tile boundary")
        for name, shape in zip(node.input[1:], ([channels, channels, 1, kernel], [channels]), strict=True):
            param = params.get(name)
            if (param is None or list(param.dims) != shape or param.data_type != onnx.TensorProto.FLOAT
                    or param.external_data or uses[name] != 1):
                raise ValueError("expected unshared FP32 weights and bias")
        selected[output] = (stage, kernel, block)
    counts = Counter((s, k) for s, k, _ in selected.values())
    if counts != {(s, k): 4 for s in stages for k in (7, 11)}:
        raise ValueError("unfamiliar branch layout")
    return selected


def replace(graph, selected):
    """Replace checked Conv nodes, retaining their original output names."""
    params = {p.name: p for p in graph.initializer}
    nodes = list(graph.node)
    del graph.node[:]
    del graph.value_info[:]
    constants = set()

    def constant(name, value, dtype=np.float32):
        if name not in constants:
            graph.initializer.append(numpy_helper.from_array(np.ascontiguousarray(value, dtype=dtype), name))
            constants.add(name)
        return name

    def op(kind, inputs, output, **attrs):
        graph.node.append(helper.make_node(kind, inputs, [output], name=output + "_operation", **attrs))
        return output

    def reshape(tensor, shape, name):
        dims = constant("shape_" + "_".join(map(str, shape)), shape, np.int64)
        return op("Reshape", [tensor, dims], name)

    index = 0
    for node in nodes:
        output = node.output[0]
        if output not in selected:
            graph.node.append(node)
            continue
        stage, kernel, block = selected[output]
        x, w, bias = node.input
        channels = params[w].dims[0]
        analysis, projection, synthesis = basis(kernel, block)
        prefix = f"phase{stage}_{kernel}_"
        key = f"spectrum{index}_"
        index += 1
        a = constant(prefix + "a", analysis[:, None, None, :])
        c = constant(prefix + "c", synthesis[:, None, None, :])

        # Offline projection [F,K] @ [K,C*C]. Store only the new FP32 weights.
        taps = numpy_helper.to_array(params[w]).astype(np.float64)
        values = (projection @ taps.reshape(-1, kernel).T).reshape(1, len(analysis), channels, channels)
        params[w].CopyFrom(numpy_helper.from_array(np.ascontiguousarray(values, dtype=np.float32), w))
        params[bias].dims[:] = [1, channels, 1, 1]
        # Treat channels as rows for the temporal transforms. MatMul mixes
        # channels independently for each frequency across all tiles.
        z = reshape(x, [0, 1, channels, -1], key + "rows")
        z = op("Conv", [z, a], key + "analysis", kernel_shape=[1, block + kernel - 1],
               strides=[1, block], pads=[0, kernel // 2, 0, kernel // 2])
        z = op("MatMul", [w, z], key + "products")
        z = op("ConvTranspose", [z, c], key + "synthesis", kernel_shape=[1, block], strides=[1, block])
        z = reshape(z, [0, channels, 1, -1], key + "channels")
        op("Add", [z, bias], output)


def factor(model, stages):
    replace(model.graph, targets(model.graph, stages))
    onnx.checker.check_model(model, full_check=True)
