"""Run with pytest. No model files, download or audio device needed."""

from __future__ import annotations

import hashlib
from types import SimpleNamespace

import pytest

torch = pytest.importorskip("torch")
np = pytest.importorskip("numpy")
pytest.importorskip("soundfile")
from torch import nn

from assets import REPO, manifest, scratch, stage, verify
from decoder import CORE, FADE, FIRST_TOKENS, FUTURE, HOP, StepIndex, V5, omit_full_masks, quantize_blocks, tabulate
import replay
from replay import profile_tables, spread, take, validate


def test_manifest_and_paths(tmp_path):
    files = list(manifest())
    assert len(files) == len({p for p, _, _ in files})
    assert sum(n for p, n, _ in files if p.endswith(".pth")) == 1_590_552_824
    assert all(len(h) == 64 and int(h, 16) for _, _, h in files)
    with pytest.raises(ValueError):
        scratch(REPO / "research/test")
    empty = tmp_path / "empty"
    empty.write_bytes(b"")
    with pytest.raises(ValueError, match="SHA-256"):
        verify(empty, 0, "a" * 64)
    with pytest.raises(FileNotFoundError):
        stage(tmp_path, tmp_path / "isolated", "v5turbo")


def test_public_baseline_checks(monkeypatch):
    prompt = np.arange(3, dtype="<i8")
    monkeypatch.setattr(replay, "PROMPT_SHA256", hashlib.sha256(prompt.tobytes()).hexdigest())
    texts = (REPO / "app/sovits/tests/data/lines.txt").read_text(encoding="utf-8").splitlines()
    base = dict(device="CPU", fp16=False, int8=False, padded_decoder=False, chunks=None,
                settings=replay.DEFAULTS, out_of_time=False, seed=1234,
                lines=[{"text": t, "fragments": [{"tokens": [1023], "ids": [485]}]} for t in texts])
    validate(base, prompt)
    with pytest.raises(ValueError):
        validate(base, prompt + 1)
    for change in (dict(seed=0), dict(chunks=24), dict(fp16=True), dict(settings=""), dict(lines=[])):
        with pytest.raises(ValueError):
            validate(base | change, prompt)
    base["lines"][0]["fragments"][0]["tokens"] = [1024]
    with pytest.raises(ValueError):
        validate(base, prompt)


def test_padding_is_preserved():
    flags = torch.tensor([[True, True], [True, False]])
    estimator = SimpleNamespace(prepare_static_cache=lambda mask: {"mask": mask, "other": 42})
    omit_full_masks(estimator)
    assert estimator.prepare_static_cache(flags)["mask"] is flags
    assert estimator.prepare_static_cache(flags[:1]) == {"mask": None, "other": 42}
    assert estimator.prepare_static_cache(flags.float())["mask"] is not None


def test_quantization_is_limited_to_blocks():
    if torch.backends.quantized.engine == "none":
        pytest.skip("No dynamic int8 backend")
    blocks = nn.Sequential(nn.Linear(4, 8), nn.GELU(), nn.Linear(8, 4)).eval()
    outer = SimpleNamespace(transformer_blocks=blocks, proj_out=nn.Linear(4, 4))
    assert quantize_blocks(outer)["quantized_layers"] == 2
    assert outer.proj_out.weight.dtype == torch.float32
    assert torch.isfinite(blocks(torch.zeros(1, 3, 4))).all()


@pytest.mark.parametrize("steps", [4, 32])
def test_only_legal_steps(steps):
    index = StepIndex(steps)
    for j in range(steps):
        assert index(torch.tensor([j / steps])).item() == j
    for bad in (-1.0, 1.0, 0.1, float("nan"), float("inf")):
        with pytest.raises(ValueError):
            index(torch.tensor([bad]))


@pytest.mark.parametrize("steps", [4, 32])
def test_table_is_exact_and_load_is_strict(steps):
    def norm(size):
        module = nn.Module()
        module.silu = nn.SiLU()
        module.linear = nn.Linear(3, size)
        return module

    def estimator():
        e = nn.Module()
        e.time_embed = nn.Sequential(nn.Unflatten(0, (1, 1)), nn.Linear(1, 3))
        e.d_embed = None
        e.depth = 1
        block = nn.Module()
        block.attn_norm = norm(18)
        e.transformer_blocks = nn.ModuleList([block])
        e.norm_out = norm(6)
        return e

    def outputs(e, time):
        emb = e.time_embed(time)
        return [n.linear(n.silu(emb)) for n in (e.transformer_blocks[0].attn_norm, e.norm_out)]

    baseline = estimator()
    folded = estimator()
    weights = {"cfm.estimator." + k: x for k, x in baseline.state_dict().items()}
    tabulate(folded, weights, steps)
    folded.load_state_dict({k.removeprefix("cfm.estimator."): v for k, v in weights.items()}, strict=True)
    for j in range(steps):
        time = torch.tensor([j / steps])
        for a, b in zip(outputs(baseline, time), outputs(folded, time), strict=True):
            assert torch.equal(a, b)
    profile = profile_tables(baseline, steps)
    assert profile["original_ms"]["n"] == profile["lookup_ms"]["n"] == 20


@pytest.mark.parametrize("mode,first_context", [("prefix", 475), ("short", 128), ("short-int8", 128)])
def test_prefix_is_incremental_and_the_suffix_is_not_repeated(mode, first_context):
    decoder = V5.__new__(V5)
    decoder.variant = mode
    decoder.features = decoder.mel = torch.zeros(1, 1, 475)
    decoder.model = None
    seen, contexts = [], []

    def encode(codes):
        seen.append(codes.size(-1))
        return torch.arange(102 if codes.size(-1) == FIRST_TOKENS else 350).reshape(1, 1, -1).float()

    def whole(_, features, target, prompt):
        contexts.append((features.size(-1), target.size(-1), prompt.size(-1)))
        return target

    decoder.whole = whole
    decoder.vocode = lambda mel: mel.flatten().repeat_interleave(HOP)
    received = []

    def receive_rest():
        received.append(True)
        return torch.arange(FIRST_TOKENS, 83).reshape(1, 1, -1)

    stream = decoder.prefix(torch.arange(FIRST_TOKENS).reshape(1, 1, -1), receive_rest, encode)
    first = next(stream)
    assert seen == [FIRST_TOKENS] and not received
    assert len(first) == (CORE - FADE) * HOP
    assert contexts == [(first_context, CORE + FUTURE, first_context)]
    audio = np.concatenate([first, *stream])
    assert seen == [FIRST_TOKENS, 83] and received == [True]
    assert contexts[-1] == (475, 350 - CORE, 475)
    np.testing.assert_allclose(audio, np.repeat(np.arange(350), HOP), rtol=1e-6)


def test_combined_variant_dispatches_the_same_token_prefix():
    decoder = V5.__new__(V5)
    decoder.variant = "short-int8"

    def chunks(head, receive_rest, encode):
        yield head.flatten()
        yield receive_rest().flatten()

    decoder.prefix = chunks
    head, tail = decoder.decode(list(range(35)), [1], 1234)
    assert head.tolist() == list(range(FIRST_TOKENS))
    assert tail.tolist() == list(range(FIRST_TOKENS, 35))


def test_arrival_gate_can_pass_while_playback_stalls():
    pytest.importorskip("onnxruntime")
    pytest.importorskip("torchaudio")
    from compare import playback

    rows = [{"first_s": 2.0, "playout_deficit_s": 3.4, "arrivals": [(2.0, 0), (6.0, 28800)]},
            {"first_s": 4.0, "playout_deficit_s": 0.0, "arrivals": [(4.0, 0)]}]
    result = playback(rows, 48000)
    assert result["first_within_4_8"] == 2
    assert result["continuous_within_4_8"] == 1
    assert result["continuous_start_median_s"] == pytest.approx(4.7)
    assert result["first_gaps_s"] == pytest.approx([3.4])


def test_measurement_counts_pauses_and_rejects_bad_pcm():
    line = {"fragments": [{"tokens": [], "ids": [], "audio_s": 0.6}] * 2}
    decoder = SimpleNamespace(rate=100, decode=lambda *_: [np.ones(10), np.ones(20)])
    audio, row = take(decoder, line, 1234)
    assert len(audio) == 120 and row["audio_s"] == 1.2
    assert row["joins"] == [10, 70]
    assert row["playout_deficit_s"] >= 0
    assert [pos for _, pos in row["arrivals"]] == [0, 10, 60, 70]
    assert spread(range(1, 21)) == {"n": 20, "median": 10.5, "p95": pytest.approx(19.05)}
    for block in (np.array([float("nan")]), np.zeros(0), np.zeros(30), np.ones(29)):
        decoder.decode = lambda *_, block=block: [block]
        with pytest.raises(ValueError):
            take(decoder, line, 1234)
