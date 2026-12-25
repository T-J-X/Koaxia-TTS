"""The test pairs of the phoneme helper, made and checked with piper-tts 1.9.0 run as it is.

    python phonemes/tools/make_pairs.py            # check: every answer in the file is what piper-tts gives
    python phonemes/tools/make_pairs.py --write    # after a text was added or changed: fill in the answers

`phonemes/tests/data/pairs.jsonl` holds one JSON object a line: a made-up `text`, its `kind`, and what piper-tts
1.9.0 answers for it. `phonemes` comes from `server/kafkatts/phonemize_stdio.py`, started as the kit starts it
(`python -I`), so it is exactly what that script answers today. `sentences` comes from the same call that script
makes, `EspeakPhonemizer().phonemize("en-us", text)`, kept one string a sentence instead of joined. A text that
piper-tts refuses has `error` with its reason instead; the helper has to refuse it too, in its own words.

To add a line, append `{"kind": "...", "text": "..."}` and run with `--write`. Only made-up text belongs here:
no line that a real person wrote, no name of a real person, no address.

Needs `pip install -r phonemes/tools/requirements.txt` (piper-tts 1.9.0, nothing newer or older). It is a
build-side tool: nothing a player's PC runs. The helper's own tests read the file and need no Python.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import unicodedata
from importlib import metadata
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PAIRS = ROOT / "phonemes" / "tests" / "data" / "pairs.jsonl"
REFERENCE = ROOT / "server" / "kafkatts" / "phonemize_stdio.py"
PIPER_TTS = "1.9.0"

# Written as \u escapes so that a diff shows them: controls, format and private-use characters, surrogates,
# unassigned code points and every space but the plain one. Which of them a text holds is part of the test.
HIDDEN = {"Cc", "Cf", "Cs", "Co", "Cn", "Zs", "Zl", "Zp"}


def dump(row: dict) -> str:
    """One line of the file: JSON with the visible characters as they are and the hidden ones escaped."""
    out = []
    for char in json.dumps(row, ensure_ascii=False):
        if char == " " or unicodedata.category(char) not in HIDDEN:
            out.append(char)
        elif ord(char) < 0x10000:
            out.append(f"\\u{ord(char):04x}")
        else:
            high, low = divmod(ord(char) - 0x10000, 0x400)
            out.append(f"\\u{0xD800 + high:04x}\\u{0xDC00 + low:04x}")
    return "".join(out)


def read_rows(path: Path) -> list[dict]:
    rows = []
    # Not splitlines(): a text may hold U+2028 or another character that Python counts as a line end.
    for number, line in enumerate(path.read_text(encoding="utf-8").split("\n"), 1):
        if not line:
            continue
        row = json.loads(line)
        if not isinstance(row.get("kind"), str) or not isinstance(row.get("text"), str):
            raise SystemExit(f"{path.name}:{number}: a row needs a kind and a text")
        rows.append(row)
    texts = [row["text"] for row in rows]
    if len(set(texts)) != len(texts):
        repeated = sorted({text for text in texts if texts.count(text) > 1})
        raise SystemExit(f"{path.name}: the same text twice: {json.dumps(repeated)}")
    return rows


class Reference:
    """`phonemize_stdio.py` as the kit starts it, asked one line at a time."""

    def __init__(self) -> None:
        # Bytes both ways: a text pipe would turn line ends into the platform's.
        self.process = subprocess.Popen(
            [sys.executable, "-I", str(REFERENCE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        self.asked = 0

    def ask(self, text: str) -> dict:
        self.asked += 1
        assert self.process.stdin is not None and self.process.stdout is not None
        self.process.stdin.write((json.dumps({"id": self.asked, "text": text}) + "\n").encode("utf-8"))
        self.process.stdin.flush()
        line = self.process.stdout.readline().decode("utf-8")
        if not line:
            raise SystemExit(f"phonemize_stdio.py ended at {json.dumps(text)} (exit {self.process.wait()})")
        answer = json.loads(line)
        if answer.get("id") != self.asked:
            raise SystemExit(f"phonemize_stdio.py answered another line: {line!r}")
        return answer

    def close(self) -> None:
        assert self.process.stdin is not None
        self.process.stdin.close()
        if self.process.wait(timeout=30) != 0:
            raise SystemExit(f"phonemize_stdio.py ended with {self.process.returncode}")


def answers(rows: list[dict]) -> list[dict]:
    """What piper-tts answers for each row's text, as rows."""
    from piper_tts.phonemize_espeak import EspeakPhonemizer  # the import phonemize_stdio.py makes

    phonemizer = EspeakPhonemizer()
    reference = Reference()
    made = []
    for row in rows:
        kind, text = row["kind"], row["text"]
        answer = reference.ask(text)
        try:
            sentences = ["".join(sentence) for sentence in phonemizer.phonemize("en-us", text)]
        except Exception as exc:  # noqa: BLE001 - phonemize_stdio.py answers any of them as an error
            if "error" not in answer:
                raise SystemExit(f"only the direct call refused {json.dumps(text)}: {exc}") from exc
            made.append({"kind": kind, "text": text, "error": answer["error"]})
            continue
        if "phonemes" not in answer:
            raise SystemExit(f"only phonemize_stdio.py refused {json.dumps(text)}: {answer.get('error')}")
        if "".join(sentences) != answer["phonemes"]:
            raise SystemExit(f"the sentences of {json.dumps(text)} do not join to its phonemes")
        made.append({"kind": kind, "text": text, "phonemes": answer["phonemes"], "sentences": sentences})
    reference.close()
    return made


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--write", action="store_true", help="write the answers into the file")
    parser.add_argument("--pairs", type=Path, default=PAIRS, help="the file (default: %(default)s)")
    args = parser.parse_args()

    installed = metadata.version("piper-tts")
    if installed != PIPER_TTS:
        print(f"piper-tts {installed} is installed: the pairs are those of {PIPER_TTS} alone", file=sys.stderr)
        return 2

    rows = read_rows(args.pairs)
    made = answers(rows)
    kinds: dict[str, int] = {}
    for row in made:
        kinds[row["kind"]] = kinds.get(row["kind"], 0) + 1
    summary = ", ".join(f"{count} {kind}" for kind, count in sorted(kinds.items()))
    refused = sum("error" in row for row in made)

    if args.write:
        args.pairs.write_text("".join(dump(row) + "\n" for row in made), encoding="utf-8", newline="\n")
        print(f"wrote {len(made)} pairs ({summary}; piper-tts refuses {refused})")
        return 0

    wrong = 0
    for row, now in zip(rows, made):
        # The reason of a refusal is piper-tts's own wording and may change with Python: only that it refuses counts.
        same = ("error" in row and "error" in now) if "error" in now or "error" in row else row == now
        if not same:
            wrong += 1
            print(f"differs: {json.dumps(row)}\n    now: {json.dumps(now)}", file=sys.stderr)
    if wrong:
        print(f"{wrong} of {len(made)} pairs are not what piper-tts {PIPER_TTS} answers here", file=sys.stderr)
        return 1
    print(f"{len(made)} pairs are what piper-tts {PIPER_TTS} answers here ({summary}; it refuses {refused})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
