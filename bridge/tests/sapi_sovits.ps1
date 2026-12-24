<#
.SYNOPSIS
  A line from SAPI to GPT-SoVITS and back, as WoW will have it: the bridge DLL the kit ships, this user's pipe, the
  app's exe as the server, and the same exe as the process that speaks (--voice-worker, app/shell/src/sovits.rs).

  -Exe is a build with the test-hooks feature: until the app lists voice folders, only that has the voice in its list.
  onnxruntime.dll is beside it, as in an install. Needs administrator rights and no other TTS server, as sapi_pipe.ps1.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File bridge\tests\sapi_sovits.ps1 -Dll bridge\dist\kafka_sapi.dll -Exe C:\test\true_kafka_tts.exe -Voice C:\test\sovits-onnx
#>
param(
    [Parameter(Mandatory)] [string]$Dll,
    [Parameter(Mandatory)] [string]$Exe,
    [Parameter(Mandatory)] [string]$Voice,
    [int]$Port = 41797
)
$ErrorActionPreference = 'Stop'
$Root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$Dll = (Resolve-Path $Dll).Path
$Exe = (Resolve-Path $Exe).Path
$Voice = (Resolve-Path $Voice).Path
$Work = Join-Path ([IO.Path]::GetTempPath()) "kafka_sovits_$PID"
New-Item -ItemType Directory -Force -Path $Work | Out-Null
. (Join-Path $PSScriptRoot 'sapi_common.ps1')

$ServerLog = Join-Path $Work 'server.log'
$Url = "http://127.0.0.1:$Port"
function Get-Health { Invoke-RestMethod "$Url/health" -TimeoutSec 3 }

if (Test-PipeThere) { throw "a TTS server already serves \\.\pipe\${PipeName}: quit the app (tray icon, Quit) and run this again" }
$before = @{ Transport = (Get-Setting 'Transport'); ServerEngine = (Get-Setting 'ServerEngine') }
$server = $null
try {
    Register-TestVoice $Dll
    Set-ItemProperty $TokenKey -Name 'FirstAudioMs' -Value 6000 -Type DWord   # as install.ps1 sets it
    Set-Setting 'ServerEngine' 'rust'
    Set-Setting 'Transport' 'pipe'
    [IO.File]::WriteAllText("$Work\active-model.json", '{"model_id": "sovits-v2pro"}')
    $env:LOCALAPPDATA = $Work   # nothing of an install is read or written
    $env:KAFKA_TTS_TEST_VOICE = $Voice
    $env:ORT_DYLIB_PATH = 'C:\nowhere\onnxruntime.dll'   # not to be looked at
    $started = Get-Date
    $server = Start-Process -FilePath $Exe -PassThru -WindowStyle Hidden -ArgumentList @('--server', '--python', "`"$PSHOME\powershell.exe`"",
        "`"$Root\server\kafka_server.py`"", '--port', $Port, '--log', "`"$ServerLog`"", '--checkpoint', "`"$Voice`"")
    $null = $server.Handle
    $health = $null
    while (((Get-Date) - $started).TotalSeconds -lt 240) {
        if ($server.HasExited) { throw "the server ended with exit code $($server.ExitCode)" }
        try { $health = Get-Health } catch { }
        if ($health.state -in 'ready', 'error') { break }
        Start-Sleep -Milliseconds 500
    }
    Check 'the voice is ready' ($health.state -eq 'ready' -and $health.backend -match '^sovits-v2pro \((CPU|DirectML)\)$') ("{0} after {1:N0} s: {2} {3}" -f $health.state, ((Get-Date) - $started).TotalSeconds, $health.backend, $health.error)
    $onCard = $health.backend -match 'DirectML'
    Check 'why it is not on a card' ($onCard -or $health.worker.status -match 'DirectML') "worker.status: $($health.worker.status)"

    Try-Check 'the process that speaks' {
        $child = Get-Process -Id $health.worker.pid
        Check 'it is the same exe' ($child.Path -eq $Exe) "pid $($child.Id), $($child.WorkingSet64 / 1MB -as [int]) MB"
        $want = if ($onCard) { 'AboveNormal' } else { 'Normal' }
        Check 'its priority' ("$($child.PriorityClass)" -eq $want) "$($child.PriorityClass), expected $want; its server has $($server.PriorityClass)"
        # Windows has an onnxruntime.dll of its own in System32.
        $loaded = @($child.Modules | Where-Object { $_.ModuleName -match '^onnxruntime' } | ForEach-Object { $_.FileName })
        Check 'ONNX Runtime comes from beside the exe' ($loaded.Count -ge 1 -and -not ($loaded | Where-Object { (Split-Path $_) -ne (Split-Path $Exe) })) ($loaded -join ', ')
    }

    foreach ($line in 'Hello there, this line goes all the way.', 'A second one. It has two sentences, and both are heard.') {
        Try-Check $line {
            $s, $ms = Speak-ToFile $line
            Check "a line: $line" ($s -gt $line.Length / 30.0 -and $s -lt $line.Length / 6.0) ("{0:N2} s of audio in {1} ms" -f $s, $ms)
        }
    }
    Try-Check 'the voice said them, not the backup' {
        $by = (Get-Health).lines_by_voice
        Check 'the voice said them, not the backup' ($by.qwen -eq 2 -and $by.piper -eq 0) "$($by.qwen) by the voice, $($by.piper) by the backup"
    }
    # The bridge's own log says whether they went over the pipe.
    Check 'over the pipe' ((Get-Content (Join-Path $Work 'bridge.log') -Raw) -match 'is open: runs go over it') ''

    Try-Check 'a skipped line' {
        $sapi, $stream = New-TestVoice (Join-Path $Work 'skipped.wav')
        try {
            [void]$sapi.Speak(('This is a long line that nobody waits for, ' * 6), 1)   # async; one sentence
            Start-Sleep -Milliseconds 700
            [void]$sapi.Speak('', 3)   # async, and purge what is being said
            $done = $sapi.WaitUntilDone(5000)
        } finally { $stream.Close() }
        $at = Get-Date
        while (-not ($log = Select-String -Path "$Work\qwen.log" -Pattern 'stopped by the client after') -and ((Get-Date) - $at).TotalSeconds -lt 10) { Start-Sleep -Milliseconds 100 }
        Check 'a skipped line stops in the voice too' ($done -and $log) "$($log.Line)"
        $s, $ms = Speak-ToFile 'And the next line is whole.'
        Check 'and the next line is whole' ($s -gt 0.9) ("{0:N2} s of audio in {1} ms" -f $s, $ms)
    }

    $child = $health.worker.pid
    Stop-Process -Id $server.Id -Force
    $null = $server.WaitForExit(10000)
    $at = Get-Date
    while (($there = Get-Process -Id $child -ErrorAction SilentlyContinue) -and ((Get-Date) - $at).TotalSeconds -lt 10) { Start-Sleep -Milliseconds 200 }
    Check 'the voice ends with its server' (-not $there) "pid $child"
} finally {
    if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
    foreach ($name in $before.Keys) { Set-Setting $name $before[$name] }
    Unregister-TestVoice
    foreach ($log in Get-ChildItem $Work -Recurse -Filter *.log) {
        Write-Host "--- $($log.Name) ---"
        Get-Content $log.FullName -ErrorAction SilentlyContinue | Select-Object -Last 40 | Write-Host
    }
}

if ($failures.Count) { Write-Host "FAILED: $($failures -join ', ')"; exit 1 }
Write-Host 'all checks passed: SAPI, the pipe, the server, GPT-SoVITS and back'
