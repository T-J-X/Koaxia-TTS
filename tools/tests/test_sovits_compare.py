"""The listening set and CPU measurements on small, generated PCM files only."""

import csv
import json
import sys
import wave
from pathlib import Path

import pytest

np = pytest.importorskip("numpy")
pytest.importorskip("scipy")
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import sovits_compare as tool  # noqa: E402


def tone(hz=200, rate=32000, level=0.25):
    return level * np.sin(2 * np.pi * hz * np.arange(rate // 4) / rate)


def run(folder, signals, seed=1234, rate=32000, sibling=False):
    folder.mkdir()
    lines = []
    for i, signal in enumerate(signals):
        with wave.open(str(folder / f"line{i}.wav"), "wb") as f:
            f.setparams((1, 2, rate, 0, "NONE", "not compressed"))
            f.writeframes(np.rint(signal * 32768).astype("<i2").tobytes())
        lines.append({"text": f"Private prompt {i}", "fragments": [{"ids": [1, 2], "tokens": [995, 994], "cut": False}],
                      "levels": {"seconds": len(signal) / rate, "pauses": []}, "joins_s": []})
    report = folder.with_suffix(".json") if sibling else folder / "report.json"
    report.write_text(json.dumps({"seed": seed, "lines": lines, "device": "CPU", "int8": False, "fp16": False}))
    return folder


def change(folder, edit):
    path = folder / "report.json"
    report = json.loads(path.read_text())
    edit(report)
    path.write_text(json.dumps(report))


def read_wav(path):
    with wave.open(str(path), "rb") as f:
        assert (f.getframerate(), f.getsampwidth(), f.getnchannels()) == (24000, 2, 1)
        return np.frombuffer(f.readframes(f.getnframes()), "<i2").astype(float) / 32768


def test_same_take_and_private_key(tmp_path, capsys):
    a = run(tmp_path / "private-base", [tone()], sibling=True)
    b = run(tmp_path / "private-test", [tone()])
    out = tmp_path / "blind"
    assert tool.main(["--pair", str(a), str(b), "--out", str(out), "--dtw"]) == 0
    summary = json.loads(capsys.readouterr().out)
    assert all(summary[k] == 1 for k in ("pairs", "same_phones", "same_tokens", "same_pcm"))
    assert summary["changed_fields"] == []
    assert summary["mcd_db"] == summary["dtw_mcd_db"] == {"median": 0, "p95": 0}
    raw = (out / "metrics.json").read_text()
    assert all(s not in raw for s in ("private-", "Private prompt", str(tmp_path), "995, 994"))
    report = json.loads(raw)
    assert report["summary"] == summary
    trial = report["trials"][0]
    assert trial["native_max_abs"] == 0
    assert trial["distance_24k"]["mcd_db"] == trial["distance_24k"]["dtw_mcd_db"] == 0
    assert trial["distance_24k"]["log_mel_corr"] == 1
    assert trial["distance_24k"]["max_abs"] == 0
    assert trial["baseline"]["pitch"]["median_hz"] == pytest.approx(200, abs=2)
    assert trial["baseline"]["pitch"]["spread_st"] < 0.5
    assert trial["baseline"]["joins"] is None
    assert trial["baseline"]["near_full_scale"] == 0
    assert trial["baseline"]["rate"] == 32000
    assert trial["baseline"]["listen_gain_db"] == 0


def test_blind_balance_replay_gain_and_labels(tmp_path):
    pairs = [(run(tmp_path / f"left{n}", [tone(150), tone(150)], n),
              run(tmp_path / f"right{n}", [tone(300, 48000, 0.75)] * 2, n, 48000))
             for n in (1234, 4321, 6000)]
    out = tmp_path / "blind"
    replay = tmp_path / "replay"
    tool.build(pairs, out, 10)
    tool.build(pairs, replay, 10)
    assert {p.relative_to(out): p.read_bytes() for p in out.rglob("*") if p.is_file()} == {
        p.relative_to(replay): p.read_bytes() for p in replay.rglob("*") if p.is_file()}
    report = json.loads((out / "metrics.json").read_text())
    assert report["blind_seed"] == 10
    assert report["summary"]["same_pcm"] == 0
    trials = report["trials"]
    assert sorted(t["candidate_side"] for t in trials) == ["A"] * 3 + ["B"] * 3
    assert sorted((t["seed"], t["line"]) for t in trials) == [(n, i) for n in (1234, 4321, 6000) for i in range(2)]
    listen = out / "listen"
    sheet = list(csv.DictReader((listen / "ratings.csv").read_text().splitlines()))
    assert len(sheet) == 6
    assert all(not v for row in sheet for k, v in row.items() if k != "trial")
    for row, trial in zip(sheet, trials):
        assert trial["trial"] == int(row["trial"])
        assert trial["distance_24k"]["mcd_db"] > 0
        assert trial["candidate"]["listen_gain_db"] == pytest.approx(-9.54, abs=0.1)
        for side in ("A", "B"):
            wav = read_wav(listen / f"{trial['trial']:03}-{side}.wav")
            assert np.sqrt((wav ** 2).mean()) == pytest.approx(0.25 / np.sqrt(2), abs=0.001)
            expect = 300 if side == trial["candidate_side"] else 150
            assert tool.pitch(wav)["median_hz"] == pytest.approx(expect, abs=3)


def test_native_length_peak_join_and_token_disagreement(tmp_path):
    x = tone()
    y = np.r_[x, np.zeros(320)]
    y[4000] = 0.9995
    a = run(tmp_path / "a", [x])
    b = run(tmp_path / "b", [y])

    def edit(report):
        report["chunks"] = 24
        report["lines"][0]["joins_s"] = [0.125]
        report["lines"][0]["blends_s"] = [[0.12, 0.14]]
        report["lines"][0]["fragments"][0]["tokens"].pop()

    change(b, edit)
    out = tmp_path / "out"
    summary = tool.build([(a, b)], out, 0)
    assert summary["same_pcm"] == summary["same_tokens"] == 0
    assert summary["same_phones"] == 1 and summary["changed_fields"] == ["chunks"]
    trial = json.loads((out / "metrics.json").read_text())["trials"][0]
    assert trial["native_max_abs"] is None
    got = trial["candidate"]
    assert got["samples"] == len(y) and got["near_full_scale"] == 1
    assert got["joins"]["ratios"][0] > 20 * got["joins"]["control_p95"]
    assert got["blends"][0]["max_step"] > 0.8
    assert got["blends"][0]["at_s"] == pytest.approx(0.125, abs=1 / 32000)
    assert trial["distance_24k"]["a_s"] == 0.25 and trial["distance_24k"]["b_s"] == 0.26
    assert np.max(np.abs(read_wav(out / "listen" / f"001-{trial['candidate_side']}.wav"))) <= 0.981


def test_single_pcm_unit_and_phoneme_change(tmp_path):
    x = tone()
    y = x.copy()
    y[0] += 1 / 32768
    a = run(tmp_path / "a", [x])
    b = run(tmp_path / "b", [y])
    change(b, lambda r: r["lines"][0]["fragments"][0].update(ids=[2, 1]))
    out = tmp_path / "out"
    summary = tool.build([(a, b)], out, 0)
    assert summary["same_pcm"] == summary["same_phones"] == 0 and summary["same_tokens"] == 1
    trial = json.loads((out / "metrics.json").read_text())["trials"][0]
    assert trial["native_max_abs"] == 1 / 32768


def test_no_mixing_settings_across_seeds(tmp_path):
    pairs = [(run(tmp_path / f"left{n}", [tone()], n), run(tmp_path / f"right{n}", [tone()], n)) for n in (1, 2)]
    change(pairs[1][1], lambda r: r.update(int8=True))
    with pytest.raises(tool.InvalidPair, match="settings changed"):
        tool.build(pairs, tmp_path / "out", 0)


def test_pitch_changes_and_unvoiced():
    sweep = np.r_[tone(150, 24000), tone(300, 24000)]
    assert tool.pitch(sweep)["spread_st"] == pytest.approx(12, abs=0.25)
    assert tool.pitch(np.zeros_like(sweep)) == {"voiced_frames": 0, "median_hz": None, "spread_st": None}


def test_heard_words_pooled_by_count(tmp_path):
    a = run(tmp_path / "a", [tone(), tone()])
    b = run(tmp_path / "b", [tone(), tone()])
    for d in (a, b):
        change(d, lambda r: r["lines"][0].update(text="Don't."))
    (a / "transcripts.txt").write_text("DON’T\nPrivate prompt 1, extra.\n", encoding="utf-8")
    (b / "transcripts.txt").write_text("\nPrivate word 1\n")
    result = tool.build([(a, b)], tmp_path / "out", 0, transcripts=True)
    assert result["baseline"] == {"errors": 1, "words": 4, "wer": 0.25}
    assert result["candidate"] == {"errors": 2, "words": 4, "wer": 0.5}
    assert "extra" not in (tmp_path / "out" / "metrics.json").read_text()
    (b / "transcripts.txt").write_text("Missing line\n")
    with pytest.raises(tool.InvalidPair, match="transcription"):
        tool.build([(a, b)], tmp_path / "other", 0, transcripts=True)


@pytest.mark.parametrize("edit", [
    lambda r: r.update(seed=4321),
    lambda r: r.update(seed=None),
    lambda r: r.update(error="private error"),
    lambda r: r.update(out_of_time=True),
    lambda r: r.update(unfinished={"line": 1}),
    lambda r: r["lines"][0].update(text="different private text"),
    lambda r: r["lines"][0]["levels"].update(seconds=3),
    lambda r: r["lines"][0].update(joins_s=[0.99]),
    lambda r: r["lines"][0].update(blends_s=[[0.1, 0.1]]),
    lambda r: r["lines"][0].update(blends_s=[[0.05, 0.15], [0.1, 0.2]]),
    lambda r: r["lines"][0].update(blends_s=[[0.0, 0.99]]),
    lambda r: r["lines"][0].update(fragments=[]),
])
def test_invalid_pairs_leave_no_set_or_private_output(tmp_path, capsys, edit):
    a = run(tmp_path / "private-base", [tone()])
    b = run(tmp_path / "private-test", [tone()])
    change(b, edit)
    with pytest.raises(SystemExit) as error:
        tool.main(["--pair", str(a), str(b), "--out", str(tmp_path / "blind")])
    assert error.value.code == 2
    assert set(tmp_path.iterdir()) == {a, b}
    assert "private" not in capsys.readouterr().err.lower()


def test_rejects_bad_inputs_and_existing_output(tmp_path):
    a = run(tmp_path / "a", [tone()])
    b = run(tmp_path / "b", [np.zeros_like(tone())])
    out = tmp_path / "out"
    with pytest.raises(tool.InvalidPair, match="silent"):
        tool.build([(a, b)], out, 0)
    with pytest.raises(tool.InvalidPair, match="one pair"):
        tool.build([(a, b), (a, b)], out, 0)
    with pytest.raises(tool.InvalidPair, match="new output"):
        tool.build([(a, b)], a, 0)
    assert (a / "line0.wav").exists()
    (b / "line0.wav").unlink()
    with pytest.raises(tool.InvalidPair, match="missing or extra"):
        tool.build([(a, b)], out, 0)
    assert not out.exists()


def test_no_output_in_checkout_or_through_symlink(tmp_path):
    root = tmp_path / "repo"
    (root / "tools").mkdir(parents=True)
    (root / "tools" / "make_kit.sh").touch()
    with pytest.raises(tool.InvalidPair, match="checkout"):
        tool.build([], root / "new" / "set", 0)
    link = tmp_path / "link"
    try:
        link.symlink_to(root, target_is_directory=True)
    except OSError:
        pytest.skip("no symlink permission")
    with pytest.raises(tool.InvalidPair, match="checkout"):
        tool.build([], link / "set", 0)
    assert list(root.iterdir()) == [root / "tools"]


def test_speaker_scores_stay_in_input_order_when_listening_sides_swap(tmp_path):
    a = run(tmp_path / "a", [tone(), tone()])
    b = run(tmp_path / "b", [tone(300), tone(300)])
    scores = iter([0.2, 0.5, 0.4, 0.8])
    summary = tool.build([(a, b)], tmp_path / "out", 8, speaker=lambda pcm, rate: next(scores))
    assert summary["speaker_cosine"] == pytest.approx({
        "baseline_median": 0.3, "candidate_median": 0.65, "paired_delta_median": 0.35})
    assert tool.unit_features([3, 4]) == pytest.approx([0.6, 0.8])
    for v in ([0, 0], [np.nan], [np.inf]):
        with pytest.raises(tool.InvalidPair):
            tool.unit_features(v)


def test_speaker_encoder_requires_pinned_weights(tmp_path):
    with pytest.raises(tool.InvalidPair, match="speaker weights"):
        tool.speaker_score(tmp_path, tmp_path / "clip.wav")


@pytest.mark.parametrize("flag", ["int8", "fp16"])
def test_check_padding_requires_full_precision_even_when_the_profiles_match(tmp_path, flag):
    a, b = (run(tmp_path / name, [tone()]) for name in ("a", "b"))
    for folder in (a, b):
        change(folder, lambda r: r.update(decoder_format=3, early=False, padded_decoder=folder == b, **{flag: True}))
    with pytest.raises(tool.InvalidPair, match="full-precision"):
        tool.build([(a, b)], tmp_path / "failed", 1234, check_padding=True)


def test_cut_take_can_be_heard_but_cannot_pass_a_padding_check(tmp_path):
    a, b = (run(tmp_path / name, [tone()]) for name in ("a", "b"))
    for folder in (a, b):
        change(folder, lambda r: r.update(decoder_format=3, early=False, padded_decoder=folder == b))
    change(b, lambda r: r["lines"][0]["fragments"][0].update(cut=True))
    result = tool.build([(a, b)], tmp_path / "listen", 1234)
    assert result["baseline_cut_fragments"] == 0 and result["candidate_cut_fragments"] == 1
    with pytest.raises(tool.InvalidPair, match="complete fragments"):
        tool.build([(a, b)], tmp_path / "failed", 1234, check_padding=True)
    change(b, lambda r: r["lines"][0]["fragments"][0].pop("cut"))
    result = tool.build([(a, b)], tmp_path / "older", 1234)
    assert result["candidate_cut_fragments"] is None


def test_check_padding_needs_two_effective_profiles_and_preserved_samples(tmp_path):
    a = run(tmp_path / "a", [tone()])
    b = run(tmp_path / "b", [tone() + 1 / 32768])
    change(a, lambda r: r.update(decoder_format=3, early=False, padded_decoder=False))
    change(b, lambda r: r.update(decoder_format=3, early=False, padded_decoder=True))
    result = tool.build([(a, b)], tmp_path / "ok", 1234, check_padding=True)
    assert result["same_tokens"] == 1 and result["same_pcm"] == 0
    for field in ({"early": True}, {"padded_decoder": False}, {"decoder_format": 2}, {"device": "different"}):
        old = (b / "report.json").read_bytes()
        change(b, lambda r: r.update(field))
        with pytest.raises(tool.InvalidPair, match="padding check needs"):
            tool.build([(a, b)], tmp_path / "failed", 1234, check_padding=True)
        (b / "report.json").write_bytes(old)
    for i, wrong in enumerate((tone()[:-1], tone() + 0.01, tone())):
        other = run(tmp_path / f"c{i}", [wrong])
        change(other, lambda r: r.update(decoder_format=3, early=False, padded_decoder=True))
        if i == 2:
            change(other, lambda r: r["lines"][0]["fragments"][0].update(tokens=[10]))
        with pytest.raises(tool.InvalidPair, match="limit on line 0"):
            tool.build([(a, other)], tmp_path / "failed", 1234, check_padding=True)
        assert not (tmp_path / "failed").exists()
