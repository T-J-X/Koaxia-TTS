<#
.SYNOPSIS
  The installer's functions out of the exe, by the names they have in common.ps1: each runs the test build's --install-step
  of the Rust function that ports it. Dot-sourced after common.ps1 by the checks that run for both installers
  (reinstall_checks.ps1 and keep_files_checks.ps1, with -Engine rust -StepExe <the exe built with the test-hooks feature>).
#>
if (-not $StepExe) { throw '-Engine rust needs -StepExe (the test build, with the test-hooks feature)' }
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
Write-Host "engine: rust ($StepExe --install-step)"
$script:RustNotes = @{}   # what the end of an install would say of what stayed behind and what was set aside, by the last step that had it
function Invoke-RustExe([string[]]$ExeArgs) {
    # The exe with these arguments: its exit code, the lines it said, and what it said on its error output
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $StepExe
    $quoted = $ExeArgs | ForEach-Object { if ($_ -match '[\s"]' -or $_ -eq '') { '"' + ($_ -replace '(\\*)"', '$1$1\"' -replace '(\\+)$', '$1$1') + '"' } else { $_ } }
    $psi.Arguments = $quoted -join ' '
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [Diagnostics.Process]::Start($psi)
    $out = $p.StandardOutput.ReadToEnd()
    $err = $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    return @{ Code = $p.ExitCode; Lines = @($out -split "`r?`n" | Where-Object { $_ }); Error = $err.Trim() }
}
# One step of the Rust installer: its result line, or a throw with its error (as the PowerShell function throws)
function Invoke-RustStep([string]$Step, [string[]]$StepArgs = @()) {
    $env:KAFKA_APP_TEST_VENV_PINS = (@($VenvPins.Keys | ForEach-Object { "$_=$($VenvPins[$_])" }) -join ';')
    $r = Invoke-RustExe (@('--install-step', $Step) + $StepArgs)
    $lines = $r.Lines
    foreach ($line in $lines) {
        if ($line -match '^(earlier|aside)-note=(.*)$') { $script:RustNotes[$Matches[1]] = $Matches[2] }
        elseif ($line -notmatch '^(result|error)=') { Write-Host "    [rust] $line" }
    }
    if ($r.Code -ne 0) { throw "rust step $Step failed: $($r.Error)" }
    $result = @($lines | Where-Object { $_ -match '^result=' } | Select-Object -Last 1)
    if ($result.Count -eq 0) { return '' }
    return ($result[0] -replace '^result=', '')
}
function Remove-EarlierKits([string]$InstallDir, [string]$User) { return ((Invoke-RustStep 'remove-earlier-kits' @('--install-dir', $InstallDir, '--user', $User)) -eq 'True') }
function Remove-KitVoiceRegistration { [void](Invoke-RustStep 'remove-voice-registration') }
function Install-AppExe([string]$Kit, [string]$InstallDir) { $r = Invoke-RustStep 'install-app-exe' @('--kit', $Kit, '--install-dir', $InstallDir); if ($r) { return $r } else { return $null } }
function Register-ServerTask([string]$Task, [string]$Pythonw, [string[]]$ServerArgs, [string]$WorkingDirectory, [string]$User) {
    $a = @('--user', $User, '--pythonw', $Pythonw, '--dir', $WorkingDirectory)
    foreach ($x in $ServerArgs) { $a += @('--arg', $x) }
    [void](Invoke-RustStep 'register-server-task' $a)
}
function New-AppShortcut([string]$InstallDir, [string]$AppExe) { return (Invoke-RustStep 'new-app-shortcut' @('--install-dir', $InstallDir, '--exe', $AppExe)) }
function Register-StudioTrayTask([string]$Task = 'KafkaTTS Tray', [string]$Exe, [string]$User) { [void](Invoke-RustStep 'register-tray-task' @('--user', $User, '--exe', $Exe)) }
function Stop-VoiceStudio { return ((Invoke-RustStep 'stop-app') -eq 'True') }
function Test-KeptVenv([string]$Venv) { return ((Invoke-RustStep 'kept-venv' @('--venv', $Venv)) -eq 'True') }
function Remove-KitCode([string]$InstallDir) { [void](Invoke-RustStep 'remove-kit-code' @('--install-dir', $InstallDir)) }
function Test-LinkPath([string]$Path) { return ((Invoke-RustStep 'is-link' @('--path', $Path)) -eq 'True') }
function Test-NoReparsePoint([string]$Path) { return ((Invoke-RustStep 'no-link-on-way' @('--path', $Path)) -eq 'True') }
function Test-SafeUserPath([string]$Path) { return [bool]($Path -and (Test-NoReparsePoint $Path)) }
function Get-ReparseTag([string]$Path) { return [uint32](Invoke-RustStep 'reparse-tag' @('--path', $Path)) }
function Write-UserFile([string]$Path, [string]$Text) { return ((Invoke-RustStep 'write-user-file' @('--path', $Path, '--text', $Text)) -eq 'True') }
function Clear-LoadTries([string]$User) { [void](Invoke-RustStep 'clear-user-files' @('--data-dir', (Get-LogDir))) }
function Clear-AppQuitFlag([string]$User) { [void](Invoke-RustStep 'clear-user-files' @('--data-dir', (Join-Path $env:LOCALAPPDATA 'KafkaTTS'))) }
function Get-CleanPlayerName([string]$Raw) { return (Invoke-RustStep 'clean-player-name' @('--name', $Raw)) }
function Protect-InstallFolder([string]$Folder) { return (Invoke-RustStep 'protect-folder' @('--install-dir', $Folder)) }
function Get-InstallFolderProblem([string]$Folder) { return (Invoke-RustStep 'folder-problem' @('--install-dir', $Folder)) }
function Test-AdminOnlyAcl([string]$Path) { return ((Invoke-RustStep 'admin-only' @('--path', $Path)) -eq 'True') }
function Get-AddedEngines([string]$InstallDir) { return @((Invoke-RustStep 'added-engines' @('--install-dir', $InstallDir)) -split ';' | Where-Object { $_ }) }
function Get-AddedEnginesNote([string]$InstallDir) { return (Invoke-RustStep 'engines-note' @('--install-dir', $InstallDir)) }
function Get-ShortcutAppId([string]$Shortcut) { $r = Invoke-RustStep 'shortcut' @('--lnk', $Shortcut); return ($r -split '\|')[2] }
# What keep_files_checks.ps1 asks
function Get-RustList([string]$Step, [string[]]$StepArgs) { return @((Invoke-RustStep $Step $StepArgs) -split '\|' | Where-Object { $_ }) }
function Test-KitFolder([string]$Folder) { return ((Invoke-RustStep 'kit-folder' @('--path', $Folder)) -eq 'True') }
function Test-KitsAlone([string]$Folder) { return ((Invoke-RustStep 'kits-alone' @('--path', $Folder)) -eq 'True') }
function Get-PlayersThings([string]$Folder) { return (Get-RustList 'players-things' @('--path', $Folder)) }
function Remove-KitParts([string]$Folder) { [void](Invoke-RustStep 'remove-kit-parts' @('--path', $Folder)) }
function Resolve-KitInstallDir([string]$Chosen) { return (Invoke-RustStep 'resolve-dir') }
function Get-EarlierKitFolders([string]$InstallDir) { return (Get-RustList 'earlier-folders' @('--install-dir', $InstallDir)) }
function Move-EarlierKitFolder([string]$From, [string]$To) {
    try { return ((Invoke-RustStep 'move-earlier-folder' @('--from', $From, '--to', $To)) -eq 'True') }
    catch { if ($env:KAFKA_APP_TEST_STOP_MOVE) { return $false } else { throw } }   # (that one ends in the middle, as when its window is closed)
}
function Get-EarlierLeftNote { return "$($script:RustNotes['earlier'])" }
function Get-MovedAsideNote { return "$($script:RustNotes['aside'])" }
function Remove-KitShortcuts([string]$User, [switch]$Update) { return [int](Invoke-RustStep 'remove-shortcuts' (@('--user', $User) + @(if ($Update) { '--update' }))) }
function Update-DesktopShortcuts([string]$User, [string]$InstallDir) { [void](Invoke-RustStep 'update-desktop' @('--user', $User, '--install-dir', $InstallDir)) }
function Get-StartWithWindows { return (Invoke-RustStep 'start-with-windows') }
