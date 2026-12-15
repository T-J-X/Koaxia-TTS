"""The Rust app never calls itself "Voice Studio" where a player can see it.

The app is "True Kafka TTS" (docs/PHASE2_DECISIONS.md, Name). This scans what the exe shows: the page and its
scripts and styles (app/ui, previews included), the window settings (app/shell/tauri.conf.json) and the Rust
sources that make tray tips, notifications and messages (app/shell/src, app/core/src). Internal names stay:
the AppUserModelID TJX.TrueKafkaTTS.VoiceStudio is allowed.
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "app"
ALLOWED = ("TJX.TrueKafkaTTS.VoiceStudio",)
WORDS = re.compile(r"voice[\s_\-]*studio", re.IGNORECASE)


def _files():
    yield APP / "shell" / "tauri.conf.json"
    for folder, suffixes in ((APP / "ui", {".html", ".js", ".css", ".json"}), (APP / "shell" / "src", {".rs"}),
                             (APP / "core" / "src", {".rs"})):
        yield from sorted(p for p in folder.rglob("*") if p.suffix in suffixes)


def test_the_app_files_are_found():
    names = {p.name for p in _files()}
    assert {"index.html", "main.js", "tauri.conf.json", "main.rs"} <= names


def test_what_the_player_sees_never_says_voice_studio():
    found = []
    for path in _files():
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            for allowed in ALLOWED:
                line = line.replace(allowed, "")
            if WORDS.search(line):
                found.append(f"{path.relative_to(ROOT)}:{number}: {line.strip()[:100]}")
    assert not found, "the app is True Kafka TTS, not Voice Studio:\n" + "\n".join(found)


def test_the_guard_sees_the_words_in_every_spelling():
    for text in ("Voice Studio", "VOICE STUDIO", "voice-studio", "VoiceStudio", "voice_studio"):
        assert WORDS.search(text)
