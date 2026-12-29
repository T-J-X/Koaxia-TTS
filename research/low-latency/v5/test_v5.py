"""Run with pytest. No model files, download or audio device needed."""

from __future__ import annotations

import hashlib
import json
import sys
from copy import deepcopy
from types import SimpleNamespace

import pytest

torch = pytest.importorskip("torch")
np = pytest.importorskip("numpy")
pytest.importorskip("soundfile")
from torch import nn

from assets import REPO, manifest, scratch, stage, verify
from decoder import CORE, FADE, FIRST_TOKENS, FUTURE, HOP, StepIndex, V5, omit_full_masks, quantize_blocks, tabulate
import replay
import format3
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


def test_private_outputs_never_extend_a_model_or_fixture(tmp_path):
    inputs = [tmp_path / name for name in ("model", "assets", "fixture")]
    for root in inputs:
        root.mkdir()
    alias = tmp_path / "other"
    alias.symlink_to(inputs[1], target_is_directory=True)
    for root in [*inputs, alias]:
        with pytest.raises(ValueError, match="outside the inputs"):
            format3.destination(root / "new" / "out", *inputs)
        assert not list(root.iterdir())
    used = tmp_path / "previous"
    used.mkdir()
    with pytest.raises(ValueError, match="fresh scratch"):
        format3.destination(used, *inputs)
    out = tmp_path / "model-sibling"
    assert format3.destination(out, *inputs) == out
    assert not out.exists()


def test_public_baseline_checks(monkeypatch):
    prompt = np.arange(3, dtype="<i8")
    monkeypatch.setattr(replay, "PROMPT_SHA256", hashlib.sha256(prompt.tobytes()).hexdigest())
    texts = (REPO / "app/sovits/tests/data/lines.txt").read_text(encoding="utf-8").splitlines()
    base = dict(device="CPU", fp16=False, int8=False, padded_decoder=False, fixed_cache=False, chunks=None,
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


def test_current_baseline_fails_closed(monkeypatch):
    prompt = np.arange(3, dtype="<i8")
    monkeypatch.setattr(replay, "PROMPT_SHA256", hashlib.sha256(prompt.tobytes()).hexdigest())
    texts = (REPO / "app/sovits/tests/data/lines.txt").read_text(encoding="utf-8").splitlines()
    base = dict(device="CPU", fp16=False, int8=False, padded_decoder=False, early_requested=False,
                early=False, padded_decoder_requested=False, fixed_cache=False, decoder_format=3,
                settings=replay.DEFAULTS, out_of_time=False, seed=1236,
                lines=[dict(text=t, runs=1, blends_s=[], joins_s=[], early_pieces_per_run=[0],
                            handoffs_per_run=[0], fragments=[dict(tokens=[1023], ids=[485], cut=False)])
                       for t in texts])
    for version in (2, 3):
        assert validate(base | dict(decoder_format=version), prompt, version) == 0.95
    velvet = base | dict(settings=replay.VELVET)
    assert validate(velvet, prompt, 3) == 0.9
    with pytest.raises(ValueError):
        validate(velvet | dict(decoder_format=2), prompt, 2)
    for field in ("speed: 0.9", "fragment_interval: 0.3", "top_p: 0.85"):
        with pytest.raises(ValueError):
            validate(base | dict(settings=replay.VELVET.replace(field, field + "1")), prompt, 3)
    with pytest.raises(ValueError):
        validate(base, prompt, 2)
    for key in ("fixed_cache", "early", "early_requested", "padded_decoder", "padded_decoder_requested",
                "int8", "fp16", "out_of_time"):
        for value in (0, True, None):
            with pytest.raises(ValueError):
                validate(base | {key: value}, prompt, 3)
    for change in (dict(chunks=None), dict(decoder_format=3.0), dict(error="stop"), dict(unfinished=0)):
        with pytest.raises(ValueError):
            validate(base | change, prompt, 3)
    for change in (dict(runs=True), dict(runs=2), dict(blends_s=[0]), dict(joins_s=[0]),
                   dict(handoffs_per_run=[False]), dict(early_pieces_per_run=[1])):
        d = deepcopy(base)
        d["lines"][-1].update(change)
        with pytest.raises(ValueError):
            validate(d, prompt, 3)
    for value in (None, True, 0):
        d = deepcopy(base)
        part = d["lines"][-1]["fragments"][0]
        if value is None:
            del part["cut"]
        else:
            part["cut"] = value
        with pytest.raises(ValueError):
            validate(d, prompt, 3)


def test_format3_fixture_is_bound_to_the_voice_and_all_phones(monkeypatch, tmp_path):
    words = tmp_path / "words"
    words.write_text("test", encoding="utf-8")
    (tmp_path / "symbols.txt").write_text("test\n", encoding="utf-8")
    ids = list(range(40))
    source = SimpleNamespace(KIT_WORDS=words, spoken=lambda symbols: (ids, []))
    monkeypatch.setitem(sys.modules, "export_sovits_onnx", source)
    voice = dict(transcript="test", clips=1, ge=[0.] * 1024, prompt=list(range(133)))
    ref = dict(ge=np.zeros((1, 1024, 1), "<f4"), prompt=np.arange(133, dtype="<i8"),
               ssl=np.zeros((1, 768, 267), "<f4"), refer=np.zeros((1, 1025, 237), "<f4"),
               sv_emb=np.zeros((1, 20480), "<f4"))
    assert format3.match(tmp_path, voice, ref, ids).keys() == ref.keys()
    for phones in [ids[:-1] + [0], [False] + ids[1:]]:
        with pytest.raises(ValueError):
            format3.match(tmp_path, voice, ref, phones)
    for change in (dict(ge=-ref["ge"]), dict(ssl=ref["ssl"].astype("f8")),
                   dict(prompt=ref["prompt"] + 1), dict(refer=ref["refer"][:, :, :-1]),
                   dict(sv_emb=ref["sv_emb"] + np.float32(np.nan))):
        with pytest.raises(ValueError):
            format3.match(tmp_path, voice, ref | change, ids)


@pytest.mark.parametrize("variant", ["pro", "turbo", "dev"])
def test_format3_identity_survives_wav_output(monkeypatch, tmp_path, variant):
    checks = []
    monkeypatch.setattr(sys, "path", list(sys.path))
    monkeypatch.setattr(torch, "set_num_threads", lambda n: None)
    monkeypatch.setattr(torch, "set_num_interop_threads", lambda n: None)
    monkeypatch.setattr(replay, "resident_mib", lambda: 30.)
    monkeypatch.setattr(replay, "validate", lambda *args: None)
    monkeypatch.setattr(format3, "public", checks.append)
    monkeypatch.setattr(format3, "match", lambda *args: None)
    monkeypatch.setattr(replay, "stage", lambda *args: None)
    monkeypatch.setattr(replay, "scratch", lambda path: path)
    (tmp_path / "sovits-onnx.json").write_text(json.dumps(dict(format=3, version="v2Pro", noise_scale=0.5)))
    (tmp_path / "voice.json").write_text("{}")
    (tmp_path / "lines.json").write_text(json.dumps(dict(prompt=[0], ref_ids=[1] * 40)))
    report = tmp_path / "base.json"
    report.write_text(json.dumps(dict(lines=[dict(fragments=[{}])], settings="test", seed=1234)))
    fixture = tmp_path / "ref.npz"
    np.savez(fixture, prompt=np.array([0]))
    pin = format3.sha(fixture)
    args = SimpleNamespace(onnx=tmp_path, fixtures=tmp_path, report=report, assets=tmp_path,
                           variant=variant, threads=2, out=tmp_path / "ok", lines=[0], no_warm_up=True,
                           rounds=1, profile=False, export_vocoder=False, fixture_sha256=pin)
    decoder = SimpleNamespace(rate=32000 if variant == "pro" else 48000, info={})
    monkeypatch.setattr(replay, "Pro", lambda *a, **kw: decoder)
    monkeypatch.setattr(replay, "V5", lambda *a, **kw: decoder)

    def take_stub(*unused):
        return np.ones(500, dtype="f"), dict(first_s=1., elapsed_s=2., rtf=2., playout_deficit_s=0., audio_s=1.)

    monkeypatch.setattr(replay, "take", take_stub)
    replay.run(args, tmp_path / "code")
    evidence = json.loads((args.out / "timings.json").read_bytes())
    assert checks == [tmp_path, tmp_path] and evidence["decoder_format"] == 3
    assert evidence["fixture_sha256"] == pin and (args.out / "line0.wav").is_file()

    def changed(*unused):
        fixture.write_bytes(b"changed")
        return take_stub()

    monkeypatch.setattr(replay, "take", changed)
    args.out = tmp_path / "bad"
    with pytest.raises(ValueError, match="changed"):
        replay.run(args, tmp_path / "code")
    assert not (args.out / "timings.json").exists()
    with pytest.raises(ValueError, match="SHA-256"):
        replay.run(args, tmp_path / "code")


@pytest.mark.parametrize("speed,frames", [(0.9, 41), (0.95, 38)])
def test_both_decoders_use_the_report_speed(speed, frames):
    tokens = [1] * 18
    seen = []
    pro = replay.Pro.__new__(replay.Pro)
    pro.split, pro.speed, pro.ge = True, speed, None
    pro.latent, pro.sound = None, None

    def decoded(_, __, line, factor, padded):
        seen.append(factor)
        assert not padded and line["noise"].shape[-1] == frames
        return np.zeros((1, 1, frames * 640), "f")

    pro.decoded = decoded
    assert len(next(pro.decode(tokens, [1], 1234))) == frames * 640
    turbo = V5.__new__(V5)
    turbo.speed, turbo.variant = speed, "turbo"
    turbo.features = turbo.spec = turbo.ge = turbo.mel = None

    def encode(codes, ids, spec, ge, factor):
        seen.append(factor)
        return [torch.zeros(2 * frames)]

    turbo.model = SimpleNamespace(decode_encp=encode)
    turbo.whole = lambda model, features, target, ref: target
    turbo.vocode = lambda mel: mel.repeat_interleave(HOP)
    assert len(next(turbo.decode(tokens, [1], 1234))) == frames * 2 * HOP
    assert seen == [speed, speed]


def test_vocoder_mask_blocks_biased_edges():
    from vocoder import Masked

    class Block(nn.Module):
        def forward(self, x, mask):
            return torch.nn.functional.avg_pool1d(x, 3, stride=1, padding=1) * mask

    net = nn.Module()
    net.conv_pre = nn.Conv1d(1, 2, 3, padding=1)
    net.ups = nn.ModuleList([nn.ConvTranspose1d(2, 1, 4, stride=2, padding=1)])
    net.resblocks = nn.ModuleList([Block()])
    net.num_kernels = 1
    net.conv_post = nn.Conv1d(1, 1, 3, padding=1)
    for param in net.parameters():
        nn.init.constant_(param, 0.125)
    model = Masked(net)
    clean = model(torch.ones(1, 1, 7), torch.ones(1, 1, 7))
    padded = model(torch.tensor([[[1.] * 7 + [19.] * 5]]), torch.tensor([[[1.] * 7 + [0.] * 5]]))
    torch.testing.assert_close(clean, padded[..., :14])
    assert not padded[..., 14:].count_nonzero()


def test_pro_peak_handling_matches_each_rust_decoder():
    pro = replay.Pro.__new__(replay.Pro)
    pro.ge = np.zeros((1, 1024, 1), "f")
    loud = np.full((1, 1, 3 * 640), 1.25, dtype="f")
    pro.speed = 0.95
    pro.split = False
    pro.session = SimpleNamespace(run=lambda names, line: (loud,))
    assert np.all(next(pro.decode([1], [2], 1)) == 1.)
    pro.split = True
    pro.latent, pro.sound = None, None
    pro.decoded = lambda *args: loud
    with pytest.raises(ValueError, match="invalid sample"):
        next(pro.decode([1], [2], 1))
    loud.fill(.5)
    assert np.all(next(pro.decode([1], [2], 1)) == .5)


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

    rows = [{"first_s": 2.0, "elapsed_s": 6.2, "audio_s": 1., "playout_deficit_s": 3.4, "arrivals": [(2.0, 0), (6.0, 28800)]},
            {"first_s": 4.0, "elapsed_s": 4.2, "audio_s": 1., "playout_deficit_s": 0.0, "arrivals": [(4.0, 0)]}]
    result = playback(rows, 48000)
    assert result["first_within_4_8"] == 2
    assert result["continuous_within_4_8"] == 1
    assert result["continuous_start_median_s"] == pytest.approx(4.7)
    assert result["first_gaps_s"] == pytest.approx([3.4])


def test_warm_nearest_rank_keeps_interpolation_and_deadline_ties():
    pytest.importorskip("onnxruntime")
    pytest.importorskip("torchaudio")
    from compare import playback

    rows = [dict(first_s=t, elapsed_s=10., audio_s=2., playout_deficit_s=d, arrivals=[(t, 0), (t + 1 + d, 48000)])
            for t, d in [(1, 0), (2, 0), (3, 1), (4.8, 0), (4.8, 1.2), (6, 1)]]
    result = playback(rows, 48000, warm=True)
    assert result["first_within_4_8"] == 5 and result["continuous_within_4_8"] == 4
    assert result["continuous_start_median_s"] == pytest.approx(4.4)
    assert result["continuous_start_p95_s"] == pytest.approx(6.75)
    assert result["warm_nearest_rank"] == dict(
        n=6, first_s=dict(p50=3, p95=6, at_least_4_8=3, equal_4_8=2),
        continuous_start_s=dict(p50=4, p95=7, at_least_4_8=3, equal_4_8=1))
    assert playback(rows, 48000, warm=False)["warm_nearest_rank"] is None


@pytest.fixture
def comparison(tmp_path, monkeypatch):
    pytest.importorskip("onnxruntime")
    pytest.importorskip("torchaudio")
    import compare

    # Exercise the real CLI checks with synthetic fixture bytes and no model.
    fixture = tmp_path / "ref.npz"
    np.savez(fixture, sv_emb=np.ones(1))
    pin = hashlib.sha256(fixture.read_bytes()).hexdigest()
    (tmp_path / "sv.onnx").write_bytes(b"graph")
    (tmp_path / "voice.json").write_bytes(b"voice")
    receipt = tmp_path / "receipt.json"
    receipt.write_text(json.dumps(dict(fixture_sha256=pin, legacy_manifest=format3.LEGACY,
                                       reference_manifest=format3.REFERENCE,
                                       speaker_sha256=format3.sha(tmp_path / "sv.onnx"),
                                       voice_sha256=format3.sha(tmp_path / "voice.json"))))
    monkeypatch.setattr(format3, "public", lambda path: None)
    monkeypatch.setattr(compare.torch, "set_num_threads", lambda n: None)
    speaker = SimpleNamespace(run=lambda *args: (np.ones(1),))
    monkeypatch.setattr(compare.ort, "InferenceSession", lambda *args, **kw: speaker)
    monkeypatch.setattr(compare.sf, "read", lambda *args, **kw: (np.ones(4800, dtype="f"), 48000))
    monkeypatch.setattr(compare.torchaudio.functional, "resample", lambda x, *args: x)
    monkeypatch.setattr(compare.torchaudio.compliance.kaldi, "fbank", lambda x, **kw: x)
    folders = [tmp_path / name for name in ("turbo", "table")]
    reports = []
    for folder in folders:
        folder.mkdir()
        wav = b"synthetic"
        (folder / "line0.wav").write_bytes(wav)
        row = dict(line=0, cycle=0, first_s=1., elapsed_s=1.01, playout_deficit_s=0., audio_s=.1, arrivals=[[1., 0]],
                   wav_sha256=hashlib.sha256(wav).hexdigest(), fp32_sha256="a" * 64, joins=[])
        repeat = dict(row, cycle=1, first_s=99., elapsed_s=99.01, arrivals=[[99., 0]])
        reports.append(dict(variant=folder.name, settings=replay.DEFAULTS, device="CPU", threads=2,
                            cpu_affinity=[0, 2], sample_rate=48000, seed=1234, inputs_sha256="b" * 64,
                            decoder_format=3, fixture_sha256=pin, warmup=dict(row), runs=[row, repeat]))

    def run(*options, version=3, use_receipt=None):
        if (version == 3 if use_receipt is None else use_receipt):
            options = (*options, "--receipt", str(receipt))
        (tmp_path / "sovits-onnx.json").write_text(json.dumps(dict(format=version)))
        for folder, report in zip(folders, reports, strict=True):
            (folder / "timings.json").write_text(json.dumps(report))
        monkeypatch.setattr(sys, "argv", ["compare.py", str(tmp_path), str(tmp_path), *map(str, folders), *options])
        compare.main()

    return SimpleNamespace(run=run, reports=reports, fixture=fixture, module=compare)


@pytest.mark.parametrize("version,archived", [(2, True), (2, False), (3, False)])
def test_compare_valid_replays_only_rank_warm_cycle_zero(comparison, capsys, version, archived):
    for report in comparison.reports:
        if archived:
            del report["decoder_format"], report["fixture_sha256"]
        else:
            report["decoder_format"] = version
    comparison.run("--exact", version=version)
    result = [json.loads(line) for line in capsys.readouterr().out.splitlines()]
    assert [r["variant"] for r in result] == ["turbo", "table"]
    for r in result:
        summary = r["playback"]["warm_nearest_rank"]
        assert summary["n"] == 1 and summary["first_s"]["p95"] == 1.
    for report in comparison.reports:
        report["warmup"] = None
    comparison.run(version=version)
    cold = [json.loads(line) for line in capsys.readouterr().out.splitlines()]
    assert len(cold) == 2 and all(r["playback"]["warm_nearest_rank"] is None for r in cold)


@pytest.mark.parametrize("case", ["mixed", "missing", "orphan", "stripped", "wrong", "seed", "inputs", "exact", "settings", "cold", "rust"])
def test_compare_rejects_before_printing(comparison, capsys, case):
    a, b = comparison.reports
    options = []
    if case == "mixed":
        b["decoder_format"] = 2
    elif case == "missing":
        del b["fixture_sha256"]
    elif case == "orphan":
        del b["decoder_format"]
    elif case == "stripped":
        for report in (a, b):
            del report["decoder_format"], report["fixture_sha256"]
    elif case == "wrong":
        a["fixture_sha256"] = b["fixture_sha256"] = "c" * 64
    elif case == "seed":
        b["seed"] = 1235
    elif case == "inputs":
        b["inputs_sha256"] = "d" * 64
    elif case == "settings":
        b["settings"] = replay.VELVET
    elif case == "cold":
        b["warmup"] = None
    elif case == "exact":
        b["runs"][0]["fp32_sha256"] = "e" * 64
        options = ["--exact"]
    else:
        options = ["--rust", "unused"]
    with pytest.raises(ValueError):
        comparison.run(*options)
    assert capsys.readouterr().out == ""


@pytest.mark.parametrize("mutation", [
    dict(device="GPU"), dict(threads=8), dict(threads=True), dict(cpu_affinity=[0, 1]),
    dict(cpu_affinity=[0, False]), dict(cpu_affinity=[]), dict(cpu_affinity=[2, 0]),
])
def test_compare_requires_paired_cpu_settings(comparison, capsys, mutation):
    comparison.reports[1].update(mutation)
    with pytest.raises(ValueError):
        comparison.run()
    assert capsys.readouterr().out == ""


@pytest.mark.parametrize("field", ["fingerprint", "repeat", "duration", "clock", "deficit", "order", "offset", "warmup"])
def test_compare_rejects_bad_arrivals_and_digests(comparison, capsys, field):
    for report in comparison.reports:
        row, repeat = report["runs"]
        if field == "fingerprint":
            row["fp32_sha256"] = repeat["fp32_sha256"] = None
        elif field == "repeat":
            repeat["fp32_sha256"] = "c" * 64
        elif field == "duration":
            repeat["audio_s"] *= 2
        elif field == "clock":
            repeat["elapsed_s"] = 1.
        elif field == "deficit":
            row.update(arrivals=[[1., 0], [1.5, 1000]], elapsed_s=1.6)
        elif field == "order":
            row["arrivals"] = [[1., 0], [.99, 12]]
        elif field == "offset":
            row["arrivals"] = [[1., 0], [1., 4800]]
        else:
            report["warmup"]["first_s"] = 1.01
    with pytest.raises(ValueError):
        comparison.run("--exact")
    assert capsys.readouterr().out == ""


def test_speaker_receipt_checked_before_loading_graph(comparison, capsys, monkeypatch):
    monkeypatch.setattr(comparison.module.ort, "InferenceSession", lambda *a, **kw: pytest.fail("loaded"))
    with pytest.raises(ValueError):
        comparison.run(use_receipt=False)
    with pytest.raises(ValueError):
        comparison.run(version=2, use_receipt=True)
    comparison.fixture.with_name("sv.onnx").write_bytes(b"changed")
    with pytest.raises(ValueError, match="speaker"):
        comparison.run()
    assert capsys.readouterr().out == ""


@pytest.mark.parametrize("case", ["fixture_changed", "late_nonfinite"])
def test_compare_stages_entire_output(comparison, capsys, monkeypatch, case):
    vectors = comparison.module.vectors

    def change(*args):
        result = vectors(*args)
        if args[0].name == "table":
            if case == "fixture_changed":
                comparison.fixture.write_bytes(b"changed")
            else:
                result[-1]["control_p95"] = float("nan")
        return result

    monkeypatch.setattr(comparison.module, "vectors", change)
    with pytest.raises(ValueError):
        comparison.run()
    assert capsys.readouterr().out == ""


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
