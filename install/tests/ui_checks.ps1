<#
.SYNOPSIS
  Checks the three WPF screens (helper-ui.ps1, installer-ui.ps1, download-ui.ps1) on Windows
  PowerShell 5.1 with nobody looking: each script is plain ASCII and parses, its XAML loads, every
  element the code looks up by name is in the XAML, every art file the screens name is in assets\,
  every hover and press animation starts, and each window really renders in each of its states
  (through the KAFKA_UI_SHOT hook at the end of each script).
  With -EmitShots every render is also printed to the log as a base64 JPEG between markers;
  tools/ui_shots.py pulls them out of the CI job log, which is how the screens are looked at from a
  machine that is not Windows. Exits 1 on any failure.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\ui_checks.ps1 -OutDir C:\temp\shots
#>
[CmdletBinding()]
param(
    [string]$OutDir = (Join-Path ([IO.Path]::GetTempPath()) 'kafka_ui_shots'),
    [switch]$EmitShots,
    [switch]$NoShots
)
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$assets = Join-Path $install 'assets'
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}

Add-Type -AssemblyName PresentationFramework, PresentationCore, WindowsBase, System.Drawing

$screens = 'helper-ui.ps1', 'installer-ui.ps1', 'download-ui.ps1'
foreach ($name in $screens) {
    $path = Join-Path $install $name
    $bytes = [IO.File]::ReadAllBytes($path)
    # Windows PowerShell 5.1 reads a script without a BOM as ANSI: one curly quote or dash breaks it on a real PC.
    $nonAscii = @($bytes | Where-Object { $_ -gt 127 }).Count
    Check "$name is plain ASCII" ($nonAscii -eq 0) "($nonAscii bytes above 127)"
    Check "$name has Unix or Windows newlines only (no lone CR)" (-not ([Text.Encoding]::ASCII.GetString($bytes) -match "`r(?!`n)"))

    $tokens = $null; $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
    Check "$name parses" ($errors.Count -eq 0) (($errors | ForEach-Object { "line $($_.Extent.StartLineNumber): $($_.Message)" }) -join '; ')

    $xamlAst = @($ast.FindAll({
        param($node)
        $node -is [System.Management.Automation.Language.StringConstantExpressionAst] -and
            $node.StringConstantType -eq 'SingleQuotedHereString' -and $node.Value.TrimStart().StartsWith('<Window')
    }, $true))
    Check "$name has one XAML window" ($xamlAst.Count -eq 1) "($($xamlAst.Count) found)"
    if ($xamlAst.Count -ne 1) { continue }
    $xaml = $xamlAst[0].Value.Replace('__DISPLAY_FONT__', 'Segoe UI').Replace('__MONO_FONT__', 'Consolas')
    $left = @([regex]::Matches($xaml, '__[A-Z][A-Z0-9_]*__') | ForEach-Object { $_.Value } | Select-Object -Unique)
    Check "$name fills every __TOKEN__ in its XAML" ($left.Count -eq 0) ($left -join ', ')
    $win = $null
    try { $win = [Windows.Markup.XamlReader]::Parse($xaml); $why = '' } catch { $why = "$($_.Exception.Message)" }
    Check "$name XAML loads" ($null -ne $win) $why
    if ($null -eq $win) { continue }

    # Hover and press animations only run when someone points at a control: start each one here, so a
    # wrong name or property path fails this check instead of throwing on a user's PC.
    $animated = 0; $animErrors = @()
    foreach ($key in @($win.Resources.Keys)) {
        $style = $win.Resources[$key]
        if ($style -isnot [Windows.Style] -or $null -eq $style.TargetType) { continue }
        if (-not [Windows.Controls.Control].IsAssignableFrom($style.TargetType)) { continue }
        try {
            $ctl = [Activator]::CreateInstance($style.TargetType)
            $ctl.Style = $style
            [void]$ctl.ApplyTemplate()
            if ($null -eq $ctl.Template) { continue }
            foreach ($trigger in $ctl.Template.Triggers) {
                foreach ($action in @($trigger.EnterActions) + @($trigger.ExitActions)) {
                    if ($action -is [Windows.Media.Animation.BeginStoryboard] -and $action.Storyboard) {
                        $action.Storyboard.Begin($ctl, $ctl.Template)
                        $animated++
                    }
                }
            }
        } catch { $animErrors += "$key`: $($_.Exception.Message)" }
    }
    Check "$name starts all $animated control animations (hover, press)" ($animErrors.Count -eq 0) ($animErrors -join '; ')

    $text = [IO.File]::ReadAllText($path)
    $names = @([regex]::Matches($text, "Find-El\s+['""]([A-Za-z_][A-Za-z0-9_]*)['""]") | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    $missing = @($names | Where-Object { $null -eq $win.FindName($_) })
    Check "$name finds all $($names.Count) named elements in its XAML" ($missing.Count -eq 0) ($missing -join ', ')

    $art = @([regex]::Matches($text, "'((?:kafka|tjx)_[a-z0-9_]+\.(?:png|jpg|ico))'") | ForEach-Object { $_.Groups[1].Value } | Select-Object -Unique)
    $gone = @($art | Where-Object { -not (Test-Path -LiteralPath (Join-Path $assets $_)) })
    Check "$name names only art that is in assets\ ($($art.Count) files)" ($gone.Count -eq 0) ($gone -join ', ')
    try { $win.Close() } catch { }
}

# Every art file a screen or the guide shows must also be decodable (a cut-short upload still has the right name).
$badArt = @(Get-ChildItem -LiteralPath $assets -File | Where-Object { $_.Extension -in '.png', '.jpg' } | ForEach-Object {
    try { $img = [Drawing.Image]::FromFile($_.FullName); $ok = ($img.Width -ge 64 -and $img.Height -ge 64); $img.Dispose(); if (-not $ok) { $_.Name } } catch { $_.Name }
})
Check 'every image in assets\ decodes' ($badArt.Count -eq 0) ($badArt -join ', ')
# The 16:9 backdrops: the windows are laid out for exactly this shape (Kafka right, glass UI left).
$heroes = @(Get-ChildItem -LiteralPath $assets -File | Where-Object { $_.Name -match '^kafka_.*hero.*\.(png|jpg)$' })
$offShape = @($heroes | ForEach-Object {
    $img = [Drawing.Image]::FromFile($_.FullName); $ratio = $img.Width / $img.Height; $w = $img.Width; $img.Dispose()
    if ([Math]::Abs($ratio - 16 / 9) -gt 0.02 -or $w -lt 1280) { "$($_.Name) ($w wide, ratio $([Math]::Round($ratio, 3)))" }
})
Check "all $($heroes.Count) hero backdrops are 16:9 and at least 1280 wide" ($offShape.Count -eq 0) ($offShape -join ', ')

if (-not $NoShots) {
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    # A hosted runner's screen is 1024x768, smaller than the windows: make it a normal desktop where that is possible.
    try {
        if (Get-Command Set-DisplayResolution -ErrorAction SilentlyContinue) { Set-DisplayResolution -Width 1920 -Height 1080 -Force | Out-Null }
    } catch { }
    Write-Host "screen: $([Windows.SystemParameters]::PrimaryScreenWidth) x $([Windows.SystemParameters]::PrimaryScreenHeight)"
    # The downloader read as get-kafka.ps1 writes its state, here a download that stopped (not the preview loop)
    $stoppedState = Join-Path $OutDir 'download-stopped.json'
    [IO.File]::WriteAllText($stoppedState, ('{"stage": 2, "version": "Alpha 0.13.1", "title": "Download stopped",' +
        ' "error": "Downloading KafkaTTS.zip.003 stopped at 0.4 of 0.6 GB (curl exit code 28).",' +
        ' "detail": "You can close this window and run the same PowerShell line again: it carries on where it stopped."}'))
    $shots = @(
        # Each Kafka is cut out and wrapped in her threads ("3d"); "flat" means a cut-out file failed to load
        @{ Name = 'helper-voice-green';  Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'green'); Tab = '0'; Theme = 'dark';  Panel = '';
           Expect = 'ui-info: hero studio 3d' },
        @{ Name = 'helper-wow-green';    Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'green'); Tab = '1'; Theme = 'dark';  Panel = '';
           Expect = 'ui-info: hero studio_wow 3d' },
        @{ Name = 'helper-health-green'; Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'green'); Tab = '2'; Theme = 'dark';  Panel = '';
           Expect = 'ui-info: hero studio_health 3d' },
        @{ Name = 'helper-models-green'; Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'green'); Tab = '3'; Theme = 'dark';  Panel = '';
           Expect = 'ui-info: hero studio_models 3d' },
        # Kafka speaking: her threads brighter, quicker and opened out (helper-voice-green is the same tab at rest)
        @{ Name = 'helper-voice-speaking'; Script = 'helper-ui.ps1';  Args = @('-PreviewState', 'green', '-PreviewVoice', '0.9'); Tab = '0'; Theme = 'dark'; Panel = '';
           Expect = 'ui-info: speech meter ready' },
        @{ Name = 'helper-voice-amber';  Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'amber'); Tab = '0'; Theme = 'dark';  Panel = '' },
        @{ Name = 'helper-voice-red';    Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'red');   Tab = '0'; Theme = 'dark';  Panel = '' },
        # The update check on GitHub's releases list as Windows PowerShell 5.1 reads it (a JSON file stands in)
        @{ Name = 'helper-update-ready'; Script = 'helper-ui.ps1';    Args = @('-PreviewState', 'green'); Tab = '0'; Theme = 'dark';  Panel = '';
           Releases = $true; Expect = 'ui-info: update ready kit-v0.12.0' },
        # The installer shows the walk scene; the balcony is the downloader's (no alternate scenes at present: a screen
        # that gets one again needs a shot here with Hero = '<id>_altN', install/tests/test_ui_design.py)
        @{ Name = 'installer';           Script = 'installer-ui.ps1'; Args = @('-PreviewOnly');           Tab = '';  Theme = '';      Panel = '';
           Expect = 'ui-info: hero install 3d' },
        @{ Name = 'installer-progress';  Script = 'installer-ui.ps1'; Args = @('-PreviewOnly');           Tab = '';  Theme = '';      Panel = 'progress' },
        @{ Name = 'installer-done';      Script = 'installer-ui.ps1'; Args = @('-PreviewOnly');           Tab = '';  Theme = '';      Panel = 'done' },
        @{ Name = 'installer-failed';    Script = 'installer-ui.ps1'; Args = @('-PreviewOnly');           Tab = '';  Theme = '';      Panel = 'failed' },
        @{ Name = 'downloader';          Script = 'download-ui.ps1';  Args = @('-Preview');               Tab = '';  Theme = '';      Panel = '';
           Expect = 'ui-info: hero download 3d' },
        @{ Name = 'downloader-stopped';  Script = 'download-ui.ps1';  Args = @('-StateFile', "`"$stoppedState`""); Tab = ''; Theme = ''; Panel = '' }
    )
    $releasesFile = Join-Path $OutDir 'releases.json'
    [IO.File]::WriteAllText($releasesFile, (@(
        '[{"tag_name": "kit-v0.13.0", "draft": true, "prerelease": true, "assets": [{"name": "kit.json"}]},'
        ' {"tag_name": "kit-v0.12.0", "draft": false, "prerelease": true, "assets": [{"name": "KafkaTTS_update.zip"}, {"name": "kit.json"}]},'
        ' {"tag_name": "kit-v11", "draft": false, "prerelease": true, "assets": [{"name": "kit.json"}]}]'
    ) -join "`n"))
    foreach ($shot in $shots) {
        $png = Join-Path $OutDir "$($shot.Name).png"
        $env:KAFKA_UI_RELEASES = if ($shot['Releases']) { $releasesFile } else { '' }
        Remove-Item -LiteralPath $png, "$png.err" -Force -ErrorAction SilentlyContinue
        $env:KAFKA_UI_SHOT = $png
        $env:KAFKA_UI_TAB = $shot.Tab
        $env:KAFKA_UI_THEME = $shot.Theme
        $env:KAFKA_UI_PANEL = $shot.Panel
        $env:KAFKA_UI_HERO = [string]$shot['Hero']
        $argList = @('-STA', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $install $shot.Script)`"") + $shot.Args
        $errFile = Join-Path $OutDir "$($shot.Name).stderr.txt"
        $proc = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList $argList -PassThru -WindowStyle Hidden `
            -RedirectStandardError $errFile -RedirectStandardOutput (Join-Path $OutDir "$($shot.Name).stdout.txt")
        $exited = $proc.WaitForExit(120000)
        if (-not $exited) { try { $proc.Kill() } catch { } }
        $env:KAFKA_UI_SHOT = ''; $env:KAFKA_UI_TAB = ''; $env:KAFKA_UI_THEME = ''; $env:KAFKA_UI_PANEL = ''; $env:KAFKA_UI_RELEASES = ''; $env:KAFKA_UI_HERO = ''
        $detail = ''
        if (Test-Path -LiteralPath "$png.err") { $detail += (Get-Content -LiteralPath "$png.err" -Raw) }
        if (Test-Path -LiteralPath $errFile) { $detail += ((Get-Content -LiteralPath $errFile -Raw) -replace '\s+', ' ') }
        if ($detail.Length -gt 900) { $detail = $detail.Substring(0, 900) }
        $ok = $exited -and (Test-Path -LiteralPath $png) -and ((Get-Item -LiteralPath $png).Length -gt 30000)
        Check "$($shot.Name): the window opens and renders" $ok "(exited: $exited) $detail"
        if (-not $ok) { continue }
        # A screen prints "ui-warn:" when a cosmetic step (like the theme) failed inside its try/catch
        $outFile = Join-Path $OutDir "$($shot.Name).stdout.txt"
        $warns = @()
        if (Test-Path -LiteralPath $outFile) { $warns = @(Get-Content -LiteralPath $outFile | Where-Object { $_ -like 'ui-warn:*' }) }
        Check "$($shot.Name): no cosmetic step failed" ($warns.Count -eq 0) ($warns -join ' | ')
        if ($shot['Expect']) {
            $said = @(); if (Test-Path -LiteralPath $outFile) { $said = @(Get-Content -LiteralPath $outFile | Where-Object { $_ -like 'ui-info:*' }) }
            Check "$($shot.Name): $($shot['Expect'])" ($said -contains $shot['Expect']) "(it said: $($said -join ' | '))"
        }

        $img = [Drawing.Image]::FromFile($png)
        try {
            Check "$($shot.Name): rendered at the designed size" ($img.Width -ge 1100 -and $img.Height -ge 630) "($($img.Width) x $($img.Height))"
            if ($EmitShots) {
                # Flatten the window's transparent rounded corners onto the dark shell colour, then JPEG.
                $flat = New-Object Drawing.Bitmap($img.Width, $img.Height, [Drawing.Imaging.PixelFormat]::Format24bppRgb)
                $g = [Drawing.Graphics]::FromImage($flat)
                $g.Clear([Drawing.Color]::FromArgb(12, 17, 29)); $g.DrawImage($img, 0, 0, $img.Width, $img.Height); $g.Dispose()
                $codec = [Drawing.Imaging.ImageCodecInfo]::GetImageEncoders() | Where-Object { $_.MimeType -eq 'image/jpeg' }
                $ep = New-Object Drawing.Imaging.EncoderParameters(1)
                $ep.Param[0] = New-Object Drawing.Imaging.EncoderParameter([Drawing.Imaging.Encoder]::Quality, [long]80)
                $ms = New-Object IO.MemoryStream
                $flat.Save($ms, $codec, $ep); $flat.Dispose()
                $b64 = [Convert]::ToBase64String($ms.ToArray()); $ms.Dispose()
                Write-Host "KAFKA-SHOT-BEGIN $($shot.Name)"
                for ($i = 0; $i -lt $b64.Length; $i += 4000) { Write-Host ("KAFKA-SHOT-DATA " + $b64.Substring($i, [Math]::Min(4000, $b64.Length - $i))) }
                Write-Host "KAFKA-SHOT-END $($shot.Name)"
            }
        } finally { $img.Dispose() }
    }
    Write-Host "shots are in $OutDir"
}

if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all UI checks passed'
