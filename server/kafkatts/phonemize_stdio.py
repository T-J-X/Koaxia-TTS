"""Phonemes for the Rust LuxTTS engine (app/lux), in their own process.

    python -I server/kafkatts/phonemize_stdio.py

espeak-ng is GPL-3.0 and must never be linked into the exe, so the engine starts this script once and asks
it line by line. It uses piper's bundled espeak-ng exactly as `LuxTTSBackend._text_to_ids` does: en-us, each
clause's phonemes plus its punctuation, decomposed to NFD code points, sentences joined with nothing between.

One JSON object per line each way: {"text": "..."} in, {"phonemes": "..."} or {"error": "..."} out.
It ends when stdin closes. Standalone on purpose: it imports nothing of the server.
"""

from __future__ import annotations

import json
import sys


def _phonemizer():
    try:
        from piper_tts.phonemize_espeak import EspeakPhonemizer
    except ImportError:  # piper-tts 1.9 also installs it as 'piper'
        from piper.phonemize_espeak import EspeakPhonemizer
    return EspeakPhonemizer()


def phonemes(phonemizer, text: str) -> str:
    return "".join("".join(sentence) for sentence in phonemizer.phonemize("en-us", text))


def main() -> int:
    stdin = open(sys.stdin.fileno(), "r", encoding="utf-8", newline="\n", closefd=False)
    stdout = open(sys.stdout.fileno(), "w", encoding="utf-8", newline="\n", closefd=False)
    try:
        phonemizer = _phonemizer()
        failure = ""
    except Exception as exc:  # noqa: BLE001 - every request then answers with the reason
        phonemizer, failure = None, f"espeak-ng is not available: {exc}"
    for line in stdin:
        line = line.strip()
        if not line:
            continue
        try:
            if phonemizer is None:
                raise RuntimeError(failure)
            text = json.loads(line)["text"]
            answer = {"phonemes": phonemes(phonemizer, str(text))}
        except Exception as exc:  # noqa: BLE001
            answer = {"error": str(exc) or type(exc).__name__}
        stdout.write(json.dumps(answer, ensure_ascii=False) + "\n")
        stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
