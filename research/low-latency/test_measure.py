"""Fast checks for the offline measurement and listening tools. No checkpoints needed."""
from __future__ import annotations

import hashlib
import json
from pathlib import Path
import random
import struct

import numpy as np
import pytest
import soundfile as sf

from blind import build, match, settings
from measure import LINES, SUITES, parity, playout, rank, row, summarize, text_sha
from piper_bench import pcm_metrics
from prepare import outside_checkout
from score import checked_paths, contrasts, edits, end_movement, joins, pitch_span


def test_nearest_rank_and_edit_distance():
    assert rank(list(range(1, 21)), 50) == 10
    assert rank(list(range(1, 21)), 95) == 19
    with pytest.raises(ValueError):
        rank([float("nan")], 95)
    assert edits("abc", "axcd") == 2
    assert edits("a simple test".split(), "a test".split()) == 1
    assert edits("", "xy") == 2
    assert edits([], []) == 0


def test_held_out_texts_have_an_independent_fingerprint():
    assert len(LINES) == 6 and len(SUITES["challenge"]) == 12
    assert not set(LINES) & set(SUITES["challenge"])
    assert text_sha(LINES) != text_sha(SUITES["challenge"])
    assert text_sha(LINES) != text_sha(list(reversed(LINES)))


@pytest.mark.parametrize("kind", ["student", "extra", "replay", "warm", "cold"])
def test_checked_take_hashes_and_text(tmp_path, kind):
    suite = "challenge" if kind == "extra" else "parity"
    pattern = "cold-line{}.wav" if kind == "cold" else "line{}.wav"
    start = int(kind == "student")
    args = (tmp_path, suite, pattern, start)
    lines = SUITES[suite]
    paths = [tmp_path / pattern.format(i+start) for i in range(len(lines))]
    for i, path in enumerate(paths):
        path.write_bytes(bytes([i]))
    digests = [hashlib.sha256(p.read_bytes()).hexdigest() for p in paths]
    takes = [dict(line=i, round=int(kind != "cold"), cycle=0, wav_sha256=d)
             for i, d in enumerate(digests)]
    report = tmp_path / "report.json"
    meta = dict(suite=suite, lines_sha256=text_sha(lines))
    if kind == "student":
        from score import LINES as script
        report = tmp_path / "audio.json"
        meta.update(lines_sha256=hashlib.sha256(script.read_bytes()).hexdigest(), wav_sha256=digests)
    elif kind == "replay":
        report = tmp_path / "timings.json"
        meta.update(runs=takes)
    elif kind == "extra":
        with pytest.raises(ValueError, match="extra suites"):
            checked_paths(*args)
        meta.update(wav_sha256=digests)
    else:
        meta.update(takes=takes)
    report.write_text(json.dumps(meta), encoding="utf-8")
    assert checked_paths(*args) == paths
    paths[-1].write_bytes(b"changed")
    with pytest.raises(ValueError, match="renderer"):
        checked_paths(*args)
    if kind in ("warm", "cold", "replay"):
        takes.reverse()
        report.write_text(json.dumps(meta), encoding="utf-8")
        with pytest.raises(ValueError, match="out-of-order"):
            checked_paths(*args)
    else:
        meta["lines_sha256"] = "x"
        report.write_text(json.dumps(meta), encoding="utf-8")
        with pytest.raises(ValueError, match="text"):
            checked_paths(*args)


def test_prosody_pairs_preserve_words_and_handle_missing_pitch():
    lines = SUITES["prosody"]
    assert len(lines) == 12 and not set(lines) & set(SUITES["challenge"] + LINES)
    x = np.arange(16000)/16000
    flat = np.sin(2*np.pi*150*x)
    rise = np.where(x < .72, flat, np.sin(2*np.pi*250*x))
    assert end_movement(flat) == 0
    assert end_movement(rise) > 7
    assert end_movement(flat*0) is None
    a = dict(seconds=1, pitch_span_st=2, end_movement_st=None, rms_db=-20)
    b = dict(a, seconds=2, end_movement_st=3, rms_db=-21)
    pairs = contrasts(lines, [a, b]*6)
    assert [pair["punctuation"] for pair in pairs] == list("???!!!")
    assert pairs[0]["delta"] == dict(seconds=1, pitch_span_st=0, end_movement_st=None, rms_db=-1)
    with pytest.raises(ValueError, match="mismatched"):
        contrasts(["First.", "Other?"], [a, b])


def test_pcm_timing_spans_frame_splits_and_uses_latest_deficit():
    # A 20 ms quiet window, 20 ms tone and 20 ms quiet. The second
    # packet ends 10 ms into the tone. Playback needs 40 ms of buffering.
    data = struct.pack("<1440h", *([0] * 480 + [1500] * 480 + [0] * 480))
    pcm, times = pcm_metrics([data[:480], data[480:1440], data[1440:]], [10, 30, 80])
    assert data == pcm and times["samples"] == 1440
    assert times["onset_ms"] == 20 and times["active_ms"] == 80
    assert times["prebuffer_ms"] == 40
    report = dict(mode="test", load_ms=200, peak_rss_mib=8)
    take = dict(**times, round=0, line=3, wall_ms=90, cpu_ticks=3, tokens=2, prefill_ms=3,
                step_ms=1, condition_ms=0, decoder_ms=3, tokens_sha256="x", wav_sha256="y")
    warm = row(report, take, 0, False, 100)
    assert warm["first_ms"] == 10 and warm["playable_ms"] == 70 and warm["cpu_s_per_s"] == 0.5
    assert warm["rtf"] == 1.5
    cold = row(report, take, 0, True, 100)
    assert cold["first_ms"] == 210 and cold["playable_ms"] == 270 and cold["wall_ms"] == 290
    assert cold["rtf"] == warm["rtf"]
    assert times["energy_sample"] == 487
    assert cold["onset_0_ms"] == pytest.approx(240 + 7/24) and cold["dry_0_ms"] == 40
    assert warm["onset_80_ms"] == pytest.approx(110 + 7/24) and warm["dry_80_ms"] == 0
    control = dict(warm, mode="sentence")
    assert parity([control, warm])["test"]["samples"] == 0
    staged = parity([dict(control, mode="pipeline"), dict(warm, mode="staged", wav_sha256="different")])
    assert staged["staged"]["reference"] == "pipeline" and staged["staged"]["wav_sha256"] == 1
    assert parity([control, dict(warm, mode="chunks", samples=1)])["chunks"]["samples"] == 1
    for field in ("tokens_sha256", "line", "samples"):
        with pytest.raises(ValueError):
            parity([control, dict(warm, **{field: 99})])
    assert summarize([warm, cold])["test"]["gaps"] == 2
    assert summarize([warm, cold])["test"]["gaps_after_80_ms"] == 0
    assert summarize([warm, cold])["test"]["aggregate_rtf"] == 1.5
    with pytest.raises(ValueError, match="arrival sequence"):
        row(report, dict(take, arrivals=[(10, 200), (9, 1240)]), 0, False, 100)
    with pytest.raises(ValueError, match="arrival trace"):
        row(report, dict(take, prebuffer_ms=0), 0, False, 100)
    first = dict(codes=1, fill_ms=5, acoustic_ms=2, wave_ms=2)
    observed = row(report, dict(take, initial=first), 0, True, 100)
    assert observed["initial_codes"] == 1 and observed["initial_fill_ms"] == 5
    with pytest.raises(ValueError, match="first block"):
        row(report, dict(take, initial=dict(first, wave_ms=4)), 0, True, 100)
    with pytest.raises(ValueError):
        row(report, dict(take, samples=1439), 0, False, 100)
    with pytest.raises(ValueError):
        pcm_metrics([bytes(240)], [0])


def test_callback_replay_matches_a_sample_queue():
    # Include exact tick boundaries, partial frames and a gap shorter than
    # one interrupt. The source onset may be on either side of an underrun.
    rng = random.Random(1234)
    for _ in range(60):
        times = sorted([100] + [rng.randrange(100, 550) for _ in range(12)])
        trace = [(when, rng.randrange(1, 1000)) for when in times]
        for hold in (0, 80):
            queue = played = 0
            at = 100 + hold
            remaining = trace.copy()
            times = []
            while queue or remaining:
                while remaining and remaining[0][0] <= at:
                    queue += remaining.pop(0)[1]
                available = min(queue, 240)
                times.extend(at + i / 24 for i in range(available))
                queue -= available
                played += 240 if remaining else available
                at += 10
            for onset in range(0, len(times), 137):
                assert playout(trace, onset, hold) == pytest.approx(
                    (times[onset], (played - len(times)) / 24))
    assert playout([(0, 239), (9.99, 1)], 0, 0) == (0, 1/24)
    assert playout([(5, 240), (15, 8)], 0, 0) == (5, 0)
    _, times = pcm_metrics([bytes(480), struct.pack("<240h", *([1500]*240))], [10, 510])
    assert times["onset_ms"] == 0 and times["energy_sample"] == 247
    assert playout(times["arrivals"], times["energy_sample"], 0) == pytest.approx((510 + 7/24, 490))
    with pytest.raises(ValueError):
        playout([(0, 12)], 20, 0)


def test_refuses_output_in_checkout_even_via_symlink(tmp_path):
    scratch = tmp_path / "alias"
    scratch.symlink_to(Path(__file__).parent, target_is_directory=True)
    with pytest.raises(ValueError):
        outside_checkout(scratch / "results")


def test_matches_levels_without_clipping_and_flags_silence():
    a = np.sin(2 * np.pi * np.arange(16000) * 200 / 16000)
    assert pitch_span(a) == 0
    assert pitch_span(a * 0) is None
    x, y = match(a, a * 0.1)
    assert np.allclose(x, y) and np.max(np.abs(x)) < 1
    with pytest.raises(ValueError):
        match(a, a * 0)


def test_blind_replay_requires_identical_semantic_inputs():
    a = dict(variant="pro", sample_rate=32000, device="CPU", threads=2,
             seed=42, settings="fixed", inputs_sha256="a"*64)
    b = dict(a, variant="turbo", sample_rate=48000)
    assert settings([a, b], "parity", True)[:3] == ("replay", "pro", "turbo")
    for k, v in (("inputs_sha256", "b"*64), ("settings", "other"), ("seed", 41), ("sample_rate", 32000)):
        with pytest.raises(ValueError):
            settings([a, dict(b, **{k: v})], "parity", True)


def test_blind_session_balanced_key_and_seed_check(tmp_path):
    pairs = []
    for seed in range(3):
        pair = []
        for arm in ("sentence", "pipeline"):
            root = tmp_path / f"{arm}-{seed}"
            root.mkdir()
            takes = []
            for i in range(len(LINES)):
                file = root / f"line{i}.wav"
                sf.write(file, np.sin(np.arange(4800)/12), 24000)
                digest = hashlib.sha256(file.read_bytes()).hexdigest()
                takes.append(dict(line=i, round=1, wav_sha256=digest))
            report = dict(mode=arm, seed=seed, device="CPU", ort="test", int8=False, first_tokens=9,
                          threads=2, takes=takes, suite="parity", lines_sha256=text_sha(LINES))
            (root / "report.json").write_text(json.dumps(report))
            pair.append(root)
        pairs.append(pair)
    build(tmp_path / "pack", pairs, random.Random(1234))
    with pytest.raises(ValueError, match="same measured lines"):
        build(tmp_path / "mismatch", pairs, random.Random(1234), "challenge")
    key = json.loads((tmp_path / "pack/key.json").read_text())["key"]
    assert len(key) == 18
    assert len(list((tmp_path / "pack/listen").glob("*.wav"))) == 36
    assert all(sum(x["baseline"] == "A" and x["seed"] == seed for x in key) == 3 for seed in range(3))
    with pytest.raises(ValueError):
        build(tmp_path / "duplicate", pairs[:2]+pairs[:1], random.Random(1))
    for folder in pairs[2]:
        report = json.loads((folder / "report.json").read_text())
        report["seed"] = 2**32
        (folder / "report.json").write_text(json.dumps(report))
    with pytest.raises(ValueError, match="different 32-bit"):
        build(tmp_path / "collision", pairs, random.Random(1))
    (pairs[2][0] / "line0.wav").write_bytes(b"wrong data")
    with pytest.raises(ValueError, match="does not match"):
        build(tmp_path / "modified", pairs, random.Random(2))

def test_join_screen_tolerates_group_delay_and_catches_a_step():
    tone = np.sin(np.arange(5000)*0.05)*0.22
    assert joins(tone, [5000]) == []
    assert joins(tone, [2500, 2500])[0] < 1.01
    tone[2509:] += 0.6
    assert joins(tone, [2500, 2500])[0] > 20
    with pytest.raises(ValueError):
        joins(tone, [2500, 2499])
