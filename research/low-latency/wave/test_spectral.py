"""Synthetic checks including tile boundaries, channels, bias and timing pairs."""

from itertools import permutations

import numpy as np
import pytest

onnx = pytest.importorskip("onnx")
ort = pytest.importorskip("onnxruntime")
from benchmark_spectral import ORDER, PIECES, PLAN, summarize
from spectral import replace, targets

h = onnx.helper


def convolution(kernel):
    rng = np.random.default_rng(42)
    params = [onnx.numpy_helper.from_array(rng.standard_normal(shape, dtype=np.float32), name)
              for name, shape in (("w", (3, 3, 1, kernel)), ("b", (3,)))]
    node = h.make_node("Conv", ["x", "w", "b"], ["y"], name="/dec/resblocks.4/convs1.0/Conv",
                       kernel_shape=[1, kernel], pads=[0, kernel // 2, 0, kernel // 2],
                       dilations=[1, 1], strides=[1, 1])
    x, y = (h.make_tensor_value_info(name, onnx.TensorProto.FLOAT, [1, 3, 1, "width"]) for name in "xy")
    graph = h.make_graph([node], "tile", [x], [y], params)
    return h.make_model(graph, opset_imports=[h.make_opsetid("", 17)], ir_version=9)


def session(model):
    onnx.checker.check_model(model, full_check=True)
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    return ort.InferenceSession(model.SerializeToString(), opts, providers=["CPUExecutionProvider"])


@pytest.mark.parametrize("kernel", [7, 11])
@pytest.mark.parametrize("stage,block", [(0, 10), (1, 8)])
def test_biased_multichannel_correlation(kernel, stage, block):
    model = convolution(kernel)
    original = session(model)
    replace(model.graph, {"y": (stage, kernel, block)})
    factored = session(model)
    rng = np.random.default_rng(1234)
    for tiles in (1, 2, 9):
        x = rng.standard_normal((1, 3, 1, block * tiles), dtype=np.float32)
        expected, = original.run(None, {"x": x})
        actual, = factored.run(None, {"x": x})
        np.testing.assert_allclose(actual, expected, atol=2e-5, rtol=1e-5)


def test_refuse_uncropped_and_unaligned_inputs():
    graph = convolution(7).graph
    with pytest.raises(ValueError, match="cropped"):
        targets(graph, (1,))
    for name in ("voice", "trim_frames"):
        graph.input.append(h.make_tensor_value_info(name, onnx.TensorProto.INT64, [2]))
    with pytest.raises(ValueError, match="tile boundary"):
        targets(graph, (1,))


def test_rotations_and_full_context():
    assert sorted(ORDER) == sorted(permutations(ORDER[0]))
    position = 0
    for key in PIECES:
        seed, start, n, left, right = PLAN[key]
        assert seed == 1234 and start + left == position
        assert left == min(position, 11)
        position += n - left - right
        assert right == min(190 - position, 11)
    assert position == 190


def test_reductions_use_matched_calls():
    rows = [{"window": {"trim": (a, a, 1), "stage1": (b, b, 2), "both": (b, b, 3)}}
            for a, b in ((10, 11), (100, 80), (50, 20))]
    result = summarize(rows)["window"]["both"]
    assert result["wall_ms"] == [20, 80]
    assert result["wall_reduction_pct"] == pytest.approx(20)
    assert result["cpu_wins"] == 2
