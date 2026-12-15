<#
.SYNOPSIS
  Kafka Doctor: checks every part of the Kafka voice (the voice in Windows, the signed DLL, the GPU,
  Python and PyTorch, the server), starts the server if it is down, has her speak, and writes what
  it found to KafkaDoctor.txt on the desktop: send that file if the voice still does not work.
  No administrator rights needed. "Kafka Doctor" on the desktop runs it.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File "C:\Program Files\KafkaTTS\doctor.ps1"
#>
[CmdletBinding()]
param(
    [int]$Port = 41729,
    [int]$WaitSeconds = 480
)
$ErrorActionPreference = 'Continue'
. (Join-Path $PSScriptRoot 'common.ps1')

$report = New-Object System.Collections.Generic.List[string]
$problems = New-Object System.Collections.Generic.List[string]
function Note([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color; $report.Add($Text) }
function Good([string]$Text) { Note "  OK       $Text" 'Green' }
function Info([string]$Text) { Note "           $Text" }
function Bad([string]$Text, [string]$Fix) { Note "  PROBLEM  $Text" 'Red'; if ($Fix) { Note "           -> $Fix" 'Yellow' }; $problems.Add("$Text -> $Fix") }
function Section([string]$Text) { Note ''; Note "== $Text" 'Cyan' }
function Get-Health { try { return Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3 } catch { return $null } }
function Tail([string]$Path, [int]$Lines) {
    if (Test-Path -LiteralPath $Path) { Get-Content -LiteralPath $Path -Tail $Lines -ErrorAction SilentlyContinue | ForEach-Object { Info $_ } }
    else { Info "(no $Path yet)" }
}

$reinstall = "run 'Install Kafka' from the newest kit again"
Note "Kafka Doctor  $(Get-Date -Format 'yyyy-MM-dd HH:mm')  on $env:COMPUTERNAME, $([Environment]::OSVersion.VersionString), user $env:USERNAME"

# ---- install folder ------------------------------------------------------------------------------
Section 'Install'
$dir = Get-RegValue $SettingsKey 'InstallDir'
if (-not $dir) { $dir = Join-Path $env:ProgramFiles 'KafkaTTS' }
$venvPython = Join-Path $dir 'venv\Scripts\python.exe'
if (Test-Path (Join-Path $dir 'server\kafka_server.py')) { Good "installed in $dir" }
else { Bad "the Kafka voice is not installed (nothing in $dir)" $reinstall }
$checkpoint = Get-RegValue $SettingsKey 'Checkpoint'
if ($checkpoint) {
    $why = Test-Checkpoint -Folder $checkpoint -Speaker 'kafka'
    if ($why) { Bad "the voice model in $checkpoint is not usable: $why" $reinstall } else { Good "voice model: $checkpoint" }
}

# ---- the voice in Windows ------------------------------------------------------------------------
Section 'Voice'
$tokenKey = Get-RegValue $SettingsKey 'TokenKey'
if (-not $tokenKey) { $tokenKey = 'SpokenPlayers_kafka' }
# The same checks the installer ends with and the tray icon shows (common.ps1's Get-VoiceChecks).
$wine = 'HKCU:\Software\Wine'
if (Test-Path -LiteralPath $wine) {
    Info 'WoW shows none of the Windows voices while HKEY_CURRENT_USER\Software\Wine exists (Blizzard support article 354390).'
    $answer = Read-Host '           Remove that registry key now? It is kept as wine-key-backup.reg on the desktop. (y/n)'
    if ($answer -match '^[yY]') {
        & reg.exe export 'HKCU\Software\Wine' (Join-Path ([Environment]::GetFolderPath('Desktop')) 'wine-key-backup.reg') /y | Out-Null
        Remove-Item -LiteralPath $wine -Recurse -Force
        Info 'removed it: restart WoW'
    }
}
foreach ($c in @(Get-VoiceChecks -TokenKey $tokenKey)) {
    switch ($c.Level) {
        'ok'      { Good "$($c.Name): $($c.Detail)" }
        'warning' { Note "  WARNING  $($c.Name): $($c.Detail)" 'Yellow'; Note "           -> $($c.Fix)" 'Yellow' }
        default   { Bad "$($c.Name): $($c.Detail)" $c.Fix }
    }
}
try {
    $voices = @((New-Object -ComObject SAPI.SpVoice).GetVoices() | ForEach-Object { $_.GetDescription() })
    Info "$($voices.Count) voices on this PC: $($voices -join ', ')"
} catch { }
$trays = @(Get-VoiceStudioProcesses)
if ($trays.Count) { Good 'True Kafka TTS is running (its tray icon)' }
elseif (Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue) { Info "True Kafka TTS is not running: Start menu > Kafka voice > True Kafka TTS starts it" }
if (Test-Path -LiteralPath (Get-AppQuitFlagPath)) {
    Info 'True Kafka TTS was quit, which keeps the TTS server off until the app opens again: Kafka Doctor starts it now'
}

# ---- GPU, Python, PyTorch ------------------------------------------------------------------------
Section 'GPU and Python'
$smi = Get-Command nvidia-smi -ErrorAction SilentlyContinue
if (-not $smi -and (Test-Path "$env:SystemRoot\System32\nvidia-smi.exe")) { $smi = Get-Command "$env:SystemRoot\System32\nvidia-smi.exe" }
if ($smi) {
    $smiOut = @(Invoke-Quiet { & $smi.Source --query-gpu=name,driver_version,memory.total,memory.used --format=csv,noheader })
    $gpuLines = @($smiOut | Where-Object { $_ -match $GpuLinePattern })
    $smiSaid = @($smiOut | Where-Object { $_ -notmatch $GpuLinePattern -and "$_".Trim() })
    if ($gpuLines.Count -gt 0) {
        Good "GPU: $($gpuLines -join '; ')"
        if ($smiSaid.Count -gt 0) { Info "nvidia-smi also said: $($smiSaid -join ' ')" }
    }
    elseif ($smiSaid.Count -gt 0) { Bad "nvidia-smi cannot reach the NVIDIA card: $($smiSaid -join ' ')" 'update the NVIDIA driver (nvidia.com/drivers), restart the PC' }
    else { Bad 'nvidia-smi found no NVIDIA GPU' 'update the NVIDIA driver (nvidia.com/drivers), restart the PC' }
} else { Bad 'no NVIDIA driver found (nvidia-smi is missing)' 'install the NVIDIA driver (nvidia.com/drivers), restart the PC' }
if (Test-Path $venvPython) {
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    $out = & $venvPython -c $TorchProbe 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE; $ErrorActionPreference = $saved
    if ($code -ne 0) {
        Bad 'PyTorch does not load:' $reinstall
        $out | Select-Object -Last 8 | ForEach-Object { Info $_ }
    } else {
        $parts = ("$($out | Select-Object -Last 1)").Split(' ', 5)
        Info "Python $($parts[0]), PyTorch $($parts[1]) (CUDA $($parts[2]))"
        if ($parts[1] -notlike '2.9.1*') { Bad "PyTorch $($parts[1]) is not 2.9.1, the version the voice was tested with" $reinstall }
        if ($parts[3] -ne 'True') { Bad 'PyTorch sees no CUDA GPU: the voice cannot run' 'update the NVIDIA driver (nvidia.com/drivers), restart the PC' }
        else { Good "PyTorch uses the GPU: $($parts[4])" }
    }
    $pk = Invoke-Quiet { & $venvPython -c $PackagesProbe }
    if ($pk) { Info "packages: $pk" } else { Bad 'the voice packages are missing' $reinstall }
} else { Bad "no Python in $dir\venv" $reinstall }

# ---- the server ----------------------------------------------------------------------------------
Section 'Server'
$task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
if ($task) {
    $ti = Get-ScheduledTaskInfo -TaskName $TaskName -ErrorAction SilentlyContinue
    Info "task '$TaskName': $($task.State), runs as $($task.Principal.UserId), last run $($ti.LastRunTime), result $($ti.LastTaskResult)"
    if ("$($task.State)" -eq 'Disabled') {
        try {
            Enable-ScheduledTask -TaskName $TaskName -ErrorAction Stop | Out-Null
            Good "the task '$TaskName' was disabled (a startup cleaner, or an install that stopped half way): enabled it again"
        } catch {
            Bad "the task '$TaskName' is disabled (by a startup cleaner?): a line from WoW cannot start the server" "enable it in Task Scheduler, or $reinstall"
        }
    }
} else { Bad "no scheduled task '$TaskName' (a line from WoW cannot start the server)" $reinstall }
$health = Get-Health
$dead = $false
$taskUser = if ($task) { "$($task.Principal.UserId)" } else { '' }
if ($health -and $health.state -eq 'error') {
    # A failed server exits by itself a little later, or waits before trying again after earlier
    # failures: start afresh now, so that what follows tests the current state. The record of failed
    # tries goes first, so that a server started meanwhile (by True Kafka TTS) loads at once too.
    Info "the server had failed: $($health.error)"
    Info 'stopping it to start it again'
    Clear-LoadTries -User $taskUser
    Stop-KafkaServer
    $health = Get-Health
}
if (-not $health) {
    Info 'the server is not running: starting it'
    Clear-LoadTries -User $taskUser   # it loads at once, without waiting after earlier failed tries
    Clear-AppQuitFlag -User $taskUser # after Quit in the app it would not start at all
    if ($task) { Invoke-Quiet { & schtasks.exe /Run /TN $TaskName } | Out-Null }
    $until = (Get-Date).AddSeconds(30)
    while (-not (Get-Health) -and (Get-Date) -lt $until) { Start-Sleep -Seconds 2 }
    $alive = @(Get-CimInstance Win32_Process -Filter "Name LIKE 'python%'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like '*kafka_server.py*' })
    if (-not (Get-Health) -and $alive.Count -eq 0) {
        # The task did not start it: run it directly, keeping what it prints.
        Info 'the scheduled task did not start it: starting it directly'
        if ($task -and (Test-Path $venvPython)) {
            $errFile = Join-Path $env:TEMP 'kafka_server_stderr.txt'
            $outFile = Join-Path $env:TEMP 'kafka_server_stdout.txt'
            $p = Start-Process -FilePath $venvPython -ArgumentList $task.Actions[0].Arguments -WorkingDirectory (Join-Path $dir 'server') `
                -RedirectStandardError $errFile -RedirectStandardOutput $outFile -WindowStyle Hidden -PassThru
            Start-Sleep -Seconds 15
            if ($p.HasExited) {
                $dead = $true
                Bad "the server stopped at once (exit code $($p.ExitCode)). What it printed:" 'send KafkaDoctor.txt'
                Get-Content $errFile, $outFile -Tail 15 -ErrorAction SilentlyContinue | ForEach-Object { Info $_ }
            }
        } else {
            $startCmd = Join-Path $dir 'start-server.cmd'
            # Not '& cmd ... | Out-Null': the server it starts inherits that pipe, and PowerShell would
            # wait for it to close, which is when the server exits.
            if (Test-Path $startCmd) {
                Start-Process -FilePath "$env:SystemRoot\System32\cmd.exe" -ArgumentList '/d', '/c', "`"$startCmd`"" -WindowStyle Hidden
            }
        }
    }
}
$deadline = (Get-Date).AddSeconds($WaitSeconds)
$last = ''
$woke = $false
while (-not $dead -and (Get-Date) -lt $deadline) {
    $health = Get-Health
    $state = if ($health) { $health.state } else { 'not answering' }
    if ($state -ne $last) { Info "server: $state"; $last = $state }
    if ($state -eq 'idle' -and -not $woke) {
        # Resting after Free VRAM now or its idle time: the next line would wake it. Wake it now to
        # check that it loads.
        $woke = $true
        Info 'the voice model is resting (Free VRAM now, or its idle time passed): waking it to check that it loads'
        try {
            [void](Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port/wake" -ContentType 'application/json' -Body '{}' -TimeoutSec 5)
        } catch {
            Info "could not wake it: $($_.Exception.Message)"
        }
    }
    if ($state -eq 'ready' -or $state -eq 'error') { break }
    if ($state -eq 'not answering' -and ((Get-Date) -gt $deadline.AddSeconds(-$WaitSeconds + 60))) { break }
    Start-Sleep -Seconds 3
}
$ready = $false
if ($health -and $health.PSObject.Properties['piper']) {
    if ("$($health.piper.state)" -eq 'ready') { Good "Kafka's Piper fallback voice is ready (it speaks while the real voice cannot)" }
    else { Bad "Kafka's Piper fallback voice is $($health.piper.state): $($health.piper.error)" $reinstall }
}
if ($health -and $health.state -eq 'ready') {
    Good "server ready: $($health.backend), $([Math]::Round($health.speed, 2))x real time"
    $ready = $true
} elseif ($health -and $health.state -eq 'error') {
    Bad "the server could not load the voice: $($health.error)" 'send KafkaDoctor.txt'
} elseif ($health) {
    Bad "the server is still '$($health.state)' after $WaitSeconds s" 'wait a minute and run Kafka Doctor again; if it stays so, send KafkaDoctor.txt'
} elseif (-not $dead) {
    Bad 'the server does not answer' 'send KafkaDoctor.txt'
}

# ---- she speaks ----------------------------------------------------------------------------------
# Whatever the server's state: the test says which voice answered (Kafka, her Piper fallback, or the
# Windows backup voice), which is what WoW would hear now.
Section 'Speaking (turn your speakers up)'
$tv = Join-Path $dir 'test-voice.ps1'
$saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
$said = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $tv -Text 'Doctor says I am fine, darling. Restart the game, and pick me.' 2>&1 | ForEach-Object { "$_" }
$spoke = $LASTEXITCODE
$ErrorActionPreference = $saved
$said | Where-Object { "$_".Trim() -and "$_" -notmatch '^\s*=+\s*$' } | ForEach-Object { Info "$_".Trim() }
switch ($spoke) {
    0 { Good 'Kafka spoke through Windows, as WoW will hear her' }
    2 { Bad "her Piper fallback spoke, not the real voice$(if ($health -and $health.error) { ": $($health.error)" })" 'send KafkaDoctor.txt' }
    3 { Bad 'the Windows backup voice spoke: the TTS server is not running' 'send KafkaDoctor.txt' }
    default { Bad 'the voice did not speak through Windows' 'send KafkaDoctor.txt' }
}

# ---- logs ----------------------------------------------------------------------------------------
$logs = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
Section "server.log (last lines, $logs)"
Tail (Join-Path $logs 'server.log') 30
Section "qwen.log (Kafka's real voice, loading on the graphics card, last lines)"
Tail (Join-Path $logs 'qwen.log') 40
Section 'bridge.log (last lines)'
Tail (Join-Path $logs 'bridge.log') 20
Section 'start.log (how the voice started the server, last lines)'
Tail (Join-Path $logs 'start.log') 10
Section 'server_console.log (what libraries printed, and where a crash happened, last lines)'
Tail (Join-Path $logs 'server_console.log') 30
Section "qwen_console.log (what the real voice's libraries printed, and where it crashed, last lines)"
Tail (Join-Path $logs 'qwen_console.log') 30
Section 'app.log (True Kafka TTS, last lines)'
Tail (Join-Path $logs 'app.log') 20

Section 'Result'
if ($problems.Count -eq 0) {
    Note '  Everything works. In WoW: close the game completely, start it again, and pick' 'Green'
    Note "  'Spoken Players Kafka' in the addon. (WoW only looks for voices when it starts.)" 'Green'
} else {
    Note "  $($problems.Count) problem(s):" 'Red'
    $problems | ForEach-Object { Note "   - $_" 'Yellow' }
}
$file = Join-Path ([Environment]::GetFolderPath('Desktop')) 'KafkaDoctor.txt'
try {
    [IO.File]::WriteAllLines($file, [string[]]$report)
    Note ''
    Note "  Saved to $file (send this file if it still does not work)."
    Start-Process notepad.exe -ArgumentList "`"$file`"" -ErrorAction SilentlyContinue
} catch { Write-Warning "could not save $file : $($_.Exception.Message)" }
