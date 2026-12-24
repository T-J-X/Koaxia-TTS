# How fast is Kafka's new voice (GPT-SoVITS) on this PC? One run, about 15 minutes, and one report.
#
# tools/sovits_bundle.py packs this file with everything it needs (see `$needed`); docs/R6_SOVITS_ONNX.md says how to
# get the bundle. It measures each way to run the voice by name, never "auto": the graphics card through DirectML, the
# graphics card through CUDA (with the CUDA files of the installed kit's own PyTorch) and the processor. First with
# nothing else running, then twice while the player plays. It installs nothing, changes no setting, needs no
# administrator rights, sends nothing anywhere and writes only into its own folder.
#
# The report names the graphics card, its driver and the Windows version, and nothing else about the PC.
#
# KOAXIA_SPEED_TEST=ci asks and waits for nothing and measures for a few seconds each (.github/workflows/sovits.yml).

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$attended = $env:KOAXIA_SPEED_TEST -ne 'ci'
$idleSeconds = if ($attended) { 100 } else { 45 }
$gameSeconds = if ($attended) { 100 } else { 45 }   # the processor gets half: a graphics card is the question
$takes = 20
$loadSeconds = 15      # allowed for a load when the time left is worked out
$hangSeconds = 150     # over its time by this much, a run is ended
$game = '^(Wow|WowT|WowB|WowClassic|WowClassicT|WowClassicB)$'
$tooSlow = 1.5         # seconds for a second of speech: not tried again beside the game
$runs = New-Object System.Collections.ArrayList
$notes = New-Object System.Collections.ArrayList

# One click in the classic console starts a selection, and a script that writes then stops until it ends; and a PC that is
# left alone may go to sleep. Neither while this runs. Both end with this window.
function Set-Quiet {
    try {
        Add-Type -Namespace '' -Name KoaxiaTest -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool GetConsoleMode(System.IntPtr h, out uint m);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(System.IntPtr h, uint m);
[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);
'@
        [void][KoaxiaTest]::SetThreadExecutionState([uint32]2147483651)   # continuous, system and display required
        $h = [KoaxiaTest]::GetStdHandle(-10)
        $mode = [uint32]0
        if ([KoaxiaTest]::GetConsoleMode($h, [ref]$mode)) {
            [void][KoaxiaTest]::SetConsoleMode($h, (($mode -band (-bnot [uint32]0x40)) -bor [uint32]0x80))
        }
    } catch { }
}

function Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color }

# Nothing that names the player or a folder of theirs: a reason from Windows or ONNX Runtime can hold a path. Folders
# go, the file's own name stays, and so does the rest of the reason.
function Hide-Private([string]$Text) {
    $Text = $Text -replace '(?i)(?:\b[a-z]:|\\)[\\/](?:[^\\/"''<>|\r\n:]+[\\/])*', ''
    $Text = $Text -replace '(?i)hostname=\S*', 'hostname=<name>'   # ONNX Runtime puts it in every CUDA failure
    foreach ($name in @($env:USERNAME, $env:COMPUTERNAME, $env:USERDOMAIN, (Split-Path "$env:USERPROFILE" -Leaf))) {
        if ("$name".Length -ge 3) { $Text = $Text -replace ('(?i)(?<![a-z0-9])' + [regex]::Escape($name) + '(?![a-z0-9])'), '<name>' }
    }
    return (($Text -replace '\s+', ' ').Trim())
}

function Get-Number($Value, [int]$Digits = 3) {
    if ($null -eq $Value) { return $null }
    return [Math]::Round([double]$Value, $Digits)
}

# As NumPy's percentile, and as sovits-say's own.
function Get-Part($Values, [double]$Part) {
    $v = @($Values | Where-Object { $null -ne $_ } | ForEach-Object { [double]$_ } | Sort-Object)
    if ($v.Count -eq 0) { return $null }
    $place = $Part * ($v.Count - 1)
    $low = [int][Math]::Floor($place); $high = [int][Math]::Ceiling($place)
    return $v[$low] + ($v[$high] - $v[$low]) * ($place - $low)
}

# How busy the graphics card is, over about two seconds: how hard the game works it. NVIDIA only; else not known.
function Get-CardBusy {
    $smi = Join-Path $env:SystemRoot 'System32\nvidia-smi.exe'
    if (-not (Test-Path -LiteralPath $smi)) { return $null }
    try {
        $seen = foreach ($i in 1..4) {
            $line = & $smi --query-gpu=utilization.gpu --format=csv,noheader,nounits 2>$null | Select-Object -First 1
            if ("$line" -match '^\s*(\d+)\s*$') { [int]$Matches[1] }
            Start-Sleep -Milliseconds 400
        }
        return (Get-Number (Get-Part @($seen) 0.5) 0)
    } catch { return $null }
}

# The CUDA files of the installed kit's own PyTorch: the folder, or why there is none.
function Find-CudaFiles {
    $dir = $null
    foreach ($key in 'HKLM:\SOFTWARE\KafkaTTS', 'HKCU:\SOFTWARE\KafkaTTS') {
        $dir = (Get-ItemProperty -LiteralPath $key -Name 'InstallDir' -ErrorAction SilentlyContinue).InstallDir
        if ($dir) { break }
    }
    if (-not $dir) { return @{ Why = 'Koaxia TTS is not installed, so its CUDA files are not here' } }
    $lib = Join-Path "$dir" 'venv\Lib\site-packages\torch\lib'
    $missing = @('cudart64_12.dll', 'cublas64_12.dll', 'cublasLt64_12.dll', 'cufft64_11.dll', 'cudnn64_9.dll' |
        Where-Object { -not (Test-Path -LiteralPath (Join-Path $lib $_)) })
    if ($missing.Count) { return @{ Why = "the installed Koaxia TTS has no $($missing -join ', ')" } }
    return @{ Lib = $lib }
}

$cuda = Find-CudaFiles
$ways = @(
    @{ Id = 'directml'; Name = 'Graphics card (DirectML)'; Runtime = 'directml'; Options = '--provider directml' }
    @{ Id = 'cuda'; Name = 'Graphics card (CUDA)'; Runtime = 'cuda'; Options = '--provider cuda' }
    @{ Id = 'cpu'; Name = 'Processor (small model)'; Runtime = 'directml'; Options = '--provider cpu --int8' }
)

# Runs one way for at most $Seconds and returns what goes into the report.
function Measure-Way($Way, [string]$State, [int]$Seconds, [int]$LeftAfter) {
    $out = [ordered]@{ state = $State; way = $Way.Id; card_busy_before = $null; error = $null }
    if ($Way.Id -eq 'cuda' -and -not $cuda.Lib) { $out.error = "not tried: $($cuda.Why)"; return $out }
    if ($State -ne 'idle') {
        $before = @($runs | Where-Object { $_.state -eq 'idle' -and $_.way -eq $Way.Id })[0]
        if ($null -eq $before.cost -and $before.error) { $out.error = 'not tried: it did not work with nothing else running'; return $out }
        if ($null -eq $before.cost -or $before.cost -gt $tooSlow) { $out.error = 'not tried: too slow with nothing else running'; return $out }
    }
    $out.card_busy_before = Get-CardBusy
    $json = Join-Path $here 'work.json'
    if (Test-Path -LiteralPath $json) { Remove-Item -LiteralPath $json }
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = Join-Path $here 'sovits-say.exe'
    $info.Arguments = '--model "{0}" --runtime "{1}" {2} --seed 1234 --bench {3} --for {4} --json "{5}" --lines "{6}"' -f `
        (Join-Path $here 'voice'), (Join-Path $here "$($Way.Runtime)\onnxruntime.dll"), $Way.Options, $takes, $Seconds, $json,
        (Join-Path $here 'lines.txt')
    if ($State -eq 'idle') { $info.Arguments += ' --out "{0}"' -f (Join-Path $here "takes\$($Way.Id)") }
    $info.WorkingDirectory = $here
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardError = $true
    if ($Way.Id -eq 'cuda') { $info.EnvironmentVariables['PATH'] = "$($cuda.Lib);$env:PATH" }
    try {
        $process = [System.Diagnostics.Process]::Start($info)
    } catch {
        $out.error = Hide-Private "Windows did not start sovits-say.exe: $($_.Exception.Message)"
        return $out
    }
    $said = $process.StandardError.ReadToEndAsync()
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $own = $null
    while (-not $process.WaitForExit(1000)) {
        # Windows has an older DirectML.dll of its own: whether the bundle's is the one in use.
        if ($null -eq $own -and $Way.Runtime -eq 'directml') {
            try {
                $dll = @($process.Modules | Where-Object { $_.ModuleName -ieq 'DirectML.dll' })[0]
                if ($dll) { $own = $dll.FileName.StartsWith($here, [StringComparison]::OrdinalIgnoreCase) }
            } catch { }
        }
        $here_left = [Math]::Max(0, $Seconds + $loadSeconds - $clock.Elapsed.TotalSeconds)
        if ($attended) {
            $left = [Math]::Ceiling(($here_left + $LeftAfter) / 60)
            Write-Host ("`r  {0}: measuring, about {1} min left in this part   " -f $Way.Name, $left) -NoNewline -ForegroundColor Gray
        }
        if ($clock.Elapsed.TotalSeconds -gt $Seconds + $hangSeconds) {
            $process.Kill()
            $process.WaitForExit()
            $out.error = 'it did not come back, and was ended'
            break
        }
    }
    if ($attended) { Write-Host ("`r" + (' ' * 78) + "`r") -NoNewline }
    $report = $null
    if (Test-Path -LiteralPath $json) {
        try { $report = Get-Content -LiteralPath $json -Raw -Encoding UTF8 | ConvertFrom-Json } catch { $report = $null }
        Remove-Item -LiteralPath $json
    }
    if ($null -eq $report) {
        if (-not $out.error) {
            $last = @("$($said.Result)" -split "`r?`n" | Where-Object { $_.Trim() }) | Select-Object -Last 2
            $out.error = Hide-Private ("it ended with code 0x{0:X8} and no report. {1}" -f $process.ExitCode, ($last -join ' '))
        }
        return $out
    }
    if ($report.error) { $out.error = Hide-Private $report.error }
    $out.device = $report.device
    $out.card = $report.card
    $out.driver = $report.driver
    $out.card_memory_mb = $report.card_memory_mb
    $out.onnx_runtime = $report.runtime_version
    $out.load_s = Get-Number ($report.load_ms / 1000) 2
    $out.first_line_after_load_s = Get-Number $report.first_line_after_load_s 2
    $out.out_of_time = $report.out_of_time
    $out.own_directml = $own
    $out.peak_card_mb = Get-Number $report.peak_card_mb 0
    $out.peak_memory_mb = Get-Number $report.peak_rss_mb 0
    # Without one measured take, what the first round took: slow is an answer too.
    $all = $report.all
    if (-not $all.takes -and $report.warm_up.takes) { $all = $report.warm_up; $out.first_round_only = $true }
    if ($all.takes) {
        $out.takes = $all.takes
        if (-not $out.first_round_only) { $out.cost = Get-Number $all.cost_per_second_overall }
        $out.token_ms = @((Get-Number $all.token_ms.median 1), (Get-Number $all.token_ms.p95 1))
        $out.start_ms = @((Get-Number $all.start_of_line_ms.median 0), (Get-Number $all.start_of_line_ms.p95 0))
        $out.decoder_ms = @((Get-Number $all.decoder_ms.median 0), (Get-Number $all.decoder_ms.p95 0))
        $out.decoder_per_second = Get-Number $all.decoder_per_second
    }
    if ($report.unfinished) {
        $u = $report.unfinished
        $out.unfinished = [ordered]@{ line = $u.line; after_s = Get-Number $u.after_s 1; tokens = $u.tokens
            token_ms = @((Get-Number $u.token_ms.median 1), (Get-Number $u.token_ms.p95 1)); start_ms = Get-Number $u.start_of_line_ms 0 }
    }
    if ($null -eq $out.cost -and $report.warm_up.takes) { $out.warm_up_cost = Get-Number $report.warm_up.cost_per_second_overall }
    # The listening line is the last one; the others are ordinary sentences.
    $lines = @($report.lines | Where-Object { $_ })
    $ordinary = @($lines | Select-Object -First 5 | ForEach-Object { $_.first_audio_all_s })
    $out.ordinary_first_sound_s = @((Get-Number (Get-Part $ordinary 0.5) 2), (Get-Number (Get-Part $ordinary 0.95) 2), (Get-Number (Get-Part $ordinary 1.0) 2), $ordinary.Count)
    if ($lines.Count -gt 5) {
        $long = @($lines[5].first_audio_all_s)
        $out.long_line_first_sound_s = @((Get-Number (Get-Part $long 0.5) 2), (Get-Number (Get-Part $long 1.0) 2), $long.Count)
    }
    $out.lines = @($lines | ForEach-Object {
        [ordered]@{ takes = $_.runs; warm_up = Get-Number $_.warm_up_first_audio_s 2; first_sound = Get-Number $_.first_audio_s 2
            all = Get-Number $_.total_s 2; cost = Get-Number $_.rtf; speech = Get-Number $_.levels.seconds 1 }
    })
    return $out
}

function Write-Result($Run) {
    $name = @($ways | Where-Object { $_.Id -eq $Run.way })[0].Name
    if ($null -ne $Run.cost) {
        $text = '  {0}: first sound after {1} s, and {2} s of work for a second of speech' -f $name, $Run.ordinary_first_sound_s[0], $Run.cost
        Say $text 'Green'
        if ($Run.error) { Say "    then it stopped: $($Run.error)" 'Yellow' }
    } elseif ($Run.error) {
        Say "  ${name}: $($Run.error)" 'Yellow'
    } else {
        Say "  ${name}: too slow, $(Get-Slow $Run)" 'Yellow'
    }
}

# How slow a way was that measured no line in its time.
function Get-Slow($Run) {
    if ($null -ne $Run.warm_up_cost) { return "$($Run.warm_up_cost) s of work for a second of speech, $($Run.token_ms[0]) ms a token" }
    if ($Run.unfinished) { return "no line in its time: $($Run.unfinished.tokens) tokens, $($Run.unfinished.token_ms[0]) ms each" }
    return 'not even one token'
}

function Measure-State([string]$State, [int]$Seconds) {
    $i = 0
    foreach ($way in $ways) {
        $i++
        $time = if ($attended -and $State -ne 'idle' -and $way.Id -eq 'cpu') { [int]($Seconds / 2) } else { $Seconds }
        $run = Measure-Way $way $State $time (($ways.Count - $i) * ($Seconds + $loadSeconds))
        [void]$runs.Add($run)
        Write-Result $run
        Save-Report
    }
}

# Whether Koaxia TTS is on: its app, or only its voice server, which would keep a voice on the graphics card.
function Test-Koaxia {
    if (Test-Running '^(Koaxia TTS|true_kafka_tts)$') { return $true }
    $client = New-Object System.Net.Sockets.TcpClient
    try { return ($client.BeginConnect('127.0.0.1', 41729, $null, $null).AsyncWaitHandle.WaitOne(500) -and $client.Connected) }
    catch { return $false }
    finally { $client.Close() }
}

function Wait-Koaxia {
    Wait-Until 'Koaxia TTS' '  Please quit Koaxia TTS: right-click its icon by the clock, then Quit (no icon? Start it first). The test goes on by itself.' {
        -not (Test-Koaxia)
    }
}

function Test-Running([string]$Pattern) {
    return (@(Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.ProcessName -match $Pattern }).Count -gt 0)
}

# Waits until it is so, at most five minutes, and says in the report when it never was.
function Wait-Until([string]$What, [string]$Ask, [scriptblock]$Is) {
    if (-not $attended -or (& $Is)) { return }
    Say $Ask 'Cyan'
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    while (-not (& $Is)) {
        if ($clock.Elapsed.TotalMinutes -gt 5) { [void]$notes.Add("$What was still running"); Say '  Going on without that.' 'Yellow'; return }
        Start-Sleep -Seconds 2
    }
    Say '  Thank you.'
}

function Invoke-Sound {
    if (-not $attended) { return }
    foreach ($i in 1..3) { [System.Media.SystemSounds]::Exclamation.Play(); Start-Sleep -Milliseconds 700 }
}

function Measure-Game([string]$State, [string]$Title, [string[]]$Ask) {
    Say ''
    Say $Title 'White'
    if ($attended) {
        foreach ($line in $Ask) { Say $line 'Cyan' }
        while ($true) {
            # Not an Enter that was pressed earlier.
            try { $Host.UI.RawUI.FlushInputBuffer() } catch { }
            $answer = Read-Host '  Press Enter to begin (or type s and Enter to leave this part out)'
            if ("$answer".Trim() -ieq 's') { [void]$notes.Add("$State was left out"); return }
            if (Test-Running $game) { break }
            Say '  World of Warcraft is not running yet. Start it and go into the world, then come back here.' 'Yellow'
        }
        Wait-Koaxia
        Say '  Back to the game now: it begins in 20 seconds. Three sounds tell you when it is done.' 'White'
        Start-Sleep -Seconds 20
    }
    Measure-State $State $gameSeconds
    if ($attended -and -not (Test-Running $game)) { [void]$notes.Add("${State}: World of Warcraft was closed before the end") }
    Invoke-Sound
}

function Save-Report {
    $first = @($runs | Where-Object { $_.card })[0]
    $version = [Environment]::OSVersion.Version
    $text = New-Object System.Collections.ArrayList
    [void]$text.Add('Koaxia speed test')
    [void]$text.Add("Test made from: $((Get-Content -LiteralPath (Join-Path $here 'made-from.txt') -TotalCount 1).Trim())")
    [void]$text.Add("Windows: $($version.Major).$($version.Minor).$($version.Build)")
    [void]$text.Add("Card: $(if ($first) { "$($first.card), driver $($first.driver), $($first.card_memory_mb) MB" } else { 'none was used' })")
    foreach ($note in $notes) { [void]$text.Add("Note: $note") }
    [void]$text.Add('')
    [void]$text.Add('First sound: ordinary sentences, the middle, 95 of 100 and the slowest, then the long line. Work: seconds for a second of speech (lower is better).')
    foreach ($r in $runs) {
        $what = '{0}, {1}' -f $r.state, $r.way
        if ($null -ne $r.cost) {
            $what += ': first sound {0} / {1} / {2} s of {3}, long line {4} s, work {5}, card memory {6} MB, takes {7}' -f `
                $r.ordinary_first_sound_s[0], $r.ordinary_first_sound_s[1], $r.ordinary_first_sound_s[2], $r.ordinary_first_sound_s[3], $(if ($r.long_line_first_sound_s) { $r.long_line_first_sound_s[0] } else { '-' }),
                $r.cost, $r.peak_card_mb, $r.takes
        }
        elseif (-not $r.error) { $what += ": too slow, $(Get-Slow $r), card memory $($r.peak_card_mb) MB" }
        if ($r.error) { $what += ": $($r.error)" }
        [void]$text.Add($what)
    }
    [void]$text.Add('')
    [void]$text.Add('--- numbers ---')
    foreach ($r in $runs) { [void]$text.Add((ConvertTo-Json -InputObject $r -Compress -Depth 6)) }
    [System.IO.File]::WriteAllLines((Join-Path $here 'report.txt'), [string[]]$text)
}

Set-Quiet
try { $Host.UI.RawUI.WindowTitle = 'Koaxia speed test' } catch { }
Say ''
Say 'Koaxia speed test' 'White'
Say 'It measures how fast Kafka''s new voice is on this PC. It takes about 15 minutes: 6 on its own,'
Say 'then twice 5 while you play. You will not hear her. It installs nothing and changes no setting.'

# Every file the bundle was made with, whole: better now than after ten minutes.
$bad = @(Get-Content -LiteralPath (Join-Path $here 'files.txt') | Where-Object { $_.Trim() } | ForEach-Object {
    $size, $name = $_ -split ' ', 2
    $file = Get-Item -LiteralPath (Join-Path $here $name) -ErrorAction SilentlyContinue
    if ($null -eq $file -or $file.Length -ne [long]$size) { $name }
})
if ($bad.Count) {
    Say ''
    Say "The download is not whole ($($bad.Count) files). Please download it again and paste the same line again." 'Red'
    exit 1
}

Say ''
Say 'Part 1 of 3: nothing else running' 'White'
Wait-Until 'World of Warcraft' '  Please close World of Warcraft. The test goes on by itself.' { -not (Test-Running $game) }
Wait-Koaxia
if ($attended) { Say '  Leave the PC alone for about 6 minutes, please. You can go and make a tea.' }
Measure-State 'idle' $idleSeconds
Invoke-Sound

Measure-Game 'game with a frame limit' 'Part 2 of 3: while you play, with a frame limit' @(
    '  1. Start World of Warcraft and go into the world. Leave Koaxia TTS off.'
    '  2. In the game: Esc, Options, Graphics. Switch "Max Foreground FPS" on, at 60.'
    '  3. Come back to this window (Alt+Tab), press Enter, go back to the game and play until you hear three sounds.'
)
Measure-Game 'game without a frame limit' 'Part 3 of 3: while you play, without a frame limit' @(
    '  1. In the game: Esc, Options, Graphics. Switch "Max Foreground FPS" off, and "Target FPS" and V-Sync too.'
    '  2. Come back to this window (Alt+Tab), press Enter, go back to the game and play until you hear three sounds.'
)

Save-Report
Say ''
Say 'Done. Thank you!' 'White'
if ($attended) {
    try { Set-Clipboard -Value (Get-Content -LiteralPath (Join-Path $here 'report.txt') -Raw); Say 'The report is copied: paste it into the chat with Ctrl+V.' 'White' } catch { }
    Say 'It is also the file report.txt in the folder that opens now. The folder "takes" has what she said, if you want to listen.'
    Say 'You can set the frame limit back and start Koaxia TTS again. To clean up, delete the folder and the download.'
    Start-Process explorer.exe -ArgumentList ('/select,"{0}"' -f (Join-Path $here 'report.txt'))
} else {
    Get-Content -LiteralPath (Join-Path $here 'report.txt')
}
