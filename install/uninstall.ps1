<#
.SYNOPSIS
  Removes the Kafka voice: stops and unregisters the server, removes the voice (putting back the
  voicepack's Piper Kafka if install.ps1 replaced it), the COM class and the installed files.
  The checkpoint, wherever it is, is not touched. Run as administrator.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File "C:\Program Files\KafkaTTS\uninstall.ps1"
#>
[CmdletBinding()]
param([switch]$KeepFiles)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
. (Join-Path $PSScriptRoot 'common.ps1')
Assert-Admin

$settings = Get-ItemProperty $SettingsKey -ErrorAction SilentlyContinue
$installDir = if ($settings -and $settings.PSObject.Properties['InstallDir']) { $settings.InstallDir } else { $null }
$tokenKey = if ($settings -and $settings.PSObject.Properties['TokenKey']) { $settings.TokenKey } else { 'SpokenPlayers_kafka' }

Write-Step 'Stopping True Kafka TTS and the server'
Suspend-ServerTask | Out-Null
try { [void](Stop-VoiceStudio) } catch { }   # True Kafka TTS.exe, asked first (its exit event), so its tray icon goes too
[void](Remove-KitTasks -Note '')               # its logon task and the server's task, by name
Stop-KafkaTray
Stop-KafkaServer
Clear-AppQuitFlag
# The Start menu entry, the guide and the desktop icons, by name; the player's own folders too (install.ps1 kept
# who plays as User)
$player = if ($settings -and $settings.PSObject.Properties['User']) { "$($settings.User)" } else { '' }
[void](Remove-KitShortcuts $player)
Remove-Item (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName) -Recurse -Force -ErrorAction SilentlyContinue

Write-Step 'Removing the voice'
$token = "$VoicesTokens\$tokenKey"
$backup = "$BackupRoot\Tokens\$tokenKey"
$ours = (Get-RegValue -Path $token -Name 'CLSID') -eq $Clsid
if (Test-Path $backup) {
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

# The app goes even with -KeepFiles (that keeps the voice's files, not the program).
if ($installDir) {
    $app = Join-Path $installDir $AppExeName
    try {
        if (Test-Path -LiteralPath $app) { Remove-Item -LiteralPath $app -Force; Write-Host "  removed $AppExeName" }
    } catch { Write-Warning "$AppExeName is in use: quit True Kafka TTS from its tray icon and delete $app by hand" }
}

if (-not $KeepFiles -and $installDir -and (Test-Path $installDir)) {
    Write-Step "Removing $installDir"
    $dll = Join-Path $installDir 'kafka_sapi.dll'
    try {
        if (Test-Path $dll) { Remove-Item $dll -Force }
    } catch {
        Write-Warning "kafka_sapi.dll is in use (WoW still running?): close it and delete $installDir by hand"
    }
    # This script may be running from inside the folder: remove the rest after it exits.
    $here = (Resolve-Path $PSScriptRoot).Path.TrimEnd('\')
    if ($here -eq $installDir.TrimEnd('\')) {
        Start-Process -WindowStyle Hidden cmd.exe -ArgumentList "/d /c timeout /t 3 >nul & rmdir /s /q `"$installDir`""
    } else {
        Remove-Item $installDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
Write-Step 'Done'
