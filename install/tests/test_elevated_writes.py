"""The elevated installer writes outside the install folder only where it made sure no link can redirect it.

Any user may make a folder in C:\\ProgramData before the install runs, as a junction (with an object-manager link
under it) that turns `reg.exe export ... /y` into an administrator's write to any file on the PC. So the Wine key's
backup is written only in a folder Get-AdminDataFolder vouches for (installer_checks.ps1 runs it on Windows).
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INSTALL = (ROOT / "install" / "install.ps1").read_text(encoding="ascii")
COMMON = (ROOT / "install" / "common.ps1").read_text(encoding="ascii")


def test_the_wine_key_backup_is_written_only_in_a_vouched_folder():
    start = INSTALL.index("$wineBackup = Join-Path $env:ProgramData")
    export = INSTALL.index("& reg.exe export", start)
    before = INSTALL[start:export]
    assert "if (Get-AdminDataFolder (Split-Path $wineBackup))" in before
    assert "Test-SafeUserPath $wineBackup" in before
    assert "New-Item -ItemType Directory -Force -Path (Split-Path $wineBackup)" not in INSTALL


def test_the_folder_check_refuses_links_and_other_owners():
    body = COMMON[COMMON.index("function Get-AdminDataFolder"):COMMON.index("function Protect-InstallFolder")]
    for needed in ("Test-NoReparsePoint", "Test-AdminOwned", "Test-AdminOnlyAcl", "New-AdminOnlyAcl"):
        assert needed in body, needed
    assert re.search(r"CreateDirectory\(\$full, \(New-AdminOnlyAcl\)\)", body)
