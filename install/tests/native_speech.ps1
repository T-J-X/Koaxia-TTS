# A separate client, like a game. Exit before the next install so SAPI releases the bridge DLL.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or $env:DRY_RUN -ne 'true' -or
    $env:RUNNER_OS -ne 'Windows' -or $PSVersionTable.PSVersion.Major -ne 5 -or -not [Environment]::Is64BitProcess) {
    throw 'This speech test is for the disposable Windows runner.'
}
$key = 'HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Voices\Tokens\SpokenPlayers_kafka'
$voice = New-Object -ComObject SAPI.SpVoice
$found = $false
foreach ($token in $voice.GetVoices()) {
    if ($token.Id -eq $key -and $token.GetDescription() -eq 'Spoken Players Kafka') {
        $voice.Voice = $token
        $found = $true
        break
    }
}
if (-not $found) { throw 'Windows does not list the installed Kafka token.' }

# A hosted runner has no speakers. Keep the PCM only in memory for this process.
$format = New-Object -ComObject SAPI.SpAudioFormat
$format.Type = 26   # SAFT24kHz16BitMono
$stream = New-Object -ComObject SAPI.SpMemoryStream
$stream.Format = $format
$voice.AudioOutputStream = $stream
[void]$voice.Speak('The bridge is ready for the next line.', 16)   # synchronous plain text
[byte[]]$samples = $stream.GetData()
$signal = $false
for ($i = 0; $i + 1 -lt $samples.Length; $i += 2) {
    if ([Math]::Abs([int][BitConverter]::ToInt16($samples, $i)) -gt 64) { $signal = $true; break }
}
if ($samples.Length -lt 9600 -or -not $signal) { throw 'SAPI returned silence or less than 200 ms of speech.' }
Write-Host "SAPI returned $($samples.Length) bytes of non-silent PCM in memory."
