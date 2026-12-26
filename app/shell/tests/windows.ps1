# The test probe reports real desktop windows, including ones that have no title and consoles
# hosted by another process. Run it without a console of its own. Never ship it in a kit.
class KafkaWindows {
    hidden static [string]$Probe

    hidden static [uint32] Query([string]$Check, [uint32]$OwnerId, [string]$Title) {
        if ($Title -match '[\x00-\x1f"]|\\$') { throw 'Unexpected window title in a test' }
        $info = [Diagnostics.ProcessStartInfo]::new()
        $info.FileName = [KafkaWindows]::Probe
        $info.Arguments = "$Check $OwnerId `"$Title`""
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $info.RedirectStandardOutput = $true
        $child = [Diagnostics.Process]::Start($info)
        try {
            if (-not $child.WaitForExit(5000)) {
                $child.Kill()
                throw "The $Check window check timed out"
            }
            $line = $child.StandardOutput.ReadToEnd().Trim()
            if ($child.ExitCode -ne 0 -or $line -notmatch '^\d+$') { throw "The $Check window check failed" }
            return [uint32]$line
        } finally { $child.Dispose() }
    }

    static [bool] Shown([uint32]$OwnerId, [string]$Title) { return [KafkaWindows]::Query('shown', $OwnerId, $Title) -eq 1 }
    static [bool] Open([uint32]$OwnerId, [string]$Title) { return [KafkaWindows]::Query('open', $OwnerId, $Title) -eq 1 }
    static [bool] Close([uint32]$OwnerId, [string]$Title) { return [KafkaWindows]::Query('close', $OwnerId, $Title) -eq 1 }
    static [bool] ToFront([uint32]$OwnerId, [string]$Title) { return [KafkaWindows]::Query('activate', $OwnerId, $Title) -eq 1 }
    static [uint32] FrontPid() { return [KafkaWindows]::Query('front', 0, '') }
    static [int] Visible([uint32]$OwnerId) { return [KafkaWindows]::Query('visible', $OwnerId, '') }
    static [int] Consoles() { return [KafkaWindows]::Query('consoles', 0, '') }
}

function Remove-WindowProbe {
    Remove-Item -LiteralPath $script:windowProbeDir -Recurse -Force -ErrorAction SilentlyContinue
}

$script:windowProbeDir = Join-Path ([IO.Path]::GetTempPath()) ("koaxia-windows-" + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($script:windowProbeDir)
try {
    [KafkaWindows]::Probe = Join-Path $script:windowProbeDir 'windows.exe'
    & rustc --edition=2021 -D warnings (Join-Path $PSScriptRoot 'fixtures\window_probe.rs') -o ([KafkaWindows]::Probe)
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile the Windows test probe.' }
} catch {
    Remove-WindowProbe
    throw
}
