# Native launcher tests for Windows PowerShell 5.1 and pwsh. Never ask for elevation, touch settings or install.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
$repo = Split-Path (Split-Path $PSScriptRoot)
$source = Join-Path $repo 'install\native'
$download = Join-Path $repo 'get-kafka.ps1'
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($download, [ref]$null, [ref]$errors)
if ($errors) { throw "$errors" }
foreach ($name in 'Test-NativeKit', 'Fail') {
    $fn = $ast.Find({ param($a) $a -is [Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq $name }, $true)
    if (-not $fn) { throw "Missing function $name" }
    . ([scriptblock]::Create($fn.Extent.Text))
}
$text = [IO.File]::ReadAllText($download)
$begin = $text.IndexOf('$rustExe = Join-Path $kitFolder $RustInstallerExe')
$saved = 'Set-Content -LiteralPath $installedFile -Value $tag'
$end = $text.IndexOf($saved, $begin) + $saved.Length
$step = [scriptblock]::Create('$fastUpdateMode = $fast -and $env:KAFKA_FULL_KIT -ne "1"' + "`n" + $text.Substring($begin, $end - $begin))
function Expect([bool]$Ok, [string]$Case) {
    if (-not $Ok) { throw "FAILED  $Case" }
    Write-Host "ok    $Case"
}
function Say { }
function Get-InstallerEngine { $state.Reads++; return $state.Engine }
function Start-Process {
    param([string]$FilePath, [string[]]$ArgumentList, [string]$Verb, [string]$WindowStyle, [switch]$PassThru, [switch]$Wait)
    if (-not $PassThru) { throw 'Missing process handle' }
    $code = $state.Code
    if ($code -eq 5) { $state.Code = 0 }
    $child = [pscustomobject]@{
        Handle = 1; ExitCode = $code; File = $FilePath; Line = $ArgumentList -join ' '
        Verb = $Verb; Waited = [bool]$Wait
    }
    $child | Add-Member ScriptMethod WaitForExit { $this.Waited = $true }
    $state.Calls.Add($child)
    if ($state.Denied) { throw (New-Object ComponentModel.Win32Exception 1223) }
    return $child
}
function Reset-Case([int]$Code = 0) {
    $state.Code = $Code
    $state.Calls.Clear()
    $state.Denied = $false
    $state.Reads = 0
    $state.Engine = 'ps'
    Remove-Item -LiteralPath $installedFile -Force -ErrorAction SilentlyContinue
}

$state = @{ Calls = (New-Object 'Collections.Generic.List[object]') }
$work = Join-Path ([IO.Path]::GetTempPath()) ("Koaxia $([char]0x96ea) & O'Brien [2] %! " + [guid]::NewGuid().ToString('N'))
$kitFolder = Join-Path $work 'KafkaTTS_v0.100.0'
$RustInstallerExe = 'app\Koaxia TTS.exe'
$RustInstallerWindow = 'install\setup-window.txt'
$RustInstallerCancelled = 3
$RustInstallerNeedsFullKit = 5
$exe = Join-Path $kitFolder $RustInstallerExe
$launch = Join-Path $kitFolder 'install\install.ps1'
$mark = Join-Path $kitFolder 'native-files.sha256'
$windowMark = Join-Path $kitFolder $RustInstallerWindow
$server = Join-Path $kitFolder 'server\kafka_server.py'
$uiScript = Join-Path $kitFolder 'install\installer-ui.ps1'
$installedFile = Join-Path $work 'installed.txt'
$instErrFile = Join-Path $work 'installer-error.log'
$instStatusFile = Join-Path $work 'installer-status.txt'
$WindowsPowerShell = 'test Windows PowerShell'
$tag = 'kit-v0.100.0'
$isBeta = $true
$Again = $afterThat = 'try again'
$Unattended = $fast = $false
$oldFull = $env:KAFKA_FULL_KIT
$oldApp = $env:KTTS_APP
$oldKit = $env:KTTS_KIT
$oldLine = $env:KTTS_LINE
$oldSwitches = $env:KTTS_SWITCHES
try {
    $env:KAFKA_FULL_KIT = $null
    foreach ($folder in 'app', 'install', 'server') { [void][IO.Directory]::CreateDirectory((Join-Path $kitFolder $folder)) }
    foreach ($file in $exe, $mark, $windowMark) { [IO.File]::WriteAllText($file, 'test') }
    [IO.File]::Copy((Join-Path $source 'install.ps1'), $launch)
    Reset-Case
    & $step
    $p = $state.Calls[0]
    Expect ($state.Reads -eq 0 -and $p.File -eq $exe -and -not $p.Verb -and $p.Waited -and
        $p.Line -eq "--setup --kit `"$kitFolder`"" -and (Test-Path -LiteralPath $installedFile)) 'native setup, saved PS choice ignored'
    Reset-Case 3
    & $step
    Expect ($state.Calls.Count -eq 1 -and -not (Test-Path -LiteralPath $installedFile)) 'cancel keeps the install note absent'
    Reset-Case 5
    $Unattended = $fast = $true
    & $step
    Expect ($state.Calls.Count -eq 2 -and $state.Calls[0].Verb -eq 'RunAs' -and
        $state.Calls[0].Line -eq "--install --kit `"$kitFolder`" --fast-update --yes" -and
        $state.Calls[1].Line -eq "--install --kit `"$kitFolder`" --yes" -and
        (Test-Path -LiteralPath $installedFile) -and -not $env:KAFKA_FULL_KIT) 'exit 5 retries once with the full kit'
    $Unattended = $fast = $false
    foreach ($bad in $server, $windowMark, $exe, $mark) {
        Reset-Case
        [IO.File]::WriteAllText($installedFile, 'kit-v0.13.6')
        if ($bad -eq $server) { [IO.File]::WriteAllText($bad, 'test') } else { [IO.File]::Delete($bad) }
        $stopped = $false
        try { & $step } catch { $stopped = "$_" -match 'incomplete or mixed' }
        Expect ($stopped -and $state.Calls.Count -eq 0 -and [IO.File]::ReadAllText($installedFile) -eq 'kit-v0.13.6') "invalid kit stops before elevation ($([IO.Path]::GetFileName($bad)))"
        if ($bad -eq $server) { [IO.File]::Delete($bad) } else { [IO.File]::WriteAllText($bad, 'test') }
    }
    $isBeta = $false
    Reset-Case
    & $step
    Expect ($state.Reads -eq 0 -and $state.Calls[0].File -eq $exe) 'native files choose the installer independently of the release label'
    [IO.File]::Delete($mark)
    [IO.File]::WriteAllText($server, 'test')
    [IO.File]::WriteAllText($uiScript, 'test')
    Reset-Case
    & $step
    Expect ($state.Reads -eq 1 -and $state.Calls[0].File -eq $WindowsPowerShell -and
        $state.Calls[0].Line -match 'installer-ui.ps1') 'Alpha keeps the PowerShell default'
    Reset-Case
    $state.Engine = 'rust'
    & $step
    Expect ($state.Reads -eq 1 -and $state.Calls[0].File -eq $exe -and
        $state.Calls[0].Line -like '--setup *') 'Alpha keeps an explicit Rust preference'
    [IO.File]::Delete($server)
    [IO.File]::Delete($uiScript)
    [IO.File]::WriteAllText($mark, 'test')

    Reset-Case
    & $launch
    Expect ($LASTEXITCODE -eq 0 -and $state.Calls[0].Line -eq "--setup --kit `"$kitFolder`"" -and
        -not $state.Calls[0].Verb -and $state.Calls[0].Waited) 'the compatibility script starts setup as the player'
    Reset-Case 5
    & $launch --no-questions --fast-update --check
    Expect ($LASTEXITCODE -eq 5 -and $state.Calls[0].Verb -eq 'RunAs' -and
        $state.Calls[0].Line -eq "--install --kit `"$kitFolder`" --no-questions --fast-update --check") 'native check returns the installer code'
    Reset-Case 3
    & $launch -SkipPython -Yes
    Expect ($LASTEXITCODE -eq 3 -and $state.Calls[0].Line -eq "--install --kit `"$kitFolder`" --fast-update --yes") 'legacy update switches and cancelled exit'
    Reset-Case
    $where = "D:\$([char]0x96ea) & O'Brien [2]\"
    & $launch -InstallDir $where -PlayerName 'Ada & Kay' -NoTask
    Expect ($LASTEXITCODE -eq 0 -and $state.Calls[0].Line -eq
        "--install --kit `"$kitFolder`" --install-dir `"$where\`" --player-name `"Ada & Kay`" --no-task") 'Unicode, punctuation, spaces and a final backslash'
    foreach ($bad in @('--kit', 'other'), @('--window', 'other'), @('-Python', 'other'), @('-InstallDir', 'a" --yes'), @('-Port')) {
        Reset-Case
        & $launch @bad
        Expect ($LASTEXITCODE -eq 1 -and $state.Calls.Count -eq 0) "refused input $($bad[0])"
    }
    Reset-Case
    $state.Denied = $true
    & $launch -Check
    Expect ($LASTEXITCODE -eq 3 -and $state.Calls.Count -eq 1) 'Windows permission declined'

    # Evaluate the launchers' fixed PowerShell commands with the same stand-in. No path enters the command text.
    $env:KTTS_KIT = $kitFolder
    $env:KTTS_SWITCHES = ' --fast-update --check'
    $env:KTTS_LINE = '--uninstall --keep-files --yes'
    foreach ($launcher in 'Install.cmd', 'Uninstall.cmd') {
        Reset-Case 5
        $installing = $launcher -eq 'Install.cmd'
        $env:KTTS_APP = if ($installing) { $exe } else { Join-Path $work 'Koaxia TTS.exe' }
        $want = if ($installing) { "--install --kit `"$kitFolder`"$env:KTTS_SWITCHES" } else { $env:KTTS_LINE }
        $cmd = [IO.File]::ReadAllText((Join-Path $source $launcher))
        $commands = [regex]::Matches($cmd, '-Command "([^"\r\n]+)"')
        if ($commands.Count -ne $(if ($installing) { 1 } else { 2 })) { throw "Unexpected fixed commands in $launcher" }
        $command = $commands[$commands.Count - 1].Groups[1].Value
        if (-not $installing) {
            # Use the wrapper's fixed encoder, then the same substitutions CMD performs before leaving the batch.
            $encoded = & ([scriptblock]::Create($commands[0].Groups[1].Value))
            $command = $command.Replace('%KTTS_APP64%', [string]$encoded).Replace('%KTTS_LINE%', $env:KTTS_LINE)
        }
        $check = Join-Path $work 'check.ps1'
        [IO.File]::WriteAllText($check, $command)
        & $check
        $p = $state.Calls[0]
        Expect ($LASTEXITCODE -eq 5 -and $p.File -eq $env:KTTS_APP -and $p.Line -eq $want -and
            $p.Verb -eq 'RunAs' -and $p.Waited) "$launcher elevates the intended exe and returns its exit code"
        Reset-Case
        $state.Denied = $true
        & $check
        Expect ($LASTEXITCODE -eq 3 -and $state.Calls.Count -eq 1) "$launcher returns a cancelled exit when Windows permission is declined"
    }

    # Windows PowerShell can also exercise the two copies of Install.cmd against a tiny console program.
    if ($PSVersionTable.PSVersion.Major -eq 5 -and [Environment]::OSVersion.Platform -eq 'Win32NT') {
        [IO.File]::Delete($exe)
        $stub = Join-Path $PSScriptRoot 'native_bootstrap_stub.rs'
        # Keep linker scratch outside the punctuation test. The launcher still runs from that path.
        $build = Join-Path ([IO.Path]::GetTempPath()) ("setup-" + [guid]::NewGuid().ToString('N'))
        [void][IO.Directory]::CreateDirectory($build)
        try {
            $compiled = Join-Path $build 'setup.exe'
            & rustc --edition=2021 -D warnings $stub -o $compiled
            if ($LASTEXITCODE -ne 0) { throw 'Could not compile the setup stand-in.' }
            [IO.File]::Copy($compiled, $exe)
        } finally { [IO.Directory]::Delete($build, $true) }
        $seen = Join-Path $kitFolder 'app\seen.txt'
        foreach ($folder in $kitFolder, (Join-Path $kitFolder 'install')) {
            [IO.File]::Copy((Join-Path $source 'Install.cmd'), (Join-Path $folder 'Install.cmd'))
            Push-Location -LiteralPath $folder
            try {
                & (Join-Path $env:SystemRoot 'System32\cmd.exe') /d /c Install.cmd
                $code = $LASTEXITCODE
                $from = if ($folder -eq $kitFolder) { 'kit root' } else { 'install subfolder' }
                $received = @(if ([IO.File]::Exists($seen)) { [IO.File]::ReadAllLines($seen) })
                $line = $received -join '|'
                $expected = "--setup|--kit|$kitFolder"
                if ($code -ne 3 -or $line -ne $expected) {
                    # Show the test fixture, including any stray quotes, without printing the runner's profile path.
                    $temp = [IO.Path]::GetTempPath()
                    Write-Host "Install.cmd from $from, exit $code (expected 3), $($received.Count) arguments"
                    Write-Host "  received [$($line.Replace($temp, '<temp>\'))]"
                    Write-Host "  expected [$($expected.Replace($temp, '<temp>\'))]"
                }
                Expect ($code -eq 3 -and $line -eq $expected) "double-click from $from uses the kit root and returns the setup exit code"
                [IO.File]::Delete($seen)
            } finally { Pop-Location }
        }
    }
} finally {
    $env:KAFKA_FULL_KIT = $oldFull
    $env:KTTS_APP = $oldApp
    $env:KTTS_KIT = $oldKit
    $env:KTTS_LINE = $oldLine
    $env:KTTS_SWITCHES = $oldSwitches
    if ([IO.Directory]::Exists($work)) { [IO.Directory]::Delete($work, $true) }
}
exit 0
