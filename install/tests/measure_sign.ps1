# A measurement, never merged: how often the installer's signing says "not trusted" on a busy PC, and how long after the
# certificate went into the store the first file was looked at.
param([int]$Minutes = 20, [int]$Busy = 12)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\common.ps1')
$dir = Join-Path $env:TEMP 'kafka-sign-ps'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
# (the cmdlet as it is, with the time it began and ended)
$script:took = @()
function Set-AuthenticodeSignature { param($LiteralPath, $Certificate, $HashAlgorithm)
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $r = Microsoft.PowerShell.Security\Set-AuthenticodeSignature -LiteralPath $LiteralPath -Certificate $Certificate -HashAlgorithm $HashAlgorithm
    $script:took += $sw.Elapsed.TotalMilliseconds
    return $r
}
$load = @(1..$Busy | ForEach-Object { Start-Process powershell.exe -ArgumentList '-NoProfile', '-Command', 'while ($true) { }' -PassThru -WindowStyle Hidden })
Start-Sleep -Seconds 4
$bad = 0; $rounds = 0; $longest = 0; $until = (Get-Date).AddMinutes($Minutes)
try {
    while ((Get-Date) -lt $until) {
        $rounds++
        $t = Join-Path $dir "$rounds.exe"
        Copy-Item 'C:\Windows\System32\where.exe' $t
        try { [void](Protect-BridgeDll -Path $t) } catch {
            $sw = [Diagnostics.Stopwatch]::StartNew()
            $bad++; $why = "$_"
            while ((Get-AuthenticodeSignature -LiteralPath $t).Status -ne 'Valid' -and $sw.Elapsed.TotalSeconds -lt 20) { Start-Sleep -Milliseconds 2 }
            $longest = [Math]::Max($longest, $sw.Elapsed.TotalMilliseconds)
            Write-Host ("round {0}: {1} -- trusted {2:N0} ms later" -f $rounds, $why, $sw.Elapsed.TotalMilliseconds)
        }
        Remove-Item -LiteralPath $t -Force -ErrorAction SilentlyContinue
    }
} finally { $load | ForEach-Object { try { $_.Kill() } catch { } }; Remove-BridgeCertificates }
$sorted = @($script:took | Sort-Object)
"RESULT powershell: {0} signings, {1} said not trusted (longest {2:N0} ms); signing one file took {3:N0} ms at the fastest, {4:N0} in the middle" -f $rounds, $bad, $longest, $sorted[0], $sorted[[int]($sorted.Count / 2)]
