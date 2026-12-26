"""Check the public export's download plan without fetching any weights."""

import io
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import fetch_sovits_weights as weights  # noqa: E402
import sovits_bundle as bundle  # noqa: E402


def test_v2pro_only_skips_just_the_plus_checkpoint(tmp_path, monkeypatch):
    calls = []

    def record(url, path, digest, size):
        calls.append((url, path.relative_to(tmp_path).as_posix(), digest, size))

    monkeypatch.setattr(weights, "fetch", record)
    assert weights.main(["--v2pro-only", str(tmp_path)]) == 0
    pro = calls.copy()
    calls.clear()
    assert weights.main([str(tmp_path)]) == 0
    assert tuple(calls) == weights.FILES
    assert len(calls) == 11
    assert sum(row[3] for row in calls) == 820_792_472

    plus = "GPT_SoVITS/pretrained_models/v2Pro/s2Gv2ProPlus.pth"
    assert pro == [row for row in calls if row[1] != plus]
    assert sum(row[3] for row in pro) == 620_666_731
    for folder in bundle.PUBLIC:
        assert any(row[1].startswith(folder + "/") for row in pro)


def test_v2pro_only_still_rejects_a_changed_download(tmp_path, monkeypatch):
    monkeypatch.setattr(weights.urllib.request, "urlopen", lambda *a, **kw: io.BytesIO(b"wrong content"))
    with pytest.raises(SystemExit, match="not the pinned"):
        weights.main(["--v2pro-only", str(tmp_path)])
    assert not any(path.is_file() for path in tmp_path.rglob("*"))
