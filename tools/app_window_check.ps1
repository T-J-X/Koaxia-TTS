<#
.SYNOPSIS
  Windows CI check of the app's window: it is rounded and transparent (the desktop shows in its corners), and
  what that costs while the window sits idle.

.DESCRIPTION
  Starts the exe twice: as it ships (transparent round its rounded shell), then opaque with the native shadow
  (KAFKA_TEST_OPAQUE_WINDOW=1, as before the window was rounded). Each time it captures the screen before the
  app starts and once its window has drawn, and saves a picture of the window. For the transparent window it
  checks that the four corners of the window still show what was on the screen before (the transparent
  margin), and that the app drew inside. For both it measures the CPU time of the app and its WebView2
  processes over a stretch of idle time and prints it as a share of one core.
  Windows PowerShell 5.1. Exits 1 when a check fails.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [int]$IdleSeconds = 20
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace KafkaCi -Name Win -MemberDefinition @'
public struct RECT { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
'@
[void][KafkaCi.Win]::SetProcessDPIAware()
# The window is 1224 wide; a runner's screen may be smaller. Ask for a larger one where Windows allows it.
try { Set-DisplayResolution -Width 1920 -Height 1080 -Force -ErrorAction Stop } catch { "display resolution unchanged: $($_.Exception.Message)" }
$screen = [System.Windows.Forms.SystemInformation]::VirtualScreen
"screen: $($screen.Width) x $($screen.Height)"
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

function Get-Screen {
    $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Left, $b.Top, 0, 0, $bmp.Size)
    $g.Dispose()
    return @{ Bitmap = $bmp; Left = $b.Left; Top = $b.Top }
}

function Get-Pixel($Shot, [int]$X, [int]$Y) {
    return $Shot.Bitmap.GetPixel($X - $Shot.Left, $Y - $Shot.Top)
}

function Get-Difference($A, $B) {
    return [Math]::Max([Math]::Max([Math]::Abs($A.R - $B.R), [Math]::Abs($A.G - $B.G)), [Math]::Abs($A.B - $B.B))
}

# The app and every process under it (WebView2 runs in child processes).
function Get-ProcessTree([int]$Root) {
    $all = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId)
    $ids = New-Object 'System.Collections.Generic.List[int]'
    $ids.Add($Root)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        foreach ($p in $all) {
            if ($p.ParentProcessId -eq $ids[$i] -and -not $ids.Contains([int]$p.ProcessId)) { $ids.Add([int]$p.ProcessId) }
        }
    }
    return ,$ids
}

function Get-CpuSeconds($Ids) {
    $sum = 0.0
    foreach ($id in $Ids) {
        $p = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($p) { $sum += $p.TotalProcessorTime.TotalSeconds }
    }
    return $sum
}

function Invoke-WindowRun([string]$Label, [bool]$Opaque) {
    $before = Get-Screen
    if ($Opaque) { $env:KAFKA_TEST_OPAQUE_WINDOW = '1' } else { Remove-Item Env:KAFKA_TEST_OPAQUE_WINDOW -ErrorAction SilentlyContinue }
    $proc = Start-Process -FilePath $Exe -PassThru
    Remove-Item Env:KAFKA_TEST_OPAQUE_WINDOW -ErrorAction SilentlyContinue
    try {
        $deadline = (Get-Date).AddSeconds(90)
        while ($proc.MainWindowHandle -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline) {
            Start-Sleep -Milliseconds 500
            $proc.Refresh()
            if ($proc.HasExited) { throw "$Label`: the app exited with $($proc.ExitCode) before it showed a window" }
        }
        if ($proc.MainWindowHandle -eq [IntPtr]::Zero) { throw "$Label`: no window within 90 s" }
        # To the screen's top left (SWP_NOSIZE | SWP_NOZORDER), so as much of it as possible is on screen.
        [void][KafkaCi.Win]::SetWindowPos($proc.MainWindowHandle, [IntPtr]::Zero, $screen.Left, $screen.Top, 0, 0, 0x0005)
        Start-Sleep -Seconds 8   # the page, its fonts and the hero's first frames
        $rect = New-Object KafkaCi.Win+RECT
        [void][KafkaCi.Win]::GetWindowRect($proc.MainWindowHandle, [ref]$rect)
        $w = $rect.Right - $rect.Left
        $h = $rect.Bottom - $rect.Top
        $after = Get-Screen
        "$Label`: window at ($($rect.Left), $($rect.Top)), $w x $h"

        $cw = [Math]::Min($w, $screen.Right - $rect.Left)
        $ch = [Math]::Min($h, $screen.Bottom - $rect.Top)
        $crop = $after.Bitmap.Clone((New-Object System.Drawing.Rectangle ($rect.Left - $after.Left), ($rect.Top - $after.Top), $cw, $ch), $after.Bitmap.PixelFormat)
        $crop.Save((Join-Path $OutDir "window-$Label.png"), [System.Drawing.Imaging.ImageFormat]::Png)
        $crop.Dispose()

        $failures = @()
        $inside = Get-Difference (Get-Pixel $before ($rect.Left + 100) ($rect.Top + 300)) (Get-Pixel $after ($rect.Left + 100) ($rect.Top + 300))
        $inside += Get-Difference (Get-Pixel $before ($rect.Left + 400) ($rect.Top + 500)) (Get-Pixel $after ($rect.Left + 400) ($rect.Top + 500))
        if ($inside -lt 12) { $failures += "$Label`: the app drew nothing that differs from the desktop (difference $inside)" }
        if (-not $Opaque) {
            # The window's own corners: outside the shell (12 px margin) and its curve, so the desktop shows.
            # Only the corners on screen can be seen; at least the two on the left always are.
            $corners = @(@(1, 1), @(($w - 2), 1), @(1, ($h - 2)), @(($w - 2), ($h - 2)))
            $seen = 0
            foreach ($c in $corners) {
                $x = $rect.Left + $c[0]
                $y = $rect.Top + $c[1]
                if ($x -ge $screen.Right -or $y -ge $screen.Bottom) { continue }
                $seen++
                $d = Get-Difference (Get-Pixel $before $x $y) (Get-Pixel $after $x $y)
                if ($d -gt 6) { $failures += "$Label`: the window's corner at ($($c[0]), $($c[1])) covers the desktop (difference $d)" }
            }
            "$Label`: $seen corners on screen checked"
            if ($seen -lt 2) { $failures += "$Label`: fewer than two of the window's corners are on screen" }
        }

        $ids = Get-ProcessTree $proc.Id
        $t0 = Get-CpuSeconds $ids
        Start-Sleep -Seconds $IdleSeconds
        $t1 = Get-CpuSeconds $ids
        $share = ($t1 - $t0) / $IdleSeconds * 100
        "{0}: {1} processes, idle CPU {2:N1}% of one core over {3} s" -f $Label, $ids.Count, $share, $IdleSeconds
        $before.Bitmap.Dispose()
        $after.Bitmap.Dispose()
        return @{ Failures = $failures; Cpu = $share }
    } finally {
        foreach ($id in @(Get-ProcessTree $proc.Id)) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 2
    }
}

$rounded = Invoke-WindowRun 'transparent' $false
$opaque = Invoke-WindowRun 'opaque' $true
"idle CPU: transparent {0:N1}%, opaque {1:N1}% of one core (no GPU on the runner: WebView2 draws in software here)" -f $rounded.Cpu, $opaque.Cpu
$failures = @($rounded.Failures) + @($opaque.Failures)
if ($failures.Count -gt 0) {
    $failures | ForEach-Object { Write-Host $_ }
    exit 1
}
'the window is rounded: the desktop shows in its corners'
