<#
.SYNOPSIS
  The app's lifecycle on Windows CI, against a stub server (kafka_server.py here), with no kit installed:
    1. Opening the app clears the quit flag and starts the server on the base interpreter as the venv, in one
       process; a second start sets the show event and ends; a second start with --minimized shows nothing.
       1b. Once opened (shown again after the WM_CLOSE step), the window's weight shown, hidden to the tray and minimised: WebView2 CPU and memory,
       and, while it cannot be seen, no frame requests and no host calls from the page (C8 measures it).
    2. The installer's exit event closes the app without leaving the flag (the server is left running).
    3. Quit (from the page, through quit_app) leaves the flag and no server process, nor the server's child.
    4. Ending the exe however it ends (killed) ends the server it started and that server's child (the job,
       nested with the supervisor's own KillWithMe job).
    5. A server the app did not start is adopted: Quit ends it by its command line.
  The port and the three server values come from KAFKA_APP_TEST_* (core/src/launch.rs); %LOCALAPPDATA% is a
  scratch folder, so app.log and app-quit.flag are the test's own. Quit is asked of the page through the
  WebView2 DevTools port, which the app opens for a test (KAFKA_APP_TEST_BROWSER_ARGS).
.PARAMETER Exe
  The built true_kafka_tts.exe.
#>
[CmdletBinding()]
param([Parameter(Mandatory = $true)] [string]$Exe)

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$stub = Join-Path $here 'kafka_server.py'
$work = Join-Path ([IO.Path]::GetTempPath()) "kafka-lifecycle-$PID"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$info = Join-Path $work 'stub.json'

function Get-FreePort {
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $l.Start()
    try { return $l.LocalEndpoint.Port } finally { $l.Stop() }
}

function Wait-Until([scriptblock]$Test, [int]$Seconds, [string]$What) {
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) {
        if (& $Test) { return }
        Start-Sleep -Milliseconds 250
    }
    throw "timed out after $Seconds s: $What"
}

function Assert-True([bool]$Condition, [string]$What) {
    if (-not $Condition) { throw "failed: $What" }
    Write-Host "ok: $What"
}

function Get-ServerProcesses {
    @(Get-CimInstance Win32_Process -Filter "Name LIKE 'python%'" | Where-Object { "$($_.CommandLine)" -like '*kafka_server.py*' })
}

function Test-Alive([int]$ProcessId) { [bool](Get-Process -Id $ProcessId -ErrorAction SilentlyContinue) }

function Get-AppProcesses { @(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe }) }

# The app's own WebView2 browser processes (the window's page and the tray menu's).
function Get-WebViews([int]$AppId) {
    @(Get-CimInstance Win32_Process -Filter "Name = 'msedgewebview2.exe'" | Where-Object { $_.ParentProcessId -eq $AppId })
}

# Whether the app's window is on screen (what the player sees, not what the app thinks): a visible top-level
# window of the process with the window's title. (Not MainWindowHandle: the event loop's own helper window is
# a zero-size window Windows counts as visible.)
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class KafkaWindows {
    delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    static IntPtr Find(uint pid, string title) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, lparam) => {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner != pid || !IsWindowVisible(hwnd)) { return true; }
            var text = new StringBuilder(256);
            GetWindowText(hwnd, text, text.Capacity);
            if (text.ToString() == title) { found = hwnd; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static bool Shown(uint pid, string title) { return Find(pid, title) != IntPtr.Zero; }
    // What the X button and Alt+F4 send: WM_CLOSE.
    public static bool Close(uint pid, string title) {
        IntPtr hwnd = Find(pid, title);
        return hwnd != IntPtr.Zero && PostMessage(hwnd, 0x0010, IntPtr.Zero, IntPtr.Zero);
    }
}
'@
function Test-WindowShown([int]$AppId) { [KafkaWindows]::Shown([uint32]$AppId, 'True Kafka TTS by TJX') }
function Close-Window([int]$AppId) { [KafkaWindows]::Close([uint32]$AppId, 'True Kafka TTS by TJX') }

# The app's speak mode processes (the exe started with --speak for one line).
function Get-SpeakChildren([int]$AppId) {
    @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $AppId" | Where-Object { $_.CommandLine -match '--speak' })
}

function Read-Log { if (Test-Path -LiteralPath $appLog) { Get-Content -LiteralPath $appLog -Raw } else { '' } }

function Test-Health {
    try { (Invoke-RestMethod -Uri "http://127.0.0.1:$port/health" -TimeoutSec 2).state -eq 'ready' } catch { $false }
}

# Whether a page's URL is that page of the app: the main window's page is served at the root
# (http://tauri.localhost/), so "index.html" also matches the bare root.
function Test-PageUrl([string]$Url, [string]$Page) {
    $path = ([Uri]$Url).AbsolutePath.TrimStart('/')
    return ($path -eq $Page) -or ($Page -eq 'index.html' -and $path -eq '')
}

# Runs JavaScript in one of the app's pages through the DevTools protocol; returns the value (or $null when
# the app ended before it answered, as Quit does).
function Invoke-Page([string]$Page, [string]$Expression) {
    $target = $null
    $script:targets = @()
    $script:listError = ''
    try {
        Wait-Until {
            try {
                $script:targets = @(Invoke-RestMethod -Uri "http://127.0.0.1:$cdpPort/json/list" -TimeoutSec 2)
                $script:target = $script:targets | Where-Object { $_.type -eq 'page' -and (Test-PageUrl $_.url $Page) } | Select-Object -First 1
                [bool]$script:target
            } catch { $script:listError = $_.Exception.Message; $false }
        } 60 "the DevTools target $Page"
    } catch {
        # What there was instead: the targets, the last error, and the app's WebView2 processes.
        Write-Host "DevTools targets: $($script:targets | ConvertTo-Json -Compress -Depth 3)"
        Write-Host "last DevTools error: $script:listError"
        foreach ($app in @(Get-AppProcesses)) {
            Write-Host "WebView2 processes of $($app.Id): $(@(Get-WebViews $app.Id).Count)"
        }
        throw
    }
    $target = $script:target
    $ws = [Net.WebSockets.ClientWebSocket]::new()
    $none = [Threading.CancellationToken]::None
    # [void]: in PowerShell 7 GetResult() returns a VoidTaskResult, which would join the function's output.
    [void]$ws.ConnectAsync([Uri]$target.webSocketDebuggerUrl, $none).GetAwaiter().GetResult()
    $msg = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Expression; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Compress -Depth 6
    $bytes = [Text.Encoding]::UTF8.GetBytes($msg)
    [void]$ws.SendAsync([ArraySegment[byte]]::new($bytes), [Net.WebSockets.WebSocketMessageType]::Text, $true, $none).GetAwaiter().GetResult()
    $buf = [byte[]]::new(1MB)
    try {
        while ($true) {
            $text = ''
            do {
                $r = $ws.ReceiveAsync([ArraySegment[byte]]::new($buf), $none).GetAwaiter().GetResult()
                $text += [Text.Encoding]::UTF8.GetString($buf, 0, $r.Count)
            } while (-not $r.EndOfMessage -and $r.MessageType -ne [Net.WebSockets.WebSocketMessageType]::Close)
            if ($r.MessageType -eq [Net.WebSockets.WebSocketMessageType]::Close) { return $null }
            $reply = $text | ConvertFrom-Json
            if ($reply.id -eq 1) {
                if ($reply.result.exceptionDetails) { throw "page error: $($reply.result.exceptionDetails.exception.description)" }
                return $reply.result.result.value
            }
        }
    } catch [Net.WebSockets.WebSocketException] {
        return $null
    } finally {
        $ws.Dispose()
    }
}

# Every WebView2 process's CPU (percent of the machine) over $Seconds, and their memory at the end (the runner
# runs no other WebView2).
function Measure-WebViews([int]$Seconds) {
    $sum = { (@(Get-Process -Name msedgewebview2 -ErrorAction SilentlyContinue) | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum }
    $before = & $sum
    Start-Sleep -Seconds $Seconds
    $views = @(Get-Process -Name msedgewebview2 -ErrorAction SilentlyContinue)
    return [pscustomobject]@{
        Cpu     = 100.0 * ((& $sum) - $before) / $Seconds / [Environment]::ProcessorCount
        Count   = $views.Count
        WorkMB  = ($views | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB
        PrivMB  = ($views | Measure-Object -Property PrivateMemorySize64 -Sum).Sum / 1MB
    }
}

# What the page says about itself, and how often it asked for a frame or called the host since the counters
# were last reset (Reset-PageCounters wraps requestAnimationFrame and the Tauri invoke once).
$pageProbe = @'
(() => {
  const ipc = performance.getEntriesByType('resource').filter((e) => /^https?:\/\/ipc\.localhost\//.test(e.name));
  const names = [...new Set(ipc.map((e) => decodeURIComponent(e.name.replace(/^https?:\/\/ipc\.localhost\//, '').split('?')[0])))];
  return JSON.stringify({
    visibility: document.visibilityState,
    asleep: document.body.classList.contains('is-asleep'),
    focus: document.activeElement ? (document.activeElement.id || document.activeElement.tagName) : '',
    canvases: document.querySelectorAll('canvas').length,
    heapMB: performance.memory ? Math.round(performance.memory.usedJSHeapSize / 1048576) : -1,
    counting: Boolean(window.__c8 && window.requestAnimationFrame === window.__c8.raf),
    frames: window.__c8 ? window.__c8.frames : -1,
    calls: ipc.length,
    callNames: names.join(',')
  });
})()
'@
# Frame requests: requestAnimationFrame wrapped once. Host calls: every command is a request to ipc.localhost
# (Tauri's IPC on Windows), which the page's resource timing lists; nothing of Tauri's needs wrapping (its
# globals are read-only).
$pageReset = @'
(() => {
  if (!window.__c8) {
    const c = window.__c8 = { frames: 0 };
    const raf = window.requestAnimationFrame.bind(window);
    c.raf = (f) => { c.frames++; return raf(f); };
    window.requestAnimationFrame = c.raf;
    performance.setResourceTimingBufferSize(10000);
  }
  window.__c8.frames = 0;
  performance.clearResourceTimings();
  return true;
})()
'@
function Get-PageProbe { (Invoke-Page 'index.html' $pageProbe) | ConvertFrom-Json }

function Start-App([string[]]$Arguments = @()) {
    if (Test-Path -LiteralPath $info) { Remove-Item -LiteralPath $info -Force }
    if ($Arguments.Count) { $p = Start-Process -FilePath $Exe -ArgumentList $Arguments -PassThru } else { $p = Start-Process -FilePath $Exe -PassThru }
    $null = $p.Handle   # keeps the exit code readable
    return $p
}

function Wait-Stub {
    Wait-Until { (Test-Path -LiteralPath $info) -and (Test-Health) } 90 'the stub server answers'
    return (Get-Content -LiteralPath $info -Raw | ConvertFrom-Json)
}

function Stop-Leftovers {
    foreach ($p in @(Get-AppProcesses)) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    foreach ($p in @(Get-ServerProcesses)) { Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue }
    foreach ($p in @(Get-CimInstance Win32_Process -Filter "Name LIKE 'python%'" | Where-Object { "$($_.CommandLine)" -like '*time.sleep(900)*' })) {
        Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
    }
}

# ---- The scratch kit: a venv for the base-interpreter start, the test values, a scratch %LOCALAPPDATA% ----
$venv = Join-Path $work 'venv'
python -m venv $venv
if ($LASTEXITCODE -ne 0) { throw 'python -m venv failed' }
$venvPythonw = Join-Path $venv 'Scripts\pythonw.exe'
$home_ = ((Get-Content -LiteralPath (Join-Path $venv 'pyvenv.cfg')) | Where-Object { $_ -match '^\s*home\s*=' } | Select-Object -First 1) -replace '^\s*home\s*=\s*', ''
$basePythonw = Join-Path $home_.Trim() 'pythonw.exe'
Assert-True (Test-Path -LiteralPath $basePythonw) "the venv's base interpreter is there ($basePythonw)"

$port = Get-FreePort
$cdpPort = Get-FreePort
$env:LOCALAPPDATA = Join-Path $work 'localappdata'
$dataDir = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null
$appLog = Join-Path $dataDir 'app.log'
$flag = Join-Path $dataDir 'app-quit.flag'
$env:KAFKA_APP_TEST_PORT = "$port"
$env:KAFKA_APP_TEST_SERVER_PYTHONW = $venvPythonw
$env:KAFKA_APP_TEST_SERVER_ARGS = "`"$stub`" --port $port --info `"$info`""
$env:KAFKA_APP_TEST_SERVER_DIR = $here
# The DevTools port, through the app's own WebView2 options (the WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS variable
# is not applied over them). The hero stage runs live: the test also shows the shown window's cost.
$env:KAFKA_APP_TEST_BROWSER_ARGS = "--remote-debugging-port=$cdpPort"
Write-Host "exe $Exe, stub port $port, DevTools port $cdpPort, data $dataDir"

$failed = $false
try {
    # ---- 1. One app; opening it clears the flag and starts the server on the base interpreter ----
    Set-Content -LiteralPath $flag -Value 'quit before'
    $started = Get-Date
    $a = Start-App @('--minimized')
    $s = Wait-Stub
    Write-Host ("measure: the server answered {0:N1} s after the app started" -f ((Get-Date) - $started).TotalSeconds)
    Assert-True (-not (Test-Path -LiteralPath $flag)) 'opening the app clears the quit flag'
    $log = Read-Log
    Assert-True ($log -match 'True Kafka TTS opened in the tray') 'app.log: opened in the tray'
    Assert-True ($log -match 'starting the server \(the app opened\): direct') 'app.log: the server started directly'
    Assert-True ($s.prefix -eq $venv) "the server runs as the venv (sys.prefix $($s.prefix))"
    Write-Host "stub: $($s | ConvertTo-Json -Compress)"
    # CPython reads __PYVENV_LAUNCHER__ at start (and takes it out of the environment): sys.executable is it.
    Assert-True ($s.executable -eq $venvPythonw) "sys.executable is the venv pythonw ($($s.executable))"
    $servers = @(Get-ServerProcesses)
    Assert-True ($servers.Count -eq 1) "one server process, not the venv launcher and its child ($($servers.Count))"
    Assert-True ($servers[0].ExecutablePath -eq $basePythonw) "the server's process is the base pythonw ($($servers[0].ExecutablePath))"
    Assert-True ([bool]$s.child_in_job) "the server's child is in the server's own job (KillWithMe)"
    Assert-True (-not (Test-WindowShown $a.Id)) 'started minimized: no window on screen'
    Assert-True (@(Get-WebViews $a.Id).Count -eq 0) 'started minimized: no WebView2 at all until the app is opened'

    # Lightweight in the tray: the host's own CPU over 20 s while hidden (only the health watchdog runs).
    Start-Sleep -Seconds 5
    $p = Get-Process -Id $a.Id
    $cpu0 = $p.TotalProcessorTime
    Start-Sleep -Seconds 20
    $p.Refresh()
    $cpuPct = 100.0 * ($p.TotalProcessorTime - $cpu0).TotalSeconds / 20 / [Environment]::ProcessorCount
    $webviews = @(Get-WebViews $a.Id)
    Write-Host ("measure: hidden in the tray, the exe used {0:N2}% CPU over 20 s, working set {1:N0} MB, private {2:N0} MB; {3} WebView2 browser process(es)" -f $cpuPct, ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB), $webviews.Count)
    Assert-True ($cpuPct -lt 1.0) "the exe is idle in the tray ($([math]::Round($cpuPct, 2))% CPU)"

    $b = Start-App @('--minimized')
    Assert-True ($b.WaitForExit(20000)) 'a second start with --minimized ends'
    Start-Sleep -Seconds 3
    Assert-True (-not (Test-WindowShown $a.Id)) 'a second start with --minimized shows nothing'
    $b = Start-App
    Assert-True ($b.WaitForExit(20000)) 'a second start ends'
    Assert-True ($b.ExitCode -eq 0) "a second start exits 0 ($($b.ExitCode))"
    Wait-Until { (Read-Log) -match 'showing the window \(the app was started again\)' } 10 'the first app shows its window'
    Wait-Until { Test-WindowShown $a.Id } 30 'the window is on screen'
    # The cost of the shown window: every WebView2 process's CPU over 10 s (the runner runs no other WebView2).
    Start-Sleep -Seconds 3
    $cpu = { (@(Get-Process -Name msedgewebview2 -ErrorAction SilentlyContinue) | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum }
    $before = & $cpu
    Start-Sleep -Seconds 10
    $viewPct = 100.0 * ((& $cpu) - $before) / 10 / [Environment]::ProcessorCount
    Write-Host ("measure: shown, the WebView2 processes used {0:N1}% CPU over 10 s (the hero stage live)" -f $viewPct)
    Wait-Until { (Invoke-Page 'index.html' "window.__TAURI__.core.invoke('app_visibility')") -eq 'shown' } 10 'the page is told it is shown'
    Write-Host 'ok: a second start shows the first window'
    # The tray menu's words, from the host's last poll (every 3.5 s).
    Wait-Until {
        $raw = Invoke-Page 'index.html' "window.__TAURI__.core.invoke('tray_state').then(v => JSON.stringify(v), e => 'ERROR ' + String(e))"
        try { $tray = $raw | ConvertFrom-Json } catch { Write-Host "tray_state answered: $raw"; throw }
        @($tray.items).Count -eq 8 -and $tray.items[2].label -eq 'Restart server' -and $tray.header -like 'TRUE KAFKA TTS*'
    } 15 'the tray menu has its 8 items and says Restart server'
    Write-Host 'ok: the tray menu reads as the WPF one'
    Assert-True (@(Get-AppProcesses).Count -eq 1) 'one app process'
    # The taskbar icon follows the server's state: the stub is ready, so the made window wears the green ring.
    Wait-Until { (Read-Log) -match 'window icon: green' } 15 'app.log: the window icon turned green'
    Write-Host 'ok: the window icon is the green ring'

    # X (WM_CLOSE) while a line is spoken: the window hides to the tray and the line stops with it.
    $line = 'This is a long line for the lifecycle test, long enough that it is still being spoken when the window is closed. ' * 4
    $spoke = Invoke-Page 'index.html' "window.__TAURI__.core.invoke('speak', {text: $(ConvertTo-Json $line)}).then(v => JSON.stringify(v), e => 'ERROR ' + String(e))"
    Write-Host "speak answered: $spoke"
    Assert-True ($spoke -notlike 'ERROR*') 'the speak command starts a line'
    Start-Sleep -Milliseconds 500
    $speaking = @(Get-SpeakChildren $a.Id)
    Assert-True (Close-Window $a.Id) 'WM_CLOSE is sent to the window'
    Wait-Until { -not (Test-WindowShown $a.Id) } 10 'WM_CLOSE hides the window'
    Assert-True (@(Get-AppProcesses).Count -eq 1) 'WM_CLOSE leaves the app running in the tray'
    if ($speaking.Count -gt 0) {
        Wait-Until { @(Get-SpeakChildren $a.Id).Count -eq 0 } 10 'the --speak process ends with the hidden window'
        Assert-True ((Read-Log) -match 'hiding the window: the line being spoken was stopped') 'app.log: the line was stopped on hide'
        Write-Host 'ok: closing the window stopped the line being spoken'
    } else {
        # No sound device on the runner: the speak mode ends at once, so there is no line left to stop.
        Write-Host 'NOT TESTED: the --speak process had already ended before WM_CLOSE (no sound device?); the stop on hide was not shown'
    }

    # ---- 1b. The weight once the window has been opened: shown, hidden to the tray, minimised (C8) ----
    # Owner, lightweight: nothing moves or polls while the window cannot be seen, one WebGL context. The
    # composer keeps the keyboard focus while hidden (a blinking caret): measured with it focused, then not.
    # The step before hid the window to the tray (WM_CLOSE): shown again first, as a player opens it.
    $show = [Threading.EventWaitHandle]::OpenExisting('Local\KafkaTTS-App-Show')
    [void]$show.Set()
    Wait-Until { Test-WindowShown $a.Id } 15 'the show event shows the window again'
    Wait-Until { (Invoke-Page 'index.html' "window.__TAURI__.core.invoke('app_visibility')") -eq 'shown' } 10 'the host says it is shown'
    Start-Sleep -Seconds 5
    $host_ = Invoke-Page 'index.html' "window.__TAURI__.core.invoke('app_visibility')"
    $before = Get-PageProbe
    Write-Host ("measure: shown, the host says {0}; the page says {1}, asleep {2}" -f $host_, $before.visibility, $before.asleep)
    Assert-True (-not $before.asleep) "shown: the page is awake (the host says $host_, the document says $($before.visibility))"
    [void](Invoke-Page 'index.html' $pageReset)
    $m = Measure-WebViews 10
    $pg = Get-PageProbe
    Write-Host ("measure: shown, WebView2 {0:N2}% CPU over 10 s, {1} process(es), working set {2:N0} MB, private {3:N0} MB; page heap {4} MB, {5} canvas(es), {6} frame requests, {7} host calls ({8})" -f $m.Cpu, $m.Count, $m.WorkMB, $m.PrivMB, $pg.heapMB, $pg.canvases, $pg.frames, $pg.calls, $pg.callNames)
    Assert-True ($pg.counting) 'the frame counter is in place'
    Assert-True ($pg.calls -gt 0) "shown: the page's status poll calls the host, so the counter counts ($($pg.calls): $($pg.callNames))"
    $p = Get-Process -Id $a.Id
    Write-Host ("measure: shown, the exe's working set {0:N0} MB, private {1:N0} MB" -f ($p.WorkingSet64 / 1MB), ($p.PrivateMemorySize64 / 1MB))

    [void](Invoke-Page 'index.html' "(() => { const box = document.getElementById('speak-input'); if (box) box.focus(); return document.activeElement ? document.activeElement.id : ''; })()")
    [void](Invoke-Page 'index.html' "window.__TAURI__.core.invoke('hide_to_tray')")
    Wait-Until { -not (Test-WindowShown $a.Id) } 10 'X hides the window to the tray'
    Wait-Until { (Get-PageProbe).asleep } 10 'the page sleeps while hidden'
    Start-Sleep -Seconds 3
    [void](Invoke-Page 'index.html' $pageReset)
    $m = Measure-WebViews 20
    $pg = Get-PageProbe
    Write-Host ("measure: hidden to the tray, composer focused ({0}), WebView2 {1:N2}% CPU over 20 s, working set {2:N0} MB, private {3:N0} MB; page {4}, {5} frame requests, {6} host calls ({7})" -f $pg.focus, $m.Cpu, $m.WorkMB, $m.PrivMB, $pg.visibility, $pg.frames, $pg.calls, $pg.callNames)
    Assert-True ($pg.frames -le 0) "hidden: the page asks for no frames ($($pg.frames))"
    Assert-True ($pg.calls -eq 0) "hidden: the page calls nothing on the host ($($pg.calls): $($pg.callNames))"
    Assert-True ($m.Cpu -lt 1.0) "hidden: WebView2 is idle ($([math]::Round($m.Cpu, 2))% CPU)"
    $focusedCpu = $m.Cpu

    [void](Invoke-Page 'index.html' "(() => { if (document.activeElement) document.activeElement.blur(); return true; })()")
    Start-Sleep -Seconds 2
    $m = Measure-WebViews 20
    Write-Host ("measure: hidden to the tray, nothing focused, WebView2 {0:N2}% CPU over 20 s (focused: {1:N2}%)" -f $m.Cpu, $focusedCpu)

    [void]$show.Set()
    Wait-Until { Test-WindowShown $a.Id } 15 'the show event shows the window again'
    Wait-Until { -not (Get-PageProbe).asleep } 10 'the page wakes when shown'
    [void](Invoke-Page 'index.html' "window.__TAURI__.window.getCurrentWindow().minimize().then(() => true)")
    Wait-Until { (Get-PageProbe).asleep } 10 'the page sleeps while minimised'
    Start-Sleep -Seconds 3
    [void](Invoke-Page 'index.html' $pageReset)
    $m = Measure-WebViews 20
    $pg = Get-PageProbe
    Write-Host ("measure: minimised, WebView2 {0:N2}% CPU over 20 s, working set {1:N0} MB; page {2}, {3} frame requests, {4} host calls ({5})" -f $m.Cpu, $m.WorkMB, $pg.visibility, $pg.frames, $pg.calls, $pg.callNames)
    Assert-True ($pg.frames -le 0) "minimised: the page asks for no frames ($($pg.frames))"
    Assert-True ($pg.calls -eq 0) "minimised: the page calls nothing on the host ($($pg.calls): $($pg.callNames))"
    Assert-True ($m.Cpu -lt 1.0) "minimised: WebView2 is idle ($([math]::Round($m.Cpu, 2))% CPU)"
    [void]$show.Set()
    $show.Dispose()
    Wait-Until { Test-WindowShown $a.Id } 15 'the show event restores the minimised window'

    # ---- 2. The installer's exit event: closes, no flag, the server left to the installer ----
    $exit = [Threading.EventWaitHandle]::OpenExisting('Local\KafkaTTS-App-Exit')
    [void]$exit.Set()
    $exit.Dispose()
    Assert-True ($a.WaitForExit(20000)) 'the exit event closes the app'
    Assert-True ($a.ExitCode -eq 0) "it exits 0 ($($a.ExitCode))"
    Assert-True (-not (Test-Path -LiteralPath $flag)) 'the exit event leaves no quit flag'
    Assert-True ((Read-Log) -match 'closing for the installer') 'app.log: closing for the installer'
    # A job that still ended its processes on close would do so a moment after the app is gone.
    Start-Sleep -Seconds 3
    Assert-True ((Test-Alive $s.pid) -and (Test-Health)) 'the server is left running (and answering) for the installer'
    Stop-Leftovers

    # ---- 3. Quit: the flag, and no server nor its child ----
    $a = Start-App
    $s = Wait-Stub
    $answer = Invoke-Page 'index.html' "window.__TAURI__.core.invoke('quit_app').then(v => JSON.stringify(v))"
    if ($answer) { Assert-True (($answer | ConvertFrom-Json).asked -eq $false) 'no WoW: Quit does not ask' }
    Assert-True ($a.WaitForExit(30000)) 'Quit ends the app'
    Assert-True (Test-Path -LiteralPath $flag) 'Quit leaves the quit flag'
    Assert-True (@(Get-ServerProcesses).Count -eq 0) 'Quit leaves no server process'
    Wait-Until { -not (Test-Alive $s.child) } 10 "the server's child ends with it"
    Assert-True ((Read-Log) -match 'quit: done \(0 server processes left\)') 'app.log: quit done, 0 left'

    # ---- 4. Killing the exe ends the server it started, and the server's child (nested jobs) ----
    $a = Start-App @('--minimized')
    $s = Wait-Stub
    Assert-True (-not (Test-Path -LiteralPath $flag)) 'opening the app after Quit clears the flag'
    Stop-Process -Id $a.Id -Force
    Wait-Until { -not (Test-Alive $s.pid) } 15 'the server ends with the killed app (its job)'
    Wait-Until { -not (Test-Alive $s.child) } 15 "the server's child ends too (nested jobs)"
    Write-Host 'ok: killing the exe leaves no server and no child'
    Assert-True (@(Get-ServerProcesses).Count -eq 0) 'no server process is left'

    # ---- 5. A server the app did not start is adopted, and Quit ends it by its command line ----
    if (Test-Path -LiteralPath $info) { Remove-Item -LiteralPath $info -Force }
    $own = Start-Process -FilePath $venvPythonw -ArgumentList @("`"$stub`"", '--port', "$port", '--info', "`"$info`"") -WorkingDirectory $here -PassThru
    $s = Wait-Stub
    $starts = ([regex]::Matches((Read-Log), 'starting the server')).Count
    $opens = ([regex]::Matches((Read-Log), 'True Kafka TTS opened')).Count
    $a = Start-App
    Wait-Until { ([regex]::Matches((Read-Log), 'True Kafka TTS opened')).Count -gt $opens } 30 'the app opened'
    Start-Sleep -Seconds 8
    Assert-True (([regex]::Matches((Read-Log), 'starting the server')).Count -eq $starts) 'a running server is not started again (adopted)'
    $null = Invoke-Page 'index.html' "window.__TAURI__.core.invoke('quit_app').then(v => JSON.stringify(v))"
    Assert-True ($a.WaitForExit(30000)) 'Quit ends the app'
    Wait-Until { @(Get-ServerProcesses).Count -eq 0 } 15 'Quit ends the adopted server by its command line'
    Write-Host 'ok: the adopted server was ended'
    Write-Host "`nall lifecycle checks passed"
} catch {
    $failed = $true
    Write-Host "::error::$($_.Exception.Message)"
    throw
} finally {
    if ($failed) {
        Write-Host "---- app.log ----"
        Write-Host (Read-Log)
    }
    Stop-Leftovers
}
