<#
.SYNOPSIS
  The update over an earlier kit's install after the Koaxia TTS rename, on Windows PowerShell 5.1, with the real
  app exe: a 0.13.3 install as players have it moves from Program Files\KafkaTTS to Program Files\Koaxia TTS and
  keeps what it must. Needs administrator rights (tasks, HKLM, the Start menu for all users), as CI runners have; it
  makes and removes its own tasks, shortcuts and registry values and puts back the ones it changed. Run it on a CI
  runner or a test PC, not on a PC with the kit installed (it removes the kit's tasks and Start menu entries, as
  reinstall_checks.ps1 does).

.DESCRIPTION
  -Engine ps runs the PowerShell installer's steps, the same common.ps1 functions install.ps1 runs, in its order:
  Resolve-KitInstallDir, Get-EarlierKitFolders, Remove-EarlierKits -MoveFrom (the move), Protect-InstallFolder,
  Install-AppExe, Register-ServerTask, New-AppShortcut and the guide's shortcut, Register-StudioTrayTask.
  -Engine rust runs the Rust installer whole: the test build (-StepExe, with the test-hooks feature) runs
  `--install --kit <a stand-in kit> --yes --skip-python --no-voice-test --no-launch` over the same 0.13.3 install,
  in the real Program Files (the exe reads the shell's known folders, never %ProgramFiles%), so it runs only on a CI
  runner ($env:CI) or with -RealProgramFiles. The stand-in kit carries the real bridge DLL (-BridgeDll, built in
  CI), the exe players get (-Exe), the repository's install scripts and server files; the test build skips the
  PyTorch probe and takes pip as the venv's pin. It signs, registers the voice and the tasks for real, then
  `--uninstall` takes it all away again.

  What is simulated, and how:
  - Program Files is <root>\Program Files: $env:ProgramFiles points there for this run (put back at the end), so
    earlier kits' default folder is <root>\Program Files\KafkaTTS and the new one <root>\Program Files\Koaxia TTS.
    HKLM\SOFTWARE\KafkaTTS InstallDir is set to the old folder (the functions read the real HKLM) and put back.
  - The 0.13.3 install: True Kafka TTS.exe (a copy of -Exe) running from the old folder, both tasks pointing into
    it (the tray task at the old exe), the Start menu folder "Kafka voice" with "True Kafka TTS.lnk" and
    "Kafka voice guide.lnk", the bridge DLL (a stand-in file: nothing loads it), kit-version.txt, the old code
    (install\, server\ with a stand-in kafka_server.py that only sleeps), models of two engines, Piper, the reference
    clips (random bytes), an edited lexicon, a voice engine added by hand (server\engines) whose model is a link to
    elsewhere, HKCU PlayerName, the voice's COM class (InprocServer32 at the old folder's kafka_sapi.dll) and a voice
    token naming it.
  - The kit's Python: a full kit copies its relocatable Python into python\ and makes venv\ from it. Here python\ is
    a copy of the runner's Python (-Python) without its site-packages and tests, and venv\ is made from that copy,
    so pyvenv.cfg's home, executable and command name the old folder as on players' PCs. The kit's pins (PyTorch
    and the voice packages) are not on a runner: the pins are what this venv has (pip), as in reinstall_checks.ps1.
  Then a second, smaller earlier folder is moved into the new one that exists by then: what it lacks moves (model by
  model, voice engine by voice engine), what the new one has stays as it is, and the rest of the old folder goes. A
  voice engine that does not move (the new folder has one of that name, or users could change the old folder) keeps
  the old folder. Exits 1 on any failure.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\migration_checks.ps1 -Engine ps -Exe "C:\a\Koaxia TTS.exe"
  powershell -ExecutionPolicy Bypass -File install\tests\migration_checks.ps1 -Engine rust -Exe "C:\a\Koaxia TTS.exe" -StepExe C:\t\true_kafka_tts.exe -BridgeDll bridge\target\release\kafka_sapi.dll
#>
param(
    [ValidateSet('ps', 'rust')][string]$Engine = 'ps',
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Python = 'python',
    [string]$StepExe,
    [string]$BridgeDll,
    [switch]$RealProgramFiles
)

$ErrorActionPreference = 'Stop'
if ($Engine -eq 'rust') {
    & (Join-Path $PSScriptRoot 'migration_checks_rust.ps1') -Exe $Exe -Python $Python -StepExe $StepExe -BridgeDll $BridgeDll -RealProgramFiles:$RealProgramFiles
    exit $LASTEXITCODE
}
$install = Split-Path $PSScriptRoot -Parent
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}

. (Join-Path $install 'common.ps1')

$root = if (Test-Path 'D:\') { 'D:\kafka_migration' } else { Join-Path ([IO.Path]::GetTempPath()) 'kafka_migration' }
$fakePF = Join-Path $root 'Program Files'
$legacy = Join-Path $fakePF 'KafkaTTS'
$newDir = Join-Path $fakePF 'Koaxia TTS'
$kit = Join-Path $root 'kit'
$oldExe = Join-Path $legacy 'True Kafka TTS.exe'
$user = "$env:USERDOMAIN\$env:USERNAME"
$commonPrograms = [Environment]::GetFolderPath('CommonPrograms')
$oldPrograms = Join-Path $commonPrograms 'Kafka voice'
$newPrograms = Join-Path $commonPrograms $StartMenuFolderName
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$tokenKey = 'KafkaTTS_MigrationTest'
$token = "$VoicesTokens\$tokenKey"
$classKey = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid"
$inproc = "$classKey\InprocServer32"

# What this run changes and puts back
$savedProgramFiles = $env:ProgramFiles
$hadSettingsKey = Test-Path -LiteralPath $SettingsKey
$savedInstallDir = Get-RegValue $SettingsKey 'InstallDir'
$savedName = Get-RegValue $hkcu 'PlayerName'
$hadClassKey = Test-Path -LiteralPath $classKey
$savedInproc = Get-RegValue $inproc ''

function Get-Ours {
    # Every process this test started or the app started, by its folder (a test may end only its own)
    @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        "$($_.CommandLine)$($_.ExecutablePath)" -like "*$root*" -or
        ($AppImageNames -contains "$($_.Name)")
    })
}
function Stop-Ours {
    foreach ($p in @(Get-Ours)) { try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { } }
    Start-Sleep -Milliseconds 500
}
function Remove-Tasks {
    foreach ($t in $TaskName, $TrayTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
}
function Remove-TestShortcuts {
    foreach ($folder in @($oldPrograms, $newPrograms)) {
        foreach ($l in $KitShortcutNames) { Remove-Item -LiteralPath (Join-Path $folder $l) -Force -ErrorAction SilentlyContinue }
        Remove-Item -LiteralPath $folder -Recurse -Force -ErrorAction SilentlyContinue
    }
}
function New-Lnk([string]$Path, [string]$Target, [string]$Arguments = '') {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    $l = (New-Object -ComObject WScript.Shell).CreateShortcut($Path)
    $l.TargetPath = $Target
    $l.Arguments = $Arguments
    $l.Save()
}
function Get-AppProcesses {
    # The app itself (any of its names), not its speak mode
    @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        ($AppImageNames -contains "$($_.Name)") -and "$($_.CommandLine)" -notmatch '--speak' })
}
function Wait-Until([scriptblock]$Condition, [int]$Seconds) {
    $until = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Condition) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 500 }
    return [bool](& $Condition)
}
function Write-Stub([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
}
function Write-Random([string]$Path, [int]$Seed) {
    $bytes = New-Object byte[] 65536
    (New-Object Random $Seed).NextBytes($bytes)
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllBytes($Path, $bytes)
    return (Get-FileHash -LiteralPath $Path).Hash
}
function Write-Engine([string]$InstallFolder, [string]$Name, [string]$Text = 'mine') {
    # A voice engine as docs/ADD_AN_ENGINE.md has the player add one
    $at = Join-Path $InstallFolder "server\engines\$Name"
    Write-Stub (Join-Path $at 'engine.json') "{`"id`": `"$Name`", `"module`": `"backend`", `"class`": `"B`", `"enabled`": true, `"note`": `"$Text`"}"
    Write-Stub (Join-Path $at 'backend.py') "# $Text"
    Write-Stub (Join-Path $at 'deps\pkg\__init__.py') '# a package'
    return $at
}
function Write-Big([string]$Path) {
    # 1 GB, not zeros: long enough on its way to another drive to be ended in the middle
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    $bytes = New-Object byte[] 16MB
    (New-Object Random 7).NextBytes($bytes)
    $file = [IO.File]::Create($Path)
    try { for ($i = 0; $i -lt 64; $i++) { $file.Write($bytes, 0, $bytes.Length) } } finally { $file.Dispose() }
}
function Start-CopyEnder([string]$Copying) {
    # A process of its own that ends robocopy as soon as the file $Copying is there, with taskkill /F as the installer's
    # closed window does (and as Task Manager does): robocopy's exit code is then 1. Its own is taskkill's: 0 when it ended one.
    $ready = Join-Path $root 'ender-ready'
    Remove-Item -LiteralPath $ready -Force -ErrorAction SilentlyContinue
    $code = "[IO.File]::WriteAllText('$ready', ''); for (`$i = 0; `$i -lt 3000 -and -not [IO.File]::Exists('$Copying'); `$i++) { Start-Sleep -Milliseconds 10 }; " +
            "& (Join-Path `$env:SystemRoot 'System32\taskkill.exe') /F /IM robocopy.exe; exit `$LASTEXITCODE"
    $ender = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -PassThru -WindowStyle Hidden `
        -ArgumentList '-NoProfile', '-EncodedCommand', ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code)))
    [void]$ender.Handle   # without it ExitCode stays empty
    if (-not (Wait-Until { Test-Path -LiteralPath $ready } 30)) { throw 'the process that ends robocopy did not start' }
    return $ender
}
function Get-CfgValue([string]$Cfg, [string]$Name) {
    $line = @(Get-Content -LiteralPath $Cfg -ErrorAction SilentlyContinue | Where-Object { "$_" -match "^\s*$Name\s*=" }) | Select-Object -First 1
    return ("$line" -replace "^\s*$Name\s*=\s*", '').Trim()
}
function Invoke-Native([scriptblock]$Command) {
    # A native command's output as text, its stderr too, without stopping on it (Windows PowerShell 5.1)
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { return @(& $Command 2>&1 | ForEach-Object { "$_" }) } finally { $ErrorActionPreference = $saved }
}

Stop-Ours
Remove-Tasks
Remove-TestShortcuts
Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
try {
    $env:ProgramFiles = $fakePF
    # With Program Files' kind of permissions: the installer goes by those, not by the name
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    [void][IO.Directory]::CreateDirectory($fakePF, (New-AdminOnlyAcl))
    New-Item -ItemType Directory -Force -Path $legacy, $kit | Out-Null

    # ---- Where an install goes (Resolve-KitInstallDir) ------------------------------------------------------
    Confirm-Key $SettingsKey
    Remove-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -ErrorAction SilentlyContinue
    Check 'Resolve-KitInstallDir: nothing registered gives Program Files\Koaxia TTS' ((Resolve-KitInstallDir '') -eq $newDir) (Resolve-KitInstallDir '')
    $custom = Join-Path $root 'Games\KafkaTTS'
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value "$custom\"
    Check 'Resolve-KitInstallDir: a folder the player chose is kept' ((Resolve-KitInstallDir '') -eq $custom) (Resolve-KitInstallDir '')
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value ($legacy.ToUpperInvariant() + '\')
    Check "Resolve-KitInstallDir: earlier kits' default (any case, a trailing backslash) gives the new folder" ((Resolve-KitInstallDir '') -eq $newDir) (Resolve-KitInstallDir '')
    $explicit = Join-Path $root 'Elsewhere\Koaxia TTS'
    Check 'Resolve-KitInstallDir: -InstallDir always wins' ((Resolve-KitInstallDir "$explicit\") -eq $explicit) (Resolve-KitInstallDir "$explicit\")
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $legacy

    # ---- The 0.13.3 install, as players have it ----------------------------------------------------------------
    # The kit's Python (a copy of the runner's, without its packages and tests) and a venv made from it
    $baseSaid = Invoke-Native { & $Python -c 'import sys; print(sys.base_prefix)' }
    $pyBase = ([string]($baseSaid | Select-Object -Last 1)).Trim()
    Check 'setup: the runner has a Python' ($pyBase -and (Test-Path -LiteralPath (Join-Path $pyBase 'python.exe'))) ($baseSaid -join ' ')
    $kitPython = Join-Path $legacy 'python'
    [void](Invoke-Native { & (Join-Path $env:SystemRoot 'System32\robocopy.exe') $pyBase $kitPython /E /XD site-packages test tests __pycache__ Doc tcl /NFL /NDL /NJH /NJS /NP })
    $venv = Join-Path $legacy 'venv'
    $made = Invoke-Native { & (Join-Path $kitPython 'python.exe') -m venv $venv }
    Check "setup: a venv made from the kit's Python in the old folder" (Test-Path -LiteralPath (Join-Path $venv 'Scripts\python.exe')) ($made -join ' ')
    Set-Content -LiteralPath (Join-Path $venv '.kafka-ok') -Value 'installed 2026-12-14T10:00:00, kit kit-v0.13.3 (abc1234)'
    $oldHome = Get-CfgValue (Join-Path $venv 'pyvenv.cfg') 'home'
    Check "setup: pyvenv.cfg's home is the old folder's python\" ($oldHome -ieq $kitPython) $oldHome
    $pipSaid = Invoke-Native { & (Join-Path $venv 'Scripts\python.exe') -c 'import importlib.metadata as m; print(m.version(''pip''))' }
    $pipVersion = ([string]($pipSaid | Select-Object -Last 1)).Trim()
    $VenvPins = [ordered]@{ 'pip' = $pipVersion }
    $pythonw = Join-Path $venv 'Scripts\pythonw.exe'

    # The old code, the bridge, the app, the version
    $sleeper = "import time`nwhile True:`n    time.sleep(1)`n"
    Write-Stub (Join-Path $legacy 'server\kafka_server.py') $sleeper
    Write-Stub (Join-Path $legacy 'server\kafkatts\httpd.py') '# old code'
    Write-Stub (Join-Path $legacy 'server\lexicon.default.txt') "Kafka KAHF-kah`n"
    Write-Stub (Join-Path $legacy 'server\lexicon.txt') "Kafka KAHF-kah`nArthas AR-thus`n"
    foreach ($f in 'install.ps1', 'common.ps1') { Write-Stub (Join-Path $legacy "install\$f") '# an older kit copied its install folder' }
    Write-Stub (Join-Path $legacy 'start-server.cmd') '@echo off'
    Write-Stub (Join-Path $legacy 'tutorial.html') '<!doctype html><title>guide</title>'
    Write-Stub (Join-Path $legacy 'kafka_sapi.dll') 'a stand-in: nothing loads it here'
    Write-Stub (Join-Path $legacy 'kit-version.txt') 'kit-v0.13.3 (abc1234)'
    Copy-Item -LiteralPath $Exe $oldExe
    $kept = [ordered]@{}
    $seed = 11
    foreach ($m in 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors', 'models\Another-Engine--voice\weights.bin',
                   'piper\en_US-kafka-medium.onnx', 'refs\kafka_ref_clean.wav', 'refs\kafka_ref_clean.txt') {
        $kept[$m] = Write-Random (Join-Path $legacy $m) $seed
        $seed++
    }
    $kept['server\lexicon.txt'] = (Get-FileHash -LiteralPath (Join-Path $legacy 'server\lexicon.txt')).Hash
    $elsewhere = Join-Path $root 'elsewhere'
    Write-Stub (Join-Path $elsewhere 'voice.ckpt') 'a model the player keeps elsewhere'
    $added = Write-Engine $legacy 'sovits'
    New-Item -ItemType Junction -Path (Join-Path $added 'model') -Target $elsewhere | Out-Null
    foreach ($m in 'engine.json', 'backend.py', 'deps\pkg\__init__.py') {
        $kept["server\engines\sovits\$m"] = (Get-FileHash -LiteralPath (Join-Path $added $m)).Hash
    }
    Confirm-Key $hkcu
    Set-ItemProperty $hkcu -Name 'PlayerName' -Value 'Migration Test'
    Confirm-Key $inproc
    Set-ItemProperty -LiteralPath $inproc -Name '(default)' -Value (Join-Path $legacy 'kafka_sapi.dll')
    Confirm-Key $token
    Set-ItemProperty $token -Name 'CLSID' -Value $Clsid

    # 0.13.3's tasks: the server (no trigger) and the app at logon, both in the old folder
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
    $serverAction = New-ScheduledTaskAction -Execute $pythonw -Argument "`"$(Join-Path $legacy 'server\kafka_server.py')`"" -WorkingDirectory (Join-Path $legacy 'server')
    Register-ScheduledTask -TaskName $TaskName -Action $serverAction -Principal $principal -Force | Out-Null
    $trayAction = New-ScheduledTaskAction -Execute $oldExe -Argument '--minimized' -WorkingDirectory $legacy
    Register-ScheduledTask -TaskName $TrayTaskName -Action $trayAction -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $user) -Principal $principal -Force | Out-Null
    Check 'setup: both tasks point into the old folder' ((Get-ScheduledTask -TaskName $TrayTaskName).Actions[0].Execute -eq $oldExe)

    # 0.13.3's Start menu folder and its shortcuts
    New-Lnk (Join-Path $oldPrograms 'True Kafka TTS.lnk') $oldExe
    New-Lnk (Join-Path $oldPrograms 'Kafka voice guide.lnk') (Join-Path $legacy 'tutorial.html')

    # What runs: the old exe and the server
    Start-Process -FilePath $oldExe -ArgumentList '--minimized' -WorkingDirectory $legacy
    Start-Process -FilePath $pythonw -ArgumentList "`"$(Join-Path $legacy 'server\kafka_server.py')`"" -WorkingDirectory (Join-Path $legacy 'server')
    $running = Wait-Until { @(Get-AppProcesses).Count -ge 1 -and @(Get-KafkaServerProcesses).Count -ge 1 } 30
    Check 'setup: True Kafka TTS.exe and the server run from the old folder' $running `
        "(app $(@(Get-AppProcesses).Count), server $(@(Get-KafkaServerProcesses).Count))"
    Start-Sleep -Seconds 3   # the old exe sets up its exit event

    # ---- The update: the steps install.ps1 runs ----------------------------------------------------------------
    New-Item -ItemType Directory -Force -Path (Join-Path $kit 'app'), (Join-Path $kit 'install') | Out-Null
    Copy-Item -LiteralPath $Exe (Join-Path $kit "app\$AppExeName")
    Set-StrictMode -Version 2   # as install.ps1 runs
    try {
        $InstallDir = Resolve-KitInstallDir ''
        $moveFrom = @(Get-EarlierKitFolders $InstallDir | Where-Object {
            -not ($kit -ieq $_ -or $kit.StartsWith("$_\", 'OrdinalIgnoreCase') -or $_.StartsWith("$kit\", 'OrdinalIgnoreCase')) })
        $wasOpen = Remove-EarlierKits -InstallDir $InstallDir -User $user -MoveFrom $moveFrom
        $why = ''
    } catch { $InstallDir = $newDir; $moveFrom = @(); $wasOpen = $null; $why = "$_" }
    Set-StrictMode -Off
    Check 'install.ps1 resolves to the new folder' ($InstallDir -eq $newDir) $InstallDir
    Check 'the old folder is the one that moves' ($moveFrom.Count -eq 1 -and $moveFrom[0] -eq $legacy) ($moveFrom -join ', ')
    Check 'Remove-EarlierKits with the move runs in strict mode and says the app was open' ($wasOpen -eq $true) $why
    Check 'no process of the old exe, no server' (@(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { $LegacyAppExeNames -contains "$($_.Name)" }).Count -eq 0 -and
        @(Get-KafkaServerProcesses).Count -eq 0)
    Check 'the old tasks are gone' (@(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0)
    Check 'the old folder is gone' (-not (Test-Path -LiteralPath $legacy))
    Check 'the old Start menu folder and its shortcuts are gone' (-not (Test-Path -LiteralPath $oldPrograms))
    Check 'the old exe is gone (old folder and new)' (-not (Test-Path -LiteralPath $oldExe) -and -not (Test-Path -LiteralPath (Join-Path $newDir 'True Kafka TTS.exe')))
    Check 'the old code is gone: install\, start-server.cmd' (-not (Test-Path (Join-Path $newDir 'install')) -and -not (Test-Path (Join-Path $newDir 'start-server.cmd')))
    $serverLeft = @(Get-ChildItem -LiteralPath (Join-Path $newDir 'server') -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.Name } | Sort-Object)
    Check 'server\ keeps only the lexicon and the voice engine added by hand' (($serverLeft -join ',') -eq 'engines,lexicon.default.txt,lexicon.txt') ($serverLeft -join ',')
    $changed = @($kept.Keys | Where-Object { -not (Test-Path (Join-Path $newDir $_)) -or (Get-FileHash -LiteralPath (Join-Path $newDir $_)).Hash -ne $kept[$_] })
    Check 'models of both engines, Piper, the reference clips, the lexicon edit and the voice engine are in the new folder, byte for byte' ($changed.Count -eq 0) ($changed -join ', ')
    Check "the voice engine's link moved as a link, and what it points at stayed" ((Test-LinkPath (Join-Path $newDir 'server\engines\sovits\model')) -and
        (Test-Path -LiteralPath (Join-Path $elsewhere 'voice.ckpt')))
    $cfg = Join-Path $newDir 'venv\pyvenv.cfg'
    $newHome = Get-CfgValue $cfg 'home'
    $newPython = Join-Path $newDir 'python'
    Check "pyvenv.cfg's home is the new folder's python\" ($newHome -ieq $newPython) $newHome
    Check "pyvenv.cfg's executable and command name the new folder" ((Get-CfgValue $cfg 'executable') -ieq (Join-Path $newPython 'python.exe') -and
        (Get-CfgValue $cfg 'command') -like "*$newDir\venv*" -and (Get-CfgValue $cfg 'command') -notlike "*$legacy*") (Get-Content -LiteralPath $cfg -Raw)
    Check 'the Python environment is kept (Test-KeptVenv), not made again' (Test-Path -LiteralPath (Join-Path $newDir 'venv\.kafka-ok'))
    $prefixSaid = Invoke-Native { & (Join-Path $newDir 'venv\Scripts\python.exe') -c 'import sys; print(sys.prefix)' }
    $prefix = ([string]($prefixSaid | Select-Object -Last 1)).Trim().TrimEnd('\')
    Check 'the moved venv runs, from the new folder' ($prefix -ieq (Join-Path $newDir 'venv')) ($prefixSaid -join ' ')
    $dllNow = "$(Get-RegValue $inproc '')"
    Check "the voice's COM class points at the new folder's kafka_sapi.dll" ($dllNow -ieq (Join-Path $newDir 'kafka_sapi.dll')) $dllNow
    Check 'HKLM InstallDir is the new folder' ((Get-RegValue $SettingsKey 'InstallDir') -eq $newDir)
    Check "the player's name is kept" ((Get-RegValue $hkcu 'PlayerName') -eq 'Migration Test')
    Check 'the voice token is still there (step 5 makes it again)' (Test-Path -LiteralPath $token)
    Check 'nothing is left to move' (@(Get-EarlierKitFolders $newDir).Count -eq 0)

    # Then install.ps1 makes the folder admin-only where needed, copies the app and the server, and registers both
    $protected = Protect-InstallFolder $InstallDir
    Check 'Protect-InstallFolder: the new folder counts as Program Files' ($protected -eq '') $protected
    $appExe = Install-AppExe -Kit $kit -InstallDir $InstallDir
    Check 'Install-AppExe copies Koaxia TTS.exe into the new folder' ($appExe -eq (Join-Path $newDir $AppExeName) -and (Test-Path -LiteralPath $appExe))
    $newPythonw = Join-Path $newDir 'venv\Scripts\pythonw.exe'
    Write-Stub (Join-Path $newDir 'server\kafka_server.py') $sleeper
    Write-Stub (Join-Path $newDir 'tutorial.html') '<!doctype html><title>guide</title>'
    Register-ServerTask -Task $TaskName -Pythonw $newPythonw -ServerArgs @("`"$(Join-Path $newDir 'server\kafka_server.py')`"") -WorkingDirectory (Join-Path $newDir 'server') -User $user
    $lnk = New-AppShortcut -InstallDir $InstallDir -AppExe $appExe
    $glnk = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $newPrograms $GuideShortcutName))
    $glnk.TargetPath = Join-Path $newDir 'tutorial.html'
    $glnk.Save()
    Register-StudioTrayTask -Task $TrayTaskName -Exe $appExe -User $user
    Start-ScheduledTask -TaskName $TrayTaskName
    $byTask = Wait-Until { @(Get-AppProcesses).Count -ge 1 } 30
    if (-not $byTask) {
        Write-Host 'note: the logon task did not start the app here (no interactive session on this runner): starting it as the task would'
        Start-Process -FilePath $appExe -ArgumentList '--minimized' -WorkingDirectory $newDir
        [void](Wait-Until { @(Get-AppProcesses).Count -ge 1 } 30)
    }
    Start-Sleep -Seconds 3
    $apps = @(Get-AppProcesses)
    Check 'exactly one app process: Koaxia TTS.exe from the new folder' ($apps.Count -eq 1 -and "$($apps[0].ExecutablePath)" -eq $appExe) `
        (@($apps | ForEach-Object { "$($_.ProcessId) $($_.ExecutablePath) $($_.CommandLine)" }) -join '; ')
    $server = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    $tray = Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue
    $serverExe = if ($server) { "$(@($server.Actions | Where-Object { $_ })[0].Execute)".Trim([char]34) } else { '' }
    $trayExe = if ($tray) { "$(@($tray.Actions | Where-Object { $_ })[0].Execute)".Trim([char]34) } else { '' }
    Check 'the tasks keep their names and point into the new folder' ($serverExe -eq $newPythonw -and $trayExe -eq $appExe) "(server [$serverExe], tray [$trayExe])"
    Check "the tasks' descriptions say Koaxia TTS" ("$($server.Description)" -like 'Koaxia TTS:*' -and "$($tray.Description)" -like 'Koaxia TTS:*')
    $shell = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
    Check 'Start menu > Koaxia TTS > Koaxia TTS opens the new exe' ($lnk -eq (Join-Path $newPrograms $AppShortcutName) -and $shell.TargetPath -eq $appExe)
    Check 'Start menu > Koaxia TTS > Koaxia TTS guide is there' (Test-Path -LiteralPath (Join-Path $newPrograms $GuideShortcutName))
    Check 'no Kafka voice Start menu folder came back' (-not (Test-Path -LiteralPath $oldPrograms))

    # ---- An earlier folder that moves into a folder that exists: what it lacks, model by model -----------------------
    Stop-Ours
    $second = Join-Path $fakePF 'KafkaTTS'
    Write-Stub (Join-Path $second 'kit-version.txt') 'kit-v0.12.3 (def5678)'
    Write-Stub (Join-Path $second 'server\kafka_server.py') '# old code'
    foreach ($f in 'lexicon.txt', 'lexicon.default.txt') { Write-Stub (Join-Path $second "server\$f") "an older lexicon`n" }   # not edited
    $extraHash = Write-Random (Join-Path $second 'models\Extra-Engine--voice\weights.bin') 31
    $qwen = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors'   # the same in both (another one would keep the old folder)
    New-Item -ItemType Directory -Force -Path (Split-Path (Join-Path $second $qwen)) | Out-Null
    Copy-Item -LiteralPath (Join-Path $newDir $qwen) -Destination (Join-Path $second $qwen)
    # Its engine.json gives a full path into the folder that moves
    [void](Write-Engine $second 'extra' ("$second\models\mine".Replace('\', '\\')))
    Set-StrictMode -Version 2
    $warned = @()
    try {
        $said = @(Move-EarlierKitFolder -From $second -To $newDir 3>&1)
        $warned = @($said | Where-Object { $_ -is [Management.Automation.WarningRecord] } | ForEach-Object { "$_" })
        $movedSome = @($said | Where-Object { $_ -isnot [Management.Automation.WarningRecord] })
        $movedSome = if ($movedSome.Count -eq 1) { $movedSome[0] } else { "$($movedSome.Count) values" }   # one, and nothing else, comes back
        $why = ''
    } catch { $movedSome = $null; $why = "$_" }
    Set-StrictMode -Off
    Check 'Move-EarlierKitFolder into an existing folder runs in strict mode, never throws, and says it moved' ($movedSome -eq $true) $why
    $extra = Join-Path $newDir 'models\Extra-Engine--voice\weights.bin'
    Check 'a model the new folder lacked moved' ((Test-Path -LiteralPath $extra) -and (Get-FileHash -LiteralPath $extra).Hash -eq $extraHash)
    Check "a model the new folder has stays as it is" ((Get-FileHash -LiteralPath (Join-Path $newDir $qwen)).Hash -eq $kept[$qwen])
    Check 'the lexicon the new folder has stays as it is' ((Get-FileHash -LiteralPath (Join-Path $newDir 'server\lexicon.txt')).Hash -eq $kept['server\lexicon.txt'])
    $newEngines = Join-Path $newDir 'server\engines'
    Check 'a voice engine the new folder lacked moved whole, and stays on' ((Test-Path -LiteralPath (Join-Path $newEngines 'extra\engine.json')) -and
        (Test-Path -LiteralPath (Join-Path $newEngines 'extra\deps\pkg\__init__.py')))
    Check 'one that names the folder that moved is said, with what to change' (
        @($warned | Where-Object { $_ -like '*voice engine extra names the folder that moved*' -and $_.Contains("change $second to $newDir") }).Count -eq 1) ($warned -join '; ')
    Check 'what was left of that folder is gone' (-not (Test-Path -LiteralPath $second))
    # A voice engine the new folder has one of the same name for: neither goes, so the old folder stays
    Write-Stub (Join-Path $second 'kit-version.txt') 'kit-v0.13.3 (abc1234)'
    $clash = Write-Engine $second 'sovits' 'another one'
    Set-StrictMode -Version 2
    try { $movedClash = Move-EarlierKitFolder -From $second -To $newDir; $why = '' } catch { $movedClash = $null; $why = "$_" }
    Set-StrictMode -Off
    Check 'a voice engine of the same name in both folders: both stay, and so does the old folder' ($movedClash -eq $false -and
        (Get-Content -LiteralPath (Join-Path $clash 'engine.json') -Raw) -like '*another one*' -and
        (Get-FileHash -LiteralPath (Join-Path $newEngines 'sovits\engine.json')).Hash -eq $kept['server\engines\sovits\engine.json']) "$movedClash $why"
    # A folder users could change (not in Program Files, permissions as they come): locked before anything moves out of it.
    # Its models move, and its voice engines too, but turned off; nothing is left
    $openDir = Join-Path $root 'Open\KafkaTTS'
    Write-Stub (Join-Path $openDir 'kit-version.txt') 'kit-v0.13.3 (abc1234)'
    Write-Stub (Join-Path $openDir 'models\Open-Engine--voice\weights.bin') 'a model'
    [void](Write-Engine $openDir 'open')
    $realMove = ${function:Move-KitItem}
    $script:movesLocked = @()
    function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl, [scriptblock]$Placed = { }) { $script:movesLocked += (Test-OnlyAdminsChange $openDir); & $realMove $Item $Target -ResetAcl:$ResetAcl -Placed $Placed }
    Set-StrictMode -Version 2
    try { $movedOpen = Move-EarlierKitFolder -From $openDir -To $newDir; $why = '' } catch { $movedOpen = $null; $why = "$_" } finally { Set-Item -Path function:Move-KitItem -Value $realMove }
    Set-StrictMode -Off
    Check 'a folder users could change is locked before anything moves out of it' ($script:movesLocked.Count -ge 2 -and $script:movesLocked -notcontains $false) ($script:movesLocked -join ', ')
    Check 'a voice engine in it moves whole but turned off, its model moves, and nothing is left there' ($movedOpen -eq $true -and
        (Test-Path -LiteralPath (Join-Path $newEngines 'open\engine.json.off')) -and -not (Test-Path -LiteralPath (Join-Path $newEngines 'open\engine.json')) -and
        (Test-Path -LiteralPath (Join-Path $newEngines 'open\deps\pkg\__init__.py')) -and (Test-Path -LiteralPath (Join-Path $newDir 'models\Open-Engine--voice\weights.bin')) -and
        -not (Test-Path -LiteralPath $openDir)) "$movedOpen $why"
    # One that cannot be locked (it has a link in it) stays whole: nothing in it is moved or touched
    $openLinked = Join-Path $root 'Open with a link\KafkaTTS'
    Write-Stub (Join-Path $openLinked 'kit-version.txt') 'kit-v0.13.3 (abc1234)'
    Write-Stub (Join-Path $openLinked 'models\Linked-Engine--voice\weights.bin') 'a model'
    $linkedEngine = Write-Engine $openLinked 'stays'
    New-Item -ItemType Junction -Path (Join-Path $openLinked 'models\elsewhere') -Target $elsewhere | Out-Null
    Set-StrictMode -Version 2
    try { $said = @(Move-EarlierKitFolder -From $openLinked -To $newDir 3>&1); $why = '' } catch { $said = @(); $why = "$_" }
    Set-StrictMode -Off
    $told = @($said | Where-Object { $_ -is [Management.Automation.WarningRecord] } | ForEach-Object { "$_" }) -join '; '
    Check 'a folder users could change that cannot be locked stays whole, and why is said' (@($said | Where-Object { $_ -is [bool] }) -contains $false -and $told -like '*could not be locked first*' -and
        (Test-Path -LiteralPath (Join-Path $linkedEngine 'engine.json')) -and (Test-Path -LiteralPath (Join-Path $openLinked 'models\Linked-Engine--voice\weights.bin')) -and
        -not (Test-Path -LiteralPath (Join-Path $newDir 'models\Linked-Engine--voice'))) "$told $why"
    [IO.Directory]::Delete((Join-Path $openLinked 'models\elsewhere'), $false)
    $note = Get-AddedEnginesNote $newDir
    Check 'the end of the install names the engines it kept, turned off and did not move' ($note -like 'kept extra, sovits; kept but turned off: open (*; not moved: *' -and
        $note.Contains($clash) -and $note.Contains((Join-Path $openLinked 'server\engines'))) $note
    # What an earlier update could not move (a file was in use) is still the player's. An item both folders have keeps the old
    # one when something would be lost with it, and only then; a clip the new one lacks moves in beside its own
    $left = Join-Path $fakePF 'KafkaTTS left behind'
    $extraModel = 'models\Extra-Engine--voice'
    $kitText = [IO.File]::ReadAllText((Join-Path (Split-Path $install -Parent) 'refs\kafka_ref_clean.txt')).Replace("`r`n", "`n")
    foreach ($case in @(@("a clip of the player's by the name of the kit's", 'refs\kafka_ref_clean.wav'), @("lexicon edits", 'server\lexicon.txt'), @('the rest of a model that moved in part', "$extraModel\second.bin"),
                        @('a file of a model whose copy here is cut short', "$extraModel\weights.bin"), @('', 'refs\my_clip.wav'), @('', 'refs\kafka_ref_clean.txt', $kitText))) {
        Write-Stub (Join-Path $left 'kit-version.txt') 'kit-v0.13.4 (abc1234)'
        Write-Stub (Join-Path $left 'server\lexicon.default.txt') "the kit's`n"
        $leftFile = Join-Path $left $case[1]
        Write-Stub $leftFile $(if ($case.Count -gt 2) { $case[2] } else { 'left behind' })
        Set-StrictMode -Version 2
        try { $said = @(Move-EarlierKitFolder -From $left -To $newDir 3>&1 6>&1 | ForEach-Object { "$_" }) -join '; ' } catch { $said = "threw: $_" }
        Set-StrictMode -Off
        if ($case[0]) {
            Check "left behind by an earlier update: $($case[0]) keeps the old folder, and is named" ((Test-Path -LiteralPath $leftFile) -and $said.Contains($leftFile)) $said
        } else {
            Check "left behind by an earlier update: a folder with nothing that would be lost goes ($(Split-Path $case[1] -Leaf))" (-not (Test-Path -LiteralPath $left) -and
                ($case[1] -ne 'refs\my_clip.wav' -or (Test-Path -LiteralPath (Join-Path $newDir $case[1])))) $said
        }
        if (Test-Path -LiteralPath $left) { Remove-Item -LiteralPath $left -Recurse -Force }
    }
    # A model to another drive: whole or not at all (CI's second drive; a PC with one drive skips this)
    $otherDrive = Join-Path $env:SystemDrive '\kafka_other_drive'
    $farModel = Join-Path $newDir 'models\far-model'
    if ([IO.Path]::GetPathRoot($otherDrive) -ine [IO.Path]::GetPathRoot($newDir)) {
        try {
            Write-Stub (Join-Path $otherDrive 'model\config.json') '{}'
            Write-Stub (Join-Path $otherDrive 'model\sub\weights.bin') 'weights'
            $inUse = [IO.File]::Open((Join-Path $otherDrive 'model\sub\weights.bin'), 'Open', 'Read', 'None')
            try { $movedFar = Move-KitItem (Join-Path $otherDrive 'model') $farModel 3>$null } finally { $inUse.Dispose() }
            Check 'Move-KitItem to another drive: a copy that stops leaves the old one whole and nothing here' (-not $movedFar -and (Test-Path -LiteralPath (Join-Path $otherDrive 'model\config.json')) -and
                -not (Test-Path -LiteralPath $farModel) -and -not (Test-Path -LiteralPath "$farModel.copying"))
            New-Item -ItemType Junction -Path (Join-Path $otherDrive 'model\link') -Target $elsewhere | Out-Null
            $movedFar = Move-KitItem (Join-Path $otherDrive 'model') $farModel 3>$null
            Check 'Move-KitItem to another drive: one with a link in it stays whole' (-not $movedFar -and (Test-Path -LiteralPath (Join-Path $otherDrive 'model\config.json')) -and -not (Test-Path -LiteralPath $farModel))
            [IO.Directory]::Delete((Join-Path $otherDrive 'model\link'), $false)
            $movedFar = Move-KitItem (Join-Path $otherDrive 'model') $farModel
            Check 'Move-KitItem to another drive: then it moves whole' ($movedFar -and (Test-Path -LiteralPath (Join-Path $farModel 'sub\weights.bin')) -and -not (Test-Path -LiteralPath (Join-Path $otherDrive 'model')) -and
                -not (Test-Path -LiteralPath "$farModel.copying"))
            # robocopy ended part way gives 1, as a finished copy does. The old one stays whole, and the player is told
            $cutFrom = Join-Path $otherDrive 'cut'
            $cutBig = Join-Path $cutFrom 'sub\weights.bin'
            foreach ($case in @(@('a model', (Join-Path $newDir 'models\cut'), (Join-Path $newDir 'models\cut.copying')),
                                @('a voice engine', (Join-Path $newEngines 'cut'), (Join-Path $newDir 'server\engines-copying\cut')))) {
                for ($try = 1; $try -le 5; $try++) {
                    if (-not (Test-Path -LiteralPath $cutBig)) { Write-Stub (Join-Path $cutFrom 'config.json') '{}'; Write-Big $cutBig }
                    $ender = Start-CopyEnder (Join-Path $case[2] 'sub\weights.bin')
                    $said = @(if ($case[0] -eq 'a model') { Move-KitItem $cutFrom $case[1] 3>&1 } else { Copy-EngineToDrive $cutFrom $case[1] (Split-Path $case[2]) 3>&1 })
                    $ender.WaitForExit()
                    $moved = @($said | Where-Object { $_ -is [bool] })
                    if ($ender.ExitCode -eq 0 -and $moved.Count -eq 1 -and -not $moved[0]) { break }
                    # The copy was done before it could be ended: once more. (Half a copy taken for a whole one fails all five.)
                    Remove-Item -LiteralPath $case[1] -Recurse -Force -ErrorAction SilentlyContinue
                }
                $told = @($said | Where-Object { $_ -is [Management.Automation.WarningRecord] } | ForEach-Object { "$_" }) -join '; '
                Check "$($case[0]) whose copy to another drive is ended part way stays whole where it is, and is named" ($ender.ExitCode -eq 0 -and $moved.Count -eq 1 -and -not $moved[0] -and
                    (Test-Path -LiteralPath $cutBig) -and (Get-Item -LiteralPath $cutBig).Length -eq 1GB -and (Test-Path -LiteralPath (Join-Path $cutFrom 'config.json')) -and
                    -not (Test-Path -LiteralPath $case[1]) -and -not (Test-Path -LiteralPath $case[2]) -and
                    $told.Contains($cutFrom) -and $told -like '*stopped part way*stays where it is*') "(try $try, taskkill said $($ender.ExitCode), moved [$($moved -join ', ')]) $told"
            }
        } finally { Remove-Item -LiteralPath $otherDrive -Recurse -Force -ErrorAction SilentlyContinue }
    } else { Write-Host 'note: one drive only: the move to another drive is not checked here' }
    # Across drives an engine is copied whole, then removed from the old folder; when the copy fails the old one stays whole
    $copyFrom = Write-Engine (Join-Path $root 'Other drive') 'far'
    $copyTo = Join-Path $newEngines 'far'
    $part = Join-Path $newDir 'server\engines-copying'
    $copied = Copy-EngineToDrive $copyFrom $copyTo $part
    Check 'Copy-EngineToDrive: whole in its place, gone from the old one, nothing left between' ($copied -and
        (Test-Path -LiteralPath (Join-Path $copyTo 'deps\pkg\__init__.py')) -and -not (Test-Path -LiteralPath $copyFrom) -and -not (Test-Path -LiteralPath $part))
    $copyFrom = Write-Engine (Join-Path $root 'Other drive') 'stuck'
    $inUse = [IO.File]::Open((Join-Path $copyFrom 'backend.py'), 'Open', 'Read', 'None')   # cannot be read, so not copied
    try { $copied = Copy-EngineToDrive $copyFrom (Join-Path $newEngines 'stuck') $part } finally { $inUse.Dispose() }
    Check 'Copy-EngineToDrive: one that cannot be copied stays whole where it is' (-not $copied -and (Test-Path -LiteralPath (Join-Path $copyFrom 'engine.json')) -and
        (Test-Path -LiteralPath (Join-Path $copyFrom 'deps\pkg\__init__.py')) -and -not (Test-Path -LiteralPath (Join-Path $newEngines 'stuck')) -and -not (Test-Path -LiteralPath $part))
    # A folder that is not the kit's never moves
    $notKit = Join-Path $root 'NotKit'
    Write-Stub (Join-Path $notKit 'models\mine.bin') 'not the kit'
    $movedNot = Move-EarlierKitFolder -From $notKit -To $newDir
    Check "a folder that is not the kit's is left alone" (-not $movedNot -and (Test-Path -LiteralPath (Join-Path $notKit 'models\mine.bin')) -and
        -not (Test-Path -LiteralPath (Join-Path $newDir 'models\mine.bin')))
    # An install folder in Program Files that was opened to users (by the player, say): locked first, then moved. Its models and
    # lexicon come along, its voice engines too, but turned off; what runs as administrator does not
    $opened = Join-Path $fakePF 'KafkaTTS opened'
    $toNew = Join-Path $fakePF 'Koaxia TTS after opened'
    foreach ($f in 'kit-version.txt', 'venv\pyvenv.cfg', 'python\python.exe', 'models\Open-Engine--voice\weights.bin', 'server\lexicon.txt') { Write-Stub (Join-Path $opened $f) 'x' }
    [void](Write-Engine $opened 'theirs')
    [void](Invoke-Native { & (Join-Path $env:SystemRoot 'System32\icacls.exe') $opened /grant '*S-1-5-32-545:(OI)(CI)M' /Q })
    $wasTrusted = Test-OnlyAdminsChange $opened
    Set-StrictMode -Version 2
    try { $movedOpened = Move-EarlierKitFolder -From $opened -To $toNew; $why = '' } catch { $movedOpened = $null; $why = "$_" }
    Set-StrictMode -Off
    $weights = Join-Path $toNew 'models\Open-Engine--voice\weights.bin'
    Check 'an install in Program Files that was opened to users: models, lexicon and engines (turned off) move, what runs does not' (-not $wasTrusted -and $movedOpened -eq $true -and
        (Test-Path -LiteralPath $weights) -and (Test-Path -LiteralPath (Join-Path $toNew 'server\lexicon.txt')) -and -not (Test-Path -LiteralPath (Join-Path $toNew 'venv')) -and
        -not (Test-Path -LiteralPath (Join-Path $toNew 'python')) -and (Test-Path -LiteralPath (Join-Path $toNew 'server\engines\theirs\engine.json.off')) -and
        -not (Test-Path -LiteralPath $opened)) "trusted: $wasTrusted, moved: $movedOpened $why"
    Check 'and the new folder has its own permissions, down to what moved' ((Test-OnlyAdminsChange $toNew) -and (Test-LockedPath $weights) -and (Test-LockedPath (Split-Path $weights)))
} finally {
    Set-StrictMode -Off
    Stop-Ours
    Remove-Tasks
    Remove-TestShortcuts
    $env:ProgramFiles = $savedProgramFiles
    Remove-Item -LiteralPath $token -Recurse -Force -ErrorAction SilentlyContinue
    if ($hadClassKey -and $null -ne $savedInproc) {
        Set-ItemProperty -LiteralPath $inproc -Name '(default)' -Value $savedInproc
    } elseif (-not $hadClassKey) {
        Remove-Item -LiteralPath $classKey -Recurse -Force -ErrorAction SilentlyContinue
    }
    if (-not $hadSettingsKey) {
        Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
    } elseif ($null -ne $savedInstallDir) {
        Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $savedInstallDir
    } else {
        Remove-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -ErrorAction SilentlyContinue
    }
    Remove-ItemProperty -LiteralPath $SettingsKey -Name 'MovedFrom' -ErrorAction SilentlyContinue
    if ($null -ne $savedName) { Set-ItemProperty $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all migration checks passed'
exit 0
