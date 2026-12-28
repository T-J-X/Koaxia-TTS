<#
.SYNOPSIS
  Checks that Koaxia TTS.exe, as players get it, installs only the kit it came with (app\core\src\win\install\run.rs own_kit), and
  what a folder must have to be a kit. It asks with --install --check, which changes nothing. Run as administrator:
    .\install\tests\kit_exe_checks.ps1 -Exe "<the exe players get>"
#>
param([Parameter(Mandatory)][string]$Exe)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$root = Join-Path ([IO.Path]::GetTempPath()) "kafka-kit-exe-$PID"
$failed = 0
function Check([string]$What, [bool]$Ok, [string]$More = '') {
    if ($Ok) { Write-Host "  ok    $What" } else { $script:failed++; Write-Host "  FAIL  $What  $More" -ForegroundColor Red }
}
function New-Kit([string]$Folder, [string[]]$Files) {
    foreach ($file in $Files) {
        $path = Join-Path $Folder $file
        New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
        Set-Content -LiteralPath $path -Value 'x'
    }
}
# What the exe in $Place says of installing the kit in $Kit
function Get-Answer([string]$Place, [string]$Kit) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Place) | Out-Null
    if (-not (Test-Path -LiteralPath $Place)) { Copy-Item -LiteralPath $Exe $Place }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Place
    $psi.Arguments = "--install --kit `"$Kit`" --no-questions --check"
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $p = [Diagnostics.Process]::Start($psi)
    $said = $p.StandardOutput.ReadToEndAsync()
    if (-not $p.WaitForExit(120000)) { Stop-Process -Id $p.Id -Force; return '(no answer)' }
    return "[$($p.ExitCode)] $(@($said.Result -split "`r?`n" | Where-Object { $_ -like '*cannot install: *' }) -join ' ')"
}
$name = 'Koaxia TTS.exe'
$other = '*did not come with that kit*'
$next = '*cannot install: kafka_sapi.dll in the kit is missing*'
$needsFull = '^\[5\] .*cannot install: This Alpha needs the full verified offline inference kit;'
$code = 'kit-version.txt', 'server\kafka_server.py'
try {
    $kit = Join-Path $root 'kit'
    New-Kit $kit $code
    # A thin own kit now stops at Alpha's full-offline guard, before it checks the bridge.
    $says = Get-Answer (Join-Path $kit "app\$name") $kit
    Check 'a thin own kit needs the full offline kit' ($says -match $needsFull) $says
    New-Kit $kit 'wheels\torch-2.10.0+cu128-cp312-cp312-win_amd64.whl'
    $says = Get-Answer (Join-Path $kit "app\$name") $kit
    Check 'an own kit with a wheel marker but no lock needs the full kit' ($says -match $needsFull) $says
    # Presence-only scratch markers permit reaching the next guard. They are not valid artifacts:
    # --check stops at the intentionally missing bridge and never installs or opens the wheel.
    New-Kit $kit 'wheels\requirements-lock.txt'
    # (this one has no voice engine: the next question after whose kit it is)
    $says = Get-Answer (Join-Path $kit "app\$name") $kit
    Check "a kit's own exe goes on to the next question" ($says -like $next) $says
    $link = Join-Path $root 'link'
    New-Item -ItemType Junction -Path $link -Target $kit | Out-Null
    $says = Get-Answer (Join-Path $link "app\$name") $link
    Check 'also when a link leads to that kit' ($says -like $next) $says
    $says = Get-Answer (Join-Path $kit "app\$name") $link
    [IO.Directory]::Delete($link)
    Check 'or to only one of the two' ($says -like $next) $says
    foreach ($place in $name, "bin\$name", "app\old\$name", "another\app\$name") {
        $says = Get-Answer (Join-Path $kit $place) $kit
        Check "one in $place does not install it" ($says -like $other) $says
    }
    $says = Get-Answer (Join-Path $root "other\app\$name") $kit
    Check "nor does another kit's" ($says -like $other) $says

    # As an install signs its files (sign.rs), with a certificate that nothing trusts
    $signed = Join-Path $root 'signed'
    New-Kit $signed $code
    $place = Join-Path $signed "app\$name"
    New-Item -ItemType Directory -Force -Path (Split-Path $place) | Out-Null
    Copy-Item -LiteralPath $Exe $place
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN="Kafka TTS voice (signed on this PC only)"' -CertStoreLocation Cert:\CurrentUser\My
    try { [void](Set-AuthenticodeSignature -LiteralPath $place -Certificate $cert) } finally { Remove-Item -LiteralPath "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey }
    Check 'setup: it is signed as an install does' ((Get-AuthenticodeSignature -LiteralPath $place).SignerCertificate.Thumbprint -eq $cert.Thumbprint)
    $says = Get-Answer $place $signed
    Check 'one that an install has signed installs nothing' ($says -like $other) $says

    # What a kit has
    $python = Join-Path $root 'python'
    New-Kit $python ($code + 'python\python.exe')
    $says = Get-Answer (Join-Path $python "app\$name") $python
    Check 'a kit with Python lists its files' ($says -like '*is not a whole kit (it has no kit-manifest.txt)*') $says
    $bare = Join-Path $root 'bare'
    New-Kit $bare 'server\kafka_server.py'
    $says = Get-Answer (Join-Path $bare "app\$name") $bare
    Check 'a kit says which one it is' ($says -like '*is not a whole kit (it has no kit-version.txt)*') $says
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failed) { throw "$failed check(s) failed" }
Write-Host 'all checks passed'
