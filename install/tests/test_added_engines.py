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
    only = code.index("$children = @(Get-ChildItem -LiteralPath $path -Force -ErrorAction SilentlyContinue | Where-Object { $KitServerKept -notcontains $_.Name })")
    assert only < code.index("foreach ($child in @($children | ") < code.index("Remove-KitTree $child.FullName")
    assert "keeping the voice engines added by hand" in code


def test_nothing_in_the_install_walks_through_the_players_engines():
    """A recursive command over server\\ (the cache cleanup was one) would go through every engine, and in Windows
    PowerShell 5.1 through any link in one."""
    code = [line.strip() for line in INSTALL.splitlines() if not line.lstrip().startswith("#")]
    caches = [line for line in code if "__pycache__" in line]
    assert len(caches) == 1 and caches[0].startswith("Get-ChildItem -LiteralPath (Join-Path $InstallDir 'server\\kafkatts') -Recurse")
    whole = re.compile(r"(Get-ChildItem|Remove-Item)\b[^|]*\$InstallDir 'server'\)[^|]*-Recurse")
    assert whole.search("Get-ChildItem (Join-Path $InstallDir 'server') -Recurse -Directory")  # the line this replaced
    assert not [line for line in code if whole.search(line)]


def test_no_kit_installs_an_engine_of_its_own():
    """Every folder in server\\engines is the player's because no installer puts one there. Installing one needs a way
    to tell the kit's from the player's first (a copy of the example they changed has its name)."""
    copies = [line for line in INSTALL.splitlines() if "Copy-Item" in line and not line.lstrip().startswith("#")]
    assert copies and not [line for line in copies if "engines" in line.lower() or re.search(r"\$Kit 'server'\)", line)]


def test_an_engine_that_is_turned_off_is_one_the_server_skips(tmp_path, monkeypatch):
    """The name Disable-AddedEngines gives engine.json is one neither TTS server reads."""
    code = function(COMMON, "Disable-AddedEngines")
    assert "\\engine.json\"" in code and '$to = "$manifest.off"' in code and "[IO.File]::Move($manifest, $to)" in code
    assert "Remove-" not in code and "WriteAll" not in code and "Set-Content" not in code  # nothing removed or rewritten
    assert "throw" in code  # one that cannot be turned off stops the install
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


def test_engines_in_a_folder_users_could_change_are_turned_off_once_it_is_locked():
    code = function(COMMON, "Protect-InstallFolder")
    off = code.index("@(Disable-AddedEngines $full)")
    # after every file in it belongs to administrators (its owner could turn one on again), and only once
    assert code.index("Set-Acl -LiteralPath $full") < code.index("/setowner") < code.index("/reset /T") < off < code.index("return 'changed'")
    assert code.count("Disable-AddedEngines") == 1
    # a run that stops after the lock is not taken for a finished one: HKLM says so from before the lock to the end
    assert "(Test-AdminOnlyAcl $full) -and -not (Test-LockUnfinished $full)) { return 'already' }" in code
    begun = code.index("Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $full)")
    done = code.rindex("Clear-LockUnfinished $full\n")
    assert done < code.index("return 'changed'") < done + 400
    assert begun < code.index("Set-Acl -LiteralPath $full") and off < done
    assert "return" not in code[begun:done]
    # nothing made while it was being locked counts as the kit's: another look for links, and no code from before
    late = code.index("$late = @(Get-LinksInside $full)")
    assert code.index("/reset /T") < late < code.index("if ($late.Count) { throw") < code.index("foreach ($item in $code)") < off
    assert "$KitServerKept -notcontains $_.Name" in code and "-ne 'kafka_sapi.dll'" in code
    assert "$KitServerKept = @('lexicon.txt', 'lexicon.default.txt', 'engines')" in COMMON
    for extension in (".dll", ".exe", ".py", ".ps1", ".cmd"):
        assert f"'{extension}'" in COMMON[COMMON.index("$CodeExtensions = @("):].split("\n")[0], extension
    # a value left for an earlier folder by the same name does not make a new one half locked
    made = code.index("return 'made'")
    assert code.index("Clear-LockUnfinished $full") < made < begun
    assert "Remove-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $Folder)" in function(COMMON, "Clear-LockUnfinished")
    # one mark per folder, and a move from a folder that was never finished trusts nothing in it either
    assert "\"Locking $($Folder.TrimEnd('\\'))\"" in COMMON
    assert "$wasOpen = -not (Test-OnlyAdminsChange $src)" in function(COMMON, "Move-EarlierKitFolder")
    assert "-and -not (Test-LockUnfinished $Full)" in function(COMMON, "Test-OnlyAdminsChange")


def test_engines_move_one_by_one_and_one_that_cannot_move_keeps_the_old_folder():
    code = function(COMMON, "Move-AddedEngines")
    assert "Remove-" not in code and "-ErrorAction Stop" in code  # a folder that cannot be listed is not an empty one
    # in a folder users can change (one that could not be locked) nothing is moved or renamed: said, and left to the player
    untrusted = code.index("if (-not $Trusted)")
    assert untrusted < code.index("return $result\n    }\n    $rename") < code.index("Move-KitItem")
    # never through a link, on either side; one of the same name in the new folder is not replaced
    assert "-not $direct -or -not (Test-NoReparsePoint $new)" in code and "$direct = Test-NoReparsePoint $old" in code
    assert code.index("if (Test-Path -LiteralPath $target)") < code.index("Move-KitItem")
    # to another drive: nothing with a link, and copied whole before the old one goes
    assert code.index("Test-KitItemLinked $engine.FullName") < code.index("Copy-EngineToDrive")
    copy = function(COMMON, "Copy-EngineToDrive")
    assert copy.index("Remove-KitTree $Part") < copy.index("New-Item")  # what a stopped run left is no part of this copy
    assert copy.index("Copy-FolderWhole $Item $copy") < copy.index("Move-ByName $copy $Target") < copy.index("Remove-KitTree $Item")
    move = function(COMMON, "Move-EarlierKitFolder")
    assert "$notMoved += $engines.NotMoved" in move
    assert move.index("$notMoved += $engines.NotMoved") < move.index("if ($notMoved.Count)") < move.index("Remove-MarkedFolder $src $KitMarks")
    # the new folder has its permissions before anything goes in, and the old one before anything comes out
    assert move.index("[void](Protect-InstallFolder $dst)") < move.index("foreach ($rel in $KitKeptItems + ")
    lock = move.index("[void](Protect-InstallFolder $src); $trusted = $true")
    assert lock < move.index("[IO.Directory]::Move($src, $dst)") < move.index("Move-KitItem")
    left = move[lock:move.index("return $false", lock)]
    assert "& $stays " in left and "$script:EnginesLeft += " in left  # one that cannot be locked stays whole, and is named


def test_a_copy_to_another_drive_counts_only_when_nothing_was_left_to_copy():
    """robocopy that is ended part way (Task Manager, the installer's window closed) gives 1, as a finished copy does. Taken
    for finished, half a model was put in place and the whole one deleted."""
    copy = function(COMMON, "Copy-FolderWhole")
    again = copy.index("for ($run = 1; $run -le 2; $run++) {")
    assert again < copy.index("$robocopy $From $To") < copy.index("if ($LASTEXITCODE -ne 0) { throw")
    assert "$LASTEXITCODE -lt 0 -or $LASTEXITCODE -ge 8" in copy  # one that crashed or was ended with Ctrl+C gives less than 0
    assert "/XJ" in copy and "/MOVE" not in copy and "Remove-" not in copy
    assert COMMON.count("robocopy.exe") == 1, "every copy to another drive goes through Copy-FolderWhole"


def test_what_an_earlier_update_left_behind_goes_only_when_nothing_is_lost_with_it():
    """An update that could not move an item (a file in use) leaves the old folder and tells the player. The next one
    deleted that folder, because the new one had an item of the same name by then."""
    move = function(COMMON, "Move-EarlierKitFolder")
    assert "$notMoved += @(Get-LostWith $one.FullName $oneTarget)" in move and move.count("$notMoved += @(Get-LostWith $item $target)") == 2
    assert move.count("$rel -in 'models', 'piper', 'refs', $SetAsideName") == 2 and "Test-LexiconLost $src $dst" in move
    assert move.rindex("$notMoved += ") < move.index("if ($notMoved.Count)") < move.index("Remove-MarkedFolder $src $KitMarks")
    # one that cannot be read counts, and so does a file with something else in it: a copy cut short has its full size already
    lost = function(COMMON, "Get-LostWith")
    assert "catch { $lost.Add($folder); continue }" in lost and "Test-SameFile $entry.FullName $here" in lost
    assert function(COMMON, "Test-SameFile").count("Get-Sum") == 2 and "Get-FileHash" in function(COMMON, "Get-Sum")
    # nothing is passed over by its name alone, but for what huggingface_hub keeps beside the kit's own model
    assert "$skip = if (Test-KitContent " in lost and "@('.cache', '.gitattributes', 'README.md')" in lost
    # an engine that is in both folders, and the same in both, keeps nothing back (the player copies them over, as told)
    engines = function(COMMON, "Move-AddedEngines")
    assert engines.index("-not @(Get-LostWith $old $new).Count) { return $result }") < engines.index("if (-not $Trusted) {")
    assert "if (-not @(Get-LostWith $engine.FullName $target).Count) { continue }" in engines


def test_only_the_kits_own_code_goes_from_a_folder_anyone_could_change():
    """Anything else is set aside, where nothing runs it (test_keep_files.py)."""
    code = function(COMMON, "Protect-InstallFolder")
    ask, aside, gone = code.index("if (-not (Test-KitName $item.Name ($KitFileNames + $KitServerNames)) -and -not (Test-KitRuntime $item.FullName)) {"), code.index("Move-Aside $item.FullName $full "), code.index("Remove-KitTree $item.FullName")
    assert code.index("foreach ($item in $code)") < ask < aside < gone
    names = COMMON[COMMON.index("$KitFileNames = @("):COMMON.index("$KitServerKept = @(")]
    copied = INSTALL[INSTALL.index("Copy-Item -LiteralPath @('common.ps1'"):INSTALL.index("-Destination $InstallDir -Force")]
    copied += INSTALL[INSTALL.index("Copy-Item -LiteralPath (Join-Path $Kit 'server\\kafka_server.py')"):INSTALL.index("$lexicon = Join-Path $InstallDir")]
    kit = re.findall(r"'(?:server\\)?([\w .-]+\.(?:ps1|cmd|py|txt)|kafkatts)'", copied)
    assert len(set(kit)) >= 14
    for name in kit:
        assert f"'{name}'" in names, name


def test_the_end_of_the_install_names_the_engines():
    said = 'if ($enginesNote) { Write-Host "  Your voice engines: $enginesNote" }'
    assert "$enginesNote = Get-AddedEnginesNote $InstallDir" in INSTALL and said in INSTALL
    # the window repeats that line (its log is folded), and the one about a backup voice that is gone
    done = INSTALLER_UI[INSTALLER_UI.index("function Show-InstallDone"):INSTALLER_UI.index("function Show-InstallFailed")]
    assert "foreach ($start in 'Your voice engines', 'Backup voice', 'Earlier folder', 'Set aside')" in done and "($notes -join '')" in done
    assert '$script:logLines | Where-Object { $_ -match "^\\s*${start}: " }' in done
    assert 'if ($lostVoice) { Write-Host "  Backup voice: $lostVoice"' in INSTALL
    note = function(COMMON, "Get-AddedEnginesNote")
    assert "rename engine.json.off in it to engine.json" in note and "$script:EnginesLeft" in note
