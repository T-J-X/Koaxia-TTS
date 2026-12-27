<#
.SYNOPSIS
  The installer in the exe (R3) from end to end on Windows PowerShell 5.1: a full install with the kit's own Python and
  packages, updates from the app (the exe's own updater against a stand-in for GitHub), installs that stop part way, a
  custom folder inside a folder the player owns, and the uninstall. Administrator rights, a CI runner only (it installs
  into the real Program Files, and refuses to run where the kit is installed).

.DESCRIPTION
  -StepExe is the test build (the test-hooks feature): it is the kit's "Koaxia TTS.exe" here, so that it can be told of
  the stand-in GitHub (tools/tests/mock_release.py), to pass over the graphics card (a runner has none) and which package
  versions a kept Python environment must have. Everything else is real: Windows' prompt aside (a runner's account asks
  nothing), curl and tar, the venv, pip and its installs, the PyTorch probe (on a stand-in torch), signing, the tasks,
  the registry, the voice test's task.

  The kits are small stand-ins (kit_stand_in.ps1), cut into parts by tools/kit.py as the real ones are.
  Exits 1 on any failure.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\update_checks.ps1 -StepExe app\target\release\true_kafka_tts.exe -BridgeDll bridge\dist\kafka_sapi.dll
#>
param(
    [Parameter(Mandatory = $true)][string]$StepExe,
    [Parameter(Mandatory = $true)][string]$BridgeDll,
    [string]$Python = 'python',
    [int]$Port = 41913,
    [int]$ServerPort = 41767
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this test installs into the real Program Files: run it on a CI runner' }
$install = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $install -Parent
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')

$pf = [Environment]::GetFolderPath('ProgramFiles')
$home1 = Join-Path $pf 'Koaxia TTS'
$chosen = Join-Path $pf 'My Voice'
foreach ($d in $home1, $chosen, (Join-Path $pf 'KafkaTTS')) { if (Test-Path -LiteralPath $d) { throw "$d exists: this test needs a PC without the kit" } }
$drive = if (Test-Path 'D:\') { 'D:' } else { 'C:' }
$root = "$drive\kafka_update"
$games = "$drive\kafka_update_games"
$custom = Join-Path $games 'Koaxia TTS'
$releases = Join-Path $root 'releases'
$requests = Join-Path $root 'requests.log'
$data = Join-Path $env:ProgramData 'KafkaTTS'
$log = Join-Path $data 'install-live.log'
$updates = Join-Path $data 'update'
$exeName = 'Koaxia TTS.exe'
$voiceName = 'UpdateTestVoice'
$token = "$VoicesTokens\$(Get-TokenKeyName -VoiceName $voiceName)"
$keptVoice = "$BackupRoot\Tokens\$(Split-Path $token -Leaf)"
$otherClsid = '{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c31}'   # a stand-in for the voicepack's engine
$programs = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Koaxia TTS'
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$savedName = Get-RegValue $hkcu 'PlayerName'
$pythonPathKey = 'HKCU:\Software\Python\PythonCore'
$pins = [ordered]@{ 'torch' = '2.10.0+cu128'; 'torchaudio' = '2.10.0+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1+koaxia.1'; 'piper-tts' = '1.9.0'; 'qwen-tts-hf' = '0.1.1.post1+koaxia.1'; 'accelerate' = '1.12.0+koaxia.1' }
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
$mock = $null

# ---- Helpers --------------------------------------------------------------------------------------------------------
. (Join-Path $PSScriptRoot 'kit_stand_in.ps1')
function Get-App { @(Get-Exe '' | Where-Object { "$($_.CommandLine)" -notmatch '--(server|speak|install|update|uninstall|setup)' }) }
function Stop-Ours {
    foreach ($p in @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        $line = "$($_.CommandLine)$($_.ExecutablePath)"
        $_.ProcessId -ne $PID -and ($line -like "*$root*" -or $line -like "*$games*" -or $line -like "*$home1*" -or ($AppImageNames -contains "$($_.Name)")) })) {
        try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { }
    }
    Start-Sleep -Milliseconds 500
}
function Remove-Leftovers {
    Stop-Ours
    foreach ($t in $TaskName, $TrayTaskName, 'KafkaTTS Voice Test') { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $programs -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($l in 'Test Kafka Voice.lnk', 'Kafka Doctor.lnk') { Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) $l) -Force -ErrorAction SilentlyContinue }
    foreach ($d in $home1, $chosen, $root, $games, $updates) { Remove-Folder $d }
    Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
}
function Get-Version { return "$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt') -ErrorAction SilentlyContinue | Select-Object -First 1)" }
function Get-PartRequests { return @(Get-Requests | Where-Object { $_ -match '\.zip\.0' }) }
# What the updater has unpacked
function Get-Kits { return @(Get-ChildItem -LiteralPath (Join-Path $updates 'kit') -Directory -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }) }
function Get-VoiceText([string]$Key) { return "$(Get-RegValue $Key 'CLSID') $(Get-RegValue $Key 'ModelPath') $(Get-RegValue "$Key\Attributes" 'Vendor')" }
function Test-VoiceKept { return ((Get-RegValue $token 'CLSID') -eq $Clsid -and (Get-VoiceText $keptVoice) -eq $voicepack -and (Get-RegValue $token 'FallbackToken') -eq ($keptVoice -replace '^HKLM:\\', 'HKEY_LOCAL_MACHINE\')) }
# Download update, as the app does it: the installed exe starts itself as administrator with --update, waits, and says why
# it stopped. Then waits for the kit's installer (not for one whose window was open before).
function Update-FromApp([string]$Dir = $home1, [int]$Seconds = 900, [string]$Channel = 'alpha') {
    $open = @(Get-Exe '--install --kit' | ForEach-Object { $_.ProcessId })
    $r = Invoke-Exe (Join-Path $Dir $exeName) @('--install-step', 'start-update', '--channel', $Channel) $Seconds
    if (-not (Wait-Until { @(Get-Exe '--install --kit' | Where-Object { $_.ProcessId -notin $open }).Count -eq 0 } $Seconds)) { Write-Host '  the installer did not end' }
    return $r
}
# An app the player can open: its Start menu entry, and the exe that opens
function Test-AppThere {
    $lnk = Join-Path $programs 'Koaxia TTS.lnk'
    if (-not (Test-Path -LiteralPath $lnk)) { return $false }
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk).TargetPath
    if (-not $target -or -not (Test-Path -LiteralPath $target)) { return $false }   # (no target: an entry cut short)
    # Whole: as the kit has it, or signed by an installer
    return ((Get-Item -LiteralPath $target).Length -eq (Get-Item -LiteralPath $StepExe).Length -or (Get-AuthenticodeSignature -LiteralPath $target).Status -eq 'Valid')
}

# ---- Setup ----------------------------------------------------------------------------------------------------------
Remove-Leftovers
New-Item -ItemType Directory -Force -Path $root, $releases | Out-Null
try {
    $pipPin = Initialize-StandIn
    Check "setup: the kit's pip ($pipPin)" (Test-Path (Join-Path $root "pip\pip-$pipPin-py3-none-any.whl"))
    $kit = Join-Path $root 'first\KafkaTTS_v0.99.0'
    New-FullKit $kit 'v0.99.0'
    # GitHub itself, once: below, a server of this test stands in for it, over http. (Too many questions from this runner's
    # address are answered with 403 or 429: https worked then too.)
    $r = Invoke-Exe $StepExe @('--install-step', 'github') 120
    Check "the updater's curl reaches GitHub over https, in the environment it is given" ($r.Said -match 'result=(200|403|429)') "exit $($r.Code) $($r.Said)"
    $env:KAFKA_APP_TEST_SKIP_GPU = '1'
    $env:KAFKA_APP_TEST_VOICE_WAIT = '90'
    $env:KAFKA_APP_TEST_KIT_CONTENT = Get-KitContent $kit   # (the same in every kit here)
    $env:KAFKA_APP_TEST_GITHUB = "http://127.0.0.1:$Port"
    $env:KAFKA_APP_TEST_INSTALL_ARGS = "--yes --no-launch --no-voice-test --port $ServerPort --voice-name $voiceName"

    # ---- 1. A full install on a PC without the kit, from a kit behind a junction ------------------------------------
    Write-Host '==== 1. A full install'
    $link = Join-Path $root 'link'
    & cmd.exe /d /c "mklink /J `"$link`" `"$(Join-Path $root 'first')`"" | Out-Null
    # A program of the player's puts a folder of its own on every Python's path, unless it runs isolated
    $evil = Join-Path $root 'planted'
    $marker = Join-Path $root 'planted-ran.txt'
    Write-Stub (Join-Path $evil 'sitecustomize.py') "import sys; open(r'$marker', 'a').write(' '.join(sys.argv) + '\n')"
    $pyVersion = ([string](Invoke-Native { & $Python -c 'import sys; print(sys.winver)' } | Select-Object -Last 1)).Trim()
    $hadPythonKey = Test-Path -LiteralPath $pythonPathKey
    New-Item -Path "$pythonPathKey\$pyVersion\PythonPath\planted" -Force | Out-Null
    Set-ItemProperty -LiteralPath "$pythonPathKey\$pyVersion\PythonPath\planted" -Name '(default)' -Value $evil
    [void](Invoke-Native { & (Join-Path $kit 'python\python.exe') -c 'pass' })
    Check "setup: the planted folder reaches a Python that is not isolated" (Test-Path -LiteralPath $marker)
    Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
    # The voicepack's own voice has the name this kit's takes
    $engineFile = Join-Path $root 'voicepack\engine.dll'
    Write-Stub $engineFile 'the voicepack''s engine'
    Confirm-Key "HKLM:\SOFTWARE\Classes\CLSID\$otherClsid\InprocServer32"
    Set-ItemProperty "HKLM:\SOFTWARE\Classes\CLSID\$otherClsid\InprocServer32" -Name '(default)' -Value $engineFile
    Confirm-Key "$token\Attributes"
    Set-ItemProperty $token -Name '(default)' -Value $voiceName
    Set-ItemProperty $token -Name 'CLSID' -Value $otherClsid
    Set-ItemProperty $token -Name 'ModelPath' -Value 'kafka-1.onnx'
    Set-ItemProperty "$token\Attributes" -Name 'Vendor' -Value 'The voicepack'
    $voicepack = Get-VoiceText $token
    $r = Invoke-Exe (Join-Path $link "KafkaTTS_v0.99.0\app\$exeName") @('--install', '--kit', (Join-Path $link 'KafkaTTS_v0.99.0'), '--yes', '--no-launch', '--port', "$ServerPort", '--voice-name', $voiceName)
    Show-Log
    Check 'the install ends well' ($r.Code -eq 0) "exit $($r.Code)"
    # (the TTS server is the player's own program: it runs with their rights, not an administrator's)
    $ran = @(Get-Content -LiteralPath $marker -ErrorAction SilentlyContinue | Where-Object { $_ -notmatch 'kafka_server\.py' })
    Check 'no Python the installer started read the planted folder' ($ran.Count -eq 0) ($ran -join '; ')
    Remove-Item -LiteralPath "$pythonPathKey\$pyVersion\PythonPath" -Recurse -Force -ErrorAction SilentlyContinue
    if (-not $hadPythonKey) { Remove-Item -LiteralPath $pythonPathKey -Recurse -Force -ErrorAction SilentlyContinue }
    $have = @($pins.Keys | Where-Object { (Get-Installed $home1 $_) -ne $pins[$_] } | ForEach-Object { "$_ $(Get-Installed $home1 $_)" })
    Check "the kit's packages are in the venv, by pip $pipPin" ($have.Count -eq 0 -and (Get-Installed $home1 'pip') -eq $pipPin) "$($have -join ', '); pip $(Get-Installed $home1 'pip')"
    Check 'the log has what pip said, and what the PyTorch probe found' ((Get-Log) -match 'Successfully installed .*torch-2\.10\.0' -and (Get-Log) -match 'PyTorch 2\.10\.0\+cu128 \| Stand-in RTX')
    Check 'the kit is what is installed' ((Get-Version) -like 'kit-v0.99.0*') (Get-Version)
    $dll = Join-Path $home1 'kafka_sapi.dll'
    Check 'the bridge is signed, registered, and has no unsigned copy beside it' ((Get-AuthenticodeSignature -LiteralPath $dll).Status -eq 'Valid' -and
        (Get-RegValue "HKLM:\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32" '') -ieq $dll -and -not (Test-Path (Join-Path $home1 'kafka_sapi.new.dll')))
    Check 'one certificate is trusted for it' (@(Get-ChildItem Cert:\LocalMachine\Root | Where-Object { $_.Subject -eq $CertSubject }).Count -eq 1)
    Check 'the voice test asked the server, then spoke through the task (a runner has no sound device)' ((Get-Log) -match 'Test: .*(stand-in, 2\.50x real time|ended with code 1[01])') ((Get-Log) -split "`n" | Where-Object { $_ -match 'Test:' })
    Check "the voicepack's own voice is kept as the backup voice" (Test-VoiceKept) "[$(Get-VoiceText $keptVoice)] [$(Get-RegValue $token 'FallbackToken')]"
    Check 'the kit brought no engine of its own' (-not (Test-Path (Join-Path $home1 'server\engines')))
    $left = @(Get-ChildItem -LiteralPath $data -Force | Where-Object { $_.Name -like 'setup-*' }) + @(Get-ChildItem -LiteralPath (Join-Path $data 'tmp') -Force -ErrorAction SilentlyContinue)
    Check "nothing is left in the installer's own temporary folders" ($left.Count -eq 0) (@($left | ForEach-Object { $_.FullName }) -join ', ')
    Check 'the kit it came from is left as it was (it is not the updater''s)' (Test-Path (Join-Path $kit "app\$exeName"))
    $lnk = Join-Path $programs 'Koaxia TTS.lnk'
    $copy = Join-Path $root 'copy.lnk'
    Copy-Item -LiteralPath $lnk $copy
    [void](Set-ShortcutAppId $copy 'x')   # (compiles common.ps1's reader)
    Check 'the Start menu entry has the app''s id, as common.ps1 writes and reads it' ((Get-ShortcutAppId $lnk) -eq $AppUserModelId) "[$(Get-ShortcutAppId $lnk)]"

    # ---- 2. A fast update from the app ------------------------------------------------------------------------------
    Write-Host '==== 2. A fast update from the app'
    $mock = Start-Process -FilePath $Python -ArgumentList "`"$(Join-Path $repo 'tools\tests\mock_release.py')`"", "`"$releases`"", "$Port", "`"$requests`"" -PassThru -WindowStyle Hidden
    $null = $mock.Handle  # keep the captured process identity, not a later process using the PID
    if (-not (Wait-Until { try { $mock.Refresh(); if ($mock.HasExited) { return $false }; [void](Invoke-RestMethod "http://127.0.0.1:$Port/repos/T-J-X/Koaxia-TTS/releases" -TimeoutSec 2); $true } catch { $false } } 30)) { throw "the release fixture did not start" }
    Write-Stub (Join-Path $home1 'server\engines\mine\engine.json') '{"id": "mine"}'
    Write-Stub (Join-Path $home1 'server\engines\mine\__pycache__\mine.cpython-312.pyc') 'compiled'
    Write-Stub (Join-Path $home1 'server\engines\tone\engine.json') '{"id": "tone", "mine": true}'
    Write-Stub (Join-Path $home1 'server\kafkatts\old_module.py') '# gone in the next kit'
    Add-Content -LiteralPath (Join-Path $home1 'server\lexicon.txt') -Value 'Arthas AR-thus'
    $engines = @(Get-ChildItem -LiteralPath (Join-Path $home1 'server\engines') -Recurse -File | ForEach-Object { "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)" }) -join "`n"
    $switches = @{ 'Transport' = 'http'; 'LuxStream' = 'on' }
    foreach ($n in $switches.Keys) { Set-ItemProperty -LiteralPath $SettingsKey -Name $n -Value $switches[$n] }
    New-Release 'v0.99.1'
    Check 'the installed exe may start its own update' ((Invoke-Exe (Join-Path $home1 $exeName) @('--install-step', 'can-update')).Said -match 'result=True')
    Check 'a copy of it somewhere else may not' ((Invoke-Exe $StepExe @('--install-step', 'can-update')).Said -match 'result=False')
    $r = Update-FromApp
    Show-Log (Join-Path $updates 'update.log'); Show-Log
    Check 'the update starts the kit''s installer' ($r.Code -eq 0) $r.Said
    Check 'the newer kit is installed' ((Get-Version) -like 'kit-v0.99.1*') (Get-Version)
    $asked = Get-Requests
    Check 'it downloaded the small archive and its checksum, nothing else' (@($asked | Where-Object { $_ -match '/dl/' }).Count -eq 2 -and @($asked | Where-Object { $_ -match 'KafkaTTS_update\.zip' }).Count -eq 2) ($asked -join '; ')
    Check 'the Python environment is the one from before' ("$(Get-Content -LiteralPath (Join-Path $home1 'venv\.kafka-ok') -Raw)" -match 'v0\.99\.0')
    $enginesNow = @(Get-ChildItem -LiteralPath (Join-Path $home1 'server\engines') -Recurse -File | ForEach-Object { "$($_.FullName) $((Get-FileHash -LiteralPath $_.FullName).Hash)" }) -join "`n"
    Check 'the engines added by hand are as they were, one named like the kit''s sample too' ($enginesNow -eq $engines) $enginesNow
    Check 'the installer says so' ((Get-Log) -match 'Your voice engines: kept mine, tone')
    Check 'the lexicon keeps the edit, the old module is gone' ((Get-Content -LiteralPath (Join-Path $home1 'server\lexicon.txt') -Raw) -match 'Arthas AR-thus' -and -not (Test-Path (Join-Path $home1 'server\kafkatts\old_module.py')))
    Check "the voicepack's voice is still kept, and is the backup voice" (Test-VoiceKept) "[$(Get-VoiceText $keptVoice)] [$(Get-RegValue $token 'FallbackToken')]"
    Check 'the switches set for everyone on the PC are still set' (@($switches.Keys | Where-Object { (Get-RegValue $SettingsKey $_) -ne $switches[$_] }).Count -eq 0)
    $progress = Get-Content -LiteralPath (Join-Path $updates 'ui\progress.json') -Raw | ConvertFrom-Json
    Check 'the app''s bar reads that it is done' ($progress.done -eq $true -and -not $progress.error)
    $acl = Get-Acl -LiteralPath $updates
    $writers = @($acl.Access | Where-Object { "$($_.IdentityReference)" -notmatch 'SYSTEM$|Administrators$' -and "$($_.FileSystemRights)" -match 'Write|Modify|FullControl|Delete|Create' })
    Check 'only administrators can change the updater''s folder' ($acl.AreAccessRulesProtected -and $writers.Count -eq 0) $acl.Sddl
    Check 'the unpacked kit is gone after its install' (@(Get-Kits).Count -eq 0 -and -not (Test-Path (Join-Path $updates 'unpacked.json'))) (@(Get-Kits) -join ', ')
    Check 'both tasks point at the install' (@(Get-ScheduledTask -TaskName 'KafkaTTS*' | Where-Object { "$($_.Actions[0].Execute)" -like "*$home1*" }).Count -eq 2)

    # ---- 3. A kit with other packages: the full kit, in parts, over a bad connection ----------------------------------
    Write-Host '==== 3. A kit that needs other packages'
    New-Release 'v0.99.2' @{ 'transformers' = '5.16.0' }
    $env:KAFKA_APP_TEST_VENV_PINS = 'torch=2.10.0+cu128;transformers=5.16.0'
    $parts = @(Get-ChildItem -LiteralPath (Join-Path $releases 'kit-v0.99.2') -Filter '*.zip.0*' | Sort-Object Name | ForEach-Object { $_.Name })
    Check 'setup: the full kit has several parts' ($parts.Count -ge 2) "$($parts.Count)"
    Set-Faults (@{ drop = @($parts[1]) } | ConvertTo-Json)
    # Something of an earlier try's kit is in use and cannot go
    $open = Join-Path $updates 'kit\kit-v0.99.2-1\app\open.exe'
    Write-Stub $open 'in use'
    $inUse = [IO.File]::Open($open, 'Open', 'Read', 'Read')
    Reset-Requests
    $r = Update-FromApp
    $inUse.Dispose()
    Show-Log (Join-Path $updates 'update.log'); Show-Log
    Check 'the update goes through' ($r.Code -eq 0 -and (Get-Version) -like 'kit-v0.99.2*') "$($r.Said) $(Get-Version)"
    $asked = Get-Requests
    $small = @($asked | Select-String -Pattern 'KafkaTTS_update\.zip range' | ForEach-Object { $_.LineNumber })
    $large = @($asked | Select-String -Pattern '\.zip\.0' | ForEach-Object { $_.LineNumber })
    Check 'the new kit''s own installer said the small archive does not do, then the parts came' ($small.Count -ge 1 -and $large.Count -ge $parts.Count -and $small[-1] -lt $large[0]) ($asked -join '; ')
    Check 'the part that stopped half way was carried on, not started again' (@($asked | Where-Object { $_ -match [regex]::Escape($parts[1]) -and $_ -match 'range=bytes=[1-9]' }).Count -eq 1) ($asked -join '; ')
    Check 'the Python environment has the new package' ((Get-Installed $home1 'transformers') -eq '5.16.0') (Get-Installed $home1 'transformers')
    Check 'the engines are still there' (Test-Path (Join-Path $home1 'server\engines\mine\engine.json'))
    $left = @(Get-ChildItem -LiteralPath $updates -Force | Where-Object { $_.Name -notin 'ui', 'update.log', 'kit' }) + @(Get-ChildItem -LiteralPath (Join-Path $updates 'kit') -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne 'kit-v0.99.2-1' })
    Check 'nothing it downloaded or unpacked is left' ($left.Count -eq 0) (@($left | ForEach-Object { $_.FullName }) -join ', ')
    Set-Faults

    # ---- 4. Updates that cannot go ahead change nothing -------------------------------------------------------------
    Write-Host '==== 4. Updates that cannot go ahead'
    New-Release 'v0.99.3' @{ 'transformers' = '5.16.0' }
    # (what a running Python compiles for itself aside)
    function Get-Snapshot { return @(Get-ChildItem -LiteralPath $home1 -Recurse -File | Where-Object { $_.FullName -notmatch '__pycache__' } | ForEach-Object { "$($_.FullName) $($_.Length) $($_.LastWriteTimeUtc.Ticks)" }) -join "`n" }
    $before = Get-Snapshot
    function Test-Untouched { return ((Get-Snapshot) -eq $before -and @(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 2) }
    Set-Faults '{"corrupt": ["KafkaTTS_update.zip"]}'
    $r = Update-FromApp
    Check 'a file that comes damaged twice stops it, and the app is told why' ($r.Code -eq 1 -and $r.Said -match 'came down damaged twice') $r.Said
    Check 'nothing was changed' (Test-Untouched)
    Set-Faults '{"longer": ["KafkaTTS_update.zip"]}'
    $r = Update-FromApp -Seconds 120
    Check 'a file that is not the one in the list stops it at once' ($r.Code -eq 1 -and $r.Said -match 'sent another KafkaTTS_update\.zip than its list names') $r.Said
    Set-Faults
    $lock = [IO.File]::Open((Join-Path $updates 'lock'), 'OpenOrCreate', 'ReadWrite', 'None')
    $r = Update-FromApp
    $lock.Close(); Remove-Item -LiteralPath (Join-Path $updates 'lock') -Force -ErrorAction SilentlyContinue
    Check 'a second updater says that one runs' ($r.Code -eq 1 -and $r.Said -match 'another update is already downloading') $r.Said
    Reset-Requests
    $gone = Start-Process cmd.exe -ArgumentList '/c exit' -PassThru -WindowStyle Hidden; $gone.WaitForExit()
    $r = Invoke-Exe (Join-Path $home1 $exeName) @('--update', '--channel', 'alpha', '--owner', "$($gone.Id)")
    Check 'without the app that asked for it, it stops before it downloads anything' ($r.Code -eq 3 -and @(Get-Requests | Where-Object { $_ -match '/dl/' }).Count -eq 0) "exit $($r.Code); $((Get-Requests) -join '; ')"
    $r = Invoke-Exe (Join-Path $home1 $exeName) @('--update', '--kit', $kit)
    Check 'it takes no kit from its command line' ($r.Code -eq 1)
    # The old kit's venv is not this kit's: a fast update started by get-kafka.ps1 stops before it takes anything apart
    $env:KAFKA_APP_TEST_VENV_PINS = 'torch=9.9.9'
    $fast = Join-Path $root 'fast\KafkaTTS_update'
    New-Code $fast 'v0.99.3'
    $r = Invoke-Exe (Join-Path $fast "app\$exeName") @('--install', '--kit', $fast, '--fast-update', '--yes', '--no-launch', '--port', "$ServerPort")
    Check 'a fast update that cannot keep the Python environment asks for the full kit (exit 5)' ($r.Code -eq 5 -and $r.Said -match 'KAFKA_FULL_KIT') "exit $($r.Code) $($r.Said)"
    Check 'and nothing was changed' (Test-Untouched)
    $env:KAFKA_APP_TEST_VENV_PINS = 'torch=2.10.0+cu128;transformers=5.16.0'
    # Its window closed, or the power gone, while the old kit is taken apart: there is an app to open wherever it ends
    $versionFile = Join-Path $home1 'kit-version.txt'
    foreach ($ms in 0, 100, 700) {
        Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue
        $was = [IO.File]::GetLastWriteTimeUtc($versionFile)
        $step = Start-Process -FilePath (Join-Path $home1 $exeName) -ArgumentList '--install-step', 'start-update', '--channel', 'alpha' -PassThru -WindowStyle Hidden
        [void](Wait-Until { (Get-Log) -match 'CLEAN REINSTALL' } 180)
        # (it waits for the updater that started it, about 3 s: time to find it.) The first change says that no kit is installed
        $ended = @(Get-Exe '--install --kit')
        $until = (Get-Date).AddSeconds(60)
        while ([IO.File]::GetLastWriteTimeUtc($versionFile) -eq $was -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 2 }
        Start-Sleep -Milliseconds $ms
        foreach ($p in $ended) { try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { } }
        $end = (Get-Log).Split("`n")[-1]
        [void]$step.WaitForExit(60000)
        Start-Sleep -Milliseconds 500
        Check "its window closed $ms ms after that began: there is an app to open" ($ended.Count -eq 1 -and (Get-Version) -eq 'unfinished' -and (Test-AppThere)) "$($ended.Count) ended after [$end]; $(Get-Version); $(@(Get-ChildItem -LiteralPath $programs -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }) -join ', ')"
    }
    # What a stop in the middle of a file leaves: every one is made beside its place first
    $halves = 'kit-version.txt.new', "$exeName.new", 'kafka_sapi.new.dll', 'common.ps1.new', 'start-server.cmd.new', 'server\kafka_server.py.new'
    foreach ($rel in $halves) { Write-Stub (Join-Path $home1 $rel) 'half a file' }
    $says = @(Get-Content -LiteralPath $versionFile)
    Check 'what is installed then does not pass for a kit, and says which one was being installed' ($says[0] -eq 'unfinished' -and $says[1] -like 'kit-v0.99.3*') ($says -join ' | ')
    Check 'the app starts in the tray at the next logon too' (Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue)
    # An entry cut short as it was written (0.13.6 wrote it in its place), and one that was being made beside it
    [IO.File]::WriteAllBytes((Join-Path $programs 'Koaxia TTS.lnk'), (New-Object byte[] 0))
    Write-Stub (Join-Path $programs 'Koaxia TTS.lnk.new') 'half an entry'
    Check 'an entry that was cut short does not pass for an app to open' (-not (Test-AppThere))
    # On the stable channel, as GitHub has it today: every kit whose installer can finish this is a pre-release, and the newest
    # that is none is from long before
    Write-Stub (Join-Path $releases 'kit-v8\kit.json') '{"files": []}'
    Write-Stub (Join-Path $releases 'kit-v8\KafkaTTS_v8.zip.001') 'an old kit'
    Set-Faults (@{ prerelease = @(Get-ChildItem -LiteralPath $releases -Directory | Where-Object { $_.Name -ne 'kit-v8' } | ForEach-Object { $_.Name }) } | ConvertTo-Json)
    Reset-Requests
    $r = Update-FromApp -Channel 'stable'
    Check 'and the next update finishes it, on the stable channel too, never with an older kit' ($r.Code -eq 0 -and (Get-Version) -like 'kit-v0.99.3*' -and
        @(Get-Requests | Where-Object { $_ -match '/dl/kit-v8/' }).Count -eq 0) "$($r.Said) $(Get-Version)"
    Check 'its Start menu entry is whole again, with nothing left beside it' ((Test-AppThere) -and @(Get-ChildItem -LiteralPath $programs -Filter '*.new' -Force).Count -eq 0) "$(@(Get-ChildItem -LiteralPath $programs -Force | ForEach-Object { "$($_.Name) $($_.Length)" }) -join ', ')"
    Set-Faults
    Remove-Folder (Join-Path $releases 'kit-v8')
    $left = @($halves | Where-Object { Test-Path -LiteralPath (Join-Path $home1 $_) })
    Check 'half a file that a stop left was no obstacle, and is gone' ($left.Count -eq 0) ($left -join ', ')

    # ---- 5. An install that stops part way, and the next try -------------------------------------------------------
    Write-Host '==== 5. An install that stops part way'
    # The full kit of a later version, with a package missing among its wheels
    $wheel = 'transformers-5.17.0-py3-none-any.whl'
    New-Release 'v0.99.4' @{ 'transformers' = '5.17.0' } $wheel
    $env:KAFKA_APP_TEST_VENV_PINS = 'torch=2.10.0+cu128;transformers=5.17.0'
    Reset-Requests
    # As a player has it: the app is open, and the installer waits for Enter once it has stopped
    $asked = $env:KAFKA_APP_TEST_INSTALL_ARGS
    $env:KAFKA_APP_TEST_INSTALL_ARGS = "--no-voice-test --port $ServerPort --voice-name $voiceName"
    Start-Process -FilePath (Join-Path $home1 $exeName) -ArgumentList '--minimized'
    [void](Wait-Until { @(Get-App).Count -eq 1 } 30)
    $app = @(Get-App | ForEach-Object { $_.ProcessId })
    $r = Invoke-Exe (Join-Path $home1 $exeName) @('--install-step', 'start-update', '--channel', 'alpha')
    # Its Start menu entry is there again while Python is put in place: opened now, it would start a server from that
    [void](Wait-Until { (Get-Log) -match 'PYTHON & PYTORCH' } 120)
    $early = Start-Process -FilePath (Join-Path $home1 $exeName) -PassThru
    $closed = $early.WaitForExit(15000)
    Check 'the app cannot be opened while the installer works' ($closed -and @(Get-App).Count -eq 0 -and (Get-Log) -notmatch 'STOPPED') "ended: $closed; $(@(Get-App | ForEach-Object { $_.CommandLine }) -join ', '); $((Get-Log).Split("`n")[-1])"
    [void](Wait-Until { (Get-Log) -match 'STOPPED: installing' } 300)
    $env:KAFKA_APP_TEST_INSTALL_ARGS = $asked
    Check 'the app that was open is closed, and opened again after the stop' (Wait-Until { @(Get-App).Count -eq 1 -and @(Get-App)[0].ProcessId -notin $app } 30) "$app, now $(@(Get-App | ForEach-Object { $_.ProcessId }) -join ', ')"
    Start-Sleep -Seconds 5
    $window = @(Get-Exe '--install --kit')
    Check 'the installer''s window stays until someone has read it' ($window.Count -eq 1) "$($window.Count)"
    Show-Log
    Check 'the installer started, and stopped in pip' ($r.Code -eq 0 -and (Get-Log) -match 'STOPPED: installing the packages from the kit failed') "$($r.Said)"
    Check 'the log says what pip said' ((Get-Log) -match 'No matching distribution found for transformers==5\.17\.0')
    Check 'the stopped install does not pass for the new kit' ((Get-Version) -eq 'unfinished') (Get-Version)
    Check 'there is an app to open: Start menu, tray task, exe' ((Test-Path (Join-Path $programs 'Koaxia TTS.lnk')) -and (Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue) -and (Test-Path (Join-Path $home1 $exeName)))
    Check 'WoW still has a voice engine it may load' ((Get-AuthenticodeSignature -LiteralPath $dll).Status -eq 'Valid' -and (Get-RegValue "HKLM:\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32" '') -ieq $dll)
    $first = @(Get-PartRequests).Count
    $kept = @(Get-ChildItem -LiteralPath (Join-Path $updates 'kit') -Recurse -Directory -Filter 'wheels' -ErrorAction SilentlyContinue) | Select-Object -First 1
    Check 'the unpacked kit is kept for the next try' $kept
    # An antivirus takes a file out of it: it is not used again, but got again (that window is still open meanwhile, and its
    # exe runs from the kit)
    $keptKit = Split-Path $kept.FullName
    Remove-Item -LiteralPath (Join-Path $keptKit 'bridge\dist\kafka_sapi.dll') -Force
    $r = Update-FromApp
    $second = @(Get-PartRequests).Count
    Check 'one that is no longer whole is got again, not used for ever' ($r.Code -eq 0 -and $second -gt $first -and (Get-Content -LiteralPath (Join-Path $updates 'update.log') -Raw) -match 'not used again: .*kafka_sapi\.dll') "$($r.Said); $first requests for parts, then $second"
    Check 'its folder went, although the window is open' (-not (Test-Path -LiteralPath $keptKit) -and @(Get-Kits).Count -eq 1) (@(Get-Kits) -join ', ')
    $first = $second
    $kept = @(Get-ChildItem -LiteralPath (Join-Path $updates 'kit') -Recurse -Directory -Filter 'wheels' -ErrorAction SilentlyContinue) | Select-Object -First 1
    if ($kept) { Copy-Item -LiteralPath (Join-Path $root $wheel) $kept.FullName }
    $r = Update-FromApp
    Show-Log (Join-Path $updates 'update.log'); Show-Log
    Check 'the next try installs it, without a second download' ($r.Code -eq 0 -and (Get-Version) -like 'kit-v0.99.4*' -and @(Get-PartRequests).Count -eq $first) "$(Get-Version); $((Get-Requests) -join '; ')"
    Check 'with its packages' ((Get-Installed $home1 'transformers') -eq '5.17.0') (Get-Installed $home1 'transformers')
    Check 'and no kit is left, however many windows are open' (@(Get-Kits).Count -eq 0) (@(Get-Kits) -join ', ')
    foreach ($p in $window) { try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { } }

    # ---- 6. The uninstall, from the installed exe itself --------------------------------------------------------------
    Write-Host '==== 6. The uninstall'
    $r = Invoke-Exe (Join-Path $home1 $exeName) @('--uninstall', '--yes')
    Write-Host $r.Said
    Check 'it ends well' ($r.Code -eq 0) "exit $($r.Code)"
    $left = @(Get-ChildItem -LiteralPath $home1 -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($home1.Length + 1) } | Sort-Object)
    $mine = @('server\engines\mine\__pycache__\mine.cpython-312.pyc', 'server\engines\mine\engine.json', 'server\engines\tone\engine.json', 'server\lexicon.txt' | Sort-Object)
    $unnamed = @('server\engines', 'server\lexicon.txt' | Where-Object { -not $r.Said.Contains("`n    $_`n") })
    Check "only the player's voice engines and their edited lexicon stay in the install folder, and are named" (($left -join '|') -eq ($mine -join '|') -and $unnamed.Count -eq 0 -and
        $r.Said.Contains("$home1 stays, because")) "$($left -join '|') $($unnamed -join ', ')"
    Remove-Folder $home1
    Check 'tasks, Start menu, voice, certificate and settings are gone' (@(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0 -and -not (Test-Path -LiteralPath $programs) -and
        -not (Test-Path -LiteralPath "HKLM:\SOFTWARE\Classes\CLSID\$Clsid") -and -not (Test-Path -LiteralPath $SettingsKey) -and
        @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher | Where-Object { $_.Subject -eq $CertSubject }).Count -eq 0)
    Check "the voicepack's own voice is back, as it was" ((Get-VoiceText $token) -eq $voicepack) "[$(Get-VoiceText $token)]"
    Remove-Item -LiteralPath $token -Recurse -Force -ErrorAction SilentlyContinue
    Check 'the updater''s folder is gone' (-not (Test-Path -LiteralPath $updates))
    $pending = @((Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager' -Name PendingFileRenameOperations -ErrorAction SilentlyContinue).PendingFileRenameOperations | Where-Object { "$_" -match 'Koaxia|KafkaTTS' })
    Check 'at its next start Windows deletes only names nothing else will have' (@($pending | Where-Object { "$_" -notmatch 'KafkaTTS\\removed-\d+-\d+\.exe$' }).Count -eq 0 -and $pending.Count -ge 1) ($pending -join '; ')

    # ---- 7. A first install into a folder of the player's choice, closed while it makes the Python environment ---------
    Write-Host '==== 7. A first install that stops'
    Remove-Item Env:KAFKA_APP_TEST_VENV_PINS -ErrorAction SilentlyContinue
    $common = @('--yes', '--no-launch', '--no-voice-test', '--port', "$ServerPort", '--voice-name', $voiceName)
    $exe0 = Join-Path $kit "app\$exeName"
    Remove-Item -LiteralPath $log -Force -ErrorAction SilentlyContinue
    $p = Start-Process -FilePath $exe0 -ArgumentList (@('--install', '--kit', "`"$kit`"", '--install-dir', "`"$chosen`"") + $common) -PassThru -WindowStyle Hidden
    [void](Wait-Until { (Get-Log) -match 'PYTHON & PYTORCH' } 120)
    try { Stop-Process -Id $p.Id -Force -ErrorAction Stop } catch { }
    Stop-Ours
    $known = (Invoke-Exe $StepExe @('--install-step', 'resolve-dir')).Said
    $says = "$(Get-Content -LiteralPath (Join-Path $chosen 'kit-version.txt') -ErrorAction SilentlyContinue | Select-Object -First 1)"
    Check 'the next one goes on in the folder it was to go to, and it does not count as installed' ($known -match "result=$([regex]::Escape($chosen))(\s|$)" -and $says -eq 'unfinished' -and -not (Get-RegValue $SettingsKey 'TokenKey')) "$known [$says]"
    $r = Invoke-Exe (Join-Path $chosen $exeName) @('--uninstall', '--yes')
    Check 'and an uninstall takes that one away' ($r.Code -eq 0 -and -not (Test-Path -LiteralPath $chosen) -and -not (Test-Path -LiteralPath $SettingsKey)) "exit $($r.Code) $($r.Said)"

    # ---- 8. A custom folder inside a folder the player owns -----------------------------------------------------------
    Write-Host '==== 8. A custom folder'
    New-Item -ItemType Directory -Force -Path $custom | Out-Null
    & icacls.exe $games /setowner '*S-1-5-32-545' /T /C /Q | Out-Null
    & icacls.exe $games /grant '*S-1-5-32-545:(OI)(CI)M' /T /C /Q | Out-Null
    $r = Invoke-Exe $exe0 (@('--install', '--kit', $kit, '--install-dir', $custom) + $common)
    Check 'one that is only named on the command line is refused' ($r.Code -eq 1 -and $r.Said -match 'can rename or replace') $r.Said
    # What an earlier kit left there, as install.ps1 did before it locked such a folder: the player's, registered
    Copy-Item -LiteralPath $BridgeDll (Join-Path $custom 'kafka_sapi.dll')
    Write-Stub (Join-Path $custom 'kit-version.txt') 'kit-v0.12.2 (abc1234)'
    Write-Stub (Join-Path $custom 'server\kafka_server.py') $server
    Write-Stub (Join-Path $custom 'server\engines\mine\engine.json') '{"id": "mine"}'
    Write-Random (Join-Path $custom 'models\Another-Engine--voice\weights.bin') 11
    $weights = (Get-FileHash -LiteralPath (Join-Path $custom 'models\Another-Engine--voice\weights.bin')).Hash
    foreach ($f in 'version.dll', 'server\argparse.py') { Write-Stub (Join-Path $custom $f) 'planted' }
    Write-Stub (Join-Path $custom 'server\lexicon.txt') 'Arthas AR-thus'
    Write-Stub (Join-Path $custom 'venv\pyvenv.cfg') 'home = C:\nowhere'
    Write-Stub (Join-Path $custom 'venv\Scripts\python.exe') 'the player''s programs could change this'
    Write-Stub (Join-Path $custom 'venv\.kafka-ok') 'x'
    # Python reads a pyvenv.cfg one folder above its exe too, isolated or not, and loads code from the folder that names
    $theirHome = Join-Path $root 'their home'
    Write-Stub (Join-Path $theirHome 'sitecustomize.py') "import sys; open(r'$marker', 'a').write(' '.join(sys.argv) + '\n')"
    Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
    Write-Stub (Join-Path $kit 'pyvenv.cfg') "home = $theirHome"
    [void](Invoke-Native { & (Join-Path $kit 'python\python.exe') -I -c 'pass' })
    Check "setup: a pyvenv.cfg above a Python makes it run that folder's code, isolated too" (Test-Path -LiteralPath $marker)
    Remove-Item -LiteralPath (Join-Path $kit 'pyvenv.cfg'), $marker -Force -ErrorAction SilentlyContinue
    Write-Stub (Join-Path $custom 'pyvenv.cfg') "home = $theirHome"
    & icacls.exe $games /setowner '*S-1-5-32-545' /T /C /Q | Out-Null
    Confirm-Key $SettingsKey
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $custom
    $r = Invoke-Exe (Join-Path $fast "app\$exeName") (@('--install', '--kit', $fast, '--fast-update') + $common)
    Check 'a fast update there needs the full kit, and changes nothing' ($r.Code -eq 5 -and (Test-Path (Join-Path $custom 'venv\Scripts\python.exe'))) "exit $($r.Code) $($r.Said)"
    $r = Invoke-Exe $exe0 (@('--install', '--kit', $kit) + $common)
    Show-Log
    Check 'the registered one is updated where it is' ($r.Code -eq 0 -and "$(Get-Content -LiteralPath (Join-Path $custom 'kit-version.txt'))" -like 'kit-v0.99.0*') "exit $($r.Code) $($r.Said)"
    Check 'it is locked now' (Test-AdminOnlyAcl $custom) (Get-Acl -LiteralPath $custom).Sddl
    $open = @(Get-ChildItem -LiteralPath $custom -Recurse -Force | Where-Object { "$((Get-Acl -LiteralPath $_.FullName).Access | Where-Object { "$($_.IdentityReference)" -match 'Users$' -and "$($_.FileSystemRights)" -match 'Write|Modify|FullControl' })" })
    Check 'and everything in it' ($open.Count -eq 0) (@($open | Select-Object -First 5 | ForEach-Object { $_.FullName }) -join ', ')
    Check 'its Python environment was made again, its other models are kept' ((Get-Installed $custom 'torch') -eq '2.10.0+cu128' -and
        (Get-FileHash -LiteralPath (Join-Path $custom 'models\Another-Engine--voice\weights.bin')).Hash -eq $weights)
    Check 'an engine others could change is kept, turned off, and named' ((Test-Path (Join-Path $custom 'server\engines\mine\engine.json.off')) -and -not (Test-Path (Join-Path $custom 'server\engines\mine\engine.json')) -and
        (Get-Log) -match 'Your voice engines: kept but turned off: mine ')
    Check 'code somebody else left there is gone, the lexicon keeps the edit' (-not (Test-Path (Join-Path $custom 'version.dll')) -and -not (Test-Path (Join-Path $custom 'server\argparse.py')) -and
        (Get-Content -LiteralPath (Join-Path $custom 'server\lexicon.txt') -Raw) -match 'Arthas AR-thus' -and (Test-Path (Join-Path $custom $exeName)))
    $aside = Join-Path $custom $SetAsideName
    $there = @('version.dll', 'server\argparse.py', 'pyvenv.cfg' | Where-Object { Test-Path -LiteralPath (Join-Path $aside $_) -PathType Leaf })
    Check 'it is set aside in there, and the end of the install says so' ($there.Count -eq 3 -and (Get-Log) -match "Set aside: .*version\.dll.* in $([regex]::Escape($aside)): not the kit's") "$($there -join ', ') $(@((Get-Log) -split "`n" | Where-Object { $_ -match 'Set aside' }) -join '; ')"
    $ran = @(Get-Content -LiteralPath $marker -ErrorAction SilentlyContinue)
    Check 'the pyvenv.cfg somebody put above the kit''s Python is gone, and no Python read it' ($ran.Count -eq 0 -and -not (Test-Path -LiteralPath (Join-Path $custom 'pyvenv.cfg'))) ($ran -join '; ')
    # Locked now, it takes a fast update like any other install
    $r = Invoke-Exe (Join-Path $fast "app\$exeName") (@('--install', '--kit', $fast, '--fast-update') + $common)
    Check 'then a fast update goes through there, with the Python environment kept' ($r.Code -eq 0 -and "$(Get-Content -LiteralPath (Join-Path $custom 'kit-version.txt'))" -like 'kit-v0.99.3*' -and
        "$(Get-Content -LiteralPath (Join-Path $custom 'venv\.kafka-ok') -Raw)" -match 'v0\.99\.0') "exit $($r.Code) $($r.Said)"
    # A lock an earlier run did not finish (common.ps1 leaves the same note): the folder looks safe and is not
    Set-ItemProperty -LiteralPath $SettingsKey -Name "Locking $custom" -Value 1
    $r = Invoke-Exe (Join-Path $fast "app\$exeName") (@('--install', '--kit', $fast, '--fast-update') + $common)
    Check 'a lock that was not finished is not taken for one' ($r.Code -eq 5) "exit $($r.Code) $($r.Said)"
    $r = Invoke-Exe $exe0 (@('--install', '--kit', $kit) + $common)
    Check 'and the next full install finishes it' ($r.Code -eq 0 -and $null -eq (Get-RegValue $SettingsKey "Locking $custom")) "exit $($r.Code) $($r.Said)"
    Check 'the app there does not start itself as administrator (its folder above can be renamed)' ((Invoke-Exe (Join-Path $custom $exeName) @('--install-step', 'can-update')).Said -match 'result=False')
    # The uninstall by the exe that is installed there (on a runner that is another disk than Windows'), first with the files kept
    $r = Invoke-Exe (Join-Path $custom $exeName) @('--uninstall', '--keep-files', '--yes')
    Check 'an uninstall that keeps the files still takes the app away, the one that runs it too' ($r.Code -eq 0 -and @(Get-ChildItem -LiteralPath $custom -File -Force | Where-Object { $_.Extension -eq '.exe' }).Count -eq 0 -and
        (Test-Path -LiteralPath (Join-Path $custom 'models\Another-Engine--voice\weights.bin')) -and @(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0) "exit $($r.Code) $($r.Said)"
    Confirm-Key $SettingsKey
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $custom
    $r = Invoke-Exe (Join-Path $fast "app\$exeName") (@('--install', '--kit', $fast, '--fast-update') + $common)
    Check 'an install over what it kept goes through' ($r.Code -eq 0) "exit $($r.Code) $($r.Said)"
    # (the player has taken out what is theirs: with it there, the folder would stay)
    foreach ($theirs in $SetAsideName, 'server\engines', 'server\lexicon.txt', 'models\Another-Engine--voice') { Remove-Item -LiteralPath (Join-Path $custom $theirs) -Recurse -Force }
    $r = Invoke-Exe (Join-Path $custom $exeName) @('--uninstall', '--yes')
    $around = @(Get-ChildItem -LiteralPath $games -Force)
    Check 'the uninstall takes the folder away at once' ($r.Code -eq 0 -and -not (Test-Path -LiteralPath $custom) -and (Test-Path -LiteralPath $games)) "exit $($r.Code) $($r.Said)"
    Check 'beside it only the exe that ran it, which goes at the next start' (@($around | Where-Object { $_.Name -notmatch '^Koaxia TTS removed-\d+-\d+\.exe$' }).Count -eq 0) (@($around | ForEach-Object { $_.Name }) -join ', ')

    # ---- 9. Alpha's full-only security update replaces both old Torch packages ------------------------------------
    # A new loopback release fixture using only synthetic wheels, not the old vulnerable package or a GPU.
    Write-Host '==== 9. Alpha full-only Torch pin migration'
    $mock.Refresh()
    if (-not $mock.HasExited) { $mock.Kill() }
    if (-not $mock.WaitForExit(10000)) { throw "the earlier release fixture did not exit" }
    $mock = $null
    $releases = Join-Path $root 'alpha-releases'
    New-Item -ItemType Directory -Path $releases | Out-Null
    $oldKit = Join-Path $root 'alpha-old\KafkaTTS_v0.13.8'
    New-FullKit $oldKit 'v0.13.8' @{ torch = '2.9.1+cu128'; torchaudio = '2.9.1+cu128'; 'qwen-tts-hf' = '0.1.1.post1'; 'accelerate' = '1.12.0' }
    $env:KAFKA_APP_TEST_VENV_PINS = 'torch=2.9.1+cu128;torchaudio=2.9.1+cu128;qwen-tts-hf=0.1.1.post1;accelerate=1.12.0'
    $env:KAFKA_APP_TEST_KIT_CONTENT = Get-KitContent $oldKit
    $r = Invoke-Exe (Join-Path $oldKit "app\$exeName") (@('--install', '--kit', $oldKit) + $common)
    Check 'old Alpha fixture installed both old stand-in Torch packages and Qwen' ($r.Code -eq 0 -and (Get-Installed $home1 'torch') -eq '2.9.1+cu128' -and (Get-Installed $home1 'torchaudio') -eq '2.9.1+cu128' -and (Get-Installed $home1 'qwen-tts-hf') -eq '0.1.1.post1' -and (Get-Installed $home1 'accelerate') -eq '1.12.0') $r.Said
    if ($r.Code -ne 0) { throw 'Could not install the old Alpha stand-in kit.' }
    # Candidate installer uses the actual 2.10 release pins, not a test override.
    Remove-Item Env:KAFKA_APP_TEST_VENV_PINS -ErrorAction SilentlyContinue
    $oldMarker = Join-Path $home1 'venv\alpha-old-sentinel.txt'
    Write-Stub $oldMarker 'old environment'
    # Historical distribution metadata, not vulnerable third-party executable code.
    foreach ($name in $VenvRetired) {
        Write-Stub (Join-Path $home1 ('venv\Lib\site-packages\' + ($name -replace '-', '_') + '-1.0.dist-info\METADATA')) "Name: $name`nVersion: 1.0`n"
    }
    Check 'historical fixture has retired Pillow, tray, demo and serialization dependencies' (@($VenvRetired | Where-Object { -not (Get-Installed $home1 $_) }).Count -eq 0)
    Write-Stub (Join-Path $home1 'server\engines\alpha\engine.json') '{"id": "alpha"}'
    Write-Random (Join-Path $home1 'models\Alpha-Other--voice\weights.bin') 21
    Add-Content -LiteralPath (Join-Path $home1 'server\lexicon.txt') -Value 'Arthas AR-thus'
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'Transport' -Value 'http'
    $modelHash = (Get-FileHash -LiteralPath (Join-Path $home1 'models\Alpha-Other--voice\weights.bin')).Hash
    $engineHash = (Get-FileHash -LiteralPath (Join-Path $home1 'server\engines\alpha\engine.json')).Hash
    $oldAppHash = (Get-FileHash -LiteralPath (Join-Path $home1 $exeName)).Hash
    $oldBridgeHash = (Get-FileHash -LiteralPath (Join-Path $home1 'kafka_sapi.dll')).Hash
    New-Release 'v0.14.1' -FullOnly
    $releaseDir = Join-Path $releases 'kit-v0.14.1'
    $parts = @(Get-ChildItem -LiteralPath $releaseDir -Filter '*.zip.0*' | Sort-Object Name | ForEach-Object { $_.Name })
    Check 'Alpha security candidate advertises multiple full parts and no small archive' ($parts.Count -ge 2 -and -not (Test-Path (Join-Path $releaseDir 'KafkaTTS_update.zip')) -and -not (Test-Path (Join-Path $releaseDir 'KafkaTTS_update.zip.sha256')))
    if ($parts.Count -lt 2) { throw 'Full Alpha fixture did not contain multiple parts.' }
    $mock = Start-Process -FilePath $Python -ArgumentList "`"$(Join-Path $repo 'tools\tests\mock_release.py')`"", "`"$releases`"", "$Port", "`"$requests`"" -PassThru -WindowStyle Hidden
    $null = $mock.Handle  # keep the captured process identity, not a later process using the PID
    if (-not (Wait-Until { try { $mock.Refresh(); if ($mock.HasExited) { return $false }; [void](Invoke-RestMethod "http://127.0.0.1:$Port/repos/T-J-X/Koaxia-TTS/releases" -TimeoutSec 2); $true } catch { $false } } 30)) { throw "the release fixture did not start" }
    Reset-Requests
    Set-Faults (@{ prerelease = @('kit-v0.14.1'); corrupt = @($parts[1]) } | ConvertTo-Json)
    $r = Update-FromApp
    Check 'corrupt full part stops the Alpha security update before installation' ($r.Code -eq 1 -and $r.Said -match 'came down damaged twice') $r.Said
    Check 'failed download leaves the old installed Alpha and both packages unchanged' ((Get-Version) -like 'kit-v0.13.8*' -and (Get-Installed $home1 'torch') -eq '2.9.1+cu128' -and (Get-Installed $home1 'torchaudio') -eq '2.9.1+cu128' -and (Test-Path -LiteralPath $oldMarker) -and (Get-FileHash -LiteralPath (Join-Path $home1 $exeName)).Hash -eq $oldAppHash -and (Get-FileHash -LiteralPath (Join-Path $home1 'kafka_sapi.dll')).Hash -eq $oldBridgeHash -and @(Get-ScheduledTask -TaskName 'KafkaTTS*').Count -eq 2) (Get-Version)
    Set-Faults (@{ prerelease = @('kit-v0.14.1') } | ConvertTo-Json)
    # The request log covers both attempts, including any verified parts reused on retry.
    $r = Update-FromApp
    $asked = Get-Requests
    Check 'the app retries the full-only Alpha update successfully' ($r.Code -eq 0 -and (Get-Version) -like 'kit-v0.14.1*') "$($r.Said) $(Get-Version)"
    $missing = @($parts | Where-Object { $part = $_; @($asked | Where-Object { $_ -match [regex]::Escape($part) }).Count -eq 0 })
    Check 'all full parts were requested and no small archive was requested' ($missing.Count -eq 0 -and @($asked | Where-Object { $_ -match 'KafkaTTS_update\.zip' }).Count -eq 0) ($asked -join '; ')
    Check 'the fresh venv contains both new packages and no old environment marker' ((Get-Installed $home1 'torch') -eq '2.10.0+cu128' -and (Get-Installed $home1 'torchaudio') -eq '2.10.0+cu128' -and -not (Test-Path -LiteralPath $oldMarker) -and "$(Get-Content -LiteralPath (Join-Path $home1 'venv\.kafka-ok') -Raw)" -match 'v0\.14\.1')
    Check 'Alpha migration installs the exact inference wheel and removes all retired distributions' ((Get-Installed $home1 'qwen-tts-hf') -eq '0.1.1.post1+koaxia.1' -and (Get-Installed $home1 'accelerate') -eq '1.12.0+koaxia.1' -and @($VenvRetired | Where-Object { Get-Installed $home1 $_ }).Count -eq 0)
    Check 'Alpha migration preserves custom model, engine, lexicon, preferences and tasks' ((Get-FileHash -LiteralPath (Join-Path $home1 'models\Alpha-Other--voice\weights.bin')).Hash -eq $modelHash -and (Get-FileHash -LiteralPath (Join-Path $home1 'server\engines\alpha\engine.json')).Hash -eq $engineHash -and (Get-Content -LiteralPath (Join-Path $home1 'server\lexicon.txt') -Raw) -match 'Arthas AR-thus' -and (Get-RegValue $SettingsKey 'Transport') -eq 'http' -and @(Get-ScheduledTask -TaskName 'KafkaTTS*').Count -eq 2)
    $progress = Get-Content -LiteralPath (Join-Path $updates 'ui\progress.json') -Raw | ConvertFrom-Json
    Check 'the app reports Alpha security update success' ($progress.done -eq $true -and -not $progress.error)
} catch {
    Write-Host "FAIL  stopped: $_" -ForegroundColor Red
    Write-Host $_.ScriptStackTrace
    $failed++
} finally {
    if ($mock) { try { $mock.Refresh(); if (-not $mock.HasExited) { $mock.Kill(); [void]$mock.WaitForExit(10000) } } catch { } }
    foreach ($n in 'SKIP_GPU', 'VOICE_WAIT', 'KIT_CONTENT', 'GITHUB', 'INSTALL_ARGS', 'VENV_PINS') { Remove-Item "Env:KAFKA_APP_TEST_$n" -ErrorAction SilentlyContinue }
    Remove-Leftovers
    Remove-Item -LiteralPath $token, "HKLM:\SOFTWARE\Classes\CLSID\$otherClsid" -Recurse -Force -ErrorAction SilentlyContinue
    if ($null -ne $savedName) { Set-ItemProperty $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all update checks passed'
exit 0
