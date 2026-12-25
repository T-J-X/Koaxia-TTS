# koaxia-phonemes

The phoneme helper of Koaxia TTS: a small program that turns a line of text into the phonemes the backup voice
(Piper) is trained on. It is free software under the GNU General Public License, version 3 or later (`COPYING`),
because it is built on espeak-ng, and it is a program of its own for that reason: `Koaxia TTS.exe` starts it and
talks to it over its standard input and output, and links nothing of it.

This folder is being built (task B3.1 of `docs/BETA_TASKS.md`). What is here so far:

## The test pairs

`tests/data/pairs.jsonl` holds the lines the helper is tested with and the answer each must get: what piper-tts
1.9.0 answers today, through `server/kafkatts/phonemize_stdio.py`. One JSON object a line:

    {"kind": "chat", "text": "gg wp", "phonemes": "...", "sentences": ["..."]}

- `text` is made up for this file: game chat, names, numbers, other scripts, punctuation, markup, edge cases and
  long lines. Nothing in it was written by a real person in a chat, and it names nobody.
- `phonemes` is the answer of `phonemize_stdio.py`, started as the kit starts it.
- `sentences` is the same answer cut where espeak-ng ends a sentence; joined with nothing between, they are
  `phonemes`.
- A text that piper-tts refuses (one with a null character in it) has `error` with its reason instead.
- Characters that do not show (controls, zero-width and private-use characters, every space but the plain one) are
  written as `\u` escapes, so that a diff shows them.

They were made on Linux with Python 3.13 and the `piper-tts` 1.9.0 wheel from PyPI:

    pip install -r phonemes/tools/requirements.txt
    python phonemes/tools/make_pairs.py --write

`python phonemes/tools/make_pairs.py` without `--write` checks instead that every answer in the file is what
piper-tts 1.9.0 gives on the machine it runs on. To add a line, append `{"kind": "...", "text": "..."}` and run with
`--write`.
