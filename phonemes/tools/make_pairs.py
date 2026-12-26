"""The test pairs of the phoneme helper, made and checked with piper-tts 1.9.0 run as it is.

    python phonemes/tools/make_pairs.py            # check: every answer in the file is what piper-tts gives
    python phonemes/tools/make_pairs.py --write    # after a text was added or changed: fill in the answers
    python phonemes/tools/make_pairs.py --diagnostic-helper <exe>  # also compare the alternate build

`phonemes/tests/data/pairs.jsonl` holds one JSON object a line: a made-up `text`, its `kind`, and what piper-tts
1.9.0 answers for it. `phonemes` comes from `server/kafkatts/phonemize_stdio.py`, started as the kit starts it
(`python -I`), so it is exactly what that script answers today. `sentences` comes from the same call that script
makes, `EspeakPhonemizer().phonemize("en-us", text)`, kept one string a sentence instead of joined. A text that
piper-tts refuses has `error` with its reason instead; the helper has to refuse it too, in its own words.

The signed pairs are from Linux. The Windows wheel has one different answer in piper-windows.jsonl.
To add a line, append `{"kind": "...", "text": "..."}` and run with `--write` on Linux. Only made-up text belongs here:
no line that a real person wrote, no name of a real person, no address.

Needs `pip install -r phonemes/tools/requirements.txt` (piper-tts 1.9.0, nothing newer or older). It is a
build-side tool: nothing a player's PC runs. The helper's own tests read the file and need no Python.
"""

from __future__ import annotations

import argparse
import json
import statistics
import subprocess
import sys
import time
import unicodedata
from importlib import metadata
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PAIRS = ROOT / "phonemes" / "tests" / "data" / "pairs.jsonl"
WINDOWS_PAIR = PAIRS.with_name("piper-windows.jsonl")
WINDOWS_ROW = 767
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


def windows_rows(rows: list[dict]) -> list[dict]:
    """Require the Windows wheel's exact answer at its one known departure from the signed pairs."""
    variants = read_rows(WINDOWS_PAIR)
    index = WINDOWS_ROW - 1
    if len(variants) != 1 or len(rows) <= index:
        raise SystemExit("Expected one Windows Piper variant and its matching signed row")
    variant, original = variants[0], rows[index]
    if (variant["kind"] != original["kind"] or variant["text"] != original["text"]
            or variant["sentences"] != [variant["phonemes"]] or variant["phonemes"] == original["phonemes"]):
        raise SystemExit(f"Unexpected Windows Piper variant for {PAIRS.name}:{WINDOWS_ROW}")
    return rows[:index] + [variant] + rows[index + 1:]


def run_helper(helper: Path, rows: list[dict]) -> list[bytes]:
    """Measure the whole corpus, including process start, and detect changes between runs."""
    exe = helper.resolve(strict=True)
    requests = b"".join((json.dumps({"id": i, "text": row["text"]}) + "\n").encode("ascii")
                        for i, row in enumerate(rows, 1))
    output = None
    elapsed = []
    for _ in range(3):
        start = time.perf_counter()
        result = subprocess.run([exe], input=requests, stdout=subprocess.PIPE, check=True, timeout=120)
        elapsed.append(time.perf_counter() - start)
        if output is not None and output != result.stdout:
            raise SystemExit(f"{helper} answers changed between runs")
        output = result.stdout
    assert output is not None
    print(f"{helper} is {exe.stat().st_size} bytes. Median of three runs over {len(rows)} rows "
          f"was {statistics.median(elapsed):.3f} seconds including startup.")
    lines = output.split(b"\n")
    if len(lines) != len(rows) + 1 or lines[-1] or b"\r" in output:
        raise SystemExit("Diagnostic helper did not give one LF-terminated answer per line")
    return lines[:-1]


def diagnostic(helper: Path, rows: list[dict], wheel: list[dict] | None = None) -> None:
    """Compare the normal build to signed pairs or the alternate to this run's wheel."""
    lines = run_helper(helper, rows)
    expected_rows = rows if wheel is None else wheel
    different = []
    for i, (line, original, actual) in enumerate(zip(lines, rows, expected_rows, strict=True), 1):
        answer = json.loads(line)
        if "error" in actual:
            if (isinstance(answer, dict) and set(answer) == {"id", "error"} and answer["id"] == i
                    and isinstance(answer["error"], str) and answer["error"]):
                continue
        else:
            expected = {"id": i, "phonemes": actual["phonemes"], "sentences": actual["sentences"]}
            if answer == expected:
                continue
            # Only this diagnostic may report the unchanged signed answer instead of
            # the Windows wheel's. Both mandatory checks above it have one oracle each.
            if i == WINDOWS_ROW and actual != original and answer == {
                "id": i, "phonemes": original["phonemes"], "sentences": original["sentences"]
            }:
                print(f"::warning::Windows wheel parity still open at {PAIRS.name}:{i}. "
                      "The diagnostic helper gave the signed Linux answer.")
                print(f"helper: {json.dumps(answer)}\n wheel: {json.dumps(expected)}")
                different.append(i)
                continue
        raise SystemExit(f"Unexpected answer from {helper} at row {i}: {json.dumps(answer)}\n"
                         f"expected: {json.dumps(actual)}")
    reference = "signed pairs" if wheel is None else "wheel"
    print(f"{helper} matches the {reference} on {len(rows) - len(different)} of {len(rows)} rows")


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
    parser.add_argument("--diagnostic-helper", type=Path, help="compare an alternate executable to the wheel")
    parser.add_argument("--baseline-helper", type=Path, help="time and recheck the normal executable as well")
    args = parser.parse_args()
    windows = sys.platform == "win32" and args.pairs.resolve() == PAIRS.resolve()
    if args.write and windows:
        parser.error("The signed pairs are generated on Linux. Use --pairs for a separate Windows capture.")
    if args.write and args.diagnostic_helper:
        parser.error("Check the diagnostic helper without --write")
    if args.baseline_helper and not args.diagnostic_helper:
        parser.error("--baseline-helper needs --diagnostic-helper")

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

    expected = windows_rows(rows) if windows else rows
    wrong = 0
    for row, now in zip(expected, made, strict=True):
        # The reason of a refusal is piper-tts's own wording and may change with Python: only that it refuses counts.
        same = ("error" in row and "error" in now) if "error" in now or "error" in row else row == now
        if not same:
            wrong += 1
            print(f"differs: {json.dumps(row)}\n    now: {json.dumps(now)}", file=sys.stderr)
    if wrong:
        print(f"{wrong} of {len(made)} pairs are not what piper-tts {PIPER_TTS} answers here", file=sys.stderr)
        return 1
    print(f"{len(made)} pairs are what piper-tts {PIPER_TTS} answers here ({summary}; it refuses {refused})")
    if windows:
        print(f"Windows Piper has one different pronunciation from the signed Linux pairs at row {WINDOWS_ROW}. "
              "Parity with the standard helper is still open.")
    if args.baseline_helper:
        diagnostic(args.baseline_helper, rows)
    if args.diagnostic_helper:
        diagnostic(args.diagnostic_helper, rows, made)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
