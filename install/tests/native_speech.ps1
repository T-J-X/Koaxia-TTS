# A separate client, like a game. Exit before the next install so SAPI releases the bridge DLL.
param([string]$Stage)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or $env:DRY_RUN -ne 'true' -or
    $env:RUNNER_OS -ne 'Windows' -or $PSVersionTable.PSVersion.Major -ne 5 -or -not [Environment]::Is64BitProcess) {
    throw 'This speech test is for the disposable Windows runner.'
}

# The DLL reads this environment variable once. Give this process a new empty
# directory before constructing SpVoice. Never open a player's normal log.
function Invoke-BridgeTrial([scriptblock]$Trial) {
    $saved = $env:KAFKA_TTS_LOG_DIR
    $dir = Join-Path ([IO.Path]::GetTempPath()) ('koaxia-sapi-' + [guid]::NewGuid().ToString('N'))
    $log = Join-Path $dir 'bridge.log'
    [void](New-Item -ItemType Directory -Path $dir)
    try {
        $env:KAFKA_TTS_LOG_DIR = $dir
        & $Trial $log
    } finally {
        $env:KAFKA_TTS_LOG_DIR = $saved
        [IO.File]::Delete($log)
        [IO.Directory]::Delete($dir)
    }
}

# bridge/src/log.rs writes UTF-8, a whole UTC second and the in-process DLL's
# process ID. engine.rs prints Duration with {:.0?}. Retain its original unit
# so a value rounded to seconds never looks precise to a millisecond.
function Get-BridgeFirstPcm([string]$Log, [string]$Line, [datetime]$Began, [datetime]$Ended, [double]$SpeakMs) {
    try {
        $file = [IO.FileInfo]::new($Log)
        if (-not $file.Exists -or $file.Length -gt 64KB -or $file.Attributes -band [IO.FileAttributes]::ReparsePoint -or
            $file.LastWriteTimeUtc -lt $Began.AddSeconds(-1) -or $file.LastWriteTimeUtc -gt $Ended.AddSeconds(1)) { return }
        $utf8 = [Text.UTF8Encoding]::new($false, $true)
        $rows = @([IO.File]::ReadAllLines($Log, $utf8) | Where-Object { $_.Contains(" [$PID] said ") })
        if ($rows.Count -ne 1) { return }
        $unit = 'ms|us|\u00B5s|ns|s'
        $pattern = '\A(?<clock>[0-9]{2}:[0-9]{2}:[0-9]{2})Z \[' + $PID + '\] said "' + [regex]::Escape($Line) +
            '" in (?<total>[1-9][0-9]{0,3})(?<scale>' + $unit + ') \(first audio after ' +
            '(?<value>[1-9][0-9]{0,3})(?<unit>' + $unit + '), (?:0\.[2-9]|[1-9][0-9]*\.[0-9]) s of speech\)\z'
        if ($rows[0] -cnotmatch $pattern) { return }

        # A synchronous call can cross midnight. A timestamp names a one-second interval.
        $clock = [TimeSpan]::ParseExact($Matches.clock, 'hh\:mm\:ss', [Globalization.CultureInfo]::InvariantCulture)
        $at = $Began.Date.Add($clock)
        if ($at.AddSeconds(1) -le $Began) { $at = $at.AddDays(1) }
        if ($at -gt $Ended -or $Ended -lt $Began) { return }

        $n = [int]$Matches.value
        $name = $Matches.unit.Replace([char]0xB5, [char]'u')
        $ms = @{ s = 1000; ms = 1; us = 0.001; ns = 0.000001 }
        $total = [int]$Matches.total
        $scale = $Matches.scale.Replace([char]0xB5, [char]'u')
        # Each clock is rounded independently. Rule out a first sample after completion.
        $minimum = [Math]::Max(1.0, $n - 0.5) * $ms[$name]
        $maximum = ($total + 0.5) * $ms[$scale]
        if ($n -gt 1000 -or $total -gt 1000 -or $minimum -gt $maximum -or $minimum -gt $SpeakMs -or
            ($at.AddSeconds(1) - $Began).TotalMilliseconds -lt $minimum) { return }
        return "$n $name"
    } catch { return } # A failed read must not expose the log, the words or the path.
}

# The disk cache survives repair, updates and uninstall. Give each stage its
# own short sentence, with different words even after text normalisation.
function Get-TrialLine([string]$Stage) {
    switch -CaseSensitive ($Stage) {
        'Direct'     { return 'The bridge is ready for the next line.' }
        'Repair'     { return 'The gate is open for the next group.' }
        'Small'      { return 'Wait for the party by the river.' }
        'Rollback'   { return 'Follow the road back to the tower.' }
        'Refusal'    { return 'The camp is safe for the night.' }
        'Clean'      { return 'Take the path to the old mill.' }
        'PowerShell' { return 'Cross the square and turn left.' }
        'Rust'       { return 'Stay together on the stairs.' }
        default      { throw 'Unknown speech trial stage.' }
    }
}

function Test-MemoryLine($Voice, $Stream, [string]$Log, [string]$Stage) {
    $line = Get-TrialLine $Stage
    $began = [datetime]::UtcNow
    $watch = [Diagnostics.Stopwatch]::StartNew()
    [void]$Voice.Speak($line, 16)   # synchronous plain text
    $watch.Stop()
    $ended = [datetime]::UtcNow
    [byte[]]$samples = $Stream.GetData()
    $signal = $false
    for ($i = 0; $i + 1 -lt $samples.Length; $i += 2) {
        if ([Math]::Abs([int][BitConverter]::ToInt16($samples, $i)) -gt 64) { $signal = $true; break }
    }
    if ($samples.Length -lt 9600 -or -not $signal) { throw 'SAPI returned silence or less than 200 ms of speech.' }
    Write-Host "SAPI returned $($samples.Length) bytes of non-silent PCM in memory."
    Write-Host ('[measured] Synchronous SAPI Speak returned in {0:F1} ms. This memory stream excludes speaker playback.' -f
        $watch.Elapsed.TotalMilliseconds)
    $first = Get-BridgeFirstPcm $Log $line $began $ended $watch.Elapsed.TotalMilliseconds
    if ($first) {
        # pipe.rs::speak or client.rs::speak_tcp to client.rs::play, immediately before sink.write.
        Write-Host ("[as reported] Bridge first PCM $first (rounded). Timing starts before pipe request setup or TCP connect " +
            'and ends at the first parsed PCM samples, before the SAPI write.')
    } else {
        Write-Host 'Bridge first PCM unavailable. Expected one current timing for this line.'
    }
}

try {
    Invoke-BridgeTrial {
        param($Log)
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
        Test-MemoryLine $voice $stream $Log $Stage
    }
} catch {
    Write-Host 'SAPI check failed. Check the installed token, temporary log access and minimum 200 ms of non-silent PCM.'
    exit 1
}
