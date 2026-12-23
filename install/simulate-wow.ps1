<#
.SYNOPSIS
  Plays WoW and the Spoken Players addon at the Kafka voice, without WoW: for checking it on a PC
  that does not play the game, and timing it. No administrator rights needed.

.DESCRIPTION
  WoW's text to speech is Windows' speech API (SAPI 5), so this drives the voice through the same
  calls, as WoW does them (as the Spoken Players voicepack's notes describe it):
   - a new engine for every line, the text between the bookmarks WoW adds
     (<bookmark mark="Start"/>...<bookmark mark="End"/>), XML parsed;
   - what the addon sends: warm-up lines at volume 0, the speaker code {sp:N}, the group map
     (spmap bookmarks, at volume 0) and lines whose sender the game hides in boss fights (spwho);
   - raid chat with WoW's markup (item links, colours, raid markers), lines queued back to back
     as in a busy raid, a line stopped part way, and WoW's speech rate.

  First it checks what WoW needs: the voice listed among the machine's SAPI voices (and not too
  many voices: WoW stalls at login with many), the engine's DLL signed with a signature this PC
  trusts (WoW keeps unsigned voices silent), and the server running. Then it speaks, and prints
  for every line how long it took and, from the voice's log, when its first audio came.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File "C:\Program Files\Koaxia TTS\simulate-wow.ps1"
  powershell -ExecutionPolicy Bypass -File simulate-wow.ps1 -Rate 3 -NoPlay -OutDir C:\temp\kafka
  powershell -ExecutionPolicy Bypass -File simulate-wow.ps1 -Lines my_chat.txt
#>
[CmdletBinding()]
param(
    [string]$Voice = 'Spoken Players Kafka',
    [int]$Rate = 0,
    [int]$Volume = 100,
    [string]$Lines,
    [switch]$NoPlay,
    [string]$OutDir = (Join-Path ([IO.Path]::GetTempPath()) 'kafka_simulation'),
    [int]$Port = 41729,
    [string]$BridgeLog,
    [string]$ServerLog,
    [switch]$Quick
)
$ErrorActionPreference = 'Stop'

$logDir = if ($env:KAFKA_TTS_LOG_DIR) { $env:KAFKA_TTS_LOG_DIR } else { Join-Path $env:LOCALAPPDATA 'KafkaTTS' }
if (-not $BridgeLog) { $BridgeLog = Join-Path $logDir 'bridge.log' }
if (-not $ServerLog) { $ServerLog = Join-Path $logDir 'server.log' }
$SVSFlagsAsync = 1; $SVSFPurgeBeforeSpeak = 2; $SVSFIsXML = 8
$failed = New-Object System.Collections.ArrayList
$results = New-Object System.Collections.ArrayList

function Write-Check([string]$name, [bool]$ok, [string]$detail) {
    $mark = if ($ok) { 'ok  ' } else { 'FAIL' }
    Write-Host ("[{0}] {1}: {2}" -f $mark, $name, $detail)
    if (-not $ok) { [void]$failed.Add($name) }
}

function Get-LogSize([string]$path) {
    if (Test-Path -LiteralPath $path) { return (Get-Item -LiteralPath $path).Length } else { return 0 }
}

# Log lines written since $from (a byte offset).
function Get-LogSince([string]$path, [long]$from) {
    if (-not (Test-Path -LiteralPath $path)) { return @() }
    $stream = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
    try {
        if ($from -gt $stream.Length) { $from = 0 }  # the log was cut back meanwhile
        [void]$stream.Seek($from, 'Begin')
        $text = (New-Object IO.StreamReader($stream)).ReadToEnd()
    } finally { $stream.Close() }
    return @($text -split "`r?`n" | Where-Object { $_ })
}

function ConvertTo-XmlText([string]$text) {
    return $text.Replace('&', '&amp;').Replace('<', '&lt;').Replace('>', '&gt;')
}

function Get-VoiceToken {
    $sapi = New-Object -ComObject SAPI.SpVoice
    foreach ($t in $sapi.GetVoices()) { if ($t.GetDescription() -eq $Voice) { return $t } }
    return $null
}

# Says one line as WoW does: a new voice (engine) for it, the text between WoW's bookmarks.
# $Markup: SAPI XML to put before the text (the addon's bookmarks), not escaped.
function Invoke-Line([string]$label, [string]$text, [string]$markup = '', [int]$volume = $Volume, [string]$expect = 'speech') {
    $token = Get-VoiceToken
    $voice = New-Object -ComObject SAPI.SpVoice
    $voice.Voice = $token
    $voice.Rate = $Rate
    $voice.Volume = $volume
    $wav = $null
    if ($NoPlay) {
        $wav = Join-Path $OutDir (($label -replace '[^\w]+', '_') + '.wav')
        $format = New-Object -ComObject SAPI.SpAudioFormat
        $format.Type = 26  # SAFT24kHz16BitMono
        $stream = New-Object -ComObject SAPI.SpFileStream
        $stream.Format = $format
        $stream.Open($wav, 3)
        $voice.AudioOutputStream = $stream
    }
    $xml = '<bookmark mark="Start"/>' + $markup + (ConvertTo-XmlText $text) + '<bookmark mark="End"/>'
    $logFrom = Get-LogSize $BridgeLog
    $started = Get-Date
    [void]$voice.Speak($xml, $SVSFIsXML)
    if ($NoPlay) { $stream.Close() }
    $seconds = ((Get-Date) - $started).TotalSeconds
    $audio = if ($wav) { [Math]::Max(0, ((Get-Item -LiteralPath $wav).Length - 44) / 48000.0) } else { $null }
    $log = (Get-LogSince $BridgeLog $logFrom) -join "`n"
    # The voice's log says 850ms, and 2s from one second up (as test-voice.ps1 reads it)
    $first = if ($log -match 'first audio after ([\d.]+)(ms|s)\b') { [int]([double]$Matches[1] * $(if ($Matches[2] -eq 's') { 1000 } else { 1 })) } else { $null }
    $note = if ($log -match 'fallback') { 'BACKUP voice' } elseif ($log -match 'broke off') { 'broke off' } else { '' }
    [void]$results.Add([pscustomobject]@{ Line = $label; Seconds = [Math]::Round($seconds, 2)
        Audio = $(if ($audio -ne $null) { [Math]::Round($audio, 2) } else { '' }); FirstAudioMs = $first; Note = $note })
    if ($expect -eq 'silent' -and $audio -ne $null) {
        Write-Check $label ($audio -lt 0.05) ("{0:N2} s of audio (should be none)" -f $audio)
    } elseif ($expect -eq 'speech' -and $audio -ne $null) {
        Write-Check $label ($audio -gt 0.2) ("{0:N2} s of audio in {1:N2} s" -f $audio, $seconds)
    } else {
        Write-Host ("       {0}: {1:N2} s" -f $label, $seconds)
    }
}

# ---- 1. What WoW needs ------------------------------------------------------------------------
Write-Host ''
Write-Host '== What WoW needs' -ForegroundColor Cyan
$all = @((New-Object -ComObject SAPI.SpVoice).GetVoices())
$token = Get-VoiceToken
Write-Check 'voice listed' ($null -ne $token) ("'{0}' among the {1} SAPI voices: {2}" -f $Voice, $all.Count, (($all | ForEach-Object { $_.GetDescription() }) -join ', '))
if (-not $token) { Write-Host "Install Koaxia TTS first: https://github.com/T-J-X/True-Kafka-TTS has the line to paste into PowerShell (or run 'Install Kafka' in the kit)."; exit 1 }
if ($all.Count -le 60) { Write-Check 'not too many voices' $true "$($all.Count) installed" }
else {   # Kafka Doctor and the app warn about it too: the voice works, WoW only logs in slower
    Write-Host "[note] many voices: $($all.Count) installed. WoW walks the list at every login (about 5 s with 61 voices, 14 s with 189): uninstall Voicepack voices you do not use" -ForegroundColor Yellow
}
$tokenId = $token.Id -replace '^HKEY_LOCAL_MACHINE\\', 'HKLM:\' -replace '^HKEY_CURRENT_USER\\', 'HKCU:\'
$engineClsid = (Get-Item -LiteralPath $tokenId).GetValue('CLSID')
$ownPort = (Get-Item -LiteralPath $tokenId).GetValue('ServerPort')   # an install may have a port of its own
if ($ownPort -and -not $PSBoundParameters.ContainsKey('Port')) { $Port = [int]$ownPort }
if ($Voice -eq 'Spoken Players Kafka') {   # the Voicepack's setup puts its own Kafka back under this name (common.ps1 $Clsid)
    $ours = $engineClsid -eq '{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}'
    Write-Check 'voice by Koaxia TTS' $ours $(if ($ours) { 'yes' } else { "the Voicepack's setup put its own Kafka back ($engineClsid): install Koaxia TTS again" })
}
$classKey = Get-Item -LiteralPath "Registry::HKEY_CLASSES_ROOT\CLSID\$engineClsid\InprocServer32" -ErrorAction SilentlyContinue
$dllPath = if ($classKey) { $classKey.GetValue('') } else { $null }
Write-Check 'engine registered' ([bool]$dllPath -and (Test-Path -LiteralPath $dllPath)) "$engineClsid -> $dllPath"
if ($dllPath -and (Test-Path -LiteralPath $dllPath)) {
    $signature = Get-AuthenticodeSignature -LiteralPath $dllPath
    Write-Check 'engine signed and trusted' ($signature.Status -eq 'Valid') ("{0} (WoW keeps the voice silent unless this is Valid)" -f $signature.Status)
}
$again = ''   # the next step when the server is all that failed
try {
    $health = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3
    $detail = switch ("$($health.state)") {
        'ready' { "$($health.backend), $($health.speed)x real time so far" }
        'idle' { "resting, so its graphics memory is free: the first line wakes it, and $(if ("$($health.voice)" -eq 'piper') { 'Piper' } else { 'the backup voice' }) says that one" }
        'loading' { "Kafka's real voice is still loading: run this again once it is ready" }
        default { "$($health.state) $($health.error)".Trim() }
    }
    Write-Check 'server ready' ("$($health.state)" -in @('ready', 'idle')) $detail
    if ("$($health.state)" -eq 'loading') { $again = "Kafka's real voice was still loading: run this again once the icon by the clock has no dot." }
} catch {
    if (Test-Path -LiteralPath (Join-Path $env:LOCALAPPDATA 'KafkaTTS\app-quit.flag')) {   # until the app opens again, no line starts it
        $off = 'Koaxia TTS was quit, which keeps it off'
        $again = 'Open Koaxia TTS from the Start menu, and run this again once its icon by the clock has no dot.'
    } else {
        $off = 'the voice starts it: the first lines may use the backup voice'
        $again = "The first line asked for the TTS server to be started: run this again in a few minutes. If it fails again, 'Kafka Doctor' on the desktop finds out why."
    }
    Write-Check 'server ready' $false "not answering on port $Port ($off)"
}

# ---- 2. What the addon sends ------------------------------------------------------------------
if ($NoPlay) { New-Item -ItemType Directory -Force -Path $OutDir | Out-Null }
$serverFrom = Get-LogSize $ServerLog
Write-Host ''
Write-Host '== The addon at the voice' -ForegroundColor Cyan
Invoke-Line 'warm-up (volume 0)' '{sp:0}Hello.' '' 0 'silent'
Invoke-Line 'group map (volume 0)' ' ' ('<bookmark mark="spmap:sim{0}:1:1:Anna-Realm={1},0,0,100,0;Mute-Realm={1},0,0,100,1"/>' -f (Get-Random), $Voice) 0 'silent'
Invoke-Line 'hidden line, muted member' 'You should not hear this.' '<bookmark mark="spwho:Mute-Realm"/>' $Volume 'silent'
Invoke-Line 'hidden line, member' 'Careful, the boss is casting.' '<bookmark mark="spwho:Anna-Realm"/>'

Write-Host ''
Write-Host '== Raid chat' -ForegroundColor Cyan
$chat = if ($Lines) {
    @(Get-Content -LiteralPath $Lines | Where-Object { $_.Trim() })
} else {
    @(
        '{sp:0}Pull in three.',
        '{sp:0}Kill {skull} first, then {cross}. Tank, pick up the adds.',
        '{sp:0}|cffa335ee|Hitem:19019::::::::60:::::|h[Thunderfury, Blessed Blade of the Windseeker]|h|r, anyone need it?',
        '{sp:0}Does that hurt?',
        '{sp:0}brb, ty all',
        '{sp:0}My homeworld is one of many planets changed by a Stellaron. Oh, it''s a shame I never got to witness how far it fell at the time.',
        '{sp:0}Pull in three.'
    )
}
if ($Quick) { $chat = @($chat | Select-Object -First 3) }
$n = 0
foreach ($line in $chat) {
    $n++
    $short = $line -replace '\|c[0-9a-fA-F]{8}|\|r|\|H[^|]*\|h|\|h', ''
    if ($short.Length -gt 42) { $short = $short.Substring(0, 40) + '..' }
    Invoke-Line ("{0}. {1}" -f $n, $short) $line
}

Write-Host ''
Write-Host '== Lines queued back to back, then one stopped part way' -ForegroundColor Cyan
$queue = New-Object -ComObject SAPI.SpVoice
$queue.Voice = Get-VoiceToken
$queue.Rate = $Rate
$queue.Volume = $Volume
if ($NoPlay) {
    $format = New-Object -ComObject SAPI.SpAudioFormat
    $format.Type = 26
    $qstream = New-Object -ComObject SAPI.SpFileStream
    $qstream.Format = $format
    $qstream.Open((Join-Path $OutDir 'queued.wav'), 3)
    $queue.AudioOutputStream = $qstream
}
$burst = @('Heal me!', 'Interrupt the caster.', 'Wipe it, run back.')
$started = Get-Date
foreach ($line in $burst) {
    [void]$queue.Speak('<bookmark mark="Start"/>{sp:0}' + (ConvertTo-XmlText $line) + '<bookmark mark="End"/>', $SVSFIsXML + $SVSFlagsAsync)
}
[void]$queue.WaitUntilDone(120000)
Write-Host ("       {0} lines queued at once: all said in {1:N2} s" -f $burst.Count, ((Get-Date) - $started).TotalSeconds)
$long = 'This is a long line that the game stops part way, as when the addon skips a message or a new boss warning pushes it out. Nothing of it should be heard after the stop.'
[void]$queue.Speak('<bookmark mark="Start"/>{sp:0}' + $long + '<bookmark mark="End"/>', $SVSFIsXML + $SVSFlagsAsync)
Start-Sleep -Milliseconds 1500
$stopAt = Get-Date
[void]$queue.Speak('', $SVSFPurgeBeforeSpeak)
$stopped = $queue.WaitUntilDone(10000)
$stopMs = [int]((Get-Date) - $stopAt).TotalMilliseconds
Write-Check 'stop part way' ($stopped -and $stopMs -lt 1000) "speech stopped $stopMs ms after the stop"
if ($NoPlay) { $qstream.Close() }

# ---- 3. Report -----------------------------------------------------------------------------------
Write-Host ''
Write-Host '== Each line (Seconds: the whole Speak call; FirstAudioMs: from the voice''s log)' -ForegroundColor Cyan
$results | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
$serverLines = @(Get-LogSince $ServerLog $serverFrom | Where-Object { $_ -match "INFO line " })
if ($serverLines.Count) {
    Write-Host '== The server''s view (which voice said each line, and how long it took; the speed is in qwen.log)' -ForegroundColor Cyan
    $serverLines | ForEach-Object { Write-Host ('  ' + ($_ -replace '^\S+ \S+ INFO ', '')) }
}
if ($NoPlay) { Write-Host "WAV files: $OutDir" }
Write-Host ''
if ($failed.Count) {
    Write-Host "FAILED: $($failed -join ', ')" -ForegroundColor Red
    $next = if ($failed.Count -eq 1 -and $failed[0] -eq 'server ready' -and $again) { $again } else { "'Kafka Doctor' on the desktop finds the cause and says what to do." }
    Write-Host $next -ForegroundColor Yellow
    exit 1
}
$backup = @($results | Where-Object { $_.Note -eq 'BACKUP voice' })
if ($backup.Count) {
    $said = @($results | Where-Object { $_.Note -or $null -ne $_.FirstAudioMs }).Count   # not the ones that are silent on purpose
    Write-Host ("Every line was said, but {0} of {1} in the backup voice, not this Kafka's: the TTS server brought no audio in time. 'Kafka Doctor' on the desktop finds out why." -f $backup.Count, $said) -ForegroundColor Yellow
    exit 0
}
$byPiper = @($serverLines | Where-Object { $_ -match ': piper, ' })
if ($byPiper.Count) {
    $why = if ("$($health.state)" -eq 'ready') { "her real voice is loaded, but brought no audio in time. Close other programs that use the graphics card and run this again, or pick a lighter model in the app's Models tab." }
           else { 'her real voice was not ready yet. Run this again once the icon by the clock has no dot.' }
    Write-Host ("Every line was said, but {0} of {1} in her Piper voice: {2}" -f $byPiper.Count, $serverLines.Count, $why) -ForegroundColor Yellow
    exit 0
}
if ($NoPlay) { Write-Host 'Everything WoW and the addon do with the voice worked.' -ForegroundColor Green }
else { Write-Host 'No check failed. You should have heard the raid lines in Kafka''s voice, and nothing for the muted and volume 0 lines.' -ForegroundColor Green }
exit 0
