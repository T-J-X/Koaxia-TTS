"""The offline guide is installed beside assets/, independently of the Alpha guide."""

import re
from pathlib import Path

INSTALL = Path(__file__).resolve().parents[1]
GUIDE = (INSTALL / "native/tutorial.html").read_text(encoding="utf-8")
FIRST = (INSTALL / "native/README.txt").read_text(encoding="utf-8")


def test_guide_uses_installed_art_and_fonts_without_the_old_recordings_or_server():
    files = set(re.findall(r"""(?:src=|href=|url\()["'](assets/[^"']+)""", GUIDE))
    scenes = set(re.findall(r"file: '(kafka_hero_\w+)'", GUIDE))
    assert scenes and any(f.endswith(".woff2") for f in files)
    for name in scenes:
        files.update(f"assets/{name}{part}" for part in (".jpg", "_clean.jpg", "_mask.png"))
    for file in files:
        assert ".." not in Path(file).parts
        assert (INSTALL / file).is_file(), file
    for unused in ("koaxia_guide_", "assets/voice/", "fetch(", "XMLHttpRequest", "/health", "127.0.0.1"):
        assert unused not in GUIDE


def test_guide_describes_the_native_choices_and_desktop_tools():
    text = GUIDE.split("<body>", 1)[1].split("<script>", 1)[0]
    for word in ("GPT-SoVITS v2 Pro", "Spoken Players Kafka", "Piper", "NVIDIA RTX", "AMD", "Intel",
                 "DirectML", "processor", "Test Kafka Voice", "unattended install",
                 "KafkaDoctor.txt", "--doctor", "--test-voice", "--simulate-wow"):
        assert word in text
    for stale in ("Qwen", "LuxTTS", "Hugging Face", "Python", "Free VRAM", "voice stability", ".ps1"):
        assert stale.lower() not in text.lower()
    for target in re.findall('href="#([^"]+)"', text):
        assert f'id="{target}"' in text


def test_beta_setup_is_visible_before_the_alpha_install_command():
    readme = (INSTALL.parent / "README.md").read_text(encoding="utf-8")
    intro, command, _ = readme.partition("```powershell")
    assert command and "(install/native/README.txt)" in intro
    assert "Alpha" in intro and "Install.cmd" in intro
    assert r"install\tutorial.html" in FIRST and "Join-Kafka-kit.cmd" in FIRST
    for term in ("Beta", "GPT-SoVITS v2 Pro", "Piper", "processor", "NVIDIA RTX", "AMD", "Intel",
                 "Test Kafka Voice", "Kafka Doctor"):
        assert term in FIRST
    assert "Python" not in FIRST


def test_setup_steps_work_without_copy_buttons_or_scripts():
    # A player can read the exact command and voice name even with all the buttons hidden.
    steps = GUIDE.split('id="game"', 1)[1].split("</ol>", 1)[0]
    visible = re.sub(r"<button\b.*?</button>", "", steps, flags=re.S)
    for text in (re.sub(r"<[^>]+>", "", visible), FIRST):
        order = ["Spoken Players - Chat TTS", "Voicepack", "Install.cmd", "/sp", "Spoken Players Kafka"]
        positions = [text.index(term) for term in order]
        assert positions == sorted(positions)
    assert 'id="chip" href="#status"' in GUIDE
    assert "html:not(.js) .chip" not in GUIDE
    assert "Start with Windows" in GUIDE
