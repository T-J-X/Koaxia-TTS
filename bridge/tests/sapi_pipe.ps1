<#
.SYNOPSIS
  Pipe mode end to end on Windows, as a player's PC has it: the bridge DLL the kit ships, as a real SAPI
  voice, through the app's exe as the server (--server), over this user's pipe (\\.\pipe\KafkaTTS-<SID>),
  switched on by the real registry values (Transport = pipe and ServerEngine = rust under
  HKCU\SOFTWARE\KafkaTTS). No test hooks. The model is the stub (a test tone).

  This is the check that was missing when Alpha 0.13.2 to 0.13.4 shipped a DLL from before the pipe: the
  bridge and the server were each tested against a stand-in for the other, and never the files players get.

  Needs administrator rights (sapi_common.ps1). It uses the pipe's real name, so no TTS server may serve it
  already: quit the app first on a PC that has it. The two registry values and an installed voice's class are
  put back afterwards.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File bridge\tests\sapi_pipe.ps1 -Dll bridge\dist\kafka_sapi.dll -Exe "C:\Program Files\Koaxia TTS\Koaxia TTS.exe"
#>
param(
    [Parameter(Mandatory)] [string]$Dll,
    [Parameter(Mandatory)] [string]$Exe,
    [string]$Python = 'python',
    [int]$Port = 41798
)
$ErrorActionPreference = 'Stop'
$Root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$Dll = (Resolve-Path $Dll).Path
$Exe = (Resolve-Path $Exe).Path
$Work = Join-Path ([IO.Path]::GetTempPath()) "kafka_pipe_$PID"
New-Item -ItemType Directory -Force -Path $Work | Out-Null
. (Join-Path $PSScriptRoot 'sapi_common.ps1')

$ServerLog = Join-Path $Work 'server.log'
$BridgeLog = Join-Path $Work 'bridge.log'
$Url = "http://127.0.0.1:$Port"
$env:NUMBA_CACHE_DIR = Join-Path $Work 'numba'

# Another program (a second WoW) that has the server's pipe open.
function Connect-Other {
    $client = New-Object IO.Pipes.NamedPipeClientStream('.', $PipeName, [IO.Pipes.PipeDirection]::InOut)
    $client.Connect(5000)
    return $client
}

# The server as the app starts it: its own exe with --server and the install's server command. -Launcher: as the voice
# and the scheduled task start it, with kafka_server.py, which hands over to the exe beside the server folder; this
# checkout has none there, as a kit whose exe is missing or blocked.
function Start-Server([switch]$Launcher) {
    $pythonExe = (Get-Command $Python).Source
    $command = @("`"$Root\server\kafka_server.py`"", '--stub', '--stub-speed', '10', '--port', $Port, '--log', "`"$ServerLog`"",
        '--piper', "`"$Root\piper\en_US-kafka-medium.onnx`"")
    $p = if ($Launcher) { Start-Process -FilePath $pythonExe -PassThru -WindowStyle Hidden -ArgumentList $command }
    else { Start-Process -FilePath $Exe -PassThru -WindowStyle Hidden -ArgumentList (@('--server', '--python', "`"$pythonExe`"") + $command) }
    $script:server = $p   # at once: the end of the run stops it also when it never gets ready
    $null = $p.Handle   # keeps the exit code readable after the process ends
    $until = (Get-Date).AddSeconds(60)
    while ((Get-Date) -lt $until) {
        if ($p.HasExited) { throw "the server ended with exit code $($p.ExitCode)" }
        try { if ((Invoke-RestMethod "$Url/health" -TimeoutSec 2).state -eq 'ready') { return } } catch { }
        Start-Sleep -Milliseconds 200
    }
    throw 'the server was not ready in 60 s'
}
function Stop-Server {
    if ($script:server) { Stop-Process -Id $script:server.Id -Force -ErrorAction SilentlyContinue; $null = $script:server.WaitForExit(10000) }
    $script:server = $null
}
function Get-LinesSaid { [int](Invoke-RestMethod "$Url/health" -TimeoutSec 3).lines_by_voice.qwen }
# Ask for the running worker, then check the arguments Worker::start gave it. Log text can
# change between models and a previous worker may have left its port in the log.
function Get-WorkerPort {
    $workerId = [int](Invoke-RestMethod "$Url/health" -TimeoutSec 3).worker.pid
    if ($workerId -le 0) { throw 'the ready server reported no worker pid' }
    $worker = Get-CimInstance Win32_Process -Filter "ProcessId = $workerId"
    if (-not $worker -or $worker.ParentProcessId -ne $script:server.Id) {
        throw "worker $workerId is no longer a child of this server"
    }
    if ($worker.CommandLine -notmatch '\s--port\s+([0-9]{1,5})\s+--parent-pid\s+([0-9]+)\s*$') {
        throw "worker $workerId has no launch port and parent pid"
    }
    $workerPort = [int]$Matches[1]
    if ($workerPort -lt 1 -or $workerPort -gt 65535 -or $Matches[2] -ne [string]$script:server.Id) {
        throw "worker $workerId has an invalid launch port or parent pid"
    }
    return $workerPort
}
# The HTTP status of a request over TCP, to the server's port or another one.
function Get-TcpStatus([string]$method, [string]$route, [int]$to = $Port) {
    try {
        $more = if ($method -eq 'POST') { @{ Body = '{}'; ContentType = 'application/json' } } else { @{} }
        return [int](Invoke-WebRequest -Uri "http://127.0.0.1:$to$route" -Method $method -UseBasicParsing -TimeoutSec 5 @more).StatusCode
    } catch [Net.WebException] {
        if ($_.Exception.Response) { return [int]$_.Exception.Response.StatusCode }
        throw
    }
}
# One line, checked against the stub's length for it (14 characters a second).
function Test-Line([string]$name, [string]$text) {
    Try-Check $name {
        $s, $ms = Speak-ToFile $text
        $want = $text.Length / 14.0
        Check $name ([Math]::Abs($s - $want) -lt $want * 0.25) ("{0:N2} s of audio (expected ~{1:N2}) in {2} ms" -f $s, $want, $ms)
    }
}

if (Test-PipeThere) { throw "a TTS server already serves \\.\pipe\${PipeName}: quit the app (tray icon, Quit) and run this again" }
$before = @{ Transport = (Get-Setting 'Transport'); ServerEngine = (Get-Setting 'ServerEngine') }
$server = $null
try {
    # Not signed: SAPI does not ask for it (WoW does; sapi_smoke.ps1 covers it), and signing would take away the
    # certificate an installed voice needs.
    Register-TestVoice $Dll
    Set-Setting 'ServerEngine' 'rust'
    Set-Setting 'Transport' 'pipe'
    Start-Server

    Check 'the server serves the pipe' ((Test-PipeThere) -and (Get-Content $ServerLog -Raw) -match "serving \\\\\.\\pipe\\$PipeName for this user") (@(Get-Content $ServerLog | Where-Object { $_ -match 'pipe' }) -join ' | ')
    Try-Check 'TCP answers only GET /health' {
        $got = @((Get-TcpStatus 'GET' '/health'), (Get-TcpStatus 'GET' '/models'), (Get-TcpStatus 'POST' '/speak'), (Get-TcpStatus 'POST' '/unload'))
        Check 'TCP answers only GET /health' (($got -join ',') -eq '200,403,403,403') "GET /health, GET /models, POST /speak, POST /unload: $($got -join ', ')"
    }

    # The model worker behind the server has a port of its own, which every account on the PC can reach as well.
    Try-Check 'the model worker answers only its server' {
        $workerPort = Get-WorkerPort
        $got = @((Get-TcpStatus 'GET' '/health' $workerPort), (Get-TcpStatus 'POST' '/speak' $workerPort), (Get-TcpStatus 'POST' '/unload' $workerPort))
        Check 'the model worker answers only its server' (($got -join ',') -eq '403,403,403') "GET /health, POST /speak, POST /unload on port ${workerPort}: $($got -join ', ')"
    }

    # No fallback voice is set: a line that did not go over the pipe would be silent.
    Test-Line 'a line goes over the pipe' 'Hello there, this is the Kafka voice over the pipe.'
    Test-Line 'and the next one' 'A second line, from the same program.'
    $log = Get-Content $BridgeLog -Raw
    Check 'the bridge says so' ($log -match 'loaded into' -and $log -match 'is open: runs go over it' -and $log -notmatch 'server unavailable') (@(Get-Content $BridgeLog) -join ' | ')
    Try-Check 'the server counted both' { $n = Get-LinesSaid; Check 'the server counted both' ($n -eq 2) "$n lines by the model" }

    # A skip hangs the pipe up; the line after it gets a new one and is whole. The line would take the model about 5 s:
    # the count is read after that, or it would say 2 also of a server that had not noticed.
    Try-Check 'a skipped line' {
        $voice, $stream = New-TestVoice (Join-Path $Work 'skipped.wav')
        try {
            [void]$voice.Speak(('This is a long line that is skipped before it ends. ' * 12), 1)   # async
            Start-Sleep -Milliseconds 400
            $started = Get-Date
            [void]$voice.Speak('', 3)   # async, and purge what is being said
            $done = $voice.WaitUntilDone(5000)
            $ms = [int]((Get-Date) - $started).TotalMilliseconds
        } finally { $stream.Close() }
        Start-Sleep -Seconds 6
        $n = Get-LinesSaid
        Check 'a skipped line stops at once and is not counted as said' ($done -and $ms -lt 1500 -and $n -eq 2) "stopped in $ms ms; $n lines by the model"
    }
    Test-Line 'the line after a skip is whole' 'This line comes right after a skipped one.'

    # WoW stays open while the app restarts the server: the bridge keeps its end of the pipe to the old one, and so does
    # $other. The new server must come up all the same, and the next line find it.
    $other = $null
    Try-Check 'the server restarts while programs hold its pipe' {
        $script:other = Connect-Other
        Stop-Server
        $gone = -not (Test-PipeThere)
        Start-Server
        Check 'the server restarts while programs hold its pipe' ($gone -and (Test-PipeThere)) "no server had it in between: $gone; pid $($script:server.Id)"
    }
    if ($other) { $other.Dispose() }
    Test-Line 'the first line after a restart' 'The server was restarted, and this line finds it.'

    # Test Kafka Voice, in a program of its own.
    Try-Check 'Test Kafka Voice in pipe mode' {
        $ErrorActionPreference = 'Continue'
        $out = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\test-voice.ps1') `
            -Voice $VoiceName -NoPlay -Text 'Hello there, this is really Kafka.' 2>&1 | ForEach-Object { "$_" }) -join ' '
        Check 'Test Kafka Voice in pipe mode' ($LASTEXITCODE -eq 0 -and $out -match 'RESULT: KAFKA spoke') "exit $LASTEXITCODE : $out"
    }

    # The server is gone, and a program of another account has its port: it hears nothing. Port 135 stands for it:
    # on every PC a Windows service listens there, which runs as an account of its own.
    Try-Check 'no line goes to another account''s server' {
        Stop-Server
        Set-ItemProperty $TokenKey -Name 'ServerPort' -Value 135 -Type DWord
        try { $s, $ms = Speak-ToFile 'Nobody else may read this line.' }
        finally { Set-ItemProperty $TokenKey -Name 'ServerPort' -Value $Port -Type DWord }
        $last = @(Get-Content $BridgeLog)[-1]
        Check 'no line goes to another account''s server' ($s -lt 0.05 -and $ms -lt 2000 -and $last -match 'the server on port 135 is not this user''s') ("{0:N2} s of audio in {1} ms: {2}" -f $s, $ms, $last)
    }

    # The exe is missing, or an antivirus holds it: the launcher runs the Python server, which has no pipe. This program
    # has met the pipe, and speaks through this user's server on the port all the same; also while $other still holds its
    # end of the pipe whose server has gone.
    $other = $null
    Try-Check 'the server is back' { Start-Server }
    Test-Line 'the server is back: over its pipe' 'She is back, and this goes over the pipe.'
    $from = @(Get-Content $BridgeLog).Count
    Try-Check 'without the exe the Python server steps in' {
        $script:other = Connect-Other
        Stop-Server
        Start-Server -Launcher
        Check 'without the exe the Python server steps in' (-not (Test-PipeThere) -and (Get-Content $ServerLog -Raw) -match 'is not in the kit: running the Python supervisor') (@(Get-Content $ServerLog | Where-Object { $_ -match 'supervisor' })[-1])
    }
    Test-Line 'a line goes to this user''s server on the port' 'The Python server says this line instead.'
    Test-Line 'and the next one does too' 'It says this one as well.'
    if ($other) { $other.Dispose() }
    $why = @(Get-Content $BridgeLog | Select-Object -Skip $from | Where-Object { $_ -match 'until it opens runs go over port' })
    Check 'the bridge says why, once' ($why.Count -eq 1) ($why -join ' | ')
    Try-Check 'with the exe back the pipe is used again' {
        Stop-Server
        Start-Server
    }
    Test-Line 'with the exe back the pipe is used again' 'And this one goes over the pipe again.'
    Check 'the bridge says that too' (@(Get-Content $BridgeLog)[-2] -match 'is open: runs go over it') (@(Get-Content $BridgeLog)[-2, -1] -join ' | ')
    Stop-Server

    # Back to HTTP. This program has met the pipe and still holds its end of it, as WoW does that was open meanwhile: its
    # next line finds nobody there, lets go of it and goes over the port, to this user's server. (Up to Alpha 0.13.5 it
    # went to the backup voice until WoW was started again.) A program started after the change never looks for a pipe.
    Try-Check 'switched back while this program runs' {
        Set-Setting 'Transport' 'http'
        Start-Server
    }
    Test-Line 'switched back while this program runs: it goes over the port' 'The pipe was switched off, and I still speak.'
    Try-Check 'back to http' {
        $code = Get-TcpStatus 'GET' '/models'
        $ErrorActionPreference = 'Continue'
        $out = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\test-voice.ps1') `
            -Voice $VoiceName -NoPlay -Text 'Back on the port, as before.' 2>&1 | ForEach-Object { "$_" }) -join ' '
        Check 'back to http: the port serves everything, and a new program speaks over it' ($code -eq 200 -and -not (Test-PipeThere) -and $out -match 'RESULT: KAFKA spoke') "GET /models $code : $out"
    }
} finally {
    Stop-Server
    foreach ($name in $before.Keys) { Set-Setting $name $before[$name] }
    Unregister-TestVoice
    Write-Host '--- bridge.log ---'
    Get-Content $BridgeLog -ErrorAction SilentlyContinue | Write-Host
    Write-Host '--- server.log ---'
    Get-Content $ServerLog -ErrorAction SilentlyContinue | Select-Object -Last 40 | Write-Host
}

if ($failures.Count) { Write-Host "FAILED: $($failures -join ', ')"; exit 1 }
Write-Host 'all pipe mode checks passed'
