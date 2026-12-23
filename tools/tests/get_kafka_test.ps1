<#
.SYNOPSIS
  Runs get-kafka.ps1 (the one-line installer) on Windows PowerShell 5.1 against a local stand-in for
  GitHub's releases (mock_release.py), with a small fake kit whose installer only leaves a mark:
  a fresh install with one part half-downloaded before and one dropping half way (both resumed); a
  second run that finds it installed; a newer kit with a part that always comes damaged (it stops,
  naming it); then the same kit undamaged (it updates); and a pinned older version.
  Used by CI (.github/workflows/kit-tools.yml).

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File tools\tests\get_kafka_test.ps1 -Python python
#>
param([string]$Python = 'python', [int]$Port = 41911)
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$work = Join-Path ([IO.Path]::GetTempPath()) "kafka_get_$PID"
$releases = Join-Path $work 'releases'
$root = Join-Path $work 'kit root'          # a space in the path, as user names have
$log = Join-Path $work 'server.log'
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name`n$Detail" -ForegroundColor Red; $script:failed++ }
}

# A fake kit: KafkaTTS_<v>\ with an installer that writes where it ran and what the settings key is,
# a 700 KB file, and kit-manifest.txt; zipped and cut into 300 KB parts with tools/kit.py split.
function New-Kit([string]$Version) {
    $src = Join-Path $work "src_$Version"
    $top = Join-Path $src "KafkaTTS_$Version"
    New-Item -ItemType Directory -Force -Path (Join-Path $top 'install') | Out-Null
    Set-Content -LiteralPath (Join-Path $top 'install\install.ps1') -Value @'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
Set-Content -LiteralPath (Join-Path $root 'fake-installed.txt') -Value (Split-Path (Split-Path $PSScriptRoot) -Leaf)
New-Item -Path 'HKCU:\Software\KafkaKitTest' -Force | Out-Null
'@
    $bytes = New-Object byte[] 700000
    (New-Object Random ($Version.Length)).NextBytes($bytes)
    [IO.File]::WriteAllBytes((Join-Path $top 'data.bin'), $bytes)
    $lines = Get-ChildItem -LiteralPath $top -Recurse -File | ForEach-Object { "$($_.Length) $($_.FullName.Substring($top.Length + 1).Replace('\', '/'))" }
    [IO.File]::WriteAllLines((Join-Path $top 'kit-manifest.txt'), [string[]]$lines)
    $zip = Join-Path $work "KafkaTTS_$Version.zip"
    & $Python -c "import shutil, sys; shutil.make_archive(sys.argv[1][:-4], 'zip', sys.argv[2], sys.argv[3])" $zip $src "KafkaTTS_$Version"
    & $Python (Join-Path $repo 'tools\kit.py') split $zip --out (Join-Path $releases "kit-$Version") --part-bytes 300000 --version $Version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'kit.py split failed' }
    Remove-Item -LiteralPath (Join-Path $releases "kit-$Version\release-notes.md")
}

# Every run starts from the same settings: nothing one run pins carries into the next.
function Set-GetEnv([hashtable]$Env = @{}) {
    $env:KAFKA_KIT_TEST = '1'   # get-kafka.ps1 honours the stand-in API and settings key only in a test run
    $env:KAFKA_KIT_API = "http://127.0.0.1:$Port"
    $env:KAFKA_KIT_DIR = $root
    $env:KAFKA_KIT_NONINTERACTIVE = '1'
    $env:KAFKA_KIT_SETTINGS_KEY = 'HKCU:\Software\KafkaKitTest'
    $env:KAFKA_KIT_VERSION = $null
    foreach ($k in $Env.Keys) { Set-Item -Path "env:$k" -Value $Env[$k] }
}
function Invoke-Get([hashtable]$Env = @{}) {
    Set-GetEnv $Env
    $out = Join-Path $work 'run.out'
    $p = Start-Process -FilePath powershell.exe -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err" `
        -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $repo 'get-kafka.ps1')`""
    $text = (Get-Content $out, "$out.err" -ErrorAction SilentlyContinue) -join "`n"
    return @($p.ExitCode, $text)
}
# As users run it: irm hands iex the text as it came, with any byte-order mark still at the front.
function Invoke-GetIex([hashtable]$Env = @{}) {
    Set-GetEnv $Env
    $getPath = (Join-Path $repo 'get-kafka.ps1').Replace("'", "''")
    $command = "Invoke-Expression ([Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes('$getPath')))"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    $out = Join-Path $work 'run-iex.out'
    $p = Start-Process -FilePath powershell.exe -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err" `
        -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded
    $text = (Get-Content $out, "$out.err" -ErrorAction SilentlyContinue) -join "`n"
    return @($p.ExitCode, $text)
}
function Get-Requests { return @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue) }

New-Item -ItemType Directory -Force -Path $releases, $root | Out-Null
Remove-Item -Path 'HKCU:\Software\KafkaKitTest' -Recurse -Force -ErrorAction SilentlyContinue
New-Kit 'vT1'
$server = Start-Process -FilePath $Python -ArgumentList @("`"$PSScriptRoot\mock_release.py`"", "`"$releases`"", $Port, "`"$log`"") -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 2
try {
    # 1. Fresh: part 2 half there from an earlier run, part 1 drops half way.
    $dl = Join-Path $root 'download-kit-vT1'
    New-Item -ItemType Directory -Force -Path $dl | Out-Null
    $two = [IO.File]::ReadAllBytes((Join-Path $releases 'kit-vT1\KafkaTTS_vT1.zip.002'))
    [IO.File]::WriteAllBytes((Join-Path $dl 'KafkaTTS_vT1.zip.002.partial'), $two[0..999])
    Set-Content -LiteralPath (Join-Path $releases 'faults.json') -Value '{"drop": ["KafkaTTS_vT1.zip.001"]}'
    $code, $out = Invoke-Get
    $requests = Get-Requests
    Check 'fresh install: downloaded, checked, unpacked, installed (exit 0)' ($code -eq 0 -and (Get-Content (Join-Path $root 'fake-installed.txt') -ErrorAction SilentlyContinue) -eq 'KafkaTTS_vT1') "exit $code`n$out"
    Check 'a part half there from before is resumed, not started again' (@($requests -match 'zip\.002 range=bytes=1000-').Count -eq 1 -and @($requests -match 'zip\.002 range=None').Count -eq 0) ($requests -join "`n")
    Check 'a download that drops half way carries on from where it stopped' (@($requests -match 'zip\.001 range=bytes=\d+-').Count -ge 1) ($requests -join "`n")
    Check 'the parts and the zip are deleted once unpacked' (-not (Test-Path $dl) -and (Test-Path (Join-Path $root 'kit\KafkaTTS_vT1\data.bin'))) ((Get-ChildItem -Recurse $root | ForEach-Object FullName) -join "`n")
    Check 'it remembers the installed kit' ((Get-Content (Join-Path $root 'installed.txt')) -eq 'kit-vT1')

    # 2. Again: nothing to do.
    Clear-Content -LiteralPath $log
    $code, $out = Invoke-Get
    Check 'run again: already installed, nothing downloaded' ($code -eq 0 -and $out -match 'already installed' -and @(Get-Requests | Where-Object { $_ -match '/dl/.*zip' }).Count -eq 0) "exit $code`n$out"

    # 3. A newer kit with a part that always comes damaged: it stops and names it.
    New-Kit 'vT2'
    Set-Content -LiteralPath (Join-Path $releases 'faults.json') -Value '{"corrupt": ["KafkaTTS_vT2.zip.003"]}'
    $code, $out = Invoke-Get
    Check 'a part that comes damaged twice: stops, names it, says what to do (exit 1)' ($code -eq 1 -and $out -match 'KafkaTTS_vT2\.zip\.003 came down damaged twice' -and $out -match 'Do this') "exit $code`n$out"
    Check 'the old kit stays installed meanwhile' ((Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_vT1')

    # 4. Undamaged now: the same line updates, keeping the parts it had.
    Set-Content -LiteralPath (Join-Path $releases 'faults.json') -Value '{}'
    Clear-Content -LiteralPath $log
    # Things of the player's in KAFKA_KIT_DIR, by names like the downloads' own
    New-Item -ItemType Directory -Force -Path (Join-Path $root 'download-mine') | Out-Null
    foreach ($f in 'download-mine\keep.txt', 'unpacked-mine.txt') { Set-Content -LiteralPath (Join-Path $root $f) -Value 'mine' }
    $code, $out = Invoke-Get
    Check 'the same line updates to the newer kit' ($code -eq 0 -and $out -match 'updates it to kit-vT2' -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_vT2') "exit $code`n$out"
    Check 'parts already downloaded are not downloaded again' (@(Get-Requests | Where-Object { $_ -match 'zip\.00[12] ' }).Count -eq 0) ((Get-Requests) -join "`n")
    Check 'one kit folder, the newest' (@(Get-ChildItem (Join-Path $root 'kit') -Directory).Name -join ',' -eq 'KafkaTTS_vT2')
    Check "the player's own things there stay" ((Test-Path (Join-Path $root 'download-mine\keep.txt')) -and (Test-Path (Join-Path $root 'unpacked-mine.txt')))
    Set-Content -LiteralPath (Join-Path $root 'kit\mine.txt') -Value 'mine'
    $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'vT1' }
    Check 'a kit folder with something else in it: left, and said (exit 1)' ($code -eq 1 -and $out -match 'mine\.txt' -and (Test-Path (Join-Path $root 'kit\mine.txt')) -and (Test-Path (Join-Path $root 'kit\KafkaTTS_vT2'))) "exit $code`n$out"
    Remove-Item -LiteralPath (Join-Path $root 'kit\mine.txt')

    # 5. A pinned version.
    $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'vT1' }
    Check 'a pinned version is installed' ($code -eq 0 -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_vT1') "exit $code`n$out"
    $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'v999' }
    Check 'a version that does not exist: says so (exit 1)' ($code -eq 1 -and $out -match 'No Kafka kit') "exit $code`n$out"

    # 6. Versions: kit-v0.12.0 (Alpha 0.12.0) is newer than the eleventh kit kit-v11 (0.11.0), whichever was published
    #    last (here the stand-in dates kit-v11 and the test kits later).
    New-Kit 'v11'
    New-Kit 'v0.12.0'
    $code, $out = Invoke-Get
    Check 'the newest version wins, not the newest upload, and reads Alpha 0.12.0' ($code -eq 0 -and $out -match 'Alpha 0\.12\.0' -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v0.12.0') "exit $code`n$out"
    $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = '0.11.0' }
    Check 'a pinned 0.x.y finds its release (0.11.0 is kit-v0.11.0, not there: says so)' ($code -eq 1 -and $out -match 'No Kafka kit') "exit $code`n$out"

    # 7. Through irm | iex, as users paste it: no error before it starts (a byte-order mark made one).
    $code, $out = Invoke-GetIex
    Check 'irm | iex: runs clean (already installed, no unknown command at the top)' ($code -eq 0 -and $out -match 'already installed' -and $out -notmatch 'is not recognized|CommandNotFoundException') "exit $code`n$out"
} finally {
    Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
    Remove-Item -Path 'HKCU:\Software\KafkaKitTest' -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($k in 'KAFKA_KIT_API', 'KAFKA_KIT_DIR', 'KAFKA_KIT_NONINTERACTIVE', 'KAFKA_KIT_SETTINGS_KEY', 'KAFKA_KIT_VERSION') { Set-Item -Path "env:$k" -Value $null }
}
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all get-kafka checks passed'
exit 0
