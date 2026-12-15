<#
.SYNOPSIS
  End-to-end check on Windows: the built DLL as a real SAPI voice, speaking through the server in
  --stub mode (a test tone, no model), the way WoW does. Registers the COM class and a test voice
  under HKLM exactly as install.ps1 does (SAPI lists no per-user voices, and elevated programs
  ignore per-user COM classes), and removes them afterwards, restoring an installed voice's class
  if there was one. Needs administrator rights. Used by CI; also handy on a dev PC.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File bridge\tests\sapi_smoke.ps1 -Dll bridge\target\release\kafka_sapi.dll
#>
param(
    [Parameter(Mandatory)] [string]$Dll,
    [string]$Python = 'python',
    [int]$Port = 41799
)
$ErrorActionPreference = 'Stop'
$Root = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$Dll = (Resolve-Path $Dll).Path
. (Join-Path $Root 'install\common.ps1')   # the installer's signing, tried here too
$Clsid = '{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}'
$ClassKey = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid"
$TokenKey = 'HKLM:\SOFTWARE\Microsoft\Speech\Voices\Tokens\KafkaTTS_Smoke'
$VoiceName = 'Kafka Smoke Test'
$Work = Join-Path ([IO.Path]::GetTempPath()) "kafka_smoke_$PID"
New-Item -ItemType Directory -Force -Path $Work | Out-Null
$env:KAFKA_TTS_LOG_DIR = $Work   # the DLL logs here (it runs in this process)
$failures = @()

function Check([string]$name, [bool]$ok, [string]$detail) {
    $mark = if ($ok) { 'ok  ' } else { 'FAIL' }
    Write-Host ("[{0}] {1}: {2}" -f $mark, $name, $detail)
    if (-not $ok) { $script:failures += $name }
}

function Start-Stub {
    $log = Join-Path $Work 'server.log'
    $p = Start-Process -FilePath $Python -PassThru -WindowStyle Hidden -ArgumentList @(
        "`"$Root\server\kafka_server.py`"", '--stub', '--stub-speed', '10', '--port', $Port, '--log', "`"$log`"")
    for ($i = 0; $i -lt 100; $i++) {
        try { if ((Invoke-RestMethod "http://127.0.0.1:$Port/health" -TimeoutSec 2).state -eq 'ready') { return $p } } catch { }
        Start-Sleep -Milliseconds 200
    }
    throw "the stub server did not start (log: $log)"
}

# Speaks $text into a 24 kHz WAV; returns @(seconds of audio, milliseconds taken).
function Speak-ToFile([string]$text, [int]$flags = 0, [int]$rate = 0, [int]$volume = 100) {
    $wav = Join-Path $Work ("line_{0}.wav" -f [guid]::NewGuid().ToString('N'))
    $voice = New-Object -ComObject SAPI.SpVoice
    $token = $null
    foreach ($t in $voice.GetVoices()) { if ($t.GetDescription() -eq $VoiceName) { $token = $t } }
    if (-not $token) { throw "SAPI does not list the voice '$VoiceName'" }
    $voice.Voice = $token
    $voice.Rate = $rate
    $voice.Volume = $volume
    $format = New-Object -ComObject SAPI.SpAudioFormat
    $format.Type = 26  # SAFT24kHz16BitMono
    $stream = New-Object -ComObject SAPI.SpFileStream
    $stream.Format = $format
    $stream.Open($wav, 3)
    $voice.AudioOutputStream = $stream
    $started = Get-Date
    try {
        [void]$voice.Speak($text, $flags)
    } finally {
        $stream.Close()
    }
    $ms = [int]((Get-Date) - $started).TotalMilliseconds
    $seconds = ((Get-Item $wav).Length - 44) / 48000.0
    return @($seconds, $ms)
}

# Runs one check; an exception fails that check (with its message) instead of the whole run.
function Try-Check([string]$name, [scriptblock]$body) {
    try { & $body } catch { Check $name $false "threw: $($_.Exception.Message)" }
}

$fallback = $null
foreach ($key in 'TTS_MS_EN-US_ZIRA_11.0', 'TTS_MS_EN-US_DAVID_11.0', 'TTS_MS_EN-GB_HAZEL_11.0') {
    if (Test-Path "HKLM:\SOFTWARE\Microsoft\Speech\Voices\Tokens\$key") {
        $fallback = "HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Voices\Tokens\$key"; break
    }
}

$server = $null
# Sign a copy of the DLL and a helper script as the installer does (WoW loads only signed engines).
$signedDll = Join-Path $Work 'kafka_sapi.dll'
$signedScript = Join-Path $Work 'test-voice.ps1'
Copy-Item -LiteralPath $Dll -Destination $signedDll
Copy-Item -LiteralPath (Join-Path $Root 'install\test-voice.ps1') -Destination $signedScript
$thumbprint = Protect-BridgeDll -Path $signedDll -AdditionalPaths @($signedScript)
$unsignedDll = $Dll
Check 'signed and trusted (DLL + script)' ((Get-AuthenticodeSignature -LiteralPath $signedDll).Status -eq 'Valid' -and (Get-AuthenticodeSignature -LiteralPath $signedScript).Status -eq 'Valid') "certificate $thumbprint"
$keyLeft = @(Get-ChildItem Cert:\CurrentUser\My, Cert:\LocalMachine\My | Where-Object { $_.Thumbprint -eq $thumbprint }).Count
Check 'signing key deleted' ($keyLeft -eq 0) 'no private key left to sign anything else with'
$Dll = $signedDll
$installedDll = (Get-ItemProperty "$ClassKey\InprocServer32" -ErrorAction SilentlyContinue).'(default)'
try {
    if (-not (Test-Path "$ClassKey\InprocServer32")) { New-Item "$ClassKey\InprocServer32" -Force | Out-Null }
    Set-ItemProperty "$ClassKey\InprocServer32" -Name '(default)' -Value $Dll
    Set-ItemProperty "$ClassKey\InprocServer32" -Name 'ThreadingModel' -Value 'Both'
    New-Item "$TokenKey\Attributes" -Force | Out-Null
    Set-ItemProperty $TokenKey -Name '(default)' -Value $VoiceName
    Set-ItemProperty $TokenKey -Name 'CLSID' -Value $Clsid
    Set-ItemProperty $TokenKey -Name 'ServerPort' -Value $Port -Type DWord
    Set-ItemProperty $TokenKey -Name 'FirstAudioMs' -Value 3000 -Type DWord
    Set-ItemProperty "$TokenKey\Attributes" -Name 'Name' -Value $VoiceName
    Set-ItemProperty "$TokenKey\Attributes" -Name 'Language' -Value '409'
    foreach ($pair in @(@('Gender', 'Female'), @('Age', 'Adult'), @('Vendor', 'Spoken Players'))) {   # as install.ps1 sets them
        Set-ItemProperty "$TokenKey\Attributes" -Name $pair[0] -Value $pair[1]
    }

    # What the installer, Kafka Doctor and the tray check (common.ps1): all pass for this voice ...
    $checks = @(Get-VoiceChecks -TokenKey 'KafkaTTS_Smoke' -WineKey 'HKCU:\Software\KafkaTTS_SmokeWine')
    $bad = @($checks | Where-Object { $_.Level -ne 'ok' } | ForEach-Object { "$($_.Name): $($_.Detail)" })
    Check 'voice checks pass (signed, trusted, registered for 64-bit, listed)' ($checks.Count -ge 6 -and $bad.Count -eq 0) (($checks | ForEach-Object { "$($_.Level) $($_.Name)" }) -join '; ')
    # ... and each catches what it is for: the unsigned DLL, a voice not registered, the Wine key.
    Set-ItemProperty "$ClassKey\InprocServer32" -Name '(default)' -Value $unsignedDll
    $c = @(Get-VoiceChecks -TokenKey 'KafkaTTS_Smoke' -WineKey 'HKCU:\Software\KafkaTTS_SmokeWine' | Where-Object { $_.Name -like 'voice engine signed*' })
    Check 'voice checks: an unsigned engine is a problem' ($c.Count -eq 1 -and $c[0].Level -eq 'problem' -and $c[0].Detail -match 'NotSigned') "$($c.Detail)"
    Set-ItemProperty "$ClassKey\InprocServer32" -Name '(default)' -Value $Dll
    $c = @(Get-VoiceChecks -TokenKey 'KafkaTTS_NotThere' -WineKey 'HKCU:\Software\KafkaTTS_SmokeWine' | Where-Object { $_.Level -eq 'problem' })
    Check 'voice checks: a voice that is not registered is a problem' (@($c | Where-Object { $_.Name -like 'voice registered*' }).Count -eq 1 -and @($c | Where-Object { $_.Name -eq 'Windows lists the voice' }).Count -eq 1) (($c | ForEach-Object Name) -join '; ')
    New-Item -Path 'HKCU:\Software\KafkaTTS_SmokeWine' -Force | Out-Null
    $c = @(Get-VoiceChecks -TokenKey 'KafkaTTS_Smoke' -WineKey 'HKCU:\Software\KafkaTTS_SmokeWine' | Where-Object { $_.Level -eq 'problem' })
    Remove-Item -Path 'HKCU:\Software\KafkaTTS_SmokeWine' -Force
    Check 'voice checks: the Wine key is a problem' ($c.Count -eq 1 -and $c[0].Name -like 'WoW may list*') (($c | ForEach-Object Name) -join '; ')
    $json = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\tray-helper.ps1') -Action Checks -TokenKey KafkaTTS_Smoke) -join ''
    $fromHelper = @(($json | ConvertFrom-Json) | ForEach-Object { $_ })   # PowerShell 5.1 does not unroll a JSON array
    Check "tray-helper.ps1 gives the tray the same checks" ($fromHelper.Count -eq $checks.Count -and @($fromHelper | Where-Object { $_.level -ne 'ok' }).Count -le 1) $json

    $server = Start-Stub
    $text = 'Hello Louis, this is the Kafka voice through SAPI.'
    $expected = ('Hello Louie, this is the Kafka voice through SAPI.').Length / 14.0

    Try-Check 'speaks' {
        $s, $ms = Speak-ToFile $text
        $script:normal = $s
        Check 'speaks' ([Math]::Abs($s - $expected) -lt $expected * 0.25) ("{0:N2} s of audio (expected ~{1:N2}) in {2} ms" -f $s, $expected, $ms)
    }
    Try-Check 'rate 10 is faster' {
        $s, $ms = Speak-ToFile $text 0 10
        Check 'rate 10 is faster' ($s -gt 0.2 -and $s -lt $expected * 0.55) ("{0:N2} s" -f $s)
    }
    Try-Check 'speaker code is not read out' {
        $s, $ms = Speak-ToFile '{sp:2} Short line.'
        Check 'speaker code is not read out' ($s -gt 0.2 -and $s -lt 1.5) ("{0:N2} s" -f $s)
    }
    Try-Check 'group map line is silent' {
        $s, $ms = Speak-ToFile '<bookmark mark="spmap:1:1:1:Anna=Kafka Smoke Test,0,0,100,1"/> ' 8
        Check 'group map line is silent' ($s -lt 0.05) ("{0:N2} s" -f $s)
    }
    Try-Check 'muted member is silent' {
        $s, $ms = Speak-ToFile '<bookmark mark="spwho:Anna"/>This member is muted.' 8
        Check 'muted member is silent' ($s -lt 0.05) ("{0:N2} s" -f $s)
    }
    Try-Check 'volume 0 says nothing' {
        $s, $ms = Speak-ToFile 'Warm up line.' 0 0 0
        Check 'volume 0 says nothing' ($s -lt 0.05) ("{0:N2} s in {1} ms" -f $s, $ms)
    }

    Stop-Process -Id $server.Id -Force
    $server = $null
    Start-Sleep -Milliseconds 500
    Try-Check 'server down, no fallback' {
        $s, $ms = Speak-ToFile 'The server is down now.'
        Check 'server down, no fallback: quick and silent' ($s -lt 0.05 -and $ms -lt 3000) ("{0:N2} s in {1} ms" -f $s, $ms)
    }
    if ($fallback) {
        Set-ItemProperty $TokenKey -Name 'FallbackToken' -Value $fallback
        Try-Check 'server down: fallback voice speaks' {
            $s, $ms = Speak-ToFile 'The server is down, so the fallback voice says this.'
            Check 'server down: fallback voice speaks' ($s -gt 1.0) ("{0:N2} s with {1}" -f $s, ($fallback -split '\\')[-1])
        }
        # "Test Kafka Voice" must say so when what you hear is the backup voice (a real PC's test sounded
        # fine with Zira while the server had failed).
        Try-Check 'Test Kafka Voice names the backup voice' {
            $ErrorActionPreference = 'Continue'
            $tv = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\test-voice.ps1') `
                -Voice $VoiceName -NoPlay -Text 'Is this really Kafka?' 2>&1 | ForEach-Object { "$_" }) -join ' '
            Check 'Test Kafka Voice names the backup voice' ($tv -match 'BACKUP voice') $tv
        }
    } else {
        Write-Host '[skip] no Windows voice to try the fallback with'
    }

    # The voice starts the server when a line finds it down, with StartCommand and start-server.cmd as
    # install.ps1 writes them (a real PC: "the bridge never started a server"). Two ways: the cmd starts
    # the server itself (no task, or one WoW's user may not run), and through the scheduled task.
    $pythonExe = (Get-Command $Python).Source
    $pythonw = Join-Path (Split-Path $pythonExe) 'pythonw.exe'
    if (-not (Test-Path $pythonw)) { $pythonw = $pythonExe }
    $serverArgs = @("`"$Root\server\kafka_server.py`"", '--stub', '--stub-speed', '10', '--port', $Port, '--log', "`"$(Join-Path $Work 'server.log')`"")
    $startCmd = Join-Path $Work 'start-server.cmd'
    $smokeTask = 'KafkaTTS_Smoke'
    function Stop-PortOwner {
        Get-NetTCPConnection -LocalPort $Port -State Listen -ErrorAction SilentlyContinue |
            ForEach-Object { Stop-Process -Id $_.OwningProcess -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Milliseconds 500
    }
    $startLog = Join-Path $Work 'start.log'   # written by start-server.cmd (KAFKA_TTS_LOG_DIR)
    # Speaks with the server down; the server must come up, and start-server.cmd must have gone the
    # expected way ($want in start.log, never $never) and finished.
    function Test-StartsServer([string]$name, [string]$want, [string]$never = '^$') {
        Try-Check $name {
            $before = @(Get-Content (Join-Path $Work 'bridge.log') -ErrorAction SilentlyContinue).Count
            $startBefore = @(Get-Content $startLog -ErrorAction SilentlyContinue).Count
            $s, $ms = Speak-ToFile 'The server is down, so the voice starts it.'
            $state = Wait-Server -Port $Port -Seconds 45
            $new = @(Get-Content (Join-Path $Work 'bridge.log') -ErrorAction SilentlyContinue | Select-Object -Skip $before)
            $started = @($new | Where-Object { $_ -match 'server not running' })
            $until = (Get-Date).AddSeconds(35)
            do {
                $said = @(Get-Content $startLog -ErrorAction SilentlyContinue | Select-Object -Skip $startBefore) -join ' | '
                if ($said -match 'listens|directly') { break }
                Start-Sleep -Seconds 1
            } while ((Get-Date) -lt $until)
            Start-Sleep -Seconds 2   # a cmd that has not finished would show more here
            $said = @(Get-Content $startLog -ErrorAction SilentlyContinue | Select-Object -Skip $startBefore) -join ' | '
            Check $name ($state -like 'ready*' -and $started.Count -gt 0 -and $said -match $want -and $said -notmatch $never) `
                "server: $state; bridge: $($started -join ' | '); start.log: $said"
        }
        Stop-PortOwner
    }
    Write-StartServerCmd -Path $startCmd -Task "$smokeTask-missing" -Pythonw $pythonw -ServerArgs $serverArgs -WorkingDirectory "$Root\server" -Port $Port
    Set-ItemProperty $TokenKey -Name 'StartCommand' -Value (Get-StartCommand $startCmd)
    Test-StartsServer 'server down: the voice starts it (start-server.cmd, no task)' 'starting the server directly' 'asked the scheduled task'

    # After Quit in True Kafka TTS (app-quit.flag) a line from WoW must not bring the server back:
    # only opening the app does. The cmd checks the flag before it asks the task or starts anything.
    $quitFlag = Join-Path $env:LOCALAPPDATA "KafkaTTS\$AppQuitFlagName"
    $hadQuitFlag = Test-Path -LiteralPath $quitFlag
    Try-Check 'after Quit a line from WoW does not start the server' {
        New-Item -ItemType Directory -Force -Path (Split-Path $quitFlag) | Out-Null
        Set-Content -LiteralPath $quitFlag -Value 'quit'
        Start-Sleep -Seconds 31   # the voice starts the server at most once every 30 s
        $startBefore = @(Get-Content $startLog -ErrorAction SilentlyContinue).Count
        [void](Speak-ToFile 'Kafka was quit, so this line starts nothing.')
        Start-Sleep -Seconds 8
        $said = @(Get-Content $startLog -ErrorAction SilentlyContinue | Select-Object -Skip $startBefore) -join ' | '
        $state = Wait-Server -Port $Port -Seconds 4
        Check 'after Quit a line from WoW does not start the server' ($said -match 'was quit' -and $said -notmatch 'directly|scheduled task' -and $state -notlike 'ready*') `
            "server: $state; start.log: $said"
    }
    if (-not $hadQuitFlag) { Remove-Item -LiteralPath $quitFlag -Force -ErrorAction SilentlyContinue }
    Stop-PortOwner

    $interactive = (Get-CimInstance Win32_ComputerSystem).UserName
    if ($interactive) {
        # An old instance the task still counts as running, holding no port (a crash Windows kept
        # alive): without /End the task ignores the run. The direct start here does nothing.
        $idle = @('-c', '"import time; time.sleep(600)"')
        Register-ServerTask -Task $smokeTask -Pythonw $pythonExe -ServerArgs $idle -WorkingDirectory $Work -User $interactive
        Start-ScheduledTask -TaskName $smokeTask
        Start-Sleep -Seconds 2
        Register-ServerTask -Task $smokeTask -Pythonw $pythonw -ServerArgs $serverArgs -WorkingDirectory "$Root\server" -User $interactive
        # Where-Object: on 5.1, $null piped to ForEach-Object still runs it once
        $reps = @((Get-ScheduledTask -TaskName $smokeTask).Triggers | Where-Object { $null -ne $_ } | ForEach-Object { "$($_.CimClass.CimClassName) $($_.Repetition.Interval) '$($_.Repetition.Duration)'" })
        # No triggers: the app starts the server, and a line from WoW does through start-server.cmd. A
        # logon or 5-minute trigger would bring the server back after Quit.
        Check 'the task has no triggers: it runs only when asked' ($reps.Count -eq 0) ($reps -join '; ')
        Write-StartServerCmd -Path $startCmd -Task $smokeTask -Pythonw $pythonExe -ServerArgs @('-c', '"raise SystemExit(5)"') -WorkingDirectory $Work -Port $Port
        Start-Sleep -Seconds 31   # the voice starts the server at most once every 30 s
        Test-StartsServer 'server down: the voice starts it (through the task, past a stale instance)' 'asked the scheduled task.*the server listens' 'directly'
        $info = Get-ScheduledTaskInfo -TaskName $smokeTask -ErrorAction SilentlyContinue
        Write-Host ("  task last run {0}, result 0x{1:X}" -f $info.LastRunTime, $info.LastTaskResult)
        Stop-ScheduledTask -TaskName $smokeTask -ErrorAction SilentlyContinue

        # The task takes the run but starts nothing that listens: the cmd waits, then starts the server itself.
        Register-ServerTask -Task $smokeTask -Pythonw $pythonExe -ServerArgs @('-c', '"raise SystemExit(5)"') -WorkingDirectory $Work -User $interactive
        Write-StartServerCmd -Path $startCmd -Task $smokeTask -Pythonw $pythonw -ServerArgs $serverArgs -WorkingDirectory "$Root\server" -Port $Port
        Start-Sleep -Seconds 31
        Test-StartsServer 'server down: the voice starts it (the task ran but nothing listens)' 'asked the scheduled task.*starting the server directly' 'listens'
        # It never runs by itself (the old 5-minute trigger fired a minute after registering), and it
        # runs when asked.
        $touch = Join-Path $Work 'touch.py'; $ran = Join-Path $Work 'task_ran.txt'
        Set-Content -LiteralPath $touch -Value 'import pathlib, sys; pathlib.Path(sys.argv[1]).write_text("ran")'
        Register-ServerTask -Task $smokeTask -Pythonw $pythonExe -ServerArgs @("`"$touch`"", "`"$ran`"") -WorkingDirectory $Work -User $interactive
        Start-Sleep -Seconds 75
        Check 'the task does not run by itself after it is registered' (-not (Test-Path -LiteralPath $ran)) `
            ("last run {0}" -f (Get-ScheduledTaskInfo -TaskName $smokeTask).LastRunTime)
        Start-ScheduledTask -TaskName $smokeTask
        $until = (Get-Date).AddSeconds(40)
        while (-not (Test-Path -LiteralPath $ran) -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
        Check 'the task runs when asked' (Test-Path -LiteralPath $ran) `
            ("last run {0}" -f (Get-ScheduledTaskInfo -TaskName $smokeTask).LastRunTime)
        Unregister-ScheduledTask -TaskName $smokeTask -Confirm:$false -ErrorAction SilentlyContinue
    } else {
        Write-Host '[skip] no interactive user on this runner: the scheduled task cannot run'
    }

    # The simulator, against the stub server (restarted: the server-down checks stopped it).
    $server = Start-Stub
    Try-Check 'Test Kafka Voice with the server up' {
        $ErrorActionPreference = 'Continue'
        $tv = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\test-voice.ps1') `
            -Voice $VoiceName -NoPlay -Text 'Hello Louis, this is really Kafka.' 2>&1 | ForEach-Object { "$_" }) -join ' '
        Check 'Test Kafka Voice with the server up' ($tv -match 'RESULT: KAFKA spoke' -and $tv -match 'Installed\s+OK' -and $tv -match 'first audio after' -and $tv -notmatch 'BACKUP voice') $tv
    }
    & (Join-Path $Root 'install\simulate-wow.ps1') -Voice $VoiceName -Port $Port -NoPlay -OutDir (Join-Path $Work 'sim') `
        -BridgeLog (Join-Path $Work 'bridge.log') -ServerLog (Join-Path $Work 'server.log')
    Check 'simulate-wow.ps1' ($LASTEXITCODE -eq 0) "exit code $LASTEXITCODE"

    # The tray icon's view, once (no icon): the server green, the checks all OK, the last line Kafka's.
    $trayOut = Join-Path $Work 'tray_once.json'
    & $Python (Join-Path $Root 'install\kafka_tray.py') --no-icon --port $Port --token-key KafkaTTS_Smoke --log-dir $Work --status-out $trayOut
    $tray = Get-Content -LiteralPath $trayOut -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
    Check 'tray: green, checks OK, the last line by Kafka' ($tray -and $tray.colour -eq 'green' -and @($tray.checks | Where-Object { $_.level -ne 'ok' }).Count -eq 0 -and $tray.lines.last -match ': Kafka') `
        "$($tray.colour) | $($tray.lines.server) | $($tray.lines.last) | $(@($tray.checks | ForEach-Object { "$($_.level) $($_.name)" }) -join ', ')"
    Stop-Process -Id $server.Id -Force
    $server = $null
    Stop-PortOwner

    # Kafka's Piper fallback, with the real ONNX voice: the server answers with it while Qwen3-TTS (here the
    # stub) is loading or failed, and Test Kafka Voice says so.
    $piper = Join-Path $Root 'piper\en_US-kafka-medium.onnx'
    function Start-Supervisor([string[]]$extra) {
        Remove-Item -LiteralPath (Join-Path $Work 'restarts.txt') -ErrorAction SilentlyContinue   # an earlier test's load tries
        $p = Start-Process -FilePath $Python -PassThru -WindowStyle Hidden -ArgumentList (@(
            "`"$Root\server\kafka_server.py`"", '--stub', '--stub-speed', '10', '--port', $Port, '--log', "`"$(Join-Path $Work 'server.log')`"",
            '--piper', "`"$piper`"") + $extra)
        $until = (Get-Date).AddSeconds(60)
        while ((Get-Date) -lt $until) {
            try { if ((Invoke-RestMethod "http://127.0.0.1:$Port/health" -TimeoutSec 2).piper.state -eq 'ready') { return $p } } catch { }
            Start-Sleep -Milliseconds 300
        }
        throw 'the supervisor did not get its Piper voice ready'
    }
    function Invoke-TestVoice([string[]]$extra) {
        $ErrorActionPreference = 'Continue'
        $out = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\test-voice.ps1') `
            -Voice $VoiceName -NoPlay -Text 'Is this really Kafka, darling?' @extra 2>&1 | ForEach-Object { "$_" }) -join ' '
        return @($LASTEXITCODE, $out)
    }
    Try-Check 'Piper speaks while Qwen loads, and the test says so' {
        $script:server = Start-Supervisor @('--stub-load-s', '600')
        $s, $ms = Speak-ToFile 'Qwen is loading, so Piper says this.'
        $h = Invoke-RestMethod "http://127.0.0.1:$Port/health" -TimeoutSec 3
        Check 'Piper speaks while Qwen loads' ($s -gt 1.0 -and $h.voice -eq 'piper' -and $h.lines_by_voice.piper -ge 1) ("{0:N2} s in {1} ms; state {2}, voice {3}" -f $s, $ms, $h.state, $h.voice)
        $code, $out = Invoke-TestVoice @()
        Check 'Test Kafka Voice: the Piper fallback is named (exit 2)' ($code -eq 2 -and $out -match 'PIPER FALLBACK') "exit $code : $out"
        # Without -Text and with no name saved: speaks the dynamic loading message to "there" ("take your time, relax...").
        $ErrorActionPreference = 'Continue'
        $dynOut = (& powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $Root 'install\test-voice.ps1') -Voice $VoiceName -NoPlay 2>&1 | ForEach-Object { "$_" }) -join ' '
        $dynCode = $LASTEXITCODE
        Check 'Test Kafka Voice default line while loading greets Hi there (no built-in name)' ($dynCode -eq 2 -and $dynOut -match 'Hi there, take your time, relax, and the TTS server will be on in') "exit $dynCode : $dynOut"
        Stop-Process -Id $script:server.Id -Force; $script:server = $null; Stop-PortOwner
    }
    Try-Check 'a failed load: Piper speaks, the test says why' {
        $script:server = Start-Supervisor @('--stub-fail')
        Start-Sleep -Seconds 3
        $code, $out = Invoke-TestVoice @()
        Check 'a failed load: Piper speaks, the test says why (exit 2)' ($code -eq 2 -and $out -match 'PIPER FALLBACK' -and $out -match 'told to fail') "exit $code : $out"
        Stop-Process -Id $script:server.Id -Force; $script:server = $null; Stop-PortOwner
    }
    # The test that starts the server: the server is down, the test starts it with the voice's own
    # StartCommand (start-server.cmd), waits while it loads, and Kafka (the stub) speaks.
    $supArgs = @("`"$Root\server\kafka_server.py`"", '--stub', '--stub-speed', '10', '--stub-load-s', '20', '--port', $Port,
                 '--log', "`"$(Join-Path $Work 'server.log')`"", '--piper', "`"$piper`"")
    Write-StartServerCmd -Path $startCmd -Task "$smokeTask-missing" -Pythonw $pythonw -ServerArgs $supArgs -WorkingDirectory "$Root\server" -Port $Port
    Set-ItemProperty $TokenKey -Name 'StartCommand' -Value (Get-StartCommand $startCmd)
    Try-Check 'Test Kafka Voice -StartServer starts the server, waits, and Kafka speaks' {
        $code, $out = Invoke-TestVoice @('-StartServer', '-WaitSeconds', '120')
        # Piper says the line at once while the stub loads, then Kafka says it again once warm.
        Check 'Test Kafka Voice -StartServer: Piper at once, then Kafka once warm (exit 0)' ($code -eq 0 -and $out -match 'PIPER FALLBACK' -and $out -match 'RESULT: KAFKA spoke' -and $out -match 'loaded and warm') "exit $code : $out"
    }
    # The tray icon for real: pythonw (no console), the icon shown, the server green, then it quits.
    Try-Check 'tray icon runs under pythonw' {
        $trayOut = Join-Path $Work 'tray_icon.json'
        $p = Start-Process -FilePath $pythonw -PassThru -ArgumentList @("`"$Root\install\kafka_tray.py`"", '--selftest', '12', '--port', $Port,
            '--token-key', 'KafkaTTS_Smoke', '--log-dir', "`"$Work`"", '--status-out', "`"$trayOut`"")
        $p | Wait-Process -Timeout 90 -ErrorAction SilentlyContinue
        $t = Get-Content -LiteralPath $trayOut -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
        Check 'tray icon runs under pythonw: no console, icon shown, server green' ($t -and -not $t.console_window -and $t.icon_shown -and $t.colour -eq 'green') `
            "$(if ($t) { "colour $($t.colour), icon $($t.icon_shown), console $($t.console_window), $($t.lines.server)" } else { 'no status written' }); tray.log: $((Get-Content (Join-Path $Work 'tray.log') -Tail 5 -ErrorAction SilentlyContinue) -join ' | ')"
    }
    if ($interactive) {
        # As the install runs it: its scheduled task, in the player's session.
        Try-Check 'tray icon from its logon task' {
            $trayOut = Join-Path $Work 'tray_task.json'
            $trayLauncher = Join-Path $Work 'tray_ci.py'
            Set-Content -LiteralPath $trayLauncher -Value @"
import runpy, sys
sys.argv = [r'$Root\install\kafka_tray.py', '--selftest', '12', '--port', '$Port', '--token-key', 'KafkaTTS_Smoke', '--log-dir', r'$Work', '--status-out', r'$trayOut']
runpy.run_path(sys.argv[0], run_name='__main__')
"@
            Register-TrayTask -Task 'KafkaTTS_SmokeTray' -Pythonw $pythonw -Script $trayLauncher -User $interactive
            Start-ScheduledTask -TaskName 'KafkaTTS_SmokeTray'
            $until = (Get-Date).AddSeconds(60)
            while (-not (Test-Path -LiteralPath $trayOut) -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
            $t = Get-Content -LiteralPath $trayOut -Raw -ErrorAction SilentlyContinue | ConvertFrom-Json
            Check 'tray icon from its logon task: shown, no console' ($t -and $t.icon_shown -and -not $t.console_window) "$(if ($t) { "colour $($t.colour), icon $($t.icon_shown)" } else { 'no status written' })"
            Unregister-ScheduledTask -TaskName 'KafkaTTS_SmokeTray' -Confirm:$false -ErrorAction SilentlyContinue
        }
    }
    Stop-PortOwner
    Get-CimInstance Win32_Process -Filter "Name LIKE 'python%'" | Where-Object { $_.CommandLine -like '*kafka_server.py*' } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Remove-ItemProperty $TokenKey -Name 'StartCommand' -ErrorAction SilentlyContinue

    $log = Get-Content (Join-Path $Work 'bridge.log') -Raw -ErrorAction SilentlyContinue
    Check 'bridge log written' ([bool]($log -match 'loaded into')) 'bridge.log'
} finally {
    Remove-BridgeCertificates
    Unregister-ScheduledTask -TaskName 'KafkaTTS_Smoke' -Confirm:$false -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskName 'KafkaTTS_SmokeTray' -Confirm:$false -ErrorAction SilentlyContinue
    Write-Host '--- tray.log ---'
    Get-Content (Join-Path $Work 'tray.log') -ErrorAction SilentlyContinue | Write-Host
    Write-Host '--- qwen.log ---'
    Get-Content (Join-Path $Work 'qwen.log') -ErrorAction SilentlyContinue | Select-Object -Last 30 | Write-Host
    Write-Host '--- bridge.log ---'
    Get-Content (Join-Path $Work 'bridge.log') -ErrorAction SilentlyContinue | Write-Host
    Write-Host '--- start.log ---'
    Get-Content (Join-Path $Work 'start.log') -ErrorAction SilentlyContinue | Write-Host
    Write-Host '--- server.log ---'
    Get-Content (Join-Path $Work 'server.log') -ErrorAction SilentlyContinue | Select-Object -Last 30 | Write-Host
    if ($server) { Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
    if ($installedDll) {
        Set-ItemProperty "$ClassKey\InprocServer32" -Name '(default)' -Value $installedDll
    } else {
        Remove-Item $ClassKey -Recurse -Force -ErrorAction SilentlyContinue
    }
    Remove-Item $TokenKey -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures.Count) { Write-Host "FAILED: $($failures -join ', ')"; exit 1 }
Write-Host 'all SAPI checks passed'
