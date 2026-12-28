"""An install, an update and an uninstall never lose what is not the kit's: other programs' files, and the player's own
among the kit's folders.

These read the scripts as text; install/tests/keep_files_checks.ps1 runs the functions on Windows and whole_install_checks.ps1
the whole installer and uninstaller (both from installer_checks.ps1).
"""

import hashlib
import os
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


def kit_content():
    """$KitContent: what a kit brings that a player may put their own in the place of -> [(size, SHA-256 or "")]."""
    table = COMMON[COMMON.index("$KitContent = @{"):]
    rows = re.findall(r"^    '([^']+)' += @\(([^)]*)\)$", table[:table.index("\n}")], re.M | re.S)
    return {rel: [tuple((known + " ").split(" ")[:2]) for known in re.findall(r"'([^']+)'", said)] for rel, said in rows}


def git(*args, raw=False):
    if raw:
        return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True).stdout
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
    assert pattern("ModelNames").search("Qwen--Qwen3-TTS-12Hz-1.7B-Base")


def test_what_a_kit_brings_is_known_by_its_content():
    """The player may put a clip, a Piper voice or a model of their own in the place of the kit's, by the same name."""
    known = kit_content()
    here = {f"{folder}\\{p.name}": p.read_bytes() for folder in ("refs", "piper") for p in (ROOT / folder).iterdir() if p.name != "README.md"}
    runtime = names("KitRuntimeNames")
    assert set(known) == set(here) | {"models\\Qwen--Qwen3-TTS-12Hz-1.7B-Base"} | runtime
    for rel, data in here.items():
        # (text also with the line ends that a checkout on Windows gives it)
        plain = data.replace(b"\r\n", b"\n")
        for form in {plain, plain.replace(b"\n", b"\r\n")} if rel.endswith((".txt", ".json")) else {data}:
            assert (str(len(form)), hashlib.sha256(form).hexdigest()) in known[rel], f"{rel} has changed: add its size and SHA-256 to $KitContent, and keep the old ones"
    weights = dict((rel, (size, sha)) for sha, size, rel in re.findall(r"^([0-9a-f]{64}) +(\d+)  (.+)$", text("tools/kit-inputs/kit-files.sha256"), re.M))
    # (not by the size alone: a fine-tuned model has the same)
    assert weights["models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/model.safetensors"] in known["models\\Qwen--Qwen3-TTS-12Hz-1.7B-Base"]
    # (other programs have these two beside their exe as well)
    assert len(runtime) == 2 and not runtime & names("KitFileNames")
    for name in runtime:
        assert weights[f"app/{name}"] in known[name], f"{name} has changed: add its size and SHA-256 to $KitContent, and keep the old ones"
    asked = function(COMMON, "Test-KitContent")
    # the folder of the kit's model is the player's once their weights are in it too: beside the kit's, or in a folder of their own
    assert "((Test-KitWeights $Folder $Rel) -and -not (Test-OtherWeights (Join-Path $Folder $Rel)))" in asked
    others = function(COMMON, "Test-OtherWeights")
    # (model.safetensors.new: half a copy that the app's own installer left, or the player's own by that name)
    assert "'model.safetensors', 'speech_tokenizer', '.cache' -contains $entry.Name -or" in others
    assert "$entry.Name -eq 'model.safetensors.new' -and (Test-SameContent $entry.FullName $KitContent[" in others
    # theirs also under a name that has more behind it (put aside by renaming), or any name when they are big. No other file of the kit's is
    assert "if ($entry.Name -match $WeightsNames -or $entry.Length -gt 10MB) { return $true }" in others
    saved = pattern("WeightsNames")
    assert all(saved.search(name) for name in ("model.safetensors.bak", "Model.SAFETENSORS_old", "last.ckpt", "model.safetensors (2)")) and not saved.search("model.binary.txt")
    beside = {rel: int(size) for rel, (size, _) in weights.items() if rel.count("/") == 2 and not rel.endswith("/model.safetensors")}
    assert len(beside) == 8 and not [rel for rel, size in beside.items() if saved.search(rel) or size > 3 << 20], beside
    same = function(COMMON, "Test-SameContent")
    assert same.index("Test-HalfCopy $Path") < same.index("Get-Sum $Path")
    # asked for before anything is copied over it, and where an uninstall and a move decide whose it is
    copy = function(COMMON, "Copy-VoiceFile")
    assert copy.index("-not (Test-KitContent $InstallDir $Rel)") < copy.index("Move-Aside $to $InstallDir") < copy.index("Copy-Item -LiteralPath $From")
    voices = INSTALL[INSTALL.index("$piperVoice = "):INSTALL.index('Write-Host "  bridge: ')]
    assert voices.count("Copy-VoiceFile ") == 4 and "Copy-Item" not in voices
    # the player's model is set aside before the kit's is copied and before one is downloaded; the kit's with theirs beside it stays
    aside = INSTALL.index('-and -not (Test-KitWeights $InstallDir $modelRel)) {\n            Move-Aside $modelDir $InstallDir')
    assert INSTALL.index("The voice model is already installed") < aside < INSTALL.index("Copying the model that came with the kit") < INSTALL.index("from huggingface_hub import snapshot_download")
    # a copy that was stopped is not a model that is installed
    installed = next(line for line in INSTALL.splitlines() if "Test-HalfCopy" in line)
    assert installed.lstrip().startswith("if (-not (Test-Checkpoint -Folder $modelDir -Speaker $Speaker) -and -not (Test-HalfCopy (Join-Path $modelDir 'model.safetensors')) -and ")
    assert "Test-KitContent $Folder $rel" in function(COMMON, "Get-PlayersThings")


def test_the_runtime_beside_the_app_goes_in_with_the_app_and_out_with_it():
    """Three files, the same in the kit, in both installers and in both uninstallers; another program's by such a name stays."""
    kit = set(re.findall(r"  app/(.+)$", text("tools/kit-inputs/kit-files.sha256"), re.M))
    licences = kit - names("KitRuntimeNames")
    assert len(kit) == 3 and len(licences) == 1 and licences <= names("KitFileNames")
    every = f"$KitRuntimeNames + '{licences.pop()}'"
    put = function(COMMON, "Install-KitRuntime")
    assert every in put and every in UNINSTALL
    assert put.index("-not (Test-KitRuntime $to)") < put.index("Copy-Item") and "throw" not in put
    assert INSTALL.index("Install-AppExe -Kit") < INSTALL.index("Install-KitRuntime -Kit $Kit -InstallDir $InstallDir")
    assert UNINSTALL.index(every) < UNINSTALL.index("if (-not $KeepFiles") and "(Test-KitRuntime $part)" in UNINSTALL
    for asks in ("Get-OthersInside", "Get-NotKept", "Get-KitParts", "Protect-InstallFolder"):
        assert "Test-KitRuntime $" in function(COMMON, asks), asks


def test_everything_a_released_kit_installed_is_known():
    kits = git("tag", "-l", "kit-v*").stdout.split()
    if not kits:
        assert not os.environ.get("KAFKA_TTS_REQUIRE_KITS"), "the released kits' tags were not fetched"
        pytest.skip("this checkout has no released kits in it")
    known = kit_content()
    for tag in kits:
        assets = git("ls-tree", "-r", "--name-only", tag, "install/assets").stdout.split("\n")
        known_by_name(git("show", f"{tag}:install/install.ps1").stdout, [a.removeprefix("install/assets/") for a in assets if a])
        for rel in git("ls-tree", "-r", "--name-only", tag, "refs", "piper").stdout.split():
            if rel.endswith("README.md"):
                continue
            data = git("show", f"{tag}:{rel}", raw=True)
            assert (str(len(data)), hashlib.sha256(data).hexdigest()) in known[rel.replace("/", "\\")], (tag, rel)
        # ONNX Runtime and DirectML as that kit pinned them (a kit before them has no such rows): a PC that has them keeps
        # them as the kit's, whatever a later kit brings
        pinned = dict((rel, (size, sha)) for sha, size, rel in re.findall(r"^([0-9a-f]{64}) +(\d+)  (.+)$", git("show", f"{tag}:tools/kit-inputs/kit-files.sha256").stdout, re.M))
        for name in names("KitRuntimeNames"):
            assert f"app/{name}" not in pinned or pinned[f"app/{name}"] in known[name], (tag, name)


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
    assert problem.index("else { Get-NotKept $full })") < refused < problem.index("if (Test-ProgramFilesLocked $full) { return '' }")
    # nor is a folder that the kit has left, where only a file in use and what marks it are still there. (One that is remembered, but
    # has nothing of the kit in it any more, is asked like any other. While a folder is being locked its program is gone too)
    left = problem.index("$left = $marked -and @(Get-MovedFrom) -contains $full -and -not (Test-KitProgram $full) -and -not (Test-LockUnfinished $full)")
    assert problem.index("$marked = Test-KitFolder $full") < left < problem.index("$kit = ") < problem.index("$not = @(if ($left) { @(Get-OthersInside $full")
    assert "@(if (Test-TheirVenv $full) { 'venv' })" in problem
    # not one with the kit in it, nor one by the kit's own name (an uninstall leaves the player's things there)
    guard = problem[problem.index("if ($there -and -not $kit"):refused]
    # (the kit's marks, or the folder HKLM names; another program may have an install\\install.ps1 too)
    assert "$kit = ($marked -and -not $left) -or $full -ieq \"$(Get-RegValue $SettingsKey 'InstallDir')\".TrimEnd('\\')" in problem
    assert "$marks.Count -lt $ours[$dir].Count" in function(COMMON, "Remove-KitCode")
    assert "-notin $DefaultInstallDirName, $LegacyInstallDirName" in guard
    # nor one with only what an install keeps: models by the installer's names, the lexicon, voice engines, clips
    kept = function(COMMON, "Get-NotKept")
    assert "$_ -notmatch $ModelNames" in kept and "($KitServerKept + $KitServerNames) -notcontains $_" in kept and "'piper', 'refs', $SetAsideName" in kept
    # and what an uninstall left of the kit's environment, not another tool's Python with an environment made from it
    assert "(-not (Test-Path -LiteralPath (Join-Path $Folder 'venv\\pyvenv.cfg')) -and (Test-KitsVenv $Folder))" in kept
    # the same answer in the installer window, before it starts anything
    assert "$folderProblem = Get-InstallFolderProblem $script:finalDir" in UI and "$folderProblem = Get-InstallFolderProblem $InstallDir" in INSTALL
    # a kit unzipped into the folder is named as that, before anything is said about what else is in it
    for src in (UI, INSTALL):
        assert src.index("Get-KitPlaceProblem $Kit ") < src.index("$folderProblem = Get-InstallFolderProblem")


def test_a_folder_goes_whole_only_when_nothing_in_it_is_the_players():
    # a folder that cannot be read is no answer
    assert "catch { return @('(it cannot be read)') }" in function(COMMON, "Get-OthersInside")
    parts, whole = UNINSTALL.index("@(Get-PlayersThings $installDir).Count) {"), UNINSTALL.index("Remove-KitTree $installDir")
    assert parts < UNINSTALL.index("Remove-KitParts $installDir") < whole < UNINSTALL.index("foreach ($earlierDir in")
    loop = UNINSTALL[UNINSTALL.index("foreach ($earlierDir in"):]
    ask = loop.index("-not @(Get-PlayersThings $earlierDir).Count -and -not (Test-TheirVenv $earlierDir)) {")
    assert ask < loop.index("Remove-KitTree $earlierDir") < loop.index("Remove-KitParts $earlierDir")
    # a model in one that an update had to leave stays by any name, and nothing goes where others could swap the folder
    assert "$models = $movedFrom -contains $earlierDir" in loop[:ask] and "-Keep $(if ($models) { 'models' })" in loop
    assert loop.index("-not (Test-OnlyAdminsChange $earlierDir) -or -not (Test-FixedPath $earlierDir)") < ask
    assert "or $Keep -contains $dir) { continue }" in function(COMMON, "Get-KitParts") and "Get-KitParts $full $Keep" in function(COMMON, "Remove-KitParts")
    # the settings go last: one that was closed half way can run again
    files = UNINSTALL.index("Remove-InstallerData")
    assert files < UNINSTALL.index("Remove-Item -LiteralPath $SettingsKey") and UNINSTALL.count("$SettingsKey -Recurse") == 1


def test_an_earlier_folder_that_stays_has_no_uninstaller():
    """It would take away the folder HKLM names, which is the new install's."""
    old = function(COMMON, "Remove-OldUninstaller")
    assert "'Uninstall.cmd', 'uninstall.ps1'" in old and "Remove-UserFile" in old
    move = function(COMMON, "Move-EarlierKitFolder")
    stays = move[move.index("$stays = {"):move.index("$venvMoved = {")]
    assert "Remove-OldUninstaller $real" in stays and "Set-MovedFrom $src $true" in stays and "$script:EarlierLeft += $src" in stays
    named = move.index("-Name 'InstallDir' -Value $dst")
    assert named < move.index("Remove-OldUninstaller $src") < move.index("foreach ($rel in $KitKeptItems")
    # nor has one that a task ran from, and one on a drive that is away is looked for again
    earlier = function(COMMON, "Remove-EarlierKits")
    assert "Remove-OldUninstaller $top" in earlier and "$known -contains $real" in earlier
    assert earlier.index("Save-InstallElsewhere") < earlier.index("Move-EarlierKitFolder -From $from")
    assert "Set-MovedFrom $registered $true" in function(COMMON, "Save-InstallElsewhere")


def test_only_the_kits_own_goes_from_a_folder_that_stays():
    parts = function(COMMON, "Get-KitParts")
    assert parts.index("$mine = @(Get-PlayersThings $Folder)") < parts.index("$mine -notcontains")
    # nothing by a kind of file, and nothing through a link
    assert "Extension" not in parts and "-match $KitAssetNames" in parts and parts.count("Test-NoReparsePoint") >= 2
    away = function(COMMON, "Remove-KitParts")
    assert "foreach ($path in @(Get-KitParts $full $Keep -KitsPython:$KitsPython)) {" in away and away.count("Test-NoReparsePoint") >= 2
    assert "[IO.Directory]::Delete($path, $false)" in away  # an empty folder only
    # what marks the folder as the kit's goes last: closed half way, the next run still knows it
    assert parts.index("@($go | Where-Object { $marks -notcontains $_ })") < parts.index("@($marks | Where-Object { $go -contains $_ })")
    # and just before that what Uninstall.cmd starts: one that was closed can be started again
    assert "$marks = @(@('Uninstall.cmd', 'uninstall.ps1', 'common.ps1') + $KitMarks |" in parts
    # the player's own is asked for in every folder a kit makes
    mine = function(COMMON, "Get-PlayersThings")
    for asked in ("Get-OthersInside $Folder", "Get-ExtrasInside $Folder 'server'", "Get-ExtrasInside $Folder 'assets'", "'models', 'piper', 'refs', 'server\\engines'", "Test-LexiconEdited $Folder"):
        assert asked in mine, asked


def test_uninstall_clears_the_downloads_of_the_apps_own_installer():
    data = function(COMMON, "Remove-InstallerData")
    trusted = data.index("-not (Test-NoReparsePoint $data) -or -not (Test-AdminOnlyAcl $data)) { return }")
    assert trusted < data.index("Remove-KitTree") and "-in 'update', 'tmp'" in data
    assert UNINSTALL.index("Remove-InstallerData") < UNINSTALL.index("Remove-InstallerTemp")


def test_what_a_player_adds_in_server_stays():
    clean = function(COMMON, "Remove-KitCode")
    assert "Where-Object { Test-KitName $_.Name $KitServerNames }" in clean and "keeping what is not the kit's in $($path)" in clean
    # the first lock of a folder others could change: out of the way of anything that runs, and named at the end
    lock = function(COMMON, "Protect-InstallFolder")
    assert "Move-Aside $item.FullName $full" in lock and "foreach ($code in $theirs) { Move-Aside (Join-Path $full $code) $full " in lock
    aside = function(COMMON, "Move-Aside")
    assert "Remove-" not in aside and "for ($n = 2; Test-Path -LiteralPath $free; $n++)" in aside
    # each is said as it happens, and the end of the install reads the folder: one that stopped has told nobody
    assert 'Write-Warning "moved $Path to $($free): $Why"' in aside and 'throw "could not move $Path out of the way' in aside
    note = function(COMMON, "Get-MovedAsideNote")
    assert "Get-Contents $aside" in note and "$asideNote = Get-MovedAsideNote $InstallDir" in INSTALL
    # also what is behind a link to another drive, which got another name where it is
    assert 'foreach ($to in $aside, "$Path ($SetAsideName)")' in aside and "foreach ($dir in 'models', 'piper', 'refs')" in note and r'" \($SetAsideName\)( \(\d+\))?$"' in note
    assert "'Set aside'" in UI and 'Write-Host "  Set aside: $asideNote"' in INSTALL


def test_a_link_in_the_new_folder_is_no_copy():
    move = function(COMMON, "Move-EarlierKitFolder")
    link = move.index("(Test-Path -LiteralPath $target) -and -not (Test-NoReparsePoint $target)")
    assert move.index("foreach ($rel in $KitKeptItems") < link < move.index("if ($rel -eq 'models'")
    lost = function(COMMON, "Get-LostWith")
    assert "if ((Test-NoReparsePoint $New) -and (Test-SameFile $Old $New)) { return }; return $Old }" in lost
    assert "-not (Test-NoReparsePoint $there)" in lost and "(Test-NoReparsePoint $here) -and (Test-SameFile" in lost
    # a link in the old one is no loss when the new one has the same link, or is where it leads
    assert "$leads -and (Test-Path -LiteralPath $Other) -and $leads -ieq (Get-RealPath $Other) }" in lost
    # one folder by two paths (subst, a short name) is not two folders
    same = move.index("$src -ieq $dst -or $realSrc -ieq $realDst) { Set-MovedFrom $src $false; return $false }")
    assert move.index("$realSrc = Get-RealPath $src -ToCompare") < same < move.index("Protect-InstallFolder")


def test_only_the_kits_own_folder_moves_in_one_go():
    """With a game's folder that has the kit in it, the game would move too."""
    move = function(COMMON, "Move-EarlierKitFolder")
    kits = move.index("$kits = (Split-Path $src -Leaf) -in $DefaultInstallDirName, $LegacyInstallDirName -or")
    # (the new folder itself, made in there by a run that stopped, is nobody else's, nor is another earlier one)
    inside = move.index("$inside = @(@($dst) + @(Get-MovedFrom) | Where-Object { $_.StartsWith(\"$src\\\", 'OrdinalIgnoreCase') })")
    assert inside < kits < move.index("-not @($inside | Where-Object { \"$_\\\".StartsWith(\"$src\\$name\\\", 'OrdinalIgnoreCase') }).Count")
    assert kits < move.index("if ($kits -and -not $around -and") < move.index("[IO.Directory]::Move($src, $dst)")
    # and the old folder is never removed whole with the new one, or anything else, in it
    whole = move.index("Remove-MarkedFolder $src $KitMarks")
    assert move.rindex("if ($kits -and -not $around -and -not $others.Count) {", 0, whole) < whole
    # nor with an environment that another program made there once the kit had left
    assert kits < move.index("if (Test-TheirVenv $src) { $kits = $false }") < move.index("if ($kits -and -not $around -and")


def test_a_move_that_stops_is_picked_up_again():
    move = function(COMMON, "Move-EarlierKitFolder")
    first = move.index("Set-MovedFrom $src $true", move.index("$moved = @()"))
    assert move.index("[void](Protect-InstallFolder $dst)") < first < move.index("-Name 'InstallDir' -Value $dst", first) < move.index("foreach ($rel in $KitKeptItems")
    assert "@(Get-MovedFrom)" in function(COMMON, "Get-EarlierKitFolders")
    # forgotten only when nothing is left there to move, and not before the kit's own has gone from it
    assert move.index("if ($notMoved.Count) {") < move.index("Remove-KitParts $src") < move.index("if ((& $driveThere) -and -not (Test-KitFolder $src)) { Set-MovedFrom $src $false }")
    # the environment names its new place, and its Python's, as soon as they are there. One that an earlier run left elsewhere too
    assert "$tellVenvs = { foreach ($in in @($src, $dst) + @(Get-MovedFrom)) { & $venvMoved $in } }" in move
    assert "'python' { $tellVenvs } 'venv' { { & $venvMoved $dst } }" in move
    assert "if (Move-KitItem $item $target -ResetAcl:$wasOpen -Placed $tell) { $moved += $rel } else { $notMoved += $item }" in move
    # before the old one goes, which takes a while
    item = function(COMMON, "Move-KitItem")
    assert item.index("Move-ByName $part $Target") < item.rindex("& $Placed | Out-Null") < item.index("Remove-MarkedFolder $Item")
    # half a copy that no run went on with goes, and the version is written last: until then there is none to be "installed already"
    assert "Remove-HalfCopies $InstallDir" in function(COMMON, "Remove-EarlierKits")
    assert "foreach ($dir in 'models', 'piper', 'refs', 'server')" in function(COMMON, "Get-HalfCopies")
    # the new folder is known before the old one is renamed to it: a stop right after that forgets nothing
    renamed = move.index("[IO.Directory]::Move($src, $dst)")
    assert move.index("Set-MovedFrom $dst $true") < renamed < move.index("-Name 'InstallDir' -Value $dst") < move.index("Set-MovedFrom $dst $false")
    assert INSTALL.index("The voice is installed but WoW could not use it") < INSTALL.index("(Join-Path $InstallDir 'kit-version.txt') -Force }") < INSTALL.index("Register-StudioTrayTask")
    # and the kit's Python is whole before it takes the place of the one that is there
    assert INSTALL.index('-Destination "$privatePython.copying" -Recurse') < INSTALL.index("Remove-MarkedFolder $privatePython") < INSTALL.index('Move-ByName "$privatePython.copying" $privatePython')


def test_a_first_install_that_stops_is_known():
    """It was in HKLM only once it was finished: with the folder the player chose forgotten, the next one went to the usual one."""
    known = INSTALL.index("Set-ItemProperty $SettingsKey -Name 'InstallDir' -Value $InstallDir")
    assert INSTALL.index("[void](Protect-InstallFolder $InstallDir)") < known < INSTALL.index("Copy-Item -LiteralPath $dll -Destination $dllTarget -Force")
    # it is no install yet for the one-line installer, which goes by what a finished one writes
    assert known < INSTALL.index("Set-ItemProperty $SettingsKey -Name 'TokenKey' -Value $tokenKey")
    assert "$hasVoice = [bool](Get-Item -LiteralPath $SettingsKey).GetValue('TokenKey')" in GET_KAFKA and "if ($hasVoice -and $installedTag) {" in GET_KAFKA


def test_a_model_of_another_kind_stops_nothing():
    check = function(COMMON, "Test-Checkpoint")
    reads = check.index("$json.tts_model_type -eq 'base'")
    assert check.index("config.json does not parse") < check.rindex("try {", 0, reads) and check.index("$json.talker_config") < check.rindex("} catch { return ")


def test_every_earlier_folder_is_remembered_before_the_first_one_moves():
    """One around the registered one is known only through that: a run that stopped while the inner one moved forgot it."""
    earlier = function(COMMON, "Remove-EarlierKits")
    assert earlier.index("Save-MoveOrder $MoveFrom") < earlier.index("Move-EarlierKitFolder -From $from")
    assert "if (Test-Path -LiteralPath $SettingsKey) { Save-MovedFrom (@($MoveFrom) + @(Get-MovedFrom)) }" in function(COMMON, "Save-MoveOrder")
    # and forgotten where there is nothing to move: it is gone, is the install folder itself, or is not the kit's
    move = function(COMMON, "Move-EarlierKitFolder")
    start = move[:move.index("Test-NoReparsePoint $src")]
    assert start.count("Set-MovedFrom $src $false; return $false }") == 2
    # but not when its drive is not there any more
    assert "if (-not (Test-Path -LiteralPath $src -PathType Container)) { if (& $driveThere) { Set-MovedFrom $src $false }; return $false }" in start


def test_what_is_in_use_is_taken_away_by_the_next_install():
    """What marks a folder as the kit's went with the rest, so the next install did not know the folder any more."""
    whole = function(COMMON, "Remove-MarkedFolder")
    assert whole.index("foreach ($turn in 'first', 'then', 'last')") < whole.index("elseif ($Marks -contains $_.Name) { 'last' }") < whole.index("if ($inUse.Count -and -not $ForGood) { break }") < whole.index("if ($inUse.Count) { throw ")
    # in an install folder the environment before its Python, and each in this order too
    assert "if ($_.Name -eq 'venv') { 0 } elseif ($_.Name -eq 'python') { 1 } else { 2 }" in whole
    assert "elseif ($entry.Name -in 'venv', 'python') { Remove-MarkedFolder $entry.FullName '.kafka-ok' -ForGood:$ForGood }" in whole
    # and half a Python does not pass for one
    assert "if ($_.Name -in 'python.exe', 'Scripts') { 'first' }" in whole
    # (and the player is told what to do about it)
    assert re.search(r"try \{ Remove-MarkedFolder \$privatePython \} catch \{ throw .*close what uses it.* run Install Kafka again", INSTALL)
    # held in place meanwhile, and in the end only an empty folder goes (or a link)
    assert whole.index("[KafkaKit.UserFile]::Hold($Folder)") < whole.index("Get-ChildItem") < whole.index("$held.Dispose()") < whole.index("[IO.Directory]::Delete($Folder, $false)")
    parts = function(COMMON, "Remove-KitParts")
    assert "if ($Again -and $inUse.Count -and $tells -contains $path) { continue }" in parts
    # and what says that python\ is the kit's stays with that
    assert "if ($inUse -contains (Join-Path $full 'python')) { Join-Path $full 'venv' }" in parts
    # the environment's own mark goes last too, also when it has moved to another drive
    assert "Remove-MarkedFolder $path '.kafka-ok' -ForGood:(-not $Again)" in parts and "Remove-MarkedFolder $Item '.kafka-ok'" in function(COMMON, "Move-KitItem")
    each = function(COMMON, "Get-KitParts")
    assert each.index("$go += Join-Path $Folder 'python'") < each.index("if (Test-KitsVenv $Folder) { $go += Join-Path $Folder 'venv' }") < each.index("$marks = ")
    move = function(COMMON, "Move-EarlierKitFolder")
    assert "$kitsLeft -notcontains (Join-Path $src $_)" in move
    # an uninstall has no next one: there everything goes that can
    assert "-Again" not in UNINSTALL


def test_another_programs_python_that_comes_along_is_set_aside():
    move = function(COMMON, "Move-EarlierKitFolder")
    assert move.index("$theirPython = (Test-TheirPython $src) -and (Get-VenvHome (Join-Path $dst 'venv'))") < move.index("$theirVenv = -not (Test-KitsVenv $src)") < move.index("[IO.Directory]::Move($src, $dst)") < move.index("$script:TheirPython = $theirPython\n")
    # (all of the kit's own that is left after a file in it was in use is in the new folder)
    assert "-and\n            @(Get-LostWith $python (Join-Path $dst 'python')).Count -gt 0\n" in move
    assert "if ($script:TheirPython -and (Test-Path -LiteralPath $privatePython)) { Move-Aside $privatePython" in INSTALL
    # asked before anything moves or goes
    earlier = function(COMMON, "Remove-EarlierKits")
    assert earlier.index("$script:TheirPython = Test-TheirPython $InstallDir") < earlier.index("Move-EarlierKitFolder -From $from") < earlier.index("Remove-KitCode")
    # and one where the kit's goes, before the environment is made to name that place
    assert move.index("$kitsVenvThere = Test-KitsVenv $dst") < move.index("Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $dst\n")
    assert move.index("if ($trusted) { Clear-VenvPlaces $src $dst $kitsVenvThere }") < move.index("foreach ($rel in $KitKeptItems")
    places = function(COMMON, "Clear-VenvPlaces")
    assert "if ($KitsVenv) { Remove-MarkedFolder $venv '.kafka-ok' } else { Move-Aside $venv $To " in places
    assert places.index("if (Test-TheirPython $To) {") < places.index("Move-Aside $there $To ") < places.index("Remove-MarkedFolder $there")


def test_whose_a_venv_is():
    """The kit left a folder it shared, with a file in use; then the other program made an environment of its own there."""
    kits = function(COMMON, "Test-KitsVenv")
    # (one without a pyvenv.cfg is what was left of the kit's, or was made by conda or an old virtualenv: those have a Python in them)
    left = "if (-not (& $has 'pyvenv.cfg')) { return ((& $has 'Scripts', 'Lib') -and -not (& $has 'python.exe', 'conda-meta', 'Lib\\os.py')) }"
    assert kits.index("if (& $has '.kafka-ok') { return $true }") < kits.index(left)
    # one that is not finished is the kit's when it was made from the installed kit's Python, or from the one beside it and nothing else is there
    own = kits.index('if ($installed -and $python -ieq "$installed\\python") { return $true }')
    assert own < kits.index("return ($python -ieq (Join-Path $Folder 'python') -and -not @(Get-OthersInside $Folder")
    # any other may be another program's beside other things, or where the kit has been: it is set aside, never deleted
    theirs = function(COMMON, "Test-TheirVenv")
    assert "-or (Test-KitsVenv $Folder)) { return $false }" in theirs
    assert "(-not (Test-KitProgram $Folder) -and @(Get-MovedFrom) -contains $Folder) -or @(Get-OthersInside $Folder" in theirs
    protect = function(COMMON, "Protect-InstallFolder")
    asked = protect.index("$theirs = @(if (Test-TheirPython $full) { 'python' }) + @(if (Test-TheirVenv $full) { 'venv' })")
    assert asked < protect.index("Remove-KitTree (Join-Path $full $code)") < protect.index("$late = @(Get-LinksInside $full)") < protect.index("foreach ($code in $theirs) { Move-Aside")
    code = function(COMMON, "Remove-KitCode")
    assert code.index("if ($dir -eq 'venv' -and (Test-TheirVenv $full)) { Move-Aside $path $full") < code.index("Remove-KitTree $path")
    assert "(Test-KitsVenv $Folder) -and (Get-VenvHome " in function(COMMON, "Test-TheirPython")


def test_an_environment_is_read_as_python_writes_it():
    """pyvenv.cfg is UTF-8 without a mark: read as anything else, a folder such as D:\\Spiele f\u00fcr mich is not found again."""
    for name, src in ("common.ps1", COMMON), ("get-kafka.ps1", text("get-kafka.ps1")):
        reads = [line for line in src.splitlines() if "Get-Content" in line and ("pyvenv.cfg" in line or "-LiteralPath $cfg" in line)]
        assert reads and all("-Encoding UTF8" in line for line in reads), name


def test_the_python_of_an_environment_is_looked_for_on_this_pc():
    """pyvenv.cfg names it. Only a path on a drive of this PC counts."""
    whole = function(COMMON, "Test-WholeVenv")
    assert "\"$home_\\\" -match '^[A-Za-z]:\\\\' -and (Test-Path -LiteralPath \"$home_\\python.exe\" -PathType Leaf)" in whole
    assert GET_KAFKA.index("if ($venvHome -notmatch '^[A-Za-z]:\\\\') { continue }") < GET_KAFKA.index("$lacks = @(") < GET_KAFKA.index('if (-not $lacks.Count) { $venvDir = $venv; break }')


def test_the_line_to_paste_stands_alone():
    """Once the installer has started, the app that began the download may be gone: the player gets the line itself, to copy as it is."""
    line = next(line for line in GET_KAFKA.splitlines() if line.lstrip().startswith("$afterThat = "))
    assert ":`n    irm https://raw.githubusercontent.com/$Repo/main/get-kafka.ps1 | iex\" }" in line
    stops = GET_KAFKA[GET_KAFKA.index(line) + len(line):]
    assert len(re.findall(r'\$afterThat"$', stops, re.M)) == 3 and stops.count("$afterThat") == 3   # nothing comes after it


def test_a_drive_that_is_not_there_stops_nothing():
    """Join-Path throws on one, and HKLM may name a folder on a drive that is not plugged in."""
    get = text("get-kafka.ps1")
    places = next(line for line in get.splitlines() if "GetValue('MovedFrom')" in line)
    assert '-and (Test-Path -LiteralPath "$_") })' in places
    assert "if ($InstallDir -and -not (Test-Path -LiteralPath $InstallDir)) { return '' }" in function(get, "Get-InstalledKitTag")
    assert 'Get-MovedFrom | Where-Object { Test-Path -LiteralPath "$_\\venv\\Scripts\\python.exe" }' in INSTALL
    assert "-or -not (Test-Path -LiteralPath ([IO.Path]::GetPathRoot($full)))) { return $new }" in function(COMMON, "Resolve-KitInstallDir")


def test_a_drive_that_is_unplugged_is_said():
    """The uninstall stopped at Join-Path, half way. The one-line installer got the whole kit without a word."""
    assert "Join-Path $installDir $name" not in UNINSTALL
    away = UNINSTALL.index("on a drive that is not there now")
    # what is in there may be the player's, and nothing remembers the folder after this
    assert "copy what is yours out of that folder" in UNINSTALL[away:away + 300]
    assert UNINSTALL.index("Removing the voice") < away < UNINSTALL.index("Remove-Item -LiteralPath $SettingsKey -Recurse")
    asked = GET_KAFKA.index("Go on without that drive?")
    assert GET_KAFKA.index("$gone = if ($hasVoice -and") < asked < GET_KAFKA.index("$fastUpdateMode = ")


def test_the_room_an_install_needs():
    """A small update wanted 7 GB, and half a copy that goes before anything comes counted as taken."""
    room = function(COMMON, "Get-RoomFor")
    assert "$SmallKit -and (& $has 'venv\\.kafka-ok') -and (& $has \"models\\$kitModel\\model.safetensors\")) { 1 }" in room and "Get-HalfCopies $InstallDir" in room
    # what the new folder lacks and one on another drive has is copied, and takes room: the player's own models by their size
    copied = room.index("$copied = [IO.Path]::GetPathRoot($from) -ine $drive")
    assert room.index("foreach ($from in $earlier) {") < copied < room.index("if ($kits) { $needs = [Math]::Max($needs, $kits + 2) }") < room.index("$needs += [Math]::Round($own / 1GB)")
    assert "$known -notcontains $_.Name" in room and "Test-WholeVenv (Join-Path $InstallDir 'venv')" in room
    # the window and the installer count it alike
    assert "Get-RoomFor $InstallDir (Test-SmallKit $Kit)" in INSTALL and "Get-RoomFor $cleanDir $smallKit" in UI


def test_the_environment_stays_with_its_python():
    """A file in python\\ was in use: the environment moved without it, named a Python that was not there, and was thrown away."""
    move = function(COMMON, "Move-EarlierKitFolder")
    stays = move.index("if ($rel -eq 'venv' -and $notMoved -contains $python -and $itsPython -ieq $python) {")
    assert move.index("foreach ($rel in $KitKeptItems") < stays < move.index("Move-KitItem $item $target")
    kept = COMMON[COMMON.index("$KitKeptItems = @("):].split("\n")[0]
    assert kept.index("'python'") < kept.index("'venv'")
    assert "if ($try -ge 5) { throw }; Start-Sleep" in function(COMMON, "Invoke-Again") and "Invoke-Again {" in function(COMMON, "Move-ByName")
    assert "Move-ByName $Item $Target" in function(COMMON, "Move-KitItem")
    # a copy to another drive that cannot take its place goes again: it may have gigabytes
    item = function(COMMON, "Move-KitItem")
    assert item.index("Copy-FolderWhole $Item $part; Move-ByName $part $Target") < item.index("Remove-KitTree $part } catch { }; throw $why")
    # the small update says that it goes on from there, and not that the full kit is needed
    assert INSTALL.index("The Python environment is still in $($still[0])") < INSTALL.index("could not be kept. $fullKitHow")


def test_an_environment_with_a_python_of_its_own_is_not_told():
    """D:\\Games\\Kafka TTS counted as a place in D:\\Games\\Kafka: its environment named a Python that never was, and went."""
    move = function(COMMON, "Move-EarlierKitFolder")
    told = move[move.index("$venvMoved = {"):move.index("$driveThere = {")]
    assert 'if ($In -notin $src, $dst -and -not (Test-VenvWaits $In "$src\\python")) { return }' in told
    waits = function(COMMON, "Test-VenvWaits")
    assert '(Test-Path -LiteralPath $venv) -and (Test-NoReparsePoint $venv) -and (Test-OnlyAdminsChange $Folder) -and (Get-VenvHome $venv).TrimEnd(\'\\\') -ieq $Python' in waits
    # nor is its Python left behind for one that the new folder has already
    places = function(COMMON, "Clear-VenvPlaces")
    assert places.index("(Test-VenvWaits $_ $python) -and (Test-WholeVenv ") < places.index("} elseif ($needed -or -not (Test-Path")
    # one that names the Python of a folder that moves as a whole is, wherever a run that stopped left it
    whole = move.index("[IO.Directory]::Move($src, $dst)")
    assert whole < move.index("& $tellVenvs\n", whole) < move.index("$script:TheirPython = $theirPython\n")


def test_get_kafka_asks_who_can_change_a_python_before_it_runs():
    get = text("get-kafka.ps1")
    trust = get.index("-not (Test-AdminsOnly $_ -InstallFolder:")
    refused = get.index("$hasVenvOk = $false", trust)
    probe = get.index("-c $probe @(@($pins.Keys) + $retired)")
    retired = get.index("foreach ($name in $retired) { if ($have[$name]) { $hasVenvOk = $false } }", probe)
    assert trust < refused < get.index("if ($hasVenvOk)", refused) < probe < retired


def test_an_install_that_stopped_is_not_the_installed_one():
    """Moved to another drive and closed half way: the new folder has no version yet, and the note said the kit is installed already."""
    get = text("get-kafka.ps1")
    assert get.index("$installedFile -Force -ErrorAction SilentlyContinue") < get.index("Set-Content -LiteralPath $installedFile -Value $tag")


def test_one_around_another_does_not_take_it_along():
    move = function(COMMON, "Move-EarlierKitFolder")
    assert move.index("$inside = @(@($dst) + @(Get-MovedFrom) | Where-Object { $_.StartsWith(") < move.index("-and -not $inside.Count -and") < move.index("[IO.Directory]::Move($src, $dst)")
    # HKLM names the new folder as soon as the old one has its name
    assert move.index("[IO.Directory]::Move($src, $dst)") < move.index("-Name 'InstallDir' -Value $dst }") < move.index("& $venvMoved $dst")


def test_what_an_install_writes_again_is_whole_at_every_moment():
    whole = function(COMMON, "Write-Whole")
    assert whole.index('[IO.File]::Delete("$Path.new")') < whole.index('WriteAllText("$Path.new"') < whole.index("Invoke-Again {") < whole.index('Replace("$Path.new", $Path, [NullString]::Value)')
    assert "Write-Whole $cfg" in function(COMMON, "Update-MovedVenv") and "Write-Whole $Path" in function(COMMON, "Write-StartServerCmd")


def test_another_programs_models_stay_with_it():
    """In a folder with another program in it, models, piper, refs and server may hold that program's things too."""
    move = function(COMMON, "Move-EarlierKitFolder")
    assert "$KitKeptItems + @(if ($kits) { Get-ExtrasInside $src 'server' })" in move
    link = move.index("if (-not $kits -and $rel -in 'models', 'piper', 'refs' -and (Test-LinkPath $item)) { $maybeTheirs += $item; continue }")
    # as a whole where the new folder has none, else (or when that fails: a file in one of them is in use) one by one
    single = move.index("if ($rel -in 'models', 'piper', 'refs', $SetAsideName -and -not (Test-LinkPath $item)) {")
    assert single < move.index("(Move-KitItem $item $target -ResetAcl:$wasOpen)) { $moved += $rel; continue }") < move.index("Get-ChildItem -LiteralPath $item")
    ours = move.index("-not $KitContent.ContainsKey(\"$rel\\$($one.Name)\") -and -not ($rel -eq 'models' -and $one.Name -match $ModelNames)")
    assert link < single < ours < move.index("Move-KitItem $one.FullName $oneTarget") < move.index("Move-KitItem $item $target -ResetAcl:$wasOpen -Placed $tell")
    assert "Copy over what is yours:\" $maybeTheirs" in move


def test_all_of_what_stays_behind_is_named_and_none_of_it_is_to_be_deleted():
    move = function(COMMON, "Move-EarlierKitFolder")
    assert move.count("Write-Left ") == 4 and "before you delete it by hand" not in COMMON
    said = function(COMMON, "Write-Left")
    assert "foreach ($name in $Names)" in said and "Join-Names" not in move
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
    assert "CreateShortcut" not in new and "Read-UserFile $file" in new and "Write-UserFile $place -Bytes" in new
    # one that leads to something else of the player's stays, and so does a folder on the desktop by the Start menu folder's name
    assert new.index("$said[0] -notmatch $kits") < new.index("Write-UserFile $place")
    folders = function(COMMON, "Get-KitShortcutFolders")
    assert folders.index("$all += Join-Path $f $name") < folders.index("Get-DesktopFolders $User")
    assert INSTALL.index("New-AppShortcut -InstallDir") < INSTALL.index("Update-DesktopShortcuts $User $InstallDir")
    # the box as it was, whoever starts the install; the window says what it has
    assert "(Find-El 'ChkTasks').IsChecked = ((Get-StartWithWindows) -ne 'off')" in UI
    assert "if ((Find-El 'ChkTasks').IsChecked) { '-StartWithWindows' } else { '-NoTask' }" in UI
    asked = INSTALL.index("if (-not $StartWithWindows -and (Get-StartWithWindows) -eq 'off') { $NoTask = $true }")
    kept = INSTALL.index("Save-StartWithWindows (-not $NoTask)")
    # a first install makes no settings key for it: get-kafka.ps1 takes the key for a finished install
    assert "if (-not (Test-Path -LiteralPath $SettingsKey)) { return }" in function(COMMON, "Save-StartWithWindows")
    assert asked < kept < INSTALL.index("Remove-EarlierKits -InstallDir") < INSTALL.index("Remove-ItemProperty -LiteralPath $SettingsKey -Name 'StartWithWindows'")


def test_get_kafka_deletes_only_its_own_folders():
    """KAFKA_KIT_DIR may be a folder the player keeps other things in (Downloads, say)."""
    src = code(GET_KAFKA)
    assert "-Filter 'download-kit-*'" in src and "-Filter 'unpacked-kit-*.txt'" in src and "-Filter 'download-*'" not in src
    drop = function(GET_KAFKA, "Remove-KitDir")
    assert drop.index("Assert-KitDir $Dir") < drop.index("Remove-Item -LiteralPath $Dir") and "Fail " in function(GET_KAFKA, "Assert-KitDir")
    # and it looks before it downloads
    assert src.index("Assert-KitDir $kitDir") < src.index("Remove-KitDir $kitDir")
    assert "Remove-Item -LiteralPath $kitDir" not in src and src.count("Remove-KitDir $kitDir") == 2
