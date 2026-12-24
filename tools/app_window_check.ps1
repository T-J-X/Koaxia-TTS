<#
.SYNOPSIS
  Windows CI check of the app's window: it is rounded and transparent (the desktop shows in its corners), and
  what that costs while the window sits idle.

.DESCRIPTION
  Starts the exe twice: the one players get (transparent round its rounded shell), then the test build
  (the test-hooks feature) opaque with the native shadow (KAFKA_APP_TEST_OPAQUE_WINDOW=1, as before the window
  was rounded). Each time it captures the screen before the
  app starts and once its window has drawn, and saves a picture of the window. Behind the window it puts a
  bright magenta backdrop, so a margin that is not transparent (black, or the app's dark blue) cannot pass for
  the desktop: for the transparent window, the window's corners on screen must still show the magenta, and
  the app must have drawn inside. For both it measures the CPU time of the app and its WebView2
  processes over three stretches of idle time and prints the median as a share of one core. When the
  transparent one costs too much more, both are measured a second time, and all six stretches decide.
  Windows PowerShell 5.1. Exits 1 when a check fails.
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$TestExe,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [int]$IdleSeconds = 10
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace KafkaCi -Name Win -MemberDefinition @'
public struct RECT { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
private delegate bool EnumProc(IntPtr hWnd, IntPtr param);
[DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc proc, IntPtr param);
[DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
[DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hWnd);
// A visible top-level window of this process, at least this large; zero when there is none
public static IntPtr FindAppWindow(int processId, int width, int height) {
    IntPtr found = IntPtr.Zero;
    EnumWindows(delegate(IntPtr hWnd, IntPtr param) {
        uint owner;
        RECT rect;
        GetWindowThreadProcessId(hWnd, out owner);
        if (owner != (uint)processId || !IsWindowVisible(hWnd) || !GetWindowRect(hWnd, out rect)) return true;
        if (rect.Right - rect.Left < width || rect.Bottom - rect.Top < height) return true;
        found = hWnd;
        return false;
    }, IntPtr.Zero);
    return found;
}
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

# A borderless magenta pane at the screen's top left, the size of the window, not topmost: the app's window
# goes over it, so its transparent corners show magenta.
function Show-Backdrop {
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'
    $form.ShowInTaskbar = $false
    $form.StartPosition = 'Manual'
    $form.BackColor = [System.Drawing.Color]::FromArgb(255, 0, 255)
    $form.Location = New-Object System.Drawing.Point $screen.Left, $screen.Top
    $form.Size = New-Object System.Drawing.Size 1224, 700
    $form.Show()
    $form.Refresh()
    [System.Windows.Forms.Application]::DoEvents()
    Start-Sleep -Milliseconds 500
    return $form
}

# Waits while the backdrop keeps answering Windows (a form that stops pumping messages is shown as hung).
function Wait-Pumping([double]$Seconds) {
    $until = (Get-Date).AddSeconds($Seconds)
    while ((Get-Date) -lt $until) {
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 50
    }
}

function Get-Median([double[]]$Values) {
    $sorted = @($Values | Sort-Object)
    $half = [int][Math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2) { return $sorted[$half] }
    return ($sorted[$half - 1] + $sorted[$half]) / 2
}

function Invoke-WindowRun([string]$Label, [string]$Path, [bool]$Opaque) {
    $backdrop = Show-Backdrop
    $before = Get-Screen
    if ($Opaque) { $env:KAFKA_APP_TEST_OPAQUE_WINDOW = '1' } else { Remove-Item Env:KAFKA_APP_TEST_OPAQUE_WINDOW -ErrorAction SilentlyContinue }
    $proc = Start-Process -FilePath $Path -PassThru
    Remove-Item Env:KAFKA_APP_TEST_OPAQUE_WINDOW -ErrorAction SilentlyContinue
    try {
        $deadline = (Get-Date).AddSeconds(90)
        # The app's own window by its size (app/shell/tauri.conf.json; Windows keeps it to a smaller screen), not
        # MainWindowHandle: that is any visible window of the process, and its event loop has one of 16 x 16 first.
        $width = [Math]::Min(1224, $screen.Width)
        $height = [Math]::Min(700, $screen.Height)
        $window = [IntPtr]::Zero
        while ($window -eq [IntPtr]::Zero -and (Get-Date) -lt $deadline) {
            Wait-Pumping 0.5
            $proc.Refresh()
            if ($proc.HasExited) { throw "$Label`: the app exited with $($proc.ExitCode) before it showed a window" }
            $window = [KafkaCi.Win]::FindAppWindow($proc.Id, $width, $height)
        }
        if ($window -eq [IntPtr]::Zero) { throw "$Label`: no window of $width x $height within 90 s" }
        # To the screen's top left (SWP_NOSIZE | SWP_NOZORDER), so as much of it as possible is on screen.
        if (-not [KafkaCi.Win]::SetWindowPos($window, [IntPtr]::Zero, $screen.Left, $screen.Top, 0, 0, 0x0005)) {
            throw "$Label`: the window could not be moved to the screen's top left"
        }
        Wait-Pumping 8   # the page, its fonts and the hero's first frames
        $rect = New-Object KafkaCi.Win+RECT
        [void][KafkaCi.Win]::GetWindowRect($window, [ref]$rect)
        $w = $rect.Right - $rect.Left
        $h = $rect.Bottom - $rect.Top
        $after = Get-Screen
        Write-Host "$Label`: window at ($($rect.Left), $($rect.Top)), $w x $h"

        if ($rect.Left -lt $screen.Left -or $rect.Top -lt $screen.Top) { throw "$Label`: the window is off the screen's top left" }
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
            # Each corner of the window, sampled at three depths along its diagonal (window px, mirrored for
            # each corner): (1, 1) in the transparent margin; (14, 14) and (16, 16), inside the shell's box but
            # outside its 20 px curve (a smaller radius would cover (16, 16)), where only the soft shadow
            # darkens the backdrop; and (32, 32), inside the shell. The first three must still show the
            # magenta backdrop (a shadow may darken it, never cover it); the last must not.
            # Only the corners on screen can be seen; at least the two on the left always are.
            $magenta = [System.Drawing.Color]::FromArgb(255, 0, 255)
            $seen = 0
            foreach ($corner in @(@(0, 0), @(1, 0), @(0, 1), @(1, 1))) {
                $at = {
                    param([int]$Depth)
                    $x = if ($corner[0] -eq 0) { $rect.Left + $Depth } else { $rect.Left + $w - 1 - $Depth }
                    $y = if ($corner[1] -eq 0) { $rect.Top + $Depth } else { $rect.Top + $h - 1 - $Depth }
                    return @($x, $y)
                }
                $far = & $at 32
                if ($far[0] -ge $screen.Right -or $far[1] -ge $screen.Bottom -or ($corner[0] -eq 1 -and ($rect.Left + $w - 1) -ge $screen.Right) -or ($corner[1] -eq 1 -and ($rect.Top + $h - 1) -ge $screen.Bottom)) { continue }
                $seen++
                $name = @('top left', 'top right', 'bottom left', 'bottom right')[$corner[0] + 2 * $corner[1]]
                $edge = & $at 1
                $d = Get-Difference (Get-Pixel $before $edge[0] $edge[1]) (Get-Pixel $after $edge[0] $edge[1])
                $m = Get-Difference (Get-Pixel $after $edge[0] $edge[1]) $magenta
                if ($d -gt 6 -or $m -gt 24) { $failures += "$Label`: the $name corner's margin does not show the backdrop (changed by $d, $m from magenta)" }
                foreach ($depth in 14, 16) {
                    $p = & $at $depth
                    $c = Get-Pixel $after $p[0] $p[1]
                    if (-not ($c.R -gt 70 -and $c.B -gt 70 -and $c.G -lt 60)) {
                        $failures += "$Label`: the $name corner is not cut round: ($depth, $depth) is $($c.R),$($c.G),$($c.B), not the backdrop"
                    }
                }
                $p = & $at 32
                $c = Get-Pixel $after $p[0] $p[1]
                if ($c.R -gt 70 -and $c.B -gt 70 -and $c.G -lt 60) { $failures += "$Label`: the $name corner's shell at (32, 32) shows the backdrop" }
            }
            Write-Host "$Label`: $seen corners on screen checked along the curve, all right: $($failures.Count -eq 0)"
            if ($seen -lt 2) { $failures += "$Label`: fewer than two of the window's corners are on screen" }
        }

        # Idle CPU: after 5 s to settle, three samples of $IdleSeconds each (the process tree read again before
        # each, as WebView2 may start a process late), and their median: one busy moment on a shared runner
        # does not decide it.
        Wait-Pumping 5
        $samples = @()
        $ids = @()
        for ($i = 0; $i -lt 3; $i++) {
            $ids = Get-ProcessTree $proc.Id
            $t0 = Get-CpuSeconds $ids
            Wait-Pumping $IdleSeconds
            $t1 = Get-CpuSeconds $ids
            $samples += ($t1 - $t0) / $IdleSeconds * 100
        }
        $share = Get-Median $samples
        Write-Host ("{0}: {1} processes, idle CPU {2:N1}% of one core (median of {3}; {4} s each)" -f $Label, $ids.Count, $share, (($samples | ForEach-Object { '{0:N1}%' -f $_ }) -join ', '), $IdleSeconds)
        $before.Bitmap.Dispose()
        $after.Bitmap.Dispose()
        return @{ Failures = @($failures); Samples = $samples }
    } finally {
        $backdrop.Close()
        $backdrop.Dispose()
        foreach ($id in @(Get-ProcessTree $proc.Id)) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 2
    }
}

# Transparency may cost no more than a point of one core when idle, or a quarter of the opaque window's share if
# that is more (with no GPU, WebView2 draws in software; 6.9% against 5.8% + 1 once failed a PR that changed no
# drawing). One stretch is about 0.9% for either window, give or take 0.6 (22 runs of December 2026), so three of
# each go over that by chance in about one run of forty: they are taken once more then, and all six decide. A real
# cost of two points is found as surely as before.
$failures = @()
$transparentAll = @()
$opaqueAll = @()
for ($look = 1; $look -le 2; $look++) {
    $rounded = Invoke-WindowRun 'transparent' $Exe $false
    $opaque = Invoke-WindowRun 'opaque' $TestExe $true
    $failures += @(@($rounded.Failures) + @($opaque.Failures) | Where-Object { $_ })
    $transparentAll += $rounded.Samples
    $opaqueAll += $opaque.Samples
    $transparentCpu = Get-Median $transparentAll
    $opaqueCpu = Get-Median $opaqueAll
    "idle CPU: transparent {0:N1}%, opaque {1:N1}% of one core, the median of {2} stretches each (no GPU on the runner: WebView2 draws in software here)" -f $transparentCpu, $opaqueCpu, $opaqueAll.Count
    $allowance = [math]::Max(1.0, 0.25 * $opaqueCpu)
    $over = $transparentCpu -gt $opaqueCpu + $allowance
    if (-not $over) { break }
}
if ($over) {
    $failures += "the transparent window costs {0:N1}% of one core idle, more than the opaque one's {1:N1}% plus {2:N1}" -f $transparentCpu, $opaqueCpu, $allowance
}
if ($failures.Count -gt 0) {
    $failures | ForEach-Object { Write-Host $_ }
    exit 1
}
'the window is rounded: the desktop shows in its corners'
