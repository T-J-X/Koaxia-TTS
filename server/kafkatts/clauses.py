"""Where a sentence may be split into clauses, for LuxTTS clause streaming (`LuxStream`).

LuxTTS makes a whole piece of text before any of it plays. Making a sentence's first clause on its own, then
the rest, lets the first clause play while the rest is made. This module only finds the places to split; the
backend decides whether splitting pays (luxtts.py). Imports nothing heavy (the server's HTTP side and the
tests use it without torch).

A split goes after a clause mark that a reader pauses at: a comma, semicolon or colon followed by a space, or
a dash between words (" - ", " -- ", an en or em dash, spaced or not). Not inside a number ("1,000", "3:30"),
not after an abbreviation's full stop ("e.g.,", "etc.;"), and only where both sides have enough to say.
"""

from __future__ import annotations

import re

# A comma, semicolon or colon with a space after it; a spaced hyphen, double hyphen, en or em dash; or an
# unspaced en or em dash between two word characters.
_MARK = re.compile(r"[,;:](?=\s)|\s(?:--?|–|—)(?=\s)|(?<=\w)[–—](?=\w)")
_WORDY = re.compile(r"[^\W_]", re.UNICODE)

MIN_CHARS = 8  # letters or digits on each side of a split
_DIGITS = "0123456789"


def _wordy(text: str) -> int:
    return len(_WORDY.findall(text))


def clause_splits(text: str, min_chars: int = MIN_CHARS) -> list[int]:
    """Offsets where `text` may be split, in order: the head is `text[:i]` (ending with its mark), the rest
    `text[i:]` (strip it). Each side has at least `min_chars` letters or digits."""
    out = []
    for m in _MARK.finditer(text):
        end = m.end()
        mark = m.group(0).strip()
        before = text[:m.start()].rstrip()
        if mark in ",;:":
            prev = text[m.start() - 1] if m.start() else ""
            nxt = text[end:].lstrip()[:1]
            if prev in _DIGITS and nxt in _DIGITS and prev and nxt:
                continue  # "1, 000" written loosely, or "3: 30": keep numbers whole
            if prev == ".":
                continue  # "e.g.,", "etc.;": the mark belongs to an abbreviation
        if _wordy(before) < min_chars or _wordy(text[end:]) < min_chars:
            continue
        out.append(end)
    return out


def split_at(text: str, i: int) -> tuple[str, str]:
    """The head (with its mark) and the rest, each stripped."""
    return text[:i].strip(), text[i:].strip()
