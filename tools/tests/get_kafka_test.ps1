<#
.SYNOPSIS
  Runs get-kafka.ps1 (the one-line installer) on Windows PowerShell 5.1 against a local stand-in for
  GitHub's releases (mock_release.py), with a small fake kit whose installer only leaves a mark:
  a fresh install with one part half-downloaded before and one dropping half way (both resumed); a
  second run that finds it installed; a newer kit with a part that always comes damaged (it stops,
  naming it); then the same kit undamaged (it updates); a setup window that is still open; a pinned older version; Windows
  PowerShell (x86) and PowerShell 7;
  the Stable channel, before and after a first stable version; the download window's files; World of
  Warcraft open when the kit is ready; when the small update is enough; and a first install that stopped. Needs administrator
  rights.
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
if (Test-Path -LiteralPath (Join-Path $root 'fake-stop.txt')) { throw 'stopped by the test' }
Set-Content -LiteralPath (Join-Path $root 'fake-installed.txt') -Value (Split-Path (Split-Path $PSScriptRoot) -Leaf)
Set-Content -LiteralPath (Join-Path $root 'fake-ps.txt') -Value $PSVersionTable.PSVersion.Major
Set-Content -LiteralPath (Join-Path $root 'fake-wow.txt') -Value ([bool](Get-Process -Name Wow -ErrorAction SilentlyContinue))
New-Item -Path 'HKCU:\Software\KafkaKitTest' -Force | Out-Null
Set-ItemProperty -Path 'HKCU:\Software\KafkaKitTest' -Name 'TokenKey' -Value 'SpokenPlayers_kafka'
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
    $env:KAFKA_KIT_PAUSE = $null
    foreach ($k in $Env.Keys) { Set-Item -Path "env:$k" -Value $Env[$k] }
}
function Invoke-Get([hashtable]$Env = @{}, [string]$Exe = 'powershell.exe') {
    Set-GetEnv $Env
    $out = Join-Path $work 'run.out'
    $p = Start-Process -FilePath $Exe -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err" `
        -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $repo 'get-kafka.ps1')`""
    $text = (Get-Content $out, "$out.err" -ErrorAction SilentlyContinue) -join "`n"
    return @($p.ExitCode, $text)
}
# As users run it: irm hands iex the text as it came, with any byte-order mark still at the front.
function Invoke-GetIex([hashtable]$Env = @{}, [string]$First = '') {
    Set-GetEnv $Env
    $getPath = (Join-Path $repo 'get-kafka.ps1').Replace("'", "''")
    $command = "${First}Invoke-Expression ([Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes('$getPath')))"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
    $out = Join-Path $work 'run-iex.out'
    $p = Start-Process -FilePath powershell.exe -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out -RedirectStandardError "$out.err" `
        -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded
    $text = (Get-Content $out, "$out.err" -ErrorAction SilentlyContinue) -join "`n"
    return @($p.ExitCode, $text)
}
function Get-Requests { return @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue) }
# Which releases GitHub marks as pre-releases
function Set-PreReleases([string[]]$Tags) { Set-Content -LiteralPath (Join-Path $releases 'faults.json') -Value (@{ prerelease = $Tags } | ConvertTo-Json -Compress) }

New-Item -ItemType Directory -Force -Path $releases, $root | Out-Null
Remove-Item -Path 'HKCU:\Software\KafkaKitTest' -Recurse -Force -ErrorAction SilentlyContinue
New-Kit 'vT1'
$server = Start-Process -FilePath $Python -ArgumentList @("`"$PSScriptRoot\mock_release.py`"", "`"$releases`"", $Port, "`"$log`"") -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 2
$wow = $null
$there = Join-Path $env:SystemDrive "\kafka_get_$PID"   # (the small update asks who can change an install: not a folder in %TEMP%)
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
    Check 'it tells the icon by the clock as it is: a dot, no colours of its own' ($out -match 'no dot' -and $out -match 'amber dot' -and $out -match 'red dot' -and $out -notmatch 'Blue|Purple') $out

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
    # The setup window of an earlier try runs from the unpacked kit (InstallerEngine rust), here a stand-in that only waits.
    # Windows deletes no program that runs, and the kit would lose the files before it
    $window = Join-Path $root 'kit\KafkaTTS_vT2\app\Koaxia TTS.exe'
    New-Item -ItemType Directory -Force -Path (Split-Path $window) | Out-Null
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\PING.EXE') $window
    $whole = @(Get-ChildItem -LiteralPath (Join-Path $root 'kit') -Recurse -File | ForEach-Object { $_.FullName })
    Clear-Content -LiteralPath $log
    $runs = Start-Process -FilePath $window -ArgumentList '-n', '900', '127.0.0.1' -PassThru -WindowStyle Hidden
    try { $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'vT1' } } finally { Stop-Process -Id $runs.Id -Force; $runs.WaitForExit() }
    $lost = @($whole | Where-Object { -not (Test-Path -LiteralPath $_) })
    Check 'the setup window of an earlier try is still open: says which window to close, before it downloads anything (exit 1)' ($code -eq 1 -and $out -match '"Koaxia TTS Setup"' -and
        $out -match 'Do this: .*close it.*paste the same line' -and @(Get-Requests | Where-Object { $_ -match '/dl/.*zip' }).Count -eq 0) "exit $code`n$out`n$((Get-Requests) -join "`n")"
    Check 'and the kit that window installs is whole' ($whole.Count -ge 4 -and $lost.Count -eq 0) ($lost -join "`n")

    # 5. A pinned version. Its installer stops the first time. (The app runs from its own folder meanwhile, as it does at every
    #    update: the same name as the setup window's, and nothing to close.)
    Set-Content -LiteralPath (Join-Path $root 'fake-stop.txt') -Value 'stop'
    $app = Join-Path $work 'installed\Koaxia TTS.exe'
    New-Item -ItemType Directory -Force -Path (Split-Path $app) | Out-Null
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\PING.EXE') $app
    $runs = Start-Process -FilePath $app -ArgumentList '-n', '900', '127.0.0.1' -PassThru -WindowStyle Hidden
    try { $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'vT1'; KAFKA_KIT_PAUSE = '1' } } finally { Stop-Process -Id $runs.Id -Force; $runs.WaitForExit() }
    Check 'the installer stops, started by Download update in the app: the line to paste, on a line of its own (exit 1)' ($code -eq 1 -and $out -match 'The installer stopped' -and
        $out -match '(?m)^ +irm https://raw\.githubusercontent\.com/T-J-X/True-Kafka-TTS/main/get-kafka\.ps1 \| iex\r?$') "exit $code`n$out"
    Remove-Item -LiteralPath (Join-Path $root 'fake-stop.txt')
    $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'vT1' }
    Check 'a pinned version is installed' ($code -eq 0 -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_vT1') "exit $code`n$out"
    $code, $out = Invoke-Get @{ KAFKA_KIT_VERSION = 'v999' }
    Check 'a version that does not exist: says so (exit 1)' ($code -eq 1 -and $out -match 'No Kafka kit') "exit $code`n$out"
    $code, $out = Invoke-Get @{ KAFKA_KIT_API = 'http://127.0.0.1:9' }
    Check 'GitHub cannot be reached: paste the same line again (exit 1)' ($code -eq 1 -and $out -match 'Could not reach GitHub' -and $out -match 'paste the same line') "exit $code`n$out"
    $code, $out = Invoke-Get @{ KAFKA_KIT_API = 'http://127.0.0.1:9'; KAFKA_KIT_PAUSE = '1' }
    Check 'the same, started by Download update in the app: its button again, and no line that the player never saw' ($code -eq 1 -and $out -match 'click Try again \(or Download update\) in Koaxia TTS' -and $out -notmatch 'same line') "exit $code`n$out"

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

    # 8. In Windows PowerShell (x86), which does not see the 64-bit settings: it stops before it asks GitHub for anything.
    $x86 = Join-Path $env:SystemRoot 'SysWOW64\WindowsPowerShell\v1.0\powershell.exe'
    Clear-Content -LiteralPath $log
    $code, $out = Invoke-Get @{} $x86
    Check 'Windows PowerShell (x86): stops at once and says which one to open (exit 1)' ($code -eq 1 -and $out -match 'open Windows PowerShell without \(x86\) and paste the line there' -and @(Get-Requests).Count -eq 0) "exit $code`n$out`n$((Get-Requests) -join "`n")"

    #    PowerShell 7, which "PowerShell" in the Start menu opens on a PC that has it, is fine: the kit's installer still runs
    #    in Windows PowerShell.
    $seven = Join-Path $work 'powershell 7'
    $code, $out = Invoke-Get @{ KAFKA_KIT_DIR = $seven; KAFKA_KIT_SETTINGS_KEY = 'HKCU:\Software\KafkaKitTestNone' } (Get-Command pwsh.exe).Source
    $ran = foreach ($f in 'fake-installed.txt', 'fake-ps.txt') { "$(Get-Content -LiteralPath (Join-Path $seven $f) -ErrorAction SilentlyContinue)" }
    Check 'PowerShell 7: the same line installs, with the installer in Windows PowerShell' ($code -eq 0 -and ($ran -join ' ') -eq 'KafkaTTS_v0.12.0 5') "exit $code, ran [$ran]`n$out"

    # 9. The Stable channel with only Alphas on GitHub: there is no stable version yet, also while an old kit is not marked as
    #    a pre-release (kit-v1 to kit-v8 were not; here kit-v11). With a newer Alpha installed, and on a PC with nothing.
    $alphas = 'kit-v0.12.0', 'kit-v11', 'kit-vT1', 'kit-vT2'
    $newPc = @{ KAFKA_UPDATE_CHANNEL = 'stable'; KAFKA_KIT_DIR = (Join-Path $work 'new pc'); KAFKA_KIT_SETTINGS_KEY = 'HKCU:\Software\KafkaKitTestNone' }
    foreach ($marked in @('kit-v0.12.0'), $alphas) {
        Set-PreReleases $marked
        foreach ($pc in @{ KAFKA_UPDATE_CHANNEL = 'stable' }, $newPc) {
            Clear-Content -LiteralPath $log
            $code, $out = Invoke-Get $pc
            $said = $code -eq 1 -and $out -match 'no stable version' -and $out -match "KAFKA_UPDATE_CHANNEL = 'alpha'; irm " -and $out -notmatch 'already installed'
            Check "Stable, $($marked.Count) of 4 Alphas marked, $(if ($pc -eq $newPc) { 'nothing' } else { 'Alpha 0.12.0' }) installed: no stable version yet, and how to use Alpha (exit 1)" ($said -and @(Get-Requests | Where-Object { $_ -match '/dl/' }).Count -eq 0) "exit $code`n$out`n$((Get-Requests) -join "`n")"
        }
    }
    $code, $out = Invoke-GetIex @{ KAFKA_UPDATE_CHANNEL = 'stable' } 'Set-StrictMode -Version Latest; '
    Check 'Stable, pasted where strict mode is on: the same answer, not a fault of the network' ($code -eq 1 -and $out -match 'no stable version' -and $out -notmatch 'Could not reach GitHub') "exit $code`n$out"

    # 10. With a stable version: Stable takes it and no newer pre-release, Alpha takes the newest. A kit older than the installed
    #     one is never offered, on Stable or when a release was taken back.
    New-Kit 'v1.0.0'
    New-Kit 'v1.1.0'
    Set-PreReleases ($alphas + 'kit-v1.1.0')
    $code, $out = Invoke-Get @{ KAFKA_UPDATE_CHANNEL = 'stable' }
    Check 'Stable takes 1.0.0, not the pre-release 1.1.0' ($code -eq 0 -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v1.0.0') "exit $code`n$out"
    $code, $out = Invoke-Get
    Check 'Alpha takes 1.1.0' ($code -eq 0 -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v1.1.0') "exit $code`n$out"
    foreach ($channel in 'stable', 'alpha') {
        if ($channel -eq 'alpha') { Remove-Item -LiteralPath (Join-Path $releases 'kit-v1.1.0') -Recurse -Force }
        Clear-Content -LiteralPath $log
        $code, $out = Invoke-Get @{ KAFKA_UPDATE_CHANNEL = $channel }
        $said = $code -eq 0 -and $out -match '1\.1\.0 is installed' -and $out -match 'newest there is 1\.0\.0' -and $out -notmatch 'already installed|updates it'
        Check "1.1.0 installed, 1.0.0 the newest on ${channel}: not offered" ($said -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v1.1.0' -and @(Get-Requests | Where-Object { $_ -match '/dl/.*zip' }).Count -eq 0) "exit $code`n$out`n$((Get-Requests) -join "`n")"
    }

    # 11. The download window's own files. Its icon changed under the same name, so it is fetched every time; a picture that
    #     is there stays. (Its two functions, taken out of the script, with nothing really fetched or started.)
    $hudRoot = Join-Path $work 'hud'
    $hudAssets = Join-Path $hudRoot 'ui\assets'
    New-Item -ItemType Directory -Force -Path $hudAssets | Out-Null
    foreach ($f in 'kafka_app.ico', 'koaxia_lockup.png') { Set-Content -LiteralPath (Join-Path $hudAssets $f) -Value 'old' }
    $ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $repo 'get-kafka.ps1'), [ref]$null, [ref]$null)
    $hud = @($ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and 'Set-DownloadHud', 'Start-DownloadHud' -contains $n.Name }, $true) | ForEach-Object { $_.Extent.Text }) -join "`n"
    & {
        $Root = $hudRoot; $Repo = 'T-J-X/True-Kafka-TTS'; $Unattended = $false; $WindowsPowerShell = 'none'
        function Invoke-WebRequest { param($Uri, $OutFile, [switch]$UseBasicParsing, $TimeoutSec) Set-Content -LiteralPath $OutFile -Value "new: $Uri" }
        function Start-Process { }
        . ([scriptblock]::Create($hud))
        Start-DownloadHud
    }
    $icon = "$(Get-Content -LiteralPath (Join-Path $hudAssets 'kafka_app.ico'))"
    $lockup = "$(Get-Content -LiteralPath (Join-Path $hudAssets 'koaxia_lockup.png'))"
    Check 'the download window: a new icon every time, the pictures it has stay' ($icon -match '^new: .*/assets/kafka_app\.ico$' -and $lockup -eq 'old' -and (Test-Path (Join-Path $hudRoot 'ui\progress.json'))) "icon: $icon`nlockup: $lockup"

    # 12. World of Warcraft is open when the kit is ready: the install waits, and goes on by itself once the game is closed.
    New-Kit 'v1.2.0'
    #     (The game stays open until the run has said that it waits, and four seconds more: a download takes as long as it takes.)
    Add-Type -TypeDefinition @'
using System; using System.IO; using System.Threading;
class Wow {
    static int Main(string[] args) {
        for (int i = 0; i < 1800; i++, Thread.Sleep(100)) {
            try {
                using (FileStream f = new FileStream(args[0], FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                    if (new StreamReader(f).ReadToEnd().Contains("World of Warcraft is running")) { Thread.Sleep(4000); return 0; }
            } catch (IOException) { }
        }
        return 1;
    }
}
'@ -OutputAssembly (Join-Path $work 'Wow.exe') -OutputType ConsoleApplication
    $said = Join-Path $work 'run.out'   # what Invoke-Get's run prints
    Remove-Item -LiteralPath $said -Force
    $wow = Start-Process -FilePath (Join-Path $work 'Wow.exe') -ArgumentList "`"$said`"" -PassThru -WindowStyle Hidden
    [void]$wow.Handle   # keeps its exit code readable after it has ended
    $code, $out = Invoke-Get
    Check 'the stand-in for WoW was open until the run waited for it, and has ended by itself' ($wow.HasExited -and $wow.ExitCode -eq 0) "ended: $($wow.HasExited)"
    Check 'WoW open: it says so, waits, and installs once the game is closed, without a key' ($code -eq 0 -and $out -match 'World of Warcraft is running.*by itself.*click Yes' -and
        (Get-Content (Join-Path $root 'fake-installed.txt')) -eq 'KafkaTTS_v1.2.0' -and (Get-Content (Join-Path $root 'fake-wow.txt')) -eq 'False') "exit $code, WoW open while it installed: $(Get-Content (Join-Path $root 'fake-wow.txt'))`n$out"

    # 13. While it waits for WoW it says so again each minute. The app's update card takes a state that has not moved for
    #     4 minutes for a window that wants a key. (The script's own lines, with a game that stays open for 10 minutes.)
    $lines = [IO.File]::ReadAllText((Join-Path $repo 'get-kafka.ps1'))
    $from = $lines.IndexOf("`n", $lines.IndexOf('# ---- 7. Install'))
    $told = & {
        $Unattended = $false; $states = New-Object Collections.Generic.List[string]; $gap = 0; $last = 0
        $script:clock = 0
        function Get-Process { if ($script:clock -lt 600) { 'Wow' } }
        function Start-Sleep([int]$Seconds) { $script:clock += $Seconds }
        function Read-Host { $script:clock = 600 }   # (a key, pressed when the game is closed)
        function Say { }
        function Set-DownloadHud([hashtable]$Data) { $states.Add("$($script:clock) $($Data.title), $($Data.sub)$(if ($Data.wow) { ' (wow)' })") }
        . ([scriptblock]::Create($lines.Substring($from, $lines.IndexOf("Step 'Installing:", $from) - $from)))
        foreach ($state in $states) { $at = [int]($state -split ' ')[0]; $gap = [Math]::Max($gap, $at - $last); $last = $at }
        "$($script:clock) s, a state at least every $([Math]::Max($gap, $script:clock - $last)) s: $(if ($states.Count) { $states[-1] -replace '^\d+ ', '' })"
    }
    Check 'waiting for WoW: the app hears each minute what it waits for' ($told -match '^600 s, a state at least every (\d+) s: Close World of Warcraft, .*click Yes.* \(wow\)$' -and [int]$Matches[1] -le 60) $told

    # 14. The small update, only where everything it leaves out is there: the voice model, Piper and a Python environment with
    #     this kit's packages. After a move to another drive that was cut off, some of it is still in the earlier folder. A folder
    #     on a drive that is not there stops nothing, whether the kit is installed in it or once was; nor do letters outside ASCII.
    $now, $earlier = (Join-Path $there "Koaxia f$([char]0xFC)r mich"), (Join-Path $there 'KafkaTTS')
    $gone = @('Q', 'R', 'S', 'T', 'U', 'V' | Where-Object { -not (Test-Path -LiteralPath "$($_):\") })[0] + ':\Kafka'
    $common = [Management.Automation.Language.Parser]::ParseFile((Join-Path $repo 'install\common.ps1'), [ref]$null, [ref]$null)
    . ([scriptblock]::Create($common.Find({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'New-AdminOnlyAcl' }, $true).Extent.Text))
    foreach ($d in $now, $earlier) { [void][IO.Directory]::CreateDirectory($d, (New-AdminOnlyAcl)) }
    foreach ($d in "$now\python", "$now\models\Qwen--Qwen3-TTS-12Hz-1.7B-Base", "$earlier\piper", "$earlier\venv\Scripts", "$earlier\venv\Lib\site-packages") { New-Item -ItemType Directory -Force -Path $d | Out-Null }
    foreach ($f in "$now\kafka_sapi.dll", "$now\python\python.exe", "$now\models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors", "$earlier\kafka_sapi.dll", "$earlier\piper\en_US-kafka-medium.onnx", "$earlier\venv\.kafka-ok", "$earlier\venv\Scripts\pythonw.exe") { Set-Content -LiteralPath $f -Value 'x' }
    [IO.File]::WriteAllText("$earlier\venv\pyvenv.cfg", "home = $now\python`r`n")   # (UTF-8 without a mark, as Python writes it)
    $pins = & ([scriptblock]::Create($ast.Find({ param($n) $n -is [Management.Automation.Language.AssignmentStatementAst] -and $n.Left.Extent.Text -eq '$pins' }, $true).Right.Extent.Text))
    $has = @($pins.Keys | ForEach-Object { "$_=$($pins[$_])" }) -join ';'
    Add-Type -TypeDefinition "class PinsPython { static void Main() { System.Console.WriteLine(`"$has`"); } }" -OutputAssembly "$earlier\venv\Scripts\python.exe" -OutputType ConsoleApplication
    & (Join-Path $env:SystemRoot 'System32\icacls.exe') $there /setowner '*S-1-5-32-544' /T /Q | Out-Null
    foreach ($case in @('v1.3.0', $now, @(), 'KafkaTTS_v1.3.0', 'an install that lacks its Python environment and Piper gets the full kit'),
                      @('v1.4.0', $now, @($gone, $earlier), 'KafkaTTS_update', 'a cut-off move left the environment and Piper in the earlier folder: the small update is enough, with another one on a drive that is not there'),
                      @('v1.5.0', $gone, @(), 'KafkaTTS_v1.5.0', 'installed on a drive that is not there: it gets the full kit, and does not stop')) {
        $version, $installed, $movedFrom, $expected, $name = $case
        New-Kit $version
        $small = Join-Path $work "small_$version\KafkaTTS_update"
        New-Item -ItemType Directory -Force -Path $small | Out-Null
        Copy-Item -LiteralPath (Join-Path $work "src_$version\KafkaTTS_$version\install") -Destination $small -Recurse
        $zip = Join-Path $releases "kit-$version\KafkaTTS_update.zip"
        & $Python -c "import shutil, sys; shutil.make_archive(sys.argv[1][:-4], 'zip', sys.argv[2], 'KafkaTTS_update')" $zip (Split-Path $small)
        Set-Content -LiteralPath "$zip.sha256" -Value "$((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLower())  KafkaTTS_update.zip"
        Set-ItemProperty -Path 'HKCU:\Software\KafkaKitTest' -Name 'InstallDir' -Value $installed
        if ($movedFrom.Count) { Set-ItemProperty -Path 'HKCU:\Software\KafkaKitTest' -Name 'MovedFrom' -Value ([string[]]$movedFrom) -Type MultiString }
        Clear-Content -LiteralPath $log
        $code, $out = Invoke-Get
        $parts = @(Get-Requests | Where-Object { $_ -match '\.zip\.\d{3} ' }).Count
        Check $name ($code -eq 0 -and (Get-Content (Join-Path $root 'fake-installed.txt')) -eq $expected -and ($parts -eq 0) -eq ($expected -eq 'KafkaTTS_update')) "exit $code, $parts parts downloaded`n$out"
    }
    Check 'and it says so before it downloads the whole kit (it asks, when somebody is there)' ($out.IndexOf("installed in $gone, and drive $($gone.Substring(0, 3)) is not there now") -ge 0) $out

    # 15. A first install that stopped has its folder in the settings and nothing else. The note is still there of the same kit, which
    #     was installed once and has been uninstalled since: it is not installed now, and the run goes on.
    foreach ($name in 'TokenKey', 'MovedFrom') { Remove-ItemProperty -Path 'HKCU:\Software\KafkaKitTest' -Name $name -ErrorAction SilentlyContinue }
    Set-ItemProperty -Path 'HKCU:\Software\KafkaKitTest' -Name 'InstallDir' -Value $now
    Remove-Item -LiteralPath (Join-Path $root 'fake-installed.txt')
    $note = "$(Get-Content -LiteralPath (Join-Path $root 'installed.txt'))"
    $code, $out = Invoke-Get
    Check 'a first install that stopped goes on: it is not "already installed"' ($note -eq 'kit-v1.5.0' -and $code -eq 0 -and $out -notmatch 'already installed' -and
        "$(Get-Content -LiteralPath (Join-Path $root 'fake-installed.txt') -ErrorAction SilentlyContinue)" -eq 'KafkaTTS_v1.5.0') "note: $note, exit $code`n$out"
} finally {
    Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
    if ($wow -and -not $wow.HasExited) { Stop-Process -Id $wow.Id -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath $there -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item -Path 'HKCU:\Software\KafkaKitTest' -Recurse -Force -ErrorAction SilentlyContinue
    foreach ($k in 'KAFKA_KIT_API', 'KAFKA_KIT_DIR', 'KAFKA_KIT_NONINTERACTIVE', 'KAFKA_KIT_SETTINGS_KEY', 'KAFKA_KIT_VERSION', 'KAFKA_UPDATE_CHANNEL', 'KAFKA_KIT_PAUSE') { Set-Item -Path "env:$k" -Value $null }
}
Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all get-kafka checks passed'
exit 0
