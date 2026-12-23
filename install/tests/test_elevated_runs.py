"""What the PowerShell installer runs as administrator, and what it leaves to the player's account. Another program or
another person on the PC can change a file in the player's folders, a variable, or a Python installed for one user; none
of those may decide what runs as administrator.

These read the scripts as text; install/tests/elevated_checks.ps1 runs the functions and whole_install_checks.ps1 the
whole installer on Windows (both from installer_checks.ps1).
"""

import re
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
DOCTOR = code(text("install/doctor.ps1"))
GET_KAFKA = text("get-kafka.ps1")


@pytest.mark.parametrize("src", [INSTALL, UI, UNINSTALL], ids=["install.ps1", "installer-ui.ps1", "uninstall.ps1"])
def test_an_elevated_script_starts_with_an_environment_of_its_own(src):
    start = src.index("Protect-InstallerEnvironment")
    assert src.index("Assert-Admin") < start
    for later in ("Add-Type -Namespace", "Get-NvidiaGpus", "Suspend-ServerTask", "Resolve-KitInstallDir"):
        assert later not in src or start < src.index(later), later
    assert src.rindex("Remove-InstallerTemp") > src.rindex("Remove-KitTree") if "Remove-KitTree" in src else "Remove-InstallerTemp" in src


def test_the_environment():
    env = function(COMMON, "Protect-InstallerEnvironment")
    for name in ("PSModulePath", "PATH", "ComSpec", "SystemRoot", "COR_", "COMPLUS_"):
        assert name in env, name
    # -ExecutionPolicy Bypass travels in this one: without it PowerShell stops loading its own script modules
    assert "PSExecutionPolicyPreference" not in COMMON
    # TEMP is a folder with a name nobody can know, made with its permissions, before anything here compiles C#
    folder = function(COMMON, "New-AdminFolder")
    assert "[Guid]::NewGuid()" in folder and "CreateDirectory($path, (New-AdminOnlyAcl))" in folder and "Test-AdminOnlyAcl $path" in folder
    assert "Add-Type" not in folder and env.index("New-AdminFolder") < env.index("Remove-KitTree")


def test_no_program_is_started_by_name_or_through_the_shell():
    """Start-Process asks the shell how to open an .exe, and the player's own registry answers, for an administrator too."""
    for name, src in (("install.ps1", INSTALL), ("installer-ui.ps1", UI), ("uninstall.ps1", UNINSTALL)):
        assert "Start-Process" not in src and "Invoke-Item" not in src, name
    # the only two left start the server for the app's old window, as the player
    left = [line.strip() for line in code(COMMON).splitlines() if "Start-Process" in line]
    direct = function(COMMON, "Start-KafkaServerDirect")
    assert len(left) == 2 and all(line in direct for line in left), left
    run = function(COMMON, "Start-Program")
    assert "$psi.UseShellExecute = $false" in run and "[Environment]::SystemDirectory" in run
    assert "$psi.WorkingDirectory = [Environment]::SystemDirectory" in UI


def test_python_as_administrator_is_checked_and_isolated():
    run = function(COMMON, "Invoke-InstallerPython")
    assert "& $Exe -I @Arguments" in run and "SystemDirectory" in run and "'PIP_CONFIG_FILE' = 'nul'" in run
    for name, src in (("install.ps1", INSTALL), ("common.ps1", code(COMMON))):
        others = [line.strip() for line in src.splitlines() if re.search(r"&\s*(\$\w*python\w*|\$exe\b|py\b|python\b)", line, re.I)]
        assert [line for line in others if line != "& $Exe -I @Arguments"] == [], f"{name}: {others}"
    find = function(COMMON, "Find-Python")
    for never in ("Get-Command", "HKCU", "LOCALAPPDATA", "AppData", "Get-PlayingUser", "winget"):
        assert never not in find, never
    assert find.index("Test-TrustedPython $exe") < find.index("Invoke-InstallerPython $exe")
    # the one given with -Python and the environment that is there too, before anything of either runs
    step3 = INSTALL[INSTALL.index("$marker = "):]
    assert step3.index("Test-TrustedVenv $venv") < step3.index("Test-TrustedPython $Python") < step3.index("Test-VenvBase")
    assert step3.index("Test-TrustedPython $Python") < step3.index("Invoke-InstallerPython $Python")
    # a small update stops over it while everything is still in place
    early = INSTALL.index("Nothing was changed. $fullKitHow")
    assert INSTALL.index("Test-TrustedVenv $keptVenv") < early < INSTALL.index("Remove-EarlierKits -InstallDir")


def test_a_kept_environment_is_judged_by_its_files():
    for name in ("Test-KeptVenv", "Get-VenvPackages", "Get-VenvHome"):
        body = function(COMMON, name)
        assert "&" not in body.replace("&&", "") and "Invoke-InstallerPython" not in body, name


def test_setups_run_only_signed_by_their_publisher_from_a_folder_of_administrators():
    for name, publisher in (("Find-Python", "Python Software Foundation"), ("Install-VCRuntime", "Microsoft Corporation"),
                            ("Install-WebView2Runtime", "Microsoft Corporation")):
        body = function(COMMON, name)
        assert "Invoke-Setup" in body and f"'{publisher}'" in body and "TEMP" not in body, name
    setup = function(COMMON, "Invoke-Setup")
    assert setup.index("$dir = New-AdminFolder") < setup.index("Invoke-WebRequest") < setup.index("Invoke-SignedSetup $file $Publisher")
    run = function(COMMON, "Invoke-SignedSetup")
    # held before it is checked, until it has run
    assert run.index("[IO.FileShare]::Read") < run.index("Get-PublisherProblem") < run.index("Start-Program") < run.index("WaitForExit") < run.index("Dispose()")
    why = function(COMMON, "Get-PublisherProblem")
    assert "-ne 'Valid'" in why and '-cnotcontains "O=$Publisher"' in why and "LocalMachine\\Root" in why


def test_the_voice_test_and_the_finish_buttons_run_as_the_player():
    for name, src in (("install.ps1", INSTALL), ("installer-ui.ps1", UI)):
        for line in src.splitlines():
            if re.search(r"test-voice\.ps1|simulate-wow\.ps1|Test Kafka Voice\.cmd", line):
                assert not re.search(r"& |-File|Start-Program|cmd\.exe", line) or "$startForPlayer" in line, f"{name}: {line.strip()}"
    assert "$tested = Invoke-VoiceTest" in INSTALL and "Start-KitWindow $User $InstallDir 'test-voice.ps1'" in INSTALL
    for name in ("Invoke-VoiceTest", "Start-KitWindow"):
        assert "Invoke-AsPlayer $User $powershell" in function(COMMON, name), name
    run = function(COMMON, "Invoke-AsPlayer")
    assert "-LogonType Interactive -RunLevel Limited" in run and "Unregister-ScheduledTask" in run[run.index("finally"):]
    # one that Windows could not start is no result: its error is not taken for the program's own exit code
    assert run.index("if (($last -shr 16) -eq 0x8007) { throw") < run.index("$code = $last")
    # and the app: never started here, only opened as the signed-in user
    start = function(COMMON, "Start-VoiceStudio")
    assert "Open-AsUser $first" in start and "Start-Program" not in start


def test_the_installers_log_is_where_only_administrators_write():
    start = UI.index("$logRoot = Join-Path $env:ProgramData 'KafkaTTS'")
    log = UI[start:UI.index("$script:logOffset", start)]
    assert "Get-AdminDataFolder $logRoot" in log and "$logRoot = $env:TEMP" in log
    assert "LOCALAPPDATA" not in log
    # get-kafka.ps1 names the newer of that one and the player's (kits up to 0.13.4), and reads the cancel either way
    assert "'KafkaTTS\\install-live.log'), $liveLog" in GET_KAFKA
    assert "$statusWord -eq 'cancelled' -or $run.ExitCode -eq $RustInstallerCancelled" in GET_KAFKA and "exit 3" in UI


def test_get_kafka_takes_the_small_update_only_where_the_installer_will():
    ours, copy = function(COMMON, "Test-LockedPath"), function(GET_KAFKA, "Test-AdminsOnly")
    sids = set(re.findall(r"S-1-5-[\d-]+", COMMON[COMMON.index("$TrustedSids = "):].split("\n")[0]))
    assert sids == set(re.findall(r"S-1-5-[\d-]+", copy)) and len(sids) == 3
    rights = re.search(r"\$ChangeRights = \[int\]\[Security\.AccessControl\.FileSystemRights\]('.*?' -bor \w+)", COMMON).group(1)
    assert rights in copy
    for line in ("InheritOnly", "-ne 'Allow'", "GetOwner("):
        assert line in ours and line in copy, line
    assert GET_KAFKA.index("-not (Test-AdminsOnly $_)") < GET_KAFKA.index("$canFastUpdate = $hasVenvOk -and")
    # whichever PowerShell runs it: PowerShell 7's folder has no powershell.exe
    assert "$PSHOME" not in code(GET_KAFKA) and "Sysnative" in GET_KAFKA


def test_doctor_knows_both_servers_and_the_pipe():
    assert "@(Get-KafkaServerProcesses).Count -eq 0" in DOCTOR and "Win32_Process" not in DOCTOR
    assert "Send-ServerPost $Port '/wake'" in DOCTOR and "'piper_console.log'" in DOCTOR
    assert "Test-KitFolder $_" in DOCTOR and "Get-DefaultInstallDir" in DOCTOR
    servers = function(COMMON, "Get-KafkaServerProcesses")
    assert "--server" in servers and "kafkatts.piper_proc" in servers
    # the app's exe is the app only when it is not the server or the installer
    assert "-notmatch $AppOtherModes" in function(COMMON, "Get-VoiceStudioProcesses")
    modes = re.search(r"\$AppOtherModes = '(.*)'", COMMON).group(1)
    for line, other in ((r'"C:\Program Files\Koaxia TTS\Koaxia TTS.exe" --server --port 41729', True), (r'"C:\x\Koaxia TTS.exe" --install --kit C:\k', True),
                        (r'"C:\Program Files\Koaxia TTS\Koaxia TTS.exe" --minimized', False), (r'"C:\x\Koaxia TTS.exe" --speak "--servers"', False)):
        assert bool(re.search(modes, line)) == other, line
