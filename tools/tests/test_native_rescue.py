"""The timeout case cannot replace a miss in the 100 forced resets."""

from pathlib import Path
import runpy

import pytest


report = runpy.run_path(str(Path(__file__).with_name("native_backup.py")))["report"]
BUDGET = 4_800_000_000
LIMIT = 1_200_000_000


def samples():
    row = dict(headers=100, sound=LIMIT, signal=LIMIT + 10, end=LIMIT + 20, load=LIMIT + 30, overlap=10, before_ready=True)
    return dict(cold=20, warm=[row], idle=[row], pressure=[row], sovits=None,
                loaded=[dict(row, sound=LIMIT + (i >= 95)) for i in range(100)])


def stall():
    return dict(budget=BUDGET, headers=BUDGET + 2, sound=BUDGET + 3, signal=5_990_000_000, end=6_050_000_000)


@pytest.fixture
def capture(monkeypatch, tmp_path):
    output = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(output))
    return output


def test_real_wait_has_a_separate_clock(capture):
    report(samples(), Path(__file__), stall())
    text = capture.read_text(encoding="utf-8")
    assert "95/100 within 1200 ms" in text
    assert "first frame above 64 counts 5990.0" in text
    assert "Margin from the stronger frame to 6 s was +10.0 ms" in text
    assert "excludes SAPI and connection setup" in text
    assert "0/100 reached that signal" in text


def test_a_late_stall_is_visible_separately(capture):
    row = dict(stall(), signal=6_000_000_001)
    report(samples(), Path(__file__), row)
    text = capture.read_text(encoding="utf-8")
    assert "stronger signal arrived after six seconds" in text
    assert "95/100 within 1200 ms" in text


@pytest.mark.parametrize("failure", ["one more miss", "one missing overlap"])
def test_stalled_line_cannot_rescue_the_reset_gate(capture, failure):
    data = samples()
    if failure == "one more miss":
        data["loaded"][0]["sound"] += 1
    else:
        data["loaded"][-1]["overlap"] = 0
    with pytest.raises(AssertionError, match="timing or load overlap"):
        report(data, Path(__file__), stall())


@pytest.mark.parametrize("field,value", [("budget", 1), ("headers", BUDGET - 1),
                                          ("signal", BUDGET), ("end", BUDGET)])
def test_a_shorter_deadline_or_impossible_clock_is_refused(capture, field, value):
    with pytest.raises(AssertionError, match="invalid stall timings"):
        report(samples(), Path(__file__), {**stall(), field: value})
    assert not capture.exists()
