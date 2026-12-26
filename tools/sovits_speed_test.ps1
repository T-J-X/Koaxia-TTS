# How fast is Kafka's new voice (GPT-SoVITS) on this PC? The second half of the starter pack: about 20 minutes, one report.
#
# tools/sovits_pack.ps1 starts it, with the folder of the player's own voice when there is one. It measures each way to
# run the voice by name, never "auto": the graphics card through DirectML, the graphics card through CUDA (with the CUDA
# files of the installed kit's own PyTorch) and the processor. First with nothing else running, then twice while the
# player plays. It installs nothing, changes no setting, needs no administrator rights, sends nothing anywhere and writes
# only into the pack's own folder and into "Koaxia voices\Measured": the report, and what she said.
#
# The report names the graphics card, its driver and the Windows version, and nothing else about the PC. Of the voices it
# says only "public voice" and "own voice".

# Optional comparison on DirectML only. Run in a fresh process for every mode to measure peak card use separately.
param([string]$Own, [ValidateSet('off', 'padding', 'chunks', 'both')][string]$CompareDecoder = 'off')

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
. (Join-Path $here 'common.ps1')
$measured = Join-Path $env:USERPROFILE 'Koaxia voices\Measured'
$reportFile = Join-Path $measured 'report.txt'
$idleSeconds = if ($attended) { 100 } else { 45 }
$gameSeconds = if ($attended) { 100 } else { 45 }   # the processor gets half: a graphics card is the question
$listenSeconds = if ($attended) { 40 } else { 20 }   # for the voice that is there to be compared by ear
$takes = 20
$loadSeconds = 15      # allowed for a load when the time left is worked out
$hangSeconds = 150     # over its time by this much, a run is ended
$game = '^(Wow|WowT|WowB|WowClassic|WowClassicT|WowClassicB)$'
$tooSlow = 1.5         # seconds for a second of speech: not tried again beside the game
$runs = New-Object System.Collections.ArrayList
$notes = New-Object System.Collections.ArrayList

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
    @{ Id = 'directml'; Name = 'Graphics card (DirectML)'; Runtime = 'directml'; Options = '--provider directml'; Card = $true; Half = $true }
    @{ Id = 'cuda'; Name = 'Graphics card (CUDA)'; Runtime = 'cuda'; Options = '--provider cuda'; Card = $true; Half = $true }
    @{ Id = 'cpu'; Name = 'Processor (small model)'; Runtime = 'directml'; Options = '--provider cpu' }
)
# The voice that is measured beside the game comes first.
$voices = @(@{ Name = 'public voice'; Folder = Join-Path $here 'voice' })
if ($Own) { $voices = @(@{ Name = 'own voice'; Folder = $Own }) + $voices }

# A paired run uses one voice, one precision and one provider. Do not switch precision on a failed trial.
$paired = $CompareDecoder -ne 'off'
if ($paired) {
    $voices = @($voices[0])
    $modelFile = Join-Path $voices[0].Folder 'sovits-onnx.json'
    if ((Get-Content -Raw -LiteralPath $modelFile -Encoding UTF8 | ConvertFrom-Json).format -ne 3) {
        throw 'This comparison needs a format 3 voice. Export a new one and keep the old one.'
    }
    $flags = @{ padding = '--pad-decoder'; chunks = '--early'; both = '--pad-decoder --early' }
    $baseline = $ways[0]
    $trial = $baseline.Clone()
    $trial.Id = "directml-$CompareDecoder"
    $trial.Name = "Graphics card (DirectML, $CompareDecoder)"
    $trial.Options += " $($flags[$CompareDecoder])"
    $ways = @($baseline, $trial)
    # Two passes per mode, alternating which one starts each pair.
    $takes = 10
    $idleSeconds = $gameSeconds = if ($attended) { 90 } else { 45 }
    $measured = Join-Path $measured ("Decoder " + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
    $reportFile = Join-Path $measured 'report.txt'
}

# The version of the model for this way: half precision on a card, the small one on the processor, else the full one.
function Get-Options($Way, $Voice) {
    $has = { param($File) Test-Path -LiteralPath (Join-Path $Voice.Folder $File) }
    if ($Way.Card -and ($Way.Half -or -not (& $has 't2s_step.onnx')) -and (& $has 't2s_step_fp16.onnx')) { return "$($Way.Options) --fp16" }
    if (-not $Way.Card -and (& $has 't2s_int8.onnx')) { return "$($Way.Options) --int8" }
    return $Way.Options
}

# The paired idle takes keep their private comparison data beside the sound.
# Only the separate report.txt may be shared.
function Get-MeasurementFiles($Way, $Voice, [string]$State) {
    $takesIn = $null
    $json = Join-Path $here 'work.json'
    $keep = $paired -and $State -eq 'idle'
    if ($State -eq 'idle') {
        $takeName = "$($Voice.Name), $($Way.Id)"
        if ($keep) { $takeName = "$($runs.Count + 1) $takeName" }
        $takesIn = Join-Path $measured $takeName
        if ($keep) {
            if (Test-Path -LiteralPath $takesIn) { throw 'That comparison folder already exists. Start a new run.' }
            $json = Join-Path $takesIn 'report.json'
        }
    }
    return @{ TakesIn=$takesIn; Json=$json; Keep=$keep }
}

# Runs one way for at most $Seconds and returns what goes into the report.
function Measure-Way($Way, $Voice, [string]$State, [int]$Seconds, [int]$LeftAfter) {
    $options = Get-Options $Way $Voice
    $out = [ordered]@{ state = $State; way = $Way.Id; voice = $Voice.Name; options = $options; card_busy_before = $null; error = $null }
    if ($Way.Id -eq 'cuda' -and -not $cuda.Lib) { $out.error = "not tried: $($cuda.Why)"; return $out }
    if ($State -ne 'idle') {
        $before = @($runs | Where-Object { $_.state -eq 'idle' -and $_.way -eq $Way.Id -and $_.voice -eq $Voice.Name })[-1]
        if ($null -eq $before.cost -and $before.error) { $out.error = 'not tried: it did not work with nothing else running'; return $out }
        if ($null -eq $before.cost -or $before.cost -gt $tooSlow) { $out.error = 'not tried: too slow with nothing else running'; return $out }
    }
    $out.card_busy_before = Get-CardBusy
    $files = Get-MeasurementFiles $Way $Voice $State
    $json = $files.Json
    if (-not $files.Keep -and (Test-Path -LiteralPath $json)) { Remove-Item -LiteralPath $json }
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = Join-Path $here 'sovits-say.exe'
    $info.Arguments = '--model "{0}" --runtime "{1}" {2} --seed 1234 --bench {3} --for {4} --json "{5}" --lines "{6}" --until-closed' -f `
        $Voice.Folder, (Join-Path $here "$($Way.Runtime)\onnxruntime.dll"), $options, $takes, $Seconds, $json,
        (Join-Path $here 'lines.txt')
    if ($files.TakesIn) { $info.Arguments += ' --out "{0}"' -f $files.TakesIn }
    $info.WorkingDirectory = $here
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardInput = $true   # it ends with this window, and the program with it
    $info.RedirectStandardError = $true
    $info.StandardErrorEncoding = New-Object System.Text.UTF8Encoding $false   # what sovits-say writes
    if ($Way.Id -eq 'cuda') { $info.EnvironmentVariables['PATH'] = "$($cuda.Lib);$env:PATH" }
    try {
        $process = [System.Diagnostics.Process]::Start($info)
    } catch {
        $out.error = Hide-Private "Windows did not start sovits-say.exe: $($_.Exception.Message)"
        return $out
    }
    $said = $process.StandardError.ReadToEndAsync()
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $ours = $null
    while (-not $process.WaitForExit(1000)) {
        # Windows has an older DirectML.dll of its own: whether the bundle's is the one in use.
        if ($null -eq $ours -and $Way.Runtime -eq 'directml') {
            try {
                $dll = @($process.Modules | Where-Object { $_.ModuleName -ieq 'DirectML.dll' })[0]
                if ($dll) { $ours = $dll.FileName.StartsWith($here, [StringComparison]::OrdinalIgnoreCase) }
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
        if (-not $files.Keep) { Remove-Item -LiteralPath $json }
    }
    if ($null -eq $report) {
        if (-not $out.error) {
            $last = @("$($said.Result)" -split "`r?`n" | Where-Object { $_.Trim() }) | Select-Object -Last 2
            $out.error = Hide-Private ("it ended with code 0x{0:X8} and no report. {1}" -f $process.ExitCode, ($last -join ' '))
        }
        return $out
    }
    if ($report.error) { $out.error = Hide-Private $report.error }
    $out.decoder_format = $report.decoder_format
    $out.padding = $report.padded_decoder
    $out.chunks = $report.early
    $out.fp16 = $report.fp16
    if ($paired -and -not $out.error -and ($report.decoder_format -ne 3 -or
        $report.padded_decoder -ne ($options -match '--pad-decoder') -or $report.early -ne ($options -match '--early') -or
        $report.fp16 -ne ($options -match '--fp16') -or $report.device -ne 'DirectML')) {
        $out.error = 'The device, precision or decoder settings differ from the requested run.'
    }
    $out.device = $report.device
    $out.card = $report.card
    $out.driver = $report.driver
    $out.card_memory_mb = $report.card_memory_mb
    $out.onnx_runtime = $report.runtime_version
    $out.load_s = Get-Number ($report.load_ms / 1000) 2
    $out.first_line_after_load_s = Get-Number $report.first_line_after_load_s 2
    $out.out_of_time = $report.out_of_time
    $out.own_directml = $ours
    $out.peak_card_mb = Get-Number $report.peak_card_mb 0
    $out.peak_card_mb_scope = $report.peak_card_mb_scope
    $out.peak_memory_mb = Get-Number $report.peak_rss_mb 0
    # Without one measured take, what the first round took: slow is an answer too.
    $all = $report.all
    if (-not $all.takes -and $report.warm_up.takes) { $all = $report.warm_up; $out.first_round_only = $true }
    if ($all.takes) {
        $out.takes = $all.takes
        if (-not $out.first_round_only) { $out.cost = Get-Number $all.cost_per_second_overall }
        $out.extra_buffer_s = @((Get-Number $all.extra_buffer_s.median), (Get-Number $all.extra_buffer_s.p95))
        $out.continuous_start_s = @((Get-Number $all.continuous_start_s.median), (Get-Number $all.continuous_start_s.p95))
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
        [ordered]@{ warm_up_handoffs = @($_.joins_s | Where-Object { $null -ne $_ }).Count
            handoffs_per_run = @($_.handoffs_per_run | Where-Object { $null -ne $_ })
            early_pieces_per_run = @($_.early_pieces_per_run | Where-Object { $null -ne $_ })
            takes = $_.runs; warm_up = Get-Number $_.warm_up_first_audio_s 2; first_sound = Get-Number $_.first_audio_s 2
            continuous_start = Get-Number $_.continuous_start_s; buffer_p95 = Get-Number (Get-Part $_.extra_buffer_s 0.95)
            all = Get-Number $_.total_s 2; cost = Get-Number $_.rtf; speech = Get-Number $_.levels.seconds 1 }
    })
    return $out
}

function Write-Result($Run) {
    $name = "$(@($ways | Where-Object { $_.Id -eq $Run.way })[0].Name), $($Run.voice)"
    if ($paired -and $Run.error) { Say "  ${name}: $($Run.error)" 'Yellow'; return }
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
    # Every voice with nothing else running, only the first beside the game.
    $jobs = @(foreach ($voice in $voices) {
        foreach ($way in $ways) {
            $time = if ($voice -ne $voices[0]) { $listenSeconds } elseif ($attended -and $State -ne 'idle' -and -not $way.Card) { [int]($Seconds / 2) } else { $Seconds }
            if ($State -eq 'idle' -or $voice -eq $voices[0]) { @{ Way = $way; Voice = $voice; Time = $time } }
        }
    })
    if ($paired) { $jobs = @($jobs[0], $jobs[1], $jobs[1].Clone(), $jobs[0].Clone()) }
    foreach ($job in $jobs) {
        $at = [array]::IndexOf($jobs, $job)
        $left = 0
        foreach ($next in @($jobs | Select-Object -Skip ($at + 1))) { $left += $next.Time + $loadSeconds }
        $run = Measure-Way $job.Way $job.Voice $State $job.Time $left
        [void]$runs.Add($run)
        Write-Result $run
        # A card that gives nonsense in half precision may still do in full, where the folder has it.
        if (-not $paired -and $State -eq 'idle' -and $run.device -and $run.error -and $run.options -match '--fp16' -and (Test-Path -LiteralPath (Join-Path $job.Voice.Folder 't2s_step.onnx'))) {
            $job.Way.Half = $false
            $run = Measure-Way $job.Way $job.Voice $State $job.Time $left
            [void]$runs.Add($run)
            Write-Result $run
        }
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

# Whatever came up while it measured took its share of the card: the numbers are then too slow.
function Add-Disturbed([string]$State) {
    if (Test-Koaxia) { [void]$notes.Add("${State}: Koaxia TTS was on at the end"); Say '  Koaxia TTS came on while it measured, so these numbers may be too slow.' 'Yellow' }
    if ($State -eq 'idle' -and (Test-Running $game)) { [void]$notes.Add("${State}: World of Warcraft was on at the end"); Say '  The game came on while it measured, so these numbers may be too slow.' 'Yellow' }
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
    Add-Disturbed $State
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
    if ($Own -and (Test-Path -LiteralPath (Join-Path $Own 'left-out.txt'))) {
        foreach ($line in @(Get-Content -LiteralPath (Join-Path $Own 'left-out.txt') -Encoding UTF8 | Where-Object { $_ })) { [void]$text.Add("Own voice, a smaller version left out: $line") }
    }
    [void]$text.Add('')
    if ($paired) {
        [void]$text.Add("DirectML comparison: whole, $CompareDecoder, $CompareDecoder, whole. Each run targets ten measured takes per line.")
        [void]$text.Add('Check all six take counts per run. An error, missing VRAM or an incomplete set leaves the verdict open.')
    }
    [void]$text.Add('First sound: ordinary sentences, the middle, 95 of 100 and the slowest, then the long line. Work: seconds for a second of speech (lower is better).')
    foreach ($r in $runs) {
        $what = '{0}, {1}, {2}' -f $r.state, $r.voice, $r.way
        if ($null -ne $r.cost) {
            $what += ': first sound {0} / {1} / {2} s of {3}, long line {4} s, work {5}, card memory {6} MB, takes {7}' -f `
                $r.ordinary_first_sound_s[0], $r.ordinary_first_sound_s[1], $r.ordinary_first_sound_s[2], $r.ordinary_first_sound_s[3], $(if ($r.long_line_first_sound_s) { $r.long_line_first_sound_s[0] } else { '-' }),
                $r.cost, $r.peak_card_mb, $r.takes
            if ($paired -and $null -ne $r.continuous_start_s[1]) {
                $what += ", continuous start p95 $($r.continuous_start_s[1]) s, extra wait p95 $($r.extra_buffer_s[1]) s"
            }
        }
        elseif (-not $r.error) { $what += ": too slow, $(Get-Slow $r), card memory $($r.peak_card_mb) MB" }
        if ($r.error) { $what += ": $($r.error)" }
        [void]$text.Add($what)
    }
    [void]$text.Add('')
    [void]$text.Add('--- numbers ---')
    foreach ($r in $runs) { [void]$text.Add((ConvertTo-Json -InputObject $r -Compress -Depth 6)) }
    [System.IO.File]::WriteAllLines($reportFile, [string[]]$text)
}

# One that an earlier window left behind would be measured beside.
Get-Process -Name 'sovits-say' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq (Join-Path $here 'sovits-say.exe') } | ForEach-Object {
    Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
    [void]$_.WaitForExit(5000)
}
[void](New-Item -ItemType Directory -Force -Path $measured)
if (Test-Path -LiteralPath $reportFile) { Move-Item -LiteralPath $reportFile -Destination (Join-Path $measured "report before $(Get-Date -Format 'dd.MM HH.mm.ss').txt") }
Say ''
Say 'How fast is the voice on this PC?' 'White'
if ($paired) { Say "About 21 minutes. Comparing whole sentences with $CompareDecoder on DirectML, twice each per part." }
else { Say "About $(if ($Own) { 20 } else { 17 }) minutes: $(if ($Own) { 9 } else { 6 }) on its own, then twice 5 while you play. You will not hear her." }
Say 'It installs nothing and changes no setting.'
Say ''
Say 'Part 1 of 3: nothing else running' 'White'
Wait-Until 'World of Warcraft' '  Please close World of Warcraft. The test goes on by itself.' { -not (Test-Running $game) }
Wait-Koaxia
if ($attended -and -not $paired) { Say "  Leave the PC alone for about $(if ($Own) { 9 } else { 6 }) minutes, please. You can go and make a tea." }
Measure-State 'idle' $idleSeconds
Add-Disturbed 'idle'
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
    try { Set-Clipboard -Value (Get-Content -LiteralPath $reportFile -Raw -Encoding UTF8); Say 'The report is copied: paste it into the chat with Ctrl+V.' 'White' } catch { }
    Say 'It is also the file report.txt in the folder that opens now. What she said is beside it.'
    Say 'You can set the frame limit back and start Koaxia TTS again.'
    Start-Process explorer.exe -ArgumentList ('/select,"{0}"' -f $reportFile)
} else {
    Get-Content -LiteralPath $reportFile -Encoding UTF8
}
