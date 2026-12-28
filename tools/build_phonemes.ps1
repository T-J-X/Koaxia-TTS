# Build host only. Run in a fresh checkout on Windows with CMake and MSVC.
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$Out)

$ErrorActionPreference = 'Stop'
$Out = [IO.Path]::GetFullPath($Out)
if (Test-Path -LiteralPath $Out) { throw 'Choose an empty output location.' }
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..\phonemes')
$oldTarget = $env:CARGO_TARGET_DIR
try {
    $env:CARGO_TARGET_DIR = Join-Path (Get-Location).ProviderPath 'target'
    cmake -S native -B target/native -DCMAKE_BUILD_TYPE=Release
    if ($LASTEXITCODE) { throw "CMake configure failed ($LASTEXITCODE)" }
    cmake --build target/native --config Release
    if ($LASTEXITCODE) { throw "CMake build failed ($LASTEXITCODE)" }
    cargo build --release --locked
    if ($LASTEXITCODE) { throw "Helper build failed ($LASTEXITCODE)" }
    cargo test --release --locked
    if ($LASTEXITCODE) { throw "Helper test failed ($LASTEXITCODE)" }
    New-Item -ItemType Directory -Path $Out | Out-Null
    Copy-Item -LiteralPath 'target\release\koaxia-phonemes.exe' -Destination $Out
    Copy-Item -LiteralPath 'target\native\share\espeak-ng-data' -Destination $Out -Recurse
    $exe = Join-Path $Out 'koaxia-phonemes.exe'
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
    [IO.File]::WriteAllText("$exe.sha256", "$hash  koaxia-phonemes.exe" + [char]10, [Text.Encoding]::ASCII)
} finally {
    $env:CARGO_TARGET_DIR = $oldTarget
    Pop-Location
}
