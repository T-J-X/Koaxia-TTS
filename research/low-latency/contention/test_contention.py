"""Offline bookkeeping checks. No model, timers or audio files."""
from contextlib import nullcontext
import json
from types import SimpleNamespace

import pytest

import bench


def test_deadline_counts_and_response_include_wake_delay():
    trial = dict(period_ns=10_000_000, seconds=0.05, checksum=4, ticks=[
        (0, 10_000_000, 0), (5_000_000, 24_000_000, 2), (0, 8_000_000, 0)])
    result = bench.periodic([trial])
    assert result["completed"] == 3
    assert result["late"] == 1 and result["skipped"] == 2
    assert result["missed_pct"] == 60  # 3 of 5 releases
    assert result["response_ms"] == [10, 24, 24, 24]
    assert result["work_ms"] == [10, 19, 19, 19]


def test_paired_warm_window_and_parity(tmp_path, monkeypatch):
    a = SimpleNamespace(dest=tmp_path, bin=None, rounds=1, first=12)
    events = []
    task = object()
    trial = dict(period_ns=16_666_667, seconds=0.06, checksum=1, ticks=[(0, 6_000_000, 0)])
    monkeypatch.setattr(bench, "probe", lambda _: nullcontext(task))
    monkeypatch.setattr(bench, "start", lambda _: events.append("start"))
    monkeypatch.setattr(bench, "stop", lambda _: events.append("end") or trial)

    def worker(cmd, timeout, stderr):
        folder = cmd[5]
        folder.mkdir()
        data = dict(mode="sentence", device="CPU", threads=3, int8=True, seed=1234, first_tokens=12,
                    ort="test", peak_rss_mib=10, load_ms=200, takes=[],
                    lines_sha256=bench.measure.text_sha(bench.measure.LINES))
        for n in range(2):
            for line in range(len(bench.measure.LINES)):
                data["takes"].append(dict(round=n, line=line, wall_ms=10, first_ms=4, active_ms=8,
                    prebuffer_ms=2, onset_ms=0, energy_sample=247, samples=2400,
                    chunks=[48, 2352], arrivals=[[4, 48], [8, 2352]],
                    cpu_ticks=1, tokens=3, prefill_ms=1, step_ms=1, condition_ms=0, decoder_ms=1,
                    tokens_sha256="matched", wav_sha256="same"))
        (folder / "report.json").write_text(json.dumps(data))

        def progress():
            for t in data["takes"]:
                events.append(t["round"])
                yield f"round {t['round']}, line {t['line']}, first 4 ms\n".encode()

        return nullcontext(SimpleNamespace(stderr=progress(), wait=lambda: 0))

    monkeypatch.setattr(bench, "child", worker)
    _, control, _ = bench.speech(a, "sentence", 0, False)
    events.clear()
    _, loaded, observed = bench.speech(a, "sentence", 0, True)
    assert events == [0] * 6 + ["start"] + [1] * 6 + ["end"]
    assert observed == trial
    result = bench.summary(control + loaded, {"sentence": [trial]})
    stats = result["speech"]["sentence+task"]
    assert stats["n"] == stats["gaps"] == 6 and stats["playable_ms"][1] == 6
    assert stats["underruns_0"] == 6 and stats["underruns_80"] == 0 and stats["dry_0_ms"][1] == 8
    assert result["parity"]["sentence+task"]["tokens_sha256"] == 0
    for field in ("tokens_sha256", "samples"):
        with pytest.raises(ValueError, match="mismatch"):
            bench.summary(control + [dict(loaded[0], **{field: 99})] + loaded[1:], {})
    trial["seconds"] = 0.02
    with pytest.raises(ValueError, match="missed part"):
        bench.speech(a, "sentence", 1, True)
