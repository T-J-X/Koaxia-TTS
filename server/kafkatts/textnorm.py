"""Turns a WoW chat line into text the voice can say.

WoW hands chat to text to speech with its markup still in it: colour codes, item and spell
links, texture icons, raid target markers. This strips or rewrites those, applies the
pronunciation lexicon (lexicon.txt: names and chat shorthand), tidies the
punctuation the model stumbles on, and splits long lines into sentences so each one is
generated on its own (the model was trained on clips of a few seconds).
"""

from __future__ import annotations

import logging
import os
import re
import threading
from dataclasses import dataclass, field
from pathlib import Path

log = logging.getLogger("kafkatts")

RAID_MARKERS = {
    "1": "star", "2": "circle", "3": "diamond", "4": "triangle",
    "5": "moon", "6": "square", "7": "cross", "8": "skull",
}
MARKER_NAMES = {"star", "circle", "coin", "diamond", "triangle", "moon", "square", "cross", "x", "skull"}

# |Hitem:...|h[Name]|h  ->  Name      (links: items, spells, quests, achievements, players)
_LINK = re.compile(r"\|H[^|]*\|h\[?(.*?)\]?\|h", re.S)
_COLOR = re.compile(r"\|c(?:[0-9a-fA-F]{8}|n[A-Za-z0-9_]+:)")
_COLOR_END = re.compile(r"\|r")
_TEXTURE = re.compile(r"\|[TA][^|]*\|[ta]")
_OTHER_ESCAPE = re.compile(r"\|[Kk][^|]*\|[Kk]|\|n")  # BNet-protected names, newlines
_BRACED = re.compile(r"\{([A-Za-z]+)(\d*)\}")
_URL = re.compile(r"\b(?:https?://|www\.)\S+", re.I)
# Eyes are : ; = only (x and 8 start real words and numbers: "XP", "x3", "83"); xD is listed.
_EMOTICON = re.compile(r"(?<![\w:;=])(?:[:;=][-o']?[)(DPpOo3/\\|*\]\[]+|xD+|XD+|<3|\^\^|\^_\^|-_-|o_O|O_o|T_T)(?!\w)")
# Stretched words: a lower-case letter three or more times ("sooo"), an upper-case one four or
# more ("NOOOO"), so Roman numerals ("III", "VIII") and "AAA" stay.
_REPEAT_LETTER = re.compile(r"([a-z])\1{2,}|([A-Z])\2{3,}")
_REPEAT_PUNCT = re.compile(r"([!?.])\1+")
_MIXED_PUNCT = re.compile(r"[!?]{2,}")
_SPACES = re.compile(r"\s+")
_SPEAKER_CODE = re.compile(r"^\s*\{sp:\d+\}\s*")


def strip_wow_markup(text: str) -> str:
    text = _SPEAKER_CODE.sub("", text)
    text = _LINK.sub(lambda m: m.group(1), text)
    text = _TEXTURE.sub(" ", text)
    text = _COLOR.sub("", text)
    text = _COLOR_END.sub("", text)
    text = _OTHER_ESCAPE.sub(" ", text)
    text = text.replace("||", "|")

    def braced(m: re.Match) -> str:
        word, number = m.group(1).lower(), m.group(2)
        if word in ("rt", "icon") and number in RAID_MARKERS:
            return f" {RAID_MARKERS[number]} "
        if word in MARKER_NAMES and not number:
            return f" {'cross' if word == 'x' else word} "
        return " "

    return _BRACED.sub(braced, text)


def tidy(text: str) -> str:
    text = _URL.sub(" a link ", text)
    text = _EMOTICON.sub(" ", text)
    text = _REPEAT_LETTER.sub(lambda m: (m.group(1) or m.group(2)) * 2, text)   # "sooooo" -> "soo"
    text = _MIXED_PUNCT.sub(lambda m: "?" if "?" in m.group(0) else "!", text)
    text = _REPEAT_PUNCT.sub(lambda m: "..." if m.group(1) == "." else m.group(1), text)
    text = text.replace("_", " ").replace("|", " ")
    return _SPACES.sub(" ", text).strip()


@dataclass
class Lexicon:
    """Whole-word replacements, case-insensitive, longest phrase first.

    File format, one rule per line:  `<YourName> = how to say it`  (# starts a comment). The left side may
    be several words; the right side may be empty to drop the word.
    """

    rules: list[tuple[str, str]] = field(default_factory=list)
    _pattern: re.Pattern | None = None
    _lookup: dict[str, str] = field(default_factory=dict)

    @classmethod
    def parse(cls, text: str) -> "Lexicon":
        rules = []
        for raw in text.splitlines():
            line = raw.split("#", 1)[0].strip()
            if "=" not in line:
                continue
            left, right = (part.strip() for part in line.split("=", 1))
            if left:
                rules.append((left, right))
        return cls(rules=rules)

    def __post_init__(self) -> None:
        self._lookup = {}
        for left, right in self.rules:
            self._lookup[_SPACES.sub(" ", left.lower())] = right
        if not self._lookup:
            self._pattern = None
            return
        keys = sorted(self._lookup, key=len, reverse=True)
        alternatives = "|".join(r"\s+".join(map(re.escape, key.split(" "))) for key in keys)
        self._pattern = re.compile(rf"(?<![\w'])(?:{alternatives})(?![\w])", re.I)

    def apply(self, text: str) -> str:
        if self._pattern is None:
            return text
        return self._pattern.sub(lambda m: self._lookup[_SPACES.sub(" ", m.group(0).lower())], text)


class LexiconFile:
    """A lexicon read from a file and re-read whenever the file changes."""

    def __init__(self, path: str | os.PathLike | None):
        self.path = Path(path) if path else None
        self._mtime: float | None = None
        self._lexicon = Lexicon()
        self._lock = threading.Lock()

    def get(self) -> Lexicon:
        if self.path is None:
            return self._lexicon
        try:
            mtime = self.path.stat().st_mtime
        except OSError:
            return self._lexicon
        with self._lock:
            if mtime != self._mtime:
                try:
                    raw = self.path.read_bytes()
                except OSError:
                    return self._lexicon  # locked while an editor saves it: read it on the next line
                try:
                    # Notepad's "Unicode" is UTF-16 with a byte-order mark.
                    text = raw.decode("utf-16") if raw[:2] in (b"\xff\xfe", b"\xfe\xff") else raw.decode("utf-8-sig")
                except UnicodeDecodeError:
                    # Saved as "ANSI" (Notepad's Save as, Notepad++): Windows-1252 has WoW's accents.
                    log.warning("%s is not UTF-8: read as Windows-1252 (save it as UTF-8)", self.path)
                    text = raw.decode("cp1252", errors="replace")
                self._lexicon = Lexicon.parse(text)
                self._mtime = mtime
            return self._lexicon


def normalize(text: str, lexicon: Lexicon | None = None, max_chars: int = 600) -> str:
    text = strip_wow_markup(text)
    text = tidy(text)
    if lexicon is not None:
        text = _SPACES.sub(" ", lexicon.apply(text)).strip()
    if len(text) > max_chars:
        cut = text.rfind(" ", 0, max_chars)
        text = text[: cut if cut > max_chars // 2 else max_chars]
    # Nothing sayable left (only punctuation): stay silent rather than make a noise.
    return text if re.search(r"[A-Za-z0-9À-￿]", text) else ""


# ---- rules an engine added by hand can ask for (engine.json "text_rules", docs/ADD_AN_ENGINE.md) ----------------
# They run in the model worker on the line the supervisor has already cleaned with the shared lexicon, so every
# engine still gets lexicon.txt; an engine's own rules come on top, for that engine only. Piper never gets them.

# A word of 2 to 6 capital letters ("LGD", "GDKP"): not a Roman numeral ("III", "XIV"), not before an apostrophe.
_INITIALS = re.compile(r"(?<![\w'])([A-Z]{2,6})(?![\w'])")
_ROMAN = re.compile(r"^M{0,3}(?:CM|CD|D?C{0,3})(?:XC|XL|L?X{0,3})(?:IX|IV|V?I{0,3})$")
_ELLIPSIS = re.compile(r"\.{2,}|\u2026")
_TO_COMMA = re.compile(r"(?<!\d)[:;](?!\d)|;|\s*[\u2013\u2014]\s*|\s+-{1,2}\s+")
_DROPPED = re.compile(r"[\"\u201c\u201d()\[\]{}*]")
_STACKED = re.compile(r"\s*([,.])(?:\s*[,.])+")


def spell_initials(text: str) -> str:
    """ "LGD" -> "L G D," (each letter on its own, a comma after unless punctuation follows)."""
    def spaced(m: re.Match) -> str:
        word = m.group(1)
        if _ROMAN.match(word):
            return word
        after = text[m.end():m.end() + 1]
        return " ".join(word) + ("" if after and after in ",.!?;:" else ",")
    return _INITIALS.sub(spaced, text)


def plain_punctuation(text: str) -> str:
    """Commas and periods only: ! ? and ellipses end a sentence with a period; colons, semicolons and dashes
    become commas (not those inside numbers: "3:30"); quotes and brackets go."""
    text = _ELLIPSIS.sub(".", text)
    text = re.sub(r"[!?]+", ".", text)
    text = _TO_COMMA.sub(", ", text)
    text = _DROPPED.sub("", text)
    # ", ." -> "."; ", ," -> ","; the last mark of a run wins when a period is in it
    text = _STACKED.sub(lambda m: "." if "." in m.group(0) else ",", text)
    text = re.sub(r"\s+([,.])", r"\1", text)
    text = re.sub(r"([,.])(?=[^\s\d,.])", r"\1 ", text)
    return _SPACES.sub(" ", text).strip(" ,")


TEXT_RULES = {"initials": spell_initials, "plain_punctuation": plain_punctuation, "split_at_periods": None}
"""The rules engine.json's "text_rules" may name, applied in this order. split_at_periods is not a text change:
the worker says each sentence on its own instead of joining short ones (split_sentences with min_chars=0)."""


def apply_text_rules(text: str, rules) -> str:
    for name, rule in TEXT_RULES.items():
        if rule is not None and name in rules:
            text = rule(text)
    return text


_SENTENCE_END = re.compile(r"(?<=[.!?])\s+(?=\S)")


def split_sentences(text: str, max_chars: int = 180, min_chars: int = 24) -> list[str]:
    """Splits at sentence ends; merges fragments shorter than min_chars into a neighbour and
    breaks any piece longer than max_chars at a comma or space."""
    if not text:
        return []
    pieces = [p.strip() for p in _SENTENCE_END.split(text) if p.strip()]
    merged: list[str] = []
    for piece in pieces:
        if merged and (len(merged[-1]) < min_chars or len(piece) < min_chars) \
                and len(merged[-1]) + 1 + len(piece) <= max_chars:
            merged[-1] = f"{merged[-1]} {piece}"
        else:
            merged.append(piece)
    out: list[str] = []
    for piece in merged:
        while len(piece) > max_chars:
            cut = max(piece.rfind(", ", 0, max_chars), piece.rfind("; ", 0, max_chars))
            if cut < max_chars // 3:
                cut = piece.rfind(" ", 0, max_chars)
            if cut <= 0:
                cut = max_chars
            out.append(piece[: cut + 1].strip())
            piece = piece[cut + 1:].strip()
        if piece:
            out.append(piece)
    return out
