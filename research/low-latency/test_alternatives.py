"""Model-free validation of the offline reference controls."""
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys

import numpy as np
import pytest

import alternatives
from measure import LINES, text_sha
from score import checked_paths


def test_verify_limits_inputs_to_the_exact_checked_snapshot(tmp_path, monkeypatch):
    manifest = tmp_path / "test.tsv"
    folder = tmp_path / "weights"
    folder.mkdir()
    entries = []
    for i in range(11):
        data = f"sample{i}".encode("ascii")
        (folder / str(i)).write_bytes(data)
        entries.append(f"qwen\t{i}\t{hashlib.sha256(data).hexdigest()}")
    manifest.write_text("\n".join(entries), encoding="utf-8")
    monkeypatch.setattr(alternatives, "__file__", str(manifest.with_suffix(".py")))
    alternatives.verify("qwen", folder)
    (folder / "2").write_bytes(b"changed")
    with pytest.raises(ValueError, match="pinned"):
        alternatives.verify("qwen", folder)
    (folder / "2").write_bytes(b"sample2")
    (folder / "extra").write_bytes(b"x")
    with pytest.raises(ValueError, match="clean"):
        alternatives.verify("qwen", folder)


def test_clip_pcm_and_reject_excessive_or_nonfinite_output():
    assert alternatives.encode([], 0) == b""
    assert alternatives.encode([-2, 0, 0.5, 2], 0) == struct.pack("<4h", -32767, 0, 16384, 32767)
    with pytest.raises(ValueError):
        alternatives.encode([np.inf], 0)
    with pytest.raises(ValueError):
        alternatives.encode([0], 2 * 24000 * 90)


def test_nearest_rank_and_duration_weighted_rtf():
    def row(first, seconds):
        return dict(first_ms=first, active_ms=first, wall_ms=6000, rtf=6/seconds, cpu_s_per_s=1.2,
                    prebuffer_ms=0, playable_ms=first, onset_0_ms=first, onset_80_ms=first+80,
                    dry_0_ms=10, dry_80_ms=0, seconds=seconds)
    out = alternatives.summarize([row(100, 2), row(5000, 4)])
    assert out["aggregate_rtf"] == 2 and out["first_ms"] == [100, 5000, 5000]
    assert out["over_4800_ms"] == 1 and out["underruns_0"] == 2 and out["underruns_80"] == 0


def test_scorer_excludes_a_partial_model_run(tmp_path):
    report = dict(suite="parity", lines_sha256=text_sha(LINES), complete=False)
    (tmp_path / "report.json").write_text(json.dumps(report), encoding="utf-8")
    with pytest.raises(ValueError, match="incomplete"):
        checked_paths(tmp_path, "parity", "line{}.wav", 0)


def test_generation_detects_a_missing_stop_before_silence_suppression():
    checked = alternatives.checked_generation(lambda toks, *args: iter(toks))
    assert list(checked([5, 3], 25, 1, 3, "trial")) == [5, 3]
    for tokens in ([], [0] * 3):
        with pytest.raises(ValueError, match="token cap"):
            list(checked(tokens, 25, 1, 3, "trial"))


def test_failed_producer_ends_dedicated_worker():
    code = ("import alternatives, threading\n"
            "threading.excepthook = alternatives.fail_worker\n"
            "producer = threading.Thread(target=lambda: 1/0)\n"
            "producer.start()\nproducer.join()\n")
    result = subprocess.run([sys.executable, "-c", code], cwd=Path(__file__).resolve().parent,
                            capture_output=True, timeout=10)
    assert result.returncode == 1 and b"ZeroDivisionError" in result.stderr
