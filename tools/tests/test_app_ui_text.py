"""What the Rust app calls itself where a player sees it: never "Voice Studio", and its window is Koaxia TTS.

The app is "Koaxia TTS" (the owner's new brand, 2026-12-15; docs/REDESIGN.md section 15, question 3), renamed
from "True Kafka TTS". This scans what the exe shows: the page and its scripts and styles (app/ui, previews
included), the window settings (app/shell/tauri.conf.json) and the Rust sources that make tray tips,
notifications and messages (app/shell/src, app/core/src). Internal names stay: the AppUserModelID
TJX.TrueKafkaTTS.VoiceStudio is allowed. The exe and its file details are Koaxia TTS too (owner, 2026-12-15, R3);
the installer still names an earlier kit's "True Kafka Voice Studio.lnk" shortcut (to remove it) and the
PowerShell functions it ports (Start-VoiceStudio...), which no player sees.
"""

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "app"
ALLOWED = ("TJX.TrueKafkaTTS.VoiceStudio", "True Kafka Voice Studio.lnk", "Start-VoiceStudio", "Stop-VoiceStudio",
           "Get-VoiceStudioProcesses")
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
    assert not found, "the app is Koaxia TTS, not Voice Studio:\n" + "\n".join(found)


def test_the_guard_sees_the_words_in_every_spelling():
    for text in ("Voice Studio", "VOICE STUDIO", "voice-studio", "VoiceStudio", "voice_studio"):
        assert WORDS.search(text)


WINDOW_TITLE = "Koaxia TTS by TJX"


def test_the_window_is_called_koaxia_tts_everywhere_it_is_looked_up():
    """The window's title is what a player sees in the taskbar and Alt+Tab, and what Windows CI finds the window
    by (app/shell/tests/lifecycle/lifecycle.ps1): the config, the page's own title and the test agree."""
    conf = json.loads((APP / "shell" / "tauri.conf.json").read_text(encoding="utf-8"))
    main = [w for w in conf["app"]["windows"] if w["label"] == "main"]
    assert [w["title"] for w in main] == [WINDOW_TITLE]
    page = (APP / "ui" / "index.html").read_text(encoding="utf-8")
    assert f"<title>{WINDOW_TITLE}</title>" in page
    lifecycle = (APP / "shell" / "tests" / "lifecycle" / "lifecycle.ps1").read_text(encoding="ascii")
    assert f"$AppWindowTitle = '{WINDOW_TITLE}'" in lifecycle
    assert "True Kafka TTS by TJX" not in lifecycle


def test_the_rename_keeps_the_exe_and_its_identity():
    """What players and Windows show is Koaxia TTS, the exe's file details (Task Manager) included; its Tauri
    identifier and the AppUserModelID stay, so the taskbar pin still finds the app (the installer finds earlier
    exes by every name they had: app/core/src/install/names.rs)."""
    conf = json.loads((APP / "shell" / "tauri.conf.json").read_text(encoding="utf-8"))
    assert conf["productName"] == "Koaxia TTS"
    assert conf["mainBinaryName"] == "Koaxia TTS"
    assert conf["identifier"] == "TJX.TrueKafkaTTS.VoiceStudio"
    lib = (APP / "core" / "src" / "lib.rs").read_text(encoding="utf-8")
    assert 'pub const PRODUCT_NAME: &str = "Koaxia TTS";' in lib
