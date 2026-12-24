"""Koaxia TTS by TJX - system tray icon & desktop helper.

Run by the install's pythonw.exe (no console window), at logon for the user who plays (the scheduled
task "KafkaTTS Tray"; the Start menu's "Kafka voice tray" starts it again after Quit).
GitHub: https://github.com/T-J-X/True-Kafka-TTS

The icon's colour:  green  Kafka's real voice is loaded and warm, and the voice checks pass;
                    amber  the model is loading, or failed and Kafka's Piper voice speaks meanwhile;
                    red    the server is not running, or a voice check failed (WoW would not hear her);
                    grey   not known yet.
Its tooltip and menu say what the server is doing, who spoke WoW's last line and when (Kafka,
Kafka's Piper fallback or the Windows backup voice, from bridge.log), whether WoW has loaded the
voice, and the voice checks (signed, trusted, registered where WoW looks: tray-helper.ps1). It notifies
when one of these changes for the worse, or back. Menu: Test voice, True Kafka Helper (Tutorial),
Open Setup Guide, Start / Restart server, Run Kafka Doctor, Open logs folder, GitHub, Quit.

    pythonw kafka_tray.py
    pythonw kafka_tray.py --tutorial                              (desktop helper window)
    python kafka_tray.py --selftest 20 --status-out status.json   (CI: runs, writes what it saw, quits)
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
import logging
import logging.handlers
import os
import re
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path
from typing import Optional

HERE = Path(__file__).resolve().parent
ASSETS = HERE / "assets"
PROJECT_NAME = "Koaxia TTS"
PROJECT_AUTHOR = "TJX"
PROJECT_GITHUB = "https://github.com/T-J-X/True-Kafka-TTS"
GITHUB_RELEASES_API = "https://api.github.com/repos/T-J-X/True-Kafka-TTS/releases?per_page=15"
ONE_LINE_INSTALLER = "irm https://raw.githubusercontent.com/T-J-X/True-Kafka-TTS/main/get-kafka.ps1 | iex"
CREATE_NO_WINDOW = 0x08000000
CREATE_NEW_CONSOLE = 0x00000010
log = logging.getLogger("kafkatray")

GREEN, AMBER, RED, GREY = "green", "amber", "red", "grey"
COLOURS = {GREEN: (50, 230, 124), AMBER: (245, 183, 38), RED: (255, 66, 101), GREY: (139, 148, 158)}
RANK = {GREY: 0, GREEN: 1, AMBER: 2, RED: 3}


def log_dir() -> Path:
    if os.environ.get("KAFKA_TTS_LOG_DIR"):
        return Path(os.environ["KAFKA_TTS_LOG_DIR"])
    return Path(os.environ.get("LOCALAPPDATA") or Path.home()) / "KafkaTTS"


# A kit is tagged kit-v0.12.0 and reads "Alpha 0.12.0"; kit-v0.100.0 reads "Beta 0.1.0"; the first kits, kit-v1 ..
# kit-v11, count as 0.1.0 .. 0.11.0. common.ps1 (Voice Studio, the installer) and get-kafka.ps1 read them alike.
KIT_VERSION = re.compile(r"(?<![A-Za-z0-9])v(\d{1,6})(?:\.(\d{1,6}))?(?:\.(\d{1,6}))?", re.IGNORECASE)


def parse_kit_version(tag: str) -> tuple[int, int, int]:
    m = KIT_VERSION.search(str(tag or "").strip())
    if not m:
        return (0, 0, 0)
    if m.group(2) is None:
        return (0, int(m.group(1)), 0)
    return (int(m.group(1)), int(m.group(2)), int(m.group(3) or 0))


def format_kit_version(tag: str) -> str:
    """'Alpha 0.12.0', 'Beta 0.1.0' for kit-v0.100.0, just '1.2.0' from 1.0.0 on; '' when the tag has no version."""
    ver = parse_kit_version(tag)
    if ver == (0, 0, 0):
        return ""
    if ver[0] == 0 and ver[1] >= 100 and ver[1] % 100 == 0:
        return f"Beta 0.{ver[1] // 100}.{ver[2]}"
    num = ".".join(str(n) for n in ver)
    return f"Alpha {num}" if ver[0] == 0 else num


def installed_kit_version(install_dir: Path = HERE, local_appdata: Optional[Path] = None) -> str:
    """The install folder's kit-version.txt (install.ps1 writes it while installing), else get-kafka.ps1's
    note, which it writes only once the installer window is closed (read first, it still said V9 after an update)."""
    base = local_appdata or Path(os.environ.get("LOCALAPPDATA") or Path.home())
    for candidate in (install_dir / "kit-version.txt", base / "KafkaKit" / "installed.txt"):
        try:
            if candidate.is_file():
                # utf-8-sig: Windows PowerShell 5.1's Set-Content -Encoding UTF8 puts a byte-order mark in front.
                line = candidate.read_text(encoding="utf-8-sig", errors="replace").splitlines()[0].strip()
                if line:
                    return line
        except (OSError, IndexError):
            pass
    return ""


def read_update_channel() -> str:
    """Release channel ('alpha' or 'stable', default 'alpha' while in Alpha)."""
    try:
        import winreg
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"SOFTWARE\KafkaTTS", 0, winreg.KEY_READ) as k:
            val = str(winreg.QueryValueEx(k, "UpdateChannel")[0] or "").strip().lower()
            if val in ("alpha", "stable"):
                return val
    except (OSError, ImportError):
        pass
    return "alpha"


def write_update_channel(channel: str) -> str:
    norm = "stable" if str(channel or "").strip().lower() == "stable" else "alpha"
    try:
        import winreg
        with winreg.CreateKey(winreg.HKEY_CURRENT_USER, r"SOFTWARE\KafkaTTS") as k:
            winreg.SetValueEx(k, "UpdateChannel", 0, winreg.REG_SZ, norm)
    except (OSError, ImportError):
        pass
    return norm


def _published_at(rel: dict) -> float:
    try:
        return dt.datetime.fromisoformat(str(rel.get("published_at") or "").replace("Z", "+00:00")).timestamp()
    except (TypeError, ValueError, OverflowError, OSError):
        return float("-inf")


def find_ready_release(releases: list, installed_tag: str, channel: str = "alpha") -> Optional[str]:
    """The newest ready kit's tag that is newer than `installed_tag`, or None: the rule of common.ps1's
    Select-KitUpdate (install/tests/test_version_rule.py holds the two side by side). Ready: not a draft,
    a kit-* tag, kit.json uploaded (the last file a build publishes); 'stable' skips pre-releases. Between
    two tags of the same version the later upload wins. Tags with no version (test kits) only count when
    nothing installed has one, and then any other tag is an update."""
    have = parse_kit_version(installed_tag)
    stable = str(channel or "alpha").strip().lower() == "stable"
    best_tag: Optional[str] = None
    best_ver, best_pub = (0, 0, 0), float("-inf")
    for rel in releases or ():
        if not isinstance(rel, dict) or rel.get("draft"):
            continue
        tag = str(rel.get("tag_name") or "")
        if not tag.lower().startswith("kit-"):
            continue
        if stable and rel.get("prerelease"):
            continue
        assets = rel.get("assets") or ()
        if not any(isinstance(a, dict) and a.get("name") == "kit.json" for a in assets):
            continue
        ver, pub = parse_kit_version(tag), _published_at(rel)
        if best_tag is None or ver > best_ver or (ver == best_ver and pub > best_pub):
            best_tag, best_ver, best_pub = tag, ver, pub
    if best_tag is None:
        return None
    if best_ver > (0, 0, 0):
        return best_tag if have == (0, 0, 0) or best_ver > have else None
    if have > (0, 0, 0):
        return None
    return best_tag if best_tag.lower() != str(installed_tag or "").strip().lower() else None


def check_github_update(installed_tag: str, api_url: str = GITHUB_RELEASES_API,
                        timeout: float = 4.0, channel: str = "alpha") -> Optional[str]:
    try:
        req = urllib.request.Request(
            api_url,
            headers={"User-Agent": "True-Kafka-TTS-Tray", "Accept": "application/vnd.github+json"},
        )
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            data = json.loads(resp.read().decode("utf-8", errors="replace"))
        if isinstance(data, list):
            return find_ready_release(data, installed_tag, channel=channel)
    except Exception:  # noqa: BLE001 - offline or GitHub rate limit
        pass
    return None


# ---- reading what happened (no Windows needed: tested on any system) --------------------------------

BRIDGE_LINE = re.compile(r"^(\d\d):(\d\d):(\d\d)Z \[(\d+)\] (.*)$")


def when(hms: tuple[int, int, int], now: dt.datetime) -> dt.datetime:
    """bridge.log stamps lines with the UTC time of day only: the latest such moment not after now."""
    at = now.replace(hour=hms[0], minute=hms[1], second=hms[2], microsecond=0)
    if at > now + dt.timedelta(seconds=60):
        at -= dt.timedelta(days=1)
    return at


def parse_bridge(lines: list[str], now: dt.datetime) -> dict:
    """From bridge.log's last lines (now: aware UTC): the last line WoW (or a test) had spoken, who
    spoke it, and when WoW last loaded the voice."""
    out: dict = {"last": None, "wow_loaded": None}
    for raw in lines:
        m = BRIDGE_LINE.match(raw.strip())
        if not m:
            continue
        at = when((int(m[1]), int(m[2]), int(m[3])), now)
        msg = m[5]
        if msg.startswith("said "):
            out["last"] = {"at": at, "who": "server", "why": ""}
        elif "with the fallback voice" in msg:
            why = re.search(r"server unavailable \((.*)\): said", msg)
            out["last"] = {"at": at, "who": "windows", "why": why[1] if why else ""}
        elif "not said" in msg:
            out["last"] = {"at": at, "who": "nobody", "why": "the server was not running and there is no backup voice"}
        elif "loaded into" in msg and re.search(r"\\wow[^\\]*\.exe$", msg, re.IGNORECASE):
            out["wow_loaded"] = at
    return out


def ago(at: dt.datetime, now: dt.datetime) -> str:
    s = max(0, int((now - at).total_seconds()))
    if s < 90:
        return "just now" if s < 10 else f"{s} s ago"
    if s < 90 * 60:
        return f"{round(s / 60)} min ago"
    return f"at {at.astimezone().strftime('%H:%M')}"


def who_spoke(last: Optional[dict], server_last: Optional[dict]) -> str:
    """bridge.log says whether the server or the Windows voice spoke; the server says whether that
    was Qwen3-TTS or its Piper fallback."""
    if not last:
        return ""
    if last["who"] == "windows":
        return "the Windows backup voice"
    if last["who"] == "nobody":
        return "nobody (the server was down)"
    if server_last and server_last.get("voice") == "piper" and abs(server_last.get("at", 0) - last["at"].timestamp()) < 120:
        return "Kafka (Piper fallback)"
    return "Kafka"


def eta_minutes_text(health: Optional[dict]) -> str:
    """Plain-English remaining load time from /health's loading_s and last_load_s."""
    if not health:
        return "a few minutes"
    so = health.get("loading_s")
    took = health.get("last_load_s")
    if took and so is not None:
        left = float(took) - float(so)
        if left <= 45:
            return "less than a minute"
        mins = max(1, int((left + 59.999) // 60))
        return f"about {mins} {'minute' if mins == 1 else 'minutes'}"
    if so is not None and float(so) > 180:
        return "just a few more minutes"
    return "a few minutes"


def louie_status_message(health: Optional[dict], name: str = "") -> str:
    """Friendly status line for the player ("Hi there" with no name) matching test-voice.ps1."""
    who = (name or "").strip() or "there"
    if health is None:
        return f"Hi {who}, the TTS server is not running yet. It needs a quick start from the Kafka tray icon or a check with Kafka Doctor."
    state = health.get("state")
    if state in ("ready", "idle"):
        return f"Hi {who}, I've been waiting for you. This is the real Kafka using a bridge and not Piper, ready to use with World of Warcraft."
    if state == "loading":
        return f"Hi {who}, take your time, relax, and the TTS server will be on in {eta_minutes_text(health)}."
    error = str(health.get("error") or "")
    m = re.search(r"starting it again in (\d+) s", error)
    if m:
        mins = max(1, int((float(m[1]) + 59.999) // 60))
        unit = "minute" if mins == 1 else "minutes"
        return f"Hi {who}, take your time, relax, and the TTS server will try again in about {mins} {unit}. My backup voice is covering for now."
    m = re.search(r"trying again at (\d+:\d+)", error)
    if m:
        return f"Hi {who}, the TTS server is not running yet. It needs to wait until {m[1]} to try again, or click Restart server in the Kafka tray."
    return f"Hi {who}, the TTS server is not running yet. It needs a check with Kafka Doctor because the voice model could not load on the graphics card."


def server_status(health: Optional[dict]) -> tuple[str, str]:
    """The server's colour and one line about it."""
    if health is None:
        return RED, "Server not running (it starts within 5 minutes, or use Start server)"
    state = health.get("state")
    piper = health.get("voice") == "piper"
    meanwhile = "; Kafka's Piper voice speaks meanwhile" if piper else ""
    if state == "ready":
        speed = health.get("speed") or 0
        return GREEN, f"Kafka is ready and warm ({health.get('backend')}, {speed:.1f}x real time)"
    if state == "idle":
        return GREEN, "Kafka is ready (the model sleeps; the next line wakes it)"
    if state == "loading":
        eta = eta_minutes_text(health)
        when_note = f"{eta} left" if health.get("last_load_s") and health.get("loading_s") is not None else "1 to 8 minutes"
        return AMBER, f"Loading Kafka's voice model ({when_note})" + meanwhile
    error = str(health.get("error") or "unknown error")
    return (AMBER if piper else RED), f"Kafka's model failed: {error}" + meanwhile


def checks_status(checks: Optional[list]) -> tuple[str, list[str], list[dict]]:
    """The checks' colour, a line for each, and the problems."""
    if checks is None:
        return GREY, ["Voice checks: not run yet"], []
    problems = [c for c in checks if c.get("level") == "problem"]
    lines = []
    for c in checks:
        mark = {"ok": "OK", "warning": "Warning", "problem": "PROBLEM"}.get(c.get("level"), "?")
        lines.append(f"{mark}: {c.get('name')}")
    return (RED if problems else GREEN), lines, problems


def worst(*colours: str) -> str:
    return max(colours, key=lambda c: RANK[c])


def tooltip(colour: str, server_line: str, spoke: str, last: Optional[dict], problems: list[dict], now: dt.datetime) -> str:
    """Windows cuts a tray tooltip at 127 characters."""
    parts = [f"{PROJECT_NAME}: " + {GREEN: "online", AMBER: "warming up", RED: "needs attention", GREY: "checking"}[colour]]
    if problems:
        parts.append(problems[0].get("name", "")[:56])
    else:
        parts.append(server_line.split(" (")[0][:56])
    if last and spoke:
        parts.append(f"Last line {ago(last['at'], now)}: {spoke}")
    text = "\n".join(parts)
    return text if len(text) <= 127 else text[:124] + "..."


class Notices:
    """Decides what to tell the user, comparing each new state with the last."""

    def __init__(self) -> None:
        self.server: Optional[str] = None
        self.problems: Optional[frozenset] = None
        self.last_at: Optional[dt.datetime] = None
        self.windows_told: float = 0.0
        self.test_seen: Optional[str] = None

    def update(self, health_colour: str, server_line: str, problems: Optional[list[dict]], last: Optional[dict],
               test: Optional[dict], clock: float) -> list[tuple[str, str]]:
        out: list[tuple[str, str]] = []
        if self.server is not None and health_colour != self.server:
            if health_colour == GREEN:
                out.append(("Kafka is ready", server_line))
            elif health_colour == RED or (health_colour == AMBER and self.server == GREEN):
                out.append(("Kafka voice", server_line))
        elif self.server is None and health_colour == RED:
            out.append(("Kafka voice", server_line))
        self.server = health_colour
        if problems is not None:
            names = frozenset(p.get("name") for p in problems)
            if names != self.problems:
                new = [p for p in problems if self.problems is None or p.get("name") not in self.problems]
                for p in new:
                    out.append((f"Kafka voice: {p.get('name')}", f"{p.get('detail')}\nFix: {p.get('fix')}"[:250]))
                if not names and self.problems:
                    out.append(("Kafka voice", "The voice checks pass again: signed, trusted and registered for WoW."))
                self.problems = names
        if last and last["who"] == "windows" and last["at"] != self.last_at and self.last_at is not None \
                and clock - self.windows_told > 900:
            out.append(("Kafka voice", "A line was spoken by the Windows backup voice: the TTS server was not running."))
            self.windows_told = clock
        if last:
            self.last_at = last["at"]
        elif self.last_at is None:
            self.last_at = dt.datetime.min.replace(tzinfo=dt.timezone.utc)
        if test:
            stamp = str(test.get("at"))
            if self.test_seen is not None and stamp != self.test_seen:
                out.append(("Kafka voice test", f"{test.get('headline')}\n{test.get('fix') or ''}".strip()[:250]))
            self.test_seen = stamp
        return out


# ---- Windows: settings, the server, the checks ------------------------------------------------------

def read_player_name() -> str:
    """The player's greeting name (user-editable in HKCU, or installer default in HKLM; empty when none is saved)."""
    try:
        import winreg
        for hive, flags in ((winreg.HKEY_CURRENT_USER, winreg.KEY_READ),
                            (winreg.HKEY_LOCAL_MACHINE, winreg.KEY_READ | winreg.KEY_WOW64_64KEY)):
            try:
                with winreg.OpenKey(hive, r"SOFTWARE\KafkaTTS", 0, flags) as k:
                    val = winreg.QueryValueEx(k, "PlayerName")[0]
                    if val and str(val).strip():
                        return str(val).strip()
            except OSError:
                continue
    except ImportError:
        pass
    return ""


def read_settings() -> tuple[str, int]:
    """The voice's token key and the server's port, as the installer registered them."""
    token_key, port = "SpokenPlayers_kafka", 41729
    try:
        import winreg
        view = winreg.KEY_READ | winreg.KEY_WOW64_64KEY
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"SOFTWARE\KafkaTTS", 0, view) as k:
            token_key = winreg.QueryValueEx(k, "TokenKey")[0] or token_key
        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, rf"SOFTWARE\Microsoft\Speech\Voices\Tokens\{token_key}", 0, view) as k:
            port = int(winreg.QueryValueEx(k, "ServerPort")[0])
    except (OSError, ImportError):  # not installed yet, or not Windows (tests)
        pass
    return token_key, port


def get_health(port: int) -> Optional[dict]:
    try:
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=3) as reply:
            return json.loads(reply.read().decode("utf-8"))
    except Exception:  # noqa: BLE001 - not running, or not answering
        return None


def powershell() -> str:
    return str(Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "WindowsPowerShell" / "v1.0" / "powershell.exe")


def run_helper(action: str, token_key: str, wait: bool) -> Optional[str]:
    """tray-helper.ps1, hidden."""
    command = [powershell(), "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File",
               str(HERE / "tray-helper.ps1"), "-Action", action, "-TokenKey", token_key]
    if not wait:
        subprocess.Popen(command, creationflags=CREATE_NO_WINDOW, stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        return None
    done = subprocess.run(command, creationflags=CREATE_NO_WINDOW, stdin=subprocess.DEVNULL,
                          capture_output=True, timeout=120)
    return done.stdout.decode("utf-8", "replace")


def get_checks(token_key: str) -> Optional[list]:
    try:
        text = run_helper("Checks", token_key, wait=True) or ""
        start = text.find("[")
        if start < 0:
            log.error("the voice checks said: %s", text.strip()[:500])
            return None
        checks = json.loads(text[start:])
        return checks if isinstance(checks, list) else [checks]
    except Exception:  # noqa: BLE001
        log.exception("the voice checks did not run")
        return None


def tail(path: Path, size: int = 65536) -> list[str]:
    try:
        with open(path, "rb") as f:
            f.seek(0, 2)
            f.seek(max(0, f.tell() - size))
            return f.read().decode("utf-8", "replace").splitlines()
    except OSError:
        return []


def read_json(path: Path) -> Optional[dict]:
    try:
        return json.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return None


def console_window() -> bool:
    if sys.platform != "win32":
        return False
    import ctypes
    return bool(ctypes.windll.kernel32.GetConsoleWindow())


APP_MUTEX = "Local\\KafkaTTS-App"   # common.ps1 $AppMutexName: Koaxia TTS (helper-ui.ps1) with its own tray icon


def app_running() -> bool:
    """Koaxia TTS is one app with its tray icon built in (Alpha 0.12.3 on): this icon would be a second one."""
    if sys.platform != "win32":
        return False
    import ctypes
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.OpenMutexW.restype = ctypes.c_void_p
    handle = k32.OpenMutexW(0x00100000, False, APP_MUTEX)  # SYNCHRONIZE
    if handle:
        k32.CloseHandle(ctypes.c_void_p(handle))
        return True
    return False


def one_instance() -> bool:
    if sys.platform != "win32":
        return True
    import ctypes
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    one_instance.handle = k32.CreateMutexW(None, False, "Local\\KafkaTTS-Tray")  # kept for the process's life
    return ctypes.get_last_error() != 183  # ERROR_ALREADY_EXISTS


def _ring_rgb(colour: str, angle: float) -> tuple[int, int, int]:
    """Ring colour at angle [0, 2*pi): red=offline, amber=Piper, green=full Qwen (green-blue-purple)."""
    if colour == RED:
        t = 0.5 + 0.5 * __import__("math").sin(angle)
        return (255, int(34 + 44 * t), int(58 + 38 * t))
    if colour == AMBER:
        t = 0.5 + 0.5 * __import__("math").sin(angle)
        return (255, int(152 + 64 * t), int(18 + 64 * t))
    if colour == GREEN:
        # Smooth 3-stop cyclic gradient: Emerald Green -> Electric Cyan-Blue -> Neon Purple/Magenta
        stops = ((50, 230, 124), (62, 230, 255), (186, 66, 245))
        u = (angle / (2.0 * __import__("math").pi)) % 1.0 * len(stops)
        i = int(u) % len(stops)
        j = (i + 1) % len(stops)
        f = u - int(u)
        a, b = stops[i], stops[j]
        return (int(a[0] + (b[0] - a[0]) * f), int(a[1] + (b[1] - a[1]) * f), int(a[2] + (b[2] - a[2]) * f))
    return (120, 140, 170)


def render_kafka_emblem(colour: str, size: int = 64, beacon: bool = True):
    """Renders Kafka's avatar with the 3D chrome ring tinted to status:
      red   = not working / offline
      amber = Piper CPU fallback / warming up
      green = full Qwen3-TTS GPU (green-blue-purple aurora ring)
    """
    import math
    from PIL import Image, ImageDraw, ImageFont

    avatar_path = ASSETS / "kafka_avatar.png"
    if not avatar_path.is_file():
        ring = COLOURS[colour] + (255,)
        img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        draw = ImageDraw.Draw(img)
        draw.ellipse((2, 2, size - 3, size - 3), fill=ring, outline=(242, 245, 249, 255), width=max(2, size // 20))
        try:
            font = ImageFont.load_default(size=int(size * 0.62))
        except TypeError:
            font = ImageFont.load_default()
        box = draw.textbbox((0, 0), "K", font=font)
        draw.text(((size - (box[2] - box[0])) / 2 - box[0], (size - (box[3] - box[1])) / 2 - box[1]), "K",
                  fill=(242, 245, 249, 255), font=font)
        return img

    av = Image.open(avatar_path).convert("RGBA").resize((size, size), Image.Resampling.LANCZOS)
    px = av.load()
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    opx = out.load()
    cx = cy = (size - 1) / 2.0
    half = size / 2.0
    r_inner = 0.72       # inside this radius: untouched Kafka portrait
    r_rim_in = 0.87      # crisp glowing outer status rim
    r_outer = 0.99       # circular alpha cutout

    for y in range(size):
        dy = (y - cy) / half
        for x in range(size):
            dx = (x - cx) / half
            dist = math.hypot(dx, dy)
            if dist > r_outer:
                continue
            r, g, b, _a = px[x, y]
            # Soft anti-aliased outer edge
            edge_a = 255 if dist <= r_outer - 0.03 else int(max(0.0, (r_outer - dist) / 0.03) * 255)
            if dist <= r_inner:
                opx[x, y] = (r, g, b, edge_a)
            else:
                angle = (math.atan2(dy, dx) + math.pi) % (2.0 * math.pi)
                tr, tg, tb = _ring_rgb(colour, angle)
                lum = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
                # Preserve 3D metallic specular highlights while shifting ring hue strongly
                boost = min(1.0, 0.25 + lum * 1.15)
                spec = max(0.0, (lum - 0.72) / 0.28)
                nr = min(255, int(tr * boost + (255 - tr) * spec * 0.55))
                ng = min(255, int(tg * boost + (255 - tg) * spec * 0.55))
                nb = min(255, int(tb * boost + (255 - tb) * spec * 0.55))
                if dist >= r_rim_in:
                    # Crisp luminous outer ring so status reads clearly at small taskbar sizes too
                    blend = 0.78 if size <= 64 else 0.68
                    nr = int(nr * (1.0 - blend) + tr * blend)
                    ng = int(ng * (1.0 - blend) + tg * blend)
                    nb = int(nb * (1.0 - blend) + tb * blend)
                elif dist < r_inner + 0.05:
                    # Smooth transition at inner border of ring
                    t = (dist - r_inner) / 0.05
                    nr = int(r * (1.0 - t) + nr * t)
                    ng = int(g * (1.0 - t) + ng * t)
                    nb = int(b * (1.0 - t) + nb * t)
                opx[x, y] = (nr, ng, nb, edge_a)

    if beacon:
        # 2x supersampled crisp status beacon for small taskbar icons
        hi = size * 2
        dot_layer = Image.new("RGBA", (hi, hi), (0, 0, 0, 0))
        draw = ImageDraw.Draw(dot_layer)
        dot_col = COLOURS[colour] + (255,)
        d = max(24, int(hi * 0.25))
        pad = max(2, hi // 28)
        draw.ellipse((hi - d - pad, hi - d - pad, hi - pad, hi - pad), fill=(18, 24, 38, 255))
        draw.ellipse((hi - d + 4 - pad, hi - d + 4 - pad, hi - 4 - pad, hi - 4 - pad), fill=dot_col)
        out.alpha_composite(dot_layer.resize((size, size), Image.Resampling.LANCZOS))
    return out


def make_image(colour: str):
    """64x64 system tray icon: Kafka avatar with status-tinted ring (red / amber / green-blue-purple)."""
    return render_kafka_emblem(colour, size=64, beacon=True)


def make_glitch_logo_frames(path: Path, width: int = 152) -> list:
    """Builds 3 PIL RGBA frames of TJX's logo: [clean, vhs_tear_a, vhs_tear_b]."""
    from PIL import Image, ImageChops

    base = Image.open(path).convert("RGBA")
    height = max(1, int(round(base.height * (width / base.width))))
    base = base.resize((width, height), Image.Resampling.LANCZOS)
    pad = 8
    canvas_size = (width + pad * 2, height + 4)

    clean = Image.new("RGBA", canvas_size, (0, 0, 0, 0))
    clean.paste(base, (pad, 2), base)

    def tear(dx_cyan: int, dx_mag: int, slice_y: float, slice_h: float, slice_dx: int):
        frame = Image.new("RGBA", canvas_size, (0, 0, 0, 0))
        r, g, b, a = base.split()
        zero = Image.new("L", base.size, 0)
        cyan = Image.merge("RGBA", (zero, g, b, a.point(lambda v: int(v * 0.55))))
        mag = Image.merge("RGBA", (r, zero, b, a.point(lambda v: int(v * 0.55))))
        frame.alpha_composite(cyan, (max(0, pad + dx_cyan), 2))
        frame.alpha_composite(mag, (max(0, pad + dx_mag), 2))
        frame.alpha_composite(base, (pad, 2))
        y0 = int(canvas_size[1] * slice_y)
        y1 = min(canvas_size[1], y0 + max(4, int(canvas_size[1] * slice_h)))
        strip = frame.crop((0, y0, canvas_size[0], y1))
        shifted = ImageChops.offset(strip, slice_dx, 0)
        frame.paste(shifted, (0, y0))
        return frame

    return [clean, tear(-5, 5, 0.22, 0.18, 6), tear(4, -4, 0.58, 0.20, -6)]


def make_avatar_badge(path: Path, size: int = 92, colour: str = GREEN):
    """Larger desktop helper avatar with the same Red / Amber / Green-Blue-Purple status ring."""
    return render_kafka_emblem(colour, size=size, beacon=False)


# ---- the icon ---------------------------------------------------------------------------------------

def enable_windows_menu_theme() -> None:
    """Allow Windows 10/11 native tray context menus to follow Dark Mode or Light Mode automatically."""
    if sys.platform != "win32":
        return
    try:
        import ctypes
        ux = ctypes.WinDLL("uxtheme.dll")
        # Ordinal 135: SetPreferredAppMode(1 = AllowDark -> follows Windows system Dark/Light setting)
        set_mode = ux[135]
        set_mode.argtypes = [ctypes.c_int]
        set_mode.restype = ctypes.c_int
        set_mode(1)
        # Ordinal 136: FlushMenuThemes()
        flush = ux[136]
        flush.argtypes = []
        flush.restype = None
        flush()
    except Exception:  # noqa: BLE001 - safe no-op on older Windows builds
        pass


class Tray:
    def __init__(self, args: argparse.Namespace):
        self.args = args
        token_key, port = read_settings()
        self.token_key = args.token_key or token_key
        self.port = args.port or port
        self.logs = Path(args.log_dir) if args.log_dir else log_dir()
        self.health: Optional[dict] = None
        self.checks: Optional[list] = None
        self.bridge: dict = {"last": None, "wow_loaded": None}
        self.test: Optional[dict] = None
        self.colour = GREY
        self.lines = {"server": "Server: checking...", "last": "", "wow": "", "checks": [], "test": ""}
        self.notices = Notices()
        self.tip = "Kafka voice: checking"
        self.quiet_mode = True   # quiet by default: the avatar ring shows status without spamming Windows toasts
        self.update_channel = read_update_channel()
        self.update_tag: Optional[str] = None
        self.notified_update_tag: Optional[str] = None
        self._update_checking = False
        self.icon = None
        self.icon_shown = False
        self.stop = threading.Event()
        self.check_now = threading.Event()
        self.lock = threading.Lock()

    # -- state --
    def refresh(self, with_checks: bool) -> list[tuple[str, str]]:
        now = dt.datetime.now(dt.timezone.utc)
        health = get_health(self.port)
        if with_checks:
            checks = get_checks(self.token_key)
            if checks is not None or self.checks is None:
                self.checks = checks
        bridge = parse_bridge(tail(self.logs / "bridge.log"), now)
        test = read_json(self.logs / "last-test.json")
        server_colour, server_line = server_status(health)
        checks_colour, check_lines, problems = checks_status(self.checks)
        spoke = who_spoke(bridge["last"], (health or {}).get("last_line"))
        with self.lock:
            self.health, self.bridge, self.test = health, bridge, test
            self.colour = worst(server_colour, checks_colour if self.checks is not None else GREEN)
            self.lines["server"] = server_line
            last = bridge["last"]
            if last:
                why = f" ({last['why']})" if last.get("why") else ""
                self.lines["last"] = f"Last line {ago(last['at'], now)}: {spoke}{why}"[:120]
            else:
                self.lines["last"] = "No line spoken through the voice yet"
            self.lines["wow"] = (f"WoW loaded the voice {ago(bridge['wow_loaded'], now)}" if bridge["wow_loaded"]
                                 else "WoW has not loaded the voice yet (start WoW after installing)")
            self.lines["checks"] = check_lines
            self.lines["test"] = (f"Last test ({str(test.get('at', ''))[11:16]}): {test.get('headline', '')}"[:120]
                                  if test else "")
            self.tip = tooltip(self.colour, server_line, spoke, last, problems, now)
        return self.notices.update(server_colour, server_line, problems if self.checks is not None else None,
                                   bridge["last"], test, time.monotonic())

    def status(self) -> dict:
        with self.lock:
            return {"colour": self.colour, "tooltip": self.tip, "lines": dict(self.lines),
                    "health": self.health, "checks": self.checks,
                    "bridge_last": ({**self.bridge["last"], "at": self.bridge["last"]["at"].isoformat()}
                                    if self.bridge["last"] else None),
                    "wow_loaded": self.bridge["wow_loaded"].isoformat() if self.bridge["wow_loaded"] else None,
                    "icon_shown": self.icon_shown, "console_window": console_window(),
                    "port": self.port, "token_key": self.token_key}

    def _poll_update_bg(self) -> None:
        if self._update_checking:
            return
        self._update_checking = True

        def worker() -> None:
            try:
                self.update_channel = read_update_channel()
                tag = check_github_update(installed_kit_version(HERE), channel=self.update_channel)
                if tag:
                    changed = False
                    should_notify = False
                    with self.lock:
                        if self.update_tag != tag:
                            self.update_tag = tag
                            changed = True
                        if self.notified_update_tag != tag:
                            self.notified_update_tag = tag
                            should_notify = True
                    if changed and self.icon is not None:
                        try:
                            self.icon.update_menu()
                        except Exception:  # noqa: BLE001
                            pass
                    if should_notify:
                        log.info("update ready on GitHub: %s", tag)
                        name = format_kit_version(tag) or tag
                        self.notify(
                            "Koaxia TTS update ready",
                            f"{name} is ready on GitHub. Right-click Kafka's tray icon -> Download update ({name}).",
                        )
            finally:
                self._update_checking = False

        threading.Thread(target=worker, name="kafkatray-update", daemon=True).start()

    def loop(self) -> None:
        next_checks = 0.0
        allow_updates = not self.args.no_icon and not (self.args.selftest and self.args.selftest > 0)
        next_update = time.monotonic() + 15.0 if allow_updates else float("inf")
        while not self.stop.is_set():
            clock = time.monotonic()
            with_checks = clock >= next_checks or self.check_now.is_set()
            if with_checks:
                self.check_now.clear()
                next_checks = clock + self.args.checks_every
            if allow_updates and clock >= next_update:
                next_update = clock + 1800.0
                self._poll_update_bg()
            try:
                notes = self.refresh(with_checks)
                self.show(notes)
            except Exception:  # noqa: BLE001 - the icon must keep going
                log.exception("refreshing the status failed")
            self.stop.wait(self.args.poll)

    def show(self, notes: list[tuple[str, str]]) -> None:
        icon = self.icon
        if icon is None:
            return
        if getattr(self, "shown_colour", None) != self.colour:
            icon.icon = make_image(self.colour)
            self.shown_colour = self.colour
        icon.title = self.tip
        icon.update_menu()
        for title, message in notes:
            log.info("notice: %s: %s", title, message.replace("\n", " "))
            if not self.quiet_mode:
                self.notify(title, message)

    # -- menu actions --
    def open_console(self, name: str) -> None:
        subprocess.Popen(["cmd.exe", "/d", "/c", str(HERE / name)], cwd=str(HERE), creationflags=CREATE_NEW_CONSOLE)

    def test_voice(self, *_):
        self.open_console("Test Kafka Voice.cmd")

    def open_tutorial_popup(self, *_):
        """Opens the WPF desktop helper (falling back to Tk / HTML if helper-ui.ps1 is missing)."""
        wpf = HERE / "helper-ui.ps1"
        if sys.platform == "win32" and wpf.is_file():
            command = [
                powershell(), "-STA", "-WindowStyle", "Hidden", "-NoProfile", "-ExecutionPolicy", "Bypass",
                "-File", str(wpf), "-Port", str(self.port),
            ]
        else:
            command = [sys.executable, str(Path(__file__).resolve()), "--tutorial", "--port", str(self.port)]
        try:
            subprocess.Popen(command, cwd=str(HERE), creationflags=CREATE_NO_WINDOW if sys.platform == "win32" else 0,
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except Exception:  # noqa: BLE001
            log.exception("opening helper window failed; opening HTML guide instead")
            self.open_full_guide()

    def open_full_guide(self, *_):
        guide = HERE / "tutorial.html"
        if guide.is_file():
            if sys.platform == "win32":
                os.startfile(str(guide))  # noqa: S606 - local HTML guide
            else:
                import webbrowser
                webbrowser.open(guide.as_uri())
        else:
            self.notify(PROJECT_NAME, "tutorial.html was not found next to kafka_tray.py. Re-run Install Kafka.")

    def open_github(self, *_):
        import webbrowser
        webbrowser.open(PROJECT_GITHUB)

    def download_update(self, *_):
        ch = read_update_channel()
        # KAFKA_KIT_PAUSE: the window waits for Enter after a stop, so what went wrong can be read
        cmd_str = f"$env:KAFKA_UPDATE_CHANNEL='{ch}'; $env:KAFKA_KIT_PAUSE='1'; {ONE_LINE_INSTALLER}"
        cmd = [powershell(), "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", cmd_str]
        subprocess.Popen(cmd, creationflags=CREATE_NEW_CONSOLE if sys.platform == "win32" else 0)

    def toggle_update_channel(self, *_):
        nxt = "stable" if read_update_channel() == "alpha" else "alpha"
        self.update_channel = write_update_channel(nxt)
        self.update_tag = None
        if self.icon is not None:
            self.icon.update_menu()
        self.check_updates_now()

    def check_updates_now(self, *_):
        def _run():
            ch = read_update_channel()
            self.update_channel = ch
            cur = installed_kit_version(HERE)
            tag = check_github_update(cur, channel=ch)
            if tag:
                self.update_tag = tag
                if self.icon is not None:
                    self.icon.update_menu()
                name = format_kit_version(tag) or tag
                self.notify(f"{PROJECT_NAME} update ready ({ch} channel)",
                            f"{name} is ready on GitHub. Click 'Download update ({name})' in the tray menu for a fast update.")
            else:
                self.update_tag = None
                if self.icon is not None:
                    self.icon.update_menu()
                have = format_kit_version(cur) or cur or "the newest kit"
                self.notify(PROJECT_NAME, f"You are up to date: {have} ({ch} channel).")
        threading.Thread(target=_run, name="kafkatray-update-manual", daemon=True).start()

    def doctor(self, *_):
        self.open_console("Kafka Doctor.cmd")

    def start_server(self, *_):
        running = self.health is not None
        run_helper("Restart" if running else "Start", self.token_key, wait=False)
        if not self.quiet_mode:
            self.notify("Kafka voice", ("Restarting" if running else "Starting") + " the server: Kafka's model takes under a minute to load.")
        self.check_now.set()

    def toggle_quiet(self, *_):
        self.quiet_mode = not self.quiet_mode
        log.info("quiet_mode set to %s", self.quiet_mode)
        if self.icon is not None:
            self.icon.update_menu()

    def open_logs(self, *_):
        self.logs.mkdir(parents=True, exist_ok=True)
        os.startfile(str(self.logs))  # noqa: S606 - Explorer

    def show_status(self, *_):
        with self.lock:
            text = "\n".join([self.lines["server"], self.lines["last"], self.lines["wow"]]
                             + [line for line in self.lines["checks"] if not line.startswith("OK")])
        self.notify("Kafka voice", text[:250])

    def notify(self, title: str, message: str) -> None:
        """Windows takes at most 255 characters of text and 63 of title: longer, pystray raises."""
        if len(message) > 255:
            message = message[:252] + "..."
        if self.icon is not None:
            try:
                self.icon.notify(message, title[:63])
            except Exception:  # noqa: BLE001
                log.exception("notifying failed")

    def quit(self, *_):
        self.stop.set()
        if self.icon is not None:
            self.icon.stop()

    def menu(self):
        from pystray import Menu, MenuItem as Item

        def info(key):
            return Item(lambda _item: self.lines[key] or " ", None, enabled=False, visible=lambda _item: bool(self.lines[key]))

        def check(i):
            return Item(lambda _item: self.lines["checks"][i] if i < len(self.lines["checks"]) else "", None,
                        enabled=False, visible=lambda _item: i < len(self.lines["checks"]))

        return Menu(
            Item(lambda _item: f"{PROJECT_NAME} by {PROJECT_AUTHOR}  {format_kit_version(installed_kit_version(HERE))}".rstrip(),
                 None, enabled=False),
            Item("Open True Kafka Helper", self.open_tutorial_popup, default=True),
            Item(lambda _item: (f"Download update ({format_kit_version(self.update_tag) or self.update_tag})"
                                if self.update_tag else "Download update"),
                 self.download_update, visible=lambda _item: bool(self.update_tag)),
            Item("Show status notice", self.show_status),
            info("server"), info("last"), info("wow"), info("test"),
            Menu.SEPARATOR,
            *[check(i) for i in range(8)],
            Menu.SEPARATOR,
            Item("Test voice", self.test_voice),
            Item("Open Setup Guide", self.open_full_guide),
            Item(lambda _item: "Restart server" if self.health is not None else "Start server", self.start_server),
            Item("Quiet mode (no popups)", self.toggle_quiet, checked=lambda _item: self.quiet_mode),
            Item("Run Kafka Doctor", self.doctor),
            Item("Open logs folder", self.open_logs),
            Item("Check for updates", self.check_updates_now),
            Item(lambda _item: f"Update channel: {self.update_channel.title()} (switch)", self.toggle_update_channel),
            Item("GitHub (T-J-X/True-Kafka-TTS)", self.open_github),
            Menu.SEPARATOR,
            Item("Quit", self.quit),
        )

    def run(self) -> int:
        import pystray

        enable_windows_menu_theme()
        self.refresh(with_checks=False)
        self.icon = pystray.Icon("KafkaTTS", make_image(self.colour), self.tip, menu=self.menu())

        def setup(icon):
            icon.visible = True
            self.icon_shown = True
            log.info("tray icon shown (port %d, voice %s)", self.port, self.token_key)
            threading.Thread(target=self.loop, name="kafkatray-poll", daemon=True).start()
            if self.args.selftest:
                threading.Thread(target=self.selftest_end, daemon=True).start()

        self.icon.run(setup=setup)
        self.stop.set()
        return 0

    def selftest_end(self) -> None:
        time.sleep(self.args.selftest)
        self.write_status()
        self.quit()

    def write_status(self) -> None:
        if self.args.status_out:
            Path(self.args.status_out).write_text(json.dumps(self.status(), indent=1, default=str), encoding="utf-8")


def show_tutorial_window(port: int) -> int:
    """Koaxia TTS by TJX - launches the native WPF desktop helper on Windows (Tk fallback)."""
    wpf = HERE / "helper-ui.ps1"
    if sys.platform == "win32" and wpf.is_file():
        try:
            subprocess.Popen(
                [powershell(), "-STA", "-WindowStyle", "Hidden", "-NoProfile", "-ExecutionPolicy", "Bypass",
                 "-File", str(wpf), "-Port", str(port)],
                cwd=str(HERE), creationflags=CREATE_NO_WINDOW,
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            return 0
        except Exception:  # noqa: BLE001
            log.exception("launching helper-ui.ps1 failed; falling back to Tk")
    guide = HERE / "tutorial.html"
    token_key, _ = read_settings()
    player_name = read_player_name()

    def open_html() -> None:
        if guide.is_file():
            if sys.platform == "win32":
                os.startfile(str(guide))  # noqa: S606 - local HTML guide
            else:
                import webbrowser
                webbrowser.open(guide.as_uri())

    def open_github() -> None:
        import webbrowser
        webbrowser.open(PROJECT_GITHUB)

    try:
        import tkinter as tk
    except Exception:  # noqa: BLE001 - stripped Python without Tk: fall back to the browser guide
        open_html()
        return 0

    # Palette: Deep Storm Slate, Electric Magenta, Neon Cyan Glow, Industrial Rust, HUD White
    SLATE = "#1E2638"
    SLATE_DEEP = "#141A28"
    SLATE_CARD = "#253047"
    BORDER = "#33415E"
    MAGENTA = "#C82E86"
    MAGENTA_HI = "#E246A0"
    CYAN = "#3EE6FF"
    RUST = "#9B5334"
    RUST_HI = "#B86440"
    WHITE = "#F2F5F9"
    MUTED = "#9BA8C2"
    GREEN_HEX = "#32E67C"
    AMBER_HEX = "#F5B726"
    RED_HEX = "#FF4265"

    root = tk.Tk()
    root.title(f"{PROJECT_NAME} by {PROJECT_AUTHOR} // Helper")
    root.configure(bg=SLATE_DEEP)
    root.resizable(False, False)
    w, h = 720, 650
    x = max(0, (root.winfo_screenwidth() - w) // 2)
    y = max(0, (root.winfo_screenheight() - h) // 2)
    root.geometry(f"{w}x{h}+{x}+{y}")

    # Load Pillow images for animated TJX glitch logo + Kafka avatar badge
    logo_photos: list = []
    avatar_photos: dict[str, object] = {}
    try:
        from PIL import ImageTk

        logo_path = ASSETS / "tjx_logo.png"
        if logo_path.is_file():
            logo_photos = [ImageTk.PhotoImage(f) for f in make_glitch_logo_frames(logo_path, width=148)]
        av_path = ASSETS / "kafka_avatar.png"
        if av_path.is_file():
            for key in (GREEN, AMBER, RED, GREY):
                avatar_photos[key] = ImageTk.PhotoImage(make_avatar_badge(av_path, size=92, colour=key))
    except Exception:  # noqa: BLE001
        log.debug("Pillow ImageTk not available for helper graphics", exc_info=True)

    # Top VHS OSD Strip
    tk.Frame(root, bg=MAGENTA, height=3).pack(fill="x")
    osd = tk.Frame(root, bg="#0F1420", padx=18, pady=6)
    osd.pack(fill="x")
    rec_lbl = tk.Label(osd, text="VOICE STUDIO  ·  SPOKEN PLAYERS SAPI-5", fg=CYAN, bg="#0F1420",
                       font=("JetBrains Mono", 8, "bold"))
    rec_lbl.pack(side="left")
    gh_lbl = tk.Label(osd, text="github.com/T-J-X/True-Kafka-TTS", fg="#F4B99D", bg="#0F1420",
                      font=("JetBrains Mono", 8, "underline"), cursor="hand2")
    gh_lbl.pack(side="right")
    gh_lbl.bind("<Button-1>", lambda _e: open_github())

    # Hero Header with live animated TJX glitch logo + Exo 2 heading
    hdr = tk.Frame(root, bg=SLATE, padx=20, pady=14, highlightbackground=BORDER, highlightthickness=1)
    hdr.pack(fill="x", padx=14, pady=(10, 0))
    hdr_left = tk.Frame(hdr, bg=SLATE)
    hdr_left.pack(side="left", fill="both", expand=True)

    title_lbl = tk.Label(hdr_left, text="KOAXIA TTS", fg=WHITE, bg=SLATE,
                         font=("Exo 2", 18, "bold"), anchor="w")
    title_lbl.pack(fill="x")
    tk.Label(hdr_left, text="BY TJX  //  RUST SAPI-5 BRIDGE  +  QWEN3-TTS 1.7B GPU  +  PIPER CPU",
             fg=CYAN, bg=SLATE, font=("JetBrains Mono", 8), anchor="w").pack(fill="x", pady=(2, 0))

    logo_lbl = None
    if logo_photos:
        logo_lbl = tk.Label(hdr, image=logo_photos[0], bg=SLATE, bd=0)
        logo_lbl.pack(side="right", padx=(10, 0))

    # Live VHS clock + periodic glitch bursts on TJX's logo and title
    started_mono = time.monotonic()
    glitch_step = [0]

    def tick_clock() -> None:
        return

    def tick_glitch() -> None:
        step = glitch_step[0]
        glitch_step[0] = (step + 1) % 3
        if step == 0:
            if logo_lbl and len(logo_photos) >= 3:
                logo_lbl.config(image=logo_photos[1])
            title_lbl.config(text="T#U3 K@FK^ TTS", fg=CYAN)
            root.after(80, tick_glitch)
        elif step == 1:
            if logo_lbl and len(logo_photos) >= 3:
                logo_lbl.config(image=logo_photos[2])
            title_lbl.config(text="TR_E KAFK# T7S", fg=MAGENTA_HI)
            root.after(80, tick_glitch)
        else:
            if logo_lbl and logo_photos:
                logo_lbl.config(image=logo_photos[0])
            title_lbl.config(text="KOAXIA TTS", fg=WHITE)
            root.after(3800, tick_glitch)

    tick_clock()
    root.after(1800, tick_glitch)

    # Live Telemetry HUD Card (Avatar + Status + Greeting + Progress Bar)
    hud = tk.Frame(root, bg=SLATE_CARD, padx=16, pady=12, highlightbackground=CYAN, highlightthickness=1)
    hud.pack(fill="x", padx=14, pady=(10, 8))

    av_lbl = None
    if avatar_photos:
        av_lbl = tk.Label(hud, image=avatar_photos[GREY], bg=SLATE_CARD, bd=0)
        av_lbl.pack(side="left", padx=(0, 14))

    hud_info = tk.Frame(hud, bg=SLATE_CARD)
    hud_info.pack(side="left", fill="both", expand=True)

    hud_top = tk.Frame(hud_info, bg=SLATE_CARD)
    hud_top.pack(fill="x")
    status_title = tk.Label(hud_top, text="●  SCANNING LOCAL SERVER...", fg=CYAN, bg=SLATE_CARD,
                            font=("Exo 2", 11, "bold"), anchor="w")
    status_title.pack(side="left", fill="x", expand=True)
    status_pill = tk.Label(hud_top, text="PROBING", fg=WHITE, bg=RUST,
                           font=("JetBrains Mono", 8, "bold"), padx=9, pady=2)
    status_pill.pack(side="right")

    status_quote = tk.Label(hud_info, text="", fg=WHITE, bg=SLATE_CARD,
                            font=("JetBrains Mono", 8), anchor="w", justify="left", wraplength=565)
    status_quote.pack(fill="x", pady=(6, 4))

    eta_canvas = tk.Canvas(hud_info, height=7, bg=SLATE_DEEP, highlightthickness=0)
    eta_bar = eta_canvas.create_rectangle(0, 0, 0, 7, fill=MAGENTA, width=0)
    eta_shown = [False]

    metrics_lbl = tk.Label(hud_info, text="VOICE: --   |   SPEED: --   |   QWEN: 0   |   PIPER: 0",
                           fg=MUTED, bg=SLATE_CARD, font=("JetBrains Mono", 8), anchor="w")
    metrics_lbl.pack(fill="x", pady=(3, 0))

    # Interactive Tab Bar
    tab_bar = tk.Frame(root, bg=SLATE_DEEP, padx=14)
    tab_bar.pack(fill="x", pady=(2, 0))
    content = tk.Frame(root, bg=SLATE, padx=18, pady=14, highlightbackground=BORDER, highlightthickness=1)
    content.pack(fill="both", expand=True, padx=14, pady=(6, 0))

    tab_buttons: dict[str, tk.Button] = {}
    tab_frames: dict[str, tk.Frame] = {}

    def copy_to_clip(text: str, btn: tk.Button, label: str) -> None:
        root.clipboard_clear()
        root.clipboard_append(text)
        btn.config(text="COPIED!")
        root.after(1400, lambda: btn.config(text=label))

    # -- Tab 1: WoW + Spoken Players --
    t_wow = tk.Frame(content, bg=SLATE)
    tab_frames["wow"] = t_wow
    tk.Label(t_wow, text="USING KOAXIA TTS WITH SPOKEN PLAYERS - CHAT TTS",
             fg=CYAN, bg=SLATE, font=("Exo 2", 11, "bold"), anchor="w").pack(fill="x", pady=(0, 8))
    wow_text = (
        "01. Install 'Spoken Players - Chat TTS' from CurseForge (and optional Voicepack).\n"
        "    If you update the Voicepack later, re-run Install Kafka afterwards.\n\n"
        "02. Close and restart World of Warcraft completely after installing.\n"
        "    (WoW scans 64-bit Windows SAPI voices only at game startup.)\n\n"
        "03. In WoW chat, type  /sp  and pick  Spoken Players Kafka  for a player,\n"
        "    channel, or yourself (also under Options > Accessibility > Text to Speech).\n\n"
        "04. At PC logon, Kafka's avatar tray loads automatically:\n"
        "    RED ring = not working / offline  |  AMBER ring = Piper CPU fallback\n"
        "    GREEN-BLUE-PURPLE ring = full Qwen3-TTS 1.7B warm on GPU."
    )
    tk.Label(t_wow, text=wow_text, fg=WHITE, bg=SLATE, font=("JetBrains Mono", 8),
             anchor="w", justify="left", wraplength=645).pack(fill="x")
    wow_row = tk.Frame(t_wow, bg=SLATE)
    wow_row.pack(fill="x", pady=(12, 0))
    btn_sp = tk.Button(wow_row, text="COPY /sp", bg=MAGENTA, fg=WHITE, activebackground=MAGENTA_HI,
                       activeforeground=WHITE, relief="flat", padx=12, pady=6,
                       font=("JetBrains Mono", 8, "bold"), cursor="hand2")
    btn_sp.config(command=lambda: copy_to_clip("/sp", btn_sp, "COPY /sp"))
    btn_sp.pack(side="left")
    btn_one = tk.Button(wow_row, text="COPY 1-LINE POWERSHELL INSTALLER", bg=SLATE_CARD, fg=CYAN,
                        activebackground="#2E3C59", activeforeground=CYAN, relief="flat", padx=12, pady=6,
                        font=("JetBrains Mono", 8, "bold"), cursor="hand2")
    one_line = "irm https://raw.githubusercontent.com/T-J-X/True-Kafka-TTS/main/get-kafka.ps1 | iex"
    btn_one.config(command=lambda: copy_to_clip(one_line, btn_one, "COPY 1-LINE POWERSHELL INSTALLER"))
    btn_one.pack(side="left", padx=(10, 0))

    # -- Tab 2: Rust SAPI Bridge & Fallbacks --
    t_bridge = tk.Frame(content, bg=SLATE)
    tab_frames["bridge"] = t_bridge
    tk.Label(t_bridge, text="RUST SAPI-5 BRIDGE, 3-TIER FALLBACK & SIGNED CERTIFICATES",
             fg=CYAN, bg=SLATE, font=("Exo 2", 11, "bold"), anchor="w").pack(fill="x", pady=(0, 8))
    pipe = (
        "WoW + Spoken Players  -->  kafka_sapi.dll (Rust COM Bridge, Signed)\n"
        "                              |--> HTTP 127.0.0.1:41729 Supervisor\n"
        "                              |     |-- [GREEN] Qwen3-TTS 1.7B GPU (~150 ms)\n"
        "                              |     +-- [AMBER] Kafka Piper ONNX CPU (~75 ms)\n"
        "                              +--> [RED] Windows / Voicepack backup (auto-wakes)"
    )
    tk.Label(t_bridge, text=pipe, fg=CYAN, bg=SLATE_DEEP, font=("JetBrains Mono", 8),
             anchor="w", justify="left", padx=12, pady=10).pack(fill="x", pady=(0, 10))
    bridge_notes = (
        "• Spoken Players native tags: strips {sp:N}, caches spmap: group maps silently,\n"
        "  routes spwho: hidden boss lines to muted/other voices, silent vol-0 warm-ups.\n\n"
        "• Signed Certificates: WoW silently mutes unsigned SAPI DLLs. The installer creates\n"
        "  a PC-local RSA-3072 SHA-256 cert, trusts it in Root + TrustedPublisher, signs\n"
        "  kafka_sapi.dll + all PowerShell scripts, and deletes the private key immediately."
    )
    tk.Label(t_bridge, text=bridge_notes, fg=WHITE, bg=SLATE, font=("JetBrains Mono", 8),
             anchor="w", justify="left", wraplength=645).pack(fill="x")

    # -- Tab 3: Tools, Lexicon & Diagnostics --
    t_tools = tk.Frame(content, bg=SLATE)
    tab_frames["tools"] = t_tools
    tk.Label(t_tools, text="PRONUNCIATION LEXICON, LOGS & KAFKA DOCTOR",
             fg=CYAN, bg=SLATE, font=("Exo 2", 11, "bold"), anchor="w").pack(fill="x", pady=(0, 8))
    tools_text = (
        "• Fix any name pronunciation live (no restart): edit server\\lexicon.txt\n"
        "  Example:  <YourName> = <how it sounds>   |   brb = be right back   |   ilvl = item level\n\n"
        "• Kafka Doctor checks SAPI registration, Authenticode trust, Wine key removal,\n"
        "  NVIDIA GPU/PyTorch, and saves KafkaDoctor.txt on your Desktop.\n\n"
        "• Logs live in %LOCALAPPDATA%\\KafkaTTS (server.log, qwen.log, bridge.log, tray.log)."
    )
    tk.Label(t_tools, text=tools_text, fg=WHITE, bg=SLATE, font=("JetBrains Mono", 8),
             anchor="w", justify="left", wraplength=645).pack(fill="x")

    tool_btns = tk.Frame(t_tools, bg=SLATE)
    tool_btns.pack(fill="x", pady=(14, 0))

    def open_lexicon() -> None:
        lex = HERE / "server" / "lexicon.txt"
        if not lex.is_file():
            lex = HERE.parent / "server" / "lexicon.txt"
        if lex.is_file() and sys.platform == "win32":
            os.startfile(str(lex))  # noqa: S606

    def open_logs() -> None:
        d = log_dir()
        d.mkdir(parents=True, exist_ok=True)
        if sys.platform == "win32":
            os.startfile(str(d))  # noqa: S606

    def run_doctor() -> None:
        subprocess.Popen(["cmd.exe", "/d", "/c", str(HERE / "Kafka Doctor.cmd")],
                         cwd=str(HERE), creationflags=CREATE_NEW_CONSOLE if sys.platform == "win32" else 0)

    for label, fn in (("OPEN LEXICON.TXT", open_lexicon), ("OPEN LOGS FOLDER", open_logs), ("RUN KAFKA DOCTOR", run_doctor)):
        tk.Button(tool_btns, text=label, command=fn, bg=SLATE_CARD, fg=CYAN, activebackground="#2E3C59",
                  activeforeground=WHITE, relief="flat", padx=12, pady=6,
                  font=("JetBrains Mono", 8, "bold"), cursor="hand2").pack(side="left", padx=(0, 10))

    def show_tab(key: str) -> None:
        for k, frame in tab_frames.items():
            frame.pack_forget()
            tab_buttons[k].config(bg=SLATE, fg=MUTED)
        tab_frames[key].pack(fill="both", expand=True)
        tab_buttons[key].config(bg=MAGENTA, fg=WHITE)

    for key, title in (("wow", "01 // WoW Setup"), ("bridge", "02 // Rust Bridge"), ("tools", "03 // Lexicon & Tools")):
        b = tk.Button(tab_bar, text=title, command=lambda k=key: show_tab(k),
                      bg=SLATE, fg=MUTED, activebackground=MAGENTA, activeforeground=WHITE,
                      relief="flat", padx=14, pady=6, font=("JetBrains Mono", 8, "bold"), cursor="hand2")
        b.pack(side="left", padx=(0, 6))
        tab_buttons[key] = b
    show_tab("wow")

    def refresh_status() -> None:
        health = get_health(port)
        colour, line = server_status(health)
        hex_col = {GREEN: GREEN_HEX, AMBER: AMBER_HEX, RED: RED_HEX, GREY: CYAN}[colour]
        pill_txt = {GREEN: "ONLINE // GPU", AMBER: "WARMING // PIPER", RED: "OFFLINE", GREY: "CHECKING"}[colour]
        status_title.config(text=f"●  {line}", fg=hex_col)
        status_pill.config(text=pill_txt, bg=hex_col, fg=SLATE_DEEP if colour != RED else WHITE)
        status_quote.config(text=f'"{louie_status_message(health, player_name)}"')
        if av_lbl and colour in avatar_photos:
            av_lbl.config(image=avatar_photos[colour])
        if health and health.get("state") == "loading" and health.get("last_load_s") and health.get("loading_s") is not None:
            pct = max(0.05, min(0.98, float(health["loading_s"]) / max(1.0, float(health["last_load_s"]))))
            if not eta_shown[0]:
                eta_canvas.pack(fill="x", pady=(4, 2))
                eta_shown[0] = True
            eta_canvas.coords(eta_bar, 0, 0, int(565 * pct), 7)
        elif eta_shown[0]:
            eta_canvas.pack_forget()
            eta_shown[0] = False
        if health:
            counts = health.get("lines_by_voice") or {}
            q_cnt = counts.get("qwen", health.get("lines", 0))
            p_cnt = counts.get("piper", 0)
            spd = f"{float(health.get('speed') or 0):.1f}x RT" if health.get("speed") else "--"
            voice = str(health.get("voice") or ("qwen" if health.get("state") == "ready" else "none")).upper()
            metrics_lbl.config(text=f"VOICE: {voice}   |   SPEED: {spd}   |   QWEN: {q_cnt}   |   PIPER: {p_cnt}")
        else:
            metrics_lbl.config(text=f"VOICE: BACKUP   |   SPEED: --   |   SERVER: NOT RUNNING ON 127.0.0.1:{port}")
        root.after(2500, refresh_status)

    # Bottom Action Dock
    dock = tk.Frame(root, bg=SLATE_DEEP, padx=14, pady=12)
    dock.pack(fill="x")

    def run_test() -> None:
        subprocess.Popen(["cmd.exe", "/d", "/c", str(HERE / "Test Kafka Voice.cmd")],
                         cwd=str(HERE), creationflags=CREATE_NEW_CONSOLE if sys.platform == "win32" else 0)

    def restart_srv() -> None:
        action = "Restart" if get_health(port) is not None else "Start"
        run_helper(action, token_key, wait=False)
        status_title.config(text=f"●  {action}ing Koaxia TTS server...", fg=AMBER_HEX)

    tk.Button(dock, text="TEST VOICE NOW", command=run_test, bg=MAGENTA, fg=WHITE,
              activebackground=MAGENTA_HI, activeforeground=WHITE, relief="flat", padx=14, pady=8,
              font=("JetBrains Mono", 8, "bold"), cursor="hand2").pack(side="left")
    tk.Button(dock, text="OPEN SETUP GUIDE", command=open_html, bg=SLATE_CARD, fg=CYAN,
              activebackground="#2E3C59", activeforeground=WHITE, relief="flat", padx=14, pady=8,
              font=("JetBrains Mono", 8, "bold"), cursor="hand2").pack(side="left", padx=(8, 0))
    tk.Button(dock, text="START / RESTART SERVER", command=restart_srv, bg=RUST, fg=WHITE,
              activebackground=RUST_HI, activeforeground=WHITE, relief="flat", padx=13, pady=8,
              font=("JetBrains Mono", 8, "bold"), cursor="hand2").pack(side="left", padx=(8, 0))
    tk.Button(dock, text="CLOSE", command=root.destroy, bg=SLATE, fg=MUTED,
              activebackground=SLATE_CARD, activeforeground=WHITE, relief="flat", padx=14, pady=8,
              font=("JetBrains Mono", 8, "bold"), cursor="hand2").pack(side="right")

    refresh_status()
    root.mainloop()
    return 0


def setup_logging(folder: Path) -> None:
    try:
        folder.mkdir(parents=True, exist_ok=True)
        handler: logging.Handler = logging.handlers.RotatingFileHandler(folder / "tray.log", maxBytes=200_000,
                                                                        backupCount=1, encoding="utf-8")
    except OSError:
        handler = logging.NullHandler()
    logging.basicConfig(level=logging.INFO, handlers=[handler], format="%(asctime)s %(levelname)s %(message)s")


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--port", type=int, default=0, help="the server's port (default: from the voice's registry token)")
    p.add_argument("--token-key", default="", help="the voice's token key (default: from the install)")
    p.add_argument("--log-dir", default="", help="where bridge.log and the other logs are")
    p.add_argument("--poll", type=float, default=2.0, help="seconds between looks at the server and the logs")
    p.add_argument("--checks-every", type=float, default=300.0, help="seconds between voice checks")
    p.add_argument("--selftest", type=float, default=0.0, help="quit after this many seconds (tests)")
    p.add_argument("--status-out", default="", help="write what the icon showed here as JSON (tests)")
    p.add_argument("--no-icon", action="store_true", help="no icon: look once, write --status-out, quit (tests)")
    p.add_argument("--tutorial", action="store_true", help="open the quick tutorial & how-it-works window")
    args = p.parse_args(argv)
    if args.tutorial:
        _, default_port = read_settings()
        return show_tutorial_window(args.port or default_port)
    tray = Tray(args)
    setup_logging(tray.logs)
    if args.no_icon:
        tray.refresh(with_checks=True)
        tray.write_status()
        return 0
    if app_running():
        log.info("Koaxia TTS is running with its own tray icon: this one is not needed")
        return 0
    if not one_instance():
        log.info("the tray icon is already running")
        return 0
    try:
        return tray.run()
    except Exception:  # noqa: BLE001 - pythonw has no console: the log is the only trace
        log.exception("the tray icon stopped")
        tray.write_status()
        return 1


if __name__ == "__main__":
    sys.exit(main())
