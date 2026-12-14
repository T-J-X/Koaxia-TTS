"""server/kafkatts/phonemize_stdio.py: the out-of-process phonemizer the Rust LuxTTS engine (app/lux) asks.

It must give exactly the phonemes `LuxTTSBackend._text_to_ids` reads (piper's espeak-ng, en-us, sentences
joined), speak one JSON object per line, survive a bad request and end when stdin closes.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "kafkatts" / "phonemize_stdio.py"

try:
    from piper_tts.phonemize_espeak import EspeakPhonemizer
except ImportError:
    try:
        from piper.phonemize_espeak import EspeakPhonemizer
    except ImportError:
        EspeakPhonemizer = None

pytestmark = pytest.mark.skipif(EspeakPhonemizer is None and not os.environ.get("KAFKA_TTS_REQUIRE_PIPER"),
                                reason="piper-tts is not installed")

LINES = [
    "Hello there, Trailblazer. Shall we take a little walk?",
    "Before I joined the Stellaron Hunters, the nature of my work meant that I barely ever saw the same person twice.",
    "Forty-two boar ribs; three bolts of linen!",
    "",
]


def ask(requests: list[str]) -> list[dict]:
    proc = subprocess.run([sys.executable, "-I", str(SCRIPT)], input="".join(r + "\n" for r in requests),
                          capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert proc.returncode == 0, proc.stderr
    return [json.loads(line) for line in proc.stdout.splitlines()]


def test_same_phonemes_as_the_backend():
    p = EspeakPhonemizer()
    want = ["".join("".join(s) for s in p.phonemize("en-us", text)) for text in LINES]
    got = ask([json.dumps({"text": t}) for t in LINES])
    assert [g.get("phonemes") for g in got] == want
    assert "ð" in got[0]["phonemes"] and "," in got[0]["phonemes"]


def test_bad_requests_answer_and_go_on():
    got = ask(["not json", json.dumps({"no": "text"}), "", json.dumps({"text": "Hi."})])
    assert len(got) == 3  # the blank line is skipped
    assert "error" in got[0] and "error" in got[1]
    assert got[2]["phonemes"].endswith(".")
