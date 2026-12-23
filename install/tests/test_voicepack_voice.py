"""An install takes the name of the voicepack's own Kafka voice, keeps that voice, and uninstall puts it back (READ ME
FIRST promises both). Kits 0.12.3 to 0.13.4 emptied HKLM\\SOFTWARE\\KafkaTTS on every install, the kept voice with it.

These read the scripts as text; install/tests/reinstall_checks.ps1 runs the installer's own lines on Windows: three
installs, an update of the voicepack between them, and uninstall.
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def text(rel):
    return (ROOT / rel).read_bytes().decode("ascii").replace("\r\n", "\n")


def function(src, name):
    m = re.search(rf"^function {re.escape(name)}\b.*?^}}$", src, re.S | re.M)
    assert m, f"function {name} not found"
    return "\n".join(line.split(" #", 1)[0] for line in m.group(0).splitlines() if not line.lstrip().startswith("#"))


COMMON = text("install/common.ps1")
INSTALL = text("install/install.ps1")
UNINSTALL = text("install/uninstall.ps1")
STEP5 = INSTALL[INSTALL.index("# ---- 5. The COM class"):INSTALL.index("# ---- 6.")]


def empties_a_key(line):
    """New-Item -Force on a registry key that exists removes everything in it."""
    code = line.split(" #", 1)[0]
    makes = re.search(r"New-Item\b[^|;]*-Force", code)
    key = re.search(r"HK(LM|CU):|\$\w*(Key|Root|Tokens|token)\b|New-Item (-Path )?\$Path\b", code)
    guarded = "if (-not (Test-Path" in code or "-ItemType" in code  # -ItemType: a folder or a link, not a key
    return bool(makes and key and not guarded and not line.lstrip().startswith("#"))


def test_no_script_empties_a_registry_key():
    assert empties_a_key("New-Item -Path $SettingsKey -Force -ErrorAction SilentlyContinue | Out-Null")  # kits 0.12.3 to 0.13.4
    assert not empties_a_key("    if (-not (Test-Path $Path)) { New-Item -Path $Path -Force | Out-Null }")
    scripts = sorted((ROOT / "install").glob("*.ps1")) + [ROOT / "get-kafka.ps1"]
    found = [f"{p.name}: {line.strip()}" for p in scripts for line in text(p.relative_to(ROOT)).splitlines() if empties_a_key(line)]
    assert len(scripts) > 5 and not found, found


def test_the_other_voice_is_kept_before_this_one_takes_its_place():
    assert STEP5.index("Remove-KitVoiceRegistration") < STEP5.index("Save-OtherVoice $tokenKey") < STEP5.index(
        "Set-ItemProperty $token -Name 'CLSID' -Value $Clsid") < STEP5.index("Find-FallbackToken -BackupToken $backupToken")
    save = function(COMMON, "Save-OtherVoice")
    # the newest one, never the kit's own, and whole: reg copy only adds to a key that is there
    assert "-not $owner -or $owner -eq $Clsid" in save
    assert save.index("Remove-Item -LiteralPath $backup") < save.index("Copy-RegistryKey -From $token -To $backup")


def test_a_kept_voice_is_used_only_while_its_engine_is_there():
    engine = function(COMMON, "Test-VoiceEngine")
    assert "InprocServer32" in engine and "Test-Path -LiteralPath $file" in engine
    for name in ("Find-FallbackToken", "Remove-KitVoiceRegistration", "Get-LostVoiceNote"):
        assert "Test-VoiceEngine" in function(COMMON, name), name
    assert "elseif (Test-VoiceEngine $backup)" in UNINSTALL


def test_uninstall_leaves_a_voice_the_voicepack_has_put_back_itself():
    code = UNINSTALL[UNINSTALL.index("Write-Step 'Removing the voice'"):]
    assert code.index("if ($owner -and -not $ours)") < code.index("Copy-RegistryKey -From $backup -To $token")
    # and reads the kept voice before the settings key it is under goes
    assert code.index("Copy-RegistryKey -From $backup -To $token") < code.index("Remove-Item -LiteralPath $SettingsKey -Recurse")


def test_uninstall_never_deletes_through_a_link_in_the_install_folder():
    assert "Remove-KitTree $installDir" in UNINSTALL and not re.search(r"Remove-Item[^\n]*\$installDir\b[^\n]*-Recurse", UNINSTALL)
