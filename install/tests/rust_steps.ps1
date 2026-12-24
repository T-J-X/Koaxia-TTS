<#
.SYNOPSIS
  The installer's functions out of the exe, by the names they have in common.ps1: each runs the test build's --install-step
  of the Rust function that ports it. Dot-sourced after common.ps1 by the checks that run for both installers
  (reinstall_checks.ps1 and keep_files_checks.ps1, with -Engine rust -StepExe <the exe built with the test-hooks feature>).
  What the exe says comes out as the PowerShell function says it: a warning as a warning, any other line with Write-Host.
#>
if (-not $StepExe) { throw '-Engine rust needs -StepExe (the test build, with the test-hooks feature)' }
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
Write-Host "engine: rust ($StepExe --install-step)"
$script:RustLeft = ''   # what the end of an install would say of the earlier folders that stay, by the last step that had it
function Invoke-RustExe([string[]]$ExeArgs) {
    # The exe with these arguments, and what is the kit's in this test: its exit code, the lines it said (without their
    # colours), and what it said on its error output
    $env:KAFKA_APP_TEST_VENV_PINS = (@($VenvPins.Keys | ForEach-Object { "$_=$($VenvPins[$_])" }) -join ';')
    $env:KAFKA_APP_TEST_KIT_CONTENT = (@(foreach ($rel in $KitContent.Keys) { foreach ($one in $KitContent[$rel]) { "$rel=$one" } }) -join ';')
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
    return @{ Code = $p.ExitCode; Lines = @(($out -replace "$([char]27)\[[0-9;]*m", '') -split "`r?`n" | Where-Object { $_ }); Error = $err.Trim() }
}
# One step of the Rust installer: its result line, or a throw with its error (as the PowerShell function throws)
function Invoke-RustStep([string]$Step, [string[]]$StepArgs = @()) {
    $r = Invoke-RustExe (@('--install-step', $Step) + $StepArgs)
    $result = ''
    foreach ($line in $r.Lines) {
        if ($line -match '^result=(.*)$') { $result = $Matches[1] }
        elseif ($line -match '^earlier-note=(.*)$') { $script:RustLeft = $Matches[1] }
        elseif ($line -match '^  WARNING: (.*)$') { Write-Warning $Matches[1] }
        elseif ($line -notmatch '^error=') { Write-Host $line }
    }
    if ($r.Code -ne 0) { throw "rust step $Step failed: $($r.Error)" }
    return $result
}
function Test-RustStep([string]$Step, [string[]]$StepArgs = @()) { return ((Invoke-RustStep $Step $StepArgs) -eq 'True') }
function Get-RustList([string]$Step, [string[]]$StepArgs = @()) { return @((Invoke-RustStep $Step $StepArgs) -split '\|' | Where-Object { $_ }) }

function Remove-EarlierKits([string]$InstallDir, [string]$User, [string[]]$MoveFrom = @()) {
    return (Test-RustStep 'remove-earlier-kits' (@('--install-dir', $InstallDir, '--user', $User) + @($MoveFrom | Where-Object { $_ } | ForEach-Object { '--from'; $_ })))
}
function Remove-KitVoiceRegistration { [void](Invoke-RustStep 'remove-voice-registration') }
function Install-AppExe([string]$Kit, [string]$InstallDir) { $r = Invoke-RustStep 'install-app-exe' @('--kit', $Kit, '--install-dir', $InstallDir); if ($r) { return $r } else { return $null } }
function Register-ServerTask([string]$Task, [string]$Pythonw, [string[]]$ServerArgs, [string]$WorkingDirectory, [string]$User) {
    $a = @('--user', $User, '--pythonw', $Pythonw, '--dir', $WorkingDirectory)
    foreach ($x in $ServerArgs) { $a += @('--arg', $x) }
    [void](Invoke-RustStep 'register-server-task' $a)
}
function New-AppShortcut([string]$InstallDir, [string]$AppExe) { return (Invoke-RustStep 'new-app-shortcut' @('--install-dir', $InstallDir, '--exe', $AppExe)) }
function Register-StudioTrayTask([string]$Task = 'KafkaTTS Tray', [string]$Exe, [string]$User) { [void](Invoke-RustStep 'register-tray-task' @('--user', $User, '--exe', $Exe)) }
function Stop-VoiceStudio { return (Test-RustStep 'stop-app') }
function Test-KeptVenv([string]$Venv) { return (Test-RustStep 'kept-venv' @('--venv', $Venv)) }
function Test-WholeVenv([string]$Venv) { return (Test-RustStep 'whole-venv' @('--venv', $Venv)) }
function Get-RoomFor([string]$InstallDir, [bool]$SmallKit) {
    $needs, $free = (Invoke-RustStep 'room-for' (@('--install-dir', $InstallDir) + @(if ($SmallKit) { '--fast-update' }))) -split '\|'
    return @{ Drive = [IO.Path]::GetPathRoot($InstallDir); Needs = [int]$needs; Free = [int]$free }
}
function Remove-KitCode([string]$InstallDir) { [void](Invoke-RustStep 'remove-kit-code' @('--install-dir', $InstallDir)) }
function Test-LinkPath([string]$Path) { return (Test-RustStep 'is-link' @('--path', $Path)) }
function Test-NoReparsePoint([string]$Path) { return (Test-RustStep 'no-link-on-way' @('--path', $Path)) }
function Test-SafeUserPath([string]$Path) { return [bool]($Path -and (Test-NoReparsePoint $Path)) }
function Get-ReparseTag([string]$Path) { return [uint32](Invoke-RustStep 'reparse-tag' @('--path', $Path)) }
function Write-UserFile([string]$Path, [string]$Text) { return (Test-RustStep 'write-user-file' @('--path', $Path, '--text', $Text)) }
function Clear-LoadTries([string]$User) { [void](Invoke-RustStep 'clear-user-files' @('--data-dir', (Get-LogDir))) }
function Clear-AppQuitFlag([string]$User) { [void](Invoke-RustStep 'clear-user-files' @('--data-dir', (Join-Path $env:LOCALAPPDATA 'KafkaTTS'))) }
function Get-CleanPlayerName([string]$Raw) { return (Invoke-RustStep 'clean-player-name' @('--name', $Raw)) }
function Protect-InstallFolder([string]$Folder) { return (Invoke-RustStep 'protect-folder' @('--install-dir', $Folder)) }
function Get-InstallFolderProblem([string]$Folder) { return (Invoke-RustStep 'folder-problem' @('--install-dir', $Folder)) }
function Test-AdminOnlyAcl([string]$Path) { return (Test-RustStep 'admin-only' @('--path', $Path)) }
function Get-AddedEngines([string]$InstallDir) { return @((Invoke-RustStep 'added-engines' @('--install-dir', $InstallDir)) -split ';' | Where-Object { $_ }) }
function Get-AddedEnginesNote([string]$InstallDir) { return (Invoke-RustStep 'engines-note' @('--install-dir', $InstallDir)) }
function Get-ShortcutAppId([string]$Shortcut) { $r = Invoke-RustStep 'shortcut' @('--lnk', $Shortcut); return ($r -split '\|')[2] }
# What keep_files_checks.ps1 asks too
function Test-KitFolder([string]$Folder) { return (Test-RustStep 'kit-folder' @('--path', $Folder)) }
function Test-TheirPython([string]$Folder) { return (Test-RustStep 'their-python' @('--path', $Folder)) }
function Get-PlayersThings([string]$Folder) { return (Get-RustList 'players-things' @('--path', $Folder)) }
function Remove-KitParts([string]$Folder) { [void](Invoke-RustStep 'remove-kit-parts' @('--path', $Folder)) }
function Get-KitParts([string]$Folder, [switch]$KitsPython) { return (Get-RustList 'kit-parts' (@('--path', $Folder) + @(if ($KitsPython) { '--kits-python' }))) }
function Save-MoveOrder([string[]]$MoveFrom) { [void](Invoke-RustStep 'save-move-order' @($MoveFrom | ForEach-Object { '--from'; $_ })) }
function Remove-HalfCopies([string]$InstallDir) { Remove-KitCode $InstallDir }   # (one of its steps)
function Move-Aside([string]$Path, [string]$Folder, [string]$Why) { [void](Invoke-RustStep 'move-aside' @('--path', $Path, '--install-dir', $Folder, '--why', $Why)) }
function Copy-VoiceFile([string]$From, [string]$InstallDir, [string]$Rel) { [void](Invoke-RustStep 'copy-voice-file' @('--from', $From, '--install-dir', $InstallDir, '--rel', $Rel)) }
function Resolve-KitInstallDir([string]$Requested) { return (Invoke-RustStep 'resolve-dir') }
function Get-EarlierKitFolders([string]$InstallDir) { return (Get-RustList 'earlier-folders' @('--install-dir', $InstallDir)) }
function Save-InstallElsewhere { [void](Invoke-RustStep 'save-install-elsewhere') }
function Move-EarlierKitFolder([string]$From, [string]$To) {
    try { return (Test-RustStep 'move-earlier-folder' @('--from', $From, '--to', $To)) }
    catch { if (Test-Path Env:KAFKA_APP_TEST_STOP_MOVE) { return $false } else { throw } }   # (that one ends in the middle, as when its window is closed)
}
function Get-EarlierLeftNote { return $script:RustLeft }
function Get-MovedAsideNote([string]$InstallDir) { return (Invoke-RustStep 'aside-note' @('--install-dir', $InstallDir)) }
function Remove-KitShortcuts([string]$User, [switch]$Update) { return [int](Invoke-RustStep 'remove-shortcuts' (@('--user', $User) + @(if ($Update) { '--update' }))) }
function Update-DesktopShortcuts([string]$User, [string]$InstallDir) { [void](Invoke-RustStep 'update-desktop' @('--user', $User, '--install-dir', $InstallDir)) }
function Get-StartWithWindows { return (Invoke-RustStep 'start-with-windows') }
function Save-StartWithWindows([bool]$On) { [void](Invoke-RustStep 'save-start-with-windows' @('--on', "$On")) }
