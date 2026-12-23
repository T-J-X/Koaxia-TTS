<#
.SYNOPSIS
  The installer's window (the exe's --setup) in the real WebView2, driven by its own buttons: the Setup screen says what
  this PC has, a declined permission changes nothing and offers Try again, closing it before anything began ends with 3,
  and as an administrator there is no window at all. Windows PowerShell 5.1, a CI runner only.

.DESCRIPTION
  -StepExe is the test build. CI's runner is an administrator with nobody to ask, so it is told with
  KAFKA_APP_TEST_SETUP_ELEVATED to open the window all the same, and with KAFKA_APP_TEST_SETUP_SAYS_NO that the answer to
  Windows' question is No. Nothing is installed here. Exits 1 on any failure.
#>
param(
    [Parameter(Mandatory = $true)][string]$StepExe,
    [int]$PagePort = 41917
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this test starts the installer: run it on a CI runner' }
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
function Wait-Until([scriptblock]$Condition, [int]$Seconds) {
    $until = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Condition) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 300 }
    return [bool](& $Condition)
}

$root = Join-Path $env:RUNNER_TEMP 'kafka setup & co'
$kit = Join-Path $root 'kit [1]'
$exe = Join-Path $kit 'app\Koaxia TTS.exe'
$no = Join-Path $root 'says-no'
$appLog = Join-Path $env:LOCALAPPDATA 'KafkaTTS\app.log'
New-Item -ItemType Directory -Force -Path (Split-Path $exe) | Out-Null
Copy-Item -LiteralPath $StepExe $exe
[IO.File]::WriteAllText((Join-Path $kit 'kit-version.txt'), "kit-v0.14.0 (window test)`n")
[IO.File]::WriteAllText($no, '')

function Get-Ours { return @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { "$($_.ExecutablePath)" -eq $exe }) }
function Start-Setup {
    $p = Start-Process -FilePath $exe -ArgumentList '--setup', '--kit', "`"$kit`"" -PassThru
    $null = $p.Handle
    return $p
}
# JavaScript in the window's page, through the port the test build opens for it
function Invoke-Page([string]$Expression) {
    $found = Wait-Until {
        # (Windows PowerShell gives a JSON list as one object)
        try { $list = Invoke-RestMethod "http://127.0.0.1:$PagePort/json/list" -TimeoutSec 2; $script:page = @($list | ForEach-Object { $_ } | Where-Object { $_.type -eq 'page' -and "$($_.url)" -match 'installer\.html' }) | Select-Object -First 1 } catch { $script:page = $null }
        [bool]$script:page
    } 60
    if (-not $found) { throw "the window's page did not open its port ($(@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; '))" }
    $none = [Threading.CancellationToken]::None
    $socket = New-Object Net.WebSockets.ClientWebSocket
    try {
        [void]$socket.ConnectAsync([Uri]$script:page.webSocketDebuggerUrl, $none).GetAwaiter().GetResult()
        $ask = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Expression; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Compress -Depth 6
        $bytes = New-Object 'ArraySegment[byte]' (, [Text.Encoding]::UTF8.GetBytes($ask))
        [void]$socket.SendAsync($bytes, [Net.WebSockets.WebSocketMessageType]::Text, $true, $none).GetAwaiter().GetResult()
        $buffer = New-Object byte[] 1048576
        while ($true) {
            $text = ''
            do {
                $r = $socket.ReceiveAsync((New-Object 'ArraySegment[byte]' (, $buffer)), $none).GetAwaiter().GetResult()
                if ($r.MessageType -eq [Net.WebSockets.WebSocketMessageType]::Close) { return $null }
                $text += [Text.Encoding]::UTF8.GetString($buffer, 0, $r.Count)
            } while (-not $r.EndOfMessage)
            $reply = $text | ConvertFrom-Json
            if ("$($reply.id)" -eq '1') {
                if ($reply.result.exceptionDetails) { throw "page error: $($reply.result.exceptionDetails.exception.description)" }
                return $reply.result.result.value
            }
        }
    } catch [Net.WebSockets.WebSocketException] { return $null } finally { $socket.Dispose() }
}
function Get-Screen {
    # (asked while the page still loads, it has only a part of its elements: not ready)
    return (Invoke-Page "JSON.stringify(!document.body || !document.body.classList.contains('is-ready') ? { ready: false } : { ready: true, screen: document.body.dataset.screen, title: document.getElementById('title').textContent, line: document.getElementById('line').textContent, version: document.getElementById('version').textContent, probes: [...document.querySelectorAll('.probe')].map((p) => p.textContent), folder: document.getElementById('folder-path').textContent, why: document.getElementById('folder-why').textContent, drawn: document.getElementById('stage').dataset.drawn })") | ConvertFrom-Json
}
function Wait-Screen([string]$Name, [int]$Seconds = 30) { return Wait-Until { $script:now = Get-Screen; $script:now.ready -and $script:now.screen -eq $Name } $Seconds }

$env:KAFKA_APP_TEST_BROWSER_ARGS = "--remote-debugging-port=$PagePort"
$env:KAFKA_APP_TEST_SETUP_SAYS_NO = $no
try {
    # ---- As an administrator there is no window: the console installer runs ------------------------------------------
    $p = Start-Setup
    Check 'as an administrator no window opens, and the permission is asked for the console installer' ($p.WaitForExit(30000)) 'it did not end'
    Check 'a declined permission ends with 3' ($p.ExitCode -eq 3) "it ended with $($p.ExitCode)"

    # ---- The Setup screen --------------------------------------------------------------------------------------------
    $env:KAFKA_APP_TEST_SETUP_ELEVATED = '1'
    $p = Start-Setup
    Check 'the window opens on the Setup screen' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    Write-Host "      $($now | ConvertTo-Json -Compress)"
    Check 'it shows the kit''s version' ($now.version -eq '0.14.0') $now.version
    Check 'it says what this PC has: the card, the free space, the game' (@($now.probes).Count -eq 3) ($now.probes -join '; ')
    Check 'it offers the usual folder' ($now.folder -eq (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS')) $now.folder
    Check 'the window is on the screen' (Wait-Until { (Get-Process -Id $p.Id).MainWindowTitle -eq 'Koaxia TTS Setup' } 10) (Get-Process -Id $p.Id).MainWindowTitle
    $offer = Invoke-Page "window.__TAURI__.core.invoke('setup_use_folder', { path: 'Q:\\nowhere\\Koaxia TTS' }).then((c) => JSON.stringify(c.folder))" | ConvertFrom-Json
    Check 'a drive that is not there is refused in words' (-not $offer.ok -and $offer.why) ($offer | ConvertTo-Json -Compress)

    # ---- A declined permission ---------------------------------------------------------------------------------------
    [void](Invoke-Page "document.getElementById('install').click()")
    Check 'a declined permission stays on the screen' (Wait-Screen 'declined') ($now | ConvertTo-Json -Compress)
    Check 'and says that nothing was changed' ($now.line -match 'nothing was changed') $now.line
    [void](Invoke-Page "document.getElementById('retry').click()")
    Start-Sleep -Seconds 2
    Check 'Try again asks again' (Wait-Screen 'declined') ($now | ConvertTo-Json -Compress)
    $only = Invoke-Page "Promise.all(['app_info', 'server_call', 'quit_app'].map((c) => window.__TAURI__.core.invoke(c, {}).then(() => c + ' answers', () => ''))).then((a) => a.join(''))"
    Check 'the app''s own commands are not in this window' (-not $only) $only
    [void](Invoke-Page "document.getElementById('finish').click()")
    Check 'Close ends it with 3' ($p.WaitForExit(20000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"

    # ---- Closed on the Setup screen ----------------------------------------------------------------------------------
    $p = Start-Setup
    Check 'it opens again' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    [void]$p.CloseMainWindow()
    Check 'closed as with Alt+F4 on the Setup screen it ends with 3' ($p.WaitForExit(20000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"
    Check 'nothing of it runs on' (Wait-Until { -not (Get-Ours) } 15) (@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; ')
    Check 'nothing was installed' (-not (Test-Path (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS')))
} catch {
    Check 'the run' $false "$_ $($_.ScriptStackTrace)"
} finally {
    Get-Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    if ($failed) { Get-Content -LiteralPath $appLog -Tail 40 -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  | $_" } }
    'KAFKA_APP_TEST_BROWSER_ARGS', 'KAFKA_APP_TEST_SETUP_SAYS_NO', 'KAFKA_APP_TEST_SETUP_ELEVATED' | ForEach-Object { Remove-Item "Env:\$_" -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
'the installer''s window: every check passed'
