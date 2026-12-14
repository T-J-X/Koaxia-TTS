"""Phonemes for the Rust LuxTTS engine (app/lux), in their own process.

    python -I server/kafkatts/phonemize_stdio.py

espeak-ng is GPL-3.0 and must never be linked into the exe, so the engine starts this script once and asks
it line by line. It uses piper's bundled espeak-ng exactly as `LuxTTSBackend._text_to_ids` does: en-us, each
clause's phonemes plus its punctuation, decomposed to NFD code points, sentences joined with nothing between.

One JSON object per line each way: {"id": n, "text": "..."} in, {"id": n, "phonemes": "..."} or
{"id": n, "error": "..."} out. Only answers go to stdout: anything else that prints (a library, a warning)
goes to stderr. It ends when stdin closes. Standalone on purpose: it imports nothing of the server.
"""

from __future__ import annotations

import json
import os
import sys


def _phonemizer():
    from piper_tts.phonemize_espeak import EspeakPhonemizer  # the same import as LuxTTSBackend.load

    return EspeakPhonemizer()


def phonemes(phonemizer, text: str) -> str:
    return "".join("".join(sentence) for sentence in phonemizer.phonemize("en-us", text))


def main() -> int:
    stdin = open(sys.stdin.fileno(), "r", encoding="utf-8", newline="\n", closefd=False)
    # The protocol keeps the real stdout; fd 1 and sys.stdout then point at stderr, so nothing else can
    # write a line into the answers.
    stdout = os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8", newline="\n")
    sys.stdout.flush()
    # Under pythonw, or a parent that passes no stderr, there is none: stray output then goes nowhere.
    sink = sys.stderr if sys.stderr is not None else open(os.devnull, "w", encoding="utf-8")
    os.dup2(sink.fileno(), sys.stdout.fileno())
    sys.stdout = sys.stderr = sink
    try:
        phonemizer = _phonemizer()
        failure = ""
    except Exception as exc:  # noqa: BLE001 - every request then answers with the reason
        phonemizer, failure = None, f"espeak-ng is not available: {exc}"
    for line in stdin:
        line = line.strip()
        if not line:
            continue
        request_id = None
        try:
            request = json.loads(line)
            request_id = request.get("id") if isinstance(request, dict) else None
            if phonemizer is None:
                raise RuntimeError(failure)
            answer = {"id": request_id, "phonemes": phonemes(phonemizer, str(request["text"]))}
        except Exception as exc:  # noqa: BLE001
            answer = {"id": request_id, "error": str(exc) or type(exc).__name__}
        stdout.write(json.dumps(answer, ensure_ascii=False) + "\n")
        stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
