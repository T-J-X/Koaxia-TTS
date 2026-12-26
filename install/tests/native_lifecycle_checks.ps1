# Exercise the dry-run checks without running any installer, starting speech or touching registration.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$source = Join-Path $PSScriptRoot 'native_lifecycle.ps1'
$errors = $null
$tree = [Management.Automation.Language.Parser]::ParseFile($source, [ref]$null, [ref]$errors)
if ($errors) { throw "$errors" }
foreach ($name in 'Require', 'Assert-File', 'Expand-SmallUpdate', 'Test-ReadyVoice', 'Test-PrimaryLine') {
    $fn = $tree.Find({ param($node)
        $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -ceq $name
    }, $false)
    if (-not $fn) { throw "Missing function $name" }
    . ([scriptblock]::Create($fn.Extent.Text))
}

function Health([int]$Primary) {
    return @{
        supervisor = @{ pid = 30 }; worker = @{ pid = 71 }
        lines_by_voice = @{ qwen = $Primary; piper = 2 }
        state = 'ready'; voice = 'qwen'; backend = 'sovits-v2pro (CPU)'
        lines = $Primary; cache_hits = 1
        model_id = 'sovits-v2pro'; last_line = $null
    }
}
$before = Health 4
Require (Test-PrimaryLine $before (Health 5)) 'one new primary line with the text hidden'
Require (-not (Test-PrimaryLine $before (Health 5) -Repeat)) 'a fresh line counted as a repeat'
$after = Health 5
$after.lines = 4
Require (-not (Test-PrimaryLine $before $after)) 'the worker has not reported the new line yet'
Require (-not (Test-PrimaryLine $after (Health 6))) 'stale snapshot before the call'
$after.lines = 5
$after.cache_hits = 2L
Require (-not (Test-PrimaryLine $before $after)) 'a cache hit counted as fresh synthesis'
Require (Test-PrimaryLine $before $after -Repeat) 'one deliberate cache hit'
foreach ($bad in $null, '1', 0, 3) {
    $after.cache_hits = $bad
    Require (-not (Test-PrimaryLine $before $after)) 'invalid hit count for a fresh line'
    Require (-not (Test-PrimaryLine $before $after -Repeat)) 'invalid hit count for a repeat'
}
$after = Health 5
$after.backend = 'sovits-v2pro (DirectML)'
Require (-not (Test-PrimaryLine $before $after)) 'changed backend'
Require (-not (Test-PrimaryLine $before $null)) 'no health'
foreach ($count in 3, 4, 6) { Require (-not (Test-PrimaryLine $before (Health $count))) 'wrong line count' }
foreach ($field in 'supervisor', 'worker') {
    $after = Health 5
    $after[$field].pid++
    Require (-not (Test-PrimaryLine $before $after)) 'changed process'
}
$after = Health 5
$after.lines_by_voice.piper++
Require (-not (Test-PrimaryLine $before $after)) 'backup line'
$after = Health 5
$after.last_line = @{ voice = 'qwen' }
Require (-not (Test-PrimaryLine $before $after)) 'private line visible over TCP'
$after = Health 5
$after.model_id = 'other'
Require (-not (Test-PrimaryLine $before $after)) 'wrong voice'

function Reject-Update([string]$Reason) {
    try {
        Expand-SmallUpdate
    } catch {
        if ($_.Exception.Message -notlike "*$Reason*") { throw }
        return
    }
    throw "Update accepted despite $Reason"
}
$system = Split-Path (Get-Command tar.exe -CommandType Application | Select-Object -First 1).Source
$work = Join-Path ([IO.Path]::GetTempPath()) ('Koaxia layout ' + [guid]::NewGuid().ToString('N'))
[void](New-Item -ItemType Directory -Path $work)
try {
    $kit = Join-Path $work 'full'
    $small = Join-Path $work 'KafkaTTS_update'
    $smallApp = Join-Path $small 'app\Koaxia TTS.exe'
    $updates = Join-Path $work 'archives'
    $archive = Join-Path $updates 'small.zip'
    $manifest = 'native-files.sha256'
    $installedHashes = @{}
    $lf = [char]10
    $sizes = "4 app/Koaxia TTS.exe$lf" + "4 $manifest$lf"
    [void][IO.Directory]::CreateDirectory($updates)
    foreach ($dir in $kit, $small) {
        [void][IO.Directory]::CreateDirectory((Join-Path $dir 'app'))
        [IO.File]::WriteAllText((Join-Path $dir 'app\Koaxia TTS.exe'), 'test')
        [IO.File]::WriteAllText((Join-Path $dir $manifest), 'hash')
    }
    [IO.File]::WriteAllText((Join-Path $kit 'kit-manifest.txt'), $sizes + "7 piper/voice$lf" + "9 voices/sovits-v2pro/voice$lf")
    [IO.File]::WriteAllText((Join-Path $small 'kit-manifest.txt'), $sizes)
    $installedHashes[$manifest] = @{ Hash = (Get-FileHash -LiteralPath (Join-Path $kit $manifest)).Hash }
    & "$system\tar.exe" --format zip -cf $archive -C $work 'KafkaTTS_update'
    Require ($LASTEXITCODE -eq 0) 'could not build the small test archive'
    Remove-Item -LiteralPath $small -Recurse -Force
    $pin = Join-Path $updates 'small.zip.sha256'
    [IO.File]::WriteAllText($pin, ('0' * 64) + "  small.zip$lf")
    Reject-Update 'wrong small archive hash'
    Require (-not (Test-Path -LiteralPath $small)) 'bad hash allowed extraction'
    [IO.File]::WriteAllText($pin, (Get-FileHash -LiteralPath $archive).Hash.ToLowerInvariant() + "  small.zip$lf")
    Expand-SmallUpdate
    Remove-Item -LiteralPath $small -Recurse -Force
    [IO.File]::WriteAllText((Join-Path $kit 'app\Koaxia TTS.exe'), 'edit')
    Reject-Update 'size or SHA-256 differs'
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
Write-Host 'The small archive checks and private health counters passed.'

& (Join-Path $PSScriptRoot 'native_cross_version_checks.ps1')
