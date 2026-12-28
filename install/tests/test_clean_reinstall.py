"""Alpha 0.13.0's installer does a clean reinstall and installs the Rust app (Koaxia TTS.exe since 0.14).

Owner's decisions (docs/PHASE2_DECISIONS.md, docs/PHASE2_PLAN.md C6): before installing, everything earlier kits left
is found by task name, process command line and shortcut name, never by paths an old kit wrote, and removed; the
voice models (whatever engines), the player's settings, server\\lexicon.txt and the logs stay. These read the scripts as
text; install/tests/reinstall_checks.ps1 runs the same functions over a simulated 0.12.2 install on Windows CI.
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def text(rel):
    return (ROOT / rel).read_bytes().decode("ascii").replace("\r\n", "\n")


def function(src, name):
    m = re.search(rf"^function {re.escape(name)}\b.*?^}}$", src, re.S | re.M)
    assert m, f"function {name} not found"
    return m.group(0)


COMMON = text("install/common.ps1")
INSTALL = text("install/install.ps1")
UNINSTALL = text("install/uninstall.ps1")
CLEAN_FUNCTIONS = ["Remove-EarlierKits", "Remove-KitTasks", "Remove-KitShortcuts", "Get-KitShortcutFolders",
                   "Remove-KitVoiceRegistration", "Remove-KitCode", "Test-KeptVenv", "Remove-KitTree", "Test-NoReparsePoint", "Test-LinkPath", "Get-ReparseTag"]
CLEAN = "\n".join(function(COMMON, n) for n in CLEAN_FUNCTIONS)
# The same without comments: what the code does, not what it says.
CLEAN_CODE = "\n".join(line.split(" #", 1)[0] for line in CLEAN.splitlines() if not line.lstrip().startswith("#"))


def test_the_clean_reinstall_runs_before_anything_is_copied():
    step2 = INSTALL[INSTALL.index("# ---- 2. Files"):INSTALL.index("# ---- 3. Python")]
    clean = step2.index("Remove-EarlierKits -InstallDir $InstallDir -User $User")
    # after the kit's own DLL is checked (a damaged kit stops before anything is removed), before any copy
    assert step2.index("Get-FileHash -LiteralPath $dll") < clean
    assert clean < step2.index("Copy-Item")
    # and after every check that can stop the install (step 0: kit, disk, GPU, WoW running)
    assert INSTALL.index("while (Test-WowRunning)") < INSTALL.index("Remove-EarlierKits")


def test_the_app_is_closed_politely_first():
    earlier = function(COMMON, "Remove-EarlierKits")
    assert earlier.index("Stop-VoiceStudio") < earlier.index("Remove-KitTasks") < earlier.index("Stop-KafkaServer")
    stop = function(COMMON, "Stop-VoiceStudio")
    # the exit event first (the app closes, leaving no quit flag), then its window, then it is ended
    assert stop.index("TryOpenExisting($AppExitEventName") < stop.index("CloseMainWindow") < stop.index("Terminate")
    assert "$AppExitEventName = 'Local\\KafkaTTS-App-Exit'" in COMMON


def test_leftovers_are_found_by_task_name_command_line_and_shortcut_name_never_by_old_paths():
    # no registry value an earlier kit wrote (its paths) decides what is removed
    for value in ("'InstallDir'", "'ServerPythonw'", "'ServerDir'", "'ServerArgs'", "'Checkpoint'", "StartCommand"):
        assert value not in CLEAN, value
    tasks = function(COMMON, "Remove-KitTasks")
    assert "foreach ($name in $TaskName, $TrayTaskName, $VoiceTestTaskName)" in tasks and "Unregister-ScheduledTask -TaskName $name" in tasks
    # an old task's folder is only named in a warning, never removed
    earlier = function(COMMON, "Remove-EarlierKits")
    assert "Write-Left \"an earlier Koaxia TTS ran from" in earlier
    assert "Remove-KitCode $InstallDir" in earlier and earlier.count("Remove-KitCode") == 1
    # every shortcut any kit made, by name
    for name in ("Koaxia TTS.lnk", "Koaxia TTS guide.lnk", "True Kafka TTS.lnk", "True Kafka Voice Studio.lnk",
                 "Kafka voice tray.lnk", "Kafka voice guide.lnk", "Test Kafka Voice.lnk", "Kafka Doctor.lnk"):
        assert f"'{name}'" in COMMON[COMMON.index("$KitShortcutNames"):], name


def test_processes_are_matched_by_program_and_script_name_as_a_whole_word():
    match = function(COMMON, "Test-CommandLineNames")
    assert "[regex]::Escape($File)" in match
    pattern = r"""(?i)(^|[\\/"' ])helper-ui\.ps1(["' ]|$)"""
    lines = {
        r'powershell.exe -STA -File "C:\Program Files\KafkaTTS\helper-ui.ps1" -StartMinimized': True,
        "powershell -Command Start-Sleep -Seconds 60 # helper-ui.ps1": True,
        r'"C:\x\venv\Scripts\pythonw.exe" helper-ui.ps1': True,
        r"notepad.exe C:\notes\my-helper-ui.ps1": False,
        r"powershell -File C:\x\helper-ui.ps1.bak": False,
    }
    for line, want in lines.items():
        assert bool(re.search(pattern, line)) == want, line
    # helper-ui.ps1 only under Windows PowerShell or pwsh, the Python scripts only under Python, the exe by name
    tray = function(COMMON, "Get-TrayProcesses")
    assert "($PowerShellImageNames -contains \"$($_.Name)\") -and (Test-CommandLineNames" in tray
    assert "$PowerShellImageNames = @('powershell.exe', 'pwsh.exe')" in COMMON  # not the ISE
    assert "$_.Name -like 'python*' -and (Test-CommandLineNames \"$($_.CommandLine)\" 'kafka_tray.py')" in tray
    app = function(COMMON, "Get-VoiceStudioProcesses")
    assert "$AppImageNames -contains \"$($_.Name)\"" in app and "$_.ProcessId -ne $PID" in app
    assert "$AppImageNames = @('Koaxia TTS.exe', 'True Kafka TTS.exe', 'true_kafka_tts.exe')" in COMMON


def test_what_is_kept():
    code = function(COMMON, "Remove-KitCode")
    assert "foreach ($dir in 'install', 'venv', 'server')" in code
    # in server\\ only what a kit put there goes, by name: not the lexicon, voice engines or anything else (test_keep_files.py)
    assert "$KitServerKept -notcontains $_.Name" in code and "$children | Where-Object { Test-KitName $_.Name $KitServerNames }" in code
    for kept in ("models", "piper", "refs", "python"):
        assert f"'{kept}'" not in code
    # the logs folder: only the quit flag and the restarts record go
    earlier = function(COMMON, "Remove-EarlierKits")
    assert "Clear-AppQuitFlag -User $User" in earlier and "Clear-LoadTries -User $User" in earlier
    assert "Get-LogDir" not in CLEAN and "KafkaTTS\\models" not in CLEAN
    # the player's settings: no registry key of the player's is removed
    assert "HKCU" not in CLEAN and "$SettingsKey" not in CLEAN
    # a whole venv stays (a fast update reuses it; its processes were ended by command line); a half-made one goes
    kept = function(COMMON, "Test-KeptVenv")
    whole = function(COMMON, "Test-WholeVenv")
    assert "if (-not (Test-WholeVenv $Venv)) { return $false }" in kept and "Get-VenvHome $Venv" in whole
    assert "'.kafka-ok', 'Scripts\\python.exe', 'Scripts\\pythonw.exe'" in whole
    # read from its files: nothing of it runs before the folder is known to be administrators' (test_elevated_runs.py)
    assert "$have = Get-VenvPackages $Venv" in kept and "$have[$name] -ne $VenvPins[$name]" in kept


def _pins(src, var):
    m = re.search(var + r" = \[ordered\]@\{(.*?)\}", src)
    assert m, var
    return dict(re.findall(r"'([^']+)' = '([^']+)'", m.group(1)))


def test_the_venv_pins_agree_with_the_kit_lock_and_get_kafka():
    """owner, 2026-12-14: a venv is kept only when it matches 0.13.0's pinned packages; get-kafka.ps1 takes the
    fast update only then (else the full kit)."""
    common = _pins(COMMON, r"\$VenvPins")
    get_kafka = _pins(text("get-kafka.ps1"), r"\$pins")
    assert common == get_kafka and set(common) >= {"torch", "torchaudio", "faster-qwen3-tts", "piper-tts", "qwen-tts-hf"}
    assert common["qwen-tts-hf"] == "0.1.1.post1+koaxia.1"
    assert common["accelerate"] == "1.12.0+koaxia.1"
    lock = dict(line.split("==", 1) for line in text("tools/kit-inputs/requirements-lock.txt").splitlines()
                if "==" in line and not line.startswith("#"))
    for name, version in common.items():
        assert lock.get(name, "").split()[0] == version, name
    # get-kafka.ps1 asks the venv's own Python (it runs as the player), so no double quote may be in that code
    probe = re.search(r"^\s*\$probe = '(.*)'$", text("get-kafka.ps1"), re.M).group(1)
    assert "importlib.metadata" in probe and '"' not in probe


def test_retired_packages_cannot_survive_a_fast_update():
    def ps_names(src, var):
        return set(re.findall(r"'([^']+)'", re.search(var + r" = @\((.*?)\)", src).group(1)))
    retired = ps_names(COMMON, r"\$VenvRetired")
    assert retired == ps_names(text("get-kafka.ps1"), r"\$retired")
    rust = text("app/core/src/install/names.rs")
    assert retired == set(re.findall(r'"([^"]+)"', re.search(r"pub const VENV_RETIRED:.*?= \[(.*?)\];", rust, re.S).group(1)))
    assert {"pillow", "pystray", "gradio", "orjson"} <= retired
    assert not retired.intersection(line.split("==", 1)[0] for line in text("tools/kit-inputs/requirements-lock.txt").splitlines())
    assert "$have.ContainsKey($name)" in function(COMMON, "Test-KeptVenv")
    assert "$probe @(@($pins.Keys) + $retired)" in text("get-kafka.ps1")
    assert "rules::retired_package(&have)" in text("app/core/src/win/install/python.rs")


def test_code_is_removed_only_when_it_is_the_kits_and_never_through_a_junction():
    code = function(COMMON, "Remove-KitCode")
    assert "'install' = @('install.ps1', 'common.ps1')" in code and "'server'  = @('kafka_server.py')" in code
    assert "'venv'    = @('pyvenv.cfg')" in code and "does not look like the kit's" in code
    assert "GetPathRoot" in code  # never a drive's root
    tree = function(COMMON, "Remove-KitTree")
    assert "Test-LinkPath $item.FullName" in tree and "rmdir /s /q" in tree
    # a link standing in for a code folder is left alone; a venv counts only beside the kit's files
    assert "if (-not (Test-NoReparsePoint $path)) { Write-Warning" in code
    assert "$kitHere" in code and "'.kafka-ok'" in code
    assert "Remove-Item -LiteralPath $path -Recurse" not in code
    # install.ps1 refuses a drive's root, and a DLL in use, before anything changes
    assert INSTALL.index("is a drive's root") < INSTALL.index("Remove-EarlierKits")
    assert INSTALL.index("kafka_sapi.dll is in use") < INSTALL.index("Remove-EarlierKits -InstallDir")


def test_no_fixed_set_of_engines():
    # owner, 2026-12-14: the clean reinstall keeps and reads whatever engines and models are there
    for engine in ("Qwen", "LuxTTS", "Lux", "Piper", "SoVITS"):
        assert engine.lower() not in CLEAN_CODE.lower(), engine


def test_the_voice_registration_is_made_fresh():
    reg = function(COMMON, "Remove-KitVoiceRegistration")
    assert "if (\"$($token.GetValue('CLSID'))\" -ne $Clsid) { continue }" in reg  # only tokens that name the bridge
    assert "Copy-RegistryKey -From $backup -To $path" in reg   # the voicepack's voice is put back meanwhile
    # made fresh just before it is written again, so an install stopped earlier still leaves WoW a voice
    step5 = INSTALL[INSTALL.index("# ---- 5. The COM class"):]
    assert step5.index("Remove-KitVoiceRegistration") < step5.index("Set-ItemProperty $token -Name 'CLSID' -Value $Clsid")
    assert "Remove-KitVoiceRegistration" not in function(COMMON, "Remove-EarlierKits").split("#")[0]


def test_no_task_keeps_the_server_task():
    # -NoTask leaves out only the app's logon task: the server task (no trigger) is what start-server.cmd runs
    step4 = INSTALL[INSTALL.index("Write-GlitchStep 4 7"):INSTALL.index("# ---- 5. The COM class")]
    register = step4.index("Register-ServerTask -Task $TaskName")
    assert register < step4.index("if (-not $NoTask)")


def test_the_exe_is_installed_signed_and_started_minimized():
    assert "$appExe = Install-AppExe -Kit $Kit -InstallDir $InstallDir" in INSTALL
    assert 'Join-Path $Kit "app\\$AppExeName"' in function(COMMON, "Install-AppExe")
    sign = INSTALL[INSTALL.index("$scriptsToSign = "):INSTALL.index("$thumbprint = Protect-BridgeDll")]
    assert "if ($appExe) { $scriptsToSign += $appExe }" in sign
    assert "-AdditionalPaths $scriptsToSign" in INSTALL
    studio = function(COMMON, "Register-StudioTrayTask")
    assert "-Argument '--minimized'" in studio and "New-ScheduledTaskTrigger -AtLogOn -User $User" in studio
    assert "Repetition" not in COMMON and "-Once" not in function(COMMON, "Register-ServerTask")
    assert "$AppUserModelId = 'TJX.TrueKafkaTTS.VoiceStudio'" in COMMON
    host = text("app/shell/src/host.rs")
    assert 'APP_USER_MODEL_ID: &str = "TJX.TrueKafkaTTS.VoiceStudio"' in host


def test_nothing_registers_or_starts_helper_ui():
    # helper-ui.ps1 is copied into the install folder and signed (the fallback until the owner's live checks pass),
    # never registered or started
    for rel in ("install/install.ps1", "install/installer-ui.ps1", "install/common.ps1"):
        src = text(rel)
        assert not re.search(r"Join-Path[^\n]*'helper-ui\.ps1'\)?\s*$", src, re.M), rel
        for line in src.splitlines():
            if "helper-ui.ps1" in line and not line.lstrip().startswith("#"):
                assert not re.search(r"Start-Process|-File|Register-|New-ScheduledTaskAction|TargetPath", line), f"{rel}: {line.strip()}"
    assert "$studioPs1" not in INSTALL
    start = function(COMMON, "Start-VoiceStudio")
    assert "helper-ui.ps1" not in start and "$AppExeName" in start


def test_stop_and_start_find_the_exe():
    assert "Get-VoiceStudioProcesses" in function(COMMON, "Stop-VoiceStudio")
    wait = INSTALL[INSTALL.index("Register-StudioTrayTask -Task"):INSTALL.index("# ---- 7.")]
    assert "Get-VoiceStudioProcesses" in wait and "Get-TrayProcesses" not in wait


def test_webview2_is_checked_and_its_setup_offered():
    check = function(COMMON, "Test-WebView2Runtime")
    assert "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" in COMMON and "'pv'" in check and "WOW6432Node" in check
    # its setup is Microsoft's, checked before it runs (test_elevated_runs.py)
    assert "Invoke-Setup $WebView2Bootstrapper 'MicrosoftEdgeWebview2Setup.exe' 'Microsoft Corporation'" in function(COMMON, "Install-WebView2Runtime")
    assert "https://go.microsoft.com/fwlink/p/?LinkId=2124703" in COMMON
    # interactive: asked; never a silent failure
    web = INSTALL[INSTALL.index("if (Test-WebView2Runtime)"):]
    assert "Read-GlitchChoice 'Download and install it now? (Y/N)'" in web and "Write-Warning" in web


def test_uninstall_removes_the_exe_its_shortcut_and_its_task():
    assert "Remove-KitTasks" in UNINSTALL and "Remove-KitShortcuts" in UNINSTALL
    assert "foreach ($name in @($AppExeName) + $LegacyAppExeNames)" in UNINSTALL and '"$installDir\\$name"' in UNINSTALL
    # before -KeepFiles decides about the rest of the folder
    assert UNINSTALL.index("$AppExeName") < UNINSTALL.index("if (-not $KeepFiles")


def test_reinstall_checks_run_in_windows_ci():
    app_yml = text(".github/workflows/app.yml")
    assert "install/tests/reinstall_checks.ps1" in app_yml
    checks = text("install/tests/reinstall_checks.ps1")
    for what in ("Remove-EarlierKits", "RepetitionInterval", "kafka_tray.py", "helper-ui.ps1", "models",
                 "Kafka voice tray.lnk", "Get-ShortcutAppId", "uninstall.ps1"):
        assert what in checks, what


def test_shortcuts_in_the_players_folders_are_never_removed_through_a_link():
    # the installer runs elevated; the player's Desktop and Start menu are theirs to write
    shortcuts = function(COMMON, "Remove-KitShortcuts")
    assert "(Remove-UserFile $lnk)" in shortcuts and "Remove-UserFile $folder" in shortcuts
    # by a handle to the file itself, checked to be where its path says, and removed through that same handle
    code = COMMON[COMMON.index("public static class UserFile"):COMMON.index("function Remove-UserFile")]
    delete = code[code.index("public static bool Delete("):code.index("public static bool Write(")]
    assert "0x02200000" in code and "GetFinalPathNameByHandleW" in code and "return IsAt(h, full) && Drop(h);" in delete
    assert "File.Delete" not in code
    assert "Test-LinkPath $at" in function(COMMON, "Test-NoReparsePoint")
    # junctions, mount points and symbolic links (name surrogates), not OneDrive's placeholders
    assert "-band 0x20000000" in function(COMMON, "Test-LinkPath")


def test_the_install_folder_is_checked_again_after_the_setup_menu():
    # the menu can change $InstallDir: the drive root, kit folder and disk checks run again before anything goes
    menu = INSTALL[INSTALL.index("$newDir = Read-Host"):INSTALL.index("# ---- 1. The voice model")]
    assert "& $checkInstallDir" in menu
    assert INSTALL.index("[void](& $checkInstallDir)   # the folder as chosen") < INSTALL.index("Remove-EarlierKits -InstallDir")
    check = INSTALL[INSTALL.index("$checkInstallDir = {"):INSTALL.index("$drive = & $checkInstallDir")]
    assert "drive's root" in check and "Get-KitPlaceProblem $Kit $InstallDir" in check and "GB free" in check


def test_a_dll_in_use_opens_the_closed_app_again():
    stop = INSTALL[INSTALL.index("[IO.FileShare]::None"):INSTALL.index("Nothing was removed.")]
    assert "if ($studioWasOpen) { try { & $openAppAgain (@($InstallDir) + $moveFrom) }" in stop


def test_the_elevated_installer_treats_what_a_user_can_write_as_data():
    """C8's final security pass: the player's name (the registry, the box) never reaches cmd's parser; the elevated
    installer never writes or deletes in the player's folders through a link; a custom install folder is made
    admin-only; get-kafka.ps1 takes its stand-in API only in a test run; the guide opens as the signed-in user."""
    ui = text("install/installer-ui.ps1")
    start = function(COMMON, "New-InstallerStartInfo")
    assert "/v:on" in start and "!KTTS_NAME!" in start and "!KTTS_DIR!" in start and "!KTTS_LOG!" in start
    assert "Get-CleanPlayerName $PlayerName" in start
    assert "$psi = New-InstallerStartInfo" in ui and "-PlayerName `\"$chosenName`\"" not in ui
    assert "$chosenName = Get-CleanPlayerName" in ui and "$PlayerName = Get-CleanPlayerName $PlayerName" in INSTALL
    for name in ("Clear-LoadTries", "Clear-AppQuitFlag", "Remove-KitShortcuts"):
        code = function(COMMON, name)
        assert "Remove-UserFile" in code and "Remove-Item" not in code, name
    assert "Test-NoReparsePoint $Path" in function(COMMON, "Test-SafeUserPath")
    for rel in ("install/installer-ui.ps1", "install/test-voice.ps1"):
        assert "[IO.File]::WriteAllText((Join-Path" not in text(rel), rel
    # The folder: refused before anything is removed when it is a link, another account's or not empty and not the
    # kit's; made admin-only from the start (or given that, and then its venv made again); icacls never follows a link
    assert INSTALL.index("Get-InstallFolderProblem $InstallDir") < INSTALL.index("Remove-EarlierKits -InstallDir")
    assert INSTALL.index("Protect-InstallFolder $InstallDir") < INSTALL.index("New-Item -ItemType Directory -Force -Path (Join-Path $InstallDir 'server')")
    # and nothing in it is removed by its path before that: others could put a link to another folder on the way
    earlier = function(COMMON, "Remove-EarlierKits")
    assert earlier.index("[void](Protect-InstallFolder $InstallDir)") < earlier.index("Remove-KitCode $InstallDir")
    protect = function(COMMON, "Protect-InstallFolder")
    # icacls /T follows a junction: none may be in the tree when it runs (refused before, removed if made since)
    assert protect.index("Remove-KitTree (Join-Path $full $code)") < protect.index("Get-LinksInside $full") < protect.index("/setowner")
    assert "foreach ($code in 'venv', 'python') { if ($theirs -notcontains $code -and" in protect
    # nothing is moved to another place in there either, while a link may be in the way
    assert protect.index("if ($late.Count) { throw") < protect.index("Move-Aside")
    assert "Get-LinksInside $full @('venv', 'python')" in function(COMMON, "Get-InstallFolderProblem")
    assert "$acl = New-AdminOnlyAcl" in protect and "CreateDirectory($full, $acl)" in protect
    assert "S-1-5-32-545', 'ReadAndExecute'" in function(COMMON, "New-AdminOnlyAcl")
    assert "Get-InstallFolderProblem $full" in protect and protect.count("/T /C /L") == 2 and "/setowner" in protect
    problem = function(COMMON, "Get-InstallFolderProblem")
    assert "Test-NoReparsePoint $full" in problem and "Test-AdminOwned $full" in problem and "DriveFormat" in problem
    check_dir = INSTALL[INSTALL.index("$checkInstallDir = {"):INSTALL.index("$defaultInstallDir = $InstallDir")]
    assert "Get-InstallFolderProblem $InstallDir" in check_dir   # again after the setup menu changes the folder
    assert "$ChangeRights" in function(COMMON, "Test-AdminOnlyAcl") and "-bor 0x50000000" in COMMON[COMMON.index("$ChangeRights = "):].split("\n")[0]
    assert "Get-InstallFolderProblem $script:finalDir" in ui
    # The link check fails closed and needs no right to list the player's folder
    tag = function(COMMON, "Get-ReparseTag")
    assert "FindFirstFile" not in tag and "CreateFileW" in tag and "0x02200000" in tag and "Unknown" in tag
    assert "Test-Path" not in function(COMMON, "Test-NoReparsePoint")
    assert "[KafkaKit.UserFile]::Write($Path" in function(COMMON, "Write-UserFile")
    assert "Start-Process $ProjectGitHub" not in ui and "Start-Process $script:logFile" not in ui and "Start-Process $dir" not in ui
    get_kafka = text("get-kafka.ps1")
    assert "$TestRun -and $env:KAFKA_KIT_API" in get_kafka and "$TestRun -and $env:KAFKA_KIT_SETTINGS_KEY" in get_kafka
    assert "KAFKA_KIT_TEST = '1'" in text("tools/tests/get_kafka_test.ps1")
    for rel in ("install/installer-ui.ps1", "install/install.ps1", "install/test-voice.ps1"):
        src = text(rel)
        assert not re.search(r"Start-Process \$(g|guide)\b", src), rel
    assert "Start-Process (Join-Path $PSScriptRoot 'tutorial.html')" not in ui


def test_an_update_keeps_the_players_name_and_there_is_no_built_in_one():
    """An update run without -PlayerName (get-kafka.ps1, Install.cmd in a console) keeps the saved name instead of
    writing a default over it; with none saved the name stays empty and Kafka says "Hi there" (owner, 14 Dec)."""
    keep = INSTALL.index("if (-not $PSBoundParameters.ContainsKey('PlayerName'))")
    assert keep < INSTALL.index("$PlayerName = Get-CleanPlayerName $PlayerName")
    assert keep < INSTALL.index("-Name 'PlayerName' -Value $PlayerName")
    body = INSTALL[keep:INSTALL.index("$PlayerName = Get-CleanPlayerName $PlayerName")]
    assert "Get-RegValue 'HKCU:\\SOFTWARE\\KafkaTTS' 'PlayerName'" in body and "Get-RegValue $SettingsKey 'PlayerName'" in body
    for rel in ("install/install.ps1", "install/installer-ui.ps1", "install/test-voice.ps1"):
        assert "'Louie'" not in text(rel) and 'Text="Louie"' not in text(rel), rel
