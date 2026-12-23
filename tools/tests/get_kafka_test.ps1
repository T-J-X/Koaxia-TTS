<#
.SYNOPSIS
  Runs get-kafka.ps1 (the one-line installer) on Windows PowerShell 5.1 against a local stand-in for
  GitHub's releases (mock_release.py), with a small fake kit whose installer only leaves a mark:
  a fresh install with one part half-downloaded before and one dropping half way (both resumed); a
  second run that finds it installed; a newer kit with a part that always comes damaged (it stops,
  naming it); then the same kit undamaged (it updates); a pinned older version; the Stable channel before
  and after the first stable version; World of Warcraft open when the kit is ready; a 32-bit PowerShell;
  and what the download window fetches on a PC that has it already.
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
Set-Content -LiteralPath (Join-Path $root 'fake-wow.txt') -Value ([bool](Get-Process -Name Wow -ErrorAction SilentlyContinue))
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
    $env:KAFKA_UPDATE_CHANNEL = $null
    foreach ($k in $Env.Keys) { Set-Item -Path "env:$k" -Value $Env[$k] }
}
function Invoke-Get([hashtable]$Env = @{}, [string]$PowerShell = 'powershell.exe') {
    Set-GetEnv $Env
    $out = Join-Path $work 'run.out'
    $p = Start-Process -FilePath $PowerShell -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err" `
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
$wow = $null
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
    Check 'at the end it explains the icon by the clock as the read-me does' ($out -match 'no dot' -and $out -match 'amber dot' -and $out -match 'red dot' -and $out -notmatch 'Green/Blue/Purple') $out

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
    $code, $out = Invoke-Get
    Check 'the same line updates to the newer kit' ($code -eq 0 -and $out -match 'updates it to kit-vT2' -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_vT2') "exit $code`n$out"
    Check 'parts already downloaded are not downloaded again' (@(Get-Requests | Where-Object { $_ -match 'zip\.00[12] ' }).Count -eq 0) ((Get-Requests) -join "`n")
    Check 'one kit folder, the newest' (@(Get-ChildItem (Join-Path $root 'kit') -Directory).Name -join ',' -eq 'KafkaTTS_vT2')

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

    # 8. The Stable channel. The first kits (0.11.0 here) are not marked as pre-releases on GitHub, but every 0.x is an
    #    Alpha: while there is no 1.0.0, the newest Alpha comes, never one of those. From 1.0.0 on, only stable versions.
    Set-Content -LiteralPath (Join-Path $releases 'faults.json') -Value '{"stable": ["kit-v11"]}'
    $code, $out = Invoke-Get @{ KAFKA_UPDATE_CHANNEL = 'stable' }
    Check 'Stable channel before the first stable version: the newest Alpha, and it says so' ($code -eq 0 -and $out -match 'no stable version yet' -and $out -match 'Alpha 0\.12\.0 \(kit-v0\.12\.0\)' -and $out -notmatch 'kit-v11') "exit $code`n$out"
    New-Kit 'v1.0.0'
    New-Kit 'v1.1.0'
    Set-Content -LiteralPath (Join-Path $releases 'faults.json') -Value '{"stable": ["kit-v11", "kit-v1.0.0"]}'
    $code, $out = Invoke-Get @{ KAFKA_UPDATE_CHANNEL = 'stable' }
    Check 'Stable channel with a stable version: that one, not a newer pre-release' ($code -eq 0 -and $out -notmatch 'no stable version yet' -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v1.0.0') "exit $code`n$out"

    # 9. World of Warcraft is open when the kit is ready: the install waits, and goes on by itself once the game is closed.
    Add-Type -TypeDefinition 'class Wow { static void Main() { System.Threading.Thread.Sleep(20000); } }' -OutputAssembly (Join-Path $work 'Wow.exe') -OutputType ConsoleApplication
    $wow = Start-Process -FilePath (Join-Path $work 'Wow.exe') -PassThru -WindowStyle Hidden
    [void]$wow.Handle   # keeps its times readable after it has ended
    $code, $out = Invoke-Get
    Check 'the stand-in for WoW was open meanwhile, and has ended by itself' ($wow.HasExited -and ($wow.ExitTime - $wow.StartTime).TotalSeconds -gt 15) "$($wow.StartTime) to $($wow.ExitTime)"
    Check 'WoW open: it says so, waits, and installs once the game is closed, without a key' ($code -eq 0 -and $out -match 'World of Warcraft is running' -and $out -match 'by itself' -and
        (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v1.1.0' -and (Get-Content (Join-Path $root 'fake-wow.txt')) -eq 'False') "exit $code, WoW open while it installed: $(Get-Content (Join-Path $root 'fake-wow.txt'))`n$out"

    # 10. Windows PowerShell (x86), one line below the right one in the Start menu: the installer it starts would register
    #     the voice where WoW does not look. It stops before it asks GitHub for anything and says which one to open.
    Clear-Content -LiteralPath $log
    $code, $out = Invoke-Get @{} "$env:SystemRoot\SysWOW64\WindowsPowerShell\v1.0\powershell.exe"
    Check 'a 32-bit PowerShell: stops at once and says which one to open (exit 1)' ($code -eq 1 -and $out -match 'Windows PowerShell \(x86\)' -and $out -match 'without \(x86\)' -and @(Get-Requests).Count -eq 0) "exit $code`n$out`n$((Get-Requests) -join "`n")"

    # 11. The download window's files, on a PC that has them from an earlier update: its script and the app's icon, which
    #     change with the kits, come again; the big pictures and the fonts do not. (The script's own function, no network.)
    $tree = [Management.Automation.Language.Parser]::ParseFile((Join-Path $repo 'get-kafka.ps1'), [ref]$null, [ref]$null)
    $start = $tree.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Start-DownloadHud' }, $true).Extent.Text
    $again = & {
        $Unattended = $false; $Root = Join-Path $work 'window'; $Repo = 'T-J-X/True-Kafka-TTS'
        function Set-DownloadHud { }
        function Start-Process { }
        function Invoke-WebRequest([string]$Uri, [string]$OutFile, [switch]$UseBasicParsing, [int]$TimeoutSec) { $asked.Add(($Uri -split '/')[-1]); Set-Content -LiteralPath $OutFile -Value 'a file' }
        . ([scriptblock]::Create($start))
        $asked = New-Object Collections.Generic.List[string]
        Start-DownloadHud
        $first = $asked.Count
        $asked.Clear()
        Start-DownloadHud
        "$($first): $(($asked | Sort-Object) -join ' ')"
    }
    Check 'the download window: a new icon reaches a PC that has the old one' ($again -match '^1\d: download-ui\.ps1 kafka_app\.ico$') "first time, then again: $again"

    # 12. While it waits for WoW it says so again each minute. The app's update card takes a state that has not moved for
    #     4 minutes for a window that wants a key. (The script's own lines, with a game that stays open for 10 minutes.)
    $lines = [IO.File]::ReadAllText((Join-Path $repo 'get-kafka.ps1'))
    $from = $lines.IndexOf('$wow = ')
    $told = & {
        $seconds = 0; $states = New-Object Collections.Generic.List[string]; $gap = 0; $last = 0
        function Get-Process { if ($seconds -lt 600) { 'Wow' } }
        function Start-Sleep([int]$Seconds) { Set-Variable -Name seconds -Value ($script:clock += $Seconds) -Scope 1 }
        function Say { }
        function Set-DownloadHud([hashtable]$Data) { $states.Add("$($script:clock) $($Data.title)") }
        $script:clock = 0
        . ([scriptblock]::Create($lines.Substring($from, $lines.IndexOf("Step 'Installing:", $from) - $from)))
        foreach ($state in $states) { $at = [int]($state -split ' ')[0]; $gap = [Math]::Max($gap, $at - $last); $last = $at }
        "$($script:clock) s, a state at least every $([Math]::Max($gap, $script:clock - $last)) s: $($states[-1] -replace '^\d+ ', '')"
    }
    Check 'waiting for WoW: the app hears each minute what it waits for' ($told -match '^600 s, a state at least every (\d+) s: Close World of Warcraft$' -and [int]$Matches[1] -le 60) $told
} finally {
    Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
    if ($wow -and -not $wow.HasExited) { Stop-Process -Id $wow.Id -Force -ErrorAction SilentlyContinue }
    Remove-Item -Path 'HKCU:\Software\KafkaKitTest' -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($k in 'KAFKA_KIT_API', 'KAFKA_KIT_DIR', 'KAFKA_KIT_NONINTERACTIVE', 'KAFKA_KIT_SETTINGS_KEY', 'KAFKA_KIT_VERSION', 'KAFKA_UPDATE_CHANNEL') { Set-Item -Path "env:$k" -Value $null }
}
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all get-kafka checks passed'
exit 0
