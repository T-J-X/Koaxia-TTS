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

from blind import build, match
from measure import LINES, parity, rank, row, summarize
from piper_bench import pcm_metrics
from prepare import outside_checkout
from score import edits, pitch_span


def test_nearest_rank_and_edit_distance():
    assert rank(list(range(1, 21)), 50) == 10
    assert rank(list(range(1, 21)), 95) == 19
    with pytest.raises(ValueError):
        rank([float("nan")], 95)
    assert edits("abc", "axcd") == 2
    assert edits("a simple test".split(), "a test".split()) == 1
    assert edits("", "xy") == 2
    assert edits([], []) == 0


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
    control = dict(warm, mode="sentence")
    assert parity([control, warm])["test"]["samples"] == 0
    assert parity([control, dict(warm, mode="chunks", samples=1)])["chunks"]["samples"] == 1
    for field in ("tokens_sha256", "line", "samples"):
        with pytest.raises(ValueError):
            parity([control, dict(warm, **{field: 99})])
    assert summarize([warm, cold])["test"]["gaps"] == 2
    with pytest.raises(ValueError):
        row(report, dict(take, samples=1439), 0, False, 100)
    with pytest.raises(ValueError):
        pcm_metrics([bytes(240)], [0])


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
                          threads=2, takes=takes)
            (root / "report.json").write_text(json.dumps(report))
            pair.append(root)
        pairs.append(pair)
    build(tmp_path / "pack", pairs, random.Random(1234))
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
