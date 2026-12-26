# Exercise the starter pack's comparison schedule without a graphics card, voice, game or installed kit.
$ErrorActionPreference = 'Stop'
$tools = Split-Path -Parent $PSScriptRoot
$temp = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
$previous = $env:KOAXIA_PACK
$previousHome = $env:USERPROFILE
try {
    $env:KOAXIA_PACK = 'ci'
    $env:USERPROFILE = $temp
    $publicFolder = Join-Path $temp 'voice'
    $ownFolder = Join-Path $temp 'my voice'
    [void](New-Item -ItemType Directory -Force -Path $publicFolder, $ownFolder)
    Copy-Item (Join-Path $tools 'sovits_pack_common.ps1') (Join-Path $temp 'common.ps1')
    $source = Get-Content -Raw -LiteralPath (Join-Path $tools 'sovits_speed_test.ps1')
    $parts = $source -split '(?m)^# One that an earlier window'
    if ($parts.Count -ne 2) { throw 'Could not isolate the measurement functions' }
    $test = Join-Path $temp 'speed-test.ps1'
    Set-Content -LiteralPath $test -Encoding Ascii -Value ($parts[0].Replace('$cuda = Find-CudaFiles', '$cuda = @{}'))
    foreach ($folder in $publicFolder, $ownFolder) {
        Set-Content (Join-Path $folder 'sovits-onnx.json') '{"format":3}'
        [void](New-Item (Join-Path $folder 't2s_step.onnx'))
    }
    [void](New-Item (Join-Path $ownFolder 't2s_step_fp16.onnx'))
    foreach ($mode in 'padding', 'chunks', 'both') {
        foreach ($path in $null, $ownFolder) {
            . $test -CompareDecoder $mode -Own $path
            $idle = Get-MeasurementFiles $ways[0] $voices[0] 'idle'
            $game = Get-MeasurementFiles $ways[0] $voices[0] 'limited'
            if (-not $idle.Keep -or $idle.Json -ne (Join-Path $idle.TakesIn 'report.json') -or
                $game.Keep -or $game.TakesIn -or $game.Json -ne (Join-Path $here 'work.json')) {
                throw 'Paired listening data should stay with the idle WAVs alone'
            }
            [void](New-Item -ItemType Directory -Path $idle.TakesIn -Force)
            try {
                Get-MeasurementFiles $ways[0] $voices[0] 'idle'
                throw 'Should have kept an earlier comparison safe'
            } catch {
                if ($_ -notlike '*comparison folder already exists*') { throw }
            }
            $optionsPicked = New-Object System.Collections.ArrayList
            function Measure-Way($Way, $Voice, $State, $Time, $Left) {
                $option = Get-Options $Way $Voice
                [void]$optionsPicked.Add($option)
                # A failed trial must never trigger a full precision retry in a paired run.
                $errorText = if ($Way.Id -ne 'directml') { 'test failure' }
                return @{ way=$Way.Id; options=$option; error=$errorText; device='DirectML'; state=$State }
            }
            function Write-Result {}
            function Save-Report {}
            Measure-State 'idle' 90
            $want = @{ padding='--pad-decoder'; chunks='--early'; both='--pad-decoder --early' }[$mode]
            $precision = if ($path) { ' --fp16' } else { '' }
            $a = "--provider directml$precision"
            $b = "--provider directml $want$precision"
            if ($takes -ne 10 -or ($optionsPicked -join ';') -ne (@($a,$b,$b,$a) -join ';')) {
                throw "Unexpected $mode comparison: $optionsPicked"
            }
        }
    }
    Set-Content (Join-Path $ownFolder 'sovits-onnx.json') '{"format":2}'
    try {
        . $test -CompareDecoder both -Own $ownFolder
        throw 'The paired run accepted a legacy model'
    } catch {
        if ($_ -notlike '*needs a format 3 voice*') { throw }
    }
} finally {
    $env:KOAXIA_PACK = $previous
    $env:USERPROFILE = $previousHome
    Remove-Item -Recurse -Force -LiteralPath $temp
}
