<#
.SYNOPSIS
  The installer's window (the exe's --setup) in the real WebView2, driven by its own buttons: the Setup screen says what
  this PC has, a declined permission changes nothing and offers Try again, closing it before anything began ends with 3,
  and as an administrator there is no window at all. Then a real install through it: cancelled while the game runs,
  stopped half way, and carried on with the window closed. Then the end of an update with the app open: one window in
  front, the app's, or this one alone while it is to be read, and a game in front keeps its place. Last, Download update
  in the installed app with the PowerShell installer (the default): no console window, and the banner says why it
  stopped. Windows PowerShell 5.1, a CI runner only.

.DESCRIPTION
  -StepExe is the test build. CI's runner is an administrator with nobody to ask, so it is told with
  KAFKA_APP_TEST_SETUP_ELEVATED to open the window all the same, and with KAFKA_APP_TEST_SETUP_SAYS_NO that the answer to
  Windows' question is No. The kit is a small stand-in (kit_stand_in.ps1), installed into the real Program Files and
  taken off again. Exits 1 on any failure.
#>
param(
    [Parameter(Mandatory = $true)][string]$StepExe,
    [Parameter(Mandatory = $true)][string]$BridgeDll,
    [string]$Python = 'python',
    [int]$PagePort = 41917,
    [int]$AppPort = 41919,
    [int]$ServerPort = 41768
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this test starts the installer: run it on a CI runner' }
& (Join-Path $PSScriptRoot 'handoff_checks.ps1')
$install = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $install -Parent
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')
$home1 = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS'
if (Test-Path -LiteralPath $home1) { throw "$home1 exists: this test needs a PC without the kit" }
$root = Join-Path $env:RUNNER_TEMP 'kafka setup & co'
$exeName = 'Koaxia TTS.exe'
$log = Join-Path $env:ProgramData 'KafkaTTS\install-live.log'
$progress = Join-Path $env:ProgramData 'KafkaTTS\install-progress.json'
$pins = [ordered]@{ 'torch' = '2.10.0+cu128'; 'torchaudio' = '2.10.0+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1+koaxia.1'; 'piper-tts' = '1.9.0'; 'qwen-tts-hf' = '0.1.1.post1+koaxia.1'; 'accelerate' = '1.12.0+koaxia.1' }
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$savedName = Get-RegValue $hkcu 'PlayerName'
. (Join-Path $PSScriptRoot 'kit_stand_in.ps1')
$kit = Join-Path $root 'kit [1]'
$exe = Join-Path $kit 'app\Koaxia TTS.exe'
$no = Join-Path $root 'says-no'
$appLog = Join-Path $env:LOCALAPPDATA 'KafkaTTS\app.log'
New-Item -ItemType Directory -Force -Path (Split-Path $exe) | Out-Null
Copy-Item -LiteralPath $StepExe $exe
[IO.File]::WriteAllText((Join-Path $kit 'kit-version.txt'), "kit-v0.14.0 (window test)`n")
[IO.File]::WriteAllText($no, '')

. (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'app\shell\tests\windows.ps1')
$title = 'Koaxia TTS Setup'   # (setup.rs)
function Test-Shown($Process) { return [KafkaWindows]::Shown([uint32]$Process.Id, $title) }
function Get-Ours { return @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { "$($_.ExecutablePath)" -eq $exe }) }
function Start-Setup([string[]]$More = @()) {
    $p = Start-Process -FilePath $exe -ArgumentList (@('--setup', '--kit', "`"$kit`"") + $More) -PassThru
    $null = $p.Handle
    return $p
}
# JavaScript in the window's page, through the port the test build opens for it; or in the app's own page, through its port
function Invoke-Page([string]$Expression, [int]$Port = $PagePort, [string]$Page = 'installer\.html') {
    $found = Wait-Until {
        # (Windows PowerShell gives a JSON list as one object)
        try { $list = Invoke-RestMethod "http://127.0.0.1:$Port/json/list" -TimeoutSec 2; $script:page = @($list | ForEach-Object { $_ } | Where-Object { $_.type -eq 'page' -and "$($_.url)" -match $Page }) | Select-Object -First 1 } catch { $script:page = $null }
        [bool]$script:page
    } 60
    if (-not $found) { throw "the window's page did not open its port ($(@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; '))" }
    # A click can close the window before the browser replies. Bound the whole exchange, including any events.
    $deadline = New-Object Threading.CancellationTokenSource
    $deadline.CancelAfter(45000)
    $socket = New-Object Net.WebSockets.ClientWebSocket
    try {
        [void]$socket.ConnectAsync([Uri]$script:page.webSocketDebuggerUrl, $deadline.Token).GetAwaiter().GetResult()
        $ask = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Expression; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Compress -Depth 6
        $bytes = New-Object 'ArraySegment[byte]' (, [Text.Encoding]::UTF8.GetBytes($ask))
        [void]$socket.SendAsync($bytes, [Net.WebSockets.WebSocketMessageType]::Text, $true, $deadline.Token).GetAwaiter().GetResult()
        $buffer = New-Object byte[] 1048576
        while ($true) {
            $received = 0
            do {
                if ($received -eq $buffer.Length) { throw 'a page reply exceeded 1 MB' }
                $rest = [ArraySegment[byte]]::new($buffer, $received, $buffer.Length - $received)
                $r = $socket.ReceiveAsync($rest, $deadline.Token).GetAwaiter().GetResult()
                if ($r.MessageType -eq [Net.WebSockets.WebSocketMessageType]::Close) { return $null }
                $received += $r.Count
            } while (-not $r.EndOfMessage)
            $reply = [Text.Encoding]::UTF8.GetString($buffer, 0, $received) | ConvertFrom-Json
            if ("$($reply.id)" -eq '1') {
                if ($reply.result.exceptionDetails) { throw "page error: $($reply.result.exceptionDetails.exception.description)" }
                return $reply.result.result.value
            }
        }
    } catch [Net.WebSockets.WebSocketException] { return $null } finally { $socket.Dispose(); $deadline.Dispose() }
}
function Get-Screen {
    # (asked while the page still loads, it has only a part of its elements: not ready)
    return (Invoke-Page "JSON.stringify(!document.body || !document.body.classList.contains('is-ready') ? { ready: false } : { ready: true, screen: document.body.dataset.screen, title: document.getElementById('title').textContent, step: ['run-step', 'bar-word'].map((id) => document.getElementById(id).textContent).join(': '), notes: document.getElementById('notes').textContent, retry: !document.getElementById('retry').hidden, cancel: !document.getElementById('cancel').hidden, line: document.getElementById('line').textContent, version: document.getElementById('version').textContent, probes: [...document.querySelectorAll('.probe')].map((p) => p.textContent), folder: document.getElementById('folder-path').textContent, why: document.getElementById('folder-why').textContent, drawn: document.getElementById('stage').dataset.drawn })") | ConvertFrom-Json
}
function Wait-Screen([string]$Name, [int]$Seconds = 30) { return Wait-Until { $script:now = Get-Screen; $script:now.ready -and $script:now.screen -eq $Name } $Seconds }

# ---- The installed app, for the end of an update and for Download update ---------------------------------------------
$appTitle = 'Koaxia TTS by TJX'   # (tauri.conf.json)
$installed = Join-Path $home1 $exeName
$gameFront = Join-Path $root 'the game is in front'
$consoleLog = Join-Path $env:LOCALAPPDATA 'KafkaTTS\update_console.log'
function Get-InstalledApp { @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { "$($_.ExecutablePath)" -eq $installed -and "$($_.CommandLine)" -notmatch '--(server|voice-worker|backup-voice|speak|install|update|uninstall|setup)' }) }
function Test-AppOpen { return [bool]@(Get-InstalledApp | Where-Object { [KafkaWindows]::Open([uint32]$_.ProcessId, $appTitle) }).Count }
function Test-AppInFront { return (@(Get-InstalledApp | ForEach-Object { [uint32]$_.ProcessId }) -contains [KafkaWindows]::FrontPid()) }
# How many windows a console program shows: its own, and those of the console host it started. (A console that Windows
# Terminal shows is neither: [KafkaWindows]::Consoles counts those, on the whole desktop)
function Get-ConsoleWindows([int]$Id) {
    $hosts = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { $_.ParentProcessId -eq $Id -and $_.Name -eq 'conhost.exe' })
    $count = [KafkaWindows]::Visible([uint32]$Id)
    foreach ($h in $hosts) { $count += [KafkaWindows]::Visible([uint32]$h.ProcessId) }
    return $count
}
function Get-Front {
    $id = [KafkaWindows]::FrontPid()
    $p = if ($id) { Get-CimInstance Win32_Process -Filter "ProcessId = $id" -ErrorAction SilentlyContinue }
    return "$id $($p.Name)"
}
function Get-AppLogSince([int]$From) { return (@(Get-Content -LiteralPath $appLog -ErrorAction SilentlyContinue | Select-Object -Skip $From) -join "`n") }
function Get-AppLogLength { return @(Get-Content -LiteralPath $appLog -ErrorAction SilentlyContinue).Count }
# The installed app, opened as from the Start menu. Its page gets a port of its own: the installer's window opens beside it
function Start-InstalledApp {
    $env:KAFKA_APP_TEST_BROWSER_ARGS = "--remote-debugging-port=$AppPort"
    try { Start-Process -FilePath $installed -WorkingDirectory $home1 } finally { $env:KAFKA_APP_TEST_BROWSER_ARGS = "--remote-debugging-port=$PagePort" }
    return (Wait-Until { Test-AppOpen } 120)
}
# Ended, with its WebView2 (the browser process is the app's child, and its other processes go with it): while that one
# still runs it keeps the app's data folder, and an app started with another port for its page gets no window
function Stop-InstalledApp {
    $ids = @(Get-InstalledApp | ForEach-Object { $_.ProcessId })
    $ids | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }
    [void](Wait-Until { -not (Get-InstalledApp) -and -not @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" -ErrorAction SilentlyContinue | Where-Object { $ids -contains $_.ParentProcessId }).Count } 20)
}
# The Windows PowerShell processes that the apps with these ids started (Download update runs its script in one)
function Get-AppShells([object[]]$Parents) { @(Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" -ErrorAction SilentlyContinue | Where-Object { $Parents -contains $_.ParentProcessId }) }
# Only the download screens of this test. Cleanup must not touch an unrelated PowerShell.
function Get-DownloadScreens {
    $pattern = '\s-File\s+"' + [regex]::Escape($root) + '\\[^"]+\\ui\\download-ui\.ps1"\s'
    @(Get-CimInstance Win32_Process -Filter "Name = 'powershell.exe'" -ErrorAction SilentlyContinue | Where-Object { "$($_.CommandLine)" -match $pattern })
}
# One of the app's own commands, as its page calls it: what it answered
function Invoke-App([string]$Command, [string]$Arguments = '{}') {
    return Invoke-Page @"
(async () => {
  for (let i = 0; i < 300 && !window.__TAURI__; i++) await new Promise((r) => setTimeout(r, 100));
  try { return JSON.stringify(await window.__TAURI__.core.invoke('$Command', $Arguments)); } catch (e) { return 'ERROR ' + String(e); }
})()
"@ $AppPort '/(index\.html)?$'
}
# An update of the installed kit through the window, as get-kafka.ps1 starts it: Update pressed, and what came of it
function Start-Update([string]$Version) {
    $script:kit = Join-Path $root "front\$Version\KafkaTTS_update"
    $script:exe = Join-Path $kit "app\$exeName"
    New-Code $kit $Version
    $window = Start-Setup '--fast-update'
    if (-not (Wait-Screen 'setup' 60)) { throw "the window of $Version did not open ($($now | ConvertTo-Json -Compress))" }
    [void](Invoke-Page "document.getElementById('install').click()")
    return $window
}

$env:KAFKA_APP_TEST_BROWSER_ARGS = "--remote-debugging-port=$PagePort"
$env:KAFKA_APP_TEST_SETUP_SAYS_NO = $no
try {
    # ---- As an administrator there is no window: the console installer runs ------------------------------------------
    $p = Start-Setup
    Check 'as an administrator no window opens, and the permission is asked for the console installer' ($p.WaitForExit(30000)) 'it did not end'
    Check 'a declined permission ends with 3' ($p.ExitCode -eq 3) "it ended with $($p.ExitCode)"

    # ---- The window cannot be made: the console installer runs, at once ---------------------------------------------
    $env:KAFKA_APP_TEST_SETUP_ELEVATED = '1'
    $env:KAFKA_APP_TEST_SETUP_NO_WINDOW = '1'
    $p = Start-Setup
    Check 'without a window the permission is asked for the console installer, and it ends with its code' ($p.WaitForExit(30000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"
    Check 'the app''s log says why' ("$(Get-Content -LiteralPath $appLog -Tail 5 -ErrorAction SilentlyContinue)" -match 'the console installer runs')
    Remove-Item Env:\KAFKA_APP_TEST_SETUP_NO_WINDOW

    # ---- The Setup screen --------------------------------------------------------------------------------------------
    $p = Start-Setup
    Check 'the window opens on the Setup screen' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    Write-Host "      $($now | ConvertTo-Json -Compress)"
    Check 'it shows the kit''s version' ($now.version -eq '0.14.0') $now.version
    Check 'it says what this PC has: the card, the free space, the game' (@($now.probes).Count -eq 3) ($now.probes -join '; ')
    Check 'it offers the usual folder' ($now.folder -eq (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS')) $now.folder
    Check 'the window is on the screen' (Wait-Until { Test-Shown $p } 10)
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
    [void][KafkaWindows]::Close([uint32]$p.Id, $title)
    Check 'closed as with Alt+F4 on the Setup screen it ends with 3' ($p.WaitForExit(20000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"
    Check 'nothing of it runs on' (Wait-Until { -not (Get-Ours) } 15) (@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; ')
    Check 'nothing was installed' (-not (Test-Path (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS')))

    # ---- A real install: the game runs, and it is cancelled ------------------------------------------------------------
    Write-Host '==== A real install through the window'
    Remove-Item -LiteralPath $no -Force
    [void](Initialize-StandIn)
    $script:kit = Join-Path $root 'full\KafkaTTS_v0.99.0'
    $script:exe = Join-Path $kit "app\$exeName"
    $wheel = 'transformers-5.15.1+koaxia.1-py3-none-any.whl'
    New-FullKit $kit 'v0.99.0' @{} $wheel   # (this one is not among its wheels yet)
    $env:KAFKA_APP_TEST_SKIP_GPU = '1'
    $env:KAFKA_APP_TEST_KIT_CONTENT = Get-KitContent $kit
    $env:KAFKA_APP_TEST_INSTALL_ARGS = "--no-launch --no-voice-test --port $ServerPort --voice-name SetupTestVoice"
    $wow = Join-Path $root 'game\Wow.exe'
    New-Item -ItemType Directory -Force -Path (Split-Path $wow) | Out-Null
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\PING.EXE') $wow
    $game = Start-Process -FilePath $wow -ArgumentList '-n', '900', '127.0.0.1' -PassThru -WindowStyle Hidden
    $p = Start-Setup
    Check 'the window of a whole kit opens' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    [void](Invoke-Page "(() => { const n = document.getElementById('name'); n.value = 'Thrall'; n.dispatchEvent(new Event('input', { bubbles: true })); if (document.getElementById('start').getAttribute('aria-checked') === 'true' || document.getElementById('start').checked) document.getElementById('start').click(); document.getElementById('install').click(); })()")
    Check 'while the game runs it asks to close it' (Wait-Screen 'game' 90) ($now | ConvertTo-Json -Compress)
    Check 'Cancel is offered there' $now.cancel
    Check 'the installer it started has no window of its own' (@(Get-Ours | Where-Object { "$($_.CommandLine)" -match '--install ' } | Where-Object { (Get-Process -Id $_.ProcessId).MainWindowHandle -ne 0 }).Count -eq 0)
    # The player's account may read where it is, and change nothing of it (an administrator's runs this: the list says it)
    $rules = @((Get-Acl -LiteralPath $progress).Access | Where-Object { "$($_.IdentityReference)" -notmatch 'SYSTEM$|Administrators$' -and "$($_.FileSystemRights)" -match 'Write|Modify|FullControl|Delete|Create' })
    Check 'only administrators can write the file it reads' ($rules.Count -eq 0) (Get-Acl -LiteralPath $progress).Sddl
    [void](Invoke-Page "document.getElementById('cancel').click()")
    Check 'Cancel ends it before anything changed' (Wait-Screen 'cancelled' 30) ($now | ConvertTo-Json -Compress)
    Check 'nothing is installed' (-not (Test-Path -LiteralPath $home1) -and -not (Test-Path -LiteralPath $SettingsKey))

    # ---- The game closes, and it stops half way ----------------------------------------------------------------------
    [void](Invoke-Page "document.getElementById('retry').click()")
    Check 'Try again waits for the game again' (Wait-Screen 'game' 90) ($now | ConvertTo-Json -Compress)
    Stop-Process -Id $game.Id -Force
    Check 'it goes on by itself once the game has closed' (Wait-Screen 'installing' 30) ($now | ConvertTo-Json -Compress)
    $stopped = Wait-Screen 'stopped' 600
    Show-Log
    Check 'a package that is missing stops it, and it says so' ($stopped -and $now.line -match 'packages' -and $now.retry) ($now | ConvertTo-Json -Compress)
    Write-Host "      $($now | ConvertTo-Json -Compress)"

    # ---- Try again, and the window closed half way --------------------------------------------------------------------
    Copy-Item -LiteralPath (Join-Path $root $wheel) (Join-Path $kit "wheels\$wheel")
    [void](Invoke-Page "document.getElementById('retry').click()")
    Check 'Try again installs again' (Wait-Until { [void](Wait-Screen 'installing' 5); $now.screen -eq 'installing' -and $now.step -match 'Python' } 300) ($now | ConvertTo-Json -Compress)
    [void][KafkaWindows]::Close([uint32]$p.Id, $title)
    Check 'closing it asks first' (Wait-Until { Invoke-Page "document.getElementById('ask').open" } 15)
    [void](Invoke-Page "document.getElementById('ask-close').click()")
    Check 'then the window goes, and the install carries on' (Wait-Until { -not (Test-Shown $p) } 8)
    Check 'the installer still runs then' (@(Get-Ours | Where-Object { "$($_.CommandLine)" -match '--install ' }).Count -eq 1)
    $ended = $p.WaitForExit(900000)
    Show-Log
    Check 'it ends with 0 when the install is done' ($ended -and $p.ExitCode -eq 0) "ended $ended, code $($p.ExitCode)"
    Check 'the kit is installed' ("$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt') -ErrorAction SilentlyContinue)" -like 'kit-v0.99.0*' -and (Get-Installed $home1 'transformers') -eq '5.15.1+koaxia.1')
    Check 'with the name that was typed' ((Get-RegValue $hkcu 'PlayerName') -eq 'Thrall') (Get-RegValue $hkcu 'PlayerName')
    Check 'and without the logon start that was turned off' (-not (Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue))

    # ---- Once more, to the end ---------------------------------------------------------------------------------------
    $script:kit = Join-Path $root 'fast\KafkaTTS_update'
    $script:exe = Join-Path $kit "app\$exeName"
    New-Code $kit 'v0.99.1'
    $p = Start-Setup '--fast-update'
    Check 'the window fills in the earlier answers' ((Wait-Screen 'setup' 60) -and (Invoke-Page "document.getElementById('name').value") -eq 'Thrall') ($now | ConvertTo-Json -Compress)
    [void](Invoke-Page "document.getElementById('install').click()")
    Check 'it says that it is installed' (Wait-Screen 'done' 300) ($now | ConvertTo-Json -Compress)
    Show-Log
    Check 'the later kit is there' ("$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt'))" -like 'kit-v0.99.1*')
    [void](Invoke-Page "document.getElementById('finish').click()")
    Check 'Finish ends it with 0' ($p.WaitForExit(20000) -and $p.ExitCode -eq 0) "ended $($p.HasExited), code $($p.ExitCode)"
    Check 'the app was not open, and nothing opened it' (-not (Get-InstalledApp)) (@(Get-InstalledApp | ForEach-Object { $_.CommandLine }) -join '; ')

    # ---- The app is open when an update begins: at the end one window is in front ------------------------------------
    Write-Host '==== One window in front at the end'
    $env:KAFKA_APP_TEST_INSTALL_ARGS = "--no-voice-test --port $ServerPort --voice-name SetupTestVoice"   # (the app may open again)
    $env:KAFKA_APP_TEST_GAME_IN_FRONT = $gameFront   # (while that file is there)
    Check 'the installed app opens' (Start-InstalledApp) (@(Get-InstalledApp | ForEach-Object { $_.CommandLine }) -join '; ')
    Write-Host "      in front: $(Get-Front)"
    # A stop after the app was closed (the voice engine is in use): the window is to be read, and stays in front alone
    $held = [IO.File]::Open((Join-Path $home1 'kafka_sapi.dll'), [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    $from = Get-AppLogLength
    try {
        $p = Start-Update 'v0.99.2'
        $stopped = Wait-Screen 'stopped' 300
        Show-Log
        $why = Invoke-Page "document.getElementById('line').textContent + ' ' + document.getElementById('more').textContent"
        Check 'a voice engine in use stops it, after the app was closed' ($stopped -and "$why" -match 'in use' -and -not (Get-InstalledApp)) "$why; $($now | ConvertTo-Json -Compress); $(@(Get-InstalledApp | ForEach-Object { $_.CommandLine }) -join '; ')"
        $blocked = Invoke-Page "window.__TAURI__.core.invoke('setup_open', { what: 'app' }).then(() => '', (e) => String(e))"
        Check 'the hidden Open action cannot start the app from a stop' ("$blocked" -match 'Finish installing') "$blocked"
        Start-Sleep -Seconds 6
        Check 'the window stays to be read, alone: the app is not opened behind it or over it' ((Test-Shown $p) -and -not (Get-InstalledApp)) "shown $(Test-Shown $p); $(@(Get-InstalledApp | ForEach-Object { $_.CommandLine }) -join '; ')"
        # (the player reads it: it is the window in front, as it is on their PC)
        Check 'and can be in front' ((Wait-Until { [KafkaWindows]::ToFront([uint32]$p.Id, $title) } 10) -and [KafkaWindows]::FrontPid() -eq $p.Id) (Get-Front)
    } finally { $held.Dispose() }
    [void](Invoke-Page "document.getElementById('finish').click()")
    $ended = $p.WaitForExit(40000)
    Check 'closed by the player, the window goes with the installer''s code' ($ended -and $p.ExitCode -eq 1) "ended $ended, code $($p.ExitCode)"
    Check 'and the app comes up in its place' (Wait-Until { Test-AppOpen } 60) (@(Get-InstalledApp | ForEach-Object { $_.CommandLine }) -join '; ')
    $how = Get-AppLogSince $from
    Write-Host "      in front: $(Get-Front)"
    Check 'the window opened it and waited for it: the app is the window in front' ($how -match 'Koaxia TTS is in front' -and (Wait-Until { Test-AppInFront } 15)) "$(Get-Front); $how"
    Check 'nothing of the installer is left' (Wait-Until { -not (Get-Ours) } 15) (@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; ')

    # The same update with nothing in its way, and nothing to read at its end: the window goes by itself
    # (the app that window opened heard of the window's port for its page: one opened as the player opens it has its own)
    Stop-InstalledApp
    Check 'the installed app opens again' (Start-InstalledApp)
    $first = @(Get-InstalledApp)[0].ProcessId
    $from = Get-AppLogLength
    $p = Start-Update 'v0.99.3'
    # (the page is ready a moment before the window is shown: wait for the window)
    Check 'the window is in front while it installs' (Wait-Until { [KafkaWindows]::ToFront([uint32]$p.Id, $title) } 10) (Get-Front)
    $ended = $p.WaitForExit(300000)
    Show-Log
    # (what the page shows is asked only of a window that is still there: one that has gone has no page to answer)
    Check 'with nothing to read the window goes by itself when the update is done' ($ended -and $p.ExitCode -eq 0) "ended $ended, code $($p.ExitCode); $(if (-not $ended) { Get-Screen | ConvertTo-Json -Compress })"
    Check 'the update is installed' ("$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt'))" -like 'kit-v0.99.3*')
    Check 'the app that was open was closed, and is open again' ((Wait-Until { Test-AppOpen } 60) -and @(Get-InstalledApp).Count -eq 1 -and @(Get-InstalledApp)[0].ProcessId -ne $first) (@(Get-InstalledApp | ForEach-Object { "$($_.ProcessId) $($_.CommandLine)" }) -join '; ')
    $how = Get-AppLogSince $from
    Write-Host "      in front: $(Get-Front)"
    Check 'it is the window in front, and the only one' ($how -match 'Koaxia TTS is in front' -and (Wait-Until { Test-AppInFront } 15) -and -not (Get-Ours)) "$(Get-Front); $how"
    Check 'the installer left opening it to the window' ("$(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue)" -match 'the installer''s window opens it again' -and "$(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue)" -notmatch 'Opening Koaxia TTS again')

    # The player is back in the game when it ends: the game keeps its place, and the app is by the clock
    Stop-InstalledApp
    Check 'the installed app opens once more' (Start-InstalledApp)
    $from = Get-AppLogLength
    $p = Start-Update 'v0.99.4'
    [IO.File]::WriteAllText($gameFront, '')
    $ended = $p.WaitForExit(300000)
    Check 'with the game in front the window still goes when the update is done' ($ended -and $p.ExitCode -eq 0) "ended $ended, code $($p.ExitCode); $(if (-not $ended) { Get-Screen | ConvertTo-Json -Compress })"
    Check 'the app runs again, by the clock' (Wait-Until { @(Get-InstalledApp).Count -eq 1 } 60) (@(Get-InstalledApp | ForEach-Object { $_.CommandLine }) -join '; ')
    Start-Sleep -Seconds 10
    $how = Get-AppLogSince $from
    Check 'and no window of it opens over the game' (-not (Test-AppOpen) -and $how -match 'World of Warcraft is in front: Koaxia TTS is by the clock' -and $how -notmatch 'Koaxia TTS is in front') $how
    # The game can also take the foreground between starting an exe and the app in the tray hearing about it.
    $from = Get-AppLogLength
    Start-Process -FilePath $installed -WorkingDirectory $home1
    Check 'the app checks again before it shows the window' (Wait-Until { (Get-AppLogSince $from) -match 'leaving the app in the tray' } 30)
    Check 'that second start leaves the game in front too' (-not (Test-AppOpen)) (Get-Front)
    Remove-Item -LiteralPath $gameFront -Force

    # ---- Download update in the app, with the PowerShell installer (the default) -------------------------------------
    Write-Host '==== Download update: no console window, and a stop is said in the app'
    Check 'the installer in PowerShell is the one in use here' (-not (Get-RegValue $hkcu 'InstallerEngine') -and -not (Get-RegValue $SettingsKey 'InstallerEngine'))
    # (the check must be able to see a console window when there is one. Counted on the whole desktop, by the window's
    # kind: whether the console host or Windows Terminal shows a console is this PC's setting, not the product's)
    $consoles = [KafkaWindows]::Consoles()
    $control = Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile', '-Command', 'Start-Sleep -Seconds 20' -PassThru
    $null = $control.Handle
    $seesConsoles = Wait-Until { [KafkaWindows]::Consoles() -gt $consoles } 10
    $withControl = [KafkaWindows]::Consoles()
    Stop-Process -Id $control.Id -Force -ErrorAction SilentlyContinue
    Check 'a PowerShell started the usual way has a console window (what the next check looks for)' ($seesConsoles) "$consoles console window(s) before it, $withControl with it"
    # (its window goes with it: one that went later would hide a new one from the count below)
    if (-not (Wait-Until { [KafkaWindows]::Consoles() -le $consoles } 15)) { Write-Host "note: the console window of that PowerShell stays open ($([KafkaWindows]::Consoles()) now, $consoles before it)" }
    Stop-InstalledApp
    $env:KAFKA_KIT_DIR = Join-Path $root 'no kit yet'   # (where the app looks for the script's progress)
    # This attempt never writes a progress file. Even one with a future timestamp from an earlier attempt
    # (clock adjusted, or a quick retry on a drive with coarse file times) must not hide this script's stop.
    $oldUi = Join-Path $env:KAFKA_KIT_DIR 'ui'
    New-Item -ItemType Directory -Force -Path $oldUi | Out-Null
    $oldProgress = Join-Path $oldUi 'progress.json'
    [IO.File]::WriteAllText($oldProgress, '{"close":true,"current":true}')
    [IO.File]::SetLastWriteTimeUtc($oldProgress, [DateTime]::UtcNow.AddMinutes(15))
    # A stand-in for get-kafka.ps1 that asks what it asks, stops as it stops, and waits for Enter as it does. It is at work
    # until the file named in KAFKA_CHECK_GO is there (2 minutes at most), not for a time a slow runner could outlast
    $env:KAFKA_CHECK_GO = Join-Path $root 'the script may go on'
    $env:KAFKA_APP_TEST_UPDATE_COMMAND = "`$i = 0; while (-not (Test-Path -LiteralPath `$env:KAFKA_CHECK_GO) -and `$i -lt 600) { Start-Sleep -Milliseconds 200; `$i++ }; `$a = Read-Host '  Go on without that drive? (y/n)'; Write-Host ('  answer=[' + `$a + ']'); Write-Host '  STOPPED: the test stop'; Write-Host '  Do this: nothing at all.'; Write-Host ''; try { Read-Host '  Press Enter to close this window' | Out-Null } catch { }"
    Check 'the app opens' (Start-InstalledApp)
    $appIds = @(Get-InstalledApp | ForEach-Object { $_.ProcessId })
    $consoles = [KafkaWindows]::Consoles()
    $said = Invoke-App 'download_update'
    Check 'the button starts the script' ("$said" -match '"window":true') "$said"
    $shell = $null
    $runs = Wait-Until { $script:shell = @(Get-AppShells $appIds) | Select-Object -First 1; [bool]$script:shell } 10
    Check 'Windows PowerShell runs it' ($runs)
    if ($runs) {
        Start-Sleep -Seconds 3
        $consolesNow = [KafkaWindows]::Consoles()
        $own = Get-ConsoleWindows $shell.ProcessId
        Check 'with no console window, and no other window of its own' ($consolesNow -le $consoles -and $own -eq 0) "console windows: $consoles before the button, $consolesNow now; $own window(s) of its own: $($shell.CommandLine)"
        $during = Invoke-App 'update_progress'
        Check 'the banner hears that it is at work even with an earlier result on disk' ("$during" -match '"label":"Working"' -and "$during" -match '"failed":false') "$during"
        $info = Invoke-App 'update_info'
        Check 'and a page made again would go on with it' ("$info" -match '"updating":\{"window":true') "$info"
        Check 'a second press starts no second one' ("$(Invoke-App 'download_update')" -eq "$said" -and @(Get-CimInstance Win32_Process | Where-Object { $_.Name -eq 'powershell.exe' -and $_.ParentProcessId -eq $shell.ParentProcessId }).Count -eq 1)
    }
    # (only now may the stand-in go on: every check above met it at work)
    [IO.File]::WriteAllText($env:KAFKA_CHECK_GO, '')
    if ($runs) { Check 'what it asks gets an end of input, not a wait: it ends by itself' (Wait-Until { -not (Get-Process -Id $shell.ProcessId -ErrorAction SilentlyContinue) } 60) }
    $after = ''
    $over = Wait-Until { $script:after = Invoke-App 'update_progress'; "$after" -match '"failed":true' } 30
    Check 'the banner says why it stopped, in the script''s own words' ($over -and "$after" -match '"error":"the test stop Do this: nothing at all\."') "$after"
    Check 'and the app runs nothing any more' ("$(Invoke-App 'update_info')" -match '"updating":null') "$(Invoke-App 'update_info')"
    $wrote = "$(Get-Content -LiteralPath $consoleLog -Raw -ErrorAction SilentlyContinue)"
    Check 'what it wrote is kept, the empty answer too' ($wrote -match 'answer=\[\]' -and $wrote -match 'STOPPED: the test stop') $wrote

    # A stand-in that starts a download and a window by the same arguments as get-kafka.ps1. Wait for the checks
    # before closing it, even when the CI runner is slow. Give the script a finite lifetime if a check fails.
    Stop-InstalledApp
    $env:KAFKA_KIT_DIR = Join-Path $root 'closed kit'
    $ui = Join-Path $env:KAFKA_KIT_DIR 'ui'
    New-Item -ItemType Directory -Force -Path $ui | Out-Null
    Remove-Item -LiteralPath $env:KAFKA_CHECK_GO -Force
    [IO.File]::WriteAllText((Join-Path $ui 'download-ui.ps1'), @'
param([string]$StateFile, [int]$OwnerPid)
for ($i = 0; $i -lt 600; $i++) {
    if (Test-Path -LiteralPath $env:KAFKA_CHECK_GO) { Start-Sleep -Seconds 3; exit 0 }
    Start-Sleep -Milliseconds 200
}
exit 1
'@
    )
    $env:KAFKA_APP_TEST_UPDATE_COMMAND = @'
$ui = Join-Path $env:KAFKA_KIT_DIR 'ui'
$file = Join-Path $ui 'progress.json'
[IO.File]::WriteAllText($file, (@{ stage = 2; pct = 20 } | ConvertTo-Json -Compress))
Start-Process -FilePath (Join-Path $env:SystemRoot 'System32\ping.exe') -ArgumentList '-n', '300', '127.0.0.1' -WindowStyle Hidden
$quote = [char]34
Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -WindowStyle Hidden -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ([string]$quote + (Join-Path $ui 'download-ui.ps1') + $quote), '-StateFile', ([string]$quote + $file + $quote), '-OwnerPid', ([string]$PID)
Start-Sleep -Seconds 300
Write-Host '  STOPPED: nobody ended it'
'@
    Check 'the app opens for a download that is stopped' (Start-InstalledApp)
    $appIds = @(Get-InstalledApp | ForEach-Object { $_.ProcessId })
    $said = Invoke-App 'download_update'
    $shell = $null
    $runs = Wait-Until { $script:shell = @(Get-AppShells $appIds) | Select-Object -First 1; [bool]$script:shell } 10
    Check 'a script with a download window runs' ($runs) "$said"
    if ($runs) {
        $ping = $null
        $has = Wait-Until { $script:ping = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($shell.ProcessId)" -ErrorAction SilentlyContinue | Where-Object { $_.Name -eq 'ping.exe' }) | Select-Object -First 1; [bool]$script:ping } 15
        $during = Invoke-App 'update_progress'
        Check 'it downloads, and has started a program of its own' ($has -and "$during" -match '"label":"Downloading"') "$during"
        Check 'its download screen is a child of this script' (Wait-Until { @(Get-DownloadScreens | Where-Object { $_.ParentProcessId -eq $shell.ProcessId }).Count -eq 1 } 30)
        [IO.File]::WriteAllText($env:KAFKA_CHECK_GO, '')
        $ended = Wait-Until { -not (Get-Process -Id $shell.ProcessId -ErrorAction SilentlyContinue) } 60
        Check 'its download window closes, and the script is ended' ($ended)
        if ($has) { Check 'with what it had started' (Wait-Until { -not (Get-Process -Id $ping.ProcessId -ErrorAction SilentlyContinue) } 15) }
        $over = Wait-Until { $script:after = Invoke-App 'update_progress'; "$after" -match '"failed":true' } 30
        Check 'the banner says that the window was closed, and that nothing is lost' ($over -and "$after" -match '"error":"The download window was closed\. What it has is kept for the next try\."') "$after"
        Check 'and the app runs nothing any more' ("$(Invoke-App 'update_info')" -match '"updating":null')
    }

    # get-kafka.ps1 itself, run that way. Not offline: only its question about the release goes to an address that does not
    # answer. Before it asks, it fetches its download screen from main over the network and opens it (Start-DownloadHud),
    # as in switches_checks.ps1: main's download-ui.ps1, in a PowerShell of its own, which closes when the script has gone
    Stop-InstalledApp
    $env:KAFKA_KIT_DIR = Join-Path $root 'hidden kit'
    $getKafka = (Join-Path $repo 'get-kafka.ps1') -replace "'", "''"
    $env:KAFKA_APP_TEST_UPDATE_COMMAND = "`$env:KAFKA_KIT_PAUSE = '1'; `$env:KAFKA_KIT_TEST = '1'; `$env:KAFKA_KIT_API = 'http://127.0.0.1:9'; & '$getKafka'"
    Check 'the app opens again' (Start-InstalledApp)
    $appIds = @(Get-InstalledApp | ForEach-Object { $_.ProcessId })
    $said = Invoke-App 'download_update'
    $over = Wait-Until { $script:after = Invoke-App 'update_progress'; "$after" -match '"failed":true' } 240
    $wrote = "$(Get-Content -LiteralPath $consoleLog -Raw -ErrorAction SilentlyContinue)"
    Write-Host (($wrote -replace "$([char]27)\[[0-9;]*m", '') -split "`n" | ForEach-Object { "  | $_" } | Out-String)
    Check 'get-kafka.ps1 without a console stops in words, and the banner has them' ("$said" -match '"window":true' -and $over -and "$after" -match '"error":"[^"]{12,}' -and "$after" -notmatch 'RawUI|IsInputRedirected|handle is invalid') "$said $after"
    Check 'it wrote its stop where the app reads it' ($wrote -match 'STOPPED: ') ''
    Check 'and did not wait for the Enter nobody can press' (Wait-Until { @(Get-AppShells $appIds).Count -eq 0 } 30)
    # (its download screen sees that within a moment and closes: nothing of it is left when the kit comes off below)
    if (-not (Wait-Until { -not (Get-DownloadScreens) } 30)) { Write-Host 'note: the download screen of that run is still open' }
    Stop-InstalledApp
    $r = Invoke-Exe (Join-Path $home1 $exeName) @('--uninstall', '--yes')
    Check 'and it comes off again' ($r.Code -eq 0 -and -not (Test-Path -LiteralPath $home1)) "exit $($r.Code) $($r.Said)"
} catch {
    Check 'the run' $false "$_ $($_.ScriptStackTrace)"
} finally {
    Remove-WindowProbe
    Get-Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    if ($game) { Stop-Process -Id $game.Id -Force -ErrorAction SilentlyContinue }
    if ($control -and -not $control.HasExited) { Stop-Process -Id $control.Id -Force -ErrorAction SilentlyContinue }
    # The installed app, with a script it started without a window that still waits, and that script's download screen
    @(Get-AppShells @(Get-InstalledApp | ForEach-Object { $_.ProcessId })) + @(Get-DownloadScreens) | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Stop-InstalledApp
    foreach ($t in $TaskName, $TrayTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $home1) {
        @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { "$($_.ExecutablePath)" -like "$home1\*" }) | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Remove-Folder $home1
        Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($null -ne $savedName) { Set-ItemProperty -LiteralPath $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty -LiteralPath $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
    Remove-Folder $root
    if ($failed) { Get-Content -LiteralPath $appLog -Tail 40 -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  | $_" } }
    'KAFKA_APP_TEST_BROWSER_ARGS', 'KAFKA_APP_TEST_SETUP_SAYS_NO', 'KAFKA_APP_TEST_SETUP_ELEVATED', 'KAFKA_APP_TEST_SETUP_NO_WINDOW', 'KAFKA_APP_TEST_SKIP_GPU', 'KAFKA_APP_TEST_KIT_CONTENT', 'KAFKA_APP_TEST_INSTALL_ARGS', 'KAFKA_APP_TEST_GAME_IN_FRONT', 'KAFKA_APP_TEST_UPDATE_COMMAND', 'KAFKA_KIT_DIR', 'KAFKA_CHECK_GO' | ForEach-Object { Remove-Item "Env:\$_" -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
'the installer''s window: every check passed'
