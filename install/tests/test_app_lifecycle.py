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
