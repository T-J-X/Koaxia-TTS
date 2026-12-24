<#
.SYNOPSIS
  Removes the Kafka voice: stops and unregisters the server, removes the voice (putting back the
  voicepack's Piper Kafka if install.ps1 replaced it), the COM class and the installed files.
  The checkpoint, wherever it is, is not touched. Run as administrator.

.DESCRIPTION
  What the kit put in the install folder goes, and with nothing else in it the folder too. What is the player's (edits to the
  lexicon, voice engines, clips and voice models of their own) or another program's stays where it is, and is named. The same
  goes for earlier install folders that an update had to leave.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File "C:\Program Files\Koaxia TTS\uninstall.ps1"
#>
[CmdletBinding()]
param([switch]$KeepFiles)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
. "$PSScriptRoot\common.ps1"   # (no command is looked up before Protect-InstallerEnvironment)
Assert-Admin
Protect-InstallerEnvironment

$settings = Get-ItemProperty $SettingsKey -ErrorAction SilentlyContinue
$installDir = if ($settings -and $settings.PSObject.Properties['InstallDir']) { $settings.InstallDir } else { $null }
$tokenKey = if ($settings -and $settings.PSObject.Properties['TokenKey']) { $settings.TokenKey } else { 'SpokenPlayers_kafka' }
$movedFrom = @(Get-MovedFrom)   # where an update left something

Write-Step 'Stopping Koaxia TTS and the server'
Suspend-ServerTask | Out-Null
try { [void](Stop-VoiceStudio) } catch { }   # Koaxia TTS.exe, asked first (its exit event), so its tray icon goes too
[void](Remove-KitTasks -Note '')               # its logon task and the server's task, by name
Stop-KafkaTray
Stop-KafkaServer
Clear-AppQuitFlag
# The Start menu entry, the guide and the desktop icons, by name; the player's own folders too (install.ps1 kept
# who plays as User)
$player = if ($settings -and $settings.PSObject.Properties['User']) { "$($settings.User)" } else { '' }
[void](Remove-KitShortcuts $player)

Write-Step 'Removing the voice'
$token = "$VoicesTokens\$tokenKey"
$backup = "$BackupRoot\Tokens\$tokenKey"
$owner = Get-RegValue -Path $token -Name 'CLSID'
$ours = $owner -eq $Clsid
if ($owner -and -not $ours) {
    # The voicepack's setup has put its own voice back since: newer than the copy kept here
    Write-Host "  left $tokenKey as it is: it is another voice engine's again"
} elseif (Test-VoiceEngine $backup) {
    if ($ours) { Remove-Item $token -Recurse -Force }
    Copy-RegistryKey -From $backup -To $token
    Write-Host "  put back the previous voice under $tokenKey"
} elseif ($ours) {
    Remove-Item $token -Recurse -Force
    Write-Host "  removed $tokenKey"
}
Remove-Item "HKLM:\SOFTWARE\Classes\CLSID\$Clsid" -Recurse -Force -ErrorAction SilentlyContinue
Remove-BridgeCertificates
Write-Host '  removed the certificate the voice was signed with'

# The app goes even with -KeepFiles (that keeps the voice's files, not the program): Koaxia TTS.exe, and the names
# earlier kits gave it (True Kafka TTS.exe)
if ($installDir) {
    foreach ($name in @($AppExeName) + $LegacyAppExeNames) {
        $app = "$installDir\$name"   # (Join-Path stops at a drive that is not there)
        try {
            if (Test-Path -LiteralPath $app) { Remove-Item -LiteralPath $app -Force; Write-Host "  removed $name" }
        } catch { Write-Warning "$name is in use: quit Koaxia TTS from its tray icon and delete $app by hand" }
    }
    foreach ($name in $KitRuntimeNames + 'onnxruntime-licenses.txt') {   # what only the app uses
        $part = "$installDir\$name"
        try {
            if ((Test-Path -LiteralPath $part) -and ($KitFileNames -contains $name -or (Test-KitRuntime $part))) { Remove-Item -LiteralPath $part -Force; Write-Host "  removed $name" }
        } catch { Write-Warning "$name is in use: delete $part by hand" }
    }
}

# This script may be running from inside the folder: its last step then waits until it has ended (ping waits about 3 seconds)
$here = [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
$system = [Environment]::SystemDirectory
if (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir) -and
    -not ((Test-KitFolder $installDir) -and (Test-NoReparsePoint $installDir))) {
    Write-Warning "leaving $($installDir): it does not look like the kit's any more, or a link leads to it. Delete it by hand if you no longer need it."
} elseif (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir) -and @(Get-PlayersThings $installDir).Count) {
    # Only the kit's own, by name: the rest is the player's, or another program's
    Write-Step "Removing Koaxia TTS from $installDir"
    # (cmd is still reading Uninstall.cmd when that started this script)
    Remove-KitParts $installDir -Keep $(if ($here -ieq $installDir.TrimEnd('\')) { 'Uninstall.cmd' })
    $left = @(Get-Contents $installDir | Where-Object { $_ -ne 'Uninstall.cmd' })
    if ($left.Count) { Write-Left "$installDir stays, because this in it is, or may be, yours or another program's. Delete what you no longer need by hand:" $left }
    if ($here -ieq $installDir.TrimEnd('\')) {
        $env:KTTS_REMOVE = Join-Path $here 'Uninstall.cmd'
        [void](Start-Program "$system\cmd.exe" "/v:on /d /c `"`"$system\ping.exe`" -n 4 127.0.0.1 >nul & del `"!KTTS_REMOVE!`"`"" -Hidden)
    }
} elseif (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir)) {
    Write-Step "Removing $installDir"
    $dll = Join-Path $installDir 'kafka_sapi.dll'
    try {
        if (Test-Path -LiteralPath $dll) { Remove-Item -LiteralPath $dll -Force }
    } catch {
        Write-Warning "kafka_sapi.dll is in use (WoW still running?): close it and delete $installDir by hand"
    }
    if ($here -ieq $installDir.TrimEnd('\')) {
        $env:KTTS_REMOVE = $installDir   # put in after cmd has read the command (common.ps1 Remove-KitTree)
        [void](Start-Program "$system\cmd.exe" "/v:on /d /c `"`"$system\ping.exe`" -n 4 127.0.0.1 >nul & rmdir /s /q `"!KTTS_REMOVE!`"`"" -Hidden)
    } else {
        # Never through a link in it (a voice engine added by hand may keep its model elsewhere with one)
        try { Remove-KitTree $installDir } catch { Write-Warning "could not remove all of $($installDir): $($_.Exception.Message)" }
    }
}
# One on a drive that is not there cannot go now, and nothing remembers it after this
foreach ($away in @(@($installDir) + $movedFrom | Where-Object { "$_" -match '^[A-Za-z]:\\' -and -not (Test-Path -LiteralPath ([IO.Path]::GetPathRoot($_))) } | Select-Object -Unique)) {
    Write-Warning "Koaxia TTS is in $away, on a drive that is not there now.$(if (-not $KeepFiles) { ' Once the drive is back, copy what is yours out of that folder (voice models, clips, voice engines, lexicon edits), then delete it by hand.' })"
}
# Earlier install folders that an update had to leave, while they are still the kit's
foreach ($earlierDir in @(@(Get-LegacyDefaultInstallDir) + $movedFrom | Select-Object -Unique)) {
    if ($KeepFiles -or -not (Test-KitFolder $earlierDir)) { continue }
    if ($installDir -and [IO.Path]::GetFullPath($installDir).TrimEnd('\') -ieq $earlierDir) { continue }
    $why = if (-not (Test-NoReparsePoint $earlierDir)) { 'it is, or is inside, a link to another folder' }
           elseif (-not (Test-OnlyAdminsChange $earlierDir) -or -not (Test-FixedPath $earlierDir)) { 'other programs could put another folder in its place while this deletes in it' }
    if ($why) { Write-Left "leaving $earlierDir, where an earlier Koaxia TTS is: $why. Delete it by hand once you no longer need this in it:" @(Get-Contents $earlierDir); continue }
    Write-Step "Removing Koaxia TTS from $earlierDir (where an earlier one was)"
    # (a voice model in one that an update left may be the reason why: it stays, by the kit's name too)
    $models = $movedFrom -contains $earlierDir -and @(Get-ChildItem -LiteralPath (Join-Path $earlierDir 'models') -Force -ErrorAction SilentlyContinue).Count
    if (-not $models -and -not @(Get-PlayersThings $earlierDir).Count -and -not (Test-TheirVenv $earlierDir)) {
        try { Remove-KitTree $earlierDir } catch { Write-Warning "could not remove $($earlierDir): $($_.Exception.Message)" }
        continue
    }
    Remove-KitParts $earlierDir -Keep $(if ($models) { 'models' })
    $left = @(Get-Contents $earlierDir | Where-Object { -not "$installDir\".StartsWith("$earlierDir\$_\", 'OrdinalIgnoreCase') })   # (nor this install in it)
    if ($left.Count) { Write-Left "$earlierDir stays, because this in it may be yours. Delete what you no longer need by hand:" $left }
}
Remove-InstallerData
Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue   # (last: closed before this, it can run again)
Remove-InstallerTemp
Write-Step 'Done'
