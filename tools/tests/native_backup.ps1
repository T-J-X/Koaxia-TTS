# CI only. Python drives the pipes. The app and its helper run with an empty PATH.
param(
    [Parameter(Mandatory = $true)][string]$App,
    [Parameter(Mandatory = $true)][string]$Phonemes,
    [Parameter(Mandatory = $true)][string]$Runtime,
    [switch]$Latency,
    [string]$Sovits
)
$ErrorActionPreference = 'Stop'
$python = Get-Command -Name python -CommandType Application | Select-Object -First 1
$extra = @()
if ($Latency) { $extra += '--latency' }
if ($Sovits) { $extra += @('--sovits', (Resolve-Path -LiteralPath $Sovits).ProviderPath) }
& $python.Source -I -B (Join-Path $PSScriptRoot 'native_backup.py') `
    --app (Resolve-Path -LiteralPath $App).ProviderPath `
    --phonemes (Resolve-Path -LiteralPath $Phonemes).ProviderPath `
    --runtime (Resolve-Path -LiteralPath $Runtime).ProviderPath @extra
if ($LASTEXITCODE -ne 0) { throw 'The native backup voice check failed' }
