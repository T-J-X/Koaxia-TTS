# Only the helpers. Never run the hosted test or create a real SAPI object.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$source = Join-Path $PSScriptRoot 'native_speech.ps1'
$errors = $null
$tree = [Management.Automation.Language.Parser]::ParseFile($source, [ref]$null, [ref]$errors)
if ($errors) { throw 'The SAPI trial did not parse.' }
foreach ($name in 'Invoke-BridgeTrial', 'Get-BridgeFirstPcm', 'Get-TrialLine', 'Test-MemoryLine') {
    $fn = $tree.Find({ param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq $name
    }, $false)
    if (-not $fn) { throw "Missing test helper $name" }
    . ([scriptblock]::Create($fn.Extent.Text))
}

function Check-Timing([string[]]$Rows, [string]$Expected, [datetime]$Modified = $end) {
    [IO.File]::WriteAllLines($log, $Rows, [Text.UTF8Encoding]::new($false))
    [IO.File]::SetLastWriteTimeUtc($log, $Modified)
    $actual = Get-BridgeFirstPcm $log $phrase $start $end 1600
    if ("$actual" -cne $Expected) { throw 'Incorrect bridge timing or ambiguous log accepted.' }
}

function Check-Rejected($Client) {
    try { Test-MemoryLine $Client $Client $Client.Log 'Direct' } catch {
        if ($_.Exception.Message -ceq 'SAPI returned silence or less than 200 ms of speech.') { return }
        throw 'Unexpected memory stream failure.'
    }
    throw 'Accepted a short or silent sample.'
}

$original = $env:KAFKA_TTS_LOG_DIR
$capture = @{}
Invoke-BridgeTrial {
    param($Log)
    $capture.Dir = $env:KAFKA_TTS_LOG_DIR
    if ($capture.Dir -eq $original -or [IO.Directory]::GetFileSystemEntries($capture.Dir).Length -ne 0) {
        throw 'Expected an isolated, empty log folder.'
    }
    $start = [datetime]::new(2026, 1, 31, 23, 59, 58, 800, [DateTimeKind]::Utc)
    $end = $start.AddMilliseconds(1600)
    $phrase = 'Test [one].'
    $header = '00:00:00Z [' + $PID + '] said "' + $phrase + '" in 2s (first audio after '
    $tail = ', 0.2 s of speech)'
    $one = $header + '963ms' + $tail
    $noise = "23:59:58Z [$PID] loaded into a private folder"
    if (Get-BridgeFirstPcm $log $phrase $start $end 1600) { throw 'Invented a timing with no log.' }
    Check-Timing @($noise, $one) '963 ms'
    Check-Timing $one.Replace('in 2s', 'in 7ms') ''
    Check-Timing $one.Replace('in 2s', 'in 1s') '963 ms'
    $earlier = $one.Replace('00:00:00Z', '23:59:58Z')
    Check-Timing $earlier ''   # this second ends less than 963 ms into the trial
    Check-Timing $earlier.Replace('in 2s', 'in 25ms').Replace('963ms', '21ms') '21 ms'
    Check-Timing ($header + '2s' + $tail) '2 s'   # 1.6 seconds can round up to two
    Check-Timing ($header + '1000ms' + $tail) '1000 ms'
    Check-Timing ($header + '8us' + $tail) '8 us'
    Check-Timing ($header + '8' + [char]0xB5 + 's' + $tail) '8 us'
    Check-Timing ($header + '42ns' + $tail) '42 ns'
    foreach ($bad in '0ns', '3s', '1001ms', '4.25s', '-9ms', '45', '3MS', '8ms private') {
        Check-Timing ($header + $bad + $tail) ''
    }
    Check-Timing @($one, $one) ''
    Check-Timing @($one, ($header + 'unknown')) ''
    Check-Timing @($one, $one.Replace("[$PID]", '[0]')) '963 ms'
    Check-Timing $noise ''
    Check-Timing $one.Replace($phrase, 'Test done.') ''
    Check-Timing $one.Replace("[$PID]", '[0]') ''
    Check-Timing $one.Replace('00:00:00Z', '23:59:57Z') ''
    Check-Timing $one.Replace('00:00:00Z', '00:00:01Z') ''
    Check-Timing $one.Replace('00:00:00Z', '24:00:00Z') ''
    Check-Timing $one.Replace('0.2 s of speech', '0.0 s of speech') ''
    Check-Timing $one '' $end.AddDays(-1)
    Check-Timing $one '' $end.AddDays(1)
    Check-Timing ($one + ' private') ''
    Check-Timing @(('x' * 64KB), $one) ''

    $client = [pscustomobject]@{ Log = $log; Text = ''; Pcm = [byte[]]::new(9600); Record = $true }
    $client | Add-Member ScriptMethod Speak {
        param($Text, $Flags)
        if ($Flags -ne 16) { throw 'Expected synchronous plain text.' }
        $this.Text = $Text
        $clock = [datetime]::UtcNow.ToString('HH:mm:ss', [Globalization.CultureInfo]::InvariantCulture)
        $row = '{0}Z [{1}] said "{2}" in 1ms (first audio after 1ns, 0.2 s of speech)' -f $clock, $PID, $Text
        if ($this.Record) { [IO.File]::WriteAllLines($this.Log, [string[]]@($noise, $row)) }
    }
    $client | Add-Member ScriptMethod GetData { return ,$this.Pcm }
    $client.Pcm[0] = 65
    $seen = @{}
    foreach ($stage in 'Direct', 'Repair', 'Small', 'Rollback', 'Refusal', 'Clean', 'PowerShell', 'Rust') {
        $report = @(Test-MemoryLine $client $client $log $stage 6>&1) -join ' '
        # The bridge previews at most 60 characters. Keep distinct plain words.
        $words = $client.Text.TrimEnd('.')
        if ($client.Text.Length -gt 60 -or $client.Text -cnotmatch '^[A-Za-z ]+\.$' -or $seen.ContainsKey($words)) {
            throw 'Expected a different short sentence for every fresh synthesis.'
        }
        $seen.Add($words, $stage)
        if ($report.Contains($client.Text)) { throw 'Leaked trial text.' }
    }
    if ($seen[(Get-TrialLine 'Direct').TrimEnd('.')] -ne 'Direct') { throw 'The repeat must reuse the first line.' }
    try { Get-TrialLine 'other'; throw 'Accepted an unknown stage.' } catch {
        if ($_.Exception.Message -cne 'Unknown speech trial stage.') { throw }
    }
    if ($report -notmatch 'Synchronous SAPI Speak returned in [0-9.,]+ ms' -or
        $report -notmatch 'Bridge first PCM 1 ns \(rounded\)' -or $report -notmatch 'excludes speaker playback' -or
        $report -notmatch 'before pipe request setup or TCP connect' -or $report -notmatch 'before the SAPI write' -or
        $report.Contains($client.Text) -or $report.Contains("[$PID]") -or $report.Contains($capture.Dir) -or
        $report.Contains('private')) { throw 'Incorrect or unredacted timing report.' }
    $client.Pcm[0] = 64
    Check-Rejected $client
    $client.Pcm = [byte[]]::new(9598)
    $client.Pcm[0] = 65
    Check-Rejected $client
    $client.Record = $false
    [IO.File]::Delete($log)
    $client.Pcm = [byte[]]::new(9600)
    $client.Pcm[1] = 128
    $report = @(Test-MemoryLine $client $client $log 'Direct' 6>&1) -join ' '
    if ($report -notmatch 'Bridge first PCM unavailable' -or $report -notmatch 'Synchronous SAPI Speak returned') {
        throw 'A missing bridge timing must leave the independent Speak time intact.'
    }
}
if ($env:KAFKA_TTS_LOG_DIR -ne $original -or [IO.Directory]::Exists($capture.Dir)) { throw 'Trial cleanup failed.' }
try {
    Invoke-BridgeTrial {
        param($Log)
        $capture.Failed = $env:KAFKA_TTS_LOG_DIR
        [IO.File]::WriteAllText($Log, 'private')
        throw 'Simulated failure'
    }
} catch {
    if ($_.Exception.Message -cne 'Simulated failure') { throw 'Unexpected trial failure.' }
}
if ($env:KAFKA_TTS_LOG_DIR -ne $original -or $capture.Failed -eq $capture.Dir -or [IO.Directory]::Exists($capture.Failed)) {
    throw 'Failed trial cleanup did not restore the environment and remove its own log.'
}
Write-Host 'SAPI timing units, expiry, redaction, PCM checks and cleanup passed with a simulated client.'
