"""Koaxia TTS (True Kafka TTS before 0.14) is one app: its window and its tray icon in one process (helper-ui.ps1), like any tray app.

X hides the window to the tray, the tray menu's Quit ends the app and stops the server it started, and a quit app
keeps the voice down (app-quit.flag) until it is opened again. These read the scripts as text (no Windows needed);
the live checks are in docs/ALPHA_TODO.md section 10.
"""

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INSTALL = ROOT / "install"


def text(rel):
    return (ROOT / rel).read_bytes().decode("ascii").replace("\r\n", "\n")


def block(src, start, end):
    i = src.index(start)
    return src[i: src.index(end, i)]


def function(src, name):
    m = re.search(rf"^function {re.escape(name)}\b.*?^}}$", src, re.S | re.M)
    assert m, f"function {name} not found"
    return m.group(0)


HELPER = text("install/helper-ui.ps1")
COMMON = text("install/common.ps1")
INSTALL_PS1 = text("install/install.ps1")


def test_one_mutex_for_the_whole_app_and_a_second_start_only_shows_the_first():
    assert "$AppMutexName = 'Local\\KafkaTTS-App'" in COMMON
    assert "New-Object System.Threading.Mutex($true, $AppMutexName" in HELPER
    assert "KafkaTTS-HelperUI" not in HELPER  # the old window-only mutex
    top = HELPER[: HELPER.index("Add-Type -AssemblyName PresentationFramework")]
    assert "TryOpenExisting($AppShowEventName" in top and "$show.Set()" in top


def test_the_tray_icon_lives_in_the_app():
    app = block(HELPER, "# APP:BEGIN", "# APP:END")
    assert "New-Object Windows.Forms.NotifyIcon" in app
    # its menu is the app's own window of kit ghost buttons (hover shows), not a native popup menu
    assert "ContextMenu" not in app and "KBtnGhost" in app
    assert "Add_Deactivated" in app  # a click elsewhere closes it, as a menu does
    for item in ("Open Koaxia TTS", "Quit Koaxia TTS", "Free VRAM now", "Run Kafka Doctor"):
        assert item in app
    # Windows refuses a tray tip over 63 characters (it throws)
    assert "-gt 63" in function(HELPER, "Get-TrayTip")


def test_x_hides_to_the_tray_and_only_quit_ends_the_app():
    app = block(HELPER, "# APP:BEGIN", "# APP:END")
    closing = app[app.index("$window.Add_Closing("):]
    assert "$e.Cancel = $true" in closing and "Hide-AppWindow" in closing
    assert "$script:appQuitting" in closing
    # hiding a window shown with ShowDialog would end its loop (and the app): the app runs its own dispatcher
    assert "$window.ShowDialog()" not in HELPER
    assert "[Windows.Threading.Dispatcher]::Run()" in HELPER
    tail = HELPER[HELPER.index("$window.Add_Closed("):]
    assert "InvokeShutdown()" in tail and "Remove-TrayIcon" in tail


def test_quit_stops_the_server_and_leaves_the_flag():
    quit_fn = function(HELPER, "Invoke-AppQuit")
    assert "Set-AppQuitFlag" in quit_fn and "Stop-KafkaServer" in quit_fn and "Remove-TrayIcon" in quit_fn
    # it asks once while WoW runs, with "don't ask again" (the same WoW processes the installer waits for)
    assert "(Test-WowRunning)" in quit_fn and "QuitWithoutAsking" in quit_fn
    assert "while (Test-WowRunning)" in INSTALL_PS1
    assert "$WowProcessNames = @('Wow', 'WowT', 'WowB', 'WowClassic', 'WowClassicT', 'WowClassicB')" in COMMON


def test_the_installer_closes_the_app_without_marking_a_quit():
    exit_fn = function(HELPER, "Exit-AppForUpdate")
    assert "Set-AppQuitFlag" not in exit_fn and "Stop-KafkaServer" not in exit_fn
    stop = function(COMMON, "Stop-VoiceStudio")
    assert "TryOpenExisting($AppExitEventName" in stop


def test_opening_the_app_starts_the_server_and_keeps_it_running():
    start = HELPER[HELPER.index("# APP:END"):]
    assert "Clear-AppQuitFlag" in start and "Start-AppServer" in start
    tray = function(HELPER, "Update-TrayState")
    assert "Start-AppServer" in tray and "TotalMinutes -ge 5" in tray
    direct = function(COMMON, "Start-KafkaServerDirect")
    assert "Clear-AppQuitFlag" in direct and "__PYVENV_LAUNCHER__" in direct and "Get-BasePythonw" in direct


def test_the_quit_flag_has_one_name_everywhere():
    import sys

    sys.path.insert(0, str(ROOT / "server"))
    from kafkatts.launch import QUIT_FLAG_NAME

    assert f"$AppQuitFlagName = '{QUIT_FLAG_NAME}'" in COMMON
    cmd = function(COMMON, "Write-StartServerCmd")
    assert "$AppQuitFlagName" in cmd and "goto quit" in cmd


def test_one_logon_task_starts_the_app_hidden_and_the_server_task_has_no_trigger():
    task = function(COMMON, "Register-ServerTask")
    assert "-Trigger" not in task and "New-ScheduledTaskTrigger" not in task
    studio = function(COMMON, "Register-StudioTrayTask")
    # the Rust app (Koaxia TTS.exe), started hidden in the tray; helper-ui.ps1 stays in the kit, unregistered
    assert "-Execute $Exe -Argument '--minimized'" in studio and "-AtLogOn" in studio
    assert "Register-StudioTrayTask -Task $TrayTaskName -Exe $appExe -User $User" in INSTALL_PS1
    assert "Register-TrayTask -Task" not in INSTALL_PS1  # the Python tray program is no longer started
    # the Start menu has one entry for the app, pointing at the exe; every older entry goes by name first
    assert "$AppShortcutName = 'Koaxia TTS.lnk'" in COMMON
    shortcut = function(COMMON, "New-AppShortcut")
    assert "$shortcut.TargetPath = $AppExe" in shortcut and "Set-ShortcutAppId $lnk $AppUserModelId" in shortcut
    for old in ("Kafka voice tray.lnk", "True Kafka Voice Studio.lnk", "True Kafka TTS.lnk"):
        assert f"'{old}'" in COMMON


def test_the_server_starts_on_the_base_interpreter():
    assert "$basePythonw = Get-BasePythonw $venvPythonw" in INSTALL_PS1
    for name in ("ServerPythonw", "ServerArgs", "ServerDir"):
        assert f"-Name '{name}'" in INSTALL_PS1
    cmd = function(COMMON, "Write-StartServerCmd")
    assert "__PYVENV_LAUNCHER__" in cmd


def test_the_app_is_called_koaxia_tts():
    assert 'Title="Koaxia TTS by TJX"' in HELPER
    app = block(HELPER, "# APP:BEGIN", "# APP:END")
    assert "Voice Studio" not in app


def test_the_retired_python_tray_steps_aside_for_the_app():
    import importlib.util

    spec = importlib.util.spec_from_file_location("kafka_tray_app", INSTALL / "kafka_tray.py")
    tray = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(tray)
    assert f"$AppMutexName = '{tray.APP_MUTEX}'" in COMMON
    src = (INSTALL / "kafka_tray.py").read_text(encoding="utf-8")
    main = src[src.index("def main("):]
    assert main.index("if app_running():") < main.index("if not one_instance():")


# ---- One window in front at the end of an install (docs/R3_INSTALLER.md) ----

UI = text("install/installer-ui.ps1")


def test_the_installers_window_opens_the_app_again_and_the_installer_then_does_not():
    # install.ps1 opens the app itself only without a window: -NoReopen says so in a line the window finds
    again = block(INSTALL_PS1, "$openAppAgain = {", "\n}\n")
    assert again.index("if ($NoReopen) { Write-Host '  Open again: ") < again.index("Open-AppInFront $Dirs")
    assert "if ($NoReopen)" in again and "; return }" in again.splitlines()[5]
    assert INSTALL_PS1.count("Start-VoiceStudio") == 1  # (the menu's own "Open Koaxia TTS", which the player picks)
    assert INSTALL_PS1.count("& $openAppAgain") == 2    # the end, and a stop that removed nothing
    assert "[switch]$NoReopen" in INSTALL_PS1
    # The window asks for it, with a switch New-InstallerStartInfo lets through, and reads the line
    assert "$switches = @('-Yes', '-NoReopen')" in UI
    assert re.fullmatch(r"-[A-Za-z]+", "-NoReopen")
    assert "$_ -match '^\\s*Open again: '" in function(UI, "Test-AppWasOpen")


def test_at_the_end_the_app_is_in_front_alone_or_the_window_is():
    done = function(UI, "Show-InstallDone")
    # Nothing to read: the app comes up and the window goes. Something to read: the window stays, alone
    assert "if ($script:appWasOpen -and -not $notes -and -not (Test-GameInFront)) { [void](Close-ForApp) }" in done
    leave = function(UI, "Close-ForApp")
    assert leave.index("$script:leaving = $true") < leave.index("Open-AppInFront (Get-AppFolders)") < leave.index("$leaveTimer.Start()")
    assert "$window.Close()" not in leave  # only once the app's window is there, or the wait is over
    # The app is looked for where install.ps1 would have: the folder it installs into, then the earlier installs
    folders = function(UI, "Get-AppFolders")
    assert "Get-EarlierInstalls $script:finalDir | Where-Object {" in folders
    assert "return @($script:finalDir) + $earlier" in folders
    kept_out = "-not ($Kit -ieq $_ -or $Kit.StartsWith(\"$_\\\", 'OrdinalIgnoreCase') -or $_.StartsWith(\"$Kit\\\", 'OrdinalIgnoreCase'))"
    assert kept_out in folders and kept_out in INSTALL_PS1  # (never the kit's own folder: the same line in both)
    # With no app to start nothing waits: the window is not on its way out, and says so to whoever asked
    none = leave[leave.index("if (-not $started) {"):leave.index("$leaveTimer.Start()")]
    assert "$script:leaving = $false" in none and "return $false" in none
    assert leave.rstrip().endswith("return $true\n}")
    tick = block(UI, "$leaveTimer.Add_Tick({", "\n})")
    assert "if ((Test-AppInFront) -or $script:leaveTicks -ge 60) {" in tick and "$window.Close()" in tick
    # It never closes the window over a running install, nor from inside the window's own question about one
    running = tick.index("if ($script:proc -and -not $script:proc.HasExited) {")
    assert tick.index("if ($script:askingStop) { return }") < running < tick.index("$window.Close()")
    assert "$leaveTimer.Stop()\n        $script:leaving = $false\n        return" in tick[running:]
    press = block(UI, "(Find-El 'InstallBtn').Add_Click({", "\n})")
    assert press.index("$script:installStarted = $true") < press.index("$leaveTimer.Stop()\n    $script:leaving = $false") < press.index("[void]$p.Start()")
    # Open Koaxia TTS, and closing the window after an install that had closed the app, do the same
    assert "Close-ForApp" in block(UI, "(Find-El 'DoneHelperBtn').Add_Click({", "\n})")
    closing = block(UI, "$window.Add_Closing({", "\n})")
    assert closing.index("Stop the install and close this window?") < closing.index("if ($script:appWasOpen -and -not $script:leaving")
    assert "if (Close-ForApp) { $e.Cancel = $true }" in closing  # (no app to start: the window closes at once)
    # A try the player stops in its first step changed nothing: the app an earlier try closed opens once, with no wait
    stopped = closing[closing.index("taskkill.exe"):closing.index("# The install ended while the question was up")]
    assert "$script:appWasOpen -and -not $script:leaving -and $script:currentStep -le 1 -and -not (Test-GameInFront)" in stopped
    assert "[void](Open-AppInFront (Get-AppFolders))" in stopped and stopped.rstrip().endswith("return\n        }")
    # An install that ended while the question was up is not stopped: the close goes on as one after the end
    assert closing.index("if (-not $script:proc.HasExited) {") < closing.index("taskkill.exe")
    # A process that ended just before Close gets the same final log and exit status as one the timer saw end.
    assert closing.index("# The install ended while the question was up") < closing.index("\n    Complete-Install\n") < closing.index("# The app this install closed comes up")
    tick = block(UI, "$pollTimer.Add_Tick({", "\n})")
    assert tick.index("if ($script:askingStop) { return }") < tick.index("Complete-Install")
    finish = function(UI, "Complete-Install")
    assert finish.index("HasExited") < finish.index("$pollTimer.Stop()") < finish.index("Read-InstallLog") < finish.index("$script:proc.ExitCode")
    assert "Show-InstallDone" in finish and "Show-InstallFailed" in finish
    # Try again keeps a window that was on its way out for the app
    retry = UI[UI.index("(Find-El 'RetryInstallBtn').Add_Click({"):]
    assert retry.index("$leaveTimer.Stop()\n    $script:leaving = $false") < retry.index("(Find-El 'SetupPanel').Visibility = 'Visible'")
    assert "Close-ForApp" not in stopped and "$e.Cancel" not in stopped and "$leaveTimer" not in stopped
    # A stop that removed nothing keeps the app for when its window is closed; a second try in the window keeps the fact
    assert "$script:appWasOpen = $script:appWasOpen -or (Test-AppWasOpen)" in function(UI, "Show-InstallFailed")
    assert "$script:appWasOpen = $script:appWasOpen -or (Test-AppWasOpen)" in done


def test_the_foreground_is_given_not_taken_and_a_game_keeps_it():
    front = function(COMMON, "Open-AppInFront")
    assert front.index("AllowSetForegroundWindow([uint32]::MaxValue)") < front.index("Start-VoiceStudio $InstallDir")
    # Both say whether anything was started, and the installer never prints that into the log its window reads
    assert "return (Start-VoiceStudio $InstallDir)" in front
    start = function(COMMON, "Start-VoiceStudio")
    assert "if (-not $first) { return $false }\n    Open-AsUser $first\n    return $true" in start
    for line in INSTALL_PS1.splitlines():
        if re.search(r"\b(Open-AppInFront|Start-VoiceStudio) \$", line):
            assert re.search(r"\[void\]\((Open-AppInFront|Start-VoiceStudio) \$\w+\)", line), line.strip()
    # The window compiles the calls as it starts, in the folder just made for it: none of its handlers compiles later
    assert "    Protect-InstallerEnvironment   # before anything here compiles or starts a program\n" in UI
    first = UI.index("[void](Initialize-FrontCalls)")
    assert UI.index("    Protect-InstallerEnvironment ") < first < UI.index("Add-Type -AssemblyName PresentationFramework, PresentationCore")
    assert block(UI, "if (-not $PreviewOnly) {\n    Assert-Admin", "\n}\n").rstrip().endswith("[void](Initialize-FrontCalls)")
    calls = function(COMMON, "Initialize-FrontCalls")
    for call in ("GetForegroundWindow", "GetWindowThreadProcessId", "AllowSetForegroundWindow"):
        assert call in calls
    assert "SetForegroundWindow(" not in COMMON.replace("AllowSetForegroundWindow(", "") and "keybd_event" not in COMMON
    assert "$WowProcessNames -contains $front.ProcessName" in function(COMMON, "Test-GameInFront")
    # Nothing opens over the game by itself: the installer without a window, the window's own leave, its close
    again = block(INSTALL_PS1, "$openAppAgain = {", "\n}\n")
    assert again.index("if (Test-GameInFront) {") < again.index("Open-AppInFront $Dirs")
    assert "-not (Test-GameInFront)" in block(UI, "$window.Add_Closing({", "\n})")
    # (the button is the player's own press: it opens the app whatever is in front)
    assert "Test-GameInFront" not in block(UI, "(Find-El 'DoneHelperBtn').Add_Click({", "\n})")


def test_get_kafka_is_as_it_was_and_starts_the_window_as_before():
    # The line every installed app runs is not changed by this: the window's script is started the same way, and
    # nothing new is passed to it (kits before this one have no -NoReopen, and get-kafka.ps1 never names it)
    get = text("get-kafka.ps1")
    assert "$uiArgs = @('-STA', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', \"`\"$uiScript`\"\")" in get
    assert "NoReopen" not in get and "Open-AppInFront" not in get
