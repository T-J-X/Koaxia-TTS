<#
.SYNOPSIS
  An install, an update and an uninstall never lose what is not the kit's, on Windows PowerShell 5.1 with real folders,
  junctions, permissions and a second drive letter: a folder with somebody else's things is refused, what the player keeps
  in the install folder stays or is set aside, a move to another folder leaves nothing out of sight, and uninstall takes a
  folder away whole only when it is the kit's alone. Run by installer_checks.ps1. Needs administrator rights. A CI runner
  or a test PC only, and not one where Koaxia TTS is installed: it changes the kit's settings in HKLM (and puts them back),
  its tasks and its shortcuts. Exits 1 on any failure.

  -Engine rust runs the same checks against the installer in the exe (rust_steps.ps1): app.yml's windows job does.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\keep_files_checks.ps1
  powershell -ExecutionPolicy Bypass -File install\tests\keep_files_checks.ps1 -Engine rust -StepExe C:\t\true_kafka_tts.exe
#>
param(
    [ValidateSet('ps', 'rust')][string]$Engine = 'ps',
    [string]$StepExe
)
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')
if ($Engine -eq 'rust') { . (Join-Path $PSScriptRoot 'rust_steps.ps1') }
Set-StrictMode -Version 2   # as install.ps1 and uninstall.ps1 run these functions
if (Get-RegValue $SettingsKey 'InstallDir') { throw 'Koaxia TTS is installed here: these checks change its settings, tasks and shortcuts' }

$root = if (Test-Path 'D:\') { 'D:\kafka_keep' } else { 'C:\kafka_keep' }
$pf = Join-Path $root 'Program Files'
$icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
$substExe = Join-Path $env:SystemRoot 'System32\subst.exe'
$savedProgramFiles = $env:ProgramFiles
$hadSettings = Test-Path -LiteralPath $SettingsKey
$locked = Join-Path $env:SystemDrive "\kafka_keep_locked_$PID"
$substDrive = ''
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'

function Write-Stub([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
}
function Get-Text([string]$Path) { if (Test-Path -LiteralPath $Path -PathType Leaf) { [IO.File]::ReadAllText($Path) } else { '(not there)' } }
function New-Kit([string]$Folder, [string]$Version = 'kit-v0.13.4') {
    # An install as a kit leaves it, small
    foreach ($name in 'kafka_sapi.dll', 'common.ps1', 'uninstall.ps1', 'doctor.ps1', 'Uninstall.cmd', 'start-server.cmd', 'kafka_tray.py', 'tutorial.html', 'Koaxia TTS.exe', 'onnxruntime.dll', 'DirectML.dll', 'onnxruntime-licenses.txt') { Write-Stub (Join-Path $Folder $name) "the kit's $name" }
    Write-Stub (Join-Path $Folder 'kit-version.txt') $Version
    foreach ($rel in 'server\kafka_server.py', 'server\requirements.txt', 'server\kafkatts\engine.py', "$model\config.json", "$model\model.safetensors", 'piper\en_US-kafka-medium.onnx',
                     'piper\en_US-kafka-medium.onnx.json', 'refs\kafka_ref_clean.wav', 'refs\kafka_ref_clean.txt', 'assets\kafka_hero.png', 'assets\voice\Kafka_03_dungeon_run.wav',
                     'assets\fonts\Geist-Regular.ttf', 'python\python.exe', 'venv\Scripts\python.exe', 'venv\Scripts\pythonw.exe', 'venv\.kafka-ok') { Write-Stub (Join-Path $Folder $rel) "the kit's $rel" }
    Write-Stub (Join-Path $Folder 'venv\pyvenv.cfg') "home = $Folder\python`r`nversion = 3.12.10`r`n"
    foreach ($rel in 'server\lexicon.txt', 'server\lexicon.default.txt') { Write-Stub (Join-Path $Folder $rel) "raid=rayd`n" }
    Set-AdminOwner $Folder
}
foreach ($rel in @($KitContent.Keys)) {
    # What it writes is the kit's here, by its size and SHA-256
    $bytes = [Text.Encoding]::UTF8.GetBytes("the kit's $rel$(if ($rel -like 'models\*') { '\model.safetensors' })")
    $sum = [BitConverter]::ToString([Security.Cryptography.SHA256]::Create().ComputeHash($bytes)).Replace('-', '')
    $KitContent[$rel] = @("$($bytes.Length) $sum")
}
function Add-Mine([string]$Folder) {
    # What a player may have in one
    Write-Stub (Join-Path $Folder 'models\My--Voice\model.safetensors') 'my voice'
    Write-Stub (Join-Path $Folder 'refs\mine.wav') 'my clip'
    Write-Stub (Join-Path $Folder 'server\lexicon.txt') "raid=rayd`nmine=myne`n"
    Write-Stub (Join-Path $Folder 'server\lexicon - Copy.txt') "mine=myne`n"
    Write-Stub (Join-Path $Folder 'server\engines\mine\engine.json') '{"id": "mine"}'
}
function New-Junction([string]$Link, [string]$Target) {
    if (-not (Test-Path -LiteralPath (Split-Path $Link))) { New-Item -ItemType Directory -Force -Path (Split-Path $Link) | Out-Null }
    New-Item -ItemType Junction -Path $Link -Target $Target | Out-Null
}
function Open-Folder([string]$Folder) { Invoke-Quiet { & $icacls $Folder /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null }
function Reset-Known([string]$InstallDir = '') {
    # What the installer knows of earlier installs: only $InstallDir
    Confirm-Key $SettingsKey
    foreach ($name in 'InstallDir', 'MovedFrom') { Remove-ItemProperty -LiteralPath $SettingsKey -Name $name -ErrorAction SilentlyContinue }
    if ($InstallDir) { Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $InstallDir }
    $script:EarlierLeft = @(); $script:EnginesLeft = @(); $script:RustLeft = ''   # (as a run of the installer starts)
}
function Invoke-Move([string]$From, [string]$To) {
    # Move-EarlierKitFolder, its words in $script:said
    $script:said = ''; $script:moved = $false
    $lines = @(Move-EarlierKitFolder -From $From -To $To 3>&1 6>&1 | ForEach-Object { if ($_ -is [bool]) { $script:moved = $_ } else { "$_" } })
    $script:said = $lines -join "`n"
    $lines | ForEach-Object { Write-Host "    $_" }
}

if (Test-Path -LiteralPath $root) { Remove-KitTree $root }
try {
    [void][IO.Directory]::CreateDirectory($root, (New-AdminOnlyAcl))   # (a new install folder's parent must be nobody else's, for the exe)
    $env:ProgramFiles = $pf
    $env:KAFKA_APP_TEST_PROGRAM_FILES = $pf   # (the exe asks Windows, not the variable)
    [void][IO.Directory]::CreateDirectory($pf, (New-AdminOnlyAcl))
    foreach ($name in 'Open', 'Games') { New-Item -ItemType Directory -Force -Path (Join-Path $root $name) | Out-Null; Open-Folder (Join-Path $root $name) }   # others can change what is in these

    # ---- Which folders may be installed into ----------------------------------------------------------------------
    $game = Join-Path $pf 'Some Game'
    foreach ($rel in 'Game.exe', 'Data\maps.bin', '_retail_\Interface\AddOns\Mine\Mine.lua') { Write-Stub (Join-Path $game $rel) 'the game' }
    $why = Get-InstallFolderProblem $game
    Check "a game's own folder in Program Files is refused, and says what is in it" ($why -like 'has other things in it (*' -and $why -match 'Game\.exe' -and $why -match '_retail_') "[$why]"
    $why = Get-InstallFolderProblem $pf
    Check 'Program Files itself is refused' ($why -like 'has other things in it (Some Game)*') "[$why]"
    $why = Get-InstallFolderProblem (Join-Path $game 'Koaxia TTS')
    Check "a new folder of its own in the game's is fine" ($why -eq '') "[$why]"
    New-Item -ItemType Directory -Force -Path (Join-Path $pf 'Empty') | Out-Null
    Check 'an empty folder is fine' ((Get-InstallFolderProblem (Join-Path $pf 'Empty')) -eq '')
    $kept = Join-Path $pf 'Voices'
    New-Kit $kept
    Add-Mine $kept
    foreach ($entry in @(Get-ChildItem -LiteralPath $kept -Force)) { if ($entry.Name -notin 'models', 'refs', 'piper', 'server') { if ($entry.PSIsContainer) { Remove-KitTree $entry.FullName } else { Remove-Item -LiteralPath $entry.FullName -Force } } }
    foreach ($rel in 'server\kafka_server.py', 'server\kafkatts', 'server\lexicon - Copy.txt') { Remove-Item -LiteralPath (Join-Path $kept $rel) -Recurse -Force }
    $why = Get-InstallFolderProblem $kept
    Check 'a folder with only what an install keeps (models, voices, clips, the lexicon, voice engines) is fine' ($why -eq '' -and -not (Test-KitFolder $kept)) "[$why]"
    $other = Join-Path $pf 'Other voices'
    Write-Stub (Join-Path $other 'models\checkpoints\big.safetensors') 'of another program'
    $why = Get-InstallFolderProblem $other
    Check "the folder of another program's models is refused" ($why -like 'has other things in it (models)*') "[$why]"
    $tool = Join-Path $pf 'Some Tool'
    foreach ($rel in 'install\install.ps1', 'install\drivers\driver.sys', 'tool.exe') { Write-Stub (Join-Path $tool $rel) 'the tool' }
    $why = Get-InstallFolderProblem $tool
    Check "one with an install\install.ps1 of its own is refused all the same" ($why -like 'has other things in it (*' -and $why -match 'tool\.exe') "[$why]"
    New-Kit $tool
    [void](Remove-KitCode $tool 6>$null 3>$null)
    Check 'and an update of a kit that is in there leaves that install folder alone' ((Get-Text (Join-Path $tool 'install\drivers\driver.sys')) -eq 'the tool' -and -not (Test-Path -LiteralPath (Join-Path $tool 'server\kafka_server.py')))
    $stopped = Join-Path $pf 'Stopped'
    foreach ($rel in 'server\lexicon - Copy.txt', 'refs\mine.wav') { Write-Stub (Join-Path $stopped $rel) 'mine' }
    $why = Get-InstallFolderProblem $stopped
    Reset-Known $stopped
    Check "the folder HKLM names is the kit's, whatever is in it by then (a move into it stopped)" ($why -like 'has other things in it (server)*' -and (Get-InstallFolderProblem $stopped) -eq '') "[$why] [$(Get-InstallFolderProblem $stopped)]"
    Reset-Known
    $named = Join-Path $pf 'Koaxia TTS'
    Write-Stub (Join-Path $named 'my clips\one.wav') 'my clip'
    Check "a folder by the kit's own name is fine, whatever an uninstall left in it" ((Get-InstallFolderProblem $named) -eq '')
    Remove-KitTree $named
    $mixed = Join-Path $pf 'Mixed Game'
    foreach ($rel in 'Game.exe', 'Data\maps.bin') { Write-Stub (Join-Path $mixed $rel) 'the game' }
    New-Kit $mixed
    Check "an install that is in a game's folder already can still be updated" ((Get-InstallFolderProblem $mixed) -eq '')
    $why = Get-InstallFolderProblem (Join-Path $mixed 'models\New one')
    Check "a folder inside an install's own folders is refused" ($why -like "is inside $($mixed), where Koaxia TTS is installed*") "[$why]"

    # ---- Uninstall: what may go whole, and what goes from a folder that may not ------------------------------------
    $alone = Join-Path $pf 'Alone'
    New-Kit $alone
    foreach ($rel in 'models\desktop.ini', 'refs\desktop.ini', 'Thumbs.db') { Write-Stub (Join-Path $alone $rel) 'of Explorer' }
    Check "Get-PlayersThings: nothing in an install as a kit leaves it, nor what Explorer puts there" (@(Get-PlayersThings $alone).Count -eq 0) (@(Get-PlayersThings $alone) -join '|')
    # Theirs by the names of the kit's: a clip, a Piper voice, a model, and a model whose name only starts like it
    Write-Stub (Join-Path $alone 'refs\kafka_ref_clean.wav') 'my own voice'
    Write-Stub (Join-Path $alone 'piper\en_US-kafka-medium.onnx') 'my own Piper voice'
    Write-Stub (Join-Path $alone "$model\model.safetensors") 'my own fine-tuned one'
    Write-Stub (Join-Path $alone 'models\Qwen--Qwen3-TTS-12Hz-1.7B-CustomVoice-mine\model.safetensors') 'another of mine'
    $mine = @(Get-PlayersThings $alone | Sort-Object) -join '|'
    $expected = @($model, 'models\Qwen--Qwen3-TTS-12Hz-1.7B-CustomVoice-mine', 'piper\en_US-kafka-medium.onnx', 'refs\kafka_ref_clean.wav' | Sort-Object) -join '|'
    Check "Get-PlayersThings: a clip, a Piper voice and a model of the player's by the names of the kit's" ($mine -eq $expected) $mine
    if ($Engine -eq 'ps') {   # (the exe: its unit tests)
    # Whose voice model it is: a fine-tuned one has the same size, and one saved in parts has no model.safetensors
    $weights = Join-Path $alone "$model\model.safetensors"
    $kits = @($KitContent[$model])
    $whose = {
        param([string]$What, [bool]$Kits, [bool]$Into = $Kits)
        $is = "$(Test-KitContent $alone $model) $(Test-KitWeights $alone $model)"
        Check "a model folder with $What is $(if ($Kits) { "the kit's" } else { "the player's" }), and an install $(if ($Into) { "puts the kit's model there" } else { 'sets it aside first' })" ($is -eq "$Kits $Into") $is
    }
    $bytes = New-Object byte[] 2097152
    (New-Object Random 7).NextBytes($bytes)
    [IO.File]::WriteAllBytes($weights, $bytes)
    $KitContent[$model] = @("$($bytes.Length) $((Get-FileHash -LiteralPath $weights -Algorithm SHA256).Hash)")
    & $whose "the kit's weights" $true
    foreach ($rel in 'speech_tokenizer\model.safetensors', '.cache\huggingface\download\x.bin', 'README.md') { Write-Stub (Join-Path $alone "$model\$rel") 'of the model' }
    & $whose "the kit's weights and all that comes with them" $true
    # (the app's own installer copies them under this name first, and was closed)
    $half = [byte[]]$bytes.Clone()
    [Array]::Clear($half, 1048576, 1048576)
    [IO.File]::WriteAllBytes("$weights.new", $half)
    & $whose "the kit's weights and half a copy of them as model.safetensors.new" $true
    Write-Stub "$weights.new" 'a fine-tune of mine'
    & $whose "the kit's weights and a model.safetensors.new of the player's own" $false $true
    Remove-Item -LiteralPath "$weights.new" -Force
    foreach ($rel in 'my-lora.safetensors', 'last.ckpt', 'checkpoint-500\model.safetensors', 'my run\checkpoint-500\model.safetensors', 'model.safetensors.bak', 'model.safetensors_old', 'my run.zip') {
        $theirs = Join-Path $alone "$model\$rel"
        Write-Stub $theirs $(if ($rel -like '*.zip') { 'a fine-tune of mine' * 1MB } else { 'a fine-tune of mine' })
        & $whose "the kit's weights and $rel" $false $true
        Remove-Item -LiteralPath $theirs -Force
    }
    $bytes[1000000] = $bytes[1000000] -bxor 1
    [IO.File]::WriteAllBytes($weights, $bytes)
    & $whose 'other weights of the same size' $false
    [Array]::Clear($bytes, 1048576, 1048576)
    [IO.File]::WriteAllBytes($weights, $bytes)
    & $whose "the kit's weights, half copied" $true
    Remove-Item -LiteralPath $weights -Force
    & $whose 'no weights in it' $true
    Write-Stub (Join-Path $alone "$model\model-00001-of-00002.safetensors") 'mine, in parts'
    & $whose 'weights in parts' $false
    Remove-Item -LiteralPath (Join-Path $alone "$model\model-00001-of-00002.safetensors") -Force
    $KitContent[$model] = $kits
    Write-Stub $weights 'my own fine-tuned one'
    }
    Remove-KitParts $alone
    $left = @(Get-Contents $alone | Sort-Object) -join '|'
    Check 'Remove-KitParts: all four stay' ((Get-Text (Join-Path $alone 'refs\kafka_ref_clean.wav')) -eq 'my own voice' -and (Get-Text (Join-Path $alone "$model\model.safetensors")) -eq 'my own fine-tuned one' -and
        (Get-Text (Join-Path $alone 'piper\en_US-kafka-medium.onnx')) -eq 'my own Piper voice' -and -not (Test-Path -LiteralPath (Join-Path $alone 'refs\kafka_ref_clean.txt')) -and -not (Test-Path -LiteralPath (Join-Path $alone 'common.ps1'))) $left
    # ... and an install sets them aside before the kit's go there
    $write = Join-Path $pf 'Written'
    New-Kit $write
    Write-Stub (Join-Path $write 'refs\kafka_ref_clean.wav') 'my own voice'
    $from = Join-Path $root 'from\refs\kafka_ref_clean.wav'
    Write-Stub $from "the kit's refs\kafka_ref_clean.wav"
    $said = @(Copy-VoiceFile $from $write 'refs\kafka_ref_clean.wav' 3>&1) -join "`n"
    [void](Copy-VoiceFile $from $write 'refs\kafka_ref_clean.wav' 3>$null)
    Check "Copy-VoiceFile: the player's clip is set aside, once, and the kit's is in its place" ((Get-Text (Join-Path $write 'refs\kafka_ref_clean.wav')) -eq "the kit's refs\kafka_ref_clean.wav" -and
        (Get-Text (Join-Path $write "$SetAsideName\refs\kafka_ref_clean.wav")) -eq 'my own voice' -and @(Get-ChildItem -LiteralPath (Join-Path $write "$SetAsideName\refs")).Count -eq 1 -and $said -match 'it is your own' -and
        (Get-MovedAsideNote $write) -like 'refs\kafka_ref_clean.wav in *') "$said [$(Get-MovedAsideNote $write)]"
    # Whose python\ is it, beside another program's things
    Write-Stub (Join-Path $write 'Another.exe') 'another program'
    $own = Test-TheirPython $write
    Write-Stub (Join-Path $write 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"
    Check "Test-TheirPython: the kit's own is the one its environment was made from" (-not $own -and (Test-TheirPython $write))
    $far = Join-Path $root 'far'
    Write-Stub (Join-Path $far 'one.txt') 'far away'
    if ($Engine -eq 'ps') {   # (the exe: its unit tests, and it holds the folder itself in place: sys::pin_dir)
    # models\ on another drive, behind a link: what is set aside there cannot go into the install folder's 'set aside'
    [void][IO.Directory]::CreateDirectory($locked, (New-AdminOnlyAcl))
    $name = Split-Path $model -Leaf
    Remove-KitTree (Join-Path $write 'models')
    New-Item -ItemType Directory -Force -Path (Join-Path $locked 'voices') | Out-Null
    New-Junction (Join-Path $write 'models') (Join-Path $locked 'voices')
    foreach ($text in 'my own fine-tuned one', 'my second one') {
        Write-Stub (Join-Path $locked "voices\$name\model.safetensors") $text
        $said = @(Move-Aside (Join-Path $write $model) $write 'it is mine' 3>&1) -join "`n"
    }
    $at = if ($locked[0] -eq $root[0]) { Join-Path $write "$SetAsideName\$model" } else { Join-Path $locked "voices\$name ($SetAsideName)" }
    Check "Move-Aside: a voice model behind a link to another drive gets another name there" ((Get-Text "$at\model.safetensors") -eq 'my own fine-tuned one' -and (Get-Text "$at (2)\model.safetensors") -eq 'my second one' -and
        -not (Test-Path -LiteralPath (Join-Path $write $model)) -and $said -match ' to .* \(2\): it is mine') "$at $said"
    $note = Get-MovedAsideNote $write
    Check 'and the end of the install names it where it is' ($note -match "$name.* in " -and ($locked[0] -eq $root[0] -or ($note.Contains("models\$name ($SetAsideName), models\$name ($SetAsideName) (2) in $($write):")))) $note
    # The config.json of another kind of model has nothing of what a voice model's says
    foreach ($config in '{"architectures": ["LlamaForCausalLM"]}', '{"tts_model_type": "custom_voice"}', '{"tts_model_type": "custom_voice", "talker_config": {"spk_id": {}}}', '[]', '') {
        foreach ($pair in @('config.json', $config), @('model.safetensors', 'weights'), @('speech_tokenizer\config.json', '{}')) { Write-Stub (Join-Path $locked "voices\another\$($pair[0])") $pair[1] }
        $why = try { Test-Checkpoint (Join-Path $locked 'voices\another') 'kafka' } catch { "THREW $_" }
        Check "Test-Checkpoint: a config.json that says '$config' is not Kafka's, and stops nothing" ($why -and $why -notlike 'THREW*') $why
    }
    Remove-KitTree (Join-Path $locked 'voices')
    # An earlier folder is held while it is emptied: nobody can put another in its place meanwhile
    $sits = Join-Path $root 'Anybody\Earlier'
    New-Kit $sits
    Import-UserFileCode
    $held = [KafkaKit.UserFile]::Hold($sits)
    $fails = @(foreach ($path in $sits, (Split-Path $sits)) { try { [IO.Directory]::Move($path, "$path moved"); $false } catch { $true } })
    $held.Dispose()
    New-Junction (Join-Path $root 'Anybody\Link') $far
    Check "a folder that is held cannot be renamed, nor the one it is in; a link to another is not held" ($fails.Count -eq 2 -and $fails -notcontains $false -and $null -eq [KafkaKit.UserFile]::Hold((Join-Path $root 'Anybody\Link')))
    Remove-MarkedFolder (Join-Path $root 'Anybody\Link') $KitMarks
    Remove-MarkedFolder $sits $KitMarks
    Check 'Remove-MarkedFolder: all of it goes, and of a link only the link' (-not (Test-Path -LiteralPath $sits) -and -not (Test-Path -LiteralPath (Join-Path $root 'Anybody\Link')) -and (Get-Text (Join-Path $far 'one.txt')) -eq 'far away')
    New-Kit $sits
    $lib = Join-Path $sits 'venv\Lib\torch.pyd'
    Write-Stub $lib 'in use'
    $held = [IO.File]::Open($lib, 'Open', 'Read', 'None')
    try { Remove-MarkedFolder (Join-Path $sits 'venv') '.kafka-ok'; $threw = '' } catch { $threw = "$_" } finally { $held.Dispose() }
    Check "with a file of an environment in use the rest of it goes: it is no whole one then, and still known as the kit's" ($threw -match 'Lib is still in use' -and (Test-Path -LiteralPath $lib) -and
        -not (Test-Path -LiteralPath (Join-Path $sits 'venv\Scripts')) -and -not (Test-Path -LiteralPath (Join-Path $sits 'venv\pyvenv.cfg')) -and (Test-KitsVenv $sits)) $threw
    # In use is its own python.exe: what stays is no whole one, and an uninstall leaves only that file
    foreach ($forGood in $false, $true) {
        Remove-KitTree $sits
        New-Kit $sits
        Write-Stub (Join-Path $sits 'venv\Lib\site-packages\big.pyd') 'most of it'
        $venv = Join-Path $sits 'venv'
        $whole = Test-WholeVenv $venv
        $held = [IO.File]::Open((Join-Path $venv 'Scripts\python.exe'), 'Open', 'Read', 'None')
        try { Remove-MarkedFolder $venv '.kafka-ok' -ForGood:$forGood; $threw = '' } catch { $threw = "$_" } finally { $held.Dispose() }
        $left = @(Get-ChildItem -LiteralPath $venv -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($venv.Length + 1) } | Sort-Object) -join '|'
        Check "an environment whose python.exe is in use$(if ($forGood) { ', for good: only that file stays' } else { ': it does not pass for a whole one' })" ($whole -and $threw -match 'Scripts is still in use' -and
            -not (Test-WholeVenv $venv) -and ($left -eq 'Scripts\python.exe') -eq $forGood -and (Test-KitsVenv $sits)) "$whole [$left] $threw"
    }
    # An uninstall deletes in an earlier folder only while nobody can put another in its place
    $in = Join-Path $root 'Anybody\Locked'
    New-Item -ItemType Directory -Force -Path (Split-Path $in) | Out-Null
    [void][IO.Directory]::CreateDirectory($in, (New-AdminOnlyAcl))
    Open-Folder (Split-Path $in)
    Check "Test-FixedPath: Program Files, and a locked folder right on the drive; not one in a folder that others can rename" ((Test-FixedPath $savedProgramFiles) -and (Test-FixedPath $locked) -and
        (Test-AdminOnlyAcl $in) -and -not (Test-FixedPath $in)) "$(Test-FixedPath $savedProgramFiles) $(Test-FixedPath $locked) $(Test-FixedPath $in)"
    }
    Remove-KitTree $write
    Add-Mine $mixed
    Write-Stub (Join-Path $mixed 'assets\of the game.png') 'the game'
    New-Junction (Join-Path $mixed 'piper\link') $far
    $mine = @(Get-PlayersThings $mixed)
    $expected = 'Data', 'Game.exe', 'assets\of the game.png', 'models\My--Voice', 'piper\link', 'refs\mine.wav', 'server\engines\mine', 'server\lexicon - Copy.txt', 'server\lexicon.txt'
    Check "Get-PlayersThings: every one of the player's and the game's, and none of the kit's" ((@($mine | Sort-Object) -join '|') -eq (@($expected | Sort-Object) -join '|')) ($mine -join '|')
    Remove-KitParts $mixed
    $left = @(Get-ChildItem -LiteralPath $mixed -Recurse -File -Force | Where-Object { $_.FullName -notlike '*\link\*' } | ForEach-Object { $_.FullName.Substring($mixed.Length + 1) } | Sort-Object)
    $expected = @('Data\maps.bin', 'Game.exe', 'assets\of the game.png', 'models\My--Voice\model.safetensors', 'refs\mine.wav', 'server\engines\mine\engine.json', 'server\lexicon - Copy.txt', 'server\lexicon.txt' | Sort-Object)
    Check "Remove-KitParts: only the kit's own goes, and nothing behind a link" (($left -join '|') -eq ($expected -join '|') -and (Get-Text (Join-Path $far 'one.txt')) -eq 'far away') ($left -join '|')
    Check 'Remove-KitParts: the folders of the kit that are empty then go too' (-not (Test-Path -LiteralPath (Join-Path $mixed 'venv')) -and -not (Test-Path -LiteralPath (Join-Path $mixed 'python')) -and
        -not (Test-Path -LiteralPath (Join-Path $mixed 'assets\fonts')))
    $plain = Join-Path $pf 'Plain'
    New-Kit $plain
    # with what an install by the app's own installer leaves when it is stopped
    foreach ($rel in 'kit-version.txt.new', 'Koaxia TTS.exe.new', 'kafka_sapi.new.dll', 'removed-4711-1766489000123.exe', 'server\kafka_server.py.new', 'assets\kafka_hero.png.new',
                     'refs\kafka_ref_clean.wav.copying') { Write-Stub (Join-Path $plain $rel) 'half written' }
    # and half of a move from another drive
    foreach ($rel in 'models.copying\My--Voice\model.safetensors', "$SetAsideName.copying\notes.txt") { Write-Stub (Join-Path $plain $rel) 'half written' }
    Check 'what a stopped install leaves is the kit''s too' (@(Get-PlayersThings $plain).Count -eq 0) (@(Get-PlayersThings $plain) -join '|')
    Remove-KitParts $plain
    Check 'Remove-KitParts: a folder with nothing else in it goes' (-not (Test-Path -LiteralPath $plain)) (@(Get-ChildItem -LiteralPath $plain -Recurse -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName }) -join ', ')

    # ---- Uninstall also clears what the app's own installer downloaded ----------------------------------------------
    if ($Engine -eq 'ps') {   # (that installer's own uninstall: update_checks.ps1)
    $savedData = $env:ProgramData
    $env:ProgramData = Join-Path $root 'ProgramData'
    $data = Join-Path $env:ProgramData 'KafkaTTS'
    try {
        New-Item -ItemType Directory -Force -Path $env:ProgramData | Out-Null
        [void][IO.Directory]::CreateDirectory($data, (New-AdminOnlyAcl))
        $files = 'install-live.log', 'removed-12-34.exe', 'setup-12-1\setup.exe', 'tmp\pip\x.whl', 'update\kit\K\models\big.bin', 'wine-key-backup.reg'
        foreach ($rel in $files) { Write-Stub (Join-Path $data $rel) 'x' }
        Remove-InstallerData
        Check 'Remove-InstallerData: downloads and temporary files go, the log and the Wine key stay' ((@(Get-ChildItem -LiteralPath $data -Force | ForEach-Object { $_.Name } | Sort-Object) -join '|') -eq 'install-live.log|wine-key-backup.reg')
        Write-Stub (Join-Path $data 'update\big.bin') 'x'
        Open-Folder $data
        Remove-InstallerData
        Check 'Remove-InstallerData: nothing in a folder others could have made' (Test-Path -LiteralPath (Join-Path $data 'update\big.bin'))
    } finally { $env:ProgramData = $savedData }
    }

    # ---- A clean reinstall keeps what is not the kit's in server\ ----------------------------------------------------
    $again = Join-Path $pf 'Again'
    New-Kit $again
    Add-Mine $again
    Write-Stub (Join-Path $again 'server\old lexicons\2025.txt') 'an old one'
    Write-Stub (Join-Path $again 'pyvenv.cfg') 'home = D:\Another Python'
    Reset-Known
    $said = @(Remove-KitCode $again 6>&1 3>&1) -join "`n"
    Check "Remove-KitCode: the server's code goes, a copy of the lexicon and a folder of the player's stay and are named" (-not (Test-Path -LiteralPath (Join-Path $again 'server\kafka_server.py')) -and
        -not (Test-Path -LiteralPath (Join-Path $again 'server\kafkatts')) -and (Get-Text (Join-Path $again 'server\lexicon - Copy.txt')) -eq "mine=myne`n" -and
        (Get-Text (Join-Path $again 'server\old lexicons\2025.txt')) -eq 'an old one' -and $said -match 'lexicon - Copy\.txt' -and $said -match 'old lexicons') $said
    Check "Remove-KitCode: a pyvenv.cfg right in the folder is set aside and named" (-not (Test-Path -LiteralPath (Join-Path $again 'pyvenv.cfg')) -and
        (Get-Text (Join-Path $again "$SetAsideName\pyvenv.cfg")) -eq 'home = D:\Another Python' -and $said -match 'moved .*pyvenv\.cfg to ' -and (Get-MovedAsideNote $again) -like 'pyvenv.cfg in *') "$said [$(Get-MovedAsideNote $again)]"

    # ---- The first lock of a folder: what is not the kit's is set aside ---------------------------------------------
    $open = Join-Path $root 'Open\Kafka'
    New-Kit $open
    Add-Mine $open
    foreach ($rel in 'My Tool.exe', 'server\mine.py') { Write-Stub (Join-Path $open $rel) "my own $rel" }
    Write-Stub (Join-Path $open 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"   # made from the PC's Python: whose python\ this is, is not known
    Write-Stub (Join-Path $open 'notes.txt') 'my notes'
    Reset-Known $open
    $said = @(Protect-InstallFolder $open 6>&1 3>&1) -join "`n"
    $aside = Join-Path $open $SetAsideName
    Check "Protect-InstallFolder: the player's program and everything of theirs beside the server's code is set aside, whole and named" ($said -match 'changed' -and
        (Get-Text (Join-Path $aside 'My Tool.exe')) -eq 'my own My Tool.exe' -and (Get-Text (Join-Path $aside 'server\mine.py')) -eq 'my own server\mine.py' -and
        (Get-Text (Join-Path $aside 'server\lexicon - Copy.txt')) -eq "mine=myne`n" -and $said -match 'My Tool\.exe' -and -not (Test-Path -LiteralPath (Join-Path $open 'server\mine.py'))) $said
    Check "Protect-InstallFolder: a python\ that may be another program's is set aside too, the kit's environment goes" ((Get-Text (Join-Path $aside 'python\python.exe')) -eq "the kit's python\python.exe" -and
        -not (Test-Path -LiteralPath (Join-Path $open 'python')) -and -not (Test-Path -LiteralPath (Join-Path $open 'venv')))
    Check "Protect-InstallFolder: the kit's own code goes, notes and the lexicon stay where they are" (-not (Test-Path -LiteralPath (Join-Path $open 'common.ps1')) -and
        (Get-Text (Join-Path $open 'notes.txt')) -eq 'my notes' -and (Get-Text (Join-Path $open 'server\lexicon.txt')) -match 'myne')
    Reset-Known $open   # a run that stopped here has told nobody: the next one does
    Check 'the end of the install names what was set aside, and where, also when an earlier run did it' ((Get-MovedAsideNote $open) -match 'My Tool\.exe' -and (Get-MovedAsideNote $open).Contains($aside)) (Get-MovedAsideNote $open)
    $busy = Join-Path $open 'Busy.exe'
    Write-Stub $busy 'in use'
    $held = [IO.File]::Open($busy, 'Open', 'Read', 'None')
    try { Move-Aside $busy $open 'x' 3>$null; $threw = '' } catch { $threw = "$_" } finally { $held.Dispose() }
    Check 'Move-Aside: one that is in use is named' ($threw.Contains($busy) -and $threw -match 'close what uses it') $threw
    Remove-Item -LiteralPath $busy -Force
    Open-Folder $open
    Write-Stub (Join-Path $open 'My Tool.exe') 'a second one'
    $weights = Join-Path $root 'Anybody\weights.bin'
    $linked = 'models\Linked--Voice\model.safetensors'
    if ($Engine -eq 'rust') {   # (the script leaves a file with a second name where it is, and deletes one named venv)
        Write-Stub $weights 'my other voice'
        Write-Stub (Join-Path (Split-Path (Join-Path $open $linked)) 'config.json') 'its settings'
        New-Item -ItemType HardLink -Path (Join-Path $open $linked) -Target $weights | Out-Null
        Write-Stub (Join-Path $open 'venv') 'a file of mine'
    }
    Check "a folder that was opened again is locked again, its 'set aside' folder with it" ((Get-InstallFolderProblem $open) -eq '') (Get-InstallFolderProblem $open)
    [void](Protect-InstallFolder $open 6>$null 3>$null)
    Check 'Protect-InstallFolder: a second one by the same name replaces neither' ((Get-Text (Join-Path $aside 'My Tool.exe')) -eq 'my own My Tool.exe' -and (Get-Text (Join-Path $aside 'My Tool.exe (2)')) -eq 'a second one')
    if ($Engine -eq 'rust') {
        Check "Protect-InstallFolder: a voice whose file has a second name elsewhere (a hard link) is set aside whole, not deleted" ((Get-Text (Join-Path $aside $linked)) -eq 'my other voice' -and (Get-Text $weights) -eq 'my other voice' -and
            (Get-Text (Join-Path (Split-Path (Join-Path $aside $linked)) 'config.json')) -eq 'its settings' -and -not (Test-Path -LiteralPath (Split-Path (Join-Path $open $linked))) -and (Get-MovedAsideNote $open) -match 'model') (Get-MovedAsideNote $open)
        Check "Protect-InstallFolder: a file by the name of a folder of the kit's too" ((Get-Text (Join-Path $aside 'venv')) -eq 'a file of mine')
        Open-Folder $open
        foreach ($rel in 'venv\Scripts\python.exe', 'python\python.exe') { Write-Stub (Join-Path $open $rel) 'of another program' }
        Write-Stub (Join-Path $open 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"
        [void](Protect-InstallFolder $open 6>$null 3>$null)
        Check "Protect-InstallFolder: another program's environment is set aside, and its Python" ((Get-Text (Join-Path $aside 'venv (2)\Scripts\python.exe')) -eq 'of another program' -and
            (Get-Text (Join-Path $aside 'python (2)\python.exe')) -eq 'of another program' -and -not (Test-Path -LiteralPath (Join-Path $open 'venv')) -and -not (Test-Path -LiteralPath (Join-Path $open 'python')))
    }

    # ---- An update into a folder that exists: links between the two ---------------------------------------------------
    $old = Join-Path $pf 'KafkaTTS'
    $new = Join-Path $pf 'Koaxia TTS'
    New-Kit $old
    Add-Mine $old
    Write-Stub (Join-Path $new 'kit-version.txt') 'kit-v0.13.5'
    New-Junction (Join-Path $new 'models') (Join-Path $old 'models')
    New-Junction (Join-Path $new 'refs') (Join-Path $old 'refs')
    Reset-Known $old
    Invoke-Move $old $new
    Check "models\ and refs\ that are links into the old folder: the old folder stays with the only copy" ((Get-Text (Join-Path $old 'models\My--Voice\model.safetensors')) -eq 'my voice' -and
        (Get-Text (Join-Path $old "$model\model.safetensors")) -like "the kit's*" -and (Get-Text (Join-Path $old 'refs\mine.wav')) -eq 'my clip' -and $said -match 'is, or is reached through, a link') $said
    Check 'and the next install looks into it again' (@(Get-EarlierKitFolders $new) -contains $old -and @(Get-MovedFrom) -contains $old -and (Get-EarlierLeftNote).Contains($old))
    Check "it has no uninstaller any more (that would take the new install), but still says whose it is" (-not (Test-Path -LiteralPath (Join-Path $old 'Uninstall.cmd')) -and
        -not (Test-Path -LiteralPath (Join-Path $old 'uninstall.ps1')) -and (Test-KitFolder $old))
    foreach ($link in 'models', 'refs') { [IO.Directory]::Delete((Join-Path $new $link), $false) }
    Reset-Known $new
    Invoke-Move $old $new
    Check 'without the links all of it moves, the copy of the lexicon and the edits too, and the old folder goes' (-not (Test-Path -LiteralPath $old) -and
        (Get-Text (Join-Path $new 'models\My--Voice\model.safetensors')) -eq 'my voice' -and (Get-Text (Join-Path $new 'refs\mine.wav')) -eq 'my clip' -and
        (Get-Text (Join-Path $new 'server\lexicon - Copy.txt')) -eq "mine=myne`n" -and (Get-Text (Join-Path $new 'server\lexicon.txt')) -match 'myne' -and
        (Test-Path -LiteralPath (Join-Path $new 'server\engines\mine\engine.json')) -and @(Get-MovedFrom).Count -eq 0) $said

    # One model that is a link, one file that is a link, and one that is another by the same size
    New-Kit $old
    Add-Mine $old
    foreach ($name in 'A--one', 'B--two', 'C--three') { Write-Stub (Join-Path $old "models\$name\model.safetensors") "whole $name" }
    New-Junction (Join-Path $new 'models\A--one') (Join-Path $old 'models\A--one')
    New-Item -ItemType Directory -Force -Path (Join-Path $new 'models\B--two') | Out-Null
    New-Item -ItemType SymbolicLink -Path (Join-Path $new 'models\B--two\model.safetensors') -Target (Join-Path $old 'models\B--two\model.safetensors') | Out-Null
    Write-Stub (Join-Path $new 'models\C--three\model.safetensors') ('0' * 'whole C--three'.Length)
    Write-Stub (Join-Path $old 'refs\second.wav') 'my second clip'
    Write-Stub (Join-Path $old 'refs\mine.wav') 'another by this name'
    Write-Stub (Join-Path $old 'refs\kafka_ref_clean.wav') 'my own voice'
    Write-Stub (Join-Path $old "$model\.cache\huggingface\download\config.json.metadata") 'of huggingface_hub'
    foreach ($n in 1..45) { Write-Stub (Join-Path $new "refs\clip $n.wav") 'one'; Write-Stub (Join-Path $old "refs\clip $n.wav") 'two' }
    Reset-Known $new
    Invoke-Move $old $new
    Check 'a model that is a link, or whose file is one, or that was cut short at its full size: the old one stays' ((Get-Text (Join-Path $old 'models\A--one\model.safetensors')) -eq 'whole A--one' -and
        (Get-Text (Join-Path $old 'models\B--two\model.safetensors')) -eq 'whole B--two' -and (Get-Text (Join-Path $old 'models\C--three\model.safetensors')) -eq 'whole C--three')
    $named = @($said.Substring([Math]::Max(0, $said.IndexOf("$old stays, because"))) -split "`n" | Where-Object { $_ -like "    $old\*" })
    $missing = @(@('models\A--one', 'models\B--two\model.safetensors', 'models\C--three\model.safetensors', 'refs\mine.wav', 'refs\kafka_ref_clean.wav') + @(1..45 | ForEach-Object { "refs\clip $_.wav" }) |
        Where-Object { $named -notcontains "    $old\$_" })
    Check 'all of what stays is named, not only the first, and nothing else' ($missing.Count -eq 0 -and $named.Count -eq 50) "$($missing -join ', ') of $($named.Count)"
    Check 'a clip the new folder does not have moves there, beside its own' ((Get-Text (Join-Path $new 'refs\second.wav')) -eq 'my second clip' -and -not (Test-Path -LiteralPath (Join-Path $old 'refs\second.wav')))
    foreach ($link in 'models\A--one') { [IO.Directory]::Delete((Join-Path $new $link), $false) }
    Remove-Item -LiteralPath (Join-Path $new 'models\B--two\model.safetensors') -Force

    # ---- One folder by two paths --------------------------------------------------------------------------------------
    $free = @('Q', 'R', 'S', 'T', 'U', 'V' | Where-Object { -not (Test-Path -LiteralPath "$($_):\") })[0]
    Invoke-Quiet { & $substExe "$($free):" $pf } | Out-Null
    $substDrive = "$($free):"
    Reset-Known $new
    $before = @(Get-ChildItem -LiteralPath $new -Recurse -Force).Count
    Invoke-Move $new "$substDrive\Koaxia TTS"
    Check 'the install folder by another drive letter (subst): nothing moves and nothing goes' ($before -gt 5 -and @(Get-ChildItem -LiteralPath $new -Recurse -Force).Count -eq $before -and -not $moved) "$before before: $said"
    Invoke-Quiet { & $substExe $substDrive /D } | Out-Null
    $substDrive = ''
    Remove-KitTree $old
    Remove-KitTree $new

    # ---- What is the same in both folders is no reason to keep the old one -----------------------------------------------
    New-Kit $old
    New-Kit $new
    foreach ($f in $old, $new) { Write-Stub (Join-Path $f 'server\engines\mine\engine.json') '{"id": "mine"}'; Write-Stub (Join-Path $f 'server\lexicon - Copy.txt') 'mine=myne' }
    Write-Stub (Join-Path $old "$model\.cache\huggingface\download\config.json.metadata") 'of huggingface_hub'
    Write-Stub (Join-Path $old 'refs\desktop.ini') 'of Explorer'
    Write-Stub (Join-Path $old 'server\lexicon.txt') "raid=rayd`nmine=myne`n"
    Reset-Known $new
    Invoke-Move $old $new
    Check 'edits to the lexicon take the place of one that has none' ((Get-Text (Join-Path $new 'server\lexicon.txt')) -match 'myne') (Get-Text (Join-Path $new 'server\lexicon.txt'))
    Check 'a voice engine and a file that the player copied over, and what a model download leaves, keep nothing back' (-not (Test-Path -LiteralPath $old) -and @(Get-MovedFrom).Count -eq 0 -and (Get-EarlierLeftNote) -eq '' -and
        (Test-Path -LiteralPath (Join-Path $new 'server\engines\mine\engine.json'))) $said
    # Something in the old folder is in use
    New-Kit $old
    Reset-Known $new
    $held = [IO.File]::Open((Join-Path $old 'venv\Scripts\python.exe'), 'Open', 'Read', 'None')
    try { Invoke-Move $old $new } finally { $held.Dispose() }
    Check 'with a file in use in the old folder the rest of it goes, and the next install still knows whose it is' ((Test-KitFolder $old) -and -not (Test-Path -LiteralPath (Join-Path $old 'server')) -and
        @(Get-EarlierKitFolders $new) -contains $old -and (Get-EarlierLeftNote).Contains($old)) "$said [$(@(Get-MovedFrom) -join '|')]"
    Invoke-Move $old $new
    Check 'and takes the last of it away' (-not (Test-Path -LiteralPath $old) -and @(Get-MovedFrom).Count -eq 0) $said
    # The kit's Python in use, and none in the new folder yet
    Remove-KitTree $new
    New-Kit $old
    New-Item -ItemType Directory -Force -Path $new | Out-Null
    Reset-Known $old
    $held = [IO.File]::Open((Join-Path $old 'python\python.exe'), 'Open', 'Read', 'None')
    try { Invoke-Move $old $new } finally { $held.Dispose() }
    $stayed = (Get-VenvHome (Join-Path $old 'venv')) -ieq (Join-Path $old 'python') -and -not (Test-Path -LiteralPath (Join-Path $new 'venv'))
    Invoke-Move $old $new
    Check 'a Python environment whose Python is in use stays with it, and the next install moves both' ($stayed -and (Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and
        (Test-Path -LiteralPath (Join-Path $new 'python\python.exe')) -and -not (Test-Path -LiteralPath $old)) "stayed: $stayed; $said"
    # models\ of the old folder is a link to a bigger drive, and the new one has its own by now
    New-Kit $old
    Remove-KitTree (Join-Path $old 'models')
    Write-Stub (Join-Path $far 'voices\My--Voice\model.safetensors') 'my voice'
    New-Junction (Join-Path $old 'models') (Join-Path $far 'voices')
    Reset-Known $new
    Invoke-Move $old $new
    Check 'an old folder whose models\ is a link to another place stays, and is named: nothing else leads there' ((Test-LinkPath (Join-Path $old 'models')) -and @(Get-MovedFrom) -contains $old -and
        "$said`n".Contains("`n    $old\models`n")) $said
    [IO.Directory]::Delete((Join-Path $old 'models'), $false)
    Remove-KitTree $old
    Remove-KitTree $new

    # ---- A new install inside the old one, and an old one in a game's folder ------------------------------------------
    $chosen = Join-Path $pf 'My Kafka'
    New-Kit $chosen
    Add-Mine $chosen
    $inside = Join-Path $chosen 'Koaxia TTS'
    Reset-Known $chosen
    Check 'a new folder inside the old install: the old one is found' (@(Get-EarlierKitFolders $inside) -contains $chosen)
    Reset-Known $inside
    Check 'also when an earlier kit made that one (0.13.4 and 0.13.5 did)' (@(Get-EarlierKitFolders $inside) -contains $chosen)
    Reset-Known $chosen
    Write-Stub (Join-Path $inside 'kit-version.txt') 'unfinished'   # (a run that stopped made it)
    Invoke-Move $chosen $inside
    Check 'a new folder inside the old install: everything moves in, and only the new one is left' ((Get-Text (Join-Path $inside 'models\My--Voice\model.safetensors')) -eq 'my voice' -and
        (Get-Text (Join-Path $inside "$model\model.safetensors")) -like "the kit's*" -and (Get-Text (Join-Path $inside 'refs\mine.wav')) -eq 'my clip' -and (Test-Path -LiteralPath (Join-Path $inside 'server\engines\mine\engine.json')) -and
        (@(Get-ChildItem -LiteralPath $chosen -Force | ForEach-Object { $_.Name }) -join '|') -eq 'Koaxia TTS') (@(Get-ChildItem -LiteralPath $chosen -Force | ForEach-Object { $_.Name }) -join '|')
    $home_ = Get-VenvHome (Join-Path $inside 'venv')
    Check 'and its Python environment finds its Python there' ($home_ -ieq (Join-Path $inside 'python') -and (Test-Path -LiteralPath (Join-Path $home_ 'python.exe'))) $home_
    Remove-KitTree $chosen
    Remove-KitTree $mixed
    # (it has models and a Piper of its own, in folders that have the names of the kit's)
    $games = @('Game.exe', 'Data\maps.bin', 'models\llama-3\weights.bin', 'models\big.safetensors', 'piper\piper.exe', 'server\its.cfg')
    foreach ($rel in $games) { Write-Stub (Join-Path $mixed $rel) 'the game' }
    New-Kit $mixed
    Add-Mine $mixed
    Write-Stub (Join-Path $mixed 'refs\kafka_ref_clean.wav') 'my own voice'
    Write-Stub (Join-Path $new 'models\My--Voice\model.safetensors') 'another by this name'
    Reset-Known $mixed
    Invoke-Move $mixed $new
    $unnamed = @('models\My--Voice\model.safetensors', 'models\llama-3', 'models\big.safetensors', 'piper\piper.exe', 'server\its.cfg', 'refs\mine.wav' | Where-Object { -not "$said`n".Contains("`n    $mixed\$_`n") })
    Check "out of a game's folder, when something of the player's could not move: what may be the game's is named too" ($said -match 'stays, because these could not move' -and $said -match "may be another program's" -and $unnamed.Count -eq 0 -and @(Get-MovedFrom) -contains $mixed) ($unnamed -join '|')
    Remove-KitTree (Join-Path $new 'models\My--Voice')
    Reset-Known $new
    Set-MovedFrom $mixed $true
    Invoke-Move $mixed $new
    $left = @(Get-ChildItem -LiteralPath $mixed -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($mixed.Length + 1) } | Sort-Object) -join '|'
    $expected = @($games + 'refs\mine.wav' + 'server\lexicon - Copy.txt' | Sort-Object) -join '|'
    Check "out of a game's folder: the game's own models and Piper stay with it, and what may be the player's" ($left -eq $expected -and @($games | Where-Object { (Get-Text (Join-Path $mixed $_)) -ne 'the game' }).Count -eq 0) $left
    Check "and the kit, its models and what has their names moved" ((Get-Text (Join-Path $new 'models\My--Voice\model.safetensors')) -eq 'my voice' -and (Get-Text (Join-Path $new "$model\model.safetensors")) -like "the kit's*" -and
        (Get-Text (Join-Path $new 'refs\kafka_ref_clean.wav')) -eq 'my own voice' -and (Get-Text (Join-Path $new 'piper\en_US-kafka-medium.onnx')) -like "the kit's*" -and (Get-Text (Join-Path $new 'server\lexicon.txt')) -match 'myne' -and
        (Test-Path -LiteralPath (Join-Path $new 'server\engines\mine\engine.json')) -and @(Get-ChildItem -LiteralPath (Join-Path $new 'models') -Force).Count -eq 2) (@(Get-Contents $new) -join '|')
    Check 'all of what stays is named, and the end of the install says where' ($said -match "What no kit put there stays:\n(.*\n)*    Game\.exe" -and $said -match '    models\\llama-3' -and $said -match '    piper\\piper\.exe' -and $said -match '    refs\\mine\.wav' -and
        (Get-EarlierLeftNote).Contains($mixed) -and @(Get-MovedFrom).Count -eq 0) $said
    Remove-KitTree $new
    New-Kit $old
    Write-Stub (Join-Path $old 'my clips\one.wav') 'my clip'
    Reset-Known $old
    Invoke-Move $old $new
    Check "a folder by the kit's own name moves whole, with the player's folder in it" ((Get-Text (Join-Path $new 'my clips\one.wav')) -eq 'my clip' -and -not (Test-Path -LiteralPath $old)) $said
    Remove-KitTree $new

    # ---- A move that stops part way is picked up again -----------------------------------------------------------------
    $from = Join-Path $root 'Games\Kafka'
    $to = Join-Path $root 'Elsewhere\Kafka'
    New-Kit $from
    Add-Mine $from
    Reset-Known $from
    $realMove = ${function:Move-KitItem}
    $script:stopAt = 0
    function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl, [scriptblock]$Placed = { }) {
        # The window is closed while the second thing moves
        if (++$script:stopAt -ge 2) { throw 'closed' }
        return (& $realMove $Item $Target -ResetAcl:$ResetAcl -Placed $Placed)
    }
    $env:KAFKA_APP_TEST_STOP_MOVE = '2'   # (the same in the exe)
    Invoke-Move $from $to
    Remove-Item Env:KAFKA_APP_TEST_STOP_MOVE
    Set-Item function:Move-KitItem $realMove
    Check 'a move that stopped: the new folder is the install folder now, and the old one is remembered' ((Get-RegValue $SettingsKey 'InstallDir') -ieq $to -and @(Get-MovedFrom) -contains $from -and (Test-KitFolder $to) -and (Resolve-KitInstallDir '') -ieq $to) $said
    $third = Join-Path $root 'Third\Kafka'
    Check 'the next install finds both, also when it is given a third folder' ((@(Get-EarlierKitFolders $third | Sort-Object) -join '|') -ieq (@($from, $to | Sort-Object) -join '|')) (@(Get-EarlierKitFolders $third) -join '|')
    Invoke-Move $from $to
    Check 'and the rest moves: nothing is left in the old folder or in the list' ((Get-Text (Join-Path $to 'models\My--Voice\model.safetensors')) -eq 'my voice' -and (Get-Text (Join-Path $to 'refs\mine.wav')) -eq 'my clip' -and
        -not (Test-Path -LiteralPath $from) -and @(Get-MovedFrom).Count -eq 0) $said
    Check 'what was set aside in the old folder came along, and is named where it is now' ((Get-Text (Join-Path $to 'set aside\server\lexicon - Copy.txt')) -eq "mine=myne`n" -and
        (Get-MovedAsideNote $to).Contains((Join-Path $to $SetAsideName)) -and (Test-Path -LiteralPath (Join-Path $to 'server\engines\mine\engine.json.off'))) (Get-MovedAsideNote $to)

    # Between the kit's Python and the environment made from it: that names the new place already, so it is still a whole one
    New-Kit $old
    New-Item -ItemType Directory -Force -Path $new | Out-Null
    Reset-Known $old
    function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl, [scriptblock]$Placed = { }) {
        if ((Split-Path $Item -Leaf) -eq 'venv') { throw 'closed' }
        return (& $realMove $Item $Target -ResetAcl:$ResetAcl -Placed $Placed)
    }
    $env:KAFKA_APP_TEST_STOP_MOVE = 'venv'
    Invoke-Move $old $new
    Remove-Item Env:KAFKA_APP_TEST_STOP_MOVE
    Set-Item function:Move-KitItem $realMove
    $home_ = Get-VenvHome (Join-Path $old 'venv')
    Check "a move that stopped after the kit's Python: the environment, still in the old folder, finds it" ($home_ -ieq (Join-Path $new 'python') -and (Test-Path -LiteralPath (Join-Path $home_ 'python.exe')) -and -not (Test-Path -LiteralPath (Join-Path $old 'python'))) $home_
    Invoke-Move $old $new
    Check 'and it moves with the next one' ((Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and (Test-Path -LiteralPath (Join-Path $new 'venv\.kafka-ok')) -and -not (Test-Path -LiteralPath $old)) $said
    Remove-KitTree $new

    # ---- Two earlier installs, one inside the other, as 0.13.4 and 0.13.5 could make them ---------------------------------
    # The window is closed while the first one moves
    $user = "$env:USERDOMAIN\$env:USERNAME"
    foreach ($folder in $chosen, $inside) { New-Kit $folder }
    Write-Stub (Join-Path $chosen 'refs\mine.wav') 'my clip'
    Write-Stub (Join-Path $inside 'refs\second.wav') 'my second clip'
    Write-Stub (Join-Path $new 'kit-version.txt') 'kit-v0.13.5'
    Reset-Known $inside
    if ($Engine -eq 'ps') {
        $realFolderMove = ${function:Move-EarlierKitFolder}
        $script:stopAt = 0
        function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl, [scriptblock]$Placed = { }) {
            if (++$script:stopAt -ge 2) { throw 'closed' }
            return (& $realMove $Item $Target -ResetAcl:$ResetAcl -Placed $Placed)
        }
        function Move-EarlierKitFolder([string]$From, [string]$To) {
            if ($From -ine $inside) { throw 'closed: nothing runs after it' }
            return (& $realFolderMove -From $From -To $To)
        }
    }
    $env:KAFKA_APP_TEST_STOP_MOVE = '1'
    try { [void](Remove-EarlierKits -InstallDir $new -User $user -MoveFrom @(Get-EarlierKitFolders $new)) } catch { }
    Remove-Item Env:KAFKA_APP_TEST_STOP_MOVE
    if ($Engine -eq 'ps') {
        Set-Item function:Move-KitItem $realMove
        Set-Item function:Move-EarlierKitFolder $realFolderMove
    }
    $known = @(Get-EarlierKitFolders $new)
    Check 'two earlier installs, and the move of the first stops: the next install finds both' (($known -join '|') -ieq "$inside|$chosen") ($known -join '|')
    [void](Remove-EarlierKits -InstallDir $new -User $user -MoveFrom $known)
    Check 'and everything in both moves' ((Get-Text (Join-Path $new 'refs\mine.wav')) -eq 'my clip' -and (Get-Text (Join-Path $new 'refs\second.wav')) -eq 'my second clip' -and
        -not (Test-Path -LiteralPath $chosen) -and @(Get-MovedFrom).Count -eq 0) (@(Get-MovedFrom) -join '|')
    Set-MovedFrom $chosen $true
    [void](Remove-EarlierKits -InstallDir $new -User $user -MoveFrom @())
    Check 'an earlier folder that is not there stays known: another disk may have its letter today' (@(Get-MovedFrom) -contains $chosen) (@(Get-MovedFrom) -join '|')
    Set-MovedFrom $chosen $false
    Remove-KitTree $new

    $gone = @('Q', 'R', 'S', 'T', 'U', 'V' | Where-Object { -not (Test-Path -LiteralPath "$($_):\") })[0] + ':\Kafka'
    # ---- A file of the old install that is open while the update moves out of it ----------------------------------------------
    $marks = $KitMarks + @(if ($Engine -eq 'rust') { 'common.ps1' })   # (the exe keeps what the uninstaller needs, too)
    foreach ($name in 'My voice', 'Mixed Game') {
        $earlier = Join-Path $pf $name
        if (Test-Path -LiteralPath $earlier) { Remove-KitTree $earlier }
        if ($name -eq 'Mixed Game') { Write-Stub (Join-Path $earlier 'Game.exe') 'the game' }
        New-Kit $earlier
        Reset-Known $earlier
        $held = [IO.File]::Open((Join-Path $earlier $AppExeName), 'Open', 'Read', 'None')
        try { Invoke-Move $earlier $new } finally { $held.Dispose() }
        $left = @(Get-Contents $earlier | Sort-Object) -join '|'
        $expected = @($marks + $AppExeName + @(if ($name -eq 'Mixed Game') { 'Game.exe' }) | Sort-Object) -join '|'
        $named = if ($name -eq 'Mixed Game') { $said -match "still in use, and left: .*$([regex]::Escape($AppExeName))" -and "$said`n" -match "What no kit put there stays:\n    Game\.exe\n" } else { $said -match 'could not remove what is left of .*(is still|is it) in use' }
        Check "$($name): a file that is open stays, with what marks the folder as the kit's, and is named as what it is" ($left -eq $expected -and $named) "[$left] $said"
        Check "$($name): the next install knows the folder" (@(Get-MovedFrom) -contains $earlier -and @(Get-EarlierKitFolders $new) -contains $earlier) (@(Get-MovedFrom) -join '|')
        $script:EarlierLeft = @()
        Invoke-Move $earlier $new
        $left = @(Get-Contents $earlier) -join '|'
        Check "$($name): and takes the rest away" ($left -eq $(if ($name -eq 'Mixed Game') { 'Game.exe' } else { '' }) -and @(Get-MovedFrom).Count -eq 0) "[$left] $said"
        if (Test-Path -LiteralPath $earlier) { Remove-KitTree $earlier }
        Remove-KitTree $new
    }
    # A link in the old folder that leads into the new one (the player made room on the disk before): nothing is lost with it
    foreach ($linked in 'models', 'models\My--Voice') {
        New-Kit $old
        New-Kit $new
        Write-Stub (Join-Path $new 'models\My--Voice\model.safetensors') 'my voice'
        if ($linked -eq 'models') { Remove-KitTree (Join-Path $old 'models') }
        New-Junction (Join-Path $old $linked) (Join-Path $new $linked)
        Reset-Known $new
        Invoke-Move $old $new
        Check "an old folder whose $linked is a link into the new one goes, and what that leads to stays" (-not (Test-Path -LiteralPath $old) -and @(Get-MovedFrom).Count -eq 0 -and (Get-EarlierLeftNote) -eq '' -and
            (Get-Text (Join-Path $new 'models\My--Voice\model.safetensors')) -eq 'my voice' -and (Get-Text (Join-Path $new "$model\model.safetensors")) -like "the kit's*") $said
        Remove-KitTree $new
    }
    # Two installs, one inside the other, and the Python of the inner one is in use: its environment goes on naming that one while
    # the Python of the outer one moves
    foreach ($folder in $chosen, $inside) { New-Kit $folder }
    New-Item -ItemType Directory -Force -Path $new | Out-Null
    Reset-Known $inside
    Set-MovedFrom $chosen $true
    $held = [IO.File]::Open((Join-Path $inside 'python\python.exe'), 'Open', 'Read', 'None')
    try { foreach ($folder in $inside, $chosen) { Invoke-Move $folder $new } } finally { $held.Dispose() }
    $names = Get-VenvHome (Join-Path $inside 'venv')
    Check 'an environment whose own Python is in use names that one still, once the Python of the install around it has moved' ($names -ieq (Join-Path $inside 'python') -and
        (Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python')) "$names; $said"
    foreach ($folder in $inside, $chosen) { Invoke-Move $folder $new }
    Check 'and the next install takes the rest of both away' (@(Get-ChildItem -LiteralPath $chosen -Force -ErrorAction SilentlyContinue).Count -eq 0 -and @(Get-MovedFrom).Count -eq 0 -and
        (Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and (Test-Path -LiteralPath (Join-Path $new 'python\python.exe'))) $said
    foreach ($folder in $chosen, $new) { Remove-KitTree $folder }
    # The python.exe of the kit's own Python was in use when that went to another drive, and the environment is there by now
    $earlier = Join-Path $pf 'Mixed Game'
    New-Kit $earlier
    New-Kit $new
    Remove-KitTree (Join-Path $earlier 'venv')
    Write-Stub (Join-Path $earlier 'My notes.txt') 'my notes'
    Reset-Known $new
    Set-MovedFrom $earlier $true
    Invoke-Move $earlier $new
    Check "the kit's own python\, left because its python.exe was in use, is not taken for another program's" ((@(Get-Contents $earlier) -join '|') -eq 'My notes.txt' -and "$said`n" -match "What no kit put there stays:\n    My notes\.txt\n" -and
        @(Get-MovedFrom).Count -eq 0 -and (Test-Path -LiteralPath (Join-Path $new 'python\python.exe'))) $said
    foreach ($folder in $earlier, $new) { Remove-KitTree $folder }
    # A folder that the kit has left, but for a file that was in use, is no install any more: with a game in it, it is the game's
    Write-Stub (Join-Path $earlier 'kit-version.txt') 'kit-v0.13.6'
    Write-Stub (Join-Path $earlier 'tutorial.html') 'was in use'
    Reset-Known $new
    Set-MovedFrom $earlier $true
    $own = Get-InstallFolderProblem $earlier
    Write-Stub (Join-Path $earlier 'Game.exe') 'the game'
    $why = Get-InstallFolderProblem $earlier
    Write-Stub (Join-Path $earlier 'server\kafka_server.py') 'the server'   # (a move that was cut off: this goes last)
    $still = Get-InstallFolderProblem $earlier
    Check "a folder that the kit has left may be chosen again when it is the kit's alone, and not with a game in it" ($own -eq '' -and $why -like 'has other things in it (Game.exe)*' -and $still -eq '') "[$own] [$why] [$still]"
    Remove-KitTree $earlier
    # The same folder while it is being locked: its program has gone by then too, and nothing has moved yet
    foreach ($rel in 'kit-version.txt', 'My notes.txt', 'models\My--Voice\model.safetensors') { Write-Stub (Join-Path $earlier $rel) 'mine' }
    $why = Get-InstallFolderProblem $earlier
    Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $earlier) -Value 1
    $locking = Get-InstallFolderProblem $earlier
    Clear-LockUnfinished $earlier
    Check 'one whose lock was cut off is locked again, whatever the player has in it' ($why -like 'has other things in it (My notes.txt)*' -and $locking -eq '') "[$why] [$locking]"
    Remove-KitTree $earlier
    # Another program has made an environment there since, and nothing else
    $theirs = 'venv\Scripts\python.exe', 'venv\Lib\site-packages\flask\app.py'
    foreach ($rel in $theirs) { Write-Stub (Join-Path $earlier $rel) 'of another program' }
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"
    foreach ($rel in 'kit-version.txt', 'tutorial.html') { Write-Stub (Join-Path $earlier $rel) 'was in use' }
    New-Kit $new
    $why = Get-InstallFolderProblem $earlier
    Check "nor with another program's environment in it" ($why -like 'has other things in it (venv)*') "[$why]"
    Invoke-Move $earlier $new
    Check 'and what the next install takes away there is only the kit''s' ((@(Get-Contents $earlier) -join '|') -eq 'venv' -and @($theirs | Where-Object { (Get-Text (Join-Path $earlier $_)) -ne 'of another program' }).Count -eq 0 -and
        "$said`n" -match "What no kit put there stays:\n    venv\n" -and @(Get-MovedFrom).Count -eq 0 -and (Test-WholeVenv (Join-Path $new 'venv'))) $said
    foreach ($folder in $earlier, $new) { Remove-KitTree $folder }
    # The player has deleted the folder by hand, as they were told, and uses its name for something else. The installer still remembers it
    Set-MovedFrom $earlier $true
    foreach ($rel in 'server\app.py', 'server\requirements.txt', 'venv\Scripts\python.exe', 'models\base.gguf') { Write-Stub (Join-Path $earlier $rel) 'of another program' }
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"
    $why = Get-InstallFolderProblem $earlier
    Check 'a remembered folder with nothing of the kit in it is asked like any other' ($why -like 'has other things in it (models, server, venv)*') "[$why]"
    Set-MovedFrom $earlier $false
    Remove-KitTree $earlier
    # An environment that a game has made beside the kit gives way where the kit's goes, also when others could change the folder until now
    foreach ($open in $false, $true) {
        New-Kit $earlier
        Remove-KitTree (Join-Path $earlier 'venv')
        foreach ($rel in 'Game.dat', 'venv\Scripts\python.exe', 'venv\Lib\site-packages\flask\app.py') { Write-Stub (Join-Path $earlier $rel) 'of the game' }
        Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"
        if ($open) { Open-Folder $earlier }
        Reset-Known $earlier
        $said = @(Protect-InstallFolder $earlier 3>&1 6>&1 | ForEach-Object { "$_" }) -join "`n"
        $early = Test-Path -LiteralPath (Join-Path $earlier "$SetAsideName\venv")
        $said += "`n" + (@(Remove-KitCode $earlier 3>&1 6>&1 | ForEach-Object { "$_" }) -join "`n")
        Check "an environment of a game's beside the kit is set aside $(if ($open) { 'when the folder is locked' } else { 'where the kit''s own goes' }), not deleted" ($early -eq $open -and -not (Test-Path -LiteralPath (Join-Path $earlier 'venv')) -and
            (Get-Text (Join-Path $earlier "$SetAsideName\venv\Lib\site-packages\flask\app.py")) -eq 'of the game' -and $said -match "may be another program's") $said
        Remove-KitTree $earlier
    }
    # Half of what an old kit made from a Python of the PC's, with nothing else in the folder, is the kit's and goes
    New-Kit $earlier
    Remove-Item -LiteralPath (Join-Path $earlier 'venv\.kafka-ok') -Force
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n"
    Reset-Known $earlier
    $said = @(Remove-KitCode $earlier 3>&1 6>&1 | ForEach-Object { "$_" }) -join "`n"
    Check "half an environment that an old kit made goes" (-not (Test-Path -LiteralPath (Join-Path $earlier 'venv')) -and -not (Test-Path -LiteralPath (Join-Path $earlier $SetAsideName))) $said
    Remove-KitTree $earlier
    # An environment that is not finished: made from the Python beside it, with nothing else in the folder, it is what a stopped install left
    Reset-Known $new
    foreach ($rel in 'venv\Scripts\python.exe', 'python\python.exe') { Write-Stub (Join-Path $earlier $rel) 'x' }
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    $own = Test-KitsVenv $earlier
    Write-Stub (Join-Path $earlier 'Another.exe') 'of another program'
    $beside = Test-KitsVenv $earlier
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $new\python`r`n"   # (its Python has moved, and a run that stopped has told it so)
    $told = Test-KitsVenv $earlier
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $earlier
    Check "an unfinished environment is the kit's where nothing else is, where the kit is installed, or when it names the Python of the installed kit" ($own -and -not $beside -and $told -and (Test-KitsVenv $earlier)) "$own $beside $told $(Test-KitsVenv $earlier)"
    Remove-KitTree $earlier
    # The Python that an environment names is only looked for on this PC
    New-Kit $new
    $whole = Test-WholeVenv (Join-Path $new 'venv')
    $share = "\\localhost\$($new.Substring(0, 1))$" + $new.Substring(2)
    Write-Stub (Join-Path $new 'venv\pyvenv.cfg') "home = $share\python`r`n"
    Check 'an environment whose Python is named by a network path is not whole' ($whole -and -not (Test-WholeVenv (Join-Path $new 'venv'))) "$whole ($share\python\python.exe is there: $(Test-Path -LiteralPath "$share\python\python.exe"))"
    Remove-KitTree $new
    # Environments that conda or an old virtualenv made have no pyvenv.cfg either
    foreach ($rel in 'python.exe', 'conda-meta\history', 'Lib\os.py', '') {
        foreach ($f in 'Scripts\pip.exe', 'Lib\site-packages\six.py', $rel) { if ($f) { Write-Stub (Join-Path $earlier "venv\$f") 'x' } }
        Check "an environment without a pyvenv.cfg $(if ($rel) { "that has $rel is another program's" } else { "and without a Python in it is what is left of the kit's" })" ((Test-KitsVenv $earlier) -eq (-not $rel))
        Remove-KitTree $earlier
    }
    # Another program's environment in the folder of the kit's own name, where the kit's goes again
    New-Kit $earlier
    foreach ($rel in 'Another.exe', 'venv\Scripts\python.exe') { Write-Stub (Join-Path $old $rel) 'of another program' }
    Write-Stub (Join-Path $old 'venv\pyvenv.cfg') "home = $old\python"
    Write-Stub (Join-Path $old 'kit-version.txt') 'kit-v0.13.6'
    Reset-Known $earlier
    Invoke-Move $earlier $old
    Check "another program's environment is set aside before the kit's goes there" ((Get-Text (Join-Path $old "$SetAsideName\venv\Scripts\python.exe")) -eq 'of another program' -and (Test-WholeVenv (Join-Path $old 'venv')) -and
        $said -match "may be another program's" -and -not (Test-Path -LiteralPath $earlier)) $said
    Remove-KitTree $old
    # The kit's Python beside a game: its environment tells whose it is, so that stays with it until both can go
    Write-Stub (Join-Path $earlier 'Game.exe') 'the game'
    New-Kit $earlier
    New-Kit $new
    Reset-Known $new
    $held = [IO.File]::Open((Join-Path $earlier 'python\python.exe'), 'Open', 'Read', 'None')
    try { Invoke-Move $earlier $new } finally { $held.Dispose() }
    $left = @(Get-Contents $earlier | Sort-Object) -join '|'
    Check "the kit's Python beside a game is in use: its environment stays with it, and neither is called another program's" ($left -eq (@($marks + 'Game.exe', 'python', 'venv' | Sort-Object) -join '|') -and
        "$said`n" -match "What no kit put there stays:\n    Game\.exe\n" -and @(Get-MovedFrom) -contains $earlier) "[$left] $said"
    Invoke-Move $earlier $new
    Check 'and the next install takes both away' ((@(Get-Contents $earlier) -join '|') -eq 'Game.exe' -and @(Get-MovedFrom).Count -eq 0) $said
    foreach ($folder in $earlier, $new) { Remove-KitTree $folder }
    # What is left of an environment once a file in it was in use has no pyvenv.cfg any more
    Write-Stub (Join-Path $earlier 'Game.exe') 'the game'
    Write-Stub (Join-Path $earlier 'kit-version.txt') 'kit-v0.13.6'
    Write-Stub (Join-Path $earlier 'venv\Lib\site-packages\torch\lib\c10.dll') 'was in use'
    Write-Stub (Join-Path $earlier 'python\python3.dll') 'was in use'
    Check "Get-KitParts: what is left of the environment is the kit's; of python\ only where that is known" ((@(Get-KitParts $earlier) -join '|') -ieq "$earlier\venv|$earlier\kit-version.txt" -and
        (@(Get-KitParts $earlier -KitsPython) -join '|') -ieq "$earlier\python|$earlier\venv|$earlier\kit-version.txt") (@(Get-KitParts $earlier) -join '|')
    Remove-KitTree $earlier
    # An uninstall left that of the environment and its Python, with the player's models: an install may go there again
    foreach ($rel in 'models\My--Voice\model.safetensors', 'venv\Scripts\python.exe', 'python\python.exe', 'python\python312.dll') { Write-Stub (Join-Path $earlier $rel) 'x' }
    Reset-Known
    $why = Get-InstallFolderProblem $earlier
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    $theirs = Get-InstallFolderProblem $earlier
    Check "a folder with the player's models and what an uninstall left of the kit's environment is fine, one with another program's environment is not" ($why -eq '' -and $theirs -like 'has other things in it (python, venv)*') "[$why] [$theirs]"
    Remove-KitTree $earlier

    # ---- Another program's python\ in a folder that moves whole ----------------------------------------------------------------
    function Get-TheirPython([string]$Folder) { if ($Engine -eq 'ps') { return $script:TheirPython } else { return (Test-TheirPython $Folder) } }   # (the exe asks once all has moved)
    foreach ($whose in 'another program', 'the kit') {
        New-Kit $old
        Write-Stub (Join-Path $old 'Another.exe') 'another program'
        if ($whose -ne 'the kit') { Write-Stub (Join-Path $old 'venv\pyvenv.cfg') "home = $env:SystemDrive\Python312`r`n" }
        Reset-Known $old
        $script:TheirPython = $false
        Invoke-Move $old $new
        Check "a python\ of $whose that comes along: the installer $(if ($whose -eq 'the kit') { 'replaces it' } else { 'knows it is not the kit''s' })" ($said -match 'in one go' -and
            (Test-Path -LiteralPath (Join-Path $new 'python\python.exe')) -and (Get-TheirPython $new) -eq ($whose -ne 'the kit')) $said
        Remove-KitTree $new
    }

    # ... and in the one that the kit's moves into
    $earlier = Join-Path $pf 'My voice'
    New-Kit $earlier
    Write-Stub (Join-Path $mixed 'Game.exe') 'the game'
    Write-Stub (Join-Path $mixed 'python\python.exe') 'the Python of the game'
    Write-Stub (Join-Path $mixed 'kit-version.txt') 'kit-v0.13.4'
    Reset-Known $earlier
    $script:TheirPython = $true   # (as Remove-EarlierKits has asked)
    Invoke-Move $earlier $mixed
    Check "another program's python\ where the kit's goes is set aside before that moves in, so the environment never names it" ((Get-Text (Join-Path $mixed 'set aside\python\python.exe')) -eq 'the Python of the game' -and
        (Get-Text (Join-Path $mixed 'python\python.exe')) -eq "the kit's python\python.exe" -and (Get-VenvHome (Join-Path $mixed 'venv')) -ieq (Join-Path $mixed 'python') -and -not (Get-TheirPython $mixed) -and $said -match "may be another program's") $said
    Remove-KitTree $mixed
    if ($Engine -eq 'rust') {
        # ... with an environment that was made from it, in a folder that the kit had left
        New-Kit $earlier
        foreach ($rel in 'python\python.exe', 'venv\Scripts\python.exe') { Write-Stub (Join-Path $mixed $rel) 'of the game' }
        Write-Stub (Join-Path $mixed 'venv\pyvenv.cfg') "home = $mixed\python`r`n"
        foreach ($rel in 'Game.exe', 'kit-version.txt') { Write-Stub (Join-Path $mixed $rel) 'kit-v0.13.6' }
        Reset-Known $earlier
        Invoke-Move $earlier $mixed
        Check 'both are set aside before the kit is installed there, and neither is taken for the kit''s' (@('python\python.exe', 'venv\Scripts\python.exe' | Where-Object { (Get-Text (Join-Path $mixed "$SetAsideName\$_")) -ne 'of the game' }).Count -eq 0 -and
            (Get-Text (Join-Path $mixed 'python\python.exe')) -eq "the kit's python\python.exe" -and (Get-VenvHome (Join-Path $mixed 'venv')) -ieq (Join-Path $mixed 'python') -and -not (Test-Path -LiteralPath $earlier)) $said
        Remove-KitTree $mixed
        # The server goes first from a folder that the kit leaves, and from one that is being locked: only the first is the game's again
        foreach ($rel in 'Game.exe', 'kit-version.txt') { Write-Stub (Join-Path $mixed $rel) 'kit-v0.13.6' }
        Reset-Known $new
        Set-MovedFrom $mixed $true
        $problems = @(Get-InstallFolderProblem $mixed)
        Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $mixed) -Value 1
        $problems += Get-InstallFolderProblem $mixed
        Check 'a folder that the kit has left is no install any more, and one whose lock was stopped still is' ($problems[0] -like 'has other things in it (Game.exe)*' -and $problems[1] -eq '') ($problems -join '|')
        Remove-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $mixed)
        Remove-KitTree $mixed
    }

    # ---- An environment and its Python come together, and what is left of either gives way ------------------------------------
    # In the new folder: a file of python\ that was in use when the kit left it, and half an environment
    $name = "Spiele f$([char]0xFC)r mich"   # (Python writes pyvenv.cfg as UTF-8 without a mark)
    $earlier = Join-Path $pf $name
    New-Kit $earlier
    Write-Stub (Join-Path $new 'kit-version.txt') 'kit-v0.13.6'
    Write-Stub (Join-Path $new 'python\python312.dll') 'was in use'
    Write-Stub (Join-Path $new 'venv\pyvenv.cfg') 'home = of a run that stopped'
    Reset-Known $earlier
    Invoke-Move $earlier $new
    Check "what is left of a Python and of an environment gives way to the whole ones, out of a folder with letters outside ASCII" ((Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and
        (Test-Path -LiteralPath (Join-Path $new 'venv\.kafka-ok')) -and (Get-Text (Join-Path $new 'python\python.exe')) -eq "the kit's python\python.exe" -and -not (Test-Path -LiteralPath (Join-Path $new 'python\python312.dll')) -and
        -not (Test-Path -LiteralPath $earlier)) $said
    Remove-KitTree $new
    # The Python is here already, with something of the player's beside it, and a file of the old one was in use. The environment, still
    # in the old folder, names the one here
    $earlier = Join-Path $pf 'My voice'
    New-Kit $earlier
    Remove-KitTree (Join-Path $earlier 'python')
    Write-Stub (Join-Path $earlier 'python\python312.dll') 'was in use'
    Write-Stub (Join-Path $earlier 'venv\pyvenv.cfg') "home = $new\python`r`n"
    foreach ($rel in 'python\python.exe', 'python\python312.dll') { Write-Stub (Join-Path $new $rel) 'was in use' }
    foreach ($rel in 'kit-version.txt', 'My notes.txt') { Write-Stub (Join-Path $new $rel) 'mine' }
    Reset-Known $earlier
    Invoke-Move $earlier $new
    Check "a Python that the environment names already is not set aside for what is left of the old one" ((Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and (Test-Path -LiteralPath (Join-Path $new 'python\python.exe')) -and
        -not (Test-Path -LiteralPath (Join-Path $new $SetAsideName)) -and -not (Test-Path -LiteralPath $earlier)) $said
    Remove-KitTree $new
    # An environment that a stopped run left in one folder names a Python in another, which moves on
    New-Kit $earlier
    New-Kit $old
    Remove-KitTree (Join-Path $old 'python')
    Remove-KitTree (Join-Path $earlier 'venv')
    Write-Stub (Join-Path $old 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    New-Item -ItemType Directory -Force -Path $new | Out-Null
    Reset-Known $earlier
    Set-MovedFrom $old $true
    foreach ($folder in $earlier, $old) { Invoke-Move $folder $new }
    Check 'an environment in one earlier folder and its Python in another find each other in the new one' ((Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and (Test-Path -LiteralPath (Join-Path $new 'python\python.exe')) -and
        (Test-Path -LiteralPath (Join-Path $new 'venv\.kafka-ok')) -and -not (Test-Path -LiteralPath $old) -and -not (Test-Path -LiteralPath $earlier)) (Get-VenvHome (Join-Path $new 'venv'))
    Remove-KitTree $new
    if ($Engine -eq 'rust') {
        # ... whatever has the place of that Python there: another program's, or its own copy, when a run was stopped before it could say so
        foreach ($has in "another program's", "the kit's python\python.exe") {
            New-Kit $earlier
            New-Kit $old
            Remove-KitTree (Join-Path $old 'python')
            Remove-KitTree (Join-Path $earlier 'venv')
            Write-Stub (Join-Path $old 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
            Write-Stub (Join-Path $new 'python\python.exe') $has
            foreach ($rel in @('kit-version.txt') + @(if ($has -like 'another*') { 'Another.exe' })) { Write-Stub (Join-Path $new $rel) 'kit-v0.13.6' }
            Reset-Known $earlier
            Set-MovedFrom $old $true
            foreach ($folder in $earlier, $old) { Invoke-Move $folder $new }
            Check "also where $has is in its place" ((Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and (Get-Text (Join-Path $new 'python\python.exe')) -eq "the kit's python\python.exe" -and
                (Test-Path -LiteralPath (Join-Path $new 'venv\.kafka-ok')) -and -not (Test-Path -LiteralPath $old) -and -not (Test-Path -LiteralPath $earlier)) "$(Get-VenvHome (Join-Path $new 'venv')); $said"
            Remove-KitTree $new
        }
    }
    # ... also when the one with the Python moves as a whole
    New-Kit $earlier
    New-Kit $old
    Remove-KitTree (Join-Path $old 'python')
    Remove-KitTree (Join-Path $earlier 'venv')
    Write-Stub (Join-Path $old 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    Reset-Known $earlier
    Set-MovedFrom $old $true
    Invoke-Move $earlier $new
    $whole = $said -match 'in one go'
    Invoke-Move $old $new
    Check 'and when the folder with the Python is renamed as a whole' ($whole -and (Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and (Test-Path -LiteralPath (Join-Path $new 'python\python.exe')) -and
        (Test-Path -LiteralPath (Join-Path $new 'venv\.kafka-ok')) -and -not (Test-Path -LiteralPath $old)) "whole: $whole; $(Get-VenvHome (Join-Path $new 'venv'))"
    Remove-KitTree $new
    # ... and when the new folder has a Python by now, but no environment
    New-Kit $earlier
    New-Kit $old
    Remove-KitTree (Join-Path $old 'python')
    Remove-KitTree (Join-Path $earlier 'venv')
    Write-Stub (Join-Path $old 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    foreach ($rel in 'kit-version.txt', 'python\python.exe') { Write-Stub (Join-Path $new $rel) 'of a run that stopped' }
    Reset-Known $earlier
    Set-MovedFrom $old $true
    foreach ($folder in $earlier, $old) { Invoke-Move $folder $new }
    Check 'also when the new folder has a Python already: the environment gets the one it was made from' ((Test-WholeVenv (Join-Path $new 'venv')) -and (Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and
        (Get-Text (Join-Path $new 'python\python.exe')) -eq "the kit's python\python.exe" -and -not (Test-Path -LiteralPath $old) -and -not (Test-Path -LiteralPath $earlier)) "$(Get-VenvHome (Join-Path $new 'venv')): $(Get-Text (Join-Path $new 'python\python.exe'))"
    Remove-KitTree $new
    # One with a Python of its own is not touched, also in a folder that has the name of the one that moves and more
    $longer = "$earlier too"
    New-Kit $earlier
    Remove-KitTree (Join-Path $earlier 'venv')
    New-Kit $longer
    New-Item -ItemType Directory -Force -Path $new | Out-Null
    Reset-Known $earlier
    Set-MovedFrom $longer $true
    Invoke-Move $earlier $new
    $own = (Get-VenvHome (Join-Path $longer 'venv')) -ieq (Join-Path $longer 'python')
    Invoke-Move $longer $new
    Check 'an environment with a Python of its own keeps that while another folder moves, and comes with it' ($own -and (Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and
        (Test-Path -LiteralPath (Join-Path $new 'python\python.exe')) -and (Test-Path -LiteralPath (Join-Path $new 'venv\.kafka-ok')) -and -not (Test-Path -LiteralPath $longer)) "its own: $own; $(Get-VenvHome (Join-Path $new 'venv'))"
    Remove-KitTree $new
    # Back to the old folder after a run that was closed while its Python went: the environment there names the one that comes back
    New-Kit $earlier
    Remove-KitTree (Join-Path $earlier 'venv')
    New-Kit $new
    Write-Stub (Join-Path $new 'python\python.exe') 'half of it is gone'
    Write-Stub (Join-Path $new 'venv\pyvenv.cfg') "home = $earlier\python`r`n"
    Write-Stub (Join-Path $earlier 'My notes.txt') 'my notes'   # (so whose python\ that is is not known from the folder alone)
    Reset-Known $earlier
    Invoke-Move $earlier $new
    Check 'the Python that the environment names takes the place of what a closed run left there' ((Get-VenvHome (Join-Path $new 'venv')) -ieq (Join-Path $new 'python') -and
        (Get-Text (Join-Path $new 'python\python.exe')) -eq "the kit's python\python.exe" -and (@(Get-Contents $earlier) -join '|') -eq 'My notes.txt') $said
    Remove-KitTree $earlier
    Remove-KitTree $new
    # Beside a game, once the kit has left: an environment that the game made is not the kit's
    Write-Stub (Join-Path $mixed 'Game.exe') 'the game'
    Write-Stub (Join-Path $mixed 'kit-version.txt') 'kit-v0.13.6'
    foreach ($rel in 'venv\Scripts\python.exe', 'python\python.exe') { Write-Stub (Join-Path $mixed $rel) 'of the game' }
    Write-Stub (Join-Path $mixed 'venv\pyvenv.cfg') "home = $mixed\python`r`n"
    Write-Stub (Join-Path $new 'kit-version.txt') 'kit-v0.13.6'
    Reset-Known $new
    Set-MovedFrom $mixed $true
    Invoke-Move $mixed $new
    Check "an environment and a Python that the game made there since are the game's, and are named" ((Get-Text (Join-Path $mixed 'venv\Scripts\python.exe')) -eq 'of the game' -and (Get-Text (Join-Path $mixed 'python\python.exe')) -eq 'of the game' -and
        "$said`n".Contains("`n    venv`n") -and "$said`n".Contains("`n    python`n") -and @(Get-MovedFrom).Count -eq 0 -and -not (Test-Path -LiteralPath (Join-Path $new 'venv'))) $said
    Remove-KitTree $mixed
    Remove-KitTree $new

    # ---- What the installer remembers, and half copies in the new folder -----------------------------------------------------
    Reset-Known $chosen
    foreach ($folder in $old, $gone, $chosen) { Set-MovedFrom $folder $true }
    Save-MoveOrder @($chosen, $old)
    $order = @(Get-MovedFrom) -join '|'
    Check 'the earlier folders are remembered in the order they move in, each once, and none is forgotten' ($order -ieq "$chosen|$old|$gone") $order
    foreach ($rel in 'models.copying\My--Voice\model.safetensors', 'models\My--Voice.copying\model.safetensors', 'piper.copying\x.onnx', "$SetAsideName.copying\x.txt",
                     'piper\x.onnx.copying', 'refs\mine.wav.copying', 'server\lexicon.txt.copying') { Write-Stub (Join-Path $new $rel) 'half' }
    Write-Stub (Join-Path $new 'models\My--Voice\model.safetensors') 'my voice'
    Remove-HalfCopies $new
    Check 'half copies of a move that did not go on are cleared, and nothing else' (@(Get-ChildItem -LiteralPath $new -Recurse -Force | Where-Object { $_.Name -like '*.copying' }).Count -eq 0 -and (Get-Text (Join-Path $new 'models\My--Voice\model.safetensors')) -eq 'my voice')
    # The room an install needs, and what is free: what is there already needs none, and half copies go before anything big comes
    $needs = { param([bool]$Small) (Get-RoomFor $new $Small).Needs }
    Remove-KitTree $new
    Reset-Known
    $asked = @((& $needs $false), (& $needs $true))
    New-Kit $old
    $asked += (& $needs $false), (& $needs $true)   # (an earlier folder on this drive moves here)
    Remove-KitTree (Join-Path $old "$model")
    $asked += & $needs $true
    Check 'Get-RoomFor: 13 GB for a new install, 7 with the voice models there, and 1 for the small update that keeps the environment too' (($asked -join ' ') -eq '13 13 7 1 7') ($asked -join ' ')
    Remove-KitTree $old
    if ([IO.Path]::GetPathRoot($locked) -ine [IO.Path]::GetPathRoot($new)) {
        New-Kit $old
        New-Kit $locked
        Reset-Known $locked
        $asked = @(& $needs $true)
        $mine = Join-Path $locked 'models\My--Voice\model.safetensors'
        Write-Stub $mine 'x'
        Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\fsutil.exe') sparse setflag $mine } | Out-Null
        $file = [IO.File]::OpenWrite($mine)
        $file.SetLength(5GB)
        $file.Dispose()
        $asked += & $needs $true
        foreach ($rel in 'venv', $model) { Remove-KitTree (Join-Path $locked $rel) }
        $asked += & $needs $true
        Write-Stub (Join-Path $new 'models\My--Voice\model.safetensors') 'another by that name'   # (so it stays where it is)
        $asked += & $needs $true
        Check 'Get-RoomFor: what comes from another drive is copied: 13 GB with the environment and the model of the kit, and the models of the player on top, as far as they come' (($asked -join ' ') -eq '13 18 6 1') ($asked -join ' ')
        Remove-KitTree $new
        foreach ($folder in $old, $locked) { Remove-KitTree $folder }
        Reset-Known
    }
    $before = (Get-RoomFor $new $false).Free
    $half = Join-Path $new 'models.copying\big.bin'
    Write-Stub $half 'x'
    Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\fsutil.exe') sparse setflag $half } | Out-Null   # (so that it takes no room)
    $file = [IO.File]::OpenWrite($half)
    $file.SetLength(5GB)
    $file.Dispose()
    $with = (Get-RoomFor $new $false).Free
    Check 'Get-RoomFor: half a copy counts as free, because it goes' ([Math]::Abs($with - $before - 5) -le 1) "$before GB, then $with GB"
    Reset-Known $gone
    Check 'installed on a drive that is not there: the next install goes to the usual folder' ((Resolve-KitInstallDir '') -ieq (Get-DefaultInstallDir)) (Resolve-KitInstallDir '')
    Remove-KitTree $new

    # ---- The newest install around an older one that a move had to leave: it does not take that one along out of sight ---------
    New-Kit $old
    New-Kit (Join-Path $old 'Koaxia TTS')
    Write-Stub (Join-Path $old 'server\lexicon.txt') "raid=rayd`nnewest=nyoo`n"
    Write-Stub (Join-Path $old 'Koaxia TTS\server\lexicon.txt') "raid=rayd`nolder=owld`n"
    Write-Stub (Join-Path $old 'Koaxia TTS\refs\mine.wav') 'my clip, of the older one'
    Reset-Known $old
    Set-MovedFrom (Join-Path $old 'Koaxia TTS') $true
    $both = @(Get-EarlierKitFolders $new)
    $said = @(Remove-EarlierKits -InstallDir $new -User $user -MoveFrom $both 3>&1 6>&1) -join "`n"
    Check 'the newest one moves first, one by one, and the older one in it after that' (($both -join '|') -ieq "$old|$old\Koaxia TTS" -and $said -notmatch 'in one go' -and (Get-Text (Join-Path $new 'server\lexicon.txt')) -match 'newest' -and
        (Get-Text (Join-Path $new 'refs\mine.wav')) -eq 'my clip, of the older one' -and -not (Test-Path -LiteralPath (Join-Path $new 'Koaxia TTS'))) "[$($both -join '|')] $said"
    Check 'and older edits to the lexicon that the newest take the place of are named' ((Get-Text (Join-Path $old 'Koaxia TTS\server\lexicon.txt')) -match 'older' -and "$said`n".Contains("`n    $old\Koaxia TTS\server\lexicon.txt`n")) $said
    Remove-KitTree $old
    Remove-KitTree $new

    # ---- An old folder that others can change ----------------------------------------------------------------------------
    New-Kit $from
    Write-Stub (Join-Path $from 'My notes.txt') 'my notes'
    Reset-Known $from
    Invoke-Move $from $to
    Check "one that stays for a file of the player's is locked by now, and they are told" ((Get-Text (Join-Path $from 'My notes.txt')) -eq 'my notes' -and (Test-AdminOnlyAcl $from) -and
        $said.Contains("$from now has Program Files' permissions") -and ($Engine -eq 'ps' -or $said -match 'you need administrator rights')) $said
    Remove-KitTree $from
    # With other programs' folders in it, it cannot be locked
    Remove-KitTree $to
    New-Kit $from
    Add-Mine $from
    Write-Stub (Join-Path $from 'Other program\its.dat') 'its own'
    Open-Folder $from
    Reset-Known $from
    Invoke-Move $from $to
    Check "an old folder that cannot be locked stays whole and is named; a copy of the player's lexicon comes along" ((Get-Text (Join-Path $from 'Other program\its.dat')) -eq 'its own' -and (Get-Text (Join-Path $from 'refs\mine.wav')) -eq 'my clip' -and
        (Get-Text (Join-Path $to 'server\lexicon.txt')) -match 'myne' -and (Test-AdminOnlyAcl $to) -and (Get-EarlierLeftNote).Contains($from) -and $said -match 'mine\.wav') $said
    Check 'the next install and an uninstall know of it, and its own uninstaller is gone' (@(Get-MovedFrom) -contains $from -and -not (Test-Path -LiteralPath (Join-Path $from 'Uninstall.cmd')) -and $said -match 'with the earlier Koaxia TTS in it')
    # One on a drive that is not there: said, and looked for again
    Reset-Known $gone
    Save-InstallElsewhere 3>$null
    $first = "$(@(Get-MovedFrom) -join '|') $(Get-EarlierLeftNote)"
    Reset-Known $to
    Save-InstallElsewhere 3>$null
    Check 'an install on a drive that is not plugged in is remembered, one that is there is not' ($first -like "$gone $gone is still there*" -and @(Get-MovedFrom).Count -eq 0 -and (Get-EarlierLeftNote) -eq '') "[$first] [$(@(Get-MovedFrom) -join '|')]"
    Remove-KitTree $from
    Remove-KitTree $to
    New-Kit $to

    # ---- An install folder that is a link ------------------------------------------------------------------------------
    $real = Join-Path $root 'Big drive\KafkaTTS'
    New-Kit $real
    Add-Mine $real
    [void](Protect-InstallFolder $real 6>$null 3>$null)
    New-Junction $old $real
    Reset-Known $old
    Check "Program Files\KafkaTTS that an administrator made a link: the update goes on where it leads" ((Resolve-KitInstallDir '') -ieq $real) (Resolve-KitInstallDir '')
    Check 'and another folder gets what is behind it' (@(Get-EarlierKitFolders $new) -contains $real -and @(Get-EarlierKitFolders $new) -notcontains $old) (@(Get-EarlierKitFolders $new) -join '|')
    $action = New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\whoami.exe') -WorkingDirectory (Join-Path $old 'server')
    Register-ScheduledTask -TaskName $TaskName -Action $action | Out-Null
    $said = @(Remove-EarlierKits -InstallDir $real -User "$env:USERDOMAIN\$env:USERNAME" 3>&1 6>&1) -join "`n"
    Check "a task that names the link does not make the install an earlier one" ($said -notmatch 'an earlier Koaxia TTS ran from' -and (Get-EarlierLeftNote) -eq '' -and (Get-Text (Join-Path $real 'refs\mine.wav')) -eq 'my clip') $said
    New-Kit $real
    Add-Mine $real
    Reset-Known $old
    Invoke-Quiet { & $icacls $old /grant '*S-1-5-32-545:(OI)(CI)M' /L /Q } | Out-Null
    Check 'one that users could have made is not followed' ((Resolve-KitInstallDir '') -ieq $new -and @(Get-EarlierKitFolders $new) -contains $old) (Resolve-KitInstallDir '')
    Invoke-Move $old $new
    Check 'it is left as it is, and what is in it is named, for the end of the install too' ((Test-LinkPath $old) -and (Get-Text (Join-Path $real 'refs\mine.wav')) -eq 'my clip' -and
        $said -match 'mine\.wav' -and $said -match 'My--Voice' -and (Get-EarlierLeftNote).Contains($old)) $said
    Check 'but a copy of the edited lexicon comes along' ((Get-Text (Join-Path $new 'server\lexicon.txt')) -match 'myne' -and (Get-Text (Join-Path $real 'server\lexicon.txt')) -match 'myne' -and $said -notmatch '    server\\lexicon\.txt') $said
    [IO.Directory]::Delete($old, $false)

    # ---- The player's own desktop shortcuts, and Start with Windows -------------------------------------------------------
    $desktop = [Environment]::GetFolderPath('Desktop')
    $start = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName
    $app = Join-Path $to $AppExeName
    foreach ($d in $desktop, $start) { New-Item -ItemType Directory -Force -Path $d | Out-Null }
    $shell = New-Object -ComObject WScript.Shell
    foreach ($pair in @(@((Join-Path $start $AppShortcutName), $app), @((Join-Path $desktop $AppShortcutName), $app), @((Join-Path $desktop 'Kafka voice guide.lnk'), "$old\tutorial.html"), @((Join-Path $start $GuideShortcutName), "$to\tutorial.html"))) {
        $lnk = $shell.CreateShortcut($pair[0]); $lnk.TargetPath = $pair[1]; $lnk.Save()
    }
    $mineLnk = Join-Path $desktop $AppShortcutName
    $bytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($mineLnk))
    [void](Remove-KitShortcuts "$env:USERDOMAIN\$env:USERNAME" -Update)
    $copied = Join-Path $desktop "$StartMenuFolderName\$AppShortcutName"   # the Start menu folder, dragged to the desktop
    New-Item -ItemType Directory -Force -Path (Split-Path $copied) | Out-Null
    Copy-Item -LiteralPath $mineLnk -Destination $copied
    [void](Remove-KitShortcuts "$env:USERDOMAIN\$env:USERNAME" -Update)
    Check 'a folder on the desktop by the name of the Start menu one stays' (Test-Path -LiteralPath $copied)
    Remove-KitTree (Split-Path $copied)
    Check "an update leaves the player's own shortcuts on the desktop, and clears the Start menu" ((Test-Path -LiteralPath $mineLnk) -and (Test-Path -LiteralPath (Join-Path $desktop 'Kafka voice guide.lnk')) -and
        -not (Test-Path -LiteralPath (Join-Path $start $AppShortcutName)))
    New-Item -ItemType Directory -Force -Path $start | Out-Null
    foreach ($pair in @(@((Join-Path $start $AppShortcutName), $app), @((Join-Path $start $GuideShortcutName), "$to\tutorial.html"))) { $lnk = $shell.CreateShortcut($pair[0]); $lnk.TargetPath = $pair[1]; $lnk.Save() }
    Update-DesktopShortcuts "$env:USERDOMAIN\$env:USERNAME" $to
    Check 'one that leads to the app where it is stays as it is' ([Convert]::ToBase64String([IO.File]::ReadAllBytes($mineLnk)) -eq $bytes)
    Check 'one by an earlier name becomes the new one' (-not (Test-Path -LiteralPath (Join-Path $desktop 'Kafka voice guide.lnk')) -and
        $shell.CreateShortcut((Join-Path $desktop $GuideShortcutName)).TargetPath -ieq "$to\tutorial.html")
    # Made while the app was there, as a player's is
    Remove-Item -LiteralPath $mineLnk -Force
    Write-Stub (Join-Path $from $AppExeName) 'the app, before it moved'
    $lnk = $shell.CreateShortcut($mineLnk); $lnk.TargetPath = "$from\$AppExeName"; $lnk.Save()
    Remove-KitTree $from
    Update-DesktopShortcuts "$env:USERDOMAIN\$env:USERNAME" $to
    Check 'one that leads to the folder the app moved out of leads to the new one' ($shell.CreateShortcut($mineLnk).TargetPath -ieq $app) $shell.CreateShortcut($mineLnk).TargetPath
    [IO.File]::WriteAllText($mineLnk, '')   # (closed while it wrote this one)
    Update-DesktopShortcuts "$env:USERDOMAIN\$env:USERNAME" $to
    Check 'one that an update left empty is written again' ($shell.CreateShortcut($mineLnk).TargetPath -ieq $app) $shell.CreateShortcut($mineLnk).TargetPath
    Remove-Item -LiteralPath $mineLnk -Force
    $lnk = $shell.CreateShortcut($mineLnk); $lnk.TargetPath = $far; $lnk.Save()
    Update-DesktopShortcuts "$env:USERDOMAIN\$env:USERNAME" $to
    Check "one by the app's name that leads to something else of the player's stays as it is" ($shell.CreateShortcut($mineLnk).TargetPath -ieq $far) $shell.CreateShortcut($mineLnk).TargetPath
    [void](Remove-KitShortcuts "$env:USERDOMAIN\$env:USERNAME")
    Check 'uninstall takes them away' (-not (Test-Path -LiteralPath $mineLnk) -and -not (Test-Path -LiteralPath $start))

    Remove-ItemProperty -LiteralPath $SettingsKey -Name 'StartWithWindows' -ErrorAction SilentlyContinue
    $answers = @(Get-StartWithWindows)
    $action = New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\whoami.exe')
    Register-ScheduledTask -TaskName $TaskName -Action $action | Out-Null
    $answers += Get-StartWithWindows
    Register-ScheduledTask -TaskName $TrayTaskName -Action $action | Out-Null
    $answers += Get-StartWithWindows
    Disable-ScheduledTask -TaskName $TrayTaskName | Out-Null
    $answers += Get-StartWithWindows
    foreach ($t in $TaskName, $TrayTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false }
    Confirm-Key $SettingsKey
    Save-StartWithWindows $false
    $answers += Get-StartWithWindows
    Check 'Start with Windows as it was: nothing installed, without the box, with it, turned off by hand, and after an install that stopped' (($answers -join '|') -eq '|off|on|off|off') ($answers -join '|')
    if (-not $hadSettings) {
        Remove-Item -LiteralPath $SettingsKey -Recurse -Force
        Save-StartWithWindows $true
        Check 'a first install that stops leaves no settings behind' (-not (Test-Path -LiteralPath $SettingsKey))
    }

    # ---- The whole uninstall out of a game's folder, with an earlier one that was left for a clip in it --------------------
    if ($Engine -eq 'rust') {   # (uninstall.ps1's: whole_install_checks.ps1)
        foreach ($folder in $mixed, $old) { if (Test-Path -LiteralPath $folder) { Remove-KitTree $folder }; New-Kit $folder }
        foreach ($rel in 'Game.exe', 'Data\maps.bin') { Write-Stub (Join-Path $mixed $rel) 'the game' }
        # (the game's own DirectML and one it was still writing: the kit's names, not what a kit brings)
        $gameDlls = @{ 'DirectML.dll' = 'the DirectML of the game'; 'DirectML.dll.new' = 'one the game was writing' }
        foreach ($rel in @($gameDlls.Keys)) { Write-Stub (Join-Path $mixed $rel) $gameDlls[$rel] }
        Add-Mine $mixed
        # (in other letters, as another program may save it: the same file to Windows)
        Remove-Item -LiteralPath (Join-Path $mixed 'server\lexicon.txt') -Force
        Write-Stub (Join-Path $mixed 'server\LEXICON.TXT') "raid=rayd`nmine=myne`n"
        Write-Stub (Join-Path $old 'refs\mine.wav') 'my clip'
        Reset-Known $mixed
        foreach ($folder in $old, $gone) { Set-MovedFrom $folder $true }
        $r = Invoke-RustExe @('--uninstall', '--yes')
        $said = $r.Lines -join "`n"
        $left = @(foreach ($folder in $mixed, $old) { Get-ChildItem -LiteralPath $folder -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($pf.Length + 1) } }) | Sort-Object
        # (a voice model in the one an update left may be the reason why: it stays, by the kit's name too)
        $expected = 'KafkaTTS\refs\mine.wav', "KafkaTTS\$model\config.json", "KafkaTTS\$model\model.safetensors", 'Mixed Game\Data\maps.bin', 'Mixed Game\DirectML.dll', 'Mixed Game\DirectML.dll.new', 'Mixed Game\Game.exe',
            'Mixed Game\models\My--Voice\model.safetensors', 'Mixed Game\refs\mine.wav', 'Mixed Game\server\engines\mine\engine.json', 'Mixed Game\server\lexicon - Copy.txt', 'Mixed Game\server\lexicon.txt' | Sort-Object
        Check "uninstall takes only the kit's own out of both, and names what stays" ($r.Code -eq 0 -and ($left -join '|') -eq ($expected -join '|') -and
            $said -match "Mixed Game stays, because this in it is, or may be, yours or another program's" -and $said -match "`n    Game\.exe" -and
            $said -match 'KafkaTTS stays, because this in it may be yours' -and $said -match "`n    refs\\mine\.wav") "exit $($r.Code): $($left -join '|') $said $($r.Error)"
        Check "a DirectML.dll of the game's, and one it was writing, are as they were" (@($gameDlls.Keys | Where-Object { (Get-Text (Join-Path $mixed $_)) -ne $gameDlls[$_] }).Count -eq 0) $said
        Check 'and leaves no settings behind, but says where another one is, on a drive that is not there' (-not (Test-Path -LiteralPath $SettingsKey) -and $said.Contains($gone)) $said
        foreach ($folder in $new, $chosen) { if (Test-Path -LiteralPath $folder) { Remove-KitTree $folder }; New-Kit $folder }
        Reset-Known $new
        Set-MovedFrom $chosen $true
        $held = [IO.File]::Open((Join-Path $chosen 'venv\Scripts\python.exe'), 'Open', 'Read', 'None')
        try { $r = Invoke-RustExe @('--uninstall', '--yes') } finally { $held.Dispose() }
        Check 'with a file in use in an earlier one the next install looks into that again, and does not go there' ($r.Code -eq 0 -and -not (Test-Path -LiteralPath $new) -and (Test-KitFolder $chosen) -and (Get-Text (Join-Path $chosen 'kit-version.txt')) -like 'unfinished*' -and
            -not (Get-RegValue $SettingsKey 'InstallDir') -and @(Get-EarlierKitFolders $new) -contains $chosen) "exit $($r.Code): $($r.Lines -join "`n") [$(Get-RegValue $SettingsKey 'InstallDir')] [$(@(Get-MovedFrom) -join '|')]"
    }
} finally {
    if ($substDrive) { Invoke-Quiet { & $substExe $substDrive /D } | Out-Null }
    $env:ProgramFiles = $savedProgramFiles
    Remove-Item Env:KAFKA_APP_TEST_PROGRAM_FILES, Env:KAFKA_APP_TEST_STOP_MOVE -ErrorAction SilentlyContinue
    foreach ($t in $TaskName, $TrayTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    if (-not $hadSettings) { Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue }
    else { foreach ($name in 'InstallDir', 'MovedFrom', 'StartWithWindows') { Remove-ItemProperty -LiteralPath $SettingsKey -Name $name -ErrorAction SilentlyContinue } }
    foreach ($f in $root, $locked) { try { Remove-KitTree $f } catch { } }
}
if ($failed) { Write-Host "$failed keep-files check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all keep-files checks passed'
exit 0
