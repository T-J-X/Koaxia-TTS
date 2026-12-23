"""The installer and the kit carry both reference clips: Qwen3-TTS clones from refs/kafka_ref_clean.wav,
LuxTTS from refs/kafka_ref_short.wav (server/kafkatts/luxtts.py short_reference looks for it beside the first)."""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def test_the_installer_copies_the_short_clip_beside_the_full_one():
    text = (ROOT / "install" / "install.ps1").read_text(encoding="ascii")
    block = text[text.index("$refsDir = Join-Path $InstallDir 'refs'"):]
    block = block[:block.index("Write-Host \"  bridge:")]
    assert "@('kafka_ref_short.wav', 'kafka_ref_short.txt')" in block
    assert "Join-Path $Kit 'refs'" in block
    assert re.search(r'Copy-VoiceFile \$src \$InstallDir "refs\\\$name"', block)


def test_the_kit_builder_copies_the_whole_refs_folder():
    text = (ROOT / "tools" / "make_kit.sh").read_text()
    line = next(x for x in text.splitlines() if x.startswith("for item in "))
    assert " refs " in line
    for name in ("kafka_ref_clean.wav", "kafka_ref_clean.txt", "kafka_ref_short.wav", "kafka_ref_short.txt"):
        assert (ROOT / "refs" / name).is_file(), name
