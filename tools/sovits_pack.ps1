# The starter pack for Kafka's new voice (GPT-SoVITS v2 Pro or v2 Pro Plus): puts the player's own trained voice into the form that
# Koaxia TTS will speak with, says the same lines with it and with the public voice, and measures how fast this PC is.
#
# tools/sovits_bundle.py packs this file as start.ps1; docs/R6_SOVITS_ONNX.md says how to get the pack. The voice is
# made by tools/export_sovits_onnx.py, with the pack's own Python: of GPT-SoVITS's folder only the two weight files that
# the player picks are read, and nothing in it is run or changed. The voices go to "Koaxia voices" in the player's own
# folder, outside Koaxia TTS, together with the choices, so that another epoch, or a newer pack, is one key.
#
# Nothing is sent anywhere.

$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
. (Join-Path $here 'common.ps1')
$voicesFolder = Join-Path $env:USERPROFILE 'Koaxia voices'
$choicesFile = Join-Path $voicesFolder 'choices.json'
$listen = Join-Path $voicesFolder 'Listen'
# What an export writes, in this order: how far it is.
$steps = 'voice.json', 't2s.onnx', 't2s_start.onnx', 't2s_step.onnx', 'vits_latent.onnx', 'vits_sound.onnx', 't2s_start_fp16.onnx', 't2s_step_fp16.onnx', 'vits_latent_fp16.onnx', 'vits_sound_fp16.onnx', 't2s_int8.onnx'
$stepNames = 'reading your files', 'the GPT', 'the first token', 'the next tokens', 'the speech frames', 'the sound', 'the first token on a card', 'the next tokens on a card', 'the speech frames on a card', 'the sound on a card', 'the smaller GPT', 'checking it against the original'
$answers = New-Object System.Collections.Queue
if (-not $attended) { foreach ($a in (Get-Content -LiteralPath $env:KOAXIA_ANSWERS -Raw -Encoding UTF8 | ConvertFrom-Json)) { $answers.Enqueue($a) } }

function Get-Answer([string]$To) {
    if ($answers.Count -eq 0) { throw "nobody is here to answer: $To" }
    $answer = $answers.Dequeue()
    Write-Host "  $To -> $answer"
    return $answer
}

function Ask-Line([string]$Prompt) {
    if (-not $attended) { return "$(Get-Answer $Prompt)".Trim() }
    try { $Host.UI.RawUI.FlushInputBuffer() } catch { }   # not a key that was pressed earlier
    return "$(Read-Host "  $Prompt")".Trim()
}

# Windows' own windows to pick a folder or files. Empty when the player closes it.
function Show-Picker($Dialog) {
    $owner = New-Object System.Windows.Forms.Form -Property @{ TopMost = $true; ShowInTaskbar = $false; Opacity = 0; StartPosition = 'CenterScreen'; Width = 1; Height = 1 }
    $owner.Show()
    try { return ($Dialog.ShowDialog($owner) -eq [System.Windows.Forms.DialogResult]::OK) } finally { $owner.Close(); $owner.Dispose(); $Dialog.Dispose() }
}

function Ask-Folder([string]$Title, [string]$Start) {
    if (-not $attended) { return (Get-Answer $Title) }
    Add-Type -AssemblyName System.Windows.Forms
    $dialog = New-Object System.Windows.Forms.FolderBrowserDialog -Property @{ Description = $Title; ShowNewFolderButton = $false }
    if ($Start) { $dialog.SelectedPath = $Start }
    if (Show-Picker $dialog) { return $dialog.SelectedPath }
    return ''
}

function Ask-Files([string]$Title, [string]$Filter, [switch]$Many) {
    if (-not $attended) { return @(Get-Answer $Title | Where-Object { $_ }) }
    Add-Type -AssemblyName System.Windows.Forms
    $dialog = New-Object System.Windows.Forms.OpenFileDialog -Property @{ Title = $Title; Multiselect = [bool]$Many; Filter = $Filter }
    if (Show-Picker $dialog) { return @($dialog.FileNames) }
    return @()
}

$sound = 'Sound (*.wav;*.flac;*.mp3;*.ogg)|*.wav;*.flac;*.mp3;*.ogg'

# The epochs in a weight folder: GPT-SoVITS names them <name>-e15.ckpt and <name>_e8_s320.pth.
function Get-Epochs([string]$Folder, [string]$Pattern, [string]$Version) {
    if (-not (Test-Path -LiteralPath $Folder)) { return @() }
    return @(Get-ChildItem -LiteralPath $Folder -File | Where-Object { $_.Name -match $Pattern } | ForEach-Object {
        [void]($_.Name -match $Pattern)
        [pscustomobject]@{ Name = $Matches[1]; Epoch = [int]$Matches[2]; Version = $Version; File = $_.FullName; Date = $_.LastWriteTime }
    })
}

# Those of v2 Pro and of v2 Pro Plus, which GPT-SoVITS keeps in a folder each; the newest first.
function Get-Weights([string]$Place, [string]$Kind, [string]$Pattern) {
    $found = @(Get-Epochs (Join-Path $Place "${Kind}_weights_v2Pro") $Pattern 'v2 Pro') +
        @(Get-Epochs (Join-Path $Place "${Kind}_weights_v2ProPlus") $Pattern 'v2 Pro Plus')
    return @($found | Sort-Object @{ e = 'Date'; Descending = $true })
}

$gptPattern = '^(.+?)-e(\d+)\.ckpt$'
$sovitsPattern = '^(.+?)_e(\d+)_s\d+(?:_l\d+)?\.pth$'

# The weights in the folder that was picked, in the one around it, or in one inside it (the Windows package
# unpacks into a second folder).
function Find-Weights([string]$Folder) {
    $places = @($Folder; Split-Path $Folder -Parent; Get-ChildItem -LiteralPath $Folder -Directory -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName })
    foreach ($place in $places | Where-Object { $_ }) {
        $gpt = @(Get-Weights $place 'GPT' $gptPattern)
        $sovits = @(Get-Weights $place 'SoVITS' $sovitsPattern)
        if ($gpt.Count -and $sovits.Count) { return @{ Folder = $place; Gpt = $gpt; Sovits = $sovits } }
    }
    return $null
}

function Ask-Epoch([string]$What, $Found) {
    if ($Found.Count -eq 1) { Say "  ${What}: epoch $($Found[0].Epoch) of $($Found[0].Name), $($Found[0].Version) (the only one there)"; return $Found[0] }
    Say "  ${What}:" 'White'
    for ($i = 0; $i -lt $Found.Count; $i++) { Say ('    {0,2}  epoch {1,-3} of {2}, {3}, made {4:d MMM HH:mm}' -f ($i + 1), $Found[$i].Epoch, $Found[$i].Name, $Found[$i].Version, $Found[$i].Date) }
    while ($true) {
        $n = 0
        $answer = Ask-Line "Which one? Its number at the left, 1 to $($Found.Count)"
        if ([int]::TryParse($answer, [ref]$n) -and $n -ge 1 -and $n -le $Found.Count) { return $Found[$n - 1] }
    }
}

# The two weight files: from the lists of a GPT-SoVITS folder ($Known is the last one), or picked one by one wherever
# they are now. Nothing when the player goes back.
function Ask-Weights([string]$Known) {
    while ($true) {
        Say '  Where are the two files of your training, a .ckpt (GPT) and a .pth (SoVITS)?' 'Cyan'
        Say '    1  Where GPT-SoVITS put them: I pick the epochs from a list'
        Say '    2  Somewhere else, or renamed: I pick the two files myself'
        $answer = Ask-Line '1 or 2 and Enter, or only Enter to go back'
        if ($answer -eq '') { return $null }
        if ($answer -eq '1') {
            $found = $null
            if ($Known -and (Test-Path -LiteralPath $Known)) { $found = Find-Weights $Known }
            if (-not $found) {
                Say '  Pick your GPT-SoVITS folder in the window that opens (the one with the GPT_weights and SoVITS_weights folders in it).' 'Cyan'
                $folder = Ask-Folder 'Your GPT-SoVITS folder' ''
                if (-not $folder) { continue }
                $found = Find-Weights $folder
            }
            if ($found) { return @{ Install = $found.Folder; Gpt = (Ask-Epoch 'GPT' $found.Gpt).File; Sovits = (Ask-Epoch 'SoVITS' $found.Sovits).File } }
            Say '  There are no trained v2 Pro or v2 Pro Plus weights in it (a .ckpt in GPT_weights_v2Pro or GPT_weights_v2ProPlus, and a .pth in SoVITS_weights_v2Pro or SoVITS_weights_v2ProPlus). If your files are somewhere else, take 2.' 'Yellow'
        }
        elseif ($answer -eq '2') {
            Say '  Pick the GPT file in the window that opens (.ckpt), then the SoVITS file in the next one (.pth).' 'Cyan'
            $gpt = @(Ask-Files 'The GPT file (.ckpt)' 'GPT weights (*.ckpt)|*.ckpt')[0]
            if (-not $gpt) { continue }
            $sovits = @(Ask-Files 'The SoVITS file (.pth)' 'SoVITS weights (*.pth)|*.pth')[0]
            if ($sovits) { return @{ Install = $Known; Gpt = $gpt; Sovits = $sovits } }
        }
    }
}

function Ask-Voice {
    Say '  Use the original recordings. A 24 kHz clip is fine. Raising its sample rate cannot restore detail.'
    Say '  Your main clip: 3 to 10 seconds of her, clean, the one you use as the reference in GPT-SoVITS.' 'Cyan'
    $clip = @(Ask-Files 'The main clip, 3 to 10 seconds' $sound)[0]
    if (-not $clip) { return $null }
    $words = ''
    while (-not $words) { $words = Ask-Line 'Type exactly what she says in it, then Enter' }
    Say '  Ten to fifteen more clips of her, each under a minute, as she normally sounds, lively ones too: the sound of the voice, and how lively it is, is taken from these alone, as in GPT-SoVITS''s own window (hold Ctrl to pick several; close the window for none, and it is taken from the main clip).' 'Cyan'
    return @{ Clip = $clip; Words = $words; Extra = @(Ask-Files 'Ten to fifteen more clips' $sound -Many) }
}

function Read-Choices {
    if (-not (Test-Path -LiteralPath $choicesFile)) { return @() }
    try { return @(Get-Content -LiteralPath $choicesFile -Raw -Encoding UTF8 | ConvertFrom-Json | ForEach-Object { $_ }) } catch { return @() }
}

function Save-Choices($Made) {
    [System.IO.File]::WriteAllText($choicesFile, (ConvertTo-Json -InputObject @($Made) -Depth 4))
}

function Test-Voice([string]$Name) {
    return ($Name -and (Test-Path -LiteralPath (Join-Path (Join-Path $voicesFolder $Name) 'sovits-onnx.json')))
}

# The voice that the menu is about: the last one that works, else the one that was tried last (Add-Voice puts it first).
function Get-Last($Made) {
    $works = @($Made | Where-Object { Test-Voice $_.name })
    if ($works.Count) { return $works[-1] }
    return @($Made)[0]
}

# A program of the pack, out of sight, until it ends. $Progress says what to show meanwhile, and $Temp is its folder for
# files on the way.
function Start-Quiet([string]$File, [string[]]$Arguments, [scriptblock]$Progress, [string]$Temp) {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $File
    $info.Arguments = (@($Arguments | ForEach-Object { if ($_ -match '[\s]' -or $_ -eq '') { "`"$_`"" } else { $_ } }) -join ' ')
    $info.WorkingDirectory = $here
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.RedirectStandardInput = $true   # it ends with this window, and the program with it (--until-closed)
    # Both programs write UTF-8. Read as anything else, a folder's name is not known again, and so not hidden.
    $info.StandardOutputEncoding = $info.StandardErrorEncoding = New-Object System.Text.UTF8Encoding $false
    # What its packages keep stays in the pack, and none of them looks on the internet.
    $cache = Join-Path $here 'cache'
    [void](New-Item -ItemType Directory -Force -Path $cache)
    foreach ($setting in 'NUMBA_CACHE_DIR', 'HF_HOME', 'TORCH_HOME', 'TORCHINDUCTOR_CACHE_DIR') { $info.EnvironmentVariables[$setting] = $cache }
    foreach ($setting in 'TEMP', 'TMP') { $info.EnvironmentVariables[$setting] = $(if ($Temp) { $Temp } else { $cache }) }
    foreach ($setting in 'HF_HUB_OFFLINE', 'TRANSFORMERS_OFFLINE') { $info.EnvironmentVariables[$setting] = '1' }
    $process = [System.Diagnostics.Process]::Start($info)
    $said = $process.StandardOutput.ReadToEndAsync()
    $errors = $process.StandardError.ReadToEndAsync()
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $shown = ''
    while (-not $process.WaitForExit(1000)) {
        $doing = & $Progress
        if ($attended) { Write-Host ("`r" + ('  {0} ({1:mm\:ss})' -f $doing, $clock.Elapsed).PadRight(78)) -NoNewline -ForegroundColor Gray }
        elseif ($doing -ne $shown) { Write-Host ('  {0} ({1:mm\:ss})' -f $doing, $clock.Elapsed) }
        $shown = $doing
    }
    $process.WaitForExit()
    if ($attended) { Write-Host ("`r" + (' ' * 78) + "`r") -NoNewline }
    return @{ Code = $process.ExitCode; Said = $said.Result; Errors = $errors.Result; Seconds = $clock.Elapsed.TotalSeconds }
}

# Why a program ended, for the screen: what it said of a weight file, else of a check that failed, else its last line.
# Without folders and without the names of the player's files.
function Get-Reason($Result) {
    $lines = @("$($Result.Said)`n$($Result.Errors)" -split "`r?`n" | Where-Object { $_.Trim() })
    $about = @($lines | Where-Object { $_ -match '^the (GPT''s|SoVITS) file, ' }) + @($lines | Where-Object { $_ -match '^FAILED, ' }) +
        @($lines | Select-Object -Last 1) + @('it ended with code 0x{0:X8} and said nothing' -f $Result.Code)
    $reason = (Hide-Private "$($about[0])") -replace '^FAILED, .*?: ', 'it came out too different from your files: '
    return $reason.Substring(0, [Math]::Min(300, $reason.Length))
}

function Set-OwnFiles($Choice) {
    $ownFiles.Clear()
    [void]$ownFiles.Add($Choice.name)   # it can hold the start of a file's name
    foreach ($file in @($Choice.gpt, $Choice.sovits, $Choice.clip; $Choice.extra) | Where-Object { $_ }) {
        # With its folder, as Python quotes it, and alone.
        foreach ($name in $file, $file.Replace('\', '\\'), (Split-Path $file -Leaf)) { [void]$ownFiles.Add($name) }
    }
}

function Export-Voice($Choice) {
    $gone = @(@($Choice.gpt, $Choice.sovits, $Choice.clip; $Choice.extra) | Where-Object { $_ -and -not (Test-Path -LiteralPath $_) })
    if ($gone.Count) { Say "  A file is not where it was: $(Split-Path $gone[0] -Leaf). Please pick again." 'Yellow'; return $false }
    $drive = New-Object System.IO.DriveInfo ([System.IO.Path]::GetPathRoot($voicesFolder))
    if ($drive.AvailableFreeSpace -lt 3GB) { Say "  Drive $($drive.Name) needs 3 GB free for a voice, and has less. Please make room and try again." 'Yellow'; return $false }
    $out = Join-Path $voicesFolder $Choice.name
    [void](New-Item -ItemType Directory -Force -Path $out)
    # The export writes the whole model there on its way: never into the pack, which is in Downloads.
    $temp = Join-Path $out 'on the way'
    $words = Join-Path $out 'words.txt'
    [System.IO.File]::WriteAllText($words, $Choice.words)
    $small = '--int8'; $half = '--fp16'
    $leftOut = Join-Path $out 'left-out.txt'   # which smaller version, and by how much: the speed test's report says it
    if (Test-Path -LiteralPath $leftOut) { Remove-Item -LiteralPath $leftOut }
    Say "  Making the voice `"$($Choice.name)`". It takes some minutes and up to 1.8 GB, and the PC is busy meanwhile."
    while ($true) {
        foreach ($file in @('sovits-onnx.json') + $steps) { if (Test-Path -LiteralPath (Join-Path $out $file)) { Remove-Item -LiteralPath (Join-Path $out $file) } }
        $arguments = @('-I', '-X', 'utf8', (Join-Path $here 'export\export_sovits_onnx.py'), '--gpt-sovits', (Join-Path $here 'public'),
            '--gpt', $Choice.gpt, '--sovits', $Choice.sovits, '--ref-wav', $Choice.clip, '--ref-text', $words, '--out', $out, '--two-graphs',
            '--verify', '--verify-with', (Join-Path $here 'voice\voice.json'), '--until-closed')
        foreach ($file in $Choice.extra) { $arguments += '--aux-wav', $file }
        $arguments += @($small, $half | Where-Object { $_ })
        # Count only the graphs requested on this attempt. A retry can leave out either smaller version.
        $pending = @($steps | Where-Object { ($half -or $_ -notlike '*_fp16.onnx') -and ($small -or $_ -ne 't2s_int8.onnx') })
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
        [void](New-Item -ItemType Directory -Path $temp)
        $result = Start-Quiet (Join-Path $here 'python\python.exe') $arguments {
            $remaining = @($pending | Where-Object { -not (Test-Path -LiteralPath (Join-Path $out $_)) })
            $next = if ($remaining.Count) { [array]::IndexOf($steps, $remaining[0]) } else { $steps.Count }
            "Step $($pending.Count - $remaining.Count + 1) of $($pending.Count + 1): $($stepNames[$next])"
        } $temp
        Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
        # Kept with the voice, on this PC, for when something is asked later.
        [System.IO.File]::WriteAllText((Join-Path $out 'made.log'), "$($result.Said)`r`n$($result.Errors)")
        if ($result.Code -eq 0) { Say ('  Done in {0:0} min.' -f [Math]::Max(1, $result.Seconds / 60)); return $true }
        # The smaller versions are checked against the original. One that is too far off is left out; the full one stays.
        $failed = [regex]::Match($result.Said, '(?m)^FAILED, .*?: (?!\\)([^\r\n]*)\r?$').Groups[1].Value
        $left = @($failed -split '; ' | Where-Object { $_ })
        $badSmall = $small -and "$failed" -match 'int8: '; $badHalf = $half -and "$failed" -match 'half precision: '
        if ($left.Count -and ($badSmall -or $badHalf) -and -not @($left | Where-Object { $_ -notmatch 'int8: |half precision: ' }).Count) {
            $why = [string[]]@([regex]::Matches($result.Said, '(?m)^ *FAIL +((?:int8|half precision): [^\r\n]*)') | ForEach-Object { $_.Groups[1].Value })
            [System.IO.File]::AppendAllText($leftOut, "$($why -join "`r`n")`r`n")
            if ($badSmall) { $small = '' }
            if ($badHalf) { $half = '' }
            Say '  A smaller version of your model came out too different from the original, so it is made once more without it.' 'Yellow'
            continue
        }
        Say "  That did not work: $(Get-Reason $result)" 'Red'
        return $false
    }
}

# Both voices say the same six lines on the processor, for the ear: each line cut at its full stops, as the game would
# get it, and the long one a second time in one piece, as GPT-SoVITS's own window says a line. $Missing: only what is not
# there yet (the public voice says the same every time).
function Say-Lines([string]$Name, [string]$Folder, [switch]$Missing) {
    $out = Join-Path $listen $Name
    [void](New-Item -ItemType Directory -Force -Path $out)
    $lines = @(Get-Content -LiteralPath (Join-Path $here 'lines.txt') -Encoding UTF8 | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    $long = 0
    for ($i = 1; $i -lt $lines.Count; $i++) { if ($lines[$i].Length -gt $lines[$long].Length) { $long = $i } }
    $whole = Join-Path $out "line$long in one piece.wav"
    $arguments = @('--model', $Folder, '--runtime', (Join-Path $here 'directml\onnxruntime.dll'), '--provider', 'cpu', '--seed', '1234', '--until-closed')
    if (Test-Path -LiteralPath (Join-Path $Folder 't2s_int8.onnx')) { $arguments += '--int8' }
    if (-not ($Missing -and (Test-Path -LiteralPath (Join-Path $out "line$($lines.Count - 1).wav")))) {
        $result = Start-Quiet (Join-Path $here 'sovits-say.exe') ($arguments + @('--out', $out, '--lines', (Join-Path $here 'lines.txt'))) { "She says six lines: $Name" }
        if ($result.Code -ne 0) { Say "  She could not say the lines: $(Get-Reason $result)" 'Red'; return $false }
    }
    if (-not ($Missing -and (Test-Path -LiteralPath $whole))) {
        # The program names its takes by their place in the file, so this one is said into a folder of its own.
        $alone = Join-Path $out 'in one piece'
        if (Test-Path -LiteralPath $alone) { Remove-Item -LiteralPath $alone -Recurse -Force }
        [void](New-Item -ItemType Directory -Path $alone)
        [System.IO.File]::WriteAllText((Join-Path $alone 'line.txt'), $lines[$long])
        $result = Start-Quiet (Join-Path $here 'sovits-say.exe') ($arguments + @('--split', 'cut0', '--out', $alone, '--lines', (Join-Path $alone 'line.txt'))) { "She says the long line in one piece: $Name" }
        if ($result.Code -eq 0) {
            # Not Move-Item: a name with [ or ] in it is a pattern to that.
            if (Test-Path -LiteralPath $whole) { Remove-Item -LiteralPath $whole -Force }
            [System.IO.File]::Move((Join-Path $alone 'line0.wav'), $whole)
        }
        Remove-Item -LiteralPath $alone -Recurse -Force -ErrorAction SilentlyContinue
        if ($result.Code -ne 0) { Say "  She could not say the long line in one piece: $(Get-Reason $result)" 'Red'; return $false }
    }
    return $true
}

function Open-Listen {
    if (-not (Test-Path -LiteralPath $listen)) { Say '  She has not said anything yet.' 'Yellow'; return }
    if ($attended) { Start-Process explorer.exe -ArgumentList "`"$listen`"" }
}

# The epoch of a weight file, or the start of its name when GPT-SoVITS did not name it. With Plus for a SoVITS file that
# lies where GPT-SoVITS keeps those of v2 Pro Plus: that file alone decides which of the two a voice is.
function Get-ShortName([string]$File, [string]$Pattern) {
    $leaf = Split-Path $File -Leaf
    $plus = if ($File -match 'SoVITS_weights_v2ProPlus[\\/][^\\/]+$') { ' Plus' } else { '' }
    if ($leaf -match $Pattern) { return "$($Matches[2])$plus" }
    $base = [System.IO.Path]::GetFileNameWithoutExtension($leaf)
    return $base.Substring(0, [Math]::Min(24, $base.Length)).Trim(' ', '.')
}

# A name that says which epochs it is, and what is new when there is such a voice already. A voice that works is never
# written over, so an old and a new one can be compared by ear; one that did not get ready is made again under its name.
function Get-VoiceName($Choice, $Made) {
    $weights = { param($C) "$($C.gpt)|$($C.sovits)" }
    $key = { param($C) @($C.gpt; $C.sovits; $C.clip; $C.words; $C.extra) -join '|' }
    $same = @($Made | Where-Object { (& $key $_) -eq (& $key $Choice) })
    $broken = @($same | Where-Object { -not (Test-Voice $_.name) })
    if ($broken.Count) { return $broken[-1].name }
    $Made = @($Made | Where-Object { Test-Voice $_.name })
    # The voices of these two files carry one name, the first one's: an older pack named them without "Plus".
    $kin = @($Made | Where-Object { (& $weights $_) -eq (& $weights $Choice) })
    $name = "GPT $(Get-ShortName $Choice.gpt $gptPattern), SoVITS $(Get-ShortName $Choice.sovits $sovitsPattern)"
    if ($kin.Count) { $name = $kin[0].name -replace ', (made again|other clips)( \d+)?$', '' }
    $taken = @($Made | ForEach-Object { $_.name })
    if ($taken -notcontains $name) { return $name }
    if ($same.Count) { $name += ', made again' }
    elseif ($kin.Count) { $name += ', other clips' }
    else { $name += ', other files' }
    $free = $name; $n = 1
    while ($taken -contains $free) { $n++; $free = "$name $n" }
    return $free
}

# From the choices to a voice that has said its lines. Remembers the choices before the long part.
function Add-Voice($Choice) {
    $made = @(Read-Choices)
    $Choice.name = Get-VoiceName $Choice $made
    [void](New-Item -ItemType Directory -Force -Path $voicesFolder)
    # First in the list, for its clips and words, and the last one only when it works: whatever ends this window on the
    # way, the menu is still about a voice that does.
    $others = @($made | Where-Object { $_.name -ne $Choice.name })
    Save-Choices (@([pscustomobject]$Choice) + $others)
    Set-OwnFiles $Choice
    if (-not (Export-Voice $Choice)) { return }
    Save-Choices ($others + @([pscustomobject]$Choice))
    [void](Say-Lines 'public voice' (Join-Path $here 'voice') -Missing)
    if (Say-Lines $Choice.name (Join-Path $voicesFolder $Choice.name)) {
        Say "  She has said six lines, and so has the public voice, and the long one once more in one piece. The folder `"Listen`" opens: play the same number in each." 'White'
        Open-Listen
    }
}

# $Keep: 'clips' asks only for the epochs, 'epochs' only for the clips.
function New-Voice([string]$Keep) {
    $last = Get-Last @(Read-Choices)
    $choice = @{}
    if ($Keep -eq 'epochs') { $choice.install = $last.install; $choice.gpt = $last.gpt; $choice.sovits = $last.sovits }
    else {
        $weights = Ask-Weights "$($last.install)"
        if (-not $weights) { return }
        $choice.install = $weights.Install; $choice.gpt = $weights.Gpt; $choice.sovits = $weights.Sovits
    }
    if ($Keep -eq 'clips') { $choice.clip = $last.clip; $choice.words = $last.words; $choice.extra = @($last.extra) }
    else {
        $voice = Ask-Voice
        if (-not $voice) { return }
        $choice.clip = $voice.Clip; $choice.words = $voice.Words; $choice.extra = $voice.Extra
    }
    Add-Voice $choice
}

Set-Quiet
try { $Host.UI.RawUI.WindowTitle = 'Koaxia starter pack' } catch { }
Say ''
Say 'Koaxia starter pack: Kafka''s new voice' 'White'
Say 'New voices need a format 3 app or this pack. Keep your older voice for Alpha 0.13.8.' 'Yellow'
Say 'Your weights, your clips, what she says and every name and folder stay on this PC. Nothing is sent anywhere.'
Say 'Your GPT-SoVITS folder is only read. The voices go to the folder "Koaxia voices" in your user folder.'
Say 'New in this pack: her sound comes from your extra clips alone, as in GPT-SoVITS''s own window, and she says the long line in one piece too.' 'Cyan'
if (-not (Test-Whole $here)) {
    # The pasted line unpacks the download once more when this file is gone.
    Remove-Item -LiteralPath $PSCommandPath -Force
    Say 'Please paste the same line again: it unpacks the download once more. If you see this a second time, download it again first.' 'Yellow'
    exit 1
}

# What the export of an earlier pack may have left of a model in Downloads.
Get-ChildItem -Path (Join-Path (Split-Path $here -Parent) 'Koaxia starter pack *\cache\ort.quant.*') -Directory -ErrorAction SilentlyContinue |
    Remove-Item -Recurse -Force -ErrorAction SilentlyContinue

# One thing that goes wrong (a file that something holds, a full disk) does not close the window.
function Invoke-Safely([scriptblock]$Do) {
    try { & $Do } catch { Say "  That did not work: $(Hide-Private $_.Exception.Message)" 'Red' }
}

if (-not @(Read-Choices).Count) {
    Say ''
    Say 'First, your own voice.' 'White'
    Invoke-Safely { New-Voice '' }
}
while ($true) {
    $last = Get-Last @(Read-Choices)
    $ready = $last -and (Test-Voice $last.name)
    Say ''
    Say "What now?$(if ($ready) { " (Your voice: $($last.name))" })" 'White'
    Say "  1  Measure how fast she is here, and in the game (about $(if ($ready) { 20 } else { 17 }) minutes)"
    if ($last) {
        Say '  2  Try another epoch or other files, with the same clips'
        Say '  3  Try other clips, with the same epochs'
        Say '  4  Make the same voice again (with a newer pack); the one you have stays'
        Say '  5  Open the folder with what she said'
    } else { Say '  2  Put my own voice in' }
    $answer = Ask-Line 'A number and Enter, or only Enter to close'
    if ($answer -eq '') { break }
    if ($answer -eq '1') {
        Invoke-Safely {
            if ($last) { Set-OwnFiles $last }
            if (-not $ready) { Say '  Your own voice is not ready, so this measures the public voice only.' 'Yellow' }
            & (Join-Path $here 'speed-test.ps1') -Own $(if ($ready) { Join-Path $voicesFolder $last.name } else { '' })
        }
    }
    elseif ($answer -eq '2') { Invoke-Safely { New-Voice $(if ($last) { 'clips' } else { '' }) } }
    elseif ($answer -eq '3' -and $last) { Invoke-Safely { New-Voice 'epochs' } }
    elseif ($answer -eq '4' -and $last) {
        Invoke-Safely { Add-Voice @{ install = $last.install; gpt = $last.gpt; sovits = $last.sovits; clip = $last.clip; words = $last.words; extra = @($last.extra) } }
    }
    elseif ($answer -eq '5' -and $last) { Invoke-Safely { Open-Listen } }
}
Say ''
Say 'To come back later, open "start.cmd" in the pack''s folder, or paste the same line again.'
exit 0
