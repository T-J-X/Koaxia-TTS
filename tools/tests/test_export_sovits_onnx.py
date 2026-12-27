"""The GPT-SoVITS v2 Pro export (tools/export_sovits_onnx.py, tools/sovits_arch.py) on tiny random weights.

A GPT and a SoVITS decoder of a few thousand values go through checkpoints named as GPT-SoVITS names them, the export
and its own checks. The real weights are checked the same way by hand and in the `sovits` workflow (`--verify`).
"""

from __future__ import annotations

import json
import os
import sys
import types
from pathlib import Path

import pytest

np = pytest.importorskip("numpy")
torch = pytest.importorskip("torch")
pytest.importorskip("onnx")
pytest.importorskip("onnxruntime")

TOOLS = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(TOOLS))
import export_sovits_onnx as tool  # noqa: E402
import sovits_arch as arch  # noqa: E402

GRAPHS = ["t2s", *tool.TWO_GRAPHS, *tool.DECODER, *tool.HALF_GRAPHS]
SYMBOLS = [*sorted({*" ".join([*tool.LINES, tool.TRANSCRIPT]).split()}), *(f"other{i}" for i in range(20))]
GPT = {
    "model": {"hidden_dim": 32, "embedding_dim": 32, "head": 4, "n_layer": 2, "vocab_size": 1025, "EOS": 1024,
              "phoneme_vocab_size": len(SYMBOLS)},
    "data": {"max_sec": 54},
}
SOVITS = {
    "model": {"inter_channels": 8, "hidden_channels": 16, "filter_channels": 24, "n_heads": 2, "n_layers": 2,
              "kernel_size": 3, "resblock": "1", "resblock_kernel_sizes": [3, 5], "resblock_dilation_sizes": [[1, 3], [1, 3]],
              "upsample_rates": [10, 8, 2, 2, 2], "upsample_initial_channel": 64, "upsample_kernel_sizes": [16, 16, 8, 2, 2],
              "gin_channels": 12},
    "data": {"sampling_rate": 32000, "filter_length": 2048, "hop_length": 640, "win_length": 2048},
}


@pytest.fixture(scope="module", autouse=True)
def no_grad():
    tool.LONGEST = 40  # tiny random weights never end a line
    with torch.no_grad():
        yield


def test_reference_magnitude_diagnostics_keep_original_and_log_only_hashes(capsys):
    from native_kit import public_stage_digest
    import re

    spec = torch.tensor([[[3 + 4j, 0 + 0j], [1 + 1j, -0.25 + 0.75j]]], dtype=torch.complex64)
    baseline = torch.sqrt(torch.view_as_real(spec).pow(2).sum(-1) + 1e-8)
    assert torch.equal(tool.reference_magnitude(spec), baseline)
    assert capsys.readouterr().out == ""
    assert torch.equal(tool.reference_magnitude(spec, public_stage_digest), baseline)
    lines = capsys.readouterr().out.splitlines()
    assert len(lines) == 5
    expected = ("squared", "sum", "energy", "numpy_sqrt.different_count=[0-4]",
                "scalar_sqrt.different_count=[0-4]")
    for line, stage in zip(lines, expected):
        assert re.fullmatch(r"Public reference stage: clip\.magnitude\." + stage
                            + r" shape=\([0-9, ]+\) dtype=<f4 sha256=[0-9a-f]{64}", line)


def gpt_checkpoint(net) -> dict:
    """The network's tensors under GPT-SoVITS's names."""
    names = {"text.weight": "ar_text_embedding.word_embeddings.weight", "text_alpha": "ar_text_position.alpha",
             "audio.weight": "ar_audio_embedding.word_embeddings.weight", "audio_alpha": "ar_audio_position.alpha",
             "no_bert": "bert_proj.bias", "predict.weight": "ar_predict_layer.weight"}
    parts = {"qkv.": "self_attn.in_proj_", "out.": "self_attn.out_proj.", "up.": "linear1.", "down.": "linear2."}
    out = {"model.bert_proj.weight": torch.ones(net.width, 1024)}
    for name, t in net.state_dict().items():
        if name.startswith("layers."):
            _, i, rest = name.split(".", 2)
            for ours, theirs in parts.items():
                if rest.startswith(ours):
                    rest = theirs + rest.removeprefix(ours)
            name = f"h.layers.{i}.{rest}"
        out["model." + names.get(name, name)] = t.half() if name.startswith("h.") else t
    return {"weight": out, "config": GPT, "info": "GPT-e10"}


def sovits_checkpoint(net, config=SOVITS) -> dict:
    """The network's tensors under GPT-SoVITS's names: the generator's layers weight-normalised, the codebook inside the
    quantizer, and what only training needs."""
    out = {}
    for name, t in net.state_dict().items():
        if name == "codebook.weight":
            out["quantizer.vq.layers.0._codebook.embed"] = t
        elif name.startswith("dec.ups.") and name.endswith(".weight"):
            norm = t.flatten(1).norm(dim=1).view(-1, 1, 1)
            out[name + "_g"], out[name + "_v"] = norm, 3 * t  # any length of v is the same weight
        else:
            out[name] = t
    out["enc_q.pre.weight"] = out["quantizer.vq.layers.0._codebook.inited"] = torch.ones(1)
    out["quantizer.vq.layers.0._codebook.cluster_size"] = out["quantizer.vq.layers.0._codebook.embed_avg"] = torch.ones(1)
    return {"weight": out, "config": config, "info": "e8_s248"}


@pytest.fixture(scope="module")
def tiny(tmp_path_factory):
    """The checkpoints on disk, and the networks they came from."""
    folder = tmp_path_factory.mktemp("tiny")
    torch.manual_seed(7)
    gpt, sovits = arch.Gpt(GPT).eval(), arch.Sovits(SOVITS, len(SYMBOLS)).eval()
    torch.save(gpt_checkpoint(gpt), folder / "gpt.ckpt")
    torch.save(sovits_checkpoint(sovits), folder / "sovits.pth")
    return folder, gpt, sovits


@pytest.fixture(scope="module")
def nets(tiny):
    folder, *_ = tiny
    return tool.Networks(arch.Gpt.from_checkpoint(arch.load_checkpoint(folder / "gpt.ckpt")),
                         arch.Sovits.from_checkpoint(arch.load_checkpoint(folder / "sovits.pth")))


@pytest.fixture(scope="module")
def exported(nets, tmp_path_factory):
    out = tmp_path_factory.mktemp("sovits-onnx")
    for name in GRAPHS:
        tool.export(nets, name, {}, out)
    tool.quantize(out, seven_bits=True)  # random weights fill eight, and would overflow on a processor without VNNI
    return out


def voice(seed: int = 3) -> dict:
    torch.manual_seed(seed)
    return {"prompt": torch.randint(0, 1024, (20,)).tolist(), "ge": torch.randn(12).tolist()}


# --- checkpoints -------------------------------------------------------------------------------------------------


def test_a_checkpoint_gives_back_the_networks(tiny, nets):
    _, gpt, sovits = tiny
    phones, tokens, start = torch.arange(9).unsqueeze(0), torch.arange(5).unsqueeze(0), torch.tensor([0])
    want = gpt(phones, tokens, start, gpt.empty(), gpt.empty())[0]
    got = nets.gpt(phones, tokens, start, nets.gpt.empty(), nets.gpt.empty())[0]
    assert torch.allclose(want, got, atol=2e-2)  # the layers were stored in float16
    args = (torch.arange(7).unsqueeze(0), phones, torch.randn(1, 12, 1), torch.randn(1, 8, 14), torch.tensor(0.5))
    assert torch.allclose(sovits.decode(*args), nets.sovits.decode(*args), atol=1e-5)
    assert nets.version == "v2Pro"


def test_the_player_can_read_the_exports_dimensions(nets, monkeypatch):
    assert tool.engine_config(nets)["hop_length"] == 640
    with monkeypatch.context() as patch:
        patch.setitem(nets.sovits.data, "sampling_rate", 32003)
        with pytest.raises(SystemExit, match="32 kHz"):
            tool.engine_config(nets)
    with monkeypatch.context() as patch:
        patch.setitem(nets.sovits.model, "inter_channels", 65536)
        with pytest.raises(SystemExit, match="model dimensions"):
            tool.engine_config(nets)
    with monkeypatch.context() as patch:
        patch.setattr(nets.gpt, "heads", 0)
        with pytest.raises(SystemExit, match="model dimensions"):
            tool.engine_config(nets)


def test_fine_tuned_weights_with_their_settings_object_load(tiny, tmp_path, monkeypatch):
    # GPT-SoVITS saves a trained SoVITS with its settings as utils.HParams objects, and its version over the zip's "PK".
    _, _, sovits = tiny
    module = types.ModuleType("utils")
    HParams = type("HParams", (), {"__module__": "utils"})
    module.HParams = HParams
    monkeypatch.setitem(sys.modules, "utils", module)

    def settings(plain):
        out = HParams()
        for k, v in plain.items():
            setattr(out, k, settings(v) if isinstance(v, dict) else v)
        return out

    path = tmp_path / "mine_e8_s248.pth"
    torch.save(sovits_checkpoint(sovits, settings(SOVITS)), path)
    path.write_bytes(b"05" + path.read_bytes()[2:])
    ckpt = arch.load_checkpoint(path)
    assert ckpt["config"] == SOVITS
    arch.Sovits.from_checkpoint(ckpt)


def test_code_in_a_checkpoint_is_refused(tmp_path):
    class Planted:
        def __reduce__(self):
            return os.mkdir, (str(tmp_path / "ran"),)

    torch.save({"weight": {}, "config": Planted()}, tmp_path / "planted.pth")
    with pytest.raises(Exception, match="(?i)weights.only|unsupported"):
        arch.load_checkpoint(tmp_path / "planted.pth")
    assert not (tmp_path / "ran").exists()


@pytest.mark.parametrize("change, says", [
    (lambda w: w.pop("sv_emb.weight"), "not v2 Pro"),                              # v1, v2, v3 or v4
    (lambda w: w.pop("dec.conv_post.weight"), "Missing key"),
    (lambda w: w.update({"cfm.estimator.weight": torch.ones(1)}), "Unexpected key"),  # a part these networks lack
    (lambda w: w.update({"ge_to512.weight": torch.ones(512, 13)}), "size mismatch"),
])
def test_weights_of_another_kind_are_refused(tiny, change, says):
    _, _, sovits = tiny
    ckpt = sovits_checkpoint(sovits)
    change(ckpt["weight"])
    with pytest.raises((ValueError, RuntimeError), match=says):
        arch.Sovits.from_checkpoint(ckpt)


def test_other_sovits_weights_are_told_by_their_version(tiny):
    def says(config, **tensors):
        with pytest.raises(ValueError) as e:
            arch.Sovits.from_checkpoint({"weight": tensors, "config": config})
        return str(e.value).rsplit("but ", 1)[1]

    text = "enc_p.text_embedding.weight"
    assert says({"model": {"version": "v4"}}, **{"cfm.a": torch.ones(1)}) == "v4"
    assert says({"model": {}}, **{"cfm.a": torch.ones(1), text: torch.ones(732, 2)}) == "v3 or v4"
    assert says({"model": {}}, **{text: torch.ones(322, 2)}) == "v1"
    assert says({}, **{text: torch.ones(732, 2)}) == "v2"
    assert says({}, h=torch.ones(1)) == "another kind of file"


def test_a_gpt_of_another_kind_is_refused(tiny):
    _, gpt, _ = tiny
    ckpt = gpt_checkpoint(gpt)
    ckpt["weight"]["model.h.layers.2.linear1.weight"] = torch.ones(1)
    with pytest.raises(RuntimeError, match="Unexpected key"):
        arch.Gpt.from_checkpoint(ckpt)


# --- the graphs and their checks -----------------------------------------------------------------------------------


def test_the_graphs_match_pytorch(nets, exported):
    assert tool.verify(nets, GRAPHS, None, voice(), SYMBOLS, exported).failed == []


def test_decoder_checks_the_rooms_the_engine_uses():
    assert tool.decoder_room(1, 1, 0.95) == (128, 128, 321)
    assert tool.decoder_room(128, 128, 2.0) == (128, 128, 321)
    assert tool.decoder_room(129, 20, 0.8) == (256, 128, 641)
    assert tool.decoder_room(20, 129, 0.95) == (512, 256, 1281)
    assert tool.decoder_room(128, 1, 0.79) == (128, 128, 513)
    assert tool.decoder_room(1, 257, 1.0) == (1, 257, 2)
    assert tool.decoder_room(513, 42, 1.0) == (513, 42, 1026)
    assert tool.decoder_shapes("vits_sound_fp16") == [{"F": 128}]
    assert [s["L"] for s in tool.decoder_shapes("vits_latent")] == [321, 513, 641, 1025, 1281, 2049]


@pytest.mark.parametrize("kernel", [16, 20])
def test_sound_windows_keep_the_complete_context_for_both_pro_models(kernel):
    model = {"upsample_rates": [10, 8, 2, 2, 2], "upsample_kernel_sizes": [kernel, 16, 8, 2, 2],
             "resblock_kernel_sizes": [3, 7, 11], "resblock_dilation_sizes": [[1, 3, 5]] * 3}
    assert tool.sound_context(model) == tool.LEAD == 11
    model["resblock_dilation_sizes"][-1] = [1, 5, 9]
    assert tool.sound_context(model) > tool.LEAD


@pytest.mark.parametrize("precision", ["", "_fp16"])
def test_decoder_masks_ignore_every_padded_input(exported, precision):
    """Change only the spare places. Real frames and samples must stay the same, and the spare outputs zero."""
    import onnxruntime as ort

    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    latent, sound = (ort.InferenceSession(str(exported / f"{g}{precision}.onnx"), opts, providers=["CPUExecutionProvider"])
                     for g in tool.DECODER)
    mask = lambda n: np.array([[[1.0] * n + [0.0] * 7]], np.float32)
    codes, phones, frames = 14, 11, 28
    rng = np.random.default_rng(9)
    floats = lambda *shape: rng.standard_normal(shape).astype(np.float32)
    feed = {"codes": rng.integers(0, 1024, (1, codes + 7), dtype=np.int64),
            "phones": rng.integers(0, len(SYMBOLS), (1, phones + 7), dtype=np.int64),
            "ge": floats(1, 12, 1), "noise": floats(1, 8, frames + 7), "noise_scale": np.array(0.5, np.float32),
            "codes_real": mask(codes), "phones_real": mask(phones), "frames_real": mask(frames),
            "left": np.arange(frames + 7, dtype=np.int64), "right": np.arange(frames + 7, dtype=np.int64),
            "part": np.zeros((1, 1, frames + 7), np.float32)}
    expected = latent.run(None, feed)[0]
    for key in ("codes", "phones", "noise", "left", "right", "part"):
        feed[key][..., -7:] = 1
    actual = latent.run(None, feed)[0]
    assert not np.any(actual[..., frames:])
    np.testing.assert_array_equal(actual, expected)
    to_sound = {"latent": actual, "ge": feed["ge"], "frames_real": mask(frames)}
    expected = sound.run(None, to_sound)[0]
    to_sound["latent"][..., frames:] = floats(1, 8, 7)
    actual = sound.run(None, to_sound)[0]
    assert not np.any(actual[..., frames * 640:])
    np.testing.assert_array_equal(actual, expected)


def test_decoder_windows_agree_with_a_whole_sentence_at_the_inner_edges(nets, exported):
    import onnxruntime as ort

    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 1
    graphs = [ort.InferenceSession(str(exported / f"{g}.onnx"), opts, providers=["CPUExecutionProvider"])
              for g in tool.DECODER]
    # A window exactly full, then a window short by one frame, then several windows at a slower speed.
    for count, speed in [(64, 1.0), (64, 0.999), (129, 0.75)]:
        codes = torch.arange(count).unsqueeze(0)
        phones = torch.arange(13).unsqueeze(0)
        noise = tool.noise_for(count, speed, 8)
        ge = torch.randn(1, 12, 1)
        args = (codes, phones, ge, noise, torch.tensor(0.5))
        line = dict(zip(("codes", "phones", "ge", "noise", "noise_scale"), (a.numpy() for a in args)))
        target = nets.sovits.decode(*args).numpy()
        got = tool.decoded(*graphs, line, speed, True)
        assert got.shape == (1, 1, 640 * noise.shape[-1])
        np.testing.assert_allclose(got, target, atol=1e-5)


def test_graphs_of_other_weights_fail(nets, exported):
    torch.manual_seed(8)
    other = tool.Networks(arch.Gpt(GPT).eval(), arch.Sovits(SOVITS, len(SYMBOLS)).eval())
    failed = " ".join(tool.verify(other, GRAPHS, None, voice(), SYMBOLS, exported).failed)
    for what in ("the logits of a line's", "the two graphs' logits",
                 "half precision: its logits", "half precision: audio", "int8", "audio at speed 1, as", "audio at speed 0.95, as",
                 "audio at speed 1, padded", "audio at speed 0.95, padded"):
        assert what in failed, failed


def test_a_damaged_int8_gpt_fails(nets, exported, tmp_path):
    import onnx
    from onnx import numpy_helper

    model = onnx.load(str(exported / "t2s_int8.onnx"))
    weights = max((t for t in model.graph.initializer if t.name.endswith("_quantized")), key=lambda t: len(t.raw_data))
    weights.CopyFrom(numpy_helper.from_array(0 * numpy_helper.to_array(weights), weights.name))
    for name in ("t2s.onnx", *(f"{g}.onnx" for g in tool.DECODER)):
        (tmp_path / name).write_bytes((exported / name).read_bytes())
    onnx.save(model, str(tmp_path / "t2s_int8.onnx"))
    failed = tool.verify(nets, ["t2s", *tool.DECODER], None, voice(), SYMBOLS, tmp_path).failed
    assert failed and all("int8" in what for what in failed), failed


def test_a_step_graph_directml_would_build_again_is_refused(nets, exported):
    import onnx
    from onnx import TensorProto, helper

    good = onnx.load(str(exported / "t2s_step.onnx"))
    assert tool.rebuilds(good, {"room": 512}) == []

    def with_nodes(*nodes):
        model = onnx.ModelProto.FromString(good.SerializeToString())
        model.graph.node.extend(nodes)
        return " ".join(tool.rebuilds(model, {"room": 512}))

    # The write position as a parameter: here, and after sums that hide where it came from.
    axes = helper.make_node("Constant", [], ["zero"], value=helper.make_tensor("", TensorProto.INT64, [1], [0]))
    assert "Slice cut takes a changing value, place," in with_nodes(
        axes, helper.make_node("Slice", ["k0", "zero", "place"], ["cut"], name="cut"))
    assert "Expand wide takes a changing value, sum," in with_nodes(
        helper.make_node("Add", ["at", "place"], ["sum"]), helper.make_node("Expand", ["at", "sum"], ["wide"], name="wide"))
    assert "Clip kept takes a changing value, low," in with_nodes(
        helper.make_node("ReduceMin", ["k0"], ["low"], keepdims=0), helper.make_node("Clip", ["v0", "low"], ["kept"], name="kept"))
    # A length that depends on a value, though none is a parameter.
    assert "a free shape" in with_nodes(helper.make_node("NonZero", ["hidden"], ["where"], name="where"))
    # The shape of a changing value does not change.
    assert with_nodes(helper.make_node("Shape", ["k0"], ["shape"]), helper.make_node("Reshape", ["v0", "shape"], ["same"])) == ""

    free = onnx.ModelProto.FromString(good.SerializeToString())
    next(v for v in free.graph.input if v.name == "k0").type.tensor_type.shape.dim[2].dim_param = "S"
    assert "the input k0 has a free shape" in " ".join(tool.rebuilds(free, {"room": 512}))
    newer = onnx.ModelProto.FromString(good.SerializeToString())
    newer.opset_import[0].version = 21
    assert "opset 17 to 20" in " ".join(tool.rebuilds(newer, {"room": 512}))


def test_half_precision_keeps_full_inputs_and_outputs(exported):
    import onnxruntime as ort

    kinds = {}
    for name in tool.HALF_GRAPHS:
        session = ort.InferenceSession(str(exported / f"{name}.onnx"), providers=["CPUExecutionProvider"])
        kinds[name] = {v.name: v.type for v in [*session.get_inputs(), *session.get_outputs()]}
        assert (exported / f"{name}.onnx").stat().st_size < 0.7 * (exported / f"{name[:-5]}.onnx").stat().st_size
    assert kinds["t2s_step_fp16"]["k0"] == kinds["t2s_step_fp16"]["v1_out"] == "tensor(float16)"
    assert kinds["t2s_start_fp16"]["k0_out"] == "tensor(float16)"
    full = [kinds["t2s_start_fp16"]["logits"], kinds["t2s_step_fp16"]["logits"],
            *(kinds["vits_latent_fp16"][n] for n in ("ge", "noise", "noise_scale", "codes_real", "part", "latent")),
            *(kinds["vits_sound_fp16"][n] for n in ("latent", "ge", "frames_real", "audio"))]
    assert set(full) == {"tensor(float)"}


def test_a_line_that_never_ends_loses_its_first_token_as_in_gpt_sovits():
    def never(phones, tokens, start):
        row = np.zeros(1025, np.float32)
        row[-1], row[len(phones) and 5 or (start % 900) + 6] = -9, 9
        return row

    made, _ = tool.greedy(never, [1, 2], [3], 1024, 50)
    assert len(made) == 50 and 5 not in made  # 51 were made, 5 the first
    assert len(tool.greedy(never, [1, 2], [3], 1024, 9999)[0]) == 1499

    def ends(phones, tokens, start):
        row = np.zeros(1025, np.float32)
        row[1024 if start > 12 else start + 7] = 9
        return row

    assert len(tool.greedy(ends, [1, 2], [3], 1024, 50)[0]) == 12


def test_a_number_that_is_not_one_fails():
    report = tool.Report("a check")
    report.check("nan", float("nan"), 1)
    report.check("over", 2, 1)
    report.check("at the limit", 1, 1)
    assert report.failed == ["nan", "over"]
    assert tool.apart([1.0, 2.0], [1.0]) == float("inf")
    assert tool.differing([1, 2, 3], [1, 5]) == 2


def test_a_near_tie_does_not_refuse_good_weights_and_a_real_difference_does():
    """Two tokens as good as equal: rounding alone sends one GPT another way than the other."""
    def gpt(shift: float):
        def call(phones, tokens, start):
            logits = np.zeros(1025)
            logits[[7, 9]] = 3.0, 3.0 + shift
            if start > 14:
                logits[1024] = 9.0
            return logits
        return call

    kept = tool.Kept(gpt(1e-6))
    line, _ = tool.greedy(kept, [1, 2], [3], 1024, 50)
    other, _ = tool.greedy(gpt(-1e-6), [1, 2], [3], 1024, 50)
    assert line != other and len(kept.calls) == len(line) + 1
    assert tool.led(kept.calls, gpt(-1e-6)) < 1e-5 and tool.led(kept.calls, gpt(0.5)) > 0.4


@pytest.mark.parametrize("good", [0, 1, 4])
def test_a_gpt_that_says_nan_fails_from_whichever_call_on(good):
    """`max` passes over a NaN unless it comes first."""
    said = [np.zeros(8) for _ in range(6)]
    answers = iter(said[:good] + [np.full(8, np.nan)] * (6 - good))
    assert max(0.0, tool.led([((), s) for s in said], lambda: next(answers))) == float("inf")


def test_the_timbre_is_of_the_extra_clips_alone_unless_asked(capsys):
    """GPT-SoVITS's own window takes the timbre from the extra clips only (the main clip gives the tokens and the
    words); its api_v2 averages the main clip in. The first is the default, and voice.json says which it was."""
    clips = [{"wav16k": torch.zeros(5 * 16000), "heard": i, "refer": torch.full((1, 12), float(i)), "fbank": None}
             for i in (1, 2, 4)]
    nets = types.SimpleNamespace(hubert=lambda heard: heard, speaker=lambda fbank: None,
                                 sovits=types.SimpleNamespace(prompt=lambda ssl: torch.tensor([[ssl, 7]]),
                                                              voice=lambda refer, sv: refer))
    extra = tool.encode_voice(nets, clips, "words")
    assert extra["ge"] == [3.0] * 12 and extra["timbre"] == "extra" and extra["clips"] == 3
    assert extra["prompt"] == [1, 7]  # the main clip's tokens, whichever way
    every = tool.encode_voice(nets, clips, "words", "all")
    assert every["ge"] == pytest.approx([7 / 3] * 12) and every["timbre"] == "all" and every["prompt"] == [1, 7]
    # One clip: nothing changes, and the file is written as it always was.
    for timbre in tool.TIMBRES:
        alone = tool.encode_voice(nets, clips[:1], "words", timbre)
        assert alone == {"format": 1, "transcript": "words", "clips": 1, "prompt": [1, 7], "ge": [1.0] * 12}
    assert tool.timbre_clips([1, 2, 4], "extra") == [2, 4] and tool.timbre_clips([1, 2, 4], "all") == [1, 2, 4]
    with pytest.raises(ValueError, match="unknown timbre"):
        tool.timbre_clips([1, 2], "main")
    with pytest.raises(SystemExit):
        tool.main(["--gpt-sovits", "x", "--out", "y", "--timbre", "main"])
    assert "invalid choice: 'main'" in capsys.readouterr().err


def test_a_long_clip_is_refused_before_it_is_read(tmp_path):
    sf = pytest.importorskip("soundfile")
    for package in ("torchaudio", "resampy"):
        pytest.importorskip(package)
    sf.write(tmp_path / "long.wav", np.zeros(61 * 8000, np.float32), 8000)
    with pytest.raises(SystemExit, match="61 s long"):
        tool.read_clip(tmp_path / "long.wav", 32000, 2048, 640)


# --- the command ---------------------------------------------------------------------------------------------------


@pytest.mark.parametrize("option", ["--out", "--fixtures"])
def test_nothing_is_written_inside_a_checkout(option, tmp_path):
    clone = tmp_path / "clone"
    (clone / "tools").mkdir(parents=True)
    (clone / "tools" / "make_kit.sh").touch()
    for folder in (TOOLS.parent / "server" / "engines" / "mine", clone / "deep" / "down"):
        folders = {"--out": str(tmp_path / "out"), option: str(folder)}
        with pytest.raises(SystemExit, match="a trained voice is private"):
            tool.main(["--gpt-sovits", str(tmp_path), *(x for pair in folders.items() for x in pair)])
        assert not folder.exists()
    assert tool.checkout_around(tmp_path / "out") is None


def test_a_wrong_path_leaves_the_last_export_alone(nets, tmp_path, monkeypatch):
    for package in ("soundfile", "torchaudio", "resampy"):
        pytest.importorskip(package)
    text = tmp_path / "GPT_SoVITS" / "text"
    text.mkdir(parents=True)
    (text / "symbols2.py").write_text("")
    monkeypatch.setattr(tool.Networks, "load", lambda *_: nets)
    monkeypatch.setattr(tool, "read_symbols", lambda _: SYMBOLS)
    out = tmp_path / "out"
    out.mkdir()
    for name in ("sovits-onnx.json", "voice.json", "t2s.onnx", "symbols.txt"):
        (out / name).write_text("the last export")
    with pytest.raises(Exception, match="missing.wav"):
        tool.main(["--gpt-sovits", str(tmp_path), "--out", str(out), "--ref-wav", str(tmp_path / "missing.wav")])
    assert {p.name: p.read_text() for p in out.iterdir()} == dict.fromkeys(
        ("sovits-onnx.json", "voice.json", "t2s.onnx", "symbols.txt"), "the last export")


def test_a_run_of_gpt_sovits_is_not_written_over_and_fixtures_are_no_reference(tmp_path):
    (tmp_path / "lines.json").write_text(json.dumps({"top_k": 1, "lines": []}))
    with pytest.raises(SystemExit, match="not written over"):
        tool.write_fixtures(None, None, None, SYMBOLS, tmp_path)
    (tmp_path / "lines.json").write_text(json.dumps({"top_k": 1, "lines": [], "source": "tools/x.py --fixtures"}))
    with pytest.raises(SystemExit, match="held to themselves"):
        tool.against_reference(None, None, None, tmp_path)
    with pytest.raises(SystemExit, match="the kit's own clip"):
        tool.main(["--gpt-sovits", str(tmp_path), "--out", str(tmp_path / "o"), "--fixtures", str(tmp_path / "f"),
                   "--aux-wav", "x.wav"])


def test_hubert_with_tensors_missing_is_refused(tmp_path):
    transformers = pytest.importorskip("transformers")
    config = transformers.HubertConfig(hidden_size=16, num_hidden_layers=2, num_attention_heads=2, intermediate_size=16,
                                       conv_dim=(8, 8), conv_stride=(5, 2), conv_kernel=(10, 3), num_feat_extract_layers=2,
                                       num_conv_pos_embeddings=4, num_conv_pos_embedding_groups=2)
    whole = transformers.HubertModel(config)
    whole.save_pretrained(tmp_path / "whole")
    tool.Hubert(tmp_path / "whole")
    kept = {k: v for k, v in whole.state_dict().items() if not k.startswith("encoder.layers.1.")}
    whole.save_pretrained(tmp_path / "cut", state_dict=kept)
    with pytest.raises(ValueError, match="not whole"):
        tool.Hubert(tmp_path / "cut")


def test_a_missing_or_wrong_weights_file_is_named(tiny, tmp_path):
    folder, *_ = tiny
    for gpt, says in ((tmp_path / "none.ckpt", "none.ckpt"), (folder / "sovits.pth", "sovits.pth")):
        with pytest.raises(SystemExit, match=says):
            tool.Networks.load(tmp_path, gpt, folder / "sovits.pth")


def test_symbols_are_read_without_running_the_file():
    source = """
import os
os.mkdir("ran")
pad = "_"
c = ["b", "d"]
v = ["a1", "a2"]
ja_symbols = ["I", "N"]
arpa = {"AH0", "B"}
ko_symbols = ["ㄱ"]
yue_symbols = {"Yb", "Ya"}
symbols = [pad] + c + v
"""
    got = tool.read_symbols(source)
    marks = ["!", "?", "…", ",", ".", "-", "SP", "SP2", "SP3", "UNK"]
    assert got == sorted(["_", "b", "d", "a1", "a2", "I", "N", "AH0", "B", *marks]) + ["[", "]", "ㄱ", "Ya", "Yb"]
    assert not Path("ran").exists()
    with pytest.raises(SystemExit, match="not the symbol table"):
        tool.read_symbols("pad = '_'")
