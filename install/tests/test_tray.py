"""The tray icon's reading of the logs, the server and the checks (no Windows or icon needed)."""

import datetime as dt
import importlib.util
import json
from pathlib import Path

spec = importlib.util.spec_from_file_location("kafka_tray", Path(__file__).resolve().parents[1] / "kafka_tray.py")
tray = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tray)

NOW = dt.datetime(2026, 12, 8, 20, 30, 0, tzinfo=dt.timezone.utc)

LOG = """\
20:10:00Z [4100] Kafka voice 0.4.0 loaded into C:\\Program Files (x86)\\World of Warcraft\\_retail_\\Wow.exe
20:10:05Z [4100] server unavailable (server answered 503): said "Hello" with the fallback voice
20:11:00Z [4100] said "Pull in three" in 1.2s (first audio after 150ms, 1.4 s of speech)
20:12:00Z [5200] Kafka voice 0.4.0 loaded into C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe
"""


def test_bridge_log_gives_the_last_line_and_when_wow_loaded_the_voice():
    out = tray.parse_bridge(LOG.splitlines(), NOW)
    assert out["last"]["who"] == "server" and out["last"]["at"] == NOW.replace(minute=11)
    assert out["wow_loaded"] == NOW.replace(minute=10)  # powershell.exe (a test) is not WoW


def test_windows_backup_voice_and_its_reason():
    lines = LOG.splitlines()[:2]
    out = tray.parse_bridge(lines, NOW)
    assert out["last"]["who"] == "windows" and out["last"]["why"] == "server answered 503"
    assert tray.who_spoke(out["last"], None) == "the Windows backup voice"


def test_a_stamp_after_now_is_yesterday():
    out = tray.parse_bridge(["23:59:00Z [1] said \"x\" in 1s"], NOW)
    assert out["last"]["at"] == NOW.replace(hour=23, minute=59) - dt.timedelta(days=1)


def test_piper_is_told_from_the_servers_last_line():
    last = {"at": NOW, "who": "server", "why": ""}
    assert tray.who_spoke(last, {"voice": "piper", "at": NOW.timestamp() + 1}) == "Kafka (Piper fallback)"
    assert tray.who_spoke(last, {"voice": "qwen", "at": NOW.timestamp()}) == "Kafka"
    assert tray.who_spoke(last, {"voice": "piper", "at": NOW.timestamp() - 3600}) == "Kafka"


def test_server_colours():
    assert tray.server_status(None)[0] == tray.RED
    assert tray.server_status({"state": "ready", "backend": "faster-qwen3-tts", "speed": 2.4})[0] == tray.GREEN
    assert tray.server_status({"state": "loading", "voice": "piper"})[0] == tray.AMBER
    colour, line = tray.server_status({"state": "loading", "voice": "piper", "loading_s": 60, "last_load_s": 240})
    assert colour == tray.AMBER and "about 3 minutes left" in line and "Piper" in line
    colour, line = tray.server_status({"state": "error", "error": "CUDA out of memory", "voice": "piper"})
    assert colour == tray.AMBER and "CUDA out of memory" in line and "Piper" in line
    assert tray.server_status({"state": "error", "error": "x", "voice": "none"})[0] == tray.RED


def test_louie_status_messages_and_eta():
    assert tray.eta_minutes_text(None) == "a few minutes"
    assert tray.eta_minutes_text({"loading_s": 10}) == "a few minutes"
    assert tray.eta_minutes_text({"loading_s": 200}) == "just a few more minutes"
    assert tray.eta_minutes_text({"loading_s": 100, "last_load_s": 130}) == "less than a minute"
    assert tray.eta_minutes_text({"loading_s": 60, "last_load_s": 115}) == "about 1 minute"
    assert tray.eta_minutes_text({"loading_s": 60, "last_load_s": 240}) == "about 3 minutes"

    down = tray.louie_status_message(None)
    assert down.startswith("Hi there, the TTS server is not running yet.")
    loading = tray.louie_status_message({"state": "loading", "loading_s": 60, "last_load_s": 240})
    assert loading == "Hi there, take your time, relax, and the TTS server will be on in about 3 minutes."
    retrying = tray.louie_status_message({"state": "error", "error": "stopped; starting it again in 90 s"})
    assert "Hi there, take your time, relax" in retrying and "about 2 minutes" in retrying
    backoff = tray.louie_status_message({"state": "error", "error": "2 earlier tries; trying again at 21:15"})
    assert "Hi there, the TTS server is not running yet" in backoff and "21:15" in backoff
    ready = tray.louie_status_message({"state": "ready"})
    assert "Hi there, I've been waiting for you." in ready and "real Kafka using a bridge and not Piper" in ready
    custom = tray.louie_status_message({"state": "ready"}, name="Alex")
    assert custom.startswith("Hi Alex, I've been waiting for you.") and "World of Warcraft" in custom
    assert isinstance(tray.read_player_name(), str)


def test_tutorial_guide_is_present():
    guide = Path(__file__).resolve().parents[1] / "tutorial.html"
    assets = Path(__file__).resolve().parents[1] / "assets"
    assert guide.is_file()
    for name in ("tjx_logo.png", "kafka_hero.png", "kafka_avatar.png",
                 "kafka_ring_green.png", "kafka_ring_amber.png", "kafka_ring_red.png", "kafka_ring_grey.png"):
        assert (assets / name).is_file(), f"missing asset {name}"
    assert (guide.parent / "helper-ui.ps1").is_file()
    html = guide.read_text(encoding="utf-8")
    assert "KOAXIA TTS" in html and "TRUE KAFKA TTS" not in html  # the app's new name (owner, 2026-12-15)
    assert "Koaxia TTS is the new name of <strong>True Kafka TTS</strong>" in html
    assert "TJX" in html
    assert "https://github.com/T-J-X/Koaxia-TTS" in html
    assert "Spoken Players Kafka" in html
    assert "/sp" in html
    assert "kafka_sapi.dll" in html
    assert "Hi there, take your time, relax" in html
    assert tray.PROJECT_NAME == "Koaxia TTS"
    assert tray.PROJECT_AUTHOR == "TJX"
    assert tray.PROJECT_GITHUB == "https://github.com/T-J-X/Koaxia-TTS"
    # Verify custom avatar tray icon & animated TJX glitch logo frames when Pillow is installed
    if importlib.util.find_spec("PIL") is not None:
        icon_img = tray.make_image(tray.GREEN)
        assert icon_img.size == (64, 64)
        frames = tray.make_glitch_logo_frames(assets / "tjx_logo.png", width=148)
        assert len(frames) == 3


def test_tutorial_guide_has_its_files_and_its_landmarks():
    """The guide opens from the player's disk: every picture, font and clip it names ships beside it."""
    import re
    install = Path(__file__).resolve().parents[1]
    html = (install / "tutorial.html").read_text(encoding="utf-8")
    named = set(re.findall(r"assets/[A-Za-z0-9_./-]+\.(?:png|jpg|svg|ico|woff2)", html))
    # the scenes are drawn by the script from three files each, the clips are played from assets/voice
    scenes = re.findall(r"file: '(kafka_hero_[a-z_]+)'", html)
    assert len(scenes) >= 4, scenes
    named |= {f"assets/{scene}{part}" for scene in scenes for part in (".jpg", "_clean.jpg", "_mask.png")}
    clips = re.findall(r"file: '(Kafka_[A-Za-z0-9_]+\.wav)'", html)
    assert len(clips) == 4, clips
    named |= {f"assets/voice/{clip}" for clip in clips}
    missing = sorted(name for name in named if not (install / name).is_file())
    assert not missing, f"the guide names files that are not in install/: {missing}"
    for tab in ("voice", "wow", "health", "models"):   # the app's four tabs, pictured
        assert f"assets/koaxia_guide_{tab}.jpg" in named, tab
    # one page for a screen reader: one main landmark, one first heading, and the old links still have a place to land
    assert html.count("<main ") == 1 and html.count("<h1") == 1
    for old in ("wow", "bridge", "certs", "tools", "models"):
        assert f'id="{old}"' in html, f"#{old} has nowhere to land"
    # the only address the page asks is the TTS server's /health
    asked = set(re.findall(r"""(?:fetch\(|src=|href=)["']?(https?://[^"'\s)]+)""", html))
    assert not {a for a in asked if "127.0.0.1" in a}, asked   # the health address is a constant, not written into markup
    assert "var HEALTH_URL = 'http://127.0.0.1:41729/health';" in html


def test_a_failed_check_makes_the_icon_red_and_is_told_once():
    checks = [{"name": "voice engine signed (WoW needs it)", "level": "problem", "detail": "NotSigned", "fix": "run Install Kafka"},
              {"name": "Windows lists the voice", "level": "ok", "detail": "", "fix": ""}]
    colour, lines, problems = tray.checks_status(checks)
    assert colour == tray.RED and lines[0].startswith("PROBLEM") and len(problems) == 1
    assert tray.worst(tray.GREEN, colour) == tray.RED
    n = tray.Notices()
    first = n.update(tray.GREEN, "ready", problems, None, None, 0)
    assert any("signed" in t for t, _ in first)
    assert n.update(tray.GREEN, "ready", problems, None, None, 1) == []
    back = n.update(tray.GREEN, "ready", [], None, None, 2)
    assert any("pass again" in m for _, m in back)


def test_server_changes_are_told():
    n = tray.Notices()
    assert n.update(tray.AMBER, "loading", None, None, None, 0) == []
    assert n.update(tray.GREEN, "ready", None, None, None, 1)[0][0] == "Kafka is ready"
    assert n.update(tray.RED, "not running", None, None, None, 2)[0][1] == "not running"


def test_a_new_test_result_is_told():
    n = tray.Notices()
    assert n.update(tray.GREEN, "ready", None, None, {"at": "1", "headline": "a"}, 0) == []
    told = n.update(tray.GREEN, "ready", None, None, {"at": "2", "headline": "KAFKA spoke"}, 1)
    assert told and "KAFKA spoke" in told[0][1]


def test_tooltip_fits_windows():
    last = {"at": NOW, "who": "server", "why": ""}
    tip = tray.tooltip(tray.RED, "x" * 200, "Kafka (Piper fallback)", last,
                       [{"name": "y" * 200}], NOW)
    assert len(tip) <= 127


def test_status_once_without_an_icon(tmp_path):
    (tmp_path / "bridge.log").write_text(LOG, encoding="utf-8")
    (tmp_path / "last-test.json").write_text(json.dumps({"at": "2026-12-08T20:20:00", "headline": "KAFKA spoke"}))
    out = tmp_path / "status.json"
    tray.get_checks = lambda _key: [{"name": "c", "level": "ok", "detail": "", "fix": ""}]
    assert tray.main(["--no-icon", "--port", "1", "--log-dir", str(tmp_path), "--status-out", str(out)]) == 0
    status = json.loads(out.read_text())
    assert status["colour"] == tray.RED  # nothing listens on port 1
    assert "WoW loaded the voice" in status["lines"]["wow"] and "KAFKA spoke" in status["lines"]["test"]


def test_kit_versions_read_as_alpha_0_x_y():
    # The first kits, kit-v1 .. kit-v11, count as 0.1.0 .. 0.11.0; from then on tags are kit-v0.x.y.
    assert tray.parse_kit_version("kit-v8") == (0, 8, 0)
    assert tray.parse_kit_version("v7") == (0, 7, 0)
    assert tray.parse_kit_version("kit-v0.12.3") == (0, 12, 3)
    assert tray.parse_kit_version("kit-v0.12.0 (1a2b3c4)") == (0, 12, 0)
    assert tray.parse_kit_version("kit-v1.2") == (1, 2, 0)
    assert tray.parse_kit_version("from the repository") == (0, 0, 0)
    assert tray.parse_kit_version("dev") == (0, 0, 0)
    assert tray.parse_kit_version("kit-v0.12.0") > tray.parse_kit_version("kit-v11")
    assert tray.format_kit_version("kit-v11") == "Alpha 0.11.0"
    assert tray.format_kit_version("v0.12.1 (abc)") == "Alpha 0.12.1"
    assert tray.format_kit_version("kit-v1.0.0") == "1.0.0"
    assert tray.format_kit_version("from the repository") == ""


def test_find_ready_release_requires_kit_json_and_newer_version(tmp_path):
    releases = [
        {"tag_name": "kit-v9", "draft": True, "assets": [{"name": "kit.json"}]},
        {"tag_name": "kit-v8", "draft": False, "assets": [{"name": "KafkaTTS_v8.zip.001"}]},  # still uploading
        {"tag_name": "kit-v7", "draft": False, "assets": [{"name": "kit.json"}]},
        {"tag_name": "kit-v6", "draft": False, "assets": [{"name": "kit.json"}]},
    ]
    assert tray.find_ready_release(releases, "kit-v6") == "kit-v7"
    assert tray.find_ready_release(releases, "kit-v7") is None
    # Once kit-v8 finishes and kit.json is uploaded, it becomes available.
    releases[1]["assets"].append({"name": "kit.json"})
    assert tray.find_ready_release(releases, "kit-v7") == "kit-v8"
    # 0.x.y tags come after the first kits
    releases.insert(0, {"tag_name": "kit-v0.12.0", "draft": False, "prerelease": True, "assets": [{"name": "kit.json"}]})
    assert tray.find_ready_release(releases, "kit-v11") == "kit-v0.12.0"
    assert tray.find_ready_release(releases, "kit-v0.12.0") is None


def test_installed_version_is_the_install_folders_own_first(tmp_path):
    # get-kafka.ps1 writes KafkaKit/installed.txt only after the installer window closes, so right after an
    # update it still names the old kit: the install folder's kit-version.txt (written while installing) wins.
    app, appdata = tmp_path / "app", tmp_path / "appdata"
    (appdata / "KafkaKit").mkdir(parents=True)
    app.mkdir()
    (appdata / "KafkaKit" / "installed.txt").write_text("kit-v9\n", encoding="utf-8")
    assert tray.installed_kit_version(app, local_appdata=appdata) == "kit-v9"
    (app / "kit-version.txt").write_text("kit-v11 (1a2b3c4)\n", encoding="utf-8")
    assert tray.installed_kit_version(app, local_appdata=appdata) == "kit-v11 (1a2b3c4)"
    assert tray.format_kit_version(tray.installed_kit_version(app, local_appdata=appdata)) == "Alpha 0.11.0"


def test_find_ready_release_respects_alpha_and_stable_channels():
    releases = [
        {"tag_name": "kit-v9", "draft": False, "prerelease": True, "assets": [{"name": "kit.json"}]},
        {"tag_name": "kit-v8", "draft": False, "prerelease": False, "assets": [{"name": "kit.json"}]},
    ]
    assert tray.find_ready_release(releases, "kit-v7", channel="alpha") == "kit-v9"
    assert tray.find_ready_release(releases, "kit-v7", channel="stable") == "kit-v8"
    assert tray.find_ready_release(releases, "kit-v8", channel="stable") is None
    assert tray.find_ready_release(releases, "kit-v8", channel="alpha") == "kit-v9"
