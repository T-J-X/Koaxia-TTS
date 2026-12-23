"""An install or update keeps the voice engines the player added by hand in server\\engines (owner, 2026-12-22;
docs/ADD_AN_ENGINE.md), also when an earlier install folder moves. Kits 0.13.0 to 0.13.4 deleted them.

These read the scripts as text; install/tests/reinstall_checks.ps1 and migration_checks.ps1 run the same functions on
Windows over simulated installs.
"""

import importlib.util
import re
import shutil
import sys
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
INSTALLER_UI = text("install/installer-ui.ps1")


def test_the_clean_reinstall_keeps_server_engines_and_says_so():
    code = function(COMMON, "Remove-KitCode")
    assert "if ($child.Name -in 'lexicon.txt', 'lexicon.default.txt', 'engines') { continue }" in code
    assert code.index("'engines') { continue }") < code.index("Remove-KitTree $child.FullName")
    assert "keeping the voice engines added by hand" in code


def test_nothing_in_the_install_walks_through_the_players_engines():
    """A recursive command over server\\ (the cache cleanup was one) would go through every engine, and in Windows
    PowerShell 5.1 through any link in one."""
    code = [line.strip() for line in INSTALL.splitlines() if not line.lstrip().startswith("#")]
    caches = [line for line in code if "__pycache__" in line]
    assert len(caches) == 1 and caches[0].startswith("Get-ChildItem (Join-Path $InstallDir 'server\\kafkatts') -Recurse")
    whole = re.compile(r"(Get-ChildItem|Remove-Item)\b[^|]*\$InstallDir 'server'\)[^|]*-Recurse")
    assert whole.search("Get-ChildItem (Join-Path $InstallDir 'server') -Recurse -Directory")  # the line this replaced
    assert not [line for line in code if whole.search(line)]


def test_no_kit_installs_an_engine_of_its_own():
    """Every folder in server\\engines is the player's because no installer puts one there. Installing one needs a way
    to tell the kit's from the player's first (a copy of the example they changed has its name)."""
    copies = [line for line in INSTALL.splitlines() if "Copy-Item" in line and not line.lstrip().startswith("#")]
    assert copies and not [line for line in copies if "engines" in line.lower() or re.search(r"\$Kit 'server'\)", line)]


def test_an_engine_that_is_turned_off_is_one_the_server_skips(tmp_path, monkeypatch):
    """The name Disable-AddedEngine gives engine.json is one neither TTS server reads."""
    code = function(COMMON, "Disable-AddedEngine")
    assert "Join-Path $Folder 'engine.json'" in code and '$to = "$manifest.off"' in code
    assert "Remove-" not in code and "WriteAll" not in code and "Set-Content" not in code  # nothing removed or rewritten
    spec = importlib.util.spec_from_file_location("engines_for_this_test", ROOT / "server/kafkatts/engines.py")
    engines = importlib.util.module_from_spec(spec)
    monkeypatch.setitem(sys.modules, spec.name, engines)  # its dataclass looks itself up there
    spec.loader.exec_module(engines)
    folder = tmp_path / "mine"
    shutil.copytree(ROOT / "server/engines/tone", folder, ignore=shutil.ignore_patterns("__pycache__"))
    assert [e.id for e in engines.all_engines(tmp_path, env={})] == ["tone"]
    (folder / "engine.json").rename(folder / "engine.json.off")
    assert engines.all_engines(tmp_path, env={}) == []
    rust = (ROOT / "app/core/src/server/engines.rs").read_text(encoding="utf-8")
    assert 'folder.join("engine.json")' in rust and "if !manifest.is_file()" in rust


def test_engines_from_a_folder_users_could_change_are_turned_off_not_removed():
    protect = function(COMMON, "Protect-InstallFolder")
    off = "@(Disable-AddedEngines $full)"
    # before the folder is locked (one that cannot be turned off stops the install, and the next run starts over), and
    # again after (one put there meanwhile); a folder that was admin-only already is left as it is
    first, second = [m.start() for m in re.finditer(re.escape(off), protect)]
    assert protect.index("{ return 'already' }") < first < protect.index("Set-Acl -LiteralPath $full") < second
    assert protect.rindex("/reset /T") < second < protect.index("return 'changed'")
    assert "throw" in function(COMMON, "Disable-AddedEngines")
    move = function(COMMON, "Move-AddedEngines")
    assert move.count("Disable-AddedEngine $") == 2
    assert move.index("Disable-AddedEngine $engine.FullName") < move.index("Move-KitItem $engine.FullName") < move.index("Disable-AddedEngine $target")
    note = function(COMMON, "Write-EnginesOffNote")
    assert "rename engine.json.off" in note and "restart the TTS server" in note


def test_engines_move_one_by_one_and_one_that_cannot_move_keeps_the_old_folder():
    code = function(COMMON, "Move-AddedEngines")
    assert "Remove-" not in code
    # never through a link, on either side
    assert "-not (Test-NoReparsePoint $old) -or -not (Test-NoReparsePoint $new)" in code
    # one of the same name in the new folder is not replaced; a link moves only with a rename from a trusted folder
    assert "if (Test-Path -LiteralPath $target)" in code
    assert "-not ($Trusted -and $rename) -and (Test-KitItemLinked $engine.FullName)" in code
    assert "-ErrorAction Stop" in code  # a folder that cannot be listed is not an empty one
    move = function(COMMON, "Move-EarlierKitFolder")
    assert "$notMoved += $engines.NotMoved" in move
    assert move.index("$notMoved += $engines.NotMoved") < move.index("if ($notMoved.Count)") < move.index("Remove-KitTree $src")


def test_the_end_of_the_install_names_the_engines():
    assert "$enginesNote = Get-AddedEnginesNote $InstallDir" in INSTALL
    assert 'if ($enginesNote) { "Engines    : $enginesNote" }' in INSTALL
    # how to turn one on is in the note itself: a later install names it again, without the warning of the first
    assert "rename engine.json.off in it to engine.json" in function(COMMON, "Get-AddedEnginesNote")
    done = INSTALLER_UI[INSTALLER_UI.index("function Show-InstallDone"):INSTALLER_UI.index("function Show-InstallFailed")]
    assert "Get-AddedEnginesNote $script:finalDir" in done and "Your voice engines: $enginesNote." in done
