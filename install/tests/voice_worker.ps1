<#
.SYNOPSIS
  Shared by switches_checks.ps1 and vc_runtime_checks.ps1: the process that speaks for the server ("Koaxia TTS.exe
  --voice-worker"), started from a folder the way a player's PC has it. Dot-source it.
#>
# Starts the worker of $Exe with the voice folder $Voice, waits until it is ready or says why not, looks at the DLLs it has
# loaded, and ends it. Only Windows is on its PATH: a runner has Microsoft's C++ runtime in many programs' folders, a
# player's PC may not. Returns State ("ready", "error", "gone"), Backend, Said (its error and its log) and Loaded (full paths)
function Invoke-VoiceWorker([string]$Exe, [string]$Voice, [string]$Work, [int]$Port = 41798, [int]$Seconds = 240) {
    if (Test-Path -LiteralPath $Work) { throw "$Work is there already" }   # (a load that failed makes the next one there wait)
    New-Item -ItemType Directory -Force -Path $Work | Out-Null
    $log = Join-Path $Work 'worker.log'
    $path = $env:PATH
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    try {
        $p = Start-Process -FilePath $Exe -PassThru -WindowStyle Hidden -WorkingDirectory $Work -ArgumentList @('--voice-worker', '--port', $Port,
            '--backend', 'sovits-v2pro', '--checkpoint', "`"$Voice`"", '--log', "`"$log`"")
    } finally { $env:PATH = $path }
    $null = $p.Handle
    $health = $null; $loaded = @()
    try {
        $until = (Get-Date).AddSeconds($Seconds)
        while ((Get-Date) -lt $until -and -not $p.HasExited) {
            try { $health = Invoke-RestMethod "http://127.0.0.1:$Port/health" -TimeoutSec 3 } catch { }
            if ($health -and @('ready', 'error') -contains "$($health.state)") { break }
            Start-Sleep -Milliseconds 500
        }
        if (-not $p.HasExited) { $loaded = @((Get-Process -Id $p.Id).Modules | ForEach-Object { $_.FileName }) }
    } finally { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue; [void]$p.WaitForExit(20000) } }
    $state = if ($health -and @('ready', 'error') -contains "$($health.state)") { "$($health.state)" } elseif ($p.HasExited -and $p.ExitCode -ne -1) { 'gone' } else { 'no answer in time' }
    $said = @("$($health.error)") + @(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue)
    return @{ State = $state; Backend = "$($health.backend)"; Said = ($said -join "`n"); Loaded = $loaded }
}
