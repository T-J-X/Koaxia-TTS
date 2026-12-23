<#
.SYNOPSIS
  Removes the Kafka voice: stops and unregisters the server, removes the voice (putting back the
  voicepack's Piper Kafka if install.ps1 replaced it), the COM class and the installed files.
  The checkpoint, wherever it is, is not touched. Run as administrator.

.DESCRIPTION
  The install folder goes whole, with the lexicon, voice engines, clips and models in it, when nothing else is in it. From one
  that has other things in it too (another program's folder, say) only the kit's own files go, by name. An earlier install
  folder that an update left because something of the player's was in it keeps that: only the kit's own files go from there.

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
$earlierDirs = @(Get-LegacyDefaultInstallDir) + @(Get-MovedFrom)   # where an update may have left something (read before the settings go)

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
# The Start menu folder, Koaxia TTS, and Kafka voice of earlier kits
foreach ($folderName in @($StartMenuFolderName) + $LegacyStartMenuFolderNames) {
    $programs = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $folderName
    if ((Test-Path -LiteralPath $programs) -and (Test-NoReparsePoint $programs)) { Remove-Item -LiteralPath $programs -Recurse -Force -ErrorAction SilentlyContinue }
}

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
Remove-Item $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue

# The app goes even with -KeepFiles (that keeps the voice's files, not the program): Koaxia TTS.exe, and the names
# earlier kits gave it (True Kafka TTS.exe)
if ($installDir) {
    foreach ($name in @($AppExeName) + $LegacyAppExeNames) {
        $app = Join-Path $installDir $name
        try {
            if (Test-Path -LiteralPath $app) { Remove-Item -LiteralPath $app -Force; Write-Host "  removed $name" }
        } catch { Write-Warning "$name is in use: quit Koaxia TTS from its tray icon and delete $app by hand" }
    }
}

# This script may be running from inside the folder: its last step then waits until it has ended (ping waits about 3 seconds)
$here = [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
$system = [Environment]::SystemDirectory
if (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir) -and
    -not ((Test-KitFolder $installDir) -and (Test-NoReparsePoint $installDir))) {
    Write-Warning "leaving $($installDir): it does not look like the kit's any more, or a link leads to it. Delete it by hand if you no longer need it."
} elseif (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir) -and -not (Test-KitsAlone $installDir)) {
    # Only the kit's own, by name: the rest is another program's, or the player's
    Write-Step "Removing Koaxia TTS from $installDir"
    # (cmd is still reading Uninstall.cmd when that started this script)
    Remove-KitParts $installDir -Keep $(if ($here -ieq $installDir.TrimEnd('\')) { 'Uninstall.cmd' })
    $left = @(Get-Contents $installDir | Where-Object { $_ -ne 'Uninstall.cmd' })
    if ($left.Count) { Write-Warning "$installDir stays, with what is not Koaxia TTS's: $(Join-Names $left 40)" }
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
# Earlier install folders that an update could not move, while they are still the kit's. One with something of the player's in
# it was left for them, and the update said so: only the kit's own files go from it
foreach ($earlierDir in @($earlierDirs | Select-Object -Unique)) {
    if ($KeepFiles -or -not (Test-KitFolder $earlierDir)) { continue }
    if ($installDir -and [IO.Path]::GetFullPath($installDir).TrimEnd('\') -ieq $earlierDir) { continue }
    if (-not (Test-NoReparsePoint $earlierDir)) { Write-Warning "leaving $($earlierDir): it is, or is inside, a link to another folder"; continue }
    Write-Step "Removing Koaxia TTS from $earlierDir (where an earlier one was)"
    $mine = @(Get-PlayersThings $earlierDir)
    if ($mine.Count) {
        Remove-KitParts $earlierDir
        Write-Warning "$earlierDir stays, because it still has things of yours: $(Join-Names $mine 40). Delete it by hand once you no longer need them."
        continue
    }
    try { Remove-KitTree $earlierDir } catch { Write-Warning "could not remove $($earlierDir): $($_.Exception.Message)" }
}
Remove-InstallerData
Remove-InstallerTemp
Write-Step 'Done'
