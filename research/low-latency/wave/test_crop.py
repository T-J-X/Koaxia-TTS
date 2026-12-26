"""Check phase and receptive fields with a tiny generated graph, no voice files."""

import numpy as np
import pytest

onnx = pytest.importorskip("onnx")
ort = pytest.importorskip("onnxruntime")
from crop import add_trims, support

h = onnx.helper
FLOAT = onnx.TensorProto.FLOAT


def example(pre=False):
    # Each stage uses the same upsampling geometry as V2 Pro. A single
    # sparse convolution reaches the edges of its longest residual path.
    nodes = []
    data = [h.make_tensor("two", FLOAT, [], [2.0])]

    def layer(op, inputs, output, **attrs):
        nodes.append(h.make_node(op, inputs, [output], name=f"{output}_op", **attrs))
        return output

    def conv(name, x, taps, pad, rate=1):
        data.append(h.make_tensor(name + "_w", FLOAT, [1, 1, 1, len(taps)], taps))
        return layer("ConvTranspose" if rate > 1 else "Conv", [x, name + "_w"], name,
                     kernel_shape=[1, len(taps)], dilations=[1, 1], strides=[1, rate],
                     pads=[0, pad, 0, pad])

    x = "signal"
    if pre:
        x = conv("pre", x, [1, 0, 0, 1, 0, 0, 1], 3)
    for i, (rate, pad) in enumerate(((10, 3), (8, 4), (2, 3), (2, 0), (2, 0))):
        up = conv(f"up_{i}", x, [0.5 + j * 0.01 for j in range(rate + 2 * pad)], pad, rate)
        wide = conv(f"wide_{i}", up, [0.3] + [0.0] * 119 + [0.6], 60)
        summed = layer("Add", [wide, up], f"sum_{i}")
        x = layer("Div", [summed, "two"], f"stage_{i}")
    conv("audio", x, [0.3, 0, 0, 0.3, 0, 0, 0.4], 3)
    ins = [h.make_tensor_value_info("signal", FLOAT, [1, 1, 1, "n"])]
    outs = [h.make_tensor_value_info("audio", FLOAT, [1, 1, 1, "samples"])]
    graph = h.make_graph(nodes, "phase", ins, outs, data)
    return h.make_model(graph, opset_imports=[h.make_opsetid("", 17)], ir_version=9)


def session(model):
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    return ort.InferenceSession(model.SerializeToString(), opts, providers=["CPUExecutionProvider"])


def test_repeated_sizes_one_frame_and_both_ends():
    model = example()
    original = session(model)
    add_trims(model)
    trimmed = session(model)
    rng = np.random.default_rng(2026)
    for n, left, right in ((28, 0, 3), (28, 8, 3), (28, 8, 0), (1, 0, 0), (12, 8, 3), (19, 7, 11)):
        x = rng.standard_normal((1, 1, 1, n), dtype=np.float32)
        whole, = original.run(None, {"signal": x})
        keep, = trimmed.run(None, {"signal": x, "trim_frames": np.array([left, right], dtype=np.int64)})
        np.testing.assert_allclose(keep, whole[..., left * 640:(n - right) * 640], atol=1e-5, rtol=1e-5)


@pytest.mark.parametrize("radius", [15, 55, 46, 32])
def test_one_less_position_changes_the_kept_signal(radius):
    model = example()
    x = np.random.default_rng(2026).standard_normal((1, 1, 1, 28), dtype=np.float32)
    original, = session(model).run(None, {"signal": x})
    add_trims(model)
    margin = next(c for c in model.graph.initializer if c.name == f"trim_c_{radius}")
    margin.int64_data[0] -= 1
    broken, = session(model).run(None, {"signal": x, "trim_frames": np.array([8, 3], dtype=np.int64)})
    assert np.max(np.abs(broken - original[..., 8 * 640:-3 * 640])) > 1e-4


def test_rejects_a_different_transposed_convolution_phase():
    model = example()
    stride = next(a for a in model.graph.node[0].attribute if a.name == "strides")
    stride.ints[1] += 1
    with pytest.raises(ValueError, match="phase"):
        add_trims(model)


def test_preconvolution_needs_three_more_frames_on_each_side():
    assert support(example().graph)[1] == 8
    model = example(pre=True)
    assert support(model.graph)[1] == 11
    # Only the farthest required inputs are nonzero. Touch both ends of
    # the kept signal, and prove dropping either input changes the result.
    engine = session(model)
    x = np.zeros((1, 1, 1, 40), dtype=np.float32)
    first, end = 14, 26
    x[..., [first - 11, end + 10]] = 1.0

    def window(left, right):
        z = np.ascontiguousarray(x[..., first - left:end + right])
        y, = engine.run(None, {"signal": z})
        return y[..., 640 * left:640 * (left + end - first)]

    reference = window(first, x.shape[-1] - end)
    np.testing.assert_allclose(window(11, 11), reference, atol=1e-8, rtol=1e-6)
    assert np.any(window(10, 11) != reference)
    assert np.any(window(11, 10) != reference)
