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

try:  # the helper's own import
    from piper_tts.phonemize_espeak import EspeakPhonemizer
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
    got = ask([json.dumps({"id": i, "text": t}) for i, t in enumerate(LINES)])
    assert [g.get("phonemes") for g in got] == want
    assert [g["id"] for g in got] == list(range(len(LINES)))
    assert "ð" in got[0]["phonemes"] and "," in got[0]["phonemes"]


def test_bad_requests_answer_and_go_on():
    got = ask(["not json", json.dumps({"id": 7, "no": "text"}), "", json.dumps({"id": 8, "text": "Hi."})])
    assert len(got) == 3  # the blank line is skipped
    assert "error" in got[0] and got[0]["id"] is None
    assert "error" in got[1] and got[1]["id"] == 7
    assert got[2]["id"] == 8 and got[2]["phonemes"].endswith(".")


def test_only_answers_reach_stdout():
    """A phonemizer that prints to stdout (as a library might) must not put a line among the answers."""
    code = "\n".join([
        "import os, runpy, sys",
        f"g = runpy.run_path({str(SCRIPT)!r}, run_name='helper')",
        "class Noisy:",
        "    def phonemize(self, voice, text):",
        "        print('stray print', flush=True)",
        "        os.write(1, b'stray write\\n')",
        "        return [['h', 'i']]",
        "g['main'].__globals__['_phonemizer'] = Noisy",
        "sys.exit(g['main']())",
    ])
    requests = "".join(json.dumps({"id": i, "text": "x"}) + "\n" for i in (1, 2))
    proc = subprocess.run([sys.executable, "-I", "-c", code], input=requests, capture_output=True, text=True,
                          encoding="utf-8", timeout=60)
    assert proc.returncode == 0, proc.stderr
    assert [json.loads(x) for x in proc.stdout.splitlines()] == [{"id": 1, "phonemes": "hi"},
                                                                 {"id": 2, "phonemes": "hi"}]
    assert "stray print" in proc.stderr and "stray write" in proc.stderr


def test_no_stderr():
    """Started with no stderr at all (pythonw, or a parent that passes none), it still answers."""
    code = "\n".join([
        "import runpy, sys",
        "sys.stderr = None",
        f"g = runpy.run_path({str(SCRIPT)!r}, run_name='helper')",
        "sys.exit(g['main']())",
    ])
    proc = subprocess.run([sys.executable, "-I", "-c", code], input=json.dumps({"id": 4, "text": "Hi."}) + "\n",
                          capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert proc.returncode == 0, proc.stderr
    assert json.loads(proc.stdout.splitlines()[-1])["id"] == 4
