<#
.SYNOPSIS
  Removes the Kafka voice: stops and unregisters the server, removes the voice (putting back the
  voicepack's Piper Kafka if install.ps1 replaced it), the COM class and the installed files.
  The checkpoint, wherever it is, is not touched. Run as administrator.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File "C:\Program Files\Koaxia TTS\uninstall.ps1"
#>
[CmdletBinding()]
param([switch]$KeepFiles)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Admin
Protect-InstallerEnvironment

$settings = Get-ItemProperty $SettingsKey -ErrorAction SilentlyContinue
$installDir = if ($settings -and $settings.PSObject.Properties['InstallDir']) { $settings.InstallDir } else { $null }
$tokenKey = if ($settings -and $settings.PSObject.Properties['TokenKey']) { $settings.TokenKey } else { 'SpokenPlayers_kafka' }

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

if (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir) -and
    -not ((Test-KitFolder $installDir) -and (Test-NoReparsePoint $installDir))) {
    Write-Warning "leaving $($installDir): it does not look like the kit's any more, or a link leads to it. Delete it by hand if you no longer need it."
} elseif (-not $KeepFiles -and $installDir -and (Test-Path -LiteralPath $installDir)) {
    Write-Step "Removing $installDir"
    $dll = Join-Path $installDir 'kafka_sapi.dll'
    try {
        if (Test-Path -LiteralPath $dll) { Remove-Item -LiteralPath $dll -Force }
    } catch {
        Write-Warning "kafka_sapi.dll is in use (WoW still running?): close it and delete $installDir by hand"
    }
    # This script may be running from inside the folder: remove the rest after it exits (ping waits about 3 seconds).
    $here = [IO.Path]::GetFullPath($PSScriptRoot).TrimEnd('\')
    if ($here -eq $installDir.TrimEnd('\')) {
        $system = [Environment]::SystemDirectory
        $env:KTTS_REMOVE = $installDir   # put in after cmd has read the command (common.ps1 Remove-KitTree)
        [void](Start-Program "$system\cmd.exe" "/v:on /d /c `"`"$system\ping.exe`" -n 4 127.0.0.1 >nul & rmdir /s /q `"!KTTS_REMOVE!`"`"" -Hidden)
    } else {
        # Never through a link in it (a voice engine added by hand may keep its model elsewhere with one)
        try { Remove-KitTree $installDir } catch { Write-Warning "could not remove all of $($installDir): $($_.Exception.Message)" }
    }
}
# Earlier kits' install folder (Program Files\KafkaTTS) when an update could not move it and it is still the kit's:
# removed without following a link in it
$legacyDir = Get-LegacyDefaultInstallDir
if (-not $KeepFiles -and (Test-Path -LiteralPath $legacyDir -PathType Container) -and
    -not ($installDir -and ([IO.Path]::GetFullPath($installDir).TrimEnd('\') -ieq $legacyDir)) -and
    (Test-KitFolder $legacyDir) -and (Test-NoReparsePoint $legacyDir)) {
    Write-Step "Removing $legacyDir (where earlier kits installed)"
    try { Remove-KitTree $legacyDir } catch { Write-Warning "could not remove $($legacyDir): $($_.Exception.Message)" }
}
Remove-InstallerTemp
Write-Step 'Done'
