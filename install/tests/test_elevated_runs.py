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
    for name in ("PSModulePath", "PATH", "ComSpec", "SystemRoot", "COR_", "COMPLUS_", "DOTNET_", "__COMPAT_LAYER"):
        assert name in env, name
    assert env.index("'SystemDrive' = ") < env.index("foreach ($name in 'ProgramData', 'Public')") < env.index("GetFolderPath($folders[$name])")
    # the window's screenshot switch names a file it writes, and the logs' folder is one it reads: neither is the player's to set here
    assert "|KAFKA_UI_|KAFKA_TTS_)'" in env
    assert UI.index("if (-not $PreviewOnly) {") < UI.index("Protect-InstallerEnvironment") < UI.index("if ($env:KAFKA_UI_SHOT) {\n    $window")
    # -ExecutionPolicy Bypass travels in this one: without it PowerShell stops loading its own script modules
    assert "PSExecutionPolicyPreference" not in COMMON
    # TEMP is a folder with a name nobody can know, made with its permissions, before anything here compiles C#
    folder = function(COMMON, "New-AdminFolder")
    assert "[Guid]::NewGuid()" in folder and "CreateDirectory($path, (New-AdminOnlyAcl))" in folder and "Test-AdminOnlyAcl $path" in folder
    assert "Add-Type" not in folder and env.index("New-AdminFolder") < env.index("Remove-KitTree")


def test_cmd_never_runs_the_players_autorun_and_never_reads_a_path_as_a_command():
    """cmd runs the AutoRun of the account's registry unless it gets /d, and replaces %...% in its command before it reads it."""
    lines = [line.strip() for src in (code(COMMON), INSTALL, UI, UNINSTALL) for line in src.splitlines() if re.search(r"cmd\.exe", line)]
    starts = [line for line in lines if "/c" in line]
    assert len(starts) == 4, starts   # Remove-KitTree, uninstall.ps1's last step (one of two), and the voice's own command (run by WoW, as the player)
    for line in starts:
        assert " /d " in line, line
        assert "/v:on" in line or "$StartCmd" in line, line
    assert "!KTTS_REMOVE!" in function(COMMON, "Remove-KitTree") and "!KTTS_REMOVE!" in UNINSTALL
    assert not re.search(r"\b(rmdir|del) [^\n]*\$", "\n".join(starts))
    start = function(COMMON, "New-InstallerStartInfo")
    assert '"/v:on /d /c' in start and "!KTTS_DIR!" in start
    # and Python has no cmd to ask for Windows' version
    run = function(COMMON, "Invoke-InstallerPython")
    assert "\\no-shell.exe\"" in run[run.index("$set = @{"):] and "ComSpec" not in run[:run.index("$set = @{")]


def test_every_entry_of_a_folders_permissions_counts():
    """.NET's GetAccessRules leaves out object entries, which Windows counts like any other."""
    plain = function(COMMON, "Test-PlainAcl")
    assert "RawSecurityDescriptor" in plain and "-isnot [Security.AccessControl.CommonAce]" in plain and "if ($null -eq $all) { return $false }" in plain
    for name in ("Test-AdminOnlyAcl", "Test-LockedAcl"):
        assert "-not (Test-PlainAcl $acl)" in function(COMMON, name), name
    assert "return (Test-LockedAcl $acl -Inside:$Inside)" in function(COMMON, "Test-LockedPath")
    copy = function(GET_KAFKA, "Test-AdminsOnly")
    assert "RawSecurityDescriptor" in copy and "-isnot [Security.AccessControl.CommonAce]" in copy and "$null -eq $all" in copy


def test_program_files_counts_by_its_permissions():
    """Some games' launchers open their folder there to every user, and a player may have opened the kit's own: such a
    folder is locked like one outside Program Files, and the install goes on."""
    locked = function(COMMON, "Test-ProgramFilesLocked")
    assert "Test-InProgramFiles $Full" in locked and "Test-LockedPath $there -Inside" in locked
    assert "(-not $Inside -or $rule.IdentityReference.Value -eq 'S-1-3-0')" in function(COMMON, "Test-LockedAcl")
    only = function(COMMON, "Test-OnlyAdminsChange")
    assert "Test-ProgramFilesLocked $Full" in only and "Test-AdminOnlyAcl $Full" in only and "Test-LockUnfinished $Full" in only
    assert "if (Test-ProgramFilesLocked $full) { return '' }" in function(COMMON, "Get-InstallFolderProblem")
    protect = function(COMMON, "Protect-InstallFolder")
    assert protect.index("(Test-ProgramFilesLocked $full) -and -not (Test-LockUnfinished $full)") < protect.index("return ''") < protect.index("$acl = New-AdminOnlyAcl")
    # one that others can change is not locked with other programs' folders in it (kits before 0.13.0 went into any folder)
    problem = function(COMMON, "Get-InstallFolderProblem")
    lock = problem.index("if (-not (Test-AdminOnlyAcl $full)) {")
    assert lock < problem.index("Get-OthersInside $full", lock) < problem.index("has other folders in it, which would be locked with it") < problem.index("Get-LinksInside $full")
    # by its name alone only for the move in one go, of a folder that is trusted already
    users = [line.strip() for line in code(COMMON).splitlines() if "Test-InProgramFiles" in line and not line.startswith("function")]
    assert len(users) == 2 and all("$Full" in line or "-and $trusted -and" in line for line in users), users
    # the one-line installer asks the same of the folder before it takes the small update
    assert "$runs = @((Split-Path $venvDir), $venvDir," in GET_KAFKA


def test_alpha_requires_the_full_offline_kit_for_runtime_replacement():
    small = function(COMMON, "Test-SmallKit")
    assert "'kit-version.txt'" in small and "'kit-manifest.txt'" in small and "Test-KitWheels $Kit" in small
    early = INSTALL[INSTALL.index("$smallKit = Test-SmallKit $Kit"):INSTALL.index("$BaseModel = ")]
    assert "if ($smallKit) { $SkipPython = $true }" in early
    for reason in ("Test-OnlyAdminsChange (Split-Path $keptVenv)", "Test-TrustedVenv $keptVenv", "elseif (-not $keptVenv)", "elseif (-not (Test-KeptVenv $keptVenv))"):
        assert reason in early, reason
    assert "full verified offline inference kit" in early and "requirements-lock.txt" in early
    # and once more where the environment is by then, before any pip
    again = INSTALL.index("if ($smallKit -and -not (Test-Path -LiteralPath $venvPython)) {")
    assert INSTALL.index("$marker = ") < again < INSTALL.index("Install-VCRuntime -Kit $Kit")
    # whether a kit has its packages is asked by the folder's own name: [ ] in it are no pattern
    assert "Get-ChildItem -LiteralPath (Join-Path $Kit 'wheels') -Filter 'torch-*.whl'" in function(COMMON, "Test-KitWheels")
    assert not [name for name, src in (("install.ps1", INSTALL), ("installer-ui.ps1", UI)) if "torch-*.whl" in src]


def test_an_administrator_reads_the_players_files_by_a_handle():
    """What the installer reads there goes into a log every account can read, or onto the clipboard."""
    read = COMMON[COMMON.index("public static byte[] Read("):COMMON.index("function Remove-UserFile")]
    assert read.index("IsAt(h, full)") < read.index("info[10] != 1") < read.index("new FileStream(h, FileAccess.Read)")
    assert "$tail = Read-UserFile $appLog" in INSTALL and "Get-Content -LiteralPath $appLog" not in INSTALL
    logs = function(UI, "Read-CompanionLogs")
    assert "Read-UserFile $src.Path" in logs and "FileStream" not in logs and "Get-Content" not in logs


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
    full_kit = INSTALL.index("This Alpha needs the full verified offline inference kit")
    trusted_venv = INSTALL.index("Test-TrustedVenv $keptVenv")
    early = INSTALL.index('if ($why) { throw "$why Nothing was changed. $fullKitHow" }')
    assert full_kit < trusted_venv < INSTALL.index("Test-KeptVenv $keptVenv") < early < INSTALL.index("Remove-EarlierKits -InstallDir")


def test_nothing_is_looked_up_before_the_search_paths_are_windows_own():
    """Protect-InstallerEnvironment comes before the first command that PowerShell has to look for."""
    for name, src in (("install.ps1", INSTALL), ("installer-ui.ps1", UI), ("uninstall.ps1", UNINSTALL)):
        start = src[src.index("$ErrorActionPreference = 'Stop'"):src.index("Protect-InstallerEnvironment")]
        start = re.sub(r"^function .*?^}$", "", start, flags=re.S | re.M)   # (one that is only defined here)
        lines = {line.strip() for line in start.splitlines() if line.strip()}
        assert lines <= {"$ErrorActionPreference = 'Stop'", "Set-StrictMode -Version 2", '. "$PSScriptRoot\\common.ps1"', "Assert-Admin", "try {", "if (-not $PreviewOnly) {"}, (name, lines)
    # common.ps1 itself runs nothing when it is loaded: only values and functions
    loaded = re.sub(r"^function .*?^}$", "", code(COMMON), flags=re.S | re.M)
    assert not re.findall(r"^\s*(?:& |\. )?[A-Z][a-z]+-[A-Z]\w+", loaded, re.M)
    for name in ("Assert-Admin", "Test-Elevated"):
        assert not re.search(r"\b(?:Get|Set|New|Join|Split|Write|Where|ForEach|Select|Add|Out)-\w+", function(COMMON, name)), name
    env = function(COMMON, "Protect-InstallerEnvironment")
    first = env[:env.index("[Environment]::SetEnvironmentVariable($name, $set[$name])")]
    assert "'PSModulePath' = " in first and "'PATH' = " in first and "'PSModuleAnalysisCachePath' = 'nul'" in first
    assert not re.search(r"\b(?:Get|Set|New|Join|Split|Write|Where|ForEach|Select)-\w+", first)


def test_python_follows_no_pyvenv_cfg_but_its_environments():
    """Python looks for one beside python.exe and one folder up, also with -I, and uses the Python that it names."""
    trusted = function(COMMON, "Test-TrustedPython")
    assert "Test-LockedPath $above" in trusted and "@($dir, $above | Where-Object { $_ })) { if (Test-Path -LiteralPath (Join-Path $at 'pyvenv.cfg')) { return $false } }" in trusted
    # an environment's python.exe is as good as the Python it names, which reads the environment's file and no other
    assert trusted.index("$home_ = Get-VenvHome $base") < trusted.index("-FromVenv)) { return $false }") < trusted.index("} elseif (-not $FromVenv) {")
    assert "Test-TrustedPython (Join-Path $Venv 'Scripts\\python.exe')" in function(COMMON, "Test-TrustedVenv")
    # one right in the install folder, where no kit puts any, is moved away in every install, once the folder is locked and before any Python
    clean = function(COMMON, "Remove-KitCode")
    assert "$stray = Join-Path $full 'pyvenv.cfg'" in clean and "if (Test-Path -LiteralPath $stray) { Move-Aside $stray $full " in clean
    first = function(COMMON, "Remove-EarlierKits")
    assert first.index("Move-EarlierKitFolder -From $from") < first.index("Protect-InstallFolder $InstallDir") < first.index("Remove-KitCode $InstallDir")
    assert INSTALL.index("Remove-EarlierKits -InstallDir") < INSTALL.index("Invoke-InstallerPython")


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
    assert "-ne 'Valid'" in why and '-cnotcontains "O=$Publisher"' in why and "[\\x00-\\x1F]" in why
    # fine only when Windows finds the chain whole and it ends in a root of the PC's own stores: the one way to an empty answer
    assert "$whole = $chain.Build($sig.SignerCertificate)" in why and "VerificationFlags = 'IgnoreNotTimeValid, IgnoreNotTimeNested, IgnoreCtlNotTimeValid'" in why
    assert why.count("return ''") == 1 and "foreach ($store in 'Root', 'AuthRoot') { if ($whole -and (Test-Path -LiteralPath \"Cert:\\LocalMachine\\$store\\" in why
    assert "if (Test-LinkPath $Source) { throw" in setup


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
    ours, copy = function(COMMON, "Test-LockedAcl"), function(GET_KAFKA, "Test-AdminsOnly")
    sids = set(re.findall(r"S-1-5-[\d-]+", COMMON[COMMON.index("$TrustedSids = "):].split("\n")[0]))
    assert sids == set(re.findall(r"S-1-5-[\d-]+", copy)) and len(sids) == 3
    rights = re.search(r"\$ChangeRights = \[int\]\[Security\.AccessControl\.FileSystemRights\]('.*?' -bor \w+)", COMMON).group(1)
    assert rights in copy
    for line in ("InheritOnly", "-ne 'Allow'", "GetOwner("):
        assert line in ours and line in copy, line
    assert GET_KAFKA.index("-not (Test-AdminsOnly $_ -InstallFolder:($_ -eq (Split-Path $venvDir)))") < GET_KAFKA.index("$canFastUpdate = $hasVenvOk -and")
    # the install folder by the installer's own rule for it, and what cannot be read is the installer's to judge: a wrong no is a 7 GB download
    assert "Locking $($Path.TrimEnd('\\'))" in copy and "-not $acl.AreAccessRulesProtected" in copy and "-eq 'S-1-3-0'" in copy
    assert copy.count("catch") == 1 and copy.index("GetAccessRules(") < copy.index("catch { return $true }") < copy.index("return $false")
    # whichever PowerShell runs it: PowerShell 7's folder has no powershell.exe
    assert "$PSHOME" not in code(GET_KAFKA) and "Sysnative" in GET_KAFKA


def test_doctor_knows_both_servers_and_the_pipe():
    assert "@(Get-KafkaServerProcesses | Where-Object" in DOCTOR and "Win32_Process" not in DOCTOR
    assert "Send-ServerPost $Port '/wake'" in DOCTOR and "'piper_console.log'" in DOCTOR
    # whoever took the pipe's name while no server runs learns who asked, and can do nothing in their name
    assert "[Security.Principal.TokenImpersonationLevel]::Identification" in function(COMMON, "Send-ServerPost")
    assert "Test-KitFolder $_" in DOCTOR and "Get-DefaultInstallDir" in DOCTOR
    servers = function(COMMON, "Get-KafkaServerProcesses")
    assert "-match $AppServerModes" in servers
    # the app's exe is the app only when it is not the server or the installer
    assert "-notmatch $AppOtherModes" in function(COMMON, "Get-VoiceStudioProcesses")
    other_modes, server_modes = (re.search(rf"\${name} = '(.*)'", COMMON).group(1) for name in ("AppOtherModes", "AppServerModes"))
    images = [i.lower() for i in re.findall(r"'([^']+)'", re.search(r"\$AppImageNames = @\((.*)\)", COMMON).group(1))]
    python_lines = re.findall(r"-like '\*(.+?)\*'", servers)
    helper = re.search(r"-eq '(.+?)'", servers).group(1)
    # the same table as the Rust side's (app/core/src/launch.rs); -like, -eq, -contains and -match ignore case
    rows = [r.split(" | ", 2) for r in (Path(__file__).parent / "process_vectors.txt").read_text(encoding="ascii").splitlines() if r and not r.startswith("#")]
    assert len(rows) > 20
    for what, image, line in rows:
        image, exe = image.lower(), image.lower() in images
        server = (image.startswith("python") and any(n.lower() in line.lower() for n in python_lines)) or image == helper \
            or (exe and bool(re.search(server_modes, line, re.I)))
        app = exe and not re.search(other_modes, line, re.I)
        assert (server, app) == (what == "server", what == "app"), line
