<#
.SYNOPSIS
  migration_checks.ps1 -Engine rust: the update over a 0.13.3 install by the Rust installer (Koaxia TTS.exe
  --install), whole, in the real Program Files. Windows PowerShell 5.1, administrator rights, a CI runner only (it
  refuses to run where C:\Program Files\KafkaTTS or Koaxia TTS exists, and without $env:CI or -RealProgramFiles).

.DESCRIPTION
  The 0.13.3 install, as migration_checks.ps1 -Engine ps builds it, but at C:\Program Files\KafkaTTS: True Kafka
  TTS.exe running, the server (a sleeper) running, both tasks in the old folder, the "Kafka voice" Start menu folder
  and its shortcuts, the kit's Python and a venv made from it, the voice model (a stand-in that passes
  Test-Checkpoint), another engine's model, Piper, the reference clips, an edited lexicon, HKCU PlayerName, the COM
  class and a voice token. A stand-in kit (the real bridge DLL, the exe players get, the repository's install
  scripts, a sleeper server) is installed by the test build:
    --install --kit <kit> --yes --skip-python --no-voice-test --no-launch --voice-name "Migration Test Voice"
  with KAFKA_APP_TEST_SKIP_TORCH=1 and KAFKA_APP_TEST_VENV_PINS (pip) set. Then the checks, then --uninstall.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [string]$Python = 'python',
    [Parameter(Mandatory = $true)][string]$StepExe,
    [Parameter(Mandatory = $true)][string]$BridgeDll,
    [switch]$RealProgramFiles
)
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $install -Parent
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')

if (-not $RealProgramFiles -and $env:CI -ne 'true') { throw 'this test installs into the real Program Files: run it on a CI runner, or pass -RealProgramFiles on a test PC' }
$pf = [Environment]::GetFolderPath('ProgramFiles')
$legacy = Join-Path $pf 'KafkaTTS'
$newDir = Join-Path $pf 'Koaxia TTS'
foreach ($d in $legacy, $newDir) { if (Test-Path -LiteralPath $d) { throw "$d exists: this test needs a PC without the kit" } }
$root = if (Test-Path 'D:\') { 'D:\kafka_migration_rust' } else { 'C:\kafka_migration_rust' }
$kit = Join-Path $root 'kit'
$left = Join-Path $pf 'KafkaTTS left behind'
$game = Join-Path $pf 'Kafka Game Check'
$oldExe = Join-Path $legacy 'True Kafka TTS.exe'
$user = "$env:USERDOMAIN\$env:USERNAME"
$commonPrograms = [Environment]::GetFolderPath('CommonPrograms')
$oldPrograms = Join-Path $commonPrograms 'Kafka voice'
$newPrograms = Join-Path $commonPrograms 'Koaxia TTS'
$publicDesktop = [Environment]::GetFolderPath('CommonDesktopDirectory')
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$voiceName = 'Migration Test Voice'
$tokenKey = 'KafkaTTS_Migration_Test_Voice'
$token = "$VoicesTokens\$tokenKey"
$inproc = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32"
$savedName = Get-RegValue $hkcu 'PlayerName'
$log = Join-Path $env:ProgramData 'KafkaTTS\install-live.log'

function Get-AppProcesses {
    @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        ($AppImageNames -contains "$($_.Name)") -and "$($_.CommandLine)" -notmatch '--speak|--install|--uninstall' })
}
function Stop-Ours {
    foreach ($p in @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        "$($_.CommandLine)$($_.ExecutablePath)" -like "*$root*" -or "$($_.CommandLine)$($_.ExecutablePath)" -like "*$legacy*" -or
        "$($_.CommandLine)$($_.ExecutablePath)" -like "*$newDir*" -or ($AppImageNames -contains "$($_.Name)") })) {
        if ($p.ProcessId -ne $PID) { try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { } }
    }
    Start-Sleep -Milliseconds 500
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
function Get-CfgValue([string]$Cfg, [string]$Name) {
    $line = @(Get-Content -LiteralPath $Cfg -ErrorAction SilentlyContinue | Where-Object { "$_" -match "^\s*$Name\s*=" }) | Select-Object -First 1
    return ("$line" -replace "^\s*$Name\s*=\s*", '').Trim()
}
function Invoke-Native([scriptblock]$Command) {
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { return @(& $Command 2>&1 | ForEach-Object { "$_" }) } finally { $ErrorActionPreference = $saved }
}
function New-Lnk([string]$Path, [string]$Target) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    $l = (New-Object -ComObject WScript.Shell).CreateShortcut($Path)
    $l.TargetPath = $Target
    $l.Save()
}
# One step of the installer in the test build: what it printed
function Invoke-Step([string[]]$Arguments) {
    $out = Join-Path $root 'step.txt'
    $p = Start-Process -FilePath $StepExe -ArgumentList (@('--install-step') + @($Arguments | ForEach-Object { "`"$_`"" })) -PassThru -Wait -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError "$out.err"
    return "exit $($p.ExitCode): $(@(Get-Content -LiteralPath $out, "$out.err" -ErrorAction SilentlyContinue) -join '; ')"
}
function Remove-Leftovers {
    Stop-Ours
    foreach ($t in $TaskName, $TrayTaskName, 'KafkaTTS Voice Test') { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    foreach ($f in $oldPrograms, $newPrograms) { Remove-Item -LiteralPath $f -Recurse -Force -ErrorAction SilentlyContinue }
    foreach ($l in 'Test Kafka Voice.lnk', 'Kafka Doctor.lnk') { Remove-Item -LiteralPath (Join-Path $publicDesktop $l) -Force -ErrorAction SilentlyContinue }
    foreach ($d in $legacy, $newDir, $root, $left, $game) { if (Test-Path -LiteralPath $d) { & cmd.exe /d /c "rmdir /s /q `"$d`"" 2>&1 | Out-Null } }
}

Remove-Leftovers
try {
    New-Item -ItemType Directory -Force -Path $legacy, $kit | Out-Null
    # ---- The 0.13.3 install, at C:\Program Files\KafkaTTS --------------------------------------------------------
    $baseSaid = Invoke-Native { & $Python -c 'import sys; print(sys.base_prefix)' }
    $pyBase = ([string]($baseSaid | Select-Object -Last 1)).Trim()
    $kitPython = Join-Path $legacy 'python'
    [void](Invoke-Native { & (Join-Path $env:SystemRoot 'System32\robocopy.exe') $pyBase $kitPython /E /XD site-packages test tests __pycache__ Doc tcl /NFL /NDL /NJH /NJS /NP })
    $venv = Join-Path $legacy 'venv'
    $made = Invoke-Native { & (Join-Path $kitPython 'python.exe') -m venv $venv }
    Check "setup: a venv made from the kit's Python in the old folder" (Test-Path -LiteralPath (Join-Path $venv 'Scripts\python.exe')) ($made -join ' ')
    Set-Content -LiteralPath (Join-Path $venv '.kafka-ok') -Value 'installed 2026-12-14T10:00:00, kit kit-v0.13.3 (abc1234)'
    $pipSaid = Invoke-Native { & (Join-Path $venv 'Scripts\python.exe') -c 'import importlib.metadata as m; print(m.version(''pip''))' }
    $env:KAFKA_APP_TEST_VENV_PINS = "pip=$(([string]($pipSaid | Select-Object -Last 1)).Trim())"
    $env:KAFKA_APP_TEST_SKIP_TORCH = '1'
    $env:KAFKA_APP_TEST_SKIP_GPU = '1'   # a CI runner has no NVIDIA card
    $pythonw = Join-Path $venv 'Scripts\pythonw.exe'
    $sleeper = "import time`nwhile True:`n    time.sleep(1)`n"
    Write-Stub (Join-Path $legacy 'server\kafka_server.py') $sleeper
    Write-Stub (Join-Path $legacy 'server\lexicon.default.txt') "Kafka KAHF-kah`n"
    Write-Stub (Join-Path $legacy 'server\lexicon.txt') "Kafka KAHF-kah`nArthas AR-thus`n"
    foreach ($f in 'install.ps1', 'common.ps1') { Write-Stub (Join-Path $legacy "install\$f") '# an older kit copied its install folder' }
    Write-Stub (Join-Path $legacy 'start-server.cmd') '@echo off'
    Copy-Item -LiteralPath $BridgeDll (Join-Path $legacy 'kafka_sapi.dll')
    Write-Stub (Join-Path $legacy 'kit-version.txt') 'kit-v0.13.3 (abc1234)'
    Copy-Item -LiteralPath $Exe $oldExe
    $model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
    Write-Stub (Join-Path $legacy "$model\config.json") '{"tts_model_type": "base"}'
    Write-Stub (Join-Path $legacy "$model\speech_tokenizer\config.json") '{}'
    $kept = [ordered]@{}
    $seed = 41
    foreach ($m in "$model\model.safetensors", 'models\Another-Engine--voice\weights.bin', 'piper\en_US-kafka-medium.onnx',
                   'refs\kafka_ref_clean.wav', 'refs\kafka_ref_clean.txt') {
        $kept[$m] = Write-Random (Join-Path $legacy $m) $seed
        $seed++
    }
    # The Piper voice, the clip and the voice model are the kit's here, though not the real ones
    $env:KAFKA_APP_TEST_KIT_CONTENT = (@('piper\en_US-kafka-medium.onnx', 'refs\kafka_ref_clean.wav', 'refs\kafka_ref_clean.txt' | ForEach-Object { "$_=65536 $($kept[$_])" }) + "$model=65536") -join ';'
    $kept['server\lexicon.txt'] = (Get-FileHash -LiteralPath (Join-Path $legacy 'server\lexicon.txt')).Hash
    Confirm-Key $SettingsKey
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $legacy
    Confirm-Key $hkcu
    Set-ItemProperty $hkcu -Name 'PlayerName' -Value 'Migration Test'
    Confirm-Key $inproc
    Set-ItemProperty -LiteralPath $inproc -Name '(default)' -Value (Join-Path $legacy 'kafka_sapi.dll')
    Confirm-Key $token
    Set-ItemProperty $token -Name 'CLSID' -Value $Clsid
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
    $serverAction = New-ScheduledTaskAction -Execute $pythonw -Argument "`"$(Join-Path $legacy 'server\kafka_server.py')`"" -WorkingDirectory (Join-Path $legacy 'server')
    Register-ScheduledTask -TaskName $TaskName -Action $serverAction -Principal $principal -Force | Out-Null
    $trayAction = New-ScheduledTaskAction -Execute $oldExe -Argument '--minimized' -WorkingDirectory $legacy
    Register-ScheduledTask -TaskName $TrayTaskName -Action $trayAction -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $user) -Principal $principal -Force | Out-Null
    New-Lnk (Join-Path $oldPrograms 'True Kafka TTS.lnk') $oldExe
    New-Lnk (Join-Path $oldPrograms 'Kafka voice guide.lnk') (Join-Path $legacy 'tutorial.html')
    Start-Process -FilePath $oldExe -ArgumentList '--minimized' -WorkingDirectory $legacy
    Start-Process -FilePath $pythonw -ArgumentList "`"$(Join-Path $legacy 'server\kafka_server.py')`"" -WorkingDirectory (Join-Path $legacy 'server')
    $running = Wait-Until { @(Get-AppProcesses).Count -ge 1 -and @(Get-KafkaServerProcesses).Count -ge 1 } 30
    Check 'setup: True Kafka TTS.exe and the server run from the old folder' $running
    Start-Sleep -Seconds 3

    # ---- The stand-in kit ---------------------------------------------------------------------------------
    Write-Stub (Join-Path $kit 'kit-version.txt') 'kit-v0.99.0 (migration test)'
    New-Item -ItemType Directory -Force -Path (Join-Path $kit 'app'), (Join-Path $kit 'install'), (Join-Path $kit 'bridge\dist'), (Join-Path $kit 'server\kafkatts') | Out-Null
    Copy-Item -LiteralPath $Exe (Join-Path $kit 'app\Koaxia TTS.exe')
    Copy-Item -LiteralPath $BridgeDll (Join-Path $kit 'bridge\dist\kafka_sapi.dll')
    Set-Content -LiteralPath (Join-Path $kit 'bridge\dist\kafka_sapi.dll.sha256') -Value "$((Get-FileHash -LiteralPath $BridgeDll -Algorithm SHA256).Hash.ToLower())  kafka_sapi.dll"
    Write-Stub (Join-Path $kit 'server\kafka_server.py') $sleeper
    Write-Stub (Join-Path $kit 'server\kafkatts\__init__.py') '# the kit stand-in'
    foreach ($f in 'requirements.txt', 'requirements-fast.txt', 'lexicon.txt') { Copy-Item -LiteralPath (Join-Path $repo "server\$f") (Join-Path $kit "server\$f") }
    foreach ($f in 'common.ps1', 'uninstall.ps1', 'test-voice.ps1', 'simulate-wow.ps1', 'Test Kafka Voice.cmd', 'doctor.ps1', 'Kafka Doctor.cmd',
                   'Uninstall.cmd', 'kafka_tray.py', 'tray-helper.ps1', 'helper-ui.ps1', 'tutorial.html') {
        Copy-Item -LiteralPath (Join-Path $install $f) (Join-Path $kit "install\$f")
    }
    # No refs\ in the kit (as a fast update): the clip the earlier install kept is used where it moved to

    # ---- The update: the Rust installer, whole ---------------------------------------------------------------
    $p = Start-Process -FilePath $StepExe -PassThru -NoNewWindow -ArgumentList '--install', '--kit', "`"$kit`"", '--yes', '--skip-python', '--no-voice-test', '--no-launch', '--voice-name', "`"$voiceName`""
    $null = $p.Handle
    if (-not $p.WaitForExit(600000)) { Stop-Process -Id $p.Id -Force; Check 'the install ends within 10 minutes' $false }
    Write-Host '---- install-live.log ----'
    Get-Content -LiteralPath $log -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  $_" }
    Write-Host '--------------------------'
    Check 'Koaxia TTS.exe --install exits 0' ($p.ExitCode -eq 0) "exit $($p.ExitCode)"

    Check 'no process of the old exe' (@(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { $LegacyAppExeNames -contains "$($_.Name)" }).Count -eq 0)
    Check 'the old folder is gone' (-not (Test-Path -LiteralPath $legacy))
    Check 'the old Start menu folder and its shortcuts are gone' (-not (Test-Path -LiteralPath $oldPrograms))
    Check 'the old exe is gone (old folder and new)' (-not (Test-Path -LiteralPath $oldExe) -and -not (Test-Path -LiteralPath (Join-Path $newDir 'True Kafka TTS.exe')))
    Check 'the new exe is in the new folder' (Test-Path -LiteralPath (Join-Path $newDir 'Koaxia TTS.exe'))
    Check 'the old code is gone (install\)' (-not (Test-Path (Join-Path $newDir 'install')))
    $changed = @($kept.Keys | Where-Object { -not (Test-Path (Join-Path $newDir $_)) -or (Get-FileHash -LiteralPath (Join-Path $newDir $_)).Hash -ne $kept[$_] })
    Check 'the models of both engines, Piper, the reference clips and the lexicon edit moved, byte for byte' ($changed.Count -eq 0) ($changed -join ', ')
    $cfg = Join-Path $newDir 'venv\pyvenv.cfg'
    Check "pyvenv.cfg's home is the new folder's python\" ((Get-CfgValue $cfg 'home') -ieq (Join-Path $newDir 'python')) (Get-CfgValue $cfg 'home')
    Check 'the venv was kept (its marker is the earlier kit''s)' ("$(Get-Content -LiteralPath (Join-Path $newDir 'venv\.kafka-ok') -Raw -ErrorAction SilentlyContinue)" -match 'kit-v0.13.3')
    $prefixSaid = Invoke-Native { & (Join-Path $newDir 'venv\Scripts\python.exe') -c 'import sys; print(sys.prefix)' }
    Check 'the moved venv runs' (([string]($prefixSaid | Select-Object -Last 1)).Trim().TrimEnd('\') -ieq (Join-Path $newDir 'venv')) ($prefixSaid -join ' ')
    $dll = Join-Path $newDir 'kafka_sapi.dll'
    Check "the voice's COM class points at the new folder's DLL" ((Get-RegValue $inproc '') -ieq $dll) (Get-RegValue $inproc '')
    $sig = Get-AuthenticodeSignature -LiteralPath $dll
    Check 'the DLL is signed and Valid' ("$($sig.Status)" -eq 'Valid') "$($sig.Status) $($sig.StatusMessage)"
    $exeSig = Get-AuthenticodeSignature -LiteralPath (Join-Path $newDir 'Koaxia TTS.exe')
    Check 'the exe is signed and Valid' ("$($exeSig.Status)" -eq 'Valid') "$($exeSig.Status)"
    $psSig = Get-AuthenticodeSignature -LiteralPath (Join-Path $newDir 'common.ps1')
    Check 'the scripts are signed and Valid' ("$($psSig.Status)" -eq 'Valid') "$($psSig.Status)"
    Check 'HKLM InstallDir is the new folder' ((Get-RegValue $SettingsKey 'InstallDir') -eq $newDir) (Get-RegValue $SettingsKey 'InstallDir')
    $who = Invoke-Step @('playing-user')
    Check 'who plays is who Get-PlayingUser says' ($who -ieq "exit 0: result=$(Get-PlayingUser)") "$who, not $(Get-PlayingUser)"
    Check 'HKLM ServerPythonw is the new venv' ((Get-RegValue $SettingsKey 'ServerPythonw') -ieq (Join-Path $newDir 'venv\Scripts\pythonw.exe'))
    Check "the voice's token is made, starting the new start-server.cmd" ((Get-RegValue $token 'StartCommand') -like "*$newDir\start-server.cmd*") (Get-RegValue $token 'StartCommand')
    Check "the player's name is kept" ((Get-RegValue $hkcu 'PlayerName') -eq 'Migration Test')
    $server = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    $tray = Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue
    $serverExe = if ($server) { "$(@($server.Actions | Where-Object { $_ })[0].Execute)".Trim([char]34) } else { '' }
    $trayExe = if ($tray) { "$(@($tray.Actions | Where-Object { $_ })[0].Execute)".Trim([char]34) } else { '' }
    Check 'the tasks keep their names and point into the new folder' ($serverExe -ieq (Join-Path $newDir 'venv\Scripts\pythonw.exe') -and $trayExe -ieq (Join-Path $newDir 'Koaxia TTS.exe')) "(server [$serverExe], tray [$trayExe])"
    Check "the tasks' descriptions say Koaxia TTS" ("$($server.Description)" -like 'Koaxia TTS:*' -and "$($tray.Description)" -like 'Koaxia TTS:*')
    $lnk = Join-Path $newPrograms 'Koaxia TTS.lnk'
    $shell = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
    Check 'Start menu > Koaxia TTS > Koaxia TTS opens the new exe' ((Test-Path -LiteralPath $lnk) -and $shell.TargetPath -ieq (Join-Path $newDir 'Koaxia TTS.exe'))
    Check 'Start menu > Koaxia TTS > Koaxia TTS guide is there' (Test-Path -LiteralPath (Join-Path $newPrograms 'Koaxia TTS guide.lnk'))
    $apps = @(Get-AppProcesses | Where-Object { $LegacyAppExeNames -contains "$($_.Name)" })
    Check 'no second app: nothing runs under an old name' ($apps.Count -eq 0)

    # ---- What an earlier update could not move (a file was in use): still the player's ---------------------------
    # As migration_checks.ps1 has it for install.ps1: an item both folders have keeps the old one when something would be
    # lost with it, and only then; a clip the new one lacks moves in beside its own
    $other = 'models\Another-Engine--voice'
    $kitText = [IO.File]::ReadAllText((Join-Path $repo 'refs\kafka_ref_clean.txt')).Replace("`r`n", "`n")
    foreach ($case in @(@("a clip of the player's by the name of the kit's", 'refs\kafka_ref_clean.wav'), @('lexicon edits', 'server\lexicon.txt'), @('the rest of a model that moved in part', "$other\second.bin"),
                        @('a file of a model whose copy here is cut short', "$other\weights.bin"), @('', 'refs\my_clip.wav'), @('', 'refs\kafka_ref_clean.txt', $kitText))) {
        Write-Stub (Join-Path $left 'kit-version.txt') 'kit-v0.13.4 (abc1234)'
        Write-Stub (Join-Path $left 'server\lexicon.default.txt') "the kit's`n"
        $leftFile = Join-Path $left $case[1]
        Write-Stub $leftFile $(if ($case.Count -gt 2) { $case[2] } else { 'left behind' })
        $said = Invoke-Step @('move-earlier-folder', '--from', $left, '--to', $newDir)
        if ($case[0]) {
            Check "left behind by an earlier update: $($case[0]) keeps the old folder, and is named" ((Test-Path -LiteralPath $leftFile) -and $said.Contains($leftFile)) $said
        } else {
            Check "left behind by an earlier update: a folder with nothing that would be lost goes ($(Split-Path $case[1] -Leaf))" (-not (Test-Path -LiteralPath $left) -and
                (Test-Path -LiteralPath (Join-Path $newDir $case[1]))) $said
        }
        if (Test-Path -LiteralPath $left) { Remove-Item -LiteralPath $left -Recurse -Force }
    }

    # ---- A game's folder in Program Files that every user may change (some launchers open theirs) ------------------
    Write-Stub (Join-Path $game 'game.exe') 'the game'
    & icacls.exe $game /grant '*S-1-5-32-545:(OI)(CI)M' /T /C /Q | Out-Null
    $before = (Get-Acl -LiteralPath $game).Sddl
    $said = Invoke-Step @('protect-folder', '--install-dir', $game)
    Check "a game's folder in Program Files is no install folder, and nothing in it changes" ($said -match 'exit 1:.*has other things in it' -and
        (Test-Path -LiteralPath (Join-Path $game 'game.exe')) -and (Get-Acl -LiteralPath $game).Sddl -eq $before) $said

    # ---- Uninstall --------------------------------------------------------------------------------------------
    $said = Join-Path $root 'uninstall.txt'
    $u = Start-Process -FilePath $StepExe -ArgumentList '--uninstall', '--yes' -PassThru -Wait -NoNewWindow -RedirectStandardOutput $said
    $said = @(Get-Content -LiteralPath $said)
    Write-Host ($said -join "`n")
    Check 'Koaxia TTS.exe --uninstall exits 0' ($u.ExitCode -eq 0) "exit $($u.ExitCode)"
    Start-Sleep -Seconds 5
    Check 'uninstall: both tasks are gone' (@(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0)
    $stays = @(Get-ChildItem -LiteralPath $newDir -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($newDir.Length + 1) } | Sort-Object)
    $mine = @("$other\weights.bin", 'refs\my_clip.wav', 'server\lexicon.txt' | Sort-Object)
    $unnamed = @($other, 'refs\my_clip.wav', 'server\lexicon.txt' | Where-Object { $said -notcontains "    $_" })
    Check "uninstall: only another engine's model, the player's clip and their edited lexicon stay in the install folder, and are named" (($stays -join '|') -eq ($mine -join '|') -and $unnamed.Count -eq 0) "$($stays -join '|') $($unnamed -join ', ')"
    Check 'uninstall: the Start menu folder is gone' (-not (Test-Path -LiteralPath $newPrograms))
    $certs = @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher | Where-Object { $_.Subject -eq $CertSubject })
    Check 'uninstall: the signing certificate is gone' ($certs.Count -eq 0)
    Check 'uninstall: the voice token is gone' (-not (Test-Path -LiteralPath $token))
} finally {
    Remove-Item Env:KAFKA_APP_TEST_VENV_PINS, Env:KAFKA_APP_TEST_SKIP_TORCH, Env:KAFKA_APP_TEST_SKIP_GPU, Env:KAFKA_APP_TEST_KIT_CONTENT -ErrorAction SilentlyContinue
    Remove-Leftovers
    Remove-Item -LiteralPath $token -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
    if ($null -ne $savedName) { Set-ItemProperty $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all migration checks passed (engine rust)'
exit 0
