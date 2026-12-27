<#
.SYNOPSIS
  The clean reinstall of Alpha 0.13.0 over a simulated 0.12.2 install, on Windows PowerShell 5.1, with the real
  True Kafka TTS.exe. Run by the windows job of .github/workflows/app.yml (it needs administrator rights, as CI
  runners have, and makes and removes its own tasks, shortcuts and registry keys).

.DESCRIPTION
  The 0.12.2 install as it was left on players' PCs: its server task with a logon trigger and a 5-minute repeat, its
  Python tray task, the tray as a pair of venv pythonw processes, helper-ui.ps1 running, an older exe running, the
  server and its worker, every older shortcut, the voice registered, voice models of two engines, an edited
  lexicon, the quit flag and the restarts record. Then the steps install.ps1 runs for the app (the same common.ps1
  functions: Remove-EarlierKits, Install-AppExe, Register-ServerTask, New-AppShortcut, Register-StudioTrayTask).
  Checked: exactly one app process, two tasks with the new definitions and no 5-minute trigger, the old
  shortcuts gone and the new one pointing at the exe with the app's id, the models, the voice engines added by hand
  and the player's settings in place, the old code gone; a second reinstall (0.13 over 0.13) closes the app through
  its exit event and keeps the venv; the voicepack's own Kafka voice is kept through three installs and put back by
  uninstall.ps1, which removes the exe, its shortcut and both tasks. Exits 1 on any failure.

  -Engine rust runs the same checks against the installer in the exe (R3): every common.ps1 function the checks
  call is replaced by the test build's `--install-step` of the Rust function that ports it (-StepExe, built with
  the test-hooks feature), and uninstall.ps1 by `--uninstall`. The checks themselves do not change.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\reinstall_checks.ps1 -Exe "C:\a\Koaxia TTS.exe"
  powershell -ExecutionPolicy Bypass -File install\tests\reinstall_checks.ps1 -Exe "C:\a\Koaxia TTS.exe" -Engine rust -StepExe C:\t\true_kafka_tts.exe
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Python = 'python',
    [ValidateSet('ps', 'rust')][string]$Engine = 'ps',
    [string]$StepExe,
    # The real ONNX Runtime and DirectML (tools/kit.py runtime): the uninstall that keeps the files takes them out too
    [string]$Runtime
)
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}

. (Join-Path $install 'common.ps1')

if ($Engine -eq 'rust') { . (Join-Path $PSScriptRoot 'rust_steps.ps1') }
. (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'app\shell\tests\windows.ps1')   # [KafkaWindows]

$root = if (Test-Path 'D:\') { 'D:\kafka_reinstall' } else { Join-Path ([IO.Path]::GetTempPath()) 'kafka_reinstall' }
$dir = Join-Path $root 'KafkaTTS'
$kit = Join-Path $root 'kit'
$oldApp = Join-Path $root 'old\True Kafka TTS.exe'
$user = "$env:USERDOMAIN\$env:USERNAME"
$data = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
$programs = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName
$desktop = [Environment]::GetFolderPath('CommonDesktopDirectory')
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$savedName = Get-RegValue $hkcu 'PlayerName'
$tokenKey = 'KafkaTTS_ReinstallTest'
$token = "$VoicesTokens\$tokenKey"
$classKey = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid"
$otherClsid = '{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c30}'   # a stand-in for the voicepack's engine
$otherClassKey = "HKLM:\SOFTWARE\Classes\CLSID\$otherClsid"
$testKeys = 'HKCU:\SOFTWARE\KafkaTTS_ReinstallTest'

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
function New-Lnk([string]$Path, [string]$Target, [string]$Arguments = '') {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    $l = (New-Object -ComObject WScript.Shell).CreateShortcut($Path)
    $l.TargetPath = $Target
    $l.Arguments = $Arguments
    $l.Save()
}
function Get-AppProcesses {
    # The app itself: True Kafka TTS.exe, not its speak mode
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
function Get-TreeText([string]$Folder) {
    # Every file in $Folder with its hash and every link by its name (never looked behind), as one text to compare
    $lines = @()
    $todo = New-Object Collections.Generic.Stack[string]
    if (Test-Path -LiteralPath $Folder) { $todo.Push($Folder) }
    while ($todo.Count) {
        foreach ($entry in [IO.Directory]::GetFileSystemEntries($todo.Pop())) {
            $attr = [IO.File]::GetAttributes($entry)
            $name = $entry.Substring($Folder.Length)
            if ($attr -band [IO.FileAttributes]::ReparsePoint) { $lines += "link $name" }
            elseif ($attr -band [IO.FileAttributes]::Directory) { $todo.Push($entry) }
            else { $lines += "file $name $((Get-FileHash -LiteralPath $entry).Hash)" }
        }
    }
    return (($lines | Sort-Object) -join "`n")
}
function Write-Engine([string]$InstallFolder, [string]$Name) {
    # A voice engine as docs/ADD_AN_ENGINE.md has the player add one: engine.json, code, a lexicon, packages, weights
    $at = Join-Path $InstallFolder "server\engines\$Name"
    Write-Stub (Join-Path $at 'engine.json') "{`"id`": `"$Name`", `"name`": `"$Name`", `"module`": `"backend`", `"class`": `"B`", `"enabled`": true}"
    Write-Stub (Join-Path $at 'backend.py') "# $Name"
    Write-Stub (Join-Path $at 'lexicon.txt') "breakroom = break room`n"
    Write-Stub (Join-Path $at 'deps\pkg\__init__.py') '# a package'
    Write-Stub (Join-Path $at 'deps\pkg\__pycache__\pkg.pyc') 'compiled'
    Write-Stub (Join-Path $at 'weights\voice.ckpt') "weights of $Name"
    return $at
}
function New-Venv([string]$Kit) {
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    & $Python -m venv (Join-Path $dir 'venv') 2>&1 | Out-Null
    $ErrorActionPreference = $saved
    Set-Content -LiteralPath (Join-Path $dir 'venv\.kafka-ok') -Value "installed 2026-12-01T10:00:00, kit $Kit"
}

Stop-Ours
Remove-Tasks
Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
try {
    # ---- The 0.12.2 install, as players have it --------------------------------------------------------------
    New-Item -ItemType Directory -Force -Path $root | Out-Null
    if ($Engine -eq 'rust') {
        # The Rust installer also refuses a custom folder under one a user who is not an administrator could rename
        # (a deferred item of PR #57): the test's own root is made admin-only, as a drive's own folder would be.
        Set-Acl -LiteralPath $root -AclObject (New-AdminOnlyAcl)
    } else {
        # As kits since 0.13.0 leave a folder of the player's choosing, and Program Files is: the clean reinstall locks one that
        # is not before it removes anything (elevated_checks.ps1), and refuses one with links in it
        [void][IO.Directory]::CreateDirectory($dir, (New-AdminOnlyAcl))
    }
    New-Item -ItemType Directory -Force -Path $dir, $kit, (Split-Path $oldApp), $data | Out-Null
    New-Venv 'kit-v0.12.2 (fe8886b)'
    $pythonw = Join-Path $dir 'venv\Scripts\pythonw.exe'
    $sleeper = "import time`nwhile True:`n    time.sleep(1)`n"
    Write-Stub (Join-Path $dir 'server\kafka_server.py') $sleeper
    Write-Stub (Join-Path $dir 'server\kafkatts\httpd.py') '# old code'
    Write-Stub (Join-Path $dir 'server\lexicon.default.txt') "Kafka KAHF-kah`n"
    Write-Stub (Join-Path $dir 'server\lexicon.txt') "Kafka KAHF-kah`nArthas AR-thus`n"
    foreach ($f in 'install.ps1', 'common.ps1') { Write-Stub (Join-Path $dir "install\$f") '# an older kit copied its install folder' }
    Write-Stub (Join-Path $dir 'kafka_tray.py') $sleeper
    Write-Stub (Join-Path $dir 'helper-ui.ps1') 'Start-Sleep -Seconds 900'
    Write-Stub (Join-Path $dir 'start-server.cmd') '@echo off'
    # A junction inside the old server folder: removing the folder must not follow it.
    $outsideFile = Join-Path $root 'outside\precious.txt'
    Write-Stub $outsideFile 'not the kit'
    New-Item -ItemType Junction -Path (Join-Path $dir 'server\linked') -Target (Join-Path $root 'outside') | Out-Null
    Write-Stub (Join-Path $dir 'notkit\server\keep.txt') 'someone else'
    Write-Stub (Join-Path $dir 'kit-version.txt') 'kit-v0.12.2 (fe8886b)'
    $models = @{}
    foreach ($m in 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors', 'models\Another-Engine--voice\weights.bin',
                   'piper\en_US-kafka-medium.onnx', 'refs\kafka_ref_clean.wav') {
        $bytes = New-Object byte[] 65536
        (New-Object Random 7).NextBytes($bytes)
        New-Item -ItemType Directory -Force -Path (Split-Path (Join-Path $dir $m)) | Out-Null
        [IO.File]::WriteAllBytes((Join-Path $dir $m), $bytes)
        $models[$m] = (Get-FileHash -LiteralPath (Join-Path $dir $m)).Hash
    }
    # Voice engines the player added: one whose model is a link to elsewhere, a copy of the kit's example they changed,
    # and one that is itself a link
    $added = Write-Engine $dir 'sovits'
    New-Item -ItemType Junction -Path (Join-Path $added 'model') -Target (Join-Path $root 'outside') | Out-Null
    [void](Write-Engine $dir 'tone')
    New-Item -ItemType Junction -Path (Join-Path $dir 'server\engines\linked') -Target (Join-Path $root 'outside') | Out-Null
    $enginesBefore = Get-TreeText (Join-Path $dir 'server\engines')
    Check 'setup: three voice engines added by hand, with two links' (@($enginesBefore -split "`n" | Where-Object { $_ -like 'link *' }).Count -eq 2 -and
        @($enginesBefore -split "`n").Count -eq 14) $enginesBefore
    $downloaded = Join-Path $data 'models\reinstall-test--engine\weights.bin'
    Write-Stub $downloaded 'a model the Models tab downloaded'
    Write-Stub (Join-Path $data 'voice-settings.json') '{"idle_unload_minutes": 10}'
    Write-Stub (Join-Path $data 'app-quit.flag') 'quit'
    Write-Stub (Join-Path $data 'restarts.txt') '1'
    Copy-Item -LiteralPath $Exe $oldApp
    Confirm-Key $hkcu
    Set-ItemProperty $hkcu -Name 'PlayerName' -Value 'Reinstall Test'
    Confirm-Key "$classKey\InprocServer32"
    Set-ItemProperty "$classKey\InprocServer32" -Name '(default)' -Value (Join-Path $dir 'kafka_sapi.dll')
    Confirm-Key $token
    Set-ItemProperty $token -Name 'CLSID' -Value $Clsid

    # 0.12.2's tasks: the server at logon and every 5 minutes, the Python tray at logon
    $serverAction = New-ScheduledTaskAction -Execute $pythonw -Argument "`"$(Join-Path $dir 'server\kafka_server.py')`"" -WorkingDirectory (Join-Path $dir 'server')
    $triggers = @((New-ScheduledTaskTrigger -AtLogOn -User $user),
                  (New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(30) -RepetitionInterval (New-TimeSpan -Minutes 5)))
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
    Register-ScheduledTask -TaskName $TaskName -Action $serverAction -Trigger $triggers -Principal $principal -Force | Out-Null
    $trayAction = New-ScheduledTaskAction -Execute $pythonw -Argument "`"$(Join-Path $dir 'kafka_tray.py')`"" -WorkingDirectory $dir
    Register-ScheduledTask -TaskName $TrayTaskName -Action $trayAction -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $user) -Principal $principal -Force | Out-Null
    $five = @((Get-ScheduledTask -TaskName $TaskName).Triggers | Where-Object { $_.Repetition -and "$($_.Repetition.Interval)" -eq 'PT5M' })
    Check 'setup: the old server task repeats every 5 minutes' ($five.Count -eq 1)

    # Every older shortcut
    $psExe = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    New-Lnk (Join-Path $programs 'Kafka voice tray.lnk') $pythonw "`"$(Join-Path $dir 'kafka_tray.py')`""
    New-Lnk (Join-Path $programs 'True Kafka Voice Studio.lnk') $psExe "-File `"$(Join-Path $dir 'helper-ui.ps1')`""
    New-Lnk (Join-Path $programs 'True Kafka TTS.lnk') $psExe "-File `"$(Join-Path $dir 'helper-ui.ps1')`""
    New-Lnk (Join-Path $programs 'Kafka voice guide.lnk') (Join-Path $dir 'tutorial.html')
    New-Lnk (Join-Path $desktop 'Test Kafka Voice.lnk') (Join-Path $dir 'Test Kafka Voice.cmd')
    New-Lnk (Join-Path $desktop 'Kafka Doctor.lnk') (Join-Path $dir 'Kafka Doctor.cmd')

    # What runs: helper-ui.ps1, the tray pair (the venv's pythonw and the interpreter it starts), the server and
    # its worker, and an older exe in another folder
    Start-Process -FilePath $psExe -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $dir 'helper-ui.ps1')`""
    Start-Process -FilePath $pythonw -ArgumentList "`"$(Join-Path $dir 'kafka_tray.py')`""
    Start-Process -FilePath $pythonw -ArgumentList "`"$(Join-Path $dir 'server\kafka_server.py')`""
    Start-Process -FilePath $pythonw -ArgumentList "`"$(Join-Path $dir 'server\kafka_server.py')`"", '--worker'
    Start-Process -FilePath $oldApp -ArgumentList '--minimized'
    # What speaks for the server in Rust, after a server that is gone: programs of those names that only wait
    $orphans = Join-Path $root 'outlived'
    New-Item -ItemType Directory -Force -Path $orphans | Out-Null
    Add-Type -OutputType WindowsApplication -OutputAssembly "$orphans\koaxia-phonemes.exe" -TypeDefinition 'class Waits { static void Main() { System.Threading.Thread.Sleep(600000); } }'
    Copy-Item "$orphans\koaxia-phonemes.exe" "$orphans\Koaxia TTS.exe"
    $outlived = @((Start-Process -FilePath "$orphans\Koaxia TTS.exe" -ArgumentList '--voice-worker', '--port', '1' -PassThru),
                  (Start-Process -FilePath "$orphans\Koaxia TTS.exe" -ArgumentList '--backup-voice' -PassThru),
                  (Start-Process -FilePath "$orphans\koaxia-phonemes.exe" -PassThru))
    $running = Wait-Until { @(Get-TrayProcesses).Count -ge 2 -and @(Get-KafkaServerProcesses).Count -ge 5 -and @(Get-VoiceStudioProcesses).Count -ge 2 } 30
    Check 'setup: helper-ui.ps1, the tray pair, the server, its worker and an older exe run' $running `
        "(app $(@(Get-VoiceStudioProcesses).Count), tray $(@(Get-TrayProcesses).Count), server $(@(Get-KafkaServerProcesses).Count))"
    $asApp = @(Get-VoiceStudioProcesses | ForEach-Object { $_.ProcessId })
    Check 'setup: what speaks for the server runs, and none of it counts as the open app' (
        @($outlived | Where-Object { $_.HasExited -or $asApp -contains $_.Id }).Count -eq 0)
    Start-Sleep -Seconds 3   # the older exe sets up its exit event

    # The kit's pins name PyTorch and the voice packages, which a runner does not have: here the pins are what this
    # venv has (pip's version), so it stands for a venv that matches; a stale pin is checked below.
    $pipProbe = 'import importlib.metadata as m; print(m.version(''pip''))'
    $pipSaid = @(& (Join-Path $dir 'venv\Scripts\python.exe') -c $pipProbe)
    $pipVersion = ([string]($pipSaid | Select-Object -Last 1)).Trim()
    $VenvPins = [ordered]@{ 'pip' = $pipVersion }

    # ---- The clean reinstall: the steps install.ps1 runs ---------------------------------------------------
    New-Item -ItemType Directory -Force -Path (Join-Path $kit 'app') | Out-Null
    Copy-Item -LiteralPath $Exe (Join-Path $kit "app\$AppExeName")
    if ($Runtime) { Get-ChildItem -LiteralPath $Runtime -File | Copy-Item -Destination (Join-Path $kit 'app') }
    Set-StrictMode -Version 2   # as install.ps1 runs
    try { $wasOpen = Remove-EarlierKits -InstallDir $dir -User $user; $why = '' } catch { $wasOpen = $null; $why = "$_" }
    Set-StrictMode -Off
    Check 'Remove-EarlierKits runs in strict mode and says the app was open' ($wasOpen -eq $true) $why
    Check 'no helper-ui.ps1, no Python tray, no server or worker, no older exe' (
        @(Get-TrayProcesses).Count -eq 0 -and @(Get-KafkaServerProcesses).Count -eq 0 -and @(Get-VoiceStudioProcesses).Count -eq 0)
    Check 'what outlived its server is ended too' (@($outlived | Where-Object { -not $_.HasExited }).Count -eq 0)
    Check 'the old tasks are gone' (@(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0)
    $oldNames = @('Kafka voice tray.lnk', 'True Kafka Voice Studio.lnk', 'True Kafka TTS.lnk', 'Kafka voice guide.lnk' | ForEach-Object { Join-Path $programs $_ }) +
                @('Test Kafka Voice.lnk', 'Kafka Doctor.lnk' | ForEach-Object { Join-Path $desktop $_ })
    $leftLinks = @($oldNames | Where-Object { Test-Path -LiteralPath $_ })
    Check 'every older shortcut is gone' ($leftLinks.Count -eq 0) ($leftLinks -join ', ')
    Check 'the old code is gone: install\ and start-server.cmd' (-not (Test-Path (Join-Path $dir 'install')) -and -not (Test-Path (Join-Path $dir 'start-server.cmd')))
    Check 'a whole Python environment with the pinned packages is kept (nothing runs from it now)' (Test-Path (Join-Path $dir 'venv\Scripts\python.exe'))
    Check 'a junction inside the old code is removed as a link: what it points at stays' (Test-Path -LiteralPath $outsideFile)
    Check "a folder that only shares a name with the kit's is left alone" (Test-Path -LiteralPath (Join-Path $dir 'notkit\server\keep.txt'))
    $serverLeft = @(Get-ChildItem -LiteralPath (Join-Path $dir 'server') -Force | ForEach-Object { $_.Name } | Sort-Object)
    # What no kit put there stays (keep_files_checks.ps1), here a link
    $serverKept = @('engines', 'lexicon.default.txt', 'lexicon.txt', 'linked')
    Check "server\ keeps the lexicon, the voice engines added by hand and what is not the kit's" (($serverLeft -join ',') -eq ($serverKept -join ',')) ($serverLeft -join ',')
    $enginesNow = Get-TreeText (Join-Path $dir 'server\engines')
    Check 'the voice engines added by hand are as they were: code, packages, weights and links' ($enginesNow -eq $enginesBefore) $enginesNow
    Check 'the end of the install names them' ((Get-AddedEnginesNote $dir) -eq 'kept linked, sovits, tone') (Get-AddedEnginesNote $dir)
    Check 'the lexicon edit is kept' ((Get-Content -LiteralPath (Join-Path $dir 'server\lexicon.txt') -Raw) -match 'Arthas AR-thus')
    $changed = @($models.Keys | Where-Object { -not (Test-Path (Join-Path $dir $_)) -or (Get-FileHash -LiteralPath (Join-Path $dir $_)).Hash -ne $models[$_] })
    Check 'the voice models of both engines, Piper and the reference clip are in place' ($changed.Count -eq 0) ($changed -join ', ')
    Check 'the models the app downloaded and the server settings are kept' ((Test-Path $downloaded) -and (Test-Path (Join-Path $data 'voice-settings.json')))
    Check 'the quit flag and the restarts record are gone' (-not (Test-Path (Join-Path $data 'app-quit.flag')) -and -not (Test-Path (Join-Path $data 'restarts.txt')))
    Check "the player's name is kept" ((Get-RegValue $hkcu 'PlayerName') -eq 'Reinstall Test')
    Check "the voice stays registered until install.ps1 step 5 makes it again (a stop before that leaves WoW a voice)" ((Test-Path $token) -and (Test-Path $classKey))
    Remove-KitVoiceRegistration   # as install.ps1 step 5 does first
    Check "the voice's registration is gone, made fresh by step 5" (-not (Test-Path $token) -and -not (Test-Path $classKey))

    # Then install.ps1 copies the app, makes the venv and the server again, and registers the tasks
    $appExe = Install-AppExe -Kit $kit -InstallDir $dir
    Check 'Install-AppExe copies the app into the install folder' ($appExe -eq (Join-Path $dir $AppExeName) -and (Test-Path -LiteralPath $appExe))
    New-Venv 'kit-v0.13.0 (abc1234)'
    Write-Stub (Join-Path $dir 'server\kafka_server.py') $sleeper
    Register-ServerTask -Task $TaskName -Pythonw $pythonw -ServerArgs @("`"$(Join-Path $dir 'server\kafka_server.py')`"") -WorkingDirectory (Join-Path $dir 'server') -User $user
    $lnk = New-AppShortcut -InstallDir $dir -AppExe $appExe
    Register-StudioTrayTask -Task $TrayTaskName -Exe $appExe -User $user
    Start-ScheduledTask -TaskName $TrayTaskName
    $byTask = Wait-Until { @(Get-AppProcesses).Count -ge 1 } 30
    if (-not $byTask) {
        Write-Host 'note: the logon task did not start the app here (no interactive session on this runner): starting it as the task would'
        Start-Process -FilePath $appExe -ArgumentList '--minimized' -WorkingDirectory $dir
        [void](Wait-Until { @(Get-AppProcesses).Count -ge 1 } 30)
    }
    Start-Sleep -Seconds 3
    # A second start (the Start menu, or the installer opening it again) only shows the first
    $second = Start-Process -FilePath $appExe -WorkingDirectory $dir -PassThru
    [void]$second.WaitForExit(20000)
    Start-Sleep -Seconds 2
    $apps = @(Get-AppProcesses)
    Check 'exactly one app process, the installed exe' ($apps.Count -eq 1 -and "$($apps[0].ExecutablePath)" -eq $appExe) `
        (@($apps | ForEach-Object { "$($_.ProcessId) $($_.ExecutablePath) $($_.CommandLine)" }) -join '; ')
    Check 'a second start ends at once' ($second.HasExited)
    if ($Engine -eq 'ps') {
        # What the installer's own window asks at the end (common.ps1, "One window in front at the end")
        Check 'the calls about the window in front load in Windows PowerShell' (Initialize-FrontCalls)
        $frontId = [KafkaWindows]::FrontPid()
        $front = Get-FrontProcess
        Write-Host "note: in front here: $frontId $(if ($front) { $front.ProcessName })"
        Check 'Get-FrontProcess is the process whose window is in front' ($(if ($frontId) { $front -and $front.Id -eq $frontId } else { -not $front })) "$frontId against $(if ($front) { $front.Id })"
        Check 'no game is in front here' (-not (Test-GameInFront))
        if ($front) {
            $games = $WowProcessNames
            $WowProcessNames = @($front.ProcessName)
            Check 'a game whose window is in front is seen, by its program''s name' (Test-GameInFront)
            $WowProcessNames = $games
            Check 'the app counts as in front only when its window is' ((Test-AppInFront) -eq ($apps.Count -eq 1 -and $apps[0].ProcessId -eq $frontId)) "$frontId"
        } else { Write-Host 'note: no window is in front on this runner: the game in front is checked by the Rust test only' }
        # (Explorer opens it as the player: where there is no desktop to hand it to, nothing happens, and nothing is harmed)
        # (a second start lives until it has told the first to show its window: it is given a moment to begin, then
        # waited for, not counted while it is still there)
        [void](Open-AppInFront @($dir))
        Start-Sleep -Seconds 2
        [void](Wait-Until { @(Get-AppProcesses).Count -eq 1 } 30)
        $apps = @(Get-AppProcesses)
        Check 'Open-AppInFront, with the app open, leaves the one app there is' ($apps.Count -eq 1 -and "$($apps[0].ExecutablePath)" -eq $appExe) (@($apps | ForEach-Object { "$($_.ProcessId) $($_.CommandLine)" }) -join '; ')
        Write-Host "note: in front after it: $([KafkaWindows]::FrontPid()) (the app is $(@($apps | ForEach-Object { $_.ProcessId }) -join ', '))"
    }

    $tasks = @(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue)
    Check 'exactly two tasks' ($tasks.Count -eq 2) (@($tasks | ForEach-Object { $_.TaskName }) -join ', ')
    $server = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    $tray = Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue
    # A task with no trigger can hand back $null for its list: what is counted is the triggers that are there.
    # @() round the whole if: a single trigger would come back bare, and a CimInstance has no Count in PowerShell 5.1
    $serverTriggers = @(if ($server) { $server.Triggers | Where-Object { $_ } })
    $serverAction = if ($server) { @($server.Actions | Where-Object { $_ })[0] } else { $null }
    $serverExe = if ($serverAction) { "$($serverAction.Execute)".Trim([char]34) } else { '' }
    $serverArgs = if ($serverAction) { "$($serverAction.Arguments)" } else { '' }
    $serverCount = $serverTriggers.Count
    Check 'the server task has no trigger and runs the server' ($serverCount -eq 0 -and $serverExe -eq $pythonw -and $serverArgs -like '*kafka_server.py*') `
        "(triggers $serverCount; runs [$serverExe] [$serverArgs])"
    $trayTriggers = @(if ($tray) { $tray.Triggers | Where-Object { $_ } })
    $trayAction = if ($tray) { @($tray.Actions | Where-Object { $_ })[0] } else { $null }
    $trayExe = if ($trayAction) { "$($trayAction.Execute)".Trim([char]34) } else { '' }
    $trayArgs = if ($trayAction) { "$($trayAction.Arguments)" } else { '' }
    $trayKinds = @($trayTriggers | ForEach-Object { "$($_.CimClass.CimClassName)" }) -join ', '
    Check 'the tray task starts the exe --minimized at logon' ($trayTriggers.Count -eq 1 -and $trayKinds -eq 'MSFT_TaskLogonTrigger' -and
        $trayExe -eq $appExe -and $trayArgs -eq '--minimized') "(triggers: $trayKinds; runs [$trayExe] [$trayArgs])"
    $repeats = @($tasks | ForEach-Object { @($_.Triggers) } | Where-Object { $_ -and $_.Repetition -and "$($_.Repetition.Interval)" })
    Check 'no trigger repeats (no 5-minute trigger)' ($repeats.Count -eq 0)
    $shell = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
    Check 'the Start menu entry opens the exe' ($shell.TargetPath -eq $appExe -and -not $shell.Arguments)
    $appId = try { Get-ShortcutAppId $lnk } catch { "error: $_" }
    Check "the Start menu entry carries the app's AppUserModelID" ($appId -eq $AppUserModelId) "got '$appId'"
    Check 'the WebView2 Runtime is found on this runner' (Test-WebView2Runtime)

    # ---- A second reinstall (0.13 over 0.13): the exit event closes the app; the venv stays --------------------
    # app.log is the app's own: the line the older exe wrote in the first pass must not count here.
    Remove-Item -LiteralPath (Join-Path $data 'app.log') -Force
    Check 'app.log starts empty for the second pass' (-not (Test-Path (Join-Path $data 'app.log')))
    # Stop-VoiceStudio first (as Remove-EarlierKits starts): the exit event, and no quit flag left by it
    Set-StrictMode -Version 2
    try { $wasOpen = Stop-VoiceStudio; $why = '' } catch { $wasOpen = $null; $why = "$_" }
    Set-StrictMode -Off
    $log = Get-Content -LiteralPath (Join-Path $data 'app.log') -Raw -ErrorAction SilentlyContinue
    Check 'the app closed through its exit event (polite: no quit flag)' ($wasOpen -eq $true -and "$log" -match 'closing for the installer' -and
        -not (Test-Path (Join-Path $data 'app-quit.flag'))) "$why app.log: $log"
    Set-StrictMode -Version 2
    try { [void](Remove-EarlierKits -InstallDir $dir -User $user); $why = '' } catch { $why = "$_" }
    Set-StrictMode -Off
    Check 'a second reinstall leaves no app running' (-not $why -and @(Get-AppProcesses).Count -eq 0) $why
    Check 'the venv is kept again' (Test-Path (Join-Path $dir 'venv\Scripts\python.exe'))
    Check 'the voice engines added by hand are kept again' ((Get-TreeText (Join-Path $dir 'server\engines')) -eq $enginesBefore -and (Test-Path -LiteralPath $outsideFile))
    # Half made (no marker), or made from an interpreter that has gone: removed and made again by the install
    Copy-Item -LiteralPath (Join-Path $dir 'venv') (Join-Path $root 'half-venv') -Recurse
    Remove-Item -LiteralPath (Join-Path $root 'half-venv\.kafka-ok')
    Copy-Item -LiteralPath (Join-Path $dir 'venv') (Join-Path $root 'orphan-venv') -Recurse
    Set-Content -LiteralPath (Join-Path $root 'orphan-venv\pyvenv.cfg') -Value 'home = C:\no\such\python'
    # Matching pins must not hide a retired distribution (simulated metadata, no import/install).
    foreach ($package in $VenvRetired) {
        $retiredMetadata = Join-Path $dir ('venv\Lib\site-packages\' + ($package -replace '-', '_') + '-1.0.dist-info')
        New-Item -ItemType Directory -Path $retiredMetadata | Out-Null
        try { Check "Test-KeptVenv rejects matching pins with retired $package" (-not (Test-KeptVenv (Join-Path $dir 'venv'))) }
        finally { Remove-Item -LiteralPath $retiredMetadata }
    }
    $pinned = $VenvPins
    $VenvPins = [ordered]@{ 'pip' = '0.0.1' }
    $stale = Test-KeptVenv (Join-Path $dir 'venv')
    $VenvPins = $pinned
    Check 'Test-KeptVenv: a venv whose packages are not the pins is not kept' (-not $stale)
    Check 'Test-KeptVenv: whole yes; half made, orphaned and missing no' ((Test-KeptVenv (Join-Path $dir 'venv')) -and
        -not (Test-KeptVenv (Join-Path $root 'half-venv')) -and -not (Test-KeptVenv (Join-Path $root 'orphan-venv')) -and
        -not (Test-KeptVenv (Join-Path $root 'no-venv')))
    $half = Join-Path $root 'half'
    New-Item -ItemType Directory -Force -Path $half | Out-Null
    Write-Stub (Join-Path $half 'kit-version.txt') 'kit-v0.12.2'   # the kit's folder
    Copy-Item -LiteralPath (Join-Path $root 'half-venv') (Join-Path $half 'venv') -Recurse
    Remove-KitCode $half
    Check 'Remove-KitCode removes a half-made venv' (-not (Test-Path (Join-Path $half 'venv')))
    # A whole venv whose packages are not this kit's pins (an older kit's) is replaced, as get-kafka.ps1's full kit does
    $staleDir = Join-Path $root 'stale'
    New-Item -ItemType Directory -Force -Path $staleDir | Out-Null
    Copy-Item -LiteralPath (Join-Path $dir 'venv') (Join-Path $staleDir 'venv') -Recurse
    $pinned = $VenvPins
    $VenvPins = [ordered]@{ 'pip' = '0.0.1' }
    Remove-KitCode $staleDir
    $VenvPins = $pinned
    Check 'Remove-KitCode removes a whole venv whose packages are not the pins' (-not (Test-Path (Join-Path $staleDir 'venv')))
    # server\engines moved elsewhere with a link: the link stays, and nothing behind it is touched or listed
    $linkedDir = Join-Path $root 'linked-engines'
    Write-Stub (Join-Path $linkedDir 'server\kafka_server.py') '# old code'
    Write-Stub (Join-Path $root 'my-engines\mine\engine.json') '{}'
    New-Item -ItemType Junction -Path (Join-Path $linkedDir 'server\engines') -Target (Join-Path $root 'my-engines') | Out-Null
    Remove-KitCode $linkedDir
    Check 'Remove-KitCode leaves a server\engines that is a link, and what it points at' ((Test-LinkPath (Join-Path $linkedDir 'server\engines')) -and
        (Test-Path (Join-Path $root 'my-engines\mine\engine.json')) -and -not (Test-Path (Join-Path $linkedDir 'server\kafka_server.py')) -and
        @(Get-AddedEngines $linkedDir).Count -eq 0)
    [IO.Directory]::Delete((Join-Path $linkedDir 'server\engines'), $false)
    # A shortcut name reached through a junction in a Start menu folder is not followed
    $trap = Join-Path $root 'trap'
    Write-Stub (Join-Path $trap 'Kafka Doctor.lnk') 'not a shortcut of ours'
    $linked = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'KafkaTTS-ReinstallTest'
    New-Item -ItemType Junction -Path $linked -Target $trap | Out-Null
    # A server\ that is a junction (to someone's own folder) and a venv\ of the player's own are left alone
    $own = Join-Path $root 'own'
    Write-Stub (Join-Path $root 'elsewhere\kafka_server.py') 'a developer checkout'
    Write-Stub (Join-Path $root 'elsewhere\work.py') 'theirs'
    New-Item -ItemType Directory -Force -Path $own | Out-Null
    New-Item -ItemType Junction -Path (Join-Path $own 'server') -Target (Join-Path $root 'elsewhere') | Out-Null
    Write-Stub (Join-Path $own 'venv\pyvenv.cfg') 'home = C:\Python312'
    Remove-KitCode $own
    Check 'Remove-KitCode leaves a server\ junction and what it points at' ((Test-Path (Join-Path $root 'elsewhere\work.py')) -and (Test-Path (Join-Path $own 'server')))
    Check "Remove-KitCode leaves a venv that is not beside the kit's files" (Test-Path (Join-Path $own 'venv\pyvenv.cfg'))
    [IO.Directory]::Delete((Join-Path $own 'server'), $false)
    Check 'Test-LinkPath: a junction is a link, a folder is not' ((Test-LinkPath $linked) -and -not (Test-LinkPath $trap))
    Check 'Test-NoReparsePoint: a path through a junction is refused' (-not (Test-NoReparsePoint (Join-Path $linked 'Kafka Doctor.lnk')) -and
        (Test-NoReparsePoint (Join-Path $trap 'Kafka Doctor.lnk')))
    # Fails closed: what is not there is no link, what cannot be opened (here an invalid name) counts as one
    Check 'Get-ReparseTag: nothing there is no link' ((Get-ReparseTag (Join-Path $root 'not-there\at-all.txt')) -eq 0)
    $badName = "$root\bad|name"
    Check 'Get-ReparseTag: a path it cannot open counts as a link' (((Get-ReparseTag $badName) -eq [uint32]::MaxValue) -and (Test-LinkPath $badName))
    [IO.Directory]::Delete($linked, $false)

    # ---- The elevated installer and what a user (or a program they run) can write --------------------------
    # The player's name, as the app cleans it (the vectors of app/core/src/health.rs)
    $names = [ordered]@{ 'Arthas' = 'Arthas'; "  Jaina   Proudmoore `t" = 'Jaina Proudmoore'; "Ma$([char]0x2019)ev" = "Ma'ev"
        '"Thrall"' = 'Thrall'; '{skull}Varian' = 'Varian'; 'Anduin[Ashbringer]Wrynn' = 'Anduin Wrynn'; '<b>Sylvanas</b>' = 'Sylvanas'
        'a[b{c]d}e' = 'a de'; 'Tyr{ande' = 'Tyrande'; 'Il]lidan>' = 'Illidan'; "Uth$([char]7)er`r`nthe$([char]0x7F)Light" = 'UthertheLight' }
    $wrong = @($names.Keys | Where-Object { (Get-CleanPlayerName $_) -cne $names[$_] } | ForEach-Object { "[$_] -> [$(Get-CleanPlayerName $_)]" })
    Check 'Get-CleanPlayerName cleans as the app does' ($wrong.Count -eq 0) ($wrong -join '; ')

    # The installer's start: a hostile name and a folder with cmd's special characters stay text
    $stub = Join-Path $root 'stub install.ps1'
    Write-Stub $stub "param([string]`$InstallDir, [string]`$VoiceName, [string]`$PlayerName, [switch]`$Yes, [switch]`$NoTask)`nWrite-Output ('dir=' + `$InstallDir + '|voice=' + `$VoiceName + '|name=' + `$PlayerName + '|yes=' + `$Yes + '|notask=' + `$NoTask)`n"
    $pwned = Join-Path $root 'pwned.txt'
    # cmd's & and quotes, and %VAR% (expanded only in what cmd parses, never in a delayed variable's value)
    # and a backslash at the end (powershell.exe would read \" as a quote and join the switches to the name)
    $hostileName = "x`" & echo pwned> `"$pwned`" & `" %TEMP% 100%\"
    $oddDir = Join-Path $root 'a&b (c)!d'
    $startLog = Join-Path $root 'start log!.txt'
    $psi = New-InstallerStartInfo -PsExe $psExe -Script $stub -InstallDir $oddDir -VoiceName 'Spoken Players Kafka' -PlayerName $hostileName `
        -Switches @('-Yes', '-NoTask', '; calc') -LogFile $startLog
    $run = [Diagnostics.Process]::Start($psi)
    [void]$run.WaitForExit(60000)
    $said = Get-Content -LiteralPath $startLog -Raw -ErrorAction SilentlyContinue
    $wantName = (Get-CleanPlayerName $hostileName) -replace '^[\s-]+|[\s\\]+$', ''
    # A name that is a switch's name does not set the switch
    $dashLog = Join-Path $root 'dash.txt'
    $dashRun = [Diagnostics.Process]::Start((New-InstallerStartInfo -PsExe $psExe -Script $stub -InstallDir $oddDir -VoiceName 'Spoken Players Kafka' `
        -PlayerName '-NoTask' -Switches @('-Yes') -LogFile $dashLog))
    [void]$dashRun.WaitForExit(60000)
    $dashSaid = "$(Get-Content -LiteralPath $dashLog -Raw -ErrorAction SilentlyContinue)".Trim()
    Check 'the installer start: a name like -NoTask sets no switch' ($dashSaid -eq "dir=$oddDir|voice=Spoken Players Kafka|name=NoTask|yes=True|notask=False") "got [$dashSaid]"
    # Ends cleaned whole, not one character at a time: - -NoTask sets no switch, a\ \ does not take the switches in
    $endsLog = Join-Path $root 'ends.txt'
    $endsRun = [Diagnostics.Process]::Start((New-InstallerStartInfo -PsExe $psExe -Script $stub -InstallDir $oddDir -VoiceName '- -NoTask' `
        -PlayerName 'a\ \' -Switches @('-Yes', '-NoTask') -LogFile $endsLog))
    [void]$endsRun.WaitForExit(60000)
    $endsSaid = "$(Get-Content -LiteralPath $endsLog -Raw -ErrorAction SilentlyContinue)".Trim()
    Check 'the installer start: dashes, spaces and backslashes at the ends all go' ($endsSaid -eq "dir=$oddDir|voice=NoTask|name=a|yes=True|notask=True") "got [$endsSaid]"
    Check 'the installer start: the hostile name runs nothing' (-not (Test-Path -LiteralPath $pwned)) "$said"
    Check 'the installer start: each value arrives whole, as text' ("$said".Trim() -eq "dir=$oddDir|voice=Spoken Players Kafka|name=$wantName|yes=True|notask=True") `
        "got [$("$said".Trim())] want [dir=$oddDir|voice=Spoken Players Kafka|name=$wantName|yes=True|notask=True]"

    # Writing and deleting in a folder the player can write: never through a link
    $userDir = Join-Path $root 'userdata'
    $elsewhere = Join-Path $root 'system-file-stand-in'
    New-Item -ItemType Directory -Force -Path $elsewhere | Out-Null
    Write-Stub (Join-Path $elsewhere 'restarts.txt') 'not to be deleted'
    New-Item -ItemType Junction -Path $userDir -Target $elsewhere | Out-Null
    Check 'Test-SafeUserPath: a file reached through a junction is refused' (-not (Test-SafeUserPath (Join-Path $userDir 'restarts.txt')) -and
        (Test-SafeUserPath (Join-Path $elsewhere 'restarts.txt')))
    $wrote = Write-UserFile (Join-Path $userDir 'last-test.json') '{}' 3>$null
    Check 'Write-UserFile does not write through a junction' (-not $wrote -and -not (Test-Path (Join-Path $elsewhere 'last-test.json')))
    # The installer's own deletes in that folder: the restarts record (Clear-LoadTries, through the log folder) and the
    # quit flag (Clear-AppQuitFlag, through %LOCALAPPDATA%\KafkaTTS), each with a junction planted where it looks
    Write-Stub (Join-Path $elsewhere 'app-quit.flag') 'not to be deleted'
    $fakeLocal = Join-Path $root 'fake-localappdata'
    New-Item -ItemType Directory -Force -Path $fakeLocal | Out-Null
    New-Item -ItemType Junction -Path (Join-Path $fakeLocal 'KafkaTTS') -Target $elsewhere | Out-Null
    $savedLog = $env:KAFKA_TTS_LOG_DIR; $savedLocal = $env:LOCALAPPDATA
    try {
        $env:KAFKA_TTS_LOG_DIR = $userDir
        $env:LOCALAPPDATA = $fakeLocal
        Clear-LoadTries
        Clear-AppQuitFlag
    } finally {
        if ($savedLog) { $env:KAFKA_TTS_LOG_DIR = $savedLog } else { Remove-Item Env:KAFKA_TTS_LOG_DIR -ErrorAction SilentlyContinue }
        $env:LOCALAPPDATA = $savedLocal
    }
    Check 'Clear-LoadTries and Clear-AppQuitFlag delete nothing through a planted junction' (
        (Test-Path (Join-Path $elsewhere 'restarts.txt')) -and (Test-Path (Join-Path $elsewhere 'app-quit.flag')))
    [IO.Directory]::Delete((Join-Path $fakeLocal 'KafkaTTS'), $false)
    [IO.Directory]::Delete($userDir, $false)
    Check 'Write-UserFile writes where no link leads elsewhere' ((Write-UserFile (Join-Path $root 'plain\last-test.json') '{}') -and (Test-Path (Join-Path $root 'plain\last-test.json')))
    [void](Write-UserFile (Join-Path $root 'plain\last-test.json') '{"again":1}')
    Check 'Write-UserFile writes a file that is there again' ((Get-Content -LiteralPath (Join-Path $root 'plain\last-test.json') -Raw) -eq '{"again":1}')
    # A hard link left in the file's place: the link goes, what it points at is not written
    Write-Stub (Join-Path $elsewhere 'hard-target.txt') 'not to be written'
    New-Item -ItemType HardLink -Path (Join-Path $root 'plain\hard.json') -Target (Join-Path $elsewhere 'hard-target.txt') | Out-Null
    [void](Write-UserFile (Join-Path $root 'plain\hard.json') '{}')
    Check 'Write-UserFile does not write through a hard link' (((Get-Content -LiteralPath (Join-Path $elsewhere 'hard-target.txt') -Raw) -eq 'not to be written') -and
        ((Get-Content -LiteralPath (Join-Path $root 'plain\hard.json') -Raw) -eq '{}'))

    # A folder of the user's choosing gets Program Files' permissions; Program Files itself is left as it is
    $chosen = Join-Path $root 'custom-install'
    Write-Stub (Join-Path $chosen 'kit-version.txt') 'kit-v0.12.2'
    Write-Stub (Join-Path $chosen 'models\old\file.txt') 'from before'
    # A junction already in it (planted while anyone could write it): icacls changes the link, never what it points at
    $kept = Join-Path $root 'kept-acl'
    Write-Stub (Join-Path $kept 'inside.txt') 'keeps its permissions'
    $keptSddl = (Get-Acl -LiteralPath $kept).Sddl + '|' + (Get-Acl -LiteralPath (Join-Path $kept 'inside.txt')).Sddl
    New-Item -ItemType Directory -Force -Path (Join-Path $chosen 'models') | Out-Null
    New-Item -ItemType Junction -Path (Join-Path $chosen 'models\linked') -Target $kept | Out-Null
    $threw = $false
    try { [void](Protect-InstallFolder $chosen) } catch { $threw = $true }
    $keptAfter = (Get-Acl -LiteralPath $kept).Sddl + '|' + (Get-Acl -LiteralPath (Join-Path $kept 'inside.txt')).Sddl
    Check 'Protect-InstallFolder: a folder with a junction inside is refused, and what it points at keeps its permissions' (
        $threw -and ("$(Get-InstallFolderProblem $chosen)" -like '*models\linked*') -and $keptAfter -eq $keptSddl) "before [$keptSddl] after [$keptAfter]"
    [IO.Directory]::Delete((Join-Path $chosen 'models\linked'), $false)
    # The venv anyone could change goes (made again by install.ps1), a link in it never followed
    Write-Stub (Join-Path $chosen 'venv\pyvenv.cfg') 'home = C:\Python'
    New-Item -ItemType Junction -Path (Join-Path $chosen 'venv\Lib') -Target $kept | Out-Null
    # A voice engine in it, and a run that stops after the folder is locked, because a file is in use (of the venv, then
    # the engine's own): each next run still deals with everything in it, and does not take the locked folder for safe
    $openEngine = Write-Engine $chosen 'mine'
    $openBefore = Get-TreeText $openEngine
    # Code somebody else left there: beside the server (which imports from its own folder first), and beside the app
    Write-Stub (Join-Path $chosen 'server\argparse.py') 'planted'
    Write-Stub (Join-Path $chosen 'server\lexicon.txt') 'Arthas AR-thus'
    Write-Stub (Join-Path $chosen 'version.dll') 'planted'
    Write-Stub (Join-Path $chosen 'doctor.ps1') "an earlier kit's"
    $lockSaid = New-Object Collections.Generic.List[string]
    foreach ($stuck in (Join-Path $chosen 'venv\pyvenv.cfg'), (Join-Path $openEngine 'engine.json')) {
        $inUse = [IO.File]::Open($stuck, 'Open', 'Read', 'Read')
        $threw = ''
        try { Protect-InstallFolder $chosen 3>&1 | ForEach-Object { $lockSaid.Add("$_") } } catch { $threw = "$_" } finally { $inUse.Dispose() }
        Check "Protect-InstallFolder: stops when $(Split-Path $stuck -Leaf) is in use, the folder locked and the voice engine whole" (
            $threw -and (Test-AdminOnlyAcl $chosen) -and (Get-TreeText $openEngine) -eq $openBefore) $threw
    }
    $changed = Protect-InstallFolder $chosen
    $keptAfter = (Get-Acl -LiteralPath $kept).Sddl + '|' + (Get-Acl -LiteralPath (Join-Path $kept 'inside.txt')).Sddl
    Check 'Protect-InstallFolder: the venv goes, and nothing behind a link in it changes' (-not (Test-Path (Join-Path $chosen 'venv')) -and
        (Test-Path (Join-Path $kept 'inside.txt')) -and $keptAfter -eq $keptSddl) "before [$keptSddl] after [$keptAfter]"
    $unsafe = @('S-1-1-0', 'S-1-5-11', 'S-1-5-32-545')
    # Only the bits that change something (Modify and FullControl include the read bits users keep)
    $writes = [Security.AccessControl.FileSystemRights]'CreateFiles, AppendData, WriteExtendedAttributes, DeleteSubdirectoriesAndFiles, WriteAttributes, Delete, ChangePermissions, TakeOwnership'
    $lockedPaths = @($chosen, (Join-Path $chosen 'models\old\file.txt'))
    $engineOff = Join-Path $openEngine 'engine.json.off'
    $offWanted = @(($openBefore -replace '\\engine\.json ', '\engine.json.off ') -split "`n" | Sort-Object) -join "`n"
    Check 'Protect-InstallFolder: a voice engine users could change is kept whole, but turned off' ((Get-TreeText $openEngine) -eq $offWanted) (Get-TreeText $openEngine)
    Check 'the end of the install says it is off' ((Get-AddedEnginesNote $chosen) -like 'kept but turned off: mine *') (Get-AddedEnginesNote $chosen)
    Check 'Protect-InstallFolder: code left there is gone, the lexicon stays' (-not (Test-Path -LiteralPath (Join-Path $chosen 'server\argparse.py')) -and
        -not (Test-Path -LiteralPath (Join-Path $chosen 'version.dll')) -and (Test-Path -LiteralPath (Join-Path $chosen 'server\lexicon.txt')))
    $named = @($lockSaid | Where-Object { $_ -like "moved *: it is not the kit's, *" })
    $aside = @('version.dll', 'server\argparse.py' | ForEach-Object { Join-Path (Join-Path $chosen $SetAsideName) $_ })
    Check "Protect-InstallFolder: sets aside the code that is not the kit's, names it, and only that" ($named.Count -eq 2 -and
        @($aside | Where-Object { ($named -join '; ').Contains($_) -and [IO.File]::ReadAllText($_) -eq 'planted' }).Count -eq 2 -and -not (Test-Path -LiteralPath (Join-Path $chosen 'doctor.ps1'))) ($lockSaid -join '; ')
    $lockedPaths += @($engineOff, (Join-Path $openEngine 'backend.py'))
    $open = @(foreach ($p in $lockedPaths) {
        (Get-Acl -LiteralPath $p).Access | Where-Object {
            $_.AccessControlType -eq 'Allow' -and ($_.FileSystemRights -band $writes) -and
            ($unsafe -contains $_.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value) } |
            ForEach-Object { "$p $($_.IdentityReference) $($_.FileSystemRights)" } })
    Check 'Protect-InstallFolder: users can no longer write the folder or what is in it' ($changed -eq 'changed' -and $open.Count -eq 0) "[$changed] $($open -join '; ')"
    $fileOwner = (Get-Acl -LiteralPath (Join-Path $chosen 'models\old\file.txt')).GetOwner([Security.Principal.SecurityIdentifier]).Value
    Check 'Protect-InstallFolder: what was in it is owned by administrators' ($fileOwner -eq 'S-1-5-32-544') "owner $fileOwner"
    [IO.File]::Move($engineOff, (Join-Path $openEngine 'engine.json'))   # the player looked, and turned it on again
    Check 'Protect-InstallFolder: the folder keeps them, and a second run sees it' ((Test-AdminOnlyAcl $chosen) -and (Protect-InstallFolder $chosen) -eq 'already')
    Check 'a voice engine turned on again stays on' ((Get-TreeText $openEngine) -eq $openBefore) (Get-TreeText $openEngine)
    if ($Engine -eq 'ps') {   # (the Rust installer goes through the folder by handles, which no link leads astray: its unit tests)
        # A link made in the folder while it is being locked (the third look for links is the one after icacls)
        $late = Join-Path $root 'custom-late'
        Write-Stub (Join-Path $late 'kit-version.txt') 'kit-v0.12.2'
        New-Item -ItemType Directory -Force -Path (Join-Path $late 'server\engines') | Out-Null
        $evil = Join-Path $late 'server\engines\evil'
        $realLinks = ${function:Get-LinksInside}
        $script:looks = 0
        function Get-LinksInside([string]$Folder, [string[]]$Skip = @()) {
            $script:looks++
            if ($script:looks -eq 3) { New-Item -ItemType Junction -Path $evil -Target $kept | Out-Null }
            return (& $realLinks $Folder $Skip)
        }
        $threw = ''
        try { [void](Protect-InstallFolder $late) } catch { $threw = "$_" } finally { Set-Item -Path function:Get-LinksInside -Value $realLinks }
        Check 'Protect-InstallFolder: a link made while the folder is being locked stops it, unfinished' ($threw.Contains($evil) -and (Test-LockUnfinished $late)) $threw
        Check 'Protect-InstallFolder: the next run takes that link away and finishes' ((Protect-InstallFolder $late) -eq 'changed' -and -not (Test-Path -LiteralPath $evil) -and
            (Test-Path -LiteralPath (Join-Path $kept 'inside.txt')) -and -not (Test-LockUnfinished $late))
    }
    # The value of a run that stopped, for a folder that has gone since; and a folder with [ and ] in its name
    $again = Join-Path $root 'custom-again'
    Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $again) -Value 1
    Check 'Protect-InstallFolder: a new folder is not half locked because an earlier one was' ((Protect-InstallFolder $again) -eq 'made' -and -not (Test-LockUnfinished $again) -and
        (Protect-InstallFolder $again) -eq 'already')
    $odd = Join-Path $root 'custom [1]'
    Write-Stub (Join-Path $odd 'kit-version.txt') 'kit-v0.12.2'
    $first = try { Protect-InstallFolder $odd } catch { "$_" }
    Check 'Protect-InstallFolder: a folder with [ and ] in its name is locked and finished' ($first -eq 'changed' -and (Protect-InstallFolder $odd) -eq 'already') $first
    $fresh = Join-Path $root 'new-parent\KafkaTTS'
    # A folder above it that is not there yet: install.ps1 makes it with inherited permissions; the Rust installer makes
    # it admin-only too (a folder any user could rename would let them swap the install folder; R3 security review)
    $madeFresh = Protect-InstallFolder $fresh
    $parentLocked = Test-AdminOnlyAcl (Split-Path $fresh -Parent)
    Check 'Protect-InstallFolder: a new folder is made with them' (($madeFresh -eq 'made') -and (Test-AdminOnlyAcl $fresh) -and
        ($parentLocked -eq ($Engine -eq 'rust'))) "[$madeFresh] parent admin-only: $parentLocked"
    Check 'Protect-InstallFolder: Program Files is left as it is' (-not (Protect-InstallFolder (Join-Path $env:ProgramFiles 'KafkaTTS-NotMade')))
    Remove-Item -LiteralPath (Join-Path $env:ProgramFiles 'KafkaTTS-NotMade') -Force -ErrorAction SilentlyContinue
    # Refused, before anything changes: a link (its target's permissions stay), a folder with other things in it, a
    # drive's root
    $someone = Join-Path $root 'someones-folder'
    Write-Stub (Join-Path $someone 'game.exe') 'a game'
    $before = (Get-Acl -LiteralPath $someone).Sddl
    $viaLink = Join-Path $root 'KafkaTTS-link'
    New-Item -ItemType Junction -Path $viaLink -Target $someone | Out-Null
    $threw = $false
    try { [void](Protect-InstallFolder $viaLink) } catch { $threw = $true }
    Check 'Protect-InstallFolder: a junction is refused and its target left as it was' ($threw -and (Get-InstallFolderProblem $viaLink) -and
        (Get-InstallFolderProblem (Join-Path $viaLink 'KafkaTTS')) -and (Get-Acl -LiteralPath $someone).Sddl -eq $before)
    [IO.Directory]::Delete($viaLink, $false)
    Check 'Get-InstallFolderProblem: a folder with other things in it, or a drive root, is refused; a new one is not' (
        (Get-InstallFolderProblem $someone) -and (Get-InstallFolderProblem "$env:SystemDrive\") -and -not (Get-InstallFolderProblem (Join-Path $someone 'KafkaTTS')) -and
        -not (Get-InstallFolderProblem $chosen))

    # ---- The voicepack's own Kafka: kept through every update, and put back by uninstall ------------------------
    # The Rust installer's own runs are in update_checks.ps1
    if ($Engine -eq 'ps') {
        # install.ps1's own lines, as they stand: its settings (step 4), then the COM class and the voice (step 5)
        $installText = [IO.File]::ReadAllText((Join-Path $install 'install.ps1'))
        $installParts = @(foreach ($part in @(@('Confirm-Key $SettingsKey   # never emptied', 'Clear-AppQuitFlag -User $User'),
                                              @('# ---- 5. The COM class and the voice token', '# Desktop icons for everyone on the PC'))) {
            $from = $installText.IndexOf($part[0])
            $to = $installText.IndexOf($part[1], [Math]::Max($from, 0))
            if ($from -lt 0 -or $to -lt 0) { throw "install.ps1 has no lines from [$($part[0])] to [$($part[1])]" }
            [scriptblock]::Create($installText.Substring($from, $to - $from))
        })
        $testVoice = 'ReinstallTest'
        Check "setup: the test voice's name gives the test's own key" ((Get-TokenKeyName $testVoice) -eq $tokenKey) (Get-TokenKeyName $testVoice)
        function Invoke-VoiceSteps {
            Set-StrictMode -Version 2   # as install.ps1 runs, with the variables it has by then
            $InstallDir = $dir; $VoiceName = $testVoice; $PlayerName = 'Reinstall Test'; $Port = 41729
            $Checkpoint = Join-Path $dir 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'; $clone = $false; $RefAudio = ''; $Speaker = 'kafka'
            $venvPythonw = $pythonw; $serverDir = Join-Path $dir 'server'; $serverArgs = @("`"$serverDir\kafka_server.py`""); $thumbprint = '0' * 40
            $startCmd = Join-Path $dir 'start-server.cmd'; $dllTarget = Join-Path $dir 'kafka_sapi.dll'
            foreach ($part in $installParts) { . $part }
        }
        function Set-VoicepackVoice([string]$File) {
            # As the voicepack's setup registers its own Kafka: the key made new
            Remove-Item -LiteralPath $token -Recurse -Force -ErrorAction SilentlyContinue
            Confirm-Key "$token\Attributes"
            Set-ItemProperty $token -Name '(default)' -Value $testVoice
            Set-ItemProperty $token -Name 'CLSID' -Value $otherClsid
            Set-ItemProperty $token -Name 'ModelPath' -Value $File
            Set-ItemProperty "$token\Attributes" -Name 'Vendor' -Value 'The voicepack'
        }
        function Get-VoiceText([string]$Key) { "$(Get-RegValue $Key 'CLSID') $(Get-RegValue $Key 'ModelPath') $(Get-RegValue "$Key\Attributes" 'Vendor')" }
        $keptVoice = "$BackupRoot\Tokens\$tokenKey"
        $keptId = $keptVoice -replace '^HKLM:\\', 'HKEY_LOCAL_MACHINE\'
        $engineFile = Join-Path $root 'voicepack\engine.dll'
        Write-Stub $engineFile 'the voicepack''s engine'
        Confirm-Key "$otherClassKey\InprocServer32"
        Set-ItemProperty "$otherClassKey\InprocServer32" -Name '(default)' -Value $engineFile
        Set-VoicepackVoice 'kafka-1.onnx'
        $voiceOne = Get-VoiceText $token
        Invoke-VoiceSteps
        Check "the voicepack's own Kafka is kept as the backup voice" ((Get-RegValue $token 'CLSID') -eq $Clsid -and
            (Get-VoiceText $keptVoice) -eq $voiceOne -and (Get-RegValue $token 'FallbackToken') -eq $keptId) "[$(Get-VoiceText $keptVoice)] [$(Get-RegValue $token 'FallbackToken')]"
        # An update: the copy and the switches set for everyone on the PC are still there after it
        $switches = [ordered]@{ ServerEngine = 'python'; Transport = 'http'; InstallerEngine = 'ps'; LuxStream = 'on' }
        foreach ($name in $switches.Keys) { Set-ItemProperty $SettingsKey -Name $name -Value $switches[$name] }
        Invoke-VoiceSteps
        Check "an update keeps the copy of the voicepack's Kafka, and it is still the backup voice" ((Get-RegValue $token 'CLSID') -eq $Clsid -and
            (Get-VoiceText $keptVoice) -eq $voiceOne -and (Get-RegValue $token 'FallbackToken') -eq $keptId) "[$(Get-VoiceText $keptVoice)] [$(Get-RegValue $token 'FallbackToken')]"
        $lost = @($switches.Keys | Where-Object { (Get-RegValue $SettingsKey $_) -ne $switches[$_] })
        Check 'an update keeps the switches set for everyone on the PC' ($lost.Count -eq 0) ($lost -join ', ')
        # The voicepack updated since (its setup puts its own Kafka back), then the kit installed again
        Set-VoicepackVoice 'kafka-2.onnx'
        $voiceTwo = Get-VoiceText $token
        Invoke-VoiceSteps
        Check 'a newer voicepack voice replaces the kept copy' ((Get-VoiceText $keptVoice) -eq $voiceTwo -and $voiceTwo -ne $voiceOne) "[$(Get-VoiceText $keptVoice)]"
        # The voicepack uninstalled: a voice that can no longer speak is not the backup voice
        Rename-Item -LiteralPath $engineFile -NewName 'engine.gone'
        Check "a kept voice whose engine is gone is not the backup voice" ((Find-FallbackToken -BackupToken $keptVoice) -ne $keptId)
        Rename-Item -LiteralPath (Join-Path (Split-Path $engineFile) 'engine.gone') -NewName 'engine.dll'
        Check 'a kept voice whose engine is there is' ((Find-FallbackToken -BackupToken $keptVoice) -eq $keptId)
        # What the end of the install says when no copy is kept, on keys of the test's own
        $realTokens = $VoicesTokens; $realBackup = $BackupRoot
        try {
            $VoicesTokens = "$testKeys\Voices"; $BackupRoot = "$testKeys\Backup"
            $noVoicepack = Get-LostVoiceNote 'SpokenPlayers_kafka'
            Confirm-Key "$VoicesTokens\SpokenPlayers_orc_male"
            Set-ItemProperty "$VoicesTokens\SpokenPlayers_orc_male" -Name 'CLSID' -Value $otherClsid
            $isLost = Get-LostVoiceNote 'SpokenPlayers_kafka'
            $ownName = Get-LostVoiceNote 'KafkaTTS_Mine'
            Confirm-Key "$BackupRoot\Tokens\SpokenPlayers_kafka"
            Set-ItemProperty "$BackupRoot\Tokens\SpokenPlayers_kafka" -Name 'CLSID' -Value $otherClsid
            $isKept = Get-LostVoiceNote 'SpokenPlayers_kafka'
        } finally { $VoicesTokens = $realTokens; $BackupRoot = $realBackup }
        Check "the end of the install says how to get a lost voicepack voice back, and only then" ($isLost -like "*run the voicepack's setup*" -and
            -not $noVoicepack -and -not $ownName -and -not $isKept) "[$noVoicepack] [$isLost] [$ownName] [$isKept]"
        # The app started below finds no server to start, as before these steps
        Remove-ItemProperty $SettingsKey -Name 'ServerPythonw', 'ServerArgs', 'ServerDir'
    }

    # ---- Uninstall: the exe, its shortcut and both tasks go ---------------------------------------------------
    $appExe = Install-AppExe -Kit $kit -InstallDir $dir
    [void](New-AppShortcut -InstallDir $dir -AppExe $appExe)
    Register-StudioTrayTask -Task $TrayTaskName -Exe $appExe -User $user
    Register-ServerTask -Task $TaskName -Pythonw $pythonw -ServerArgs @("`"$(Join-Path $dir 'server\kafka_server.py')`"") -WorkingDirectory (Join-Path $dir 'server') -User $user
    Start-Process -FilePath $appExe -ArgumentList '--minimized' -WorkingDirectory $dir
    [void](Wait-Until { @(Get-AppProcesses).Count -ge 1 } 30)
    Confirm-Key $SettingsKey
    Set-ItemProperty $SettingsKey -Name 'InstallDir' -Value $dir
    Set-ItemProperty $SettingsKey -Name 'TokenKey' -Value $tokenKey
    if ($Runtime) {
        Install-KitRuntime -Kit $kit -InstallDir $dir
        # Beside another program: its DirectML.dll stays as it is, with one it was still writing, and the kit's ONNX Runtime comes in
        $beside = Join-Path $root 'beside a game'
        New-Item -ItemType Directory -Force -Path $beside | Out-Null
        [IO.File]::WriteAllText((Join-Path $beside 'DirectML.dll'), 'the DirectML of a game')
        [IO.File]::WriteAllText((Join-Path $beside 'DirectML.dll.new'), 'one the game was writing')
        Install-KitRuntime -Kit $kit -InstallDir $beside
        $theirsStayed = [IO.File]::ReadAllText((Join-Path $beside 'DirectML.dll')) -eq 'the DirectML of a game' -and [IO.File]::ReadAllText((Join-Path $beside 'DirectML.dll.new')) -eq 'one the game was writing'
        $kitsCame = (Test-Path -LiteralPath (Join-Path $beside 'onnxruntime.dll')) -and (Get-FileHash -LiteralPath (Join-Path $beside 'onnxruntime.dll')).Hash -eq (Get-FileHash -LiteralPath (Join-Path $kit 'app\onnxruntime.dll')).Hash
        Check "beside another program its DirectML.dll stays as it is, with one it was writing, and the kit's ONNX Runtime comes in" ($theirsStayed -and $kitsCame) (@(Get-ChildItem -LiteralPath $beside | ForEach-Object { "$($_.Name) $($_.Length)" }) -join ', ')
    }
    $runtimeNames = @(if ($Runtime) { Get-ChildItem -LiteralPath $Runtime -File | ForEach-Object { $_.Name } })
    $runtimeWas = @($runtimeNames | Where-Object { Test-Path -LiteralPath (Join-Path $dir $_) }).Count
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    if ($Engine -eq 'rust') {
        $u = Start-Process -FilePath $StepExe -ArgumentList '--uninstall', '--keep-files', '--yes' -PassThru -Wait -NoNewWindow
        $out = "rust --uninstall exited with $($u.ExitCode)"
    } else {
        $out = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $install 'uninstall.ps1') -KeepFiles 2>&1 | ForEach-Object { "$_" }) -join "`n"
    }
    $ErrorActionPreference = $saved
    Write-Host ($out -split "`n" | Select-Object -Last 12 | Out-String)
    Check 'uninstall: no app process' (@(Get-AppProcesses).Count -eq 0)
    Check 'uninstall: the exe is gone (even with -KeepFiles)' (-not (Test-Path -LiteralPath $appExe))
    if ($Runtime) {
        $left = @($runtimeNames | Where-Object { Test-Path -LiteralPath (Join-Path $dir $_) })
        Check 'uninstall: ONNX Runtime, DirectML and their licences were there and are gone (even with -KeepFiles)' ($runtimeWas -eq 3 -and $left.Count -eq 0) "$runtimeWas there, left: $($left -join ', ')"
    }
    Check 'uninstall: both tasks are gone' (@(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0)
    Check 'uninstall: the Start menu entry is gone' (-not (Test-Path -LiteralPath $lnk))
    if ($Engine -eq 'ps') {
        Check "uninstall: the voicepack's own Kafka is back, as it was" ((Get-VoiceText $token) -eq $voiceTwo) "[$(Get-VoiceText $token)] [$voiceTwo]"
        Check "uninstall: the bridge's class and the kit's settings are gone" (-not (Test-Path $classKey) -and -not (Test-Path $SettingsKey))
    }
    Check 'uninstall -KeepFiles: the models stay' (Test-Path (Join-Path $dir 'models\Another-Engine--voice\weights.bin'))
    Check 'uninstall -KeepFiles: the voice engines added by hand stay' ((Get-TreeText (Join-Path $dir 'server\engines')) -eq $enginesBefore)
} finally {
    Remove-WindowProbe
    Set-StrictMode -Off
    Stop-Ours
    Remove-Tasks
    foreach ($l in 'Kafka voice tray.lnk', 'True Kafka Voice Studio.lnk', 'True Kafka TTS.lnk', 'Kafka voice guide.lnk') {
        Remove-Item -LiteralPath (Join-Path $programs $l) -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $programs -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($l in 'Test Kafka Voice.lnk', 'Kafka Doctor.lnk') { Remove-Item -LiteralPath (Join-Path $desktop $l) -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $token, $classKey, $otherClassKey, $testKeys, $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
    if ($null -ne $savedName) { Set-ItemProperty $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath (Join-Path $data 'models\reinstall-test--engine') -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host "all reinstall checks passed (engine $Engine)"
exit 0
