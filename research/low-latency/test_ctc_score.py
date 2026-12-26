"""Small signal, metric and input tests. No network, weights or recognition runs."""
import hashlib
import json
from pathlib import Path
from unittest.mock import patch

import numpy as np
import pytest

import ctc_score as ctc


def test_collapse_before_blank_removal():
    symbols = ["<pad>", "T", "E", "|", "'"]
    assert ctc.collapse([0, 0, 1, 1, 2, 2, 0, 2, 3, 3, 1, 4, 1, 0], symbols) == "TEE T'T"
    assert ctc.collapse([0, 0], symbols) == ""


def test_counts_use_normalized_words_and_nonspace_characters():
    calls = []

    def normalize(s):
        calls.append(s)
        return s.lower().replace(".", "")

    counts = ctc.score.errors(normalize, "Ice cream.", "ICECREAM")
    assert calls == ["Ice cream.", "ICECREAM"]
    assert counts == dict(words=2, word_errors=2, chars=8, char_errors=0)
    empty = ctc.score.errors(normalize, "Hello there", "", transcript=True)
    assert empty == dict(words=2, word_errors=2, chars=10, char_errors=10, reference="hello there", hypothesis="")


def test_resample_one_utterance_and_aggregate_by_word_count():
    sizes = []

    def recognize(audio):
        sizes.append(len(audio))
        return "GO"

    x = np.zeros(2400, dtype="float32")
    with patch.object(ctc.score.sf, "read", return_value=(x, 24000)):
        rows = [ctc.measure(recognize, str.lower, line, Path("unused")) for line in ("Go", "Go now")]
    assert sizes == [1600, 1600]
    assert all(row["seconds"] == .1 and "reference" not in row and "hypothesis" not in row for row in rows)
    result = ctc.score.summary(rows)
    assert json.dumps(result, allow_nan=False).startswith('{"words"')
    assert result["lines"] == rows and result["wer"] == 1 / 3 and result["cer"] == 3 / 7


@pytest.mark.parametrize("signal, rate", [
    (np.zeros((400, 2)), 16000), (np.zeros(400), 7999), (np.zeros(0), 16000),
    (np.zeros(399), 16000), (np.full(400, np.nan), 16000),
])
def test_reject_bad_audio_before_recognition(signal, rate):
    with patch.object(ctc.score.sf, "read", return_value=(signal, rate)), pytest.raises(ValueError):
        ctc.measure(None, str.lower, "Go", Path("unused"))


def test_verify_size_and_digest(tmp_path):
    path = tmp_path / "sample"
    spec = {path.name: (2, hashlib.sha256(b"ok").hexdigest())}
    with patch.object(ctc, "FILES", spec):
        path.write_bytes(b"ok")
        ctc.verify(tmp_path)
        for bad in (b"no", b"short", b""):
            path.write_bytes(bad)
            with pytest.raises(ValueError):
                ctc.verify(tmp_path)
