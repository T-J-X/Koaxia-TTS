# Exercise the real PowerShell window's end and close handlers without loading WPF or installing anything.
# Run on its own with pwsh, and in setup_window_checks.ps1 with Windows PowerShell 5.1.
$ErrorActionPreference = 'Stop'
$path = Join-Path (Split-Path $PSScriptRoot) 'installer-ui.ps1'
$errors = $null
$ui = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$errors)
if ($errors) { throw "$errors" }
foreach ($name in 'Get-AppFolders', 'Show-InstallDone', 'Show-InstallFailed', 'Close-ForApp', 'Test-AppWasOpen',
                  'Add-ConsoleLine', 'Update-CrLine', 'Process-InstallChunk', 'Read-InstallLog', 'Complete-Install') {
    $fn = $ui.Find({ param($a) $a -is [System.Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq $name }, $false)
    if (-not $fn) { throw "$name missing" }
    . ([scriptblock]::Create($fn.Extent.Text))
}
function Handler([string]$Object, [string]$Event) {
    $call = $ui.Find({
        param($a)
        $a -is [System.Management.Automation.Language.InvokeMemberExpressionAst] -and
            $a.Member.Value -eq $Event -and $a.Expression.Extent.Text -eq $Object
    }, $false)
    return $call.Arguments[0].ScriptBlock.GetScriptBlock()
}
$closing = Handler '$window' 'Add_Closing'
$tick = Handler '$leaveTimer' 'Add_Tick'
$poll = Handler '$pollTimer' 'Add_Tick'
$open = Handler "(Find-El 'DoneHelperBtn')" 'Add_Click'
function Expect([bool]$Ok, [string]$Name) {
    if (-not $Ok) { throw "FAIL  $Name" }
    Write-Host "ok    $Name"
}

# The timer, window, controls and desktop are stand-ins. Only a temporary file is read and written.
function Timer {
    $t = [pscustomobject]@{ IsEnabled = $false }
    $t | Add-Member ScriptMethod Start { $this.IsEnabled = $true }
    $t | Add-Member ScriptMethod Stop { $this.IsEnabled = $false }
    return $t
}
$window = [pscustomobject]@{ Closes = 0 }
$window | Add-Member ScriptMethod Close { $this.Closes++ }
$pollTimer = Timer
$leaveTimer = Timer
$control = [pscustomobject]@{ Text = ''; Foreground = ''; Visibility = '' }
function Find-El { return $control }
function Set-StepRail { }
function Set-ProgressBar { }
function Brush { }
function Set-LogOpen { }
function Read-CompanionLogs { }
function Flush-ConsoleBox { }
function Test-GameInFront { return $script:game }
function Test-AppInFront { return $script:front }
function Get-EarlierInstalls { return @($Kit, "$Kit\child", 'D:\Earlier') }
function Open-AppInFront([string[]]$InstallDir) {
    $script:opened++
    $script:dirs = $InstallDir
    return $script:available
}
$Kit = 'D:\Kit'
$finalDir = "D:\$([char]0x96ea) & co [1]'"
$maxLogLines = 2200
$ansiRx = [regex]'(\x1B\[[0-9;?]*[A-Za-z])'
$logFile = [IO.Path]::GetTempFileName()
$again = '  Open again: Koaxia TTS was open'
function Try-Install([string]$OutputText, [int]$Code = 0) {
    $script:proc = [pscustomobject]@{ HasExited = $true; ExitCode = $Code }
    $script:eventArgs = [pscustomobject]@{ Cancel = $false }
    $script:logOffset = [int64]0
    $script:logLines = New-Object System.Collections.Generic.List[string]
    $script:curInstallLine = ''
    $script:logPendingCr = $script:crLineActive = $script:installSucceeded = $false
    $script:game = $script:front = $script:askingStop = $script:leaving = $false
    $script:available = $true
    $script:opened = $window.Closes = 0
    $leaveTimer.Stop()
    $pollTimer.Start()
    [IO.File]::WriteAllText($logFile, $OutputText)
}
try {
    # Close arrived before the final poll. The last line has no newline and a character spans two reads.
    $appWasOpen = $false
    $line = ('a' * 126) + [char]10
    $tail = [string][char]0x96ea
    Try-Install (($line * 1032) + ('b' * 7) + $tail + [char]10 + $again)
    & $closing $window $eventArgs
    Complete-Install
    Expect ($installSucceeded -and $appWasOpen -and $opened -eq 1 -and $leaving) 'Close collects a successful exit and opens once'
    Expect ($logLines.Contains(('b' * 7) + $tail) -and $logLines.Contains($again)) 'the last two reads preserve a split character and the reopen line'
    Expect ($dirs.Count -eq 2 -and $dirs[0] -ceq $finalDir -and $dirs[1] -eq 'D:\Earlier') 'the chosen folder and the earlier one, never the kit'

    $appWasOpen = $false
    Try-Install ('Backup voice: read me' + [char]10 + $again)
    & $poll
    Expect ($installSucceeded -and $appWasOpen -and -not $opened) 'notes stay to be read alone'
    & $closing $window $eventArgs
    & $open
    & $tick
    Expect ($eventArgs.Cancel -and $opened -eq 1 -and $leaveTimer.IsEnabled -and -not $window.Closes) 'close waits for the app, even with a second press'
    $front = $true
    & $tick
    Expect ($window.Closes -eq 1 -and -not $leaveTimer.IsEnabled) 'the window goes when the app is in front'

    $appWasOpen = $false
    Try-Install $again 1
    $askingStop = $true
    & $poll
    Expect ($pollTimer.IsEnabled -and -not $appWasOpen) 'the last poll waits for the stop question'
    $askingStop = $false
    & $poll
    Expect (-not $installSucceeded -and $appWasOpen -and -not $opened) 'a stop stays alone and remembers the app'
    Try-Install 'Done'
    & $poll
    Expect ($opened -eq 1 -and $installSucceeded) 'a successful retry still reopens the app'

    Try-Install $again
    $game = $true
    & $poll
    & $closing $window $eventArgs
    Expect (-not $opened -and -not $eventArgs.Cancel) 'nothing opens over a game on its own'

    $appWasOpen = $false
    Try-Install 'Done'
    & $poll
    & $closing $window $eventArgs
    Expect ($installSucceeded -and -not $opened -and -not $eventArgs.Cancel) 'a first install can finish without opening the app'
    $available = $false
    & $open
    Expect (-not $leaving -and -not $leaveTimer.IsEnabled) 'a missing app leaves the window alone'
    $available = $true
    & $open
    1..60 | ForEach-Object { & $tick }
    Expect ($window.Closes -eq 1 -and -not $leaveTimer.IsEnabled) 'the Open button can try again and waits only twelve seconds'
} finally {
    Remove-Item -LiteralPath $logFile -Force -ErrorAction SilentlyContinue
}
