<#
.SYNOPSIS
  Test voice: speaks a live status message for the player through the installed Windows voice, the way
  WoW speaks (SAPI), and then prints a short report saying whether everything is installed right,
  whether the server runs, how long until it is fully started, which voice spoke and how fast.
  No administrator rights needed; the installer runs it as the player.

  When -Text is not given, the spoken line matches the server's live state:
    - server down:      "Hi <name>, the TTS server is not running yet. ..."
    - model loading:    "Hi <name>, take your time, relax, and the TTS server will be on in ..."
    - model resting:    "Hi <name>, my voice model was resting so your graphics card had its memory back. ..."
    - server ready:     "Hi <name>, I've been waiting for you. This is the real Kafka using a bridge and not Piper, ready to use with World of Warcraft."

  -StartServer starts the server if it is down (or failed). If Kafka's real voice is still loading,
  the loading message is said at once by her Piper voice, and the ready message is said in her real
  voice once it is warm (the report counts down meanwhile).
  -Interactive then lets you type lines for her to say ("Test Kafka Voice" on the desktop and the
  tray icon's Test voice do this).

  Three voices can speak a line, and the report says which did:
    her real voice   the model on the graphics card (Qwen3-TTS or LuxTTS);
    her Piper voice  on the processor, while the model loads or rests, or after it failed;
    the backup voice a Windows voice, or the Voicepack's own Kafka: the bridge uses it when the server
                     brings no audio.
  Exit code (of the last line said): 0 real, 2 Piper, 3 backup, 4 nothing was heard,
  5 a voice spoke but the logs do not say which, 1 the test could not run. The result also goes to last-test.json next to the logs.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File test-voice.ps1 -StartServer
  powershell -ExecutionPolicy Bypass -File test-voice.ps1 -Text "Pull in three." -Rate 2 -NoPlay
#>
[CmdletBinding()]
param(
    [string]$Text = '',
    [string]$Voice = 'Spoken Players Kafka',
    [string]$PlayerName = '',
    [int]$Rate = 0,
    [string]$Wav = (Join-Path ([IO.Path]::GetTempPath()) 'kafka_test.wav'),
    [switch]$NoPlay,
    [switch]$Interactive,
    [switch]$StartServer,
    [int]$WaitSeconds = 600
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'common.ps1')
$logDir = Get-LogDir
if (-not $PlayerName) {
    $savedName = Get-RegValue 'HKCU:\SOFTWARE\KafkaTTS' 'PlayerName'
    if (-not $savedName) { $savedName = Get-RegValue $SettingsKey 'PlayerName' }
    $PlayerName = if ($savedName) { "$savedName" } else { '' }
}
$bridgeLog = Join-Path $logDir 'bridge.log'   # as bridge/src/log.rs: this process's lines carry [PID]

function Save-Result([string]$Result, [string]$Headline, [string]$Why, [string]$Fix) {
    try {
        $json = [ordered]@{ at = (Get-Date).ToString('s'); result = $Result; headline = $Headline; why = $Why; fix = $Fix } | ConvertTo-Json
        [void](Write-UserFile (Join-Path $logDir 'last-test.json') $json)
    } catch { }
}

# One line of the report: a label, OK / WAIT / PROBLEM, what it found, and the one thing to do.
function Write-Line([string]$Label, [string]$Mark, [string]$Text, [string]$Fix = '') {
    $color = switch ($Mark) { 'OK' { 'Green' } 'WAIT' { 'Yellow' } default { 'Red' } }
    Write-Host ('  {0,-11} {1,-8} {2}' -f $Label, $Mark, $Text) -ForegroundColor $color
    if ($Fix) { Write-Host ('  {0,-11} {1,-8} -> {2}' -f '', '', $Fix) -ForegroundColor Yellow }
}

function Format-Duration([double]$Seconds) {
    $s = [int][Math]::Round([Math]::Max(0, $Seconds))
    if ($s -lt 60) { return "$s s" }
    return '{0} min {1:00} s' -f [int][Math]::Floor($s / 60), ($s % 60)
}

$sapi = New-Object -ComObject SAPI.SpVoice
$token = $null
foreach ($t in $sapi.GetVoices()) { if ($t.GetDescription() -eq $Voice) { $token = $t } }
if (-not $token) {
    $names = @($sapi.GetVoices() | ForEach-Object { $_.GetDescription() }) -join ', '
    Write-Host ''
    Write-Line 'Installed' 'PROBLEM' "Windows does not list the voice '$Voice', so WoW cannot offer it (it lists: $names)" $InstallAgain
    Save-Result 'failed' "Windows does not list the voice '$Voice'." '' $InstallAgain
    exit 1
}
# The voicepack's own Piper Kafka has the same name: make sure this is ours (bridge/src/engine.rs CLSID).
$key = Get-Item -LiteralPath ($token.Id -replace '^HKEY_LOCAL_MACHINE', 'HKLM:') -ErrorAction SilentlyContinue
$tokenClsid = if ($key) { $key.GetValue('CLSID') } else { $null }
if ($Voice -eq 'Spoken Players Kafka' -and $tokenClsid -and $tokenClsid -ne $Clsid) {
    Write-Host ''
    Write-Line 'Installed' 'PROBLEM' "'$Voice' is the voicepack's old Piper voice again (its setup puts it back)" $InstallAgain
    Save-Result 'failed' "'$Voice' is the voicepack's old voice again." '' $InstallAgain
    exit 1
}
$tokenKey = ($token.Id -split '\\')[-1]
$port = if ($key -and $key.GetValue('ServerPort')) { [int]$key.GetValue('ServerPort') } else { 41729 }
$startCommand = if ($key) { $key.GetValue('StartCommand') } else { $null }

function Get-Health { try { return Invoke-RestMethod -Uri "http://127.0.0.1:$port/health" -TimeoutSec 3 } catch { return $null } }
function Get-Field($Object, [string]$Name) {
    if ($Object -and $Object.PSObject.Properties[$Name]) { return $Object.$Name }
    return $null
}

# Starts the server the way the voice does (the token's StartCommand: start-server.cmd).
function Start-VoiceServer {
    if ($startCommand -match '^"([^"]+)"\s*(.*)$') {
        Start-Process -FilePath $Matches[1] -ArgumentList $Matches[2] -WindowStyle Hidden
    } elseif (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
        Start-ScheduledTask -TaskName $TaskName
    } else {
        Write-Host '  the voice has no command to start its server' -ForegroundColor Red
    }
}

# How long until Kafka's real voice is fully started, from how long the last good load took.
function Get-Countdown($h) {
    $so = Get-Field $h 'loading_s'
    $took = Get-Field $h 'last_load_s'
    if ($null -eq $so) { return '' }
    if ($took) {
        $left = [double]$took - [double]$so
        if ($left -gt 5) { return "$(Format-Duration $so) so far, about $(Format-Duration $left) left (the last start took $(Format-Duration $took))" }
        return "$(Format-Duration $so) so far, nearly done (the last start took $(Format-Duration $took))"
    }
    return "$(Format-Duration $so) so far (the first start takes 1 to 8 minutes)"
}

# Dynamic spoken test line for the player ("Hi there" with no name saved) based on the server's live /health state.
function Get-StatusTestLine($h, [bool]$TriedStart = $false, [string]$Name = '') {
    if (-not $Name) { $Name = 'there' }
    if (-not $h) {
        if ($TriedStart) {
            return "Hi $Name, the TTS server is not running yet. Open Koaxia TTS to start it, or run Kafka Doctor to see why."
        }
        if (Test-Path -LiteralPath (Get-AppQuitFlagPath)) {   # until the app opens again, no line starts it
            return "Hi $Name, the TTS server is off, because Koaxia TTS was quit. Open Koaxia TTS to start it."
        }
        return "Hi $Name, the TTS server is not running yet. It needs a few minutes to start up, so I am waking it for you now."
    }
    $state = "$($h.state)"
    if ($state -eq 'loading') {
        $so = Get-Field $h 'loading_s'
        $took = Get-Field $h 'last_load_s'
        if ($null -ne $took -and $null -ne $so) {
            $left = [double]$took - [double]$so
            if ($left -le 45) {
                return "Hi $Name, take your time, relax, and the TTS server will be on in less than a minute."
            }
            $mins = [Math]::Max(1, [int][Math]::Ceiling($left / 60.0))
            $unit = if ($mins -eq 1) { 'minute' } else { 'minutes' }
            return "Hi $Name, take your time, relax, and the TTS server will be on in about $mins $unit."
        }
        if ($null -ne $so -and [double]$so -gt 180) {
            return "Hi $Name, take your time, relax, and the TTS server will be on in just a few more minutes."
        }
        return "Hi $Name, take your time, relax, and the TTS server will be on in a few minutes."
    }
    if ($state -eq 'error') {
        # The server answered, so it runs: only her real voice did not load. The app says it the same way (health.rs).
        $err = "$(Get-Field $h 'error')"
        $piper = "$(Get-Field $h 'voice')" -eq 'piper'
        $failed = if ($piper) { 'my real voice could not load, so my Piper voice is covering' } else { 'my voice could not load' }
        if ($err -match 'starting it again in (\d+) s') {
            $mins = [Math]::Max(1, [int][Math]::Ceiling([double]$Matches[1] / 60.0))
            $unit = if ($mins -eq 1) { 'minute' } else { 'minutes' }
            $stopped = if ($piper) { 'my real voice stopped, so my Piper voice is covering' } else { 'my voice stopped' }
            return "Hi $Name, $stopped. It tries again in about $mins $unit."
        }
        if ($err -match 'trying again at (\d+:\d+)') {
            return "Hi $Name, $failed. It tries again at $($Matches[1]), or click Restart in Koaxia TTS to try now."
        }
        return "Hi $Name, $failed. Run Kafka Doctor to see why."
    }
    if ($state -eq 'idle') {   # this line wakes it, so another voice says it: she must not say she is the real one
        $says = if ("$(Get-Field $h 'voice')" -eq 'piper') { ', so my Piper voice says it' } else { '' }
        return "Hi $Name, my voice model was resting so your graphics card had its memory back. This line wakes it$says."
    }
    return "Hi $Name, I've been waiting for you. This is the real Kafka using a bridge and not Piper, ready to use with World of Warcraft."
}

# True once a voice of the server can answer (Kafka, or her Piper voice), or there is no point waiting.
function Test-Answers($h) {
    if (-not $h) { return $false }
    $v = Get-Field $h 'voice'
    if ($null -eq $v) { return "$($h.state)" -ne 'loading' }   # a server without a Piper voice
    return "$v" -ne 'none'
}

# Waits (showing how long) until $Until says enough, or $Seconds pass. Returns the last health.
function Wait-Until([scriptblock]$Until, [int]$Seconds, [string]$What) {
    $started = Get-Date
    $shown = [datetime]::MinValue
    while ($true) {
        $h = Get-Health
        if (& $Until $h) { return $h }
        $elapsed = ((Get-Date) - $started).TotalSeconds
        if ($elapsed -ge $Seconds) { return $h }
        if (((Get-Date) - $shown).TotalSeconds -ge 15) {
            $state = if ($h) { "$($h.state)" } else { 'not answering yet' }
            $detail = if ($state -eq 'loading') { Get-Countdown $h } elseif ($state -eq 'error') { "$($h.error)" } else { $state }
            Write-Host "  ... $What - $detail"
            $shown = Get-Date
        }
        Start-Sleep -Seconds 2
    }
}

function Test-QwenSettled($h) {
    if (-not $h) { return $false }
    $state = "$($h.state)"
    if ($state -eq 'ready' -or $state -eq 'idle') { return $true }
    if ($state -eq 'error' -and $h.error -notmatch 'starting it again in|trying again at') { return $true }
    $w = Get-Field $h 'worker'
    # A worker that keeps stopping before it ever loads (a crash at start) will not get there.
    return ($state -eq 'error' -and $w -and [int](Get-Field $w 'starts') -ge 3)
}

# What spoke: the server counts its lines by voice; the bridge logs each line (a Windows-voice line too).
function Get-BridgeLines {
    if (-not (Test-Path -LiteralPath $bridgeLog)) { return @() }
    return @(Get-Content -LiteralPath $bridgeLog -Tail 400 -ErrorAction SilentlyContinue | Where-Object { $_.Contains("[$PID]") })
}
function Get-Count($h, [string]$v) {
    $by = Get-Field $h 'lines_by_voice'
    if ($by -and $by.PSObject.Properties[$v]) { return [int]$by.$v }
    return 0
}

# Says a line (to a WAV first, timed, then out loud). Returns @{ Code; Who; Why; Fix; FirstMs; Seconds }.
function Say([string]$Line) {
    $before = Get-Health
    $bridgeBefore = @(Get-BridgeLines).Count
    $sapi.Voice = $token
    $sapi.Rate = $Rate
    $stream = New-Object -ComObject SAPI.SpFileStream
    $format = New-Object -ComObject SAPI.SpAudioFormat
    $format.Type = 26  # SAFT24kHz16BitMono
    $stream.Format = $format
    $stream.Open($Wav, 3)  # SSFMCreateForWrite
    $sapi.AudioOutputStream = $stream
    $started = Get-Date
    [void]$sapi.Speak($Line, 0)
    $stream.Close()
    $ms = [int]((Get-Date) - $started).TotalMilliseconds
    $seconds = ((Get-Item -LiteralPath $Wav).Length - 44) / 48000.0
    $after = Get-Health
    $new = @(Get-BridgeLines | Select-Object -Skip $bridgeBefore) -join ' | '
    $first = $null
    if ($new -match 'first audio after ([\d.]+)(ms|s)\b') { $first = if ($Matches[2] -eq 's') { [double]$Matches[1] * 1000 } else { [double]$Matches[1] } }
    $state = if ($after) { "$($after.state)" } else { 'not running' }
    $why = if ($after -and $after.error) { "$($after.error)" } elseif ($state -eq 'loading') { "Kafka's real voice is still loading" } else { "the server is $state" }
    $r = @{ Code = 0; Who = ''; Why = ''; Fix = ''; FirstMs = $first; TotalMs = $ms; Seconds = $seconds }
    if ($seconds -lt 0.2) {
        $r.Code = 4; $r.Who = 'nobody: nothing was heard'; $r.Why = "$why. bridge.log: $new"
        $r.Fix = "double-click 'Kafka Doctor' on the desktop: it finds the cause and says what to do"
    } elseif ($new -match 'with the fallback voice') {
        $r.Code = 3; $r.Who = "the BACKUP voice (a Windows voice, or the Voicepack's own Kafka), not this Kafka"
        if ($after) {   # it answers here: bridge.log says why the line got no audio
            $r.Why = "the TTS server runs, but brought no audio for this line ($why). bridge.log: $new"
            $r.Fix = "test again in a minute; if the backup voice speaks again, double-click 'Kafka Doctor' on the desktop"
        } else {
            $r.Why = 'the TTS server is not running'
            $r.Fix = "open Koaxia TTS from the Start menu: it starts the TTS server. If its icon by the clock keeps the red dot, double-click 'Kafka Doctor'"
        }
    } elseif ((Get-Count $after 'piper') -gt (Get-Count $before 'piper')) {
        $r.Code = 2; $r.Who = 'KAFKA, in her PIPER VOICE on the processor'
        if ($state -eq 'ready' -and "$(Get-Field $before 'state')" -eq 'ready') {   # no audio in time: the server let Piper say the line
            $r.Why = 'her real voice is loaded, but brought no audio in time'
            $r.Fix = "close other programs that use the graphics card and test again; if Piper still speaks, pick a lighter model in the app's Models tab"
        } elseif ($state -eq 'ready') {
            $r.Why = 'her real voice was not ready when the line came'
            $r.Fix = 'test again: her real voice is ready now'
        } else {
            $r.Why = $why
            $r.Fix = "wait until the icon by the clock has no dot (her real voice is ready) and test again; if the dot stays for 10 minutes, double-click 'Kafka Doctor'"
        }
    } elseif ((Get-Count $after 'qwen') -gt (Get-Count $before 'qwen') -or ($new -match 'said ' -and $state -eq 'ready')) {
        $r.Code = 0; $r.Who = 'KAFKA, her real voice'
    } else {
        $r.Code = 5; $r.Who = 'a voice spoke, but the logs do not say which'; $r.Why = "server: $why; bridge.log: $new"
        $r.Fix = "double-click 'Kafka Doctor' on the desktop"
    }
    if (-not $NoPlay -and $seconds -ge 0.2) {
        $player = New-Object -ComObject SAPI.SpVoice  # a new voice plays to the speakers
        $player.Voice = $token
        $player.Rate = $Rate
        [void]$player.Speak($Line, 0)
    }
    return $r
}

# The report after a line: installed, server, startup, who spoke, speed.
function Show-Report($r) {
    $h = Get-Health
    Write-Host ''
    Write-Host '  //==[ KOAXIA TTS :: VOICE TELEMETRY // BY TJX ]========================//' -ForegroundColor Magenta
    # Installed: the voice where WoW looks (common.ps1's checks, as the installer and Doctor run them),
    # the server's scheduled task, and the files.
    $problems = @(Get-VoiceChecks -TokenKey $tokenKey | Where-Object { $_.Level -eq 'problem' })
    $dir = Get-RegValue $SettingsKey 'InstallDir'
    if ($dir) {
        foreach ($f in 'kafka_sapi.dll', 'server\kafka_server.py', 'venv\Scripts\pythonw.exe', 'start-server.cmd', 'piper\en_US-kafka-medium.onnx') {
            if (-not (Test-Path -LiteralPath (Join-Path $dir $f))) {
                $problems += [pscustomobject]@{ Name = 'files'; Detail = "$dir\$f is missing"; Fix = $InstallAgain }
            }
        }
        $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
        if (-not $task) {
            $problems += [pscustomobject]@{ Name = 'server task'; Detail = "the scheduled task '$TaskName' is missing"; Fix = $InstallAgain }
        } elseif ("$($task.State)" -eq 'Disabled') {
            $problems += [pscustomobject]@{ Name = 'server task'; Detail = "the scheduled task '$TaskName' is disabled (a startup cleaner?)"; Fix = "double-click 'Kafka Doctor' (it enables it again)" }
        }
    }
    if ($problems.Count -eq 0) {
        $what = if ($dir) { 'voice registered where WoW looks, engine signed (Valid) and trusted, server task in place' } else { 'voice registered where WoW looks, engine signed (Valid) and trusted' }
        Write-Line 'Installed' 'OK' $what
    } else {
        foreach ($p in $problems) { Write-Line 'Installed' 'PROBLEM' "$($p.Name): $($p.Detail)" $p.Fix }
    }
    # Server, and how long until it is fully started.
    if (-not $h) {
        Write-Line 'Server' 'PROBLEM' 'not running' 'open Koaxia TTS from the Start menu: it starts the TTS server'
    } else {
        $state = "$($h.state)"
        $piper = Get-Field $h 'piper'
        $piperNote = if ($piper -and "$($piper.state)" -eq 'ready') { "; her Piper voice is ready" } elseif ($piper) { "; her Piper voice is not ready ($($piper.state))" } else { '' }
        switch ($state) {
            'ready' {
                Write-Line 'Server' 'OK' "running$piperNote"
                $took = Get-Field $h 'last_load_s'
                $tookText = if ($took) { " (starting took $(Format-Duration $took))" } else { '' }
                Write-Line 'Startup' 'OK' "fully started: Kafka's real voice is loaded and warm$tookText"
            }
            'idle' {
                Write-Line 'Server' 'OK' "running$piperNote"
                Write-Line 'Startup' 'OK' "Kafka's real voice is resting (idle time, or Free VRAM now): the next line wakes it"
            }
            'loading' {
                Write-Line 'Server' 'OK' "running$piperNote"
                Write-Line 'Startup' 'WAIT' "loading Kafka's real voice: $(Get-Countdown $h)"
            }
            default {
                Write-Line 'Server' 'OK' "running$piperNote"
                Write-Line 'Startup' 'PROBLEM' "Kafka's real voice did not start: $($h.error)" "double-click 'Kafka Doctor' on the desktop: it finds the cause and says what to do"
            }
        }
    }
    # Who spoke, and how fast.
    $mark = switch ($r.Code) { 0 { 'OK' } 2 { 'WAIT' } default { 'PROBLEM' } }
    $who = $r.Who + $(if ($r.Why) { " - because $($r.Why)" } else { '' })
    Write-Line 'Who spoke' $mark $who $(if ($r.Code -ne 0) { $r.Fix } else { '' })
    if ($null -ne $r.FirstMs) {
        $fast = if ($r.FirstMs -le 1000) { 'OK' } else { 'WAIT' }
        Write-Line 'Speed' $fast ("first audio after {0:N2} s" -f ($r.FirstMs / 1000.0)) $(if ($fast -ne 'OK') { 'the first line after a start is slower; test again' } else { '' })
    } elseif ($r.Seconds -ge 0.2) {
        Write-Line 'Speed' 'OK' ("{0:N1} s of speech, said in {1:N1} s" -f $r.Seconds, ($r.TotalMs / 1000.0))
    }
    Write-Host '  //=====================================================================//' -ForegroundColor DarkMagenta
    Write-Host ''
    $headline = switch ($r.Code) { 0 { 'KAFKA spoke the test line: the voice works.' } 2 { 'Her PIPER VOICE spoke, not Kafka''s real voice.' } 3 { "The BACKUP voice spoke (a Windows voice, or the Voicepack's own Kafka)." } 4 { 'Nothing was heard.' } default { 'A voice spoke, but the logs do not say which.' } }
    Write-Host "  RESULT: $headline" -ForegroundColor $(switch ($r.Code) { 0 { 'Green' } 2 { 'Yellow' } default { 'Red' } })
    Save-Result $(switch ($r.Code) { 0 { 'kafka' } 2 { 'piper' } 3 { 'windows' } 4 { 'silent' } default { 'unknown' } }) $headline $r.Why $r.Fix
}

if ($Interactive) {
    try { $Host.UI.RawUI.WindowTitle = 'Koaxia TTS by TJX - Voice Test Console' } catch { }
    Show-GlitchBanner 'VOICE TEST CONSOLE // SPOKEN PLAYERS SAPI-5'
}

if ($StartServer) {
    Write-Host "Checking the TTS server (127.0.0.1:$port)"
    $health = Get-Health
    if ($health -and "$($health.state)" -eq 'error') {
        # A failed server waits before trying again (earlier failed tries): start it afresh now, so
        # that this test shows what happens today.
        Write-Host "  it had failed: $($health.error)" -ForegroundColor Yellow
        Write-Host '  starting it again'
        Clear-LoadTries
        Stop-KafkaServer
        $health = $null
    }
    if (-not $health) {
        Clear-LoadTries     # it loads at once, without waiting after earlier failed tries
        Clear-AppQuitFlag   # testing the voice asks for it, even after Quit in Koaxia TTS
        Start-VoiceServer
        [void](Wait-Until ${function:Test-Answers} 90 'starting the server')
    }
}

$lineToSay = if ($Text) { $Text } else { Get-StatusTestLine (Get-Health) ([bool]$StartServer) $PlayerName }
Write-Host ''
Write-Host "Kafka says: `"$lineToSay`" (turn your speakers up)"
$result = Say $lineToSay
Show-Report $result
$h = Get-Health
if ($StartServer -and $result.Code -in @(2, 5) -and $h -and ("$($h.state)" -in @('loading', 'error')) -and -not (Test-QwenSettled $h)) {
    # Her Piper voice spoke while the real one loads: wait for it, then say the ready line in her real voice.
    Write-Host ''
    Write-Host "  Kafka's real voice is still loading: this window will say the line again in her real voice once it is warm." -ForegroundColor Yellow
    $h = Wait-Until ${function:Test-QwenSettled} $WaitSeconds "loading Kafka's real voice"
    if ($h -and "$($h.state)" -eq 'ready') {
        $readyLine = if ($Text) { $Text } else { Get-StatusTestLine $h $true $PlayerName }
        Write-Host ''
        Write-Host "Kafka's real voice is warm. Kafka says: `"$readyLine`""
        $result = Say $readyLine
        Show-Report $result
    } else {   # it failed, or it takes longer than this window waits
        $why = if (-not $h) { 'the TTS server stopped' } elseif ("$(Get-Field $h 'error')") { "$($h.error)" } else { "the TTS server says '$($h.state)'" }
        Write-Host ''
        Write-Host "  Kafka's real voice is not ready: $why" -ForegroundColor Yellow
        Write-Host "  -> double-click 'Kafka Doctor' on the desktop: it finds the cause and says what to do" -ForegroundColor Yellow
    }
}
if ($Interactive) {
    Write-GlitchBox 'VOICE PLAYGROUND // TYPE A LINE OR PICK A PRESET' @(
        '[1] Speak live status line'
        '[2] WoW raid callout  (Kill {skull} first, then {cross}. Tank, pick up the adds.)'
        '[3] WoW item link     ([Thunderfury, Blessed Blade of the Windseeker])'
        '[4] Open Setup Guide (tutorial.html)'
        '    Or type any custom line and press Enter (blank Enter to close)'
        "    GitHub: $ProjectGitHub"
    ) 'Cyan'
    while ($true) {
        Write-Host ''
        Write-Host '  >> Say (1/2/3/4 or custom text, Enter to exit): ' -ForegroundColor Cyan -NoNewline
        $line = Read-Host
        if ($null -eq $line -or -not $line.Trim()) { break }
        $trimmed = $line.Trim()
        if ($trimmed -eq '1') {
            $trimmed = Get-StatusTestLine (Get-Health) $false $PlayerName
        } elseif ($trimmed -eq '2') {
            $trimmed = 'Kill {skull} first, then {cross}. Tank, pick up the adds.'
        } elseif ($trimmed -eq '3') {
            $trimmed = '|cffa335ee|Hitem:19019::::::::60:::::|h[Thunderfury, Blessed Blade of the Windseeker]|h|r, anyone need it?'
        } elseif ($trimmed -eq '4') {
            $guide = Join-Path $PSScriptRoot 'tutorial.html'
            if (Test-Path -LiteralPath $guide) { Open-AsUser $guide }
            else { Write-Host '  tutorial.html not found next to test-voice.ps1.' -ForegroundColor Yellow }
            continue
        }
        Write-Host "  Kafka says: `"$trimmed`"" -ForegroundColor Magenta
        $result = Say $trimmed
        Show-Report $result
    }
}
exit $result.Code
