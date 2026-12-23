"""An install, an update and an uninstall never lose what is not the kit's: other programs' files, and the player's own
among the kit's folders.

These read the scripts as text; install/tests/keep_files_checks.ps1 runs the functions on Windows and whole_install_checks.ps1
the whole installer and uninstaller (both from installer_checks.ps1).
"""

import re
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]


def text(rel):
    return (ROOT / rel).read_bytes().decode("ascii").replace("\r\n", "\n")


def code(src):
    return "\n".join(line.split(" #", 1)[0] for line in src.splitlines() if not line.lstrip().startswith("#"))


def function(src, name):
    m = re.search(rf"^function {re.escape(name)}\b.*?^}}$", src, re.S | re.M)
    assert m, f"function {name} not found"
    return code(m.group(0))


COMMON = text("install/common.ps1")
INSTALL = code(text("install/install.ps1"))
UI = code(text("install/installer-ui.ps1"))
UNINSTALL = code(text("install/uninstall.ps1"))
GET_KAFKA = text("get-kafka.ps1")


def names(var):
    """A list of names in common.ps1, with the app's names in it."""
    said = re.search(rf"^\${var} = (.*?\))(?: +#[^\n]*)?$", COMMON, re.S | re.M).group(1)
    app = re.search(r"^\$AppExeName = '([^']+)'", COMMON, re.M).group(1)
    old = re.search(r"^\$LegacyAppExeNames = @\(([^)]*)\)", COMMON, re.M).group(1)
    return set(re.findall(r"'([^']+)'", said + (old if "$LegacyAppExeNames" in said else ""))) | ({app} if "$AppExeName" in said else set())


def pattern(var):
    return re.compile(re.search(rf"^\${var} = '([^']+)'", COMMON, re.M).group(1), re.IGNORECASE)


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True, encoding="utf-8")


def known_by_name(install, assets):
    """What a kit puts in the install folder goes on an uninstall. A name that is missing here would be taken for the player's."""
    top = re.search(r"Copy-Item -(?:Literal)?Path @\((.*?)\| ForEach-Object", install, re.S).group(1)
    scripts = set(re.findall(r"'([^']+)'", top))
    assert len(scripts) == 12 and scripts <= names("KitFileNames"), scripts - names("KitFileNames")
    assert len(assets) > 10
    assert not [a for a in assets if not pattern("KitAssetNames").search(a.replace("/", "\\"))]
    assert "-replace '/', '--'" in install and "'Qwen/Qwen3-TTS-12Hz-1.7B-Base'" in install


def test_everything_this_kit_installs_is_known_by_name():
    folder = ROOT / "install/assets"
    known_by_name(INSTALL, [p.relative_to(folder).as_posix() for p in folder.rglob("*") if p.is_file()])
    model = "Qwen--Qwen3-TTS-12Hz-1.7B-Base"
    assert pattern("KitModelNames").search(model) and pattern("ModelNames").search(model)


def test_everything_a_released_kit_installed_is_known_by_name():
    kits = git("tag", "-l", "kit-v*").stdout.split()
    if not kits:
        pytest.skip("this checkout has no released kits in it")
    for tag in kits:
        assets = git("ls-tree", "-r", "--name-only", tag, "install/assets").stdout.split("\n")
        known_by_name(git("show", f"{tag}:install/install.ps1").stdout, [a.removeprefix("install/assets/") for a in assets if a])


def test_the_folders_of_a_kit_and_what_it_puts_in_server():
    made = set(re.findall(r"Join-Path \$InstallDir '(\w+)'", INSTALL)) | {"models"}
    assert made - {"tutorial"} <= names("KitFolderNames"), made
    server = {"kafka_server.py", "kafkatts", "requirements.txt", "requirements-fast.txt"}
    assert server <= names("KitServerNames") and names("KitServerKept") == {"lexicon.txt", "lexicon.default.txt", "engines"}
    assert not names("KitServerNames") & names("KitServerKept")
    for theirs in ("checkpoints", "loras", "models--Qwen--Qwen3-TTS", "my voice"):
        assert not pattern("ModelNames").search(theirs), theirs


def test_a_folder_with_somebody_elses_things_is_refused_also_in_program_files():
    problem = function(COMMON, "Get-InstallFolderProblem")
    refused = problem.index("has other things in it")
    # whatever its permissions are: Program Files is no exception
    assert problem.index("$not = @(Get-NotKept $full)") < refused < problem.index("if (Test-ProgramFilesLocked $full) { return '' }")
    # not one with the kit in it, nor one by the kit's own name (an uninstall leaves the player's things there)
    guard = problem[problem.index("if ($there -and -not $kit"):refused]
    assert "-notin $DefaultInstallDirName, $LegacyInstallDirName" in guard
    # nor one with only what an install keeps: models by the installer's names, the lexicon, voice engines, clips
    kept = function(COMMON, "Get-NotKept")
    assert "$_ -notmatch $ModelNames" in kept and "($KitServerKept + $KitServerNames) -notcontains $_" in kept and "'piper', 'refs', $SetAsideName" in kept
    # the same answer in the installer window, before it starts anything
    assert "$folderProblem = Get-InstallFolderProblem $script:finalDir" in UI and "$folderProblem = Get-InstallFolderProblem $InstallDir" in INSTALL
    # a kit unzipped into the folder is named as that, before anything is said about what else is in it
    for src in (UI, INSTALL):
        assert src.index("Get-KitPlaceProblem $Kit ") < src.index("$folderProblem = Get-InstallFolderProblem")


def test_an_install_folder_goes_whole_only_when_it_is_the_kits_alone():
    alone = function(COMMON, "Test-KitsAlone")
    assert "Get-OthersInside $Folder" in alone and "-notmatch $ModelNames" in alone and "-not (Split-Path $Folder -Parent)" in alone
    # a folder that cannot be read is no answer
    assert "catch { return @('(it cannot be read)') }" in function(COMMON, "Get-OthersInside")
    parts, whole = UNINSTALL.index("-not (Test-KitsAlone $installDir)) {"), UNINSTALL.index("Remove-KitTree $installDir")
    assert parts < UNINSTALL.index("Remove-KitParts $installDir") < whole < UNINSTALL.index("foreach ($earlierDir in")
    # an earlier folder with something of the player's in it: an update left it for that, and said so
    loop = UNINSTALL[UNINSTALL.index("foreach ($earlierDir in"):]
    assert loop.index("$mine = @(Get-PlayersThings $earlierDir)") < loop.index("if ($mine.Count) {") < loop.index("continue\n    }\n    try { Remove-KitTree $earlierDir }")


def test_only_the_kits_own_goes_from_a_folder_that_stays():
    parts = function(COMMON, "Remove-KitParts")
    assert parts.index("$mine = @(Get-PlayersThings $full)") < parts.index("$mine -notcontains")
    # nothing by a kind of file, and nothing through a link
    assert "Extension" not in parts and "-match $KitAssetNames" in parts and parts.count("Test-NoReparsePoint") >= 3
    assert "[IO.Directory]::Delete($path, $false)" in parts  # an empty folder only
    # the player's own is asked for in every folder a kit makes
    mine = function(COMMON, "Get-PlayersThings")
    for asked in ("Get-OthersInside $Folder", "Get-ExtrasInside $Folder 'server'", "Get-ExtrasInside $Folder 'assets'", "'models', 'piper', 'refs', 'server\\engines'", "Test-LexiconEdited $Folder"):
        assert asked in mine, asked


def test_what_a_player_adds_in_server_stays():
    clean = function(COMMON, "Remove-KitCode")
    assert "Where-Object { $KitServerNames -contains $_.Name }" in clean and "keeping what is not the kit's in $($path)" in clean
    # the first lock of a folder others could change: out of the way of anything that runs, and named at the end
    lock = function(COMMON, "Protect-InstallFolder")
    assert "Move-Aside $item.FullName $full" in lock and "$script:MovedAside += $aside" in lock
    aside = function(COMMON, "Move-Aside")
    assert "Remove-" not in aside and "for ($n = 2; Test-Path -LiteralPath $free; $n++)" in aside
    assert "'Set aside'" in UI and 'Write-Host "  Set aside: $asideNote"' in INSTALL


def test_a_link_in_the_new_folder_is_no_copy():
    move = function(COMMON, "Move-EarlierKitFolder")
    link = move.index("(Test-Path -LiteralPath $target) -and -not (Test-NoReparsePoint $target)")
    assert move.index("foreach ($rel in $KitKeptItems") < link < move.index("if ($rel -eq 'models'")
    assert "if (-not (Test-NoReparsePoint $modelTarget)) { @($model.FullName) }" in move
    lost = function(COMMON, "Get-LostWith")
    assert "-not (Test-NoReparsePoint $there)" in lost and "(Test-NoReparsePoint $here) -and (Test-SameFile" in lost
    # one folder by two paths (subst, a short name) is not two folders
    same = move.index("$src -ieq $dst -or $realSrc -ieq $realDst) { return $false }")
    assert move.index("$realSrc = Get-RealPath $src -ToCompare") < same < move.index("Protect-InstallFolder")


def test_only_the_kits_own_folder_moves_in_one_go():
    """With a game's folder that has the kit in it, the game would move too."""
    move = function(COMMON, "Move-EarlierKitFolder")
    kits = move.index("$kits = (Split-Path $src -Leaf) -in $DefaultInstallDirName, $LegacyInstallDirName -or -not @(Get-OthersInside $src).Count")
    assert kits < move.index("if ($kits -and -not $around -and") < move.index("[IO.Directory]::Move($src, $dst)")
    # and the old folder is never removed whole with the new one, or anything else, in it
    whole = move.index("Remove-KitTree $src")
    assert move.rindex("if (-not $around -and -not $others.Count) {", 0, whole) < whole


def test_a_move_that_stops_is_picked_up_again():
    move = function(COMMON, "Move-EarlierKitFolder")
    first = move.index("Set-MovedFrom $src $true")
    assert move.index("[void](Protect-InstallFolder $dst)") < first < move.index("-Name 'InstallDir' -Value $dst", first) < move.index("foreach ($rel in $KitKeptItems")
    assert "@(Get-MovedFrom)" in function(COMMON, "Get-EarlierKitFolders")
    # forgotten only when nothing of the player's is left there
    assert move.index("if ($notMoved.Count) {") < move.index("Set-MovedFrom $src $false")


def test_all_of_what_stays_behind_is_named_and_none_of_it_is_to_be_deleted():
    move = function(COMMON, "Move-EarlierKitFolder")
    assert "$src stays, with what did not move: $(Join-Names $notMoved 40)" in move and "before you delete it by hand" not in COMMON
    assert "Delete that folder by hand" not in COMMON
    assert "return $lost.ToArray()" in function(COMMON, "Get-LostWith")
    assert "'Earlier folder'" in UI and 'Write-Host "  Earlier folder: $leftNote"' in INSTALL


def test_a_link_is_followed_only_when_an_administrator_made_it():
    link = function(COMMON, "Get-LinkedInstall")
    ok = link.index("return $real")
    for asked in ("Test-LockedPath $parent", "Test-NoReparsePoint $parent", "LinkSecurity($Folder)", "Test-LockedAcl $acl", "Test-KitFolder $real"):
        assert link.index(asked) < ok, asked
    resolve = function(COMMON, "Resolve-KitInstallDir")
    assert "if ($real -and -not (Get-InstallFolderProblem $real)) { return $real }" in resolve


def test_a_picked_install_folder_is_taken_as_it_is():
    pick = UI[UI.index("$picked = $dlg.SelectedPath"):UI.index("(Find-El 'InstallDirBox').Text = $picked")]
    assert "-and -not (Test-KitFolder $picked)) { $picked = Join-Path $picked $DefaultInstallDirName }" in pick


def test_an_update_leaves_the_players_shortcuts_and_start_with_windows():
    assert names("KitDesktopNames") == {"Test Kafka Voice.lnk", "Kafka Doctor.lnk"}
    assert "Remove-KitShortcuts $User -Update" in function(COMMON, "Remove-EarlierKits") and "Remove-KitShortcuts $player" in UNINSTALL
    # replaced only once the new one is in the Start menu, and never read by Windows' own shortcut code as administrator
    new = function(COMMON, "Update-DesktopShortcuts")
    assert "CreateShortcut" not in new and "Read-UserFile $place" in new and "Write-UserFile $place -Bytes" in new
    assert INSTALL.index("New-AppShortcut -InstallDir") < INSTALL.index("Update-DesktopShortcuts $User $InstallDir")
    # the box as it was, whoever starts the install; the window says what it has
    assert "(Find-El 'ChkTasks').IsChecked = ((Get-StartWithWindows) -ne 'off')" in UI
    assert "if ((Find-El 'ChkTasks').IsChecked) { '-StartWithWindows' } else { '-NoTask' }" in UI
    asked = INSTALL.index("if (-not $StartWithWindows -and (Get-StartWithWindows) -eq 'off') { $NoTask = $true }")
    kept = INSTALL.index("Set-ItemProperty $SettingsKey -Name 'StartWithWindows'")
    assert asked < kept < INSTALL.index("Remove-EarlierKits -InstallDir") < INSTALL.index("Remove-ItemProperty -LiteralPath $SettingsKey -Name 'StartWithWindows'")


def test_get_kafka_waits_for_the_game_by_itself():
    wait = function(GET_KAFKA, "Wait-WowClosed")
    assert "Read-Host" not in wait and "while (& $running) { Start-Sleep -Seconds 2 }" in wait and "wow = $true" in wait
    after = code(GET_KAFKA)
    assert after.index("if (-not $Unattended) { Wait-WowClosed }") < after.index("Step 'Installing: click Yes")
    assert "World of Warcraft is running: close it completely, then press Enter" not in GET_KAFKA


def test_get_kafka_deletes_only_its_own_folders():
    """KAFKA_KIT_DIR may be a folder the player keeps other things in (Downloads, say)."""
    src = code(GET_KAFKA)
    assert "-Filter 'download-kit-*'" in src and "-Filter 'unpacked-kit-*.txt'" in src and "-Filter 'download-*'" not in src
    drop = function(GET_KAFKA, "Remove-KitDir")
    assert drop.index("Fail ") < drop.index("Remove-Item -LiteralPath $Dir")
    assert "Remove-Item -LiteralPath $kitDir" not in src and src.count("Remove-KitDir $kitDir") == 2
