<#
.SYNOPSIS
  ONNX Runtime needs Microsoft's Visual C++ runtime, which a PC may not have. Here it is taken off the runner, the voice
  worker is seen to fail for the want of it, the kit's own vc_redist.x64.exe goes in by install.ps1's Install-VCRuntime
  (the installer in the exe starts the same file with the same switches; this check does not run that one), and the same
  worker speaks, with the runtime from System32. Last on a CI runner of its own: it uninstalls programs. Windows
  PowerShell 5.1, administrator rights. Exits 1 on any failure.

.DESCRIPTION
  -Exe has onnxruntime.dll and DirectML.dll beside it, as an install has. -Voice is an exported voice folder. -Redist is
  Microsoft's vc_redist.x64.exe, as tools/kit.py takes it into a kit.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Voice,
    [Parameter(Mandatory = $true)][string]$Redist
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this check uninstalls the Visual C++ runtime: run it on a CI runner' }
$install = Split-Path $PSScriptRoot -Parent
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')
. (Join-Path $PSScriptRoot 'voice_worker.ps1')
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$Voice = (Resolve-Path -LiteralPath $Voice).Path
$root = Join-Path ([IO.Path]::GetTempPath()) "kafka_vc_$PID"
$sys = Join-Path $env:SystemRoot 'System32'
$needs = 'msvcp140.dll', 'msvcp140_1.dll', 'vcruntime140.dll', 'vcruntime140_1.dll'   # what onnxruntime.dll asks for
function Get-There { return @($needs | Where-Object { Test-Path -LiteralPath (Join-Path $sys $_) }) }

# What Windows counts as installed of the runtime, version 14 (Visual Studio 2015 and later)
function Get-RuntimeEntries([string]$Named) {
    return @(Get-ChildItem 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall' -ErrorAction SilentlyContinue |
        Where-Object { "$($_.GetValue('DisplayName'))" -match $Named -and "$($_.GetValue('DisplayVersion'))" -like '14.*' })
}
# Microsoft's setup first, by its own uninstall: one that is there would have the kit's do nothing, and a newer one would refuse it
foreach ($b in Get-RuntimeEntries '^Microsoft Visual C\+\+ .*Redistributable \(x64\)') {
    $what = "$($b.GetValue('DisplayName')) ($($b.GetValue('DisplayVersion')))"   # (read first: its key goes with it)
    $setup = "$($b.GetValue('BundleCachePath'))"
    if (-not $setup -or -not (Test-Path -LiteralPath $setup)) { Write-Host "  $what has no setup of its own here: left to Windows Installer"; continue }
    $done = Start-Process -FilePath $setup -ArgumentList '/uninstall', '/quiet', '/norestart' -Wait -PassThru
    Write-Host "  took off ${what}: $($done.ExitCode)"
}
# Then what is left of its two packages, by Windows Installer (also when another program says it needs them)
foreach ($p in Get-RuntimeEntries '^Microsoft Visual C\+\+ .*X64 (Minimum|Additional) Runtime') {
    $what = "$($p.GetValue('DisplayName')) ($($p.GetValue('DisplayVersion')))"
    $done = Start-Process -FilePath (Join-Path $sys 'msiexec.exe') -ArgumentList '/x', $p.PSChildName, '/qn', '/norestart', 'IGNOREDEPENDENCIES=ALL' -Wait -PassThru
    Write-Host "  took off ${what}: $($done.ExitCode)"
}
# (one that Windows still counts as installed, and that is as new as the kit's, would have the kit's setup do nothing)
$still = @(Get-RuntimeEntries '^Microsoft Visual C\+\+ .*(Redistributable \(x64\)|X64 (Minimum|Additional) Runtime)' | ForEach-Object { "$($_.GetValue('DisplayName')) ($($_.GetValue('DisplayVersion')))" })
if ($still.Count) { Write-Host "  still counted as installed: $($still -join '; ')" }
# A file some program has open stays until a restart: under another name nobody finds it
foreach ($name in Get-There) {
    $file = Join-Path $sys $name
    Write-Host "  $name $((Get-Item -LiteralPath $file).VersionInfo.FileVersion) was still there: moved away"
    [void](Invoke-Quiet { & (Join-Path $sys 'takeown.exe') /F $file /A })
    [void](Invoke-Quiet { & (Join-Path $sys 'icacls.exe') $file /grant '*S-1-5-32-544:F' })
    [IO.File]::Move($file, "$file.away")
}
Check "a PC without the C++ runtime: none of $($needs -join ', ') in System32" (@(Get-There).Count -eq 0) (@(Get-There) -join ', ')
$r = Invoke-VoiceWorker $Exe $Voice (Join-Path $root 'without')
Check 'there the voice worker does not get ready, and says so' ($r.State -ne 'ready' -and $r.Said -match 'onnxruntime') "$($r.State)"
Write-Host "  it says: $($r.State): $($r.Said)"

$kit = Join-Path $root 'kit'
New-Item -ItemType Directory -Force -Path (Join-Path $kit 'vcredist') | Out-Null
Copy-Item -LiteralPath $Redist (Join-Path $kit 'vcredist\vc_redist.x64.exe')
Install-VCRuntime $kit
Check "the kit's vc_redist.x64.exe puts all of them in System32" (@(Get-There).Count -eq $needs.Count) (@(Get-There) -join ', ')
$r = Invoke-VoiceWorker $Exe $Voice (Join-Path $root 'with')
Check 'and the voice worker is ready' ($r.State -eq 'ready') "$($r.State): $($r.Said)"
$runtime = @($r.Loaded | Where-Object { $needs -contains (Split-Path $_ -Leaf) })
Check 'with the C++ runtime from System32' ($runtime.Count -ge 1 -and @($runtime | Where-Object { (Split-Path $_) -ine $sys }).Count -eq 0) ($runtime -join ', ')
foreach ($f in $runtime) { Write-Host "  $f $((Get-Item -LiteralPath $f).VersionInfo.FileVersion)" }
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all checks passed: ONNX Runtime and the C++ runtime'
exit 0
