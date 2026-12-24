<#
.SYNOPSIS
  Shared by sapi_smoke.ps1 (the voice through the Python server, over HTTP) and sapi_pipe.ps1 (through the
  Rust server, over its named pipe) and sapi_sovits.ps1 (the same with GPT-SoVITS as the voice): the built DLL as a real SAPI voice, the way WoW uses it. Dot-source it
  with $Port (the server's) and $Work (a folder of the run's own) set.

  The COM class and the test voice go under HKLM exactly as install.ps1 writes them (SAPI lists no per-user
  voices, and elevated programs ignore per-user COM classes), so it needs administrator rights.
#>
$Clsid = '{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}'
$ClassKey = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid"
$TokenKey = 'HKLM:\SOFTWARE\Microsoft\Speech\Voices\Tokens\KafkaTTS_Smoke'
$VoiceName = 'Kafka Smoke Test'
# The TTS server's pipe for this user: each account on a PC has its own (owner::my_pipe_name in the bridge).
$PipeName = "KafkaTTS-$([Security.Principal.WindowsIdentity]::GetCurrent().User.Value)"
$env:KAFKA_TTS_LOG_DIR = $Work   # the DLL logs here (it runs in this process)
$SettingsKey = 'HKCU:\SOFTWARE\KafkaTTS'
$failures = @()

function Check([string]$name, [bool]$ok, [string]$detail) {
    $mark = if ($ok) { 'ok  ' } else { 'FAIL' }
    Write-Host ("[{0}] {1}: {2}" -f $mark, $name, $detail)
    if (-not $ok) { $script:failures += $name }
}

# What players run is chosen here.
function Get-Setting([string]$name) { (Get-ItemProperty $SettingsKey -Name $name -ErrorAction SilentlyContinue).$name }
function Set-Setting([string]$name, $value) {
    if ($null -eq $value) { Remove-ItemProperty $SettingsKey -Name $name -ErrorAction SilentlyContinue; return }
    if (-not (Test-Path $SettingsKey)) { New-Item $SettingsKey -Force | Out-Null }
    Set-ItemProperty $SettingsKey -Name $name -Value $value
}

# Whether a server has the pipe. Listed, not opened (Test-Path would connect to it); by pattern, as other programs' pipes
# may have names .NET refuses. Windows lists no pipe whose server has gone, also while a client still holds its end.
function Test-PipeThere { @([IO.Directory]::GetFiles('\\.\pipe\', "$PipeName*") | Where-Object { $_ -eq "\\.\pipe\$PipeName" }).Count -gt 0 }

# Runs one check; an exception fails that check (with its message) instead of the whole run.
function Try-Check([string]$name, [scriptblock]$body) {
    try { & $body } catch { Check $name $false "threw: $($_.Exception.Message)" }
}

# The class an installed voice had before Register-TestVoice, for Unregister-TestVoice to put back.
$installedDll = (Get-ItemProperty "$ClassKey\InprocServer32" -ErrorAction SilentlyContinue).'(default)'

function Register-TestVoice([string]$engine) {
    if (-not (Test-Path "$ClassKey\InprocServer32")) { New-Item "$ClassKey\InprocServer32" -Force | Out-Null }
    Set-ItemProperty "$ClassKey\InprocServer32" -Name '(default)' -Value $engine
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
}

function Unregister-TestVoice {
    if ($installedDll) {
        Set-ItemProperty "$ClassKey\InprocServer32" -Name '(default)' -Value $installedDll
    } else {
        Remove-Item $ClassKey -Recurse -Force -ErrorAction SilentlyContinue
    }
    Remove-Item $TokenKey -Recurse -Force -ErrorAction SilentlyContinue
}

# The test voice, writing 24 kHz mono to $wav: @(voice, stream). Close the stream when the line is done.
function New-TestVoice([string]$wav, [int]$rate = 0, [int]$volume = 100) {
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
    return @($voice, $stream)
}

# Speaks $text into a 24 kHz WAV; returns @(seconds of audio, milliseconds taken).
function Speak-ToFile([string]$text, [int]$flags = 0, [int]$rate = 0, [int]$volume = 100) {
    $wav = Join-Path $Work ("line_{0}.wav" -f [guid]::NewGuid().ToString('N'))
    $voice, $stream = New-TestVoice $wav $rate $volume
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
