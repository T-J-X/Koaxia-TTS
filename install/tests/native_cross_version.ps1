# Optional build-side trial. Use the later checkout and two trusted, extracted
# dry-run artifacts. Never invoke a program from either archive.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$EarlierFull,
    [Parameter(Mandatory=$true)][string]$LaterSmall
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

function Get-TrialFolder([string]$Path) {
    # As in native_measures.ps1, check each directory before going inside it.
    $absolute = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
    $at = [IO.Path]::GetPathRoot($absolute)
    if ($at -notmatch '^(?:[a-z]:\\|/)$' -or [IO.DriveInfo]::new($at).DriveType -eq 'Network') {
        throw 'Use a local folder for the offline trial.'
    }
    foreach ($part in $absolute.Substring($at.Length).TrimEnd([char[]]'\/') -split '[/\\]') {
        if (-not $part -or $part -match '[:/\\]|[. ]$') { throw 'Invalid folder name.' }
        $at = [IO.Path]::Combine($at, $part)
        $flags = [IO.File]::GetAttributes($at)
        if (-not ($flags -band [IO.FileAttributes]::Directory) -or ($flags -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'Expected an unpacked kit directory without links.'
        }
    }
    return $at
}

function Get-TrialVersion([string]$Folder) {
    # The installer has checked this stamp against its own inventory. As in
    # native_lifecycle.ps1, only a complete, canonical Beta stamp is eligible.
    $stamp = [IO.File]::ReadAllText((Join-Path $Folder 'kit-version.txt'))
    if ($stamp -cnotmatch '\Av(0\.[1-9][0-9]{0,3}00\.(?:0|[1-9][0-9]{0,5}))\n\z') {
        throw 'Expected a complete Beta version.'
    }
    return [version]$Matches[1]
}

$full = Get-TrialFolder $EarlierFull
$small = Get-TrialFolder $LaterSmall
# Resolve both arguments before switching to the trusted checkout for Cargo.
# As in kit.yml, preflight verifies both layouts and hashes the reused files.
Push-Location -LiteralPath (Split-Path (Split-Path $PSScriptRoot))
try {
    cargo run --locked --offline --release --manifest-path app/Cargo.toml -p kafka_app_core --example kit_preflight '--' $full $small
    if ($LASTEXITCODE -ne 0) { throw "Native kit preflight failed ($LASTEXITCODE)." }
} finally { Pop-Location }

$old = Get-TrialVersion $full
$new = Get-TrialVersion $small
if ($new -le $old) { throw 'The small update must be newer than the full kit.' }
$before = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $full 'app\Koaxia TTS.exe')).Hash
$after = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $small 'app\Koaxia TTS.exe')).Hash
if ($before -eq $after) { throw 'Use two builds with different app bytes for this trial.' }
Write-Host "Read-only preflight passed for full v$old and small v$new. No installation was performed."
Write-Host "App SHA-256 before $before"
Write-Host "App SHA-256 after  $after"
