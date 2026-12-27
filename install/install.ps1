<#
.SYNOPSIS
  Installs the Kafka voice: the SAPI bridge (a Windows voice WoW can speak with) and the local
  Qwen3-TTS server that keeps the model on the GPU. Run as administrator (Install.cmd does).

.DESCRIPTION
  Nothing is assumed about where things are:
   - the kit is wherever this script is (its parent folder);
   - it installs to -InstallDir (default: where the kit is installed already, or Program Files\Koaxia TTS;
     an install in Program Files\KafkaTTS, where earlier kits went, moves there with its models and Python);
   - the voice is the Qwen3-TTS 1.7B Base model cloning the kit's reference clip
     (refs\kafka_ref_clean.wav and its transcript .txt; -RefAudio/-RefText for others). The
     model is downloaded once into the install folder (or copied from the kit's models\ folder
    when the kit was built with it). -Checkpoint takes a fine-tuned
     custom_voice checkpoint folder (speaker -Speaker) instead, or another model;
   - Python is found with the py launcher (3.10 to 3.13), else installed with winget.
  Every path it settles on is written to the voice's registry token and the server's task, and
  printed at the end.

  The voice: Spoken Players knows its voices by their Windows names, and calls this one
  "Spoken Players Kafka". If the voicepack's Kafka (Piper) is installed, this takes over its token
  and keeps a copy of it as the backup voice (what speaks when the server is down); uninstall.ps1
  puts it back. -VoiceName gives the voice another name instead (a voice of its own).

  WoW only loads a voice engine whose DLL has a signature the PC trusts; unsigned, the voice is
  listed but silent. So the DLL is signed here with a certificate made for this PC and for code
  signing only, trusted here, its private key deleted at once (as the Spoken Players voicepack
  does). Uninstall removes it.

  The server: the app starts it (hidden, for the user who plays) and keeps it running. A scheduled
  task "KafkaTTS Server" with no trigger of its own is what the voice starts when a line finds the
  server down, and what the installer and Kafka Doctor start. While Kafka's real voice (Qwen3-TTS on the GPU) cannot answer (it
  loads, or failed), the server speaks with Kafka's Piper voice on the CPU (piper\).

  The app: Koaxia TTS.exe (Rust, with a WebView2 window), copied and signed like the DLL. A
  scheduled task "KafkaTTS Tray" starts it at logon, hidden in the tray (--minimized); it starts the
  server and keeps it running. It needs the Evergreen WebView2 Runtime: when the PC lacks it, the
  install offers Microsoft's setup for it.

  A clean reinstall: before anything is copied, everything earlier kits left is found by task name,
  process command line and shortcut name (never by a path an earlier kit wrote) and removed: the app
  (asked to close first, True Kafka TTS.exe of earlier kits too), the server and its worker, the old
  tray, both tasks, every kit shortcut (the Start menu folder Kafka voice too), the voice's
  registration, the quit flag, and the old code in the install folder. An earlier install folder
  (Program Files\KafkaTTS) moves into this one first (common.ps1 Move-EarlierKitFolder). The voice
  models, the voice engines added by hand (server\engines), the player's settings, server\lexicon.txt
  edits and the logs stay, and so does anything else in the install folder that no kit put there. What
  could not move, or was set aside, is named at the end.

  At the end the install proves itself: the voice checks (signed and Valid, the certificate trusted,
  the voice registered where 64-bit WoW reads it and listed by Windows) stop it with the fix if one
  fails, and a test starts the server, waits for it, speaks through the real voice and says which
  voice spoke.

  The server uses faster-qwen3-tts, which runs the model's decode loop in CUDA graphs: qwen_tts's
  own loop is slower than real time even on an RTX 4090. If the graphs fail on a card, the server
  falls back to the normal loop by itself. -Standard installs only qwen_tts's own loop.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\install.ps1
  powershell -ExecutionPolicy Bypass -File install\install.ps1 -RefAudio D:\clips\kafka.wav -RefText D:\clips\kafka.txt
  powershell -ExecutionPolicy Bypass -File install\install.ps1 -Checkpoint D:\KafkaTTS\results\run-1206-2010\checkpoints\checkpoint-epoch-1.25
#>
[CmdletBinding()]
param(
    [string]$Checkpoint,
    [string]$RefAudio,
    [string]$RefText,
    [string]$InstallDir,
    [string]$Speaker = 'kafka',
    [string]$VoiceName = 'Spoken Players Kafka',
    [string]$PlayerName = '',
    [int]$Port = 41729,
    [string]$Python,
    [string]$TorchIndex = 'https://download.pytorch.org/whl/cu128',
    [string]$TorchVersion = '2.10.0',   # pinned kit version; voice and CUDA graph qualification required before publishing
    [string]$User,
    [switch]$SkipPython,
    [switch]$Standard,
    [switch]$NoTask,             # the app does not start with Windows
    [switch]$StartWithWindows,   # it does; with neither, as it was before
    [switch]$Yes,
    [switch]$NoReopen            # the installer's window opens the app again when this is over (installer-ui.ps1)
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
. "$PSScriptRoot\common.ps1"   # (no command is looked up before Protect-InstallerEnvironment)

Assert-Admin
Protect-InstallerEnvironment
$Kit = Split-Path $PSScriptRoot -Parent
# Without -InstallDir: where the kit is installed, or Program Files\Koaxia TTS for a new install and for one in
# earlier kits' Program Files\KafkaTTS (that folder moves there in step 2)
$InstallDir = Resolve-KitInstallDir $InstallDir
if (-not $User) { $User = Get-PlayingUser }
if (-not $PSBoundParameters.ContainsKey('PlayerName')) {
    # Run without a name (an update from get-kafka.ps1, Install.cmd in a console): keep the saved one.
    # With none saved it stays empty and Kafka says "Hi there" (no built-in name, owner 14 Dec).
    $savedName = Get-RegValue 'HKCU:\SOFTWARE\KafkaTTS' 'PlayerName'
    if (-not $savedName) { $savedName = Get-RegValue $SettingsKey 'PlayerName' }
    $PlayerName = "$savedName"
}
$PlayerName = Get-CleanPlayerName $PlayerName   # as the app keeps it (no quotes, no markup)
if (-not $StartWithWindows -and (Get-StartWithWindows) -eq 'off') { $NoTask = $true }

Disable-QuickEdit
try { $Host.UI.RawUI.WindowTitle = 'Koaxia TTS by TJX - working, do not close this window' } catch { }
$RestartNeeded = $false
# One installer at a time: a second one would delete files the first is still copying.
$mutex = New-Object Threading.Mutex($false, 'Global\KafkaTTS-Install')
try { $owned = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $owned = $true }
if (-not $owned) { Remove-InstallerTemp; throw 'The Kafka installer is already running in another window: let that one finish, and close this one.' }
# Install.cmd keeps this window open after the end (-NoExit), so the mutex must be let go however the
# script ends, or a second run after a failure would stop with "already running in another window".
$finished = $false
try {
$versionFile = Join-Path $Kit 'kit-version.txt'
$kitVersion = if (Test-Path -LiteralPath $versionFile) { (Get-Content -LiteralPath $versionFile -TotalCount 1).Trim() } else { 'from the repository' }
$fullKit = Test-Path -LiteralPath (Join-Path $Kit 'kit-manifest.txt')
$interactiveInstall = (Test-InteractiveConsole) -and (-not $Yes)

Show-GlitchBanner 'INTERACTIVE INSTALLER // WOW SPOKEN PLAYERS CHAT TTS' -NoAnimate:$Yes
Write-Host "  kit:          $Kit (version $kitVersion)" -ForegroundColor Gray
Write-Host "  install into: $InstallDir" -ForegroundColor Gray
Write-Host "  for user:     $User" -ForegroundColor Gray
Write-Host "  github:       $ProjectGitHub" -ForegroundColor Cyan
Write-Host "  Do not click inside this window while it works: on Windows 10 that can pause it." -ForegroundColor Yellow

# ---- 0. Checks, before anything changes ---------------------------------------------------------
Write-GlitchStep 1 7 'PRE-FLIGHT TELEMETRY // CHECKING KIT & HARDWARE'
if ($fullKit) {
    $missing = @(Test-KitManifest -Kit $Kit)
    if ($missing.Count) {
        throw ("The kit is not fully unzipped: $($missing.Count) file(s) missing or cut short, for example $($missing[0]). " +
               "Delete the unzipped folder, make room on the disk, extract the zip again (right-click it > Extract All) and run Install Kafka again.")
    }
    Write-Host "  kit complete"
}
# Windows marks what comes out of a downloaded zip as from the internet, and copies keep the mark:
# the desktop icons would ask "Do you want to run this file?" every time.
Get-ChildItem -LiteralPath $Kit -Recurse -File -ErrorAction SilentlyContinue | Unblock-File -ErrorAction SilentlyContinue
# The install folder: not a drive's root, not the kit's own folder (or inside it, or around it), and room on its
# disk. Checked now and again after the setup menu (which can change the folder), before anything is removed.
$checkInstallDir = {
    if ("$InstallDir\" -eq [IO.Path]::GetPathRoot("$InstallDir\")) {
        throw "The install folder $InstallDir is a drive's root: choose a folder of its own, such as $($InstallDir.TrimEnd('\'))\$DefaultInstallDirName."
    }
    $kitProblem = Get-KitPlaceProblem $Kit $InstallDir
    if ($kitProblem) { throw $kitProblem }
    # A folder the installer must not install into (a link, another account's, one with other things in it, a
    # drive without permissions) is refused before anything is removed or changed (common.ps1)
    $folderProblem = Get-InstallFolderProblem $InstallDir
    if ($folderProblem) { throw "The install folder $InstallDir $folderProblem" }
    $room = Get-RoomFor $InstallDir (Test-SmallKit $Kit)
    if ($room.Free -lt $room.Needs) {
        throw ("Kafka needs about $($room.Needs) GB free on $($room.Drive) and there is $($room.Free) GB. Empty the Recycle Bin and delete the " +
               "downloaded zip (the unzipped folder is enough), then run Install Kafka again.")
    }
    Write-Host "  disk: $($room.Free) GB free on $($room.Drive)"
    return [string]$room.Drive
}
$defaultInstallDir = $InstallDir
$drive = & $checkInstallDir
$freeGB = [Math]::Floor((New-Object IO.DriveInfo $drive).AvailableFreeSpace / 1GB)
$gpus = @(Get-NvidiaGpus)
if ($gpus.Count -eq 0) {
    $cards = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
    if (-not ($cards -match 'NVIDIA')) {
        throw ("No NVIDIA graphics card found ($($cards -join ', ')). The Kafka voice runs on an NVIDIA card (RTX 20-series or newer). " +
               "If there is one, install its latest driver from nvidia.com/drivers (or the NVIDIA app), restart the PC and run Install Kafka again.")
    }
    Write-Warning "the NVIDIA driver's nvidia-smi was not found ($($cards -join ', ')): if the voice stays silent, install the latest driver from nvidia.com/drivers"
}
foreach ($g in $gpus) {
    $f = @($g.Split(',') | ForEach-Object { $_.Trim() })
    $mib = 0.0
    if ([double]::TryParse($f[2], [ref]$mib) -and $mib -gt 0) {
        Write-Host "  GPU: $($f[0]), driver $($f[1]), $([Math]::Round($mib / 1024, 1)) GB"
        if ($mib -lt 6000) { Write-Warning "$($f[0]) has $([Math]::Round($mib / 1024, 1)) GB of memory: the voice needs about 5 GB next to WoW, so it may not fit" }
    } else { Write-Host "  GPU: $g" }
}
while (Test-WowRunning) {
    # The installer window runs this with no console: nobody would see the question, so it stops and says why
    if (-not (Test-InteractiveConsole)) { throw 'World of Warcraft is running: close it completely, then try again.' }
    Read-Host '  World of Warcraft is running: close it completely, then press Enter here' | Out-Null
}

# Interactive configuration menu (skipped in -Yes / CI / redirected runs).
if ($interactiveInstall) {
    $gpuSummary = if ($gpus.Count -gt 0) { $gpus[0] } else { 'NVIDIA GPU (driver check warning)' }
    $existingInstall = (Test-Path -LiteralPath (Join-Path $InstallDir 'server\kafka_server.py')) -or (@(Get-EarlierKitFolders $InstallDir).Count -gt 0)
    $existingVenv = Test-Path -LiteralPath (Join-Path $InstallDir 'venv\Scripts\python.exe')
    $hasKitOffline = Test-KitWheels $Kit
    while ($true) {
        $modeLabel = if ($existingInstall) { 'CLEAN REINSTALL (voice models, name and lexicon kept)' } else { 'FRESH install' }
        $sourceLabel = if ($hasKitOffline) { 'Offline kit (bundled Python, PyTorch, Qwen3-TTS 1.7B, Piper)' } elseif (Test-SmallKit $Kit) { 'Small update (keeps the voice model and Python that are here)' } else { 'Auto-setup (downloads model & runtime automatically if needed; Piper bundled)' }
        Write-GlitchBox 'KOAXIA TTS // INTERACTIVE SETUP' @(
            "Mode         : $modeLabel"
            "Source       : $sourceLabel"
            "Your Name    : $(if ($PlayerName) { $PlayerName } else { '(none: Kafka says Hi there)' }) (used in voice tests and greetings)"
            "Install Dir  : $InstallDir"
            "WoW Voice    : $VoiceName (signed on this PC)"
            "GPU Detected : $gpuSummary"
            "Disk Free    : $freeGB GB free on $drive"
            "Auto-Start   : $(if ($NoTask) { 'OFF (-NoTask)' } else { 'ON (Koaxia TTS starts in the tray at sign-in and wakes the TTS server)' })"
            ''
            '[1] EXPRESS INSTALL (Recommended) - Start installing now'
            '[2] CUSTOMIZE OPTIONS             - Your name, install folder, auto-start'
            '[3] HOW IT WORKS                  - Rust SAPI Bridge + Qwen3-TTS GPU + Piper backup'
            '[Q] CANCEL'
        ) 'Magenta'
        $pick = Read-GlitchChoice 'Select option (1/2/3/Q)' @('1', '2', '3', 'Q') '1'
        if ($pick -eq '1') { Write-GlitchTransition 'LAUNCHING EXPRESS INSTALL'; break }
        if ($pick -eq 'Q') {
            Write-Host '  Install cancelled by user.' -ForegroundColor Yellow
            return
        }
        if ($pick -eq '3') {
            Write-GlitchTransition 'HOW IT WORKS'
            Show-ArchitecturePreview
            Read-Host '  Press Enter to return to setup menu' | Out-Null
            continue
        }
        if ($pick -eq '2') {
            Write-GlitchTransition 'CUSTOMIZE SETUP'
            Write-Host ''
            Write-Host '  -- Customize Koaxia TTS options (press Enter to keep current) --' -ForegroundColor Cyan
            $newName = Read-Host "  Your name (how Kafka greets you) [$PlayerName]"
            if ($newName -and (Get-CleanPlayerName $newName)) { $PlayerName = Get-CleanPlayerName $newName }
            $newDir = Read-Host "  Install directory [$InstallDir]"
            if ($newDir -and $newDir.Trim()) {
                $InstallDir = [IO.Path]::GetFullPath($newDir.Trim()).TrimEnd('\')
                try { [void](& $checkInstallDir) } catch {
                    Write-Host "  $($_.Exception.Message)" -ForegroundColor Red
                    $InstallDir = $defaultInstallDir
                    Write-Host "  keeping $InstallDir" -ForegroundColor Yellow
                }
            }
            $taskDefault = if ($NoTask) { 'N' } else { 'Y' }
            $taskPick = Read-GlitchChoice 'Start automatically when Windows boots? (Y/N)' @('Y', 'N') $taskDefault
            $NoTask = ($taskPick -eq 'N')
        }
    }
}

[void](& $checkInstallDir)   # the folder as chosen (the menu may have changed it), before anything is removed
# Earlier install folders that move into this one (Program Files\KafkaTTS, or where HKLM says the kit is), never the
# kit's own folder
$moveFrom = @(Get-EarlierKitFolders $InstallDir | Where-Object {
    -not ($Kit -ieq $_ -or $Kit.StartsWith("$_\", 'OrdinalIgnoreCase') -or $_.StartsWith("$Kit\", 'OrdinalIgnoreCase')) })
foreach ($earlier in $moveFrom) { Write-Host "  earlier install: $earlier (it moves into $InstallDir)" -ForegroundColor Gray }
# The small update keeps the Python environment that is there, also when it is started by hand: it has none to replace it,
# and packages from the internet, which nothing here could check, are not run as administrator (a checkout of the repository
# still gets them that way). When that environment cannot be kept, or others than administrators could change it, the install
# stops now, while everything is still in place (step 3 looks again where it is then)
$fullKitHow = "Get the full kit, which makes it again: in PowerShell, run `$env:KAFKA_FULL_KIT = '1' and then the one-line installer."
$smallKit = Test-SmallKit $Kit
if ($smallKit) { $SkipPython = $true }
if (-not $SkipPython -and ($Standard -or -not (Test-KitWheels $Kit) -or -not (Test-Path -LiteralPath (Join-Path $Kit 'wheels\requirements-lock.txt') -PathType Leaf))) {
    throw "This Alpha needs the full verified offline inference kit; online or standard-engine fallback is not supported. Nothing was changed. $fullKitHow"
}
if ($SkipPython) {
    # (a whole one before what is left of another, which gives way to it: common.ps1 Clear-VenvPlaces)
    $venvs = @(@($InstallDir) + $moveFrom | ForEach-Object { Join-Path $_ 'venv' } | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'Scripts\python.exe') })
    $keptVenv = @(@($venvs | Where-Object { Test-WholeVenv $_ }) + $venvs) | Select-Object -First 1
    $why = ''
    if ($keptVenv -and (-not (Test-OnlyAdminsChange (Split-Path $keptVenv)) -or -not (Test-TrustedVenv $keptVenv))) {
        $why = "Programs without administrator rights could change the Python environment in $keptVenv, and the installer runs it as administrator."
    } elseif (-not $keptVenv) {
        $why = 'This is the small update: it has no Python in it, and there is none here to keep.'
    } elseif (-not (Test-KeptVenv $keptVenv)) {
        $why = "The Python environment in $keptVenv is not the one this version needs."
    }
    if ($why) { throw "$why Nothing was changed. $fullKitHow" }
}

# ---- 1. The voice model ----------------------------------------------------------------------
$BaseModel = 'Qwen/Qwen3-TTS-12Hz-1.7B-Base'
if (-not $Checkpoint) { $Checkpoint = $BaseModel }
$isRepoId = ($Checkpoint -match '^[\w.-]+/[\w.-]+$') -and -not (Test-Path -LiteralPath $Checkpoint)
if ($isRepoId) {
    $kind = if ($Checkpoint -match '-Base$') { 'base' } else { 'custom_voice' }
} else {
    # No trailing backslash: in a quoted argument, \" would read as a literal quote.
    $Checkpoint = (Resolve-Path -LiteralPath $Checkpoint).Path.TrimEnd('\')
    $kind = Get-CheckpointKind -Folder $Checkpoint
    $why = Test-Checkpoint -Folder $Checkpoint -Speaker $Speaker
    if ($why) { throw "$Checkpoint is not a usable checkpoint: $why" }
}
$clone = $kind -eq 'base'
if ($clone) {
    # A Base model speaks in the voice of a reference clip, and its delivery when the clip's
    # transcript is given too.
    if (-not $RefAudio) { $RefAudio = Join-Path $Kit 'refs\kafka_ref_clean.wav' }
    if (-not (Test-Path -LiteralPath $RefAudio)) { throw "no reference clip at $RefAudio (pass -RefAudio)" }
    $RefAudio = (Resolve-Path -LiteralPath $RefAudio).Path
    if (-not $RefText) { $RefText = [IO.Path]::ChangeExtension($RefAudio, '.txt') }
    if (-not (Test-Path -LiteralPath $RefText)) {
        Write-Warning "no transcript for the reference clip ($RefText): only the voice is cloned, not the delivery"
        $RefText = $null
    } else {
        $RefText = (Resolve-Path -LiteralPath $RefText).Path
    }
    Write-Host "  voice:        $Checkpoint cloning $RefAudio"
} else {
    Write-Host "  voice:        $Checkpoint (fine-tuned speaker '$Speaker')"
}

# ---- 2. Files --------------------------------------------------------------------------------
Write-GlitchStep 2 7 'CLEAN REINSTALL // REMOVING EARLIER KITS, DEPLOYING THE APP, BRIDGE & PIPER'
$dll = Find-BridgeDll -Kit $Kit
$dllSum = Join-Path $Kit 'bridge\dist\kafka_sapi.dll.sha256'
if ($dll -like '*\bridge\dist\kafka_sapi.dll' -and (Test-Path -LiteralPath $dllSum)) {
    $want = (((Get-Content -LiteralPath $dllSum -TotalCount 1) -split '\s+')[0]).ToUpper()
    if ((Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash -ne $want) {
        throw ("kafka_sapi.dll in the kit has been changed or damaged (antivirus?). Open Windows Security > Protection history, " +
               "restore or allow kafka_sapi.dll if it is listed, or extract the zip again; then run Install Kafka again.")
    }
}
# A running Koaxia TTS would keep running (and showing) the old version: it is asked to close (its exit
# event), and opened again at the end; the old tray goes too (their speak lines hold the bridge DLL).
$studioWasOpen = $false
try { $studioWasOpen = Stop-VoiceStudio } catch { }
$openAppAgain = {
    param([string[]]$Dirs)
    # The app this install closed opens again, and ends up in front. With -NoReopen the installer's window does that when
    # this is over (it finds this line): it has the foreground to give, and what is to be read stays in front alone until
    # the player closes it. A game in front keeps its place.
    if ($NoReopen) { Write-Host '  Open again: Koaxia TTS was open, and the installer''s window opens it.'; return }
    if (Test-GameInFront) { Write-Host '  Koaxia TTS was open. World of Warcraft is in front: open the app from the Koaxia K by the clock, or the Start menu.'; return }
    Write-Host '  Opening Koaxia TTS again (it was open when the update started).'
    [void](Open-AppInFront $Dirs)   # (whether it started is not asked here, and must not be printed into the log)
}
Stop-KafkaTray
# The bridge DLL still in use (WoW or another program speaking with the voice) would stop the copy below (or the
# move of an earlier install folder) after the clean reinstall had begun: checked now, while nothing has been removed.
foreach ($dllFolder in @($InstallDir) + $moveFrom) {
    $dllInUse = Join-Path $dllFolder 'kafka_sapi.dll'
    if (-not (Test-Path -LiteralPath $dllInUse)) { continue }
    try { [IO.File]::Open($dllInUse, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None).Dispose() } catch {
        # Nothing was removed: the app it closed opens again (from where it is installed now)
        if ($studioWasOpen) { try { & $openAppAgain (@($InstallDir) + $moveFrom) } catch { } }
        throw "kafka_sapi.dll is in use (WoW, or another program speaking with the voice, is still running?): close it and run Install Kafka again. Nothing was removed."
    }
}
# Then whatever earlier kits left goes, and an earlier install folder moves into this one (common.ps1 Remove-EarlierKits). The
# app's logon task goes too, until step 6: whether it starts with Windows is kept meanwhile
Save-StartWithWindows (-not $NoTask)
if (Remove-EarlierKits -InstallDir $InstallDir -User $User -MoveFrom $moveFrom) { $studioWasOpen = $true }
# A -Checkpoint, -RefAudio or -RefText inside a folder that moved is in the new folder now
foreach ($earlier in $moveFrom) {
    foreach ($name in 'Checkpoint', 'RefAudio', 'RefText') {
        $value = "$(Get-Variable -Name $name -ValueOnly)"
        if (-not $value.StartsWith("$earlier\", 'OrdinalIgnoreCase') -or (Test-Path -LiteralPath $value)) { continue }
        $there = $InstallDir + $value.Substring($earlier.Length)
        if (Test-Path -LiteralPath $there) { Set-Variable -Name $name -Value $there }
    }
}
# Only administrators may change what runs from the install folder: Remove-EarlierKits saw to it before it removed
# anything, and this makes sure of it before anything new goes in
[void](Protect-InstallFolder $InstallDir)
# Known from here on, also when this is the first install and it stops: the next run goes on in this folder, and uninstall finds it
Confirm-Key $SettingsKey
Set-ItemProperty $SettingsKey -Name 'InstallDir' -Value $InstallDir
New-Item -ItemType Directory -Force -Path (Join-Path $InstallDir 'server') | Out-Null
$dllTarget = Join-Path $InstallDir 'kafka_sapi.dll'
try {
    Copy-Item -LiteralPath $dll -Destination $dllTarget -Force
} catch {
    throw "cannot replace $dllTarget (is WoW, or another program speaking with the voice, still running? close it and run Install Kafka again): $_"
}
Copy-Item -LiteralPath (Join-Path $Kit 'server\kafka_server.py'), (Join-Path $Kit 'server\requirements.txt'), (Join-Path $Kit 'server\requirements-fast.txt') -Destination (Join-Path $InstallDir 'server') -Force
Copy-Item -LiteralPath (Join-Path $Kit 'server\kafkatts') -Destination (Join-Path $InstallDir 'server') -Recurse -Force
# Only in what was just copied: server\engines\ is the player's, and one of their engines may hold a link
Get-ChildItem -LiteralPath (Join-Path $InstallDir 'server\kafkatts') -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force
$lexicon = Join-Path $InstallDir 'server\lexicon.txt'
$lexiconDefault = Join-Path $InstallDir 'server\lexicon.default.txt'
if (Test-Path -LiteralPath $lexicon) {   # (the folder's name may hold [ and ])
    $uneditedLexicon = (Test-Path -LiteralPath $lexiconDefault) -and ((Get-FileHash -LiteralPath $lexicon -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $lexiconDefault -Algorithm SHA256).Hash)
    if ($uneditedLexicon) {
        Copy-Item -LiteralPath (Join-Path $Kit 'server\lexicon.txt') -Destination $lexicon -Force
        Write-Host "  updated lexicon.txt with new pronunciations"
    } else {
        Write-Host "  keeping your edited lexicon.txt (the kit's is lexicon.default.txt)"
    }
} else {
    Copy-Item -LiteralPath (Join-Path $Kit 'server\lexicon.txt') -Destination $lexicon
}
Copy-Item -LiteralPath (Join-Path $Kit 'server\lexicon.txt') -Destination $lexiconDefault -Force
# The app (Koaxia TTS.exe): from the kit's app\ folder. A kit without it (one made from the repository
# without --app) installs the voice and says so.
$appExe = Install-AppExe -Kit $Kit -InstallDir $InstallDir
Install-KitRuntime -Kit $Kit -InstallDir $InstallDir
Copy-Item -LiteralPath @('common.ps1', 'uninstall.ps1', 'test-voice.ps1', 'simulate-wow.ps1', 'Test Kafka Voice.cmd', 'doctor.ps1',
                  'Kafka Doctor.cmd', 'Uninstall.cmd', 'kafka_tray.py', 'tray-helper.ps1', 'helper-ui.ps1', 'tutorial.html' | ForEach-Object { Join-Path $PSScriptRoot $_ }) `
          -Destination $InstallDir -Force
$kitAssets = Join-Path $PSScriptRoot 'assets'
if (Test-Path -LiteralPath $kitAssets) {
    $assetsDst = Join-Path $InstallDir 'assets'
    New-Item -ItemType Directory -Force -Path $assetsDst | Out-Null
    Get-ChildItem -LiteralPath $kitAssets -Force | Copy-Item -Destination $assetsDst -Recurse -Force
}
# Kafka's Piper voice: the server speaks with it while the real voice cannot.
$piperVoice = Join-Path $InstallDir 'piper\en_US-kafka-medium.onnx'
$kitPiper = Join-Path $Kit 'piper'
if (Test-Path -LiteralPath (Join-Path $kitPiper 'en_US-kafka-medium.onnx')) {
    New-Item -ItemType Directory -Force -Path (Join-Path $InstallDir 'piper') | Out-Null
    foreach ($file in @(Get-ChildItem -LiteralPath $kitPiper -Filter 'en_US-kafka-medium.onnx*' -File)) { Copy-VoiceFile $file.FullName $InstallDir "piper\$($file.Name)" }
} elseif (Test-Path -LiteralPath $piperVoice) {
    Write-Host "  keeping existing Piper voice ($piperVoice)"
} else {
    Write-Warning "the kit has no Piper voice (piper\): while Kafka's model loads, lines go to the backup voice"
    $piperVoice = $null
}
if ($clone) {
    $refsDir = Join-Path $InstallDir 'refs'
    New-Item -ItemType Directory -Force -Path $refsDir | Out-Null
    $refAudioTarget = Join-Path $refsDir (Split-Path $RefAudio -Leaf)
    Copy-VoiceFile $RefAudio $InstallDir "refs\$(Split-Path $RefAudio -Leaf)"
    $RefAudio = $refAudioTarget
    if ($RefText) {
        $refTextTarget = Join-Path $refsDir (Split-Path $RefText -Leaf)
        Copy-VoiceFile $RefText $InstallDir "refs\$(Split-Path $RefText -Leaf)"
        $RefText = $refTextTarget
    }
    # LuxTTS clones from the kit's 4.75 s clip beside the 9.5 s one (kafkatts/luxtts.py short_reference).
    $kitRefs = Join-Path $Kit 'refs'
    foreach ($name in @('kafka_ref_short.wav', 'kafka_ref_short.txt')) {
        $src = Join-Path $kitRefs $name
        if (Test-Path -LiteralPath $src) { Copy-VoiceFile $src $InstallDir "refs\$name" }
    }
}
Write-Host "  bridge: $dll -> $dllTarget"
# The app is signed with the same certificate (Windows and antivirus see a publisher this PC trusts).
$scriptsToSign = @(@('common.ps1', 'uninstall.ps1', 'test-voice.ps1', 'simulate-wow.ps1', 'doctor.ps1', 'tray-helper.ps1', 'helper-ui.ps1') |
    ForEach-Object { Join-Path $InstallDir $_ })
if ($appExe) { $scriptsToSign += $appExe }
$thumbprint = Protect-BridgeDll -Path $dllTarget -AdditionalPaths $scriptsToSign
Write-Host "  signed kafka_sapi.dll and $($scriptsToSign.Count) more files (the app and the scripts), and trusted the signature on this PC only (certificate $thumbprint, private key deleted)"

# ---- 3. Python, PyTorch and qwen-tts ------------------------------------------------------------
$venv = Join-Path $InstallDir 'venv'
$venvPython = Join-Path $venv 'Scripts\python.exe'
$venvPythonw = Join-Path $venv 'Scripts\pythonw.exe'
# A full kit (tools/make_kit.sh --offline) carries its own Python (python\, a relocatable build that
# needs no installer) and every package as wheels (wheels\): nothing is downloaded, and no Python
# already on the PC matters.
$kitPython = Join-Path $Kit 'python\python.exe'
$kitWheels = Join-Path $Kit 'wheels'
$offline = (Test-KitWheels $Kit) -and -not $Standard
$marker = Join-Path $venv '.kafka-ok'   # written once every package is in: a venv without it is half made
if ((Test-Path -LiteralPath $venvPython) -and -not (Test-TrustedVenv $venv)) {
    if ($SkipPython) { throw "Programs without administrator rights could change the Python environment in $venv, and the installer runs it as administrator. $fullKitHow" }
    Write-Host '  programs without administrator rights could change the Python environment: making it again'
    Remove-KitTree $venv
}
if ($smallKit -and -not (Test-Path -LiteralPath $venvPython)) {
    $still = @(Get-MovedFrom | Where-Object { Test-Path -LiteralPath "$_\venv\Scripts\python.exe" })   # (Join-Path stops at a drive that is not there)
    if ($still.Count) { throw "The Python environment is still in $($still[0]): it could not move (the lines above say why: a file in use, or no room on the disk). Restart the PC or make room, then start this update again: it goes on from here." }
    throw "The Python environment of the earlier install could not be kept. $fullKitHow"
}
if (-not $SkipPython -or -not (Test-Path -LiteralPath $venvPython)) {
    Write-GlitchStep 3 7 $(if ($offline) { 'PYTHON & PYTORCH RUNTIME (OFFLINE KIT, NO DOWNLOAD)' } else { 'PYTHON & PYTORCH CUDA 12.8 RUNTIME (~3 GB DOWNLOAD FIRST TIME)' })
    Install-VCRuntime -Kit $Kit
    if (-not $Python -and (Test-Path -LiteralPath $kitPython)) {
        $privatePython = Join-Path $InstallDir 'python'
        Write-Host "  copying the kit's Python to $privatePython"
        # Beside its place first: the one that is there stays until this one is whole (a run that stops leaves no half a Python)
        Remove-KitTree "$privatePython.copying"
        Copy-Item -LiteralPath (Join-Path $Kit 'python') -Destination "$privatePython.copying" -Recurse -Force
        if ($script:TheirPython -and (Test-Path -LiteralPath $privatePython)) { Move-Aside $privatePython $InstallDir "it may be another program's, and this kit brings a Python by that name" }
        try { Remove-MarkedFolder $privatePython } catch { throw "$($_.Exception.Message): close what uses it (or restart the PC) and run Install Kafka again" }
        try { Move-ByName "$privatePython.copying" $privatePython } catch {   # (an antivirus has a file in it open, say)
            Copy-Item -LiteralPath (Join-Path $Kit 'python') -Destination $privatePython -Recurse -Force
        }
        Set-AdminOwner $privatePython
        $Python = Join-Path $privatePython 'python.exe'
    } elseif (-not $Python -and $fullKit) {
        throw "the kit's Python (python\python.exe) is missing: extract the zip again and run Install Kafka again"
    }
    $keptPython = Join-Path $InstallDir 'python\python.exe'
    if (-not $Python -and (Test-Path -LiteralPath $keptPython)) {
        # A fast update (no Python in it) after the clean reinstall removed an earlier kit's venv: the kit's own
        # Python an earlier full install copied here makes it again.
        $Python = $keptPython
    }
    if (-not $Python) { $Python = Find-Python -AllowInstall:(-not $Yes) }
    if (-not (Test-TrustedPython $Python)) {
        throw "Programs without administrator rights could change $Python (or there is no Python there), and the installer runs it as administrator. Use one installed for all users."
    }
    Write-Host "  python: $Python"
    # A venv left by an earlier install may point at a Python that has gone or changed, or be half
    # made (the window closed part way): start again.
    if ((Test-Path -LiteralPath $venvPython) -and -not (Test-VenvBase -Venv $venv -Python $Python)) {
        Write-Host "  the old virtual environment was made with another Python: making it again"
        Remove-KitTree $venv
    } elseif ((Test-Path -LiteralPath $venvPython) -and -not (Test-Path -LiteralPath $marker)) {
        Write-Host "  an earlier install stopped part way (or was an older version): making the virtual environment again"
        Remove-KitTree $venv
    }
    # Every Python here runs isolated (common.ps1 Invoke-InstallerPython). Not the ones pip starts itself to build a package
    # from its source: a kit has every package built, a checkout of the repository gets them from the internet
    if (-not (Test-Path -LiteralPath $venvPython)) {
        # pip in a step of its own: venv would start it without -I
        Invoke-InstallerPython $Python @('-m', 'venv', '--without-pip', $venv); Assert-Exit "creating the virtual environment"
        Invoke-InstallerPython $venvPython @('-m', 'ensurepip', '--upgrade', '--default-pip'); Assert-Exit "adding pip to the virtual environment"
    }
    $from = if ($offline) { @('--no-index', '--find-links', $kitWheels) } else { @() }
    $pip = @('-m', 'pip', 'install')
    $unpip = @('-m', 'pip', 'uninstall', '-y')
    Invoke-InstallerPython $venvPython ($pip + @('--upgrade', 'pip', '--quiet') + $from); Assert-Exit "updating pip"
    $lock = Join-Path $kitWheels 'requirements-lock.txt'
    if ($offline -and (Test-Path -LiteralPath $lock)) {
        # Every package at the exact version the kit was built and tested with.
        Write-Host "  installing PyTorch and the voice's packages from the kit (5 to 10 minutes; the window may look still)"
        Invoke-Quiet { Invoke-InstallerPython $venvPython ($unpip + 'qwen-tts') } | Out-Null
        Invoke-InstallerPython $venvPython ($pip + $from + @('-r', $lock)); Assert-Exit "installing the packages from the kit"
    } else {
        $torch = @("torch==$TorchVersion", "torchaudio==$TorchVersion")
        if ($offline) {
            # Pinned, so a newer PyTorch left by an older installer is replaced (2.10.0 matches the kit's 2.10.0+cu128).
            Invoke-InstallerPython $venvPython ($pip + $from + $torch); Assert-Exit "installing PyTorch from the kit"
        } else {
            Invoke-InstallerPython $venvPython ($pip + $torch + @('--index-url', $TorchIndex)); Assert-Exit "installing PyTorch from $TorchIndex (check the internet connection and run Install Kafka again)"
        }
        # qwen-tts and qwen-tts-hf (which the fast engine needs) both provide the qwen_tts package:
        # one or the other.
        if (-not $Standard) {
            Invoke-Quiet { Invoke-InstallerPython $venvPython ($unpip + 'qwen-tts') } | Out-Null
            Invoke-InstallerPython $venvPython ($pip + $from + @('-r', (Join-Path $InstallDir 'server\requirements-fast.txt'))); Assert-Exit "installing faster-qwen3-tts"
        } else {
            Invoke-Quiet { Invoke-InstallerPython $venvPython ($unpip + @('faster-qwen3-tts', 'qwen-tts-hf')) } | Out-Null
            Invoke-InstallerPython $venvPython ($pip + @('-r', (Join-Path $InstallDir 'server\requirements.txt'))); Assert-Exit "installing qwen-tts"
        }
        # The Piper fallback voice; the Rust app owns the tray.
        Invoke-InstallerPython $venvPython ($pip + $from + @('piper-tts==1.9.0')); Assert-Exit "installing piper-tts"
    }
    Set-AdminOwner $venv
    Set-Content -LiteralPath $marker -Value "installed $(Get-Date -Format s), kit $kitVersion"
}
# PyTorch must load and run on the card: an import error is shown as it is, not as "no GPU".
$probe = "import torch; ok = torch.cuda.is_available() and float((torch.ones(8, device='cuda') * 2).sum()) == 16.0; " +
         "print(torch.__version__, '|', torch.cuda.get_device_name(0) if ok else 'none')"
$saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
$probeOut = @(Invoke-InstallerPython $venvPython @('-c', $probe) 2>&1 | ForEach-Object { "$_" })
$probeCode = $LASTEXITCODE
$ErrorActionPreference = $saved
if ($probeCode -ne 0) {
    $probeOut | Select-Object -Last 8 | ForEach-Object { Write-Host "    $_" -ForegroundColor Red }
    Remove-Item -LiteralPath $marker -Force -ErrorAction SilentlyContinue
    if (($probeOut -join "`n") -match 'no kernel image|not compatible with the current PyTorch|cuda capability') {
        throw "this graphics card is too old for the voice's PyTorch: it needs an NVIDIA RTX 20-series / GTX 16-series or newer"
    }
    throw "PyTorch does not load (the red lines above say why). Run Install Kafka again; if it stops here again, attach a photo of this window to a new issue: $ProjectGitHub/issues"
}
$gpu = @($probeOut | Where-Object { $_ -match ' \| ' } | Select-Object -Last 1)[0]
if ($gpu -match '\| none$') {
    Write-Warning "PyTorch ($gpu) sees no CUDA GPU: the voice would run on the CPU, far too slowly for chat. Update the NVIDIA driver (nvidia.com/drivers) and restart the PC."
} else {
    Write-Host "  PyTorch $gpu"
}

if ($isRepoId) {
    # Kept once in the install folder, so the server needs no internet and no per-user cache.
    $modelDir = Join-Path $InstallDir ('models\' + ($Checkpoint -replace '/', '--'))
    # A kit built with the model (tools/make_kit.sh --with-model) carries it in models\.
    $bundled = Join-Path $Kit ('models\' + ($Checkpoint -replace '/', '--'))
    $inKit = -not (Test-Checkpoint -Folder $bundled -Speaker $Speaker)
    $sizes = { param($d) if (Test-Path -LiteralPath $d) { @(Get-ChildItem -LiteralPath $d -Recurse -File | ForEach-Object { "$($_.FullName.Substring($d.Length)) $($_.Length)" } | Sort-Object) -join '|' } }
    # (a copy that was stopped has its whole size already)
    if (-not (Test-Checkpoint -Folder $modelDir -Speaker $Speaker) -and -not (Test-HalfCopy (Join-Path $modelDir 'model.safetensors')) -and (-not $inKit -or (& $sizes $modelDir) -eq (& $sizes $bundled))) {
        Write-Step "The voice model is already installed"
    } else {
        # A model by the kit's name with other weights in it is the player's, also one that could not speak here
        $modelRel = "models\$(Split-Path $modelDir -Leaf)"
        if ((Test-Path -LiteralPath $modelDir) -and $KitContent.ContainsKey($modelRel) -and -not (Test-KitWeights $InstallDir $modelRel)) {
            Move-Aside $modelDir $InstallDir "it is not the kit's own, which goes there now"
        }
        if ($inKit) {
            Write-Step "Copying the model that came with the kit (4.5 GB, a few minutes; the window may look still)"
            New-Item -ItemType Directory -Force -Path $modelDir | Out-Null
            Get-ChildItem -LiteralPath $bundled -Force | Copy-Item -Destination $modelDir -Recurse -Force
            $why = Test-Checkpoint -Folder $modelDir -Speaker $Speaker
            if ($why) { throw "copying the model to $modelDir failed: $why" }
        } else {
            Write-Step "Downloading $Checkpoint (about 4.5 GB the first time)"
            Invoke-InstallerPython $venvPython @('-c', 'import sys; from huggingface_hub import snapshot_download; snapshot_download(sys.argv[1], local_dir=sys.argv[2])', $Checkpoint, $modelDir)
            Assert-Exit "downloading $Checkpoint"
        }
    }
    $Checkpoint = $modelDir
}

# ---- 4. The server's scheduled task ---------------------------------------------------------------
$serverArgs = @("`"$(Join-Path $InstallDir 'server\kafka_server.py')`"", '--checkpoint', "`"$Checkpoint`"", '--port', $Port)
if ($clone) {
    $serverArgs += @('--ref-audio', "`"$RefAudio`"")
    if ($RefText) { $serverArgs += @('--ref-text', "`"$RefText`"") }
} else {
    $serverArgs += @('--speaker', $Speaker)
}
if ($piperVoice) { $serverArgs += @('--piper', "`"$piperVoice`"") }
$startCmd = Join-Path $InstallDir 'start-server.cmd'
$serverDir = Join-Path $InstallDir 'server'
# The base interpreter the venv's pythonw.exe would start (and wait for): started directly, one process, not two
$basePythonw = Get-BasePythonw $venvPythonw
Write-StartServerCmd -Path $startCmd -Task $TaskName -Pythonw $venvPythonw -ServerArgs $serverArgs -WorkingDirectory $serverDir -Port $Port -BasePythonw $(if ($basePythonw) { $basePythonw } else { '' })
# How Koaxia TTS starts the server itself (common.ps1 Start-KafkaServerDirect)
Confirm-Key $SettingsKey   # never emptied: it also holds the voice kept for uninstall and the player's switches
Set-ItemProperty $SettingsKey -Name 'ServerPythonw' -Value $venvPythonw
Set-ItemProperty $SettingsKey -Name 'ServerArgs' -Value ($serverArgs -join ' ')
Set-ItemProperty $SettingsKey -Name 'ServerDir' -Value $serverDir
Clear-AppQuitFlag -User $User   # installing is asking for the voice: a Quit before it no longer keeps it down
# The server's task has no trigger (it starts nothing by itself), so it is registered with -NoTask too: it is
# what start-server.cmd runs when a line finds the server down. -NoTask leaves out only the app's logon task.
Write-GlitchStep 4 7 'REGISTERING THE TTS SERVER TASK'
Register-ServerTask -Task $TaskName -Pythonw $venvPythonw -ServerArgs $serverArgs -WorkingDirectory $serverDir -User $User
Clear-LoadTries -User $User   # earlier failed tries would make the new server wait before loading
if (-not $NoTask) {
    Start-ScheduledTask -TaskName $TaskName
    Write-Host "  task '$TaskName' registered and started"
} else {
    Write-Host "  task '$TaskName' registered (on demand only)"
}

# ---- 5. The COM class and the voice token ------------------------------------------------------------
Write-GlitchStep 5 7 "REGISTERING 64-BIT SAPI VOICE '$VoiceName'"
# Made fresh: every earlier registration of the bridge goes first (by its CLSID). Done here, not with the rest of
# the clean reinstall, so that an install stopped before this point leaves WoW a voice (the bridge speaks with
# its fallback voice while the server is down).
Remove-KitVoiceRegistration
$classKey = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid"
Confirm-Key "$classKey\InprocServer32"
Set-ItemProperty $classKey -Name '(default)' -Value 'Kafka TTS SAPI bridge'
Set-ItemProperty "$classKey\InprocServer32" -Name '(default)' -Value $dllTarget
Set-ItemProperty "$classKey\InprocServer32" -Name 'ThreadingModel' -Value 'Both'

$tokenKey = Get-TokenKeyName -VoiceName $VoiceName
$token = "$VoicesTokens\$tokenKey"
$backupToken = "$BackupRoot\Tokens\$tokenKey"
$otherVoice = Save-OtherVoice $tokenKey   # the voicepack's Piper Kafka, before this voice takes its place
if ($otherVoice) { Write-Host "  kept the previous '$VoiceName' ($otherVoice) as the backup voice" }
Confirm-Key "$token\Attributes"
Set-ItemProperty $token -Name '(default)' -Value $VoiceName
Set-ItemProperty $token -Name '409' -Value $VoiceName
Set-ItemProperty $token -Name 'CLSID' -Value $Clsid
Set-ItemProperty $token -Name 'ServerHost' -Value '127.0.0.1'
Set-ItemProperty $token -Name 'ServerPort' -Value $Port -Type DWord
Set-ItemProperty $token -Name 'FirstAudioMs' -Value 6000 -Type DWord
Set-ItemProperty $token -Name 'StartCommand' -Value (Get-StartCommand $startCmd)
$fallback = Find-FallbackToken -BackupToken $backupToken
if ($fallback) {
    Set-ItemProperty $token -Name 'FallbackToken' -Value $fallback
    Write-Host "  backup voice (it speaks while the TTS server is off): $fallback"
} else {
    Remove-ItemProperty $token -Name 'FallbackToken' -ErrorAction SilentlyContinue
    Write-Warning "no backup voice found: lines are silent while the TTS server is off"
}
foreach ($pair in @(@('Name', $VoiceName), @('Gender', 'Female'), @('Age', 'Adult'), @('Language', '409'),
                    @('Vendor', 'Spoken Players'))) {
    Set-ItemProperty "$token\Attributes" -Name $pair[0] -Value $pair[1]
}
Confirm-Key $SettingsKey
Set-ItemProperty $SettingsKey -Name 'InstallDir' -Value $InstallDir
Set-ItemProperty $SettingsKey -Name 'Checkpoint' -Value $Checkpoint
Set-ItemProperty $SettingsKey -Name 'Voice' -Value $(if ($clone) { "clone of $RefAudio" } else { "fine-tuned speaker $Speaker" })
Set-ItemProperty $SettingsKey -Name 'TokenKey' -Value $tokenKey
Set-ItemProperty $SettingsKey -Name 'User' -Value $User
Set-ItemProperty $SettingsKey -Name 'PlayerName' -Value $PlayerName
try {
    Confirm-Key 'HKCU:\SOFTWARE\KafkaTTS'
    Set-ItemProperty 'HKCU:\SOFTWARE\KafkaTTS' -Name 'PlayerName' -Value $PlayerName
} catch { }
Set-ItemProperty $SettingsKey -Name 'Certificate' -Value $thumbprint

# Desktop icons for everyone on the PC: "Test Kafka Voice" (she speaks, then says whatever is typed)
# and "Kafka Doctor" (checks everything, starts the server, writes KafkaDoctor.txt).
$appIco = Join-Path $InstallDir 'assets\kafka_app.ico'
foreach ($icon in @(@('Test Kafka Voice', 'Hear the Kafka voice, and type lines for her to say'),
                    @('Kafka Doctor', 'Check the Kafka voice, start its server, and write KafkaDoctor.txt'))) {
    try {
        $lnk = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) "$($icon[0]).lnk"))
        $lnk.TargetPath = Join-Path $InstallDir "$($icon[0]).cmd"
        $lnk.WorkingDirectory = $InstallDir
        $lnk.Description = $icon[1]
        if (Test-Path -LiteralPath $appIco) { $lnk.IconLocation = "$appIco,0" }
        $lnk.Save()
    } catch { Write-Warning "could not put '$($icon[0])' on the desktop ($($_.Exception.Message)): it is in $InstallDir" }
}

# Koaxia TTS in the Start menu: one app, its window and its tray icon (hidden in the tray at logon, the task
# registered in step 6; this opens it, or brings an open one to the front). The shortcuts of earlier kits went in
# step 2 (Remove-EarlierKits), by name.
try {
    $programs = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName
    New-Item -ItemType Directory -Force -Path $programs | Out-Null
    if ($appExe) { [void](New-AppShortcut -InstallDir $InstallDir -AppExe $appExe) }
    $guide = Join-Path $InstallDir 'tutorial.html'
    if (Test-Path -LiteralPath $guide) {
        $glnk = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $programs $GuideShortcutName))
        $glnk.TargetPath = $guide
        $glnk.WorkingDirectory = $InstallDir
        $glnk.Description = 'How to use Koaxia TTS and the Kafka voice with Spoken Players - Chat TTS, and how the Rust SAPI bridge works'
        if (Test-Path -LiteralPath $appIco) { $glnk.IconLocation = "$appIco,0" }
        $glnk.Save()
    }
    Update-DesktopShortcuts $User $InstallDir
} catch { Write-Warning "could not add 'Koaxia TTS' to the Start menu: $($_.Exception.Message)" }

# The app's window is WebView2 (built into Windows 11; most Windows 10 PCs have it from Edge). Without it the
# app cannot show its window: the voice still works, and the install says so rather than leaving it to fail.
$webView2 = 'not needed (no app)'
if ($appExe) {
    if (Test-WebView2Runtime) {
        $webView2 = 'installed'
    } else {
        $getIt = $true
        if ($interactiveInstall) {
            Write-Host '  Koaxia TTS needs the Microsoft Edge WebView2 Runtime, which this PC does not have (a free Microsoft download, about 2 MB, then it installs itself).' -ForegroundColor Yellow
            $getIt = (Read-GlitchChoice 'Download and install it now? (Y/N)' @('Y', 'N') 'Y') -eq 'Y'
        }
        $why = if ($getIt) { Write-Step 'Installing the Microsoft Edge WebView2 Runtime (the app window needs it)'; Install-WebView2Runtime } else { 'skipped' }
        if (-not $why) {
            $webView2 = 'installed now'
        } else {
            $webView2 = 'MISSING'
            Write-Warning ("Koaxia TTS cannot open its window without the Microsoft Edge WebView2 Runtime ($why). The voice in WoW works without it. " +
                           "Install it from $WebView2Bootstrapper (Microsoft's Evergreen setup), then open Koaxia TTS from the Start menu.")
        }
    }
    Write-Host "  WebView2 Runtime: $webView2"
}

# ---- 6. Prove it: what WoW needs, checked where WoW looks ------------------------------------------------
Write-GlitchStep 6 7 'VERIFYING WOW SAPI REGISTRATION, SIGNATURE & LAUNCHING THE APP'
$wineKey = Get-WineKey -User $User
if (Test-Path -LiteralPath $wineKey) {
    # Blizzard's own fix (support article 354390): while this key exists, WoW shows no Windows voice.
    # Some game tools add it; Windows itself never uses it. Kept as a .reg file, then removed.
    # The backup goes where uninstalling Kafka does not delete it.
    # C:\ProgramData lets any user make the folder first: only one Get-AdminDataFolder vouches for is written in,
    # and an old backup (or a link left in its place) is removed, not written through.
    $wineBackup = Join-Path $env:ProgramData 'KafkaTTS\wine-key-backup.reg'
    $exported = $false
    if (Get-AdminDataFolder (Split-Path $wineBackup)) {
        Remove-Item -LiteralPath $wineBackup -Force -ErrorAction SilentlyContinue
        if (-not (Test-Path -LiteralPath $wineBackup) -and (Test-SafeUserPath $wineBackup)) {
            $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
            & reg.exe export (($wineKey -replace '^Registry::', '') -replace '^HKCU:', 'HKCU') $wineBackup /y 2>&1 | Out-Null
            $exported = $LASTEXITCODE -eq 0
            $ErrorActionPreference = $saved
        }
    }
    if ($exported) {
        Remove-Item -LiteralPath $wineKey -Recurse -Force
        Write-Host "  removed $($wineKey -replace '^Registry::', '') (WoW hides Windows voices while it exists; saved to $wineBackup)" -ForegroundColor Yellow
    } else {
        Write-Warning "could not save a copy of $($wineKey -replace '^Registry::', ''), so it was left in place (the check below names it)"
    }
}
$problems = @(Show-VoiceChecks (Get-VoiceChecks -TokenKey $tokenKey -WineKey $wineKey))
if ($problems.Count) {
    $first = $problems[0]
    throw ("The voice is installed but WoW could not use it: $($first.Name): $($first.Detail). " +
           "Do this: $($first.Fix). If it stops here again, double-click 'Kafka Doctor' on the desktop: it says what to do next.")
}
# What the app and get-kafka.ps1 take for the installed version (Alpha 0.x.y): this kit's, or none. Only now that WoW can use the
# voice: an install that stopped before this is no installed kit, and the next try goes on with it
if (Test-Path -LiteralPath $versionFile) { Copy-Item -LiteralPath $versionFile (Join-Path $InstallDir 'kit-version.txt') -Force }
else { Remove-Item -LiteralPath (Join-Path $InstallDir 'kit-version.txt') -Force -ErrorAction SilentlyContinue }

$trayState = 'does not start with Windows (it is in the Start menu)'
if (-not $appExe) {
    $trayState = 'not in this kit'
} elseif (-not $NoTask) {
    Write-Step "Starting Koaxia TTS in the tray"
    # The app at logon, hidden in the tray (it starts the server): Koaxia TTS.exe --minimized, the one logon task
    Register-StudioTrayTask -Task $TrayTaskName -Exe $appExe -User $User
    Start-ScheduledTask -TaskName $TrayTaskName
    $until = (Get-Date).AddSeconds(30)
    while (@(Get-VoiceStudioProcesses).Count -eq 0 -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
    Start-Sleep -Seconds 3   # one that fails at once exits in this time
    if (@(Get-VoiceStudioProcesses).Count) {
        $trayState = 'running in the tray (bottom right of the taskbar; click ^ if it is hidden)'
    } else {
        $trayState = 'did not start'
        $profileDir = Get-UserProfileDir $User
        $appLog = if ($profileDir) { Join-Path $profileDir 'AppData\Local\KafkaTTS\app.log' } else { Join-Path (Get-LogDir) 'app.log' }
        Write-Warning "Koaxia TTS did not start in the tray (the voice works without it). $appLog says:"
        $from = [long]-4096
        $tail = Read-UserFile $appLog ([ref]$from) 4096
        if ($tail) { [Text.Encoding]::UTF8.GetString($tail) -split "`r?`n" | Where-Object { $_.Trim() } | Select-Object -Last 8 | ForEach-Object { Write-Host "    $($_ -replace '[\x00-\x1F\x7F]', ' ')" } }
    }
    Write-Host "  Koaxia TTS: $trayState"
}
Remove-ItemProperty -LiteralPath $SettingsKey -Name 'StartWithWindows' -ErrorAction SilentlyContinue   # the task, or its absence, says it now

# ---- 7. Prove it: start the server, wait, and speak through the real voice ---------------------------------
Write-GlitchStep 7 7 'LIVE VOICE TEST // WARMING MODEL & SPEAKING PERSONAL STATUS LINE'
Write-Host "  The server loads Kafka's model (1 to 8 minutes the first time), then she speaks (turn your speakers up)." -ForegroundColor Cyan
$tested = Invoke-VoiceTest -InstallDir $InstallDir -VoiceName $VoiceName -User $User -Port $Port   # as the player, never as administrator
try { $speed = [double](Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3).speed } catch { $speed = 0 }
if ($tested -eq 0 -and $speed -gt 0 -and $speed -lt 1.3) {
    Write-Warning ("the graphics card makes speech at only $([Math]::Round($speed, 2))x real time: lines may stutter or start late in game. " +
                   "Update the NVIDIA driver, and lower WoW's graphics settings.")
}

Write-GlitchBox 'KOAXIA TTS // INSTALLATION COMPLETE' @(
    "Project    : $ProjectName by $ProjectAuthor"
    "GitHub     : $ProjectGitHub"
    "Voice      : $VoiceName (64-bit SAPI 5, signed & trusted Valid)"
    "App        : Koaxia TTS, $trayState (WebView2 Runtime $webView2)"
    "WoW Setup  : Close & restart WoW, type /sp, pick '$VoiceName'"
    "Logs       : %LOCALAPPDATA%\KafkaTTS (server.log, qwen.log, bridge.log, app.log)"
    "Lexicon    : $lexicon (live reload on next line)"
) 'Green'
if ($RestartNeeded) { Write-Host "  Restart the PC once to finish installing the Visual C++ runtime." -ForegroundColor Yellow }
Write-Host "  Checked: the voice engine is signed (Valid) and trusted, '$VoiceName' is registered where WoW looks, and Windows lists it." -ForegroundColor Green
Write-Host "  Koaxia TTS: $trayState"
$serverSays = Get-ServerSays $Port
switch ("$tested") {
    '0' { Write-Host "  Test: KAFKA spoke the test line through the real Windows voice. Everything works." -ForegroundColor Green }
    '2' { Write-Host "  Test: her Piper voice spoke; her real voice was not ready in time (the TTS server: $serverSays). 'Kafka Doctor' on the desktop finds out why." -ForegroundColor Yellow }
    '3' { Write-Host "  Test: the backup voice spoke (a Windows voice, or the Voicepack's own Kafka), not this Kafka: $(if ($serverSays) { "the TTS server had no voice ready in time ($serverSays)" } else { 'the TTS server is not running' }). 'Kafka Doctor' on the desktop finds out why." -ForegroundColor Red }
    '5' { Write-Host "  Test: a voice spoke the test line, but the logs do not say which. 'Kafka Doctor' on the desktop finds out." -ForegroundColor Yellow }
    '' { Write-Host "  Test: the voice test did not run as $User. Double-click 'Test Kafka Voice' on the desktop to hear her." -ForegroundColor Yellow }
    default { Write-Host "  Test: Kafka did not speak the test line. 'Kafka Doctor' on the desktop finds out why." -ForegroundColor Red }
}
Write-Host ''
Write-Host "  In WoW: start the game AFTER this install (it reads the voice list when it starts), type /sp and pick '$VoiceName'."
Write-Host "  Koaxia TTS lives by the clock: its icon has no dot when Kafka is ready. Click it to open the app, right-click for Test voice, Kafka Doctor or Quit."
Write-Host "  Logs: %LOCALAPPDATA%\KafkaTTS (server.log, qwen.log, bridge.log, app.log)"
Write-Host "  Pronunciations: $lexicon (applies on the next line, no restart)"
$enginesNote = Get-AddedEnginesNote $InstallDir
if ($enginesNote) { Write-Host "  Your voice engines: $enginesNote" }   # the installer window repeats this line at the end
$lostVoice = Get-LostVoiceNote $tokenKey
if ($lostVoice) { Write-Host "  Backup voice: $lostVoice" -ForegroundColor Yellow }   # and these
$leftNote = Get-EarlierLeftNote
if ($leftNote) { Write-Host "  Earlier folder: $leftNote" -ForegroundColor Yellow }
$asideNote = Get-MovedAsideNote $InstallDir
if ($asideNote) { Write-Host "  Set aside: $asideNote" -ForegroundColor Yellow }
if ($studioWasOpen) {
    try { & $openAppAgain $InstallDir } catch { Write-Warning "could not open Koaxia TTS again ($($_.Exception.Message)): it is in the Start menu" }
}
$finished = $true

if ($interactiveInstall) {
    while ($true) {
        Write-GlitchBox 'NEXT ACTIONS // TRY KOAXIA TTS RIGHT NOW' @(
            '[1] Open Setup Guide in browser (tutorial.html)'
            '[2] Open Koaxia TTS (live status, WoW setup, models)'
            '[3] Test Kafka Voice (type lines for her to say)'
            '[4] Run WoW Spoken Players Simulator (simulate-wow.ps1)'
            '[Enter] Finish'
        ) 'Cyan'
        $next = Read-GlitchChoice 'Launch now? (1/2/3/4/D)' @('1', '2', '3', '4', 'D') 'D'
        if ($next -eq 'D') { break }
        if ($next -eq '1') {
            $guide = Join-Path $InstallDir 'tutorial.html'
            Open-AsUser $guide   # as the signed-in user, not in an administrator's browser
        } elseif ($next -eq '2') {
            [void](Start-VoiceStudio $InstallDir)
        } elseif ($next -eq '3') {
            [void](Start-KitWindow $User $InstallDir 'test-voice.ps1' $VoiceName '-Interactive')   # in a window of the player's
        } elseif ($next -eq '4') {
            [void](Start-KitWindow $User $InstallDir 'simulate-wow.ps1' $VoiceName -StaysOpen)
        }
    }
}
} finally {
    # A stop after the clean reinstall began leaves no old tasks to give back (they are made again by the next
    # run): the red text says what to do, and running Install Kafka again finishes it.
    if ($owned) { try { $mutex.ReleaseMutex() } catch { } }
    $mutex.Dispose()
    Remove-InstallerTemp
    $title = if ($finished) { 'Koaxia TTS by TJX - finished, you can close this window' } else { 'Koaxia TTS by TJX - stopped (read the red text), you can close this window' }
    try { $Host.UI.RawUI.WindowTitle = $title } catch { }
}
