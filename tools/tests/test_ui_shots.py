"""tools/ui_shots.py: which "ui screens" run of a branch it reads the renders from."""
import base64
import importlib.util
from pathlib import Path

import pytest

TOOL = Path(__file__).resolve().parents[1] / "ui_shots.py"


@pytest.fixture
def shots():
    spec = importlib.util.spec_from_file_location("ui_shots", TOOL)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run(number, status, conclusion):
    return {"id": number, "status": status, "conclusion": conclusion, "head_branch": "work", "head_sha": f"{number:040d}",
            "html_url": f"https://example.invalid/{number}"}


def answers(runs):
    """What `gh api` would say: these runs, newest first, and one job in each whose log holds one render."""
    def gh(path, raw=False):
        if "/workflows/" in path:
            return {"workflow_runs": runs}
        number = path.split("/runs/")[1].split("/")[0] if "/runs/" in path else path.split("/jobs/")[1].split("/")[0]
        if raw:
            text = base64.b64encode(f"render of run {number}".encode()).decode()
            stamp = "2026-12-23T05:00:00.0000000Z "
            return "".join(f"{stamp}{line}\n" for line in
                           ("KAFKA-SHOT-BEGIN window", f"KAFKA-SHOT-DATA {text}", "KAFKA-SHOT-END window"))
        return {"jobs": [{"id": number}]}
    return gh


def fetch(shots, monkeypatch, tmp_path, runs):
    monkeypatch.setattr(shots, "gh", answers(runs))
    monkeypatch.setattr("sys.argv", ["ui_shots.py", "--branch", "work", "--repo", "o/r", "--out", str(tmp_path)])
    return shots.main()


def test_a_run_that_a_newer_push_replaced_is_passed_over(shots, monkeypatch, tmp_path):
    runs = [run(4, "in_progress", None), run(3, "completed", "cancelled"), run(2, "completed", "success"),
            run(1, "completed", "success")]
    assert fetch(shots, monkeypatch, tmp_path, runs) == 0
    assert (tmp_path / "window.jpg").read_text() == "render of run 2"


def test_a_failed_run_still_counts_as_the_newest(shots, monkeypatch, tmp_path):
    runs = [run(2, "completed", "failure"), run(1, "completed", "success")]
    assert fetch(shots, monkeypatch, tmp_path, runs) == 1
    assert (tmp_path / "window.jpg").read_text() == "render of run 2"


def test_only_replaced_and_waiting_runs_is_no_finished_run(shots, monkeypatch, tmp_path):
    runs = [run(2, "queued", None), run(1, "completed", "cancelled")]
    with pytest.raises(SystemExit) as stop:
        fetch(shots, monkeypatch, tmp_path, runs)
    assert "no finished 'ui.yml' run for work (1 still running)" in str(stop.value)
