# Compatibility entry point for earlier kit launchers. The exe owns setup, its checks and the install.
# An empty command line opens the window. Install options start the console installer as administrator.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

function Quote-InstallValue([string]$Value) {
    if ($Value -match '[\x00-\x1f"]') { throw 'An installer value contains a quote or control character.' }
    # Start-Process joins its arguments with spaces. A final backslash must not escape the closing quote.
    return '"' + ($Value -replace '(\\+)$', '$1$1') + '"'
}

try {
    $kit = [IO.Path]::GetDirectoryName($PSScriptRoot)
    $exe = Join-Path $kit 'app\Koaxia TTS.exe'
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or
        -not (Test-Path -LiteralPath (Join-Path $kit 'native-files.sha256') -PathType Leaf) -or
        -not (Test-Path -LiteralPath (Join-Path $kit 'install\setup-window.txt') -PathType Leaf) -or
        (Test-Path -LiteralPath (Join-Path $kit 'server\kafka_server.py'))) {
        throw 'Extract the whole native kit into an empty folder and open Install.cmd there.'
    }

    $start = @{ FilePath = $exe; PassThru = $true }
    $line = @('--setup', '--kit', (Quote-InstallValue $kit))
    if ($args.Count) {
        $start.Verb = 'RunAs'
        $line[0] = '--install'
        # Keep the old -SkipPython -Yes update and both spellings of the supported options. The caller
        # cannot name a different kit, an executable, a watch process or any of the test-only inputs.
        $switches = @{
            SkipPython = '--fast-update'; FastUpdate = '--fast-update'; Check = '--check'
            NoQuestions = '--no-questions'; Yes = '--yes'; NoTask = '--no-task'
            StartWithWindows = '--start-with-windows'
        }
        $values = @{
            InstallDir = '--install-dir'; PlayerName = '--player-name'; VoiceName = '--voice-name'
            Port = '--port'; User = '--user'
        }
        for ($i = 0; $i -lt $args.Count; $i++) {
            $option = [string]$args[$i]
            if ($option -notmatch '^--?[a-z]+(-[a-z]+)*$') { throw 'Expected a named installer option.' }
            $key = $option.Replace('-', '')
            if ($switches.ContainsKey($key)) {
                $line += $switches[$key]
            } elseif ($values.ContainsKey($key)) {
                $i++
                if ($i -ge $args.Count -or "$($args[$i])" -match '^\s*-') { throw "$option needs a value." }
                $line += $values[$key]
                $line += Quote-InstallValue ([string]$args[$i])
            } else {
                throw "This kit does not take $option."
            }
        }
    }
    $child = Start-Process @start -ArgumentList $line
    $null = $child.Handle
    $child.WaitForExit()   # The app left open when the installer ends must not hold up the updater.
    exit $child.ExitCode
} catch {
    $reason = $_.Exception.GetBaseException()
    if ($reason -is [ComponentModel.Win32Exception] -and $reason.NativeErrorCode -eq 1223) { exit 3 }
    [Console]::Error.WriteLine("Koaxia TTS setup could not start. $($reason.Message)")
    exit 1
}
