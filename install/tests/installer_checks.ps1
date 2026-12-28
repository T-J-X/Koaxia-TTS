<#
.SYNOPSIS
  Runs install.ps1's checks (the ones made before anything changes) on Windows PowerShell 5.1,
  against fake kits: a complete one stops at the GPU check on a PC without an NVIDIA card (as CI
  runners are), and one with a missing or cut-short file stops at the kit check. Also exercises
  common.ps1's helpers and test-voice.ps1's check against the voicepack's old voice. Needs
  administrator rights (CI runners have them). Exits 1 on any failure.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\installer_checks.ps1
#>
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}

. (Join-Path $install 'common.ps1')
Disable-QuickEdit
Check 'Disable-QuickEdit runs' $true
$gpus = @(Get-NvidiaGpus)
Check 'Get-NvidiaGpus returns a list' ($gpus -is [array]) "($($gpus -join '; '))"
# nvidia-smi lines: a GPU (also when nvidia-smi warns and exits non-zero), never its error text.
$smiGood = 'NVIDIA GeForce RTX 3070 Ti Laptop GPU, 581.57, 8192', 'NVIDIA GeForce RTX 4090, 581.57, 24564 MiB, 1200 MiB'
$smiBad = "NVIDIA-SMI has failed because it couldn't communicate with the NVIDIA driver. Make sure that the latest NVIDIA driver is installed and running. This can also be happening if non-NVIDIA GPU is running as primary display, and NVIDIA GPU is in WDDM mode.",
    'WARNING: infoROM is corrupted at gpu 0000:01:00.0', 'No devices were found'
Check 'GPU lines from nvidia-smi are told apart from its errors' (@($smiGood | Where-Object { $_ -match $GpuLinePattern }).Count -eq 2 -and
    @($smiBad | Where-Object { $_ -match $GpuLinePattern }).Count -eq 0)
$fb = Find-FallbackToken -BackupToken ''
Check 'Find-FallbackToken runs' $true "($fb)"

# Python code given to python -c reaches Python intact. PowerShell 5.1 does not escape a double quote
# inside a native argument: Kafka Doctor's old PyTorch check came out as "... else -)" and failed
# with SyntaxError on a real PC. (No torch or voice packages here: an ImportError is expected.)
$saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
$old = (& python -c 'print("a b")' 2>&1 | ForEach-Object { "$_" }) -join ' '
Write-Host "note: a double-quoted string through python -c here gives: $old"
foreach ($name in 'PythonProbe', 'TorchProbe', 'PackagesProbe') {
    $code = (Get-Variable -Name $name).Value
    $out = (& python -c $code 2>&1 | ForEach-Object { "$_" }) -join ' '
    Check "$name reaches Python intact" (-not $code.Contains('"') -and $out -notmatch 'SyntaxError') $out
}
$ErrorActionPreference = $saved
$quoted = @(Get-ChildItem -Path $install -Filter *.ps1 -Recurse | Where-Object { $_.FullName -notlike '*\tests\*' } |
    Select-String -Pattern "-c\s+'[^']*`"" | ForEach-Object { "$($_.Filename):$($_.LineNumber)" })
Check 'no python -c code with a double quote in the scripts' ($quoted.Count -eq 0) ($quoted -join ', ')
# PowerShell names ignore case: Doctor's '$clsid = <registry value>' overwrote common.ps1's $Clsid, so
# it compared the value with itself and always said the voice was ours.
$settings = 'Clsid', 'TaskName', 'TrayTaskName', 'VoicesTokens', 'SettingsKey', 'BackupRoot', 'PythonProbe', 'TorchProbe', 'PackagesProbe', 'VenvPins', 'VenvRetired', 'GpuLinePattern',
    'AppOtherModes', 'AppServerModes', 'VoiceTestTaskName', 'TrustedSids', 'ChangeRights'
$clashes = @(Get-ChildItem -Path $install -Filter *.ps1 | Where-Object { $_.Name -ne 'common.ps1' } | ForEach-Object {
    $file = $_
    foreach ($name in $settings) {
        Select-String -LiteralPath $file.FullName -Pattern ('^\s*\$' + $name + '\s*=') | ForEach-Object { "$($file.Name):$($_.LineNumber)" }
    } })
Check "no script overwrites one of common.ps1's settings" ($clashes.Count -eq 0) ($clashes -join ', ')

# Stop-KafkaServer when the server ends on its own between being listed and being stopped (seen on
# a real PC: Invoke-CimMethod said "Not found" and stopped the installer). A fake server process, and a
# Terminate that always fails as it did there.
$fake = Start-Process -FilePath python -ArgumentList '-c', '"import time; time.sleep(4)"', 'kafka_server.py' -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 1
function Invoke-CimMethod { throw 'Invoke-CimMethod : Not found' }
Set-StrictMode -Version 2   # as install.ps1 runs
try { Stop-KafkaServer; $ok = $true; $why = '' } catch { $ok = $false; $why = "$_" }
Remove-Item function:Invoke-CimMethod
Check 'Stop-KafkaServer: a server already gone is not an error' $ok $why
Check 'Stop-KafkaServer: waits until the server has exited' ($fake.HasExited)
try { Stop-KafkaServer; $ok = $true; $why = '' } catch { $ok = $false; $why = "$_" }
Check 'Stop-KafkaServer: no server running (strict mode)' $ok $why
Set-StrictMode -Off

# The voice checks the installer ends with (and Doctor and the tray show), on a voice that is not there.
Set-StrictMode -Version 2
try {
    $checks = @(Get-VoiceChecks -TokenKey 'KafkaTTS_NotInstalled' -WineKey 'HKCU:\Software\KafkaTTS_NoSuchKey')
    $why = ''
} catch { $checks = @(); $why = "$_" }
try { Stop-KafkaTray; $trayOk = $true; $why = '' } catch { $trayOk = $false; $why = "$_" }
Check 'Stop-KafkaTray with no tray running (strict mode)' $trayOk $why
Set-StrictMode -Off
$problems = @($checks | Where-Object { $_.Level -eq 'problem' })
Check 'Get-VoiceChecks runs in strict mode and finds a missing voice' ($problems.Count -ge 2 -and @($problems | Where-Object { $_.Fix -match 'Install Kafka' }).Count -ge 1) "$why $(($checks | ForEach-Object { "$($_.Level) $($_.Name)" }) -join '; ')"
$shown = @(Show-VoiceChecks $checks)
Check 'Show-VoiceChecks returns the problems' ($shown.Count -eq $problems.Count)
# Versions: kit-v0.12.0 is Alpha 0.12.0, the first kits kit-v1 .. kit-v11 count as 0.1.0 .. 0.11.0.
Set-StrictMode -Version 2
Check 'Get-KitVersion: a first kit tag is 0.N.0' ((Get-KitVersion 'kit-v11') -eq [version]'0.11.0')
Check 'Get-KitVersion: a 0.x.y tag' ((Get-KitVersion 'kit-v0.12.3') -eq [version]'0.12.3')
Check 'Get-KitVersion: a kit-version.txt line' ((Get-KitVersion 'kit-v0.12.0 (1a2b3c4)') -eq [version]'0.12.0' -and (Get-KitVersion 'v9') -eq [version]'0.9.0')
Check 'Get-KitVersion: no version' ((Get-KitVersion 'from the repository') -eq [version]'0.0.0' -and (Get-KitVersion '') -eq [version]'0.0.0')
Check 'Get-KitVersion: 0.12.0 is newer than the eleventh kit' ((Get-KitVersion 'kit-v0.12.0') -gt (Get-KitVersion 'kit-v11'))
Check 'Format-KitVersion reads Alpha 0.x.y' ((Format-KitVersion 'kit-v11') -eq 'Alpha 0.11.0' -and (Format-KitVersion 'v0.12.1 (abc)') -eq 'Alpha 0.12.1' -and (Format-KitVersion 'kit-v1.0.0') -eq '1.0.0' -and (Format-KitVersion 'dev') -eq '')
# GitHub's releases list, through Windows PowerShell 5.1's ConvertFrom-Json (which hands back a JSON array as
# one object: Voice Studio's first update check skipped every release because of it).
$releasesJson = @'
[
  {"tag_name": "kit-v0.13.0", "draft": true,  "prerelease": true,  "assets": [{"name": "kit.json"}]},
  {"tag_name": "kit-v0.12.1", "draft": false, "prerelease": true,  "assets": [{"name": "KafkaTTS_v0.12.1.zip.001"}]},
  {"tag_name": "kit-v0.12.0", "draft": false, "prerelease": true,  "assets": [{"name": "KafkaTTS_update.zip"}, {"name": "kit.json"}]},
  {"tag_name": "kit-v11",     "draft": false, "prerelease": true,  "assets": [{"name": "kit.json"}]},
  {"tag_name": "kit-v8",      "draft": false, "prerelease": false, "assets": [{"name": "kit.json"}]},
  {"tag_name": "voices-1",    "draft": false, "prerelease": false, "assets": [{"name": "kit.json"}]}
]
'@
try {
    $alpha = Select-KitUpdate $releasesJson 'kit-v9' 'alpha'
    $stable = Select-KitUpdate $releasesJson 'kit-v7' 'stable'
    $none = Select-KitUpdate $releasesJson 'kit-v0.12.0' 'alpha'
    $stableNone = Select-KitUpdate $releasesJson 'kit-v8' 'stable'
    $fresh = Select-KitUpdate $releasesJson '' 'alpha'
    $single = Select-KitUpdate '{"tag_name": "kit-v0.12.0", "draft": false, "assets": [{"name": "kit.json"}]}' 'kit-v11' 'alpha'
    $why = ''
} catch { $alpha = $stable = $none = $stableNone = $fresh = $single = $null; $why = "$_" }
Check 'Select-KitUpdate: alpha takes the newest ready kit (not a draft, not one still uploading)' ($alpha -and $alpha.tag_name -eq 'kit-v0.12.0') "got '$(if ($alpha) { $alpha.tag_name })' $why"
Check 'Select-KitUpdate: stable skips pre-releases' ($stable -and $stable.tag_name -eq 'kit-v8') "got '$(if ($stable) { $stable.tag_name })' $why"
Check 'Select-KitUpdate: nothing newer, nothing to offer' ($null -eq $none -and $null -eq $stableNone) $why
Check 'Select-KitUpdate: with no version installed, the newest ready kit' ($fresh -and $fresh.tag_name -eq 'kit-v0.12.0') $why
Check 'Select-KitUpdate: a single release (not a list)' ($single -and $single.tag_name -eq 'kit-v0.12.0') $why
# What is installed: the install folder's own kit-version.txt first (written while installing), then the
# one-line installer's note (written only after the installer window closes: it said V9 after an update).
$verDir = Join-Path ([IO.Path]::GetTempPath()) "kafka_ver_$PID"
$savedAppData = $env:LOCALAPPDATA
try {
    New-Item -ItemType Directory -Force -Path (Join-Path $verDir 'KafkaKit'), (Join-Path $verDir 'app') | Out-Null
    Set-Content -LiteralPath (Join-Path $verDir 'KafkaKit\installed.txt') -Value 'kit-v9'
    $env:LOCALAPPDATA = $verDir
    $noteOnly = Get-InstalledKitTag @((Join-Path $verDir 'app'))
    Set-Content -LiteralPath (Join-Path $verDir 'app\kit-version.txt') -Value 'kit-v11 (1a2b3c4)'
    $both = Get-InstalledKitTag @('', (Join-Path $verDir 'app'))
    $why = ''
} catch { $noteOnly = $both = ''; $why = "$_" } finally { $env:LOCALAPPDATA = $savedAppData }
Check "Get-InstalledKitTag: the install folder's kit-version.txt comes first" ($both -eq 'kit-v11 (1a2b3c4)') "got '$both' $why"
Check "Get-InstalledKitTag: else the one-line installer's note" ($noteOnly -eq 'kit-v9') "got '$noteOnly' $why"
Remove-Item -Recurse -Force $verDir -ErrorAction SilentlyContinue
# An open Voice Studio is closed before an update replaces its files (a stand-in: a powershell.exe whose
# command line names helper-ui.ps1, with no window, so it takes the Terminate path).
try { $wasOpen = Stop-VoiceStudio; $why = '' } catch { $wasOpen = $null; $why = "$_" }
Check 'Stop-VoiceStudio with none open (strict mode)' ($wasOpen -eq $false) $why
Set-StrictMode -Off
$studio = Start-Process -FilePath powershell.exe -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile', '-Command', 'Start-Sleep -Seconds 60 # helper-ui.ps1'
Start-Sleep -Seconds 2
Set-StrictMode -Version 2
try { $wasOpen = Stop-VoiceStudio; $why = '' } catch { $wasOpen = $null; $why = "$_" }
Set-StrictMode -Off
Check 'Stop-VoiceStudio closes an open Voice Studio and says it was open' ($wasOpen -eq $true -and $studio.HasExited) "$why (exited: $($studio.HasExited))"
try { if (-not $studio.HasExited) { $studio.Kill() } } catch { }

$saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
$out = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $install 'test-voice.ps1') -Voice 'Kafka Not Installed' -NoPlay 2>&1 | ForEach-Object { "$_" }) -join ' '
$code = $LASTEXITCODE
$ErrorActionPreference = $saved
Check 'test-voice.ps1: a voice Windows does not list fails with the fix (exit 1)' ($code -eq 1 -and $out -match 'Install Kafka') "exit $code : $out"

# A fake full kit: install\, a few files, kit-version.txt and kit-manifest.txt.
function New-FakeKit {
    $kit = Join-Path ([IO.Path]::GetTempPath()) ("kafka_kit_" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
    New-Item -ItemType Directory -Path $kit | Out-Null
    Copy-Item -Path $install -Destination (Join-Path $kit 'install') -Recurse
    Remove-Item -Recurse -Force (Join-Path $kit 'install\tests')
    New-Item -ItemType Directory -Path (Join-Path $kit 'models\m'), (Join-Path $kit 'wheels') | Out-Null
    [IO.File]::WriteAllBytes((Join-Path $kit 'models\m\model.safetensors'), (New-Object byte[] 4096))
    Set-Content -Path (Join-Path $kit 'wheels\requirements-lock.txt') -Value 'torch==2.10.0+cu128'
    Set-Content -Path (Join-Path $kit 'kit-version.txt') -Value 'ci-test'
    $lines = Get-ChildItem -LiteralPath $kit -Recurse -File | ForEach-Object {
        "$($_.Length) $($_.FullName.Substring($kit.Length + 1).Replace('\', '/'))" }
    [IO.File]::WriteAllLines((Join-Path $kit 'kit-manifest.txt'), [string[]]$lines)
    return $kit
}
# CI runners keep little room on C: and more on D: (the disk check wants 13 GB).
$target = if (Test-Path 'D:\') { 'D:\kafka_ci_target' } else { Join-Path ([IO.Path]::GetTempPath()) 'kafka_ci_target' }
function Invoke-Installer([string]$Kit) {
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    $out = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Kit 'install\install.ps1') `
        -InstallDir $target -NoTask 2>&1 | ForEach-Object { "$_" }
    $ErrorActionPreference = $saved
    return ($out -join "`n")
}

$kit = New-FakeKit
Check 'Test-KitManifest: complete kit' (@(Test-KitManifest -Kit $kit).Count -eq 0)
$out = Invoke-Installer $kit
Write-Host ($out -split "`n" | Select-Object -Last 12 | Out-String)
Check 'installer prints the kit version' ($out -match 'version ci-test')
Check 'installer finds the kit complete' ($out -match 'kit complete')
Check 'installer checks the disk' ($out -match 'GB free on')
if ($out -match 'Kafka needs about') {
    Write-Host 'note: the runner has too little disk for the install, so the GPU check was not reached'
} elseif ($gpus.Count -eq 0) {
    Check 'installer stops before changing anything on a PC without an NVIDIA card' ($out -match 'No NVIDIA graphics card found')
}
Check 'nothing was installed' (-not (Test-Path (Join-Path $target 'kafka_sapi.dll')))

# A window left open after a stopped install (Install.cmd uses -NoExit) must not block the next run with
# "already running in another window": the first installer stays alive here, the second one runs.
$aOut = Join-Path ([IO.Path]::GetTempPath()) 'kafka_install_a.txt'; $aErr = "$aOut.err"
$first = Start-Process -FilePath powershell.exe -PassThru -WindowStyle Hidden -RedirectStandardOutput $aOut -RedirectStandardError $aErr -ArgumentList @(
    '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command',
    "try { & '$(Join-Path $kit 'install\install.ps1')' -InstallDir '$target' -NoTask } catch { Write-Host `"stopped: `$_`" }; Start-Sleep -Seconds 40")
$until = (Get-Date).AddSeconds(90)
while ((Get-Date) -lt $until -and -not (((Get-Content $aOut, $aErr -Raw -ErrorAction SilentlyContinue) -join '') -match 'stopped:')) { Start-Sleep -Seconds 1 }
$firstStopped = ((Get-Content $aOut, $aErr -Raw -ErrorAction SilentlyContinue) -join '') -match 'stopped:'
$out = Invoke-Installer $kit
Check 'a stopped installer whose window is still open does not block the next run' ($firstStopped -and -not $first.HasExited -and $out -notmatch 'already running') ($out -split "`n" | Select-Object -Last 3 | Out-String)
try { $first.Kill() } catch { }

[IO.File]::WriteAllBytes((Join-Path $kit 'models\m\model.safetensors'), (New-Object byte[] 100))
Check 'Test-KitManifest: cut-short file' (@(Test-KitManifest -Kit $kit).Count -eq 1)
Remove-Item (Join-Path $kit 'wheels\requirements-lock.txt')
$bad = @(Test-KitManifest -Kit $kit)
Check 'Test-KitManifest: missing file' ($bad.Count -eq 2 -and ($bad -match 'requirements-lock.txt is missing'))
$out = Invoke-Installer $kit
Check 'installer stops on a kit that is not fully unzipped' ($out -match 'not fully unzipped') ($out -split "`n" | Select-Object -Last 3 | Out-String)

# Kit unzipped into the install folder.
$kit2 = New-FakeKit
$saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
$out = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $kit2 'install\install.ps1') -InstallDir $kit2 -NoTask 2>&1 | ForEach-Object { "$_" }) -join "`n"
$ErrorActionPreference = $saved
Check 'installer refuses a kit unzipped into the install folder' ($out -match 'Unzip it somewhere else')

# Install.cmd on a half-extracted full kit (no python\): it says to extract again and does not elevate.
$out = (cmd.exe /d /c "echo.| `"$(Join-Path $kit2 'install\Install.cmd')`"" 2>&1) -join "`n"
Check 'Install.cmd catches a half-extracted kit' ($out -match 'not unzipped') ($out | Out-String)

# Get-AdminDataFolder (C:\ProgramData\KafkaTTS: the installer's log, the Wine key's backup): a folder it makes has
# administrators-only permissions, and one with them stays. A junction or a folder with others (any program could have put
# one there first, one of this account's too) goes aside with what it points at or holds, and a new folder is made.
$adminBase = Join-Path ([IO.Path]::GetTempPath()) "kafka_admin_data_$PID"
New-Item -ItemType Directory -Force -Path $adminBase | Out-Null
$madeDir = Join-Path $adminBase 'made'
Check 'Get-AdminDataFolder: makes a missing folder administrators-only' ((Get-AdminDataFolder $madeDir) -and (Test-AdminOnlyAcl $madeDir))
$plainDir = Join-Path $adminBase 'plain'
New-Item -ItemType Directory -Force -Path $plainDir | Out-Null
[IO.File]::WriteAllText((Join-Path $plainDir 'mine.txt'), 'x')
$plainWasOpen = -not (Test-AdminOnlyAcl $plainDir)
Check "Get-AdminDataFolder: a folder of this account's that others could change goes aside whole, and a new one is made" ($plainWasOpen -and (Get-AdminDataFolder $plainDir) -and (Test-AdminOnlyAcl $plainDir) -and
    -not (Test-Path -LiteralPath (Join-Path $plainDir 'mine.txt')) -and @(Get-ChildItem -LiteralPath $adminBase -Filter 'plain.untrusted-*' -Force).Count -eq 1)
[IO.File]::WriteAllText((Join-Path $plainDir 'kept.txt'), 'x')
Check 'Get-AdminDataFolder: one with the right permissions stays as it is' ((Get-AdminDataFolder $plainDir) -and (Test-Path -LiteralPath (Join-Path $plainDir 'kept.txt')) -and
    @(Get-ChildItem -LiteralPath $adminBase -Filter 'plain.untrusted-*' -Force).Count -eq 1)
$linkDir = Join-Path $adminBase 'link'
$linkTarget = Join-Path $adminBase 'target'
New-Item -ItemType Directory -Force -Path $linkTarget | Out-Null
& cmd.exe /d /c mklink /J "$linkDir" "$linkTarget" | Out-Null
[IO.File]::WriteAllText((Join-Path $linkTarget 'kept.txt'), 'x')
$wasLink = Test-LinkPath $linkDir
Check 'Get-AdminDataFolder: a junction goes aside, its target left as it is, and a new folder is made' ($wasLink -and (Get-AdminDataFolder $linkDir) -and -not (Test-LinkPath $linkDir) -and
    (Test-AdminOnlyAcl $linkDir) -and -not (Test-AdminOnlyAcl $linkTarget) -and (Test-Path -LiteralPath (Join-Path $linkTarget 'kept.txt')))
$theirsDir = Join-Path $adminBase 'theirs'
New-Item -ItemType Directory -Force -Path $theirsDir | Out-Null
[IO.File]::WriteAllText((Join-Path $theirsDir 'install-live.log'), 'theirs')
Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\icacls.exe') $theirsDir /setowner '*S-1-5-32-545' /T /Q } | Out-Null
Check "Get-AdminDataFolder: another account's folder goes aside whole, and a new one is made" ((Get-AdminDataFolder $theirsDir) -and (Test-AdminOnlyAcl $theirsDir) -and
    -not (Test-Path -LiteralPath (Join-Path $theirsDir 'install-live.log')) -and @(Get-ChildItem -LiteralPath $adminBase -Filter 'theirs.untrusted-*' -Force).Count -eq 1)
foreach ($link in @(Get-ChildItem -LiteralPath $adminBase -Force | Where-Object { Test-LinkPath $_.FullName })) { [IO.Directory]::Delete($link.FullName, $false) }
Remove-Item -Recurse -Force $adminBase -ErrorAction SilentlyContinue

Remove-Item -Recurse -Force $kit, $kit2 -ErrorAction SilentlyContinue

# What the installer runs as administrator, and what it keeps (not where Koaxia TTS is installed: they take away the
# certificate that voice is signed with, and change its settings), then the installer whole (into the real Program Files, so
# on CI only): each in a PowerShell of its own
$moreChecks = @(if ($env:CI -eq 'true' -or -not (Get-RegValue $SettingsKey 'InstallDir')) { 'elevated_checks.ps1', 'keep_files_checks.ps1' }) + @(if ($env:CI -eq 'true') { 'whole_install_checks.ps1' })
if (-not $moreChecks.Count) { Write-Host 'note: Koaxia TTS is installed here, so elevated_checks.ps1 and keep_files_checks.ps1 were not run' }
foreach ($more in $moreChecks) {
    Write-Host "==== $more"
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot $more)
    Check "$more passes" ($LASTEXITCODE -eq 0) "(exit code $($LASTEXITCODE): its own FAIL lines are above)"
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all installer checks passed'
exit 0
