"""Koaxia TTS is the name players see (owner, 2026-12-15): the exe, the install folder, the Start menu folder and
its shortcuts are renamed, and an update over an earlier kit (0.12.x, 0.13.x) moves its install folder, removes every
old exe, shortcut, Start menu folder and task, and keeps the voice models, the settings, lexicon edits, the player's
name and the SAPI voice. What players do not see keeps its name (registry keys, task names, the voice and its CLSID).

These read the scripts as text; install/tests/migration_checks.ps1 runs the PowerShell steps over a simulated 0.13.3
install on Windows.
"""

import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def text(rel):
    return (ROOT / rel).read_bytes().decode("ascii").replace("\r\n", "\n")


def function(src, name):
    m = re.search(rf"^function {re.escape(name)}\b.*?^}}$", src, re.S | re.M)
    assert m, f"function {name} not found"
    return m.group(0)


def code_only(src):
    """The lines without their comments: what the code does, not what it says."""
    return "\n".join(line.split(" #", 1)[0] for line in src.splitlines() if not line.lstrip().startswith("#"))


COMMON = text("install/common.ps1")
INSTALL = text("install/install.ps1")
INSTALLER_UI = text("install/installer-ui.ps1")
UNINSTALL = text("install/uninstall.ps1")
GET_KAFKA = text("get-kafka.ps1")


def test_the_new_names():
    assert "$AppExeName = 'Koaxia TTS.exe'" in COMMON
    assert "$AppShortcutName = 'Koaxia TTS.lnk'" in COMMON
    assert "$GuideShortcutName = 'Koaxia TTS guide.lnk'" in COMMON
    assert "$StartMenuFolderName = 'Koaxia TTS'" in COMMON
    assert "$DefaultInstallDirName = 'Koaxia TTS'" in COMMON
    assert "$ProjectName = 'Koaxia TTS'" in COMMON
    # the guide's Start menu entry by its new name
    assert "(Join-Path $programs $GuideShortcutName)" in INSTALL and "'Kafka voice guide.lnk'))" not in INSTALL


def test_the_old_names_are_kept_so_the_old_ones_are_found():
    assert "$AppImageNames = @('Koaxia TTS.exe', 'True Kafka TTS.exe', 'true_kafka_tts.exe')" in COMMON
    assert "$LegacyAppExeNames = @('True Kafka TTS.exe', 'true_kafka_tts.exe')" in COMMON
    assert "$LegacyInstallDirName = 'KafkaTTS'" in COMMON
    assert "$LegacyStartMenuFolderNames = @('Kafka voice')" in COMMON
    names = COMMON[COMMON.index("$KitShortcutNames = @("):]
    names = names[:names.index(")") + 1]
    for name in ("Koaxia TTS.lnk", "Koaxia TTS guide.lnk", "True Kafka TTS.lnk", "True Kafka Voice Studio.lnk",
                 "Kafka voice tray.lnk", "Kafka voice guide.lnk", "Test Kafka Voice.lnk", "Kafka Doctor.lnk"):
        assert f"'{name}'" in names, name


def test_what_players_do_not_see_keeps_its_name():
    assert "$TaskName = 'KafkaTTS Server'" in COMMON and "$TrayTaskName = 'KafkaTTS Tray'" in COMMON
    assert "$SettingsKey = 'HKLM:\\SOFTWARE\\KafkaTTS'" in COMMON
    assert "$Clsid = '{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}'" in COMMON
    assert "$AppUserModelId = 'TJX.TrueKafkaTTS.VoiceStudio'" in COMMON
    assert "$AppMutexName = 'Local\\KafkaTTS-App'" in COMMON
    assert "(Join-Path $env:LOCALAPPDATA 'KafkaTTS')" in COMMON
    assert "[string]$VoiceName = 'Spoken Players Kafka'" in INSTALL
    # the desktop icons are about the Kafka voice
    assert "@('Test Kafka Voice', " in INSTALL and "@('Kafka Doctor', " in INSTALL
    # the tasks' descriptions say the new name
    for fn in ("Register-ServerTask", "Register-StudioTrayTask", "Register-TrayTask"):
        assert "-Description 'Koaxia TTS: " in function(COMMON, fn), fn
    # the update zip and the kit folder keep their asset names
    assert "'KafkaTTS_update.zip'" in GET_KAFKA


def test_no_script_shows_the_old_name():
    for rel in ("install/install.ps1", "install/installer-ui.ps1", "install/uninstall.ps1", "install/doctor.ps1",
                "install/test-voice.ps1", "install/helper-ui.ps1", "install/download-ui.ps1", "get-kafka.ps1"):
        src = text(rel)
        assert "TRUE KAFKA TTS" not in src, rel
        for line in code_only(src).splitlines():
            # only the earlier kits' file names may stay (to find and remove them)
            assert "True Kafka TTS" not in line.replace("True Kafka TTS.exe", ""), f"{rel}: {line.strip()}"
    for line in code_only(COMMON).splitlines():
        assert "True Kafka TTS" not in line.replace("True Kafka TTS.exe", "").replace("True Kafka TTS.lnk", ""), line.strip()


def test_the_install_folder_resolves_to_koaxia_tts():
    resolve = function(COMMON, "Resolve-KitInstallDir")
    # an explicit -InstallDir wins; else the registered folder unless it is earlier kits' default
    assert resolve.index("if ($Requested -and $Requested.Trim())") < resolve.index("Get-RegValue $SettingsKey 'InstallDir'")
    assert "if (-not $registered) { return $new }" in resolve
    assert "$full -ieq (Get-LegacyDefaultInstallDir).TrimEnd('\\')" in resolve and "return $full" in resolve
    assert "function Get-DefaultInstallDir { return (Join-Path $env:ProgramFiles $DefaultInstallDirName) }" in COMMON
    assert "function Get-LegacyDefaultInstallDir { return (Join-Path $env:ProgramFiles $LegacyInstallDirName) }" in COMMON
    # install.ps1 and the installer window both use it; no script names the old folder as its default
    assert "$InstallDir = Resolve-KitInstallDir $InstallDir" in INSTALL
    assert "$InstallDir = Resolve-KitInstallDir $InstallDir" in INSTALLER_UI
    assert INSTALLER_UI.index('. "$PSScriptRoot\\common.ps1"') < INSTALLER_UI.index("Resolve-KitInstallDir $InstallDir")
    for src in (INSTALL, INSTALLER_UI, UNINSTALL):
        assert "Join-Path $env:ProgramFiles 'KafkaTTS'" not in src


def test_the_earlier_folder_moves_before_its_code_is_removed():
    earlier = function(COMMON, "Remove-EarlierKits")
    assert "[string[]]$MoveFrom = @()" in earlier
    # after every process and task of earlier kits is stopped (and refused if one is left), before Remove-KitCode
    move = earlier.index("Move-EarlierKitFolder -From $from -To $InstallDir")
    assert earlier.index("Remove-KitTasks") < move and earlier.index("Stop-KafkaServer") < move
    assert earlier.index("could not be ended") < move < earlier.index("Remove-KitCode $InstallDir")
    # install.ps1 passes the folders to move from (never the kit's own), after its checks
    assert "$moveFrom = @(Get-EarlierKitFolders $InstallDir" in INSTALL
    assert "Remove-EarlierKits -InstallDir $InstallDir -User $User -MoveFrom $moveFrom" in INSTALL
    assert INSTALL.index("[void](& $checkInstallDir)   # the folder as chosen") < INSTALL.index("$moveFrom = @(Get-EarlierKitFolders")
    # a bridge DLL in use in the folder that moves stops the install before anything changes
    assert "foreach ($dllFolder in @($InstallDir) + $moveFrom)" in INSTALL
    assert INSTALL.index("foreach ($dllFolder in") < INSTALL.index("Remove-EarlierKits -InstallDir")
    # a -Checkpoint (or reference clip) inside the folder that moved is found in the new folder
    after = INSTALL[INSTALL.index("Remove-EarlierKits -InstallDir"):]
    assert "foreach ($name in 'Checkpoint', 'RefAudio', 'RefText')" in after


def test_which_folders_move():
    found = function(COMMON, "Get-EarlierKitFolders")
    assert "Get-RegValue $SettingsKey 'InstallDir'" in found and "(Get-LegacyDefaultInstallDir)" in found
    assert "Test-KitFolder $full" in found and "GetPathRoot" in found
    # the same folder never, but one inside the other may move: a player chose a folder in the one it is in now
    assert "if ($full -ieq $to -or $found -contains $full) { continue }" in found and "StartsWith" not in found
    # the newest first, then in the order they were remembered: what the first one brings stays
    assert "@($registered, $around) + @(Get-MovedFrom) + @(Get-LegacyDefaultInstallDir)" in found
    assert "if ($folder -and $list -notcontains $folder) { $list += $folder }" in function(COMMON, "Save-MovedFrom")
    assert "Save-MovedFrom (@(Get-MovedFrom) + $Folder)" in function(COMMON, "Set-MovedFrom")
    # and one that a move to another drive was stopped in, or could not take something from
    assert "@(Get-MovedFrom)" in found
    kit = function(COMMON, "Test-KitFolder")
    for mark in ("'kafka_sapi.dll'", "'kit-version.txt'", "'kafka_server.py'", "Test-NoReparsePoint $kitServer"):
        assert mark in kit
    assert "$kitHere = Test-KitFolder $full" in function(COMMON, "Remove-KitCode")


def test_the_move_is_safe():
    move = function(COMMON, "Move-EarlierKitFolder")
    code = code_only(move)
    # only the kit's folder, no link on the way, into a folder the installer may install into
    assert code.index("Test-KitFolder $src") < code.index("[IO.Directory]::Move($src, $dst)")
    assert code.index("Test-NoReparsePoint $src") < code.index("[IO.Directory]::Move($src, $dst)")
    assert code.index("Get-InstallFolderProblem $dst") < code.index("[IO.Directory]::Move($src, $dst)")
    # one rename when the new folder is not there; else what it lacks, model by model, and code only from a folder
    # users cannot change
    assert "-not (Test-Path -LiteralPath $dst) -and $trusted" in code
    assert "$KitKeptItems" in code and "($rel -eq 'venv' -or $rel -eq 'python') -and -not $trusted" in code
    for item in ("'models'", "'piper'", "'refs'", "'python'", "'venv'", "'server\\lexicon.txt'", "'server\\lexicon.default.txt'"):
        assert item in COMMON[COMMON.index("$KitKeptItems = @("):].split("\n")[0], item
    # what is left goes only through Remove-MarkedFolder (Remove-KitTree, never following a link), and only when everything moved
    assert "Remove-MarkedFolder $src $KitMarks" in code and "Remove-KitTree" not in code and "Remove-Item" not in code
    assert code.index("if ($notMoved.Count)") < code.index("Remove-MarkedFolder $src $KitMarks")
    # anything that is not the kit's, a folder or a file at its root, keeps the old folder
    assert "$others = @(Get-OthersInside $src) + " in code
    others = code_only(function(COMMON, "Get-OthersInside"))
    assert "$KitFolderNames -notcontains " in others and "-not (Test-KitName $_.Name $KitFileNames)" in others
    assert code.index("if ($kits -and -not $around -and -not $others.Count) {") < code.index("Remove-MarkedFolder $src $KitMarks") < code.index("Remove-KitParts $src")
    # it never throws: every step is caught and said
    assert move.count("Write-Warning") >= 5 and "throw" not in code
    # the venv and the voice follow; InstallDir is the new folder at once
    assert "Update-MovedVenv $venv $src $dst" in code
    assert "HKLM:\\SOFTWARE\\Classes\\CLSID\\$Clsid\\InprocServer32" in code and "$dll -ieq (Join-Path $src 'kafka_sapi.dll')" in code
    assert "Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $dst" in code
    item = code_only(function(COMMON, "Move-KitItem"))
    assert "Move-ByName $Item $Target" in item and "throw" in item
    # to another drive: copied whole beside its place, put there, and only then removed; never moved file by file
    assert item.index("Copy-FolderWhole $Item $part") < item.index("Move-ByName $part $Target") < item.index("Remove-MarkedFolder $Item")
    assert "return $false" in item  # a failure is said and returned, not thrown


def test_the_venv_is_pointed_at_the_new_folder():
    venv = function(COMMON, "Update-MovedVenv")
    assert "(?:home|executable|command)" in venv and "IgnoreCase" in venv
    # only a value that starts with the old folder; a Python installed elsewhere on the PC stays
    assert "$first.Success -and $first.Index -eq 0" in venv
    assert "$old = $From.TrimEnd('\\')" in venv and "[regex]::Escape($old)" in venv
    # pyvenv.cfg is written as UTF-8 without a byte-order mark
    assert "New-Object Text.UTF8Encoding($false)" in venv


def moved_cfg(cfg: dict[str, str], old: str, new: str) -> dict[str, str]:
    """What Update-MovedVenv makes of pyvenv.cfg's values: its pattern, built as it builds it."""
    longer = len(new) > len(old) and new.lower().startswith(old.lower())
    there = "(?!" + re.escape(new[len(old):]) + r"(?:\\|$))" if longer else ""
    inside = re.compile(r"(?:^|(?<=\s))" + re.escape(old) + there + r"(?=\\|\s|$)", re.I)
    return {k: inside.sub(lambda _: new, v) if inside.match(v) else v for k, v in cfg.items()}


def test_pyvenv_rewrite_pattern():
    """The pattern Update-MovedVenv builds, run on a pyvenv.cfg as an earlier full kit leaves it."""
    old, new = r"C:\Program Files\KafkaTTS", r"C:\Program Files\Koaxia TTS"
    cfg = {
        "home": r"c:\program files\kafkatts\python",
        "executable": r"C:\Program Files\KafkaTTS\python\python.exe",
        "command": r"C:\Program Files\KafkaTTS\python\python.exe -m venv C:\Program Files\KafkaTTS\venv",
        "other": r"C:\Program Files\KafkaTTS2\python",
    }
    out = moved_cfg(cfg, old, new)
    assert out["home"] == new + r"\python"
    assert out["executable"] == new + r"\python\python.exe"
    assert out["command"] == new + r"\python\python.exe -m venv " + new + r"\venv"
    assert out["other"] == cfg["other"]
    # PowerShell's ($Matches) take the line apart the same way
    venv = function(COMMON, "Update-MovedVenv")
    assert "'^(\\s*(?:home|executable|command)\\s*=\\s*)(.*)$'" in venv
    assert "'(?:^|(?<=\\s))' + [regex]::Escape($old) + $there + '(?=\\\\|\\s|$)'" in venv


def test_a_venv_moved_into_a_folder_inside_the_old_one_is_not_moved_twice():
    """A player may choose a folder inside the one the kit is in. The environment is asked about when its Python has moved and
    again when it has itself (0.13.6 then made Koaxia TTS\\Koaxia TTS\\python of it, which is not there)."""
    old, new = r"C:\Program Files\KafkaTTS", r"C:\Program Files\KafkaTTS\Koaxia TTS"
    at = lambda folder: {"home": folder + r"\python", "command": folder + r"\python\python.exe -m venv " + folder + r"\venv"}
    once = moved_cfg(at(old), old, new)
    assert once == at(new)
    assert moved_cfg(once, old, new) == once
    assert moved_cfg({"home": old + r"\Koaxia TTS 2\python"}, old, new) == {"home": new + r"\Koaxia TTS 2\python"}
    assert moved_cfg(at(new), new, old) == at(old)  # and out of it, into the one around it
    # Beside it, by a name that goes on after a space, which ends a path here too
    short, long = r"D:\Koaxia", r"D:\Koaxia TTS"
    assert moved_cfg(at(short), short, long) == at(long) == moved_cfg(at(long), short, long)
    assert moved_cfg(at(long), long, short) == at(short)
    venv = function(COMMON, "Update-MovedVenv")
    assert "if ($new.Length -gt $old.Length -and $new.StartsWith($old, [StringComparison]::OrdinalIgnoreCase))" in venv
    assert "'(?!' + [regex]::Escape($new.Substring($old.Length)) + '(?:\\\\|$))'" in venv


def test_old_exes_shortcuts_and_start_menu_folders_go():
    code = function(COMMON, "Remove-KitCode")
    assert "foreach ($name in $LegacyAppExeNames)" in code and "if ($kitHere)" in code
    # the first old exe takes today's name when that is missing (a kit without an app keeps the installed one)
    assert "Move-Item -LiteralPath $old -Destination $appHere" in code and "Remove-Item -LiteralPath $old -Force" in code
    folders = function(COMMON, "Get-KitShortcutFolders")
    assert "foreach ($name in @($StartMenuFolderName) + $LegacyStartMenuFolderNames)" in folders
    shortcuts = function(COMMON, "Remove-KitShortcuts")
    assert "(@($StartMenuFolderName) + $LegacyStartMenuFolderNames) -contains (Split-Path $folder -Leaf)" in shortcuts
    # the app is found by every name it had
    assert "$AppImageNames -contains" in function(COMMON, "Get-VoiceStudioProcesses")
    start = function(COMMON, "Start-VoiceStudio")
    assert "[string[]]$InstallDir" in start and "@($AppExeName) + $LegacyAppExeNames" in start


def test_uninstall_removes_both_names_both_folders_and_the_old_install_folder():
    assert "foreach ($name in @($AppExeName) + $LegacyAppExeNames)" in UNINSTALL
    # the Start menu folders go with the shortcuts in them, when nothing else is in there
    assert "Remove-KitShortcuts $player" in UNINSTALL and "CommonPrograms" not in UNINSTALL
    # the default of earlier kits, and any folder a move left something in
    loop = UNINSTALL[UNINSTALL.index("foreach ($earlierDir in @(@(Get-LegacyDefaultInstallDir) + $movedFrom | Select-Object -Unique)) {"):]
    loop = loop[:loop.index("Remove-InstallerData")]
    assert "$KeepFiles -or -not (Test-KitFolder $earlierDir)" in loop and "Test-NoReparsePoint $earlierDir" in loop
    assert "Remove-KitTree $earlierDir" in loop and "Remove-Item" not in loop


def test_the_installer_window_counts_the_folder_that_moves():
    assert "[string]$InstallDir = ''," in INSTALLER_UI
    assert "Get-EarlierKitFolders $Folder" in INSTALLER_UI
    dir_ui = function(INSTALLER_UI, "Update-DirTelemetry")
    assert "Get-EarlierInstalls $cleanDir" in dir_ui and "$earlier.Count -gt 0" in dir_ui
    # a fast update keeps the venv that moves with the folder
    assert "@($script:finalDir) + @(Get-EarlierInstalls $script:finalDir)" in INSTALLER_UI
    # a folder picked in the dialog gets the new name
    assert "Join-Path $picked $DefaultInstallDirName" in INSTALLER_UI


def test_get_kafka_chooses_the_installer_engine():
    engine = function(GET_KAFKA.replace("\n    function ", "\nfunction "), "Get-InstallerEngine")
    # HKCU first, then HKLM (the first one set wins); rust in any case and trimmed; else the PowerShell installer
    assert "foreach ($key in 'HKCU:\\SOFTWARE\\KafkaTTS', $SettingsKey)" in engine
    assert "-Name 'InstallerEngine'" in engine and ".Trim()" in engine and "break" in engine
    assert "if ($said -ieq 'rust') { return 'rust' }" in engine and "return 'ps'" in engine
    # only a test run may set it from the environment
    assert "if ($TestRun -and $env:KAFKA_INSTALLER_ENGINE)" in engine
    assert "$SettingsKey = if ($TestRun -and $env:KAFKA_KIT_SETTINGS_KEY)" in GET_KAFKA


def test_get_kafka_runs_the_rust_installer_with_install_and_kit():
    assert "$RustInstallerExe = 'app\\Koaxia TTS.exe'" in GET_KAFKA and "$RustInstallerCancelled = 3" in GET_KAFKA
    step = GET_KAFKA[GET_KAFKA.index("$rustExe = Join-Path $kitFolder $RustInstallerExe"):GET_KAFKA.index("Set-Content -LiteralPath $installedFile")]
    assert "$rustArgs = @('--install', '--kit', \"`\"$kitFolder`\"\")" in step
    assert "if ($fastUpdateMode) { $rustArgs += '--fast-update' }" in step
    assert "if ($Unattended) { $rustArgs += '--yes' }" in step
    assert "Start-Process -FilePath $rustExe -Verb RunAs -Wait -PassThru -ArgumentList $rustArgs" in step
    # 3: cancelled before it began; anything else but 0 failed, with the log named
    assert "if ($run.ExitCode -eq $RustInstallerCancelled)" in step and "cancelled before starting" in step
    # 5: the small update cannot keep the Python environment there: once more, with the full kit (never a third time)
    assert "$RustInstallerNeedsFullKit = 5" in GET_KAFKA
    again = step[step.index("$run.ExitCode -eq $RustInstallerNeedsFullKit -and $fastUpdateMode"):step.index("if ($run.ExitCode -ne 0)")]
    assert again.index("$env:KAFKA_FULL_KIT = '1'") < again.index("& $MyInvocation.MyCommand.ScriptBlock") < again.index("return")
    assert "($env:KAFKA_FULL_KIT -ne '1')" in GET_KAFKA
    assert "check the installer log ($liveLog)" in step
    assert "$liveLog = Join-Path $instLogRoot 'install-live.log'" in GET_KAFKA
    # no exe in the kit: the PowerShell installer, said so
    assert "if (Test-Path -LiteralPath $rustExe -PathType Leaf) { $useRust = $true }" in step
    assert "the PowerShell installer installs it" in step
    # the PowerShell installer stays the default and unchanged
    ps = step[step.index("} else {"):]
    assert "installer-ui.ps1" in GET_KAFKA and "$uiArgs += '-FastUpdate'" in ps and "-SkipPython -Yes" in ps


def test_get_kafka_stays_plain_ascii_without_a_bom():
    # What GitHub serves is the committed file: a Windows checkout may have turned its line ends into CRLF
    try:
        raw = subprocess.run(["git", "-C", str(ROOT), "cat-file", "-p", "HEAD:get-kafka.ps1"], capture_output=True,
                             check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        raw = (ROOT / "get-kafka.ps1").read_bytes().replace(b"\r\n", b"\n")
    raw.decode("ascii")
    assert not raw.startswith(b"\xef\xbb\xbf") and b"\r" not in raw


def test_migration_checks_cover_the_move():
    checks = text("install/tests/migration_checks.ps1")
    assert "[ValidateSet('ps', 'rust')]" in checks
    for what in ("Resolve-KitInstallDir", "Get-EarlierKitFolders", "Remove-EarlierKits", "-MoveFrom", "Install-AppExe",
                 "New-AppShortcut", "Register-StudioTrayTask", "Register-ServerTask", "True Kafka TTS.exe",
                 "'Kafka voice'", "Kafka voice guide.lnk", "InprocServer32", "pyvenv.cfg", "PlayerName", "lexicon.txt",
                 "Set-StrictMode -Version 2"):
        assert what in checks, what
    # the real HKLM InstallDir is put back however the run ends
    assert checks.index("$savedInstallDir = Get-RegValue $SettingsKey 'InstallDir'") < checks.index("try {")
    assert "} finally {" in checks and "$savedInstallDir" in checks[checks.index("} finally {"):]
