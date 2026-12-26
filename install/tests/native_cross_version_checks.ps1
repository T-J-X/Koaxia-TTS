# Tiny stand-ins for the order and payload checks only. No kits or builds needed.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$trial = Join-Path $PSScriptRoot 'native_cross_version.ps1'
$work = Join-Path ([IO.Path]::GetTempPath()) ('Koaxia pair ' + [guid]::NewGuid().ToString('N'))
$fixture = @{ Calls = 0; Code = 0 }

function cargo {
    $expected = @('run', '--locked', '--offline', '--release', '--manifest-path', 'app/Cargo.toml',
        '-p', 'kafka_app_core', '--example', 'kit_preflight', '--', $first, $second)
    if (($args -join '|') -cne ($expected -join '|') -or (Get-Location).Path -ne $repo) {
        throw 'Preflight must use the trusted checkout and both folders in order.'
    }
    $fixture.Calls++
    Set-Variable -Scope 1 -Name LASTEXITCODE -Value $fixture.Code
}

function Check-Pair([string]$From, [string]$To, [string]$ErrorText = '', [string]$App = 'next') {
    $fixture.Calls = 0
    [IO.File]::WriteAllText((Join-Path $first 'kit-version.txt'), $From + [char]10)
    [IO.File]::WriteAllText((Join-Path $second 'kit-version.txt'), $To + [char]10)
    [IO.File]::WriteAllText((Join-Path $second 'app\Koaxia TTS.exe'), $App)
    $failure = ''
    try {
        & $trial -EarlierFull 'earlier kit' -LaterSmall 'small update' 6>$null
    } catch { $failure = $_.Exception.Message }
    if ($fixture.Calls -ne 1 -or (Get-Location).Path -ne $work -or $failure -cne $ErrorText) {
        throw "Unexpected result for $From to $To ($failure)."
    }
}

$repo = Split-Path (Split-Path $PSScriptRoot)
$first = Join-Path $work 'earlier kit'
$second = Join-Path $work 'small update'
foreach ($folder in $first, $second) { [void][IO.Directory]::CreateDirectory((Join-Path $folder 'app')) }
[IO.File]::WriteAllText((Join-Path $first 'app\Koaxia TTS.exe'), 'last')
Push-Location -LiteralPath $work
try {
    try {
        & $trial -EarlierFull 'earlier kit\app\Koaxia TTS.exe' -LaterSmall 'small update'
        throw 'Accepted an app file as a kit directory.'
    } catch {
        if ($fixture.Calls -ne 0 -or $_.Exception.Message -cne 'Expected an unpacked kit directory without links.') { throw }
    }
    Check-Pair 'v0.100.9' 'v0.100.10'
    Check-Pair 'v0.100.12' 'v0.200.0'
    $order = 'The small update must be newer than the full kit.'
    Check-Pair 'v0.100.0' 'v0.100.0' $order
    Check-Pair 'v0.100.10' 'v0.100.9' $order
    Check-Pair 'v0.200.0' 'v0.100.12' $order
    Check-Pair 'v0.100.0' 'v0.100.1' 'Use two builds with different app bytes for this trial.' 'last'
    foreach ($bad in 'v0.13.8', 'v0.101.0', 'v0.100.01', 'V0.100.1', "unfinished`nv0.100.1") {
        Check-Pair $bad 'v0.200.0' 'Expected a complete Beta version.'
        Check-Pair 'v0.100.0' $bad 'Expected a complete Beta version.'
    }
    $fixture.Code = 1
    Check-Pair 'v0.100.0' 'v0.100.1' 'Native kit preflight failed (1).'
    $fixture.Code = 101
    Check-Pair 'v0.13.8' 'v0.100.1' 'Native kit preflight failed (101).'
} finally {
    Pop-Location
    Remove-Item -LiteralPath $work -Recurse -Force
}
Write-Host 'The offline cross-version trial checks passed.'
