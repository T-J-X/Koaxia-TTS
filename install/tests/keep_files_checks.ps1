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
$substDrive = ''
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'

function Write-Stub([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
}
function Get-Text([string]$Path) { if (Test-Path -LiteralPath $Path -PathType Leaf) { [IO.File]::ReadAllText($Path) } else { '(not there)' } }
function New-Kit([string]$Folder, [string]$Version = 'kit-v0.13.4') {
    # An install as a kit leaves it, small
    foreach ($name in 'kafka_sapi.dll', 'common.ps1', 'uninstall.ps1', 'doctor.ps1', 'Uninstall.cmd', 'start-server.cmd', 'kafka_tray.py', 'tutorial.html', 'Koaxia TTS.exe') { Write-Stub (Join-Path $Folder $name) "the kit's $name" }
    Write-Stub (Join-Path $Folder 'kit-version.txt') $Version
    foreach ($rel in 'server\kafka_server.py', 'server\requirements.txt', 'server\kafkatts\engine.py', "$model\config.json", "$model\model.safetensors", 'piper\en_US-kafka-medium.onnx',
                     'piper\en_US-kafka-medium.onnx.json', 'refs\kafka_ref_clean.wav', 'refs\kafka_ref_clean.txt', 'assets\kafka_hero.png', 'assets\voice\Kafka_03_dungeon_run.wav',
                     'assets\fonts\Geist-Regular.ttf', 'python\python.exe', 'venv\Scripts\python.exe', 'venv\.kafka-ok') { Write-Stub (Join-Path $Folder $rel) "the kit's $rel" }
    Write-Stub (Join-Path $Folder 'venv\pyvenv.cfg') "home = $Folder\python`r`nversion = 3.12.10`r`n"
    foreach ($rel in 'server\lexicon.txt', 'server\lexicon.default.txt') { Write-Stub (Join-Path $Folder $rel) "raid=rayd`n" }
    Set-AdminOwner $Folder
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
    $script:EarlierLeft = @(); $script:EnginesLeft = @(); $script:MovedAside = @(); $script:RustNotes = @{}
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
    Add-Mine $alone
    Check "an install folder with the player's own among the kit's is the kit's alone (uninstall says so in the read-me)" (Test-KitsAlone $alone)
    Check "one in a game's folder is not, nor one among other models, nor a drive's root" (-not (Test-KitsAlone $mixed) -and -not (Test-KitsAlone $other) -and -not (Test-KitsAlone "$([IO.Path]::GetPathRoot($root))"))
    Add-Mine $mixed
    Write-Stub (Join-Path $mixed 'assets\of the game.png') 'the game'
    $far = Join-Path $root 'far'
    Write-Stub (Join-Path $far 'one.txt') 'far away'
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
    Check 'what a stopped install leaves is the kit''s too' ((Test-KitsAlone $plain) -and @(Get-PlayersThings $plain).Count -eq 0) (@(Get-PlayersThings $plain) -join '|')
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
        (Get-Text (Join-Path $again "$SetAsideName\pyvenv.cfg")) -eq 'home = D:\Another Python' -and $said -match 'moved pyvenv\.cfg to ' -and (Get-MovedAsideNote) -like 'pyvenv.cfg in *') "[$(Get-MovedAsideNote)]"

    # ---- The first lock of a folder: what is not the kit's is set aside ---------------------------------------------
    $open = Join-Path $root 'Open\Kafka'
    New-Kit $open
    Add-Mine $open
    foreach ($rel in 'My Tool.exe', 'server\mine.py') { Write-Stub (Join-Path $open $rel) "my own $rel" }
    Write-Stub (Join-Path $open 'notes.txt') 'my notes'
    Reset-Known $open
    $said = @(Protect-InstallFolder $open 6>&1 3>&1) -join "`n"
    $aside = Join-Path $open $SetAsideName
    Check "Protect-InstallFolder: the player's program and everything of theirs beside the server's code is set aside, whole and named" ($said -match 'changed' -and
        (Get-Text (Join-Path $aside 'My Tool.exe')) -eq 'my own My Tool.exe' -and (Get-Text (Join-Path $aside 'server\mine.py')) -eq 'my own server\mine.py' -and
        (Get-Text (Join-Path $aside 'server\lexicon - Copy.txt')) -eq "mine=myne`n" -and $said -match 'My Tool\.exe' -and -not (Test-Path -LiteralPath (Join-Path $open 'server\mine.py'))) $said
    Check "Protect-InstallFolder: the kit's own code goes, notes and the lexicon stay where they are" (-not (Test-Path -LiteralPath (Join-Path $open 'common.ps1')) -and
        (Get-Text (Join-Path $open 'notes.txt')) -eq 'my notes' -and (Get-Text (Join-Path $open 'server\lexicon.txt')) -match 'myne')
    Check 'the end of the install names what was set aside, and where' ((Get-MovedAsideNote) -match 'My Tool\.exe' -and (Get-MovedAsideNote).Contains($aside)) (Get-MovedAsideNote)
    Open-Folder $open
    Write-Stub (Join-Path $open 'My Tool.exe') 'a second one'
    Check "a folder that was opened again is locked again, its 'set aside' folder with it" ((Get-InstallFolderProblem $open) -eq '') (Get-InstallFolderProblem $open)
    [void](Protect-InstallFolder $open 6>$null 3>$null)
    Check 'Protect-InstallFolder: a second one by the same name replaces neither' ((Get-Text (Join-Path $aside 'My Tool.exe')) -eq 'my own My Tool.exe' -and (Get-Text (Join-Path $aside 'My Tool.exe (2)')) -eq 'a second one')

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
    Reset-Known $new
    Invoke-Move $old $new
    Check 'a model that is a link, or whose file is one, or that was cut short at its full size: the old one stays' ((Get-Text (Join-Path $old 'models\A--one\model.safetensors')) -eq 'whole A--one' -and
        (Get-Text (Join-Path $old 'models\B--two\model.safetensors')) -eq 'whole B--two' -and (Get-Text (Join-Path $old 'models\C--three\model.safetensors')) -eq 'whole C--three')
    $missing = @('A--one', 'B--two', 'C--three', 'mine\.wav', 'second\.wav' | Where-Object { $said -notmatch "stays, with what did not move:.*$_" })
    Check 'all of what stays is named, not only the first' ($missing.Count -eq 0) ($missing -join ', ')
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

    # ---- A new install inside the old one, and an old one in a game's folder ------------------------------------------
    $chosen = Join-Path $pf 'My Kafka'
    New-Kit $chosen
    Add-Mine $chosen
    $inside = Join-Path $chosen 'Koaxia TTS'
    Reset-Known $chosen
    Check 'a new folder inside the old install: the old one is found' (@(Get-EarlierKitFolders $inside) -contains $chosen)
    Invoke-Move $chosen $inside
    Check 'a new folder inside the old install: everything moves in, and only the new one is left' ((Get-Text (Join-Path $inside 'models\My--Voice\model.safetensors')) -eq 'my voice' -and
        (Get-Text (Join-Path $inside "$model\model.safetensors")) -like "the kit's*" -and (Test-Path -LiteralPath (Join-Path $inside 'server\engines\mine\engine.json')) -and
        (@(Get-ChildItem -LiteralPath $chosen -Force | ForEach-Object { $_.Name }) -join '|') -eq 'Koaxia TTS') (@(Get-ChildItem -LiteralPath $chosen -Force | ForEach-Object { $_.Name }) -join '|')
    Remove-KitTree $chosen
    Remove-KitTree $mixed
    foreach ($rel in 'Game.exe', 'Data\maps.bin') { Write-Stub (Join-Path $mixed $rel) 'the game' }
    New-Kit $mixed
    Add-Mine $mixed
    Reset-Known $mixed
    Invoke-Move $mixed $new
    Check "out of a game's folder: the kit and the player's things move, the game stays" ((@(Get-ChildItem -LiteralPath $mixed -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($mixed.Length + 1) } | Sort-Object) -join '|') -eq 'Data\maps.bin|Game.exe' -and
        (Get-Text (Join-Path $new 'models\My--Voice\model.safetensors')) -eq 'my voice' -and $said -match "What is not the kit's stays there:.*Game\.exe") (@(Get-ChildItem -LiteralPath $mixed -Force | ForEach-Object { $_.Name }) -join '|')
    Remove-KitTree $new
    New-Kit $old
    Write-Stub (Join-Path $old 'my clips\one.wav') 'my clip'
    Reset-Known $old
    Invoke-Move $old $new
    Check "a folder by the kit's own name moves whole, with the player's folder in it" ((Get-Text (Join-Path $new 'my clips\one.wav')) -eq 'my clip' -and -not (Test-Path -LiteralPath $old)) $said
    Remove-KitTree $new

    # ---- A move that stops part way is picked up again -----------------------------------------------------------------
    # (the exe's has ended by then: what that one set aside, its own log says)
    $from = Join-Path $root 'Games\Kafka'
    $to = Join-Path $root 'Elsewhere\Kafka'
    New-Kit $from
    Add-Mine $from
    Reset-Known $from
    $realMove = ${function:Move-KitItem}
    $script:stopAt = 0
    function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl) {
        # The window is closed while the second thing moves
        if (++$script:stopAt -ge 2) { throw 'closed' }
        return (& $realMove $Item $Target -ResetAcl:$ResetAcl)
    }
    $env:KAFKA_APP_TEST_STOP_MOVE = '1'   # (the same in the exe)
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
        ($Engine -eq 'rust' -or (Get-MovedAsideNote).Contains((Join-Path $to $SetAsideName))) -and (Test-Path -LiteralPath (Join-Path $to 'server\engines\mine\engine.json.off'))) (Get-MovedAsideNote)

    # ---- An old folder that others can change, with other programs' folders in it: it cannot be locked -------------------
    Remove-KitTree $to
    New-Kit $from
    Add-Mine $from
    Write-Stub (Join-Path $from 'Other program\its.dat') 'its own'
    Open-Folder $from
    Reset-Known $from
    Invoke-Move $from $to
    Check "an old folder that cannot be locked stays whole and is named; a copy of the player's lexicon comes along" ((Get-Text (Join-Path $from 'Other program\its.dat')) -eq 'its own' -and (Get-Text (Join-Path $from 'refs\mine.wav')) -eq 'my clip' -and
        (Get-Text (Join-Path $to 'server\lexicon.txt')) -match 'myne' -and (Test-AdminOnlyAcl $to) -and (Get-EarlierLeftNote).Contains($from) -and $said -match 'mine\.wav') $said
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
    Invoke-Quiet { & $icacls $old /grant '*S-1-5-32-545:(OI)(CI)M' /L /Q } | Out-Null
    Check 'one that users could have made is not followed' ((Resolve-KitInstallDir '') -ieq $new -and @(Get-EarlierKitFolders $new) -contains $old) (Resolve-KitInstallDir '')
    Invoke-Move $old $new
    Check 'it is left as it is, and what is in it is named, for the end of the install too' ((Test-LinkPath $old) -and (Get-Text (Join-Path $real 'refs\mine.wav')) -eq 'my clip' -and
        $said -match 'mine\.wav' -and $said -match 'My--Voice' -and (Get-EarlierLeftNote).Contains($old)) $said
    Check 'but a copy of the edited lexicon comes along' ((Get-Text (Join-Path $new 'server\lexicon.txt')) -match 'myne' -and (Get-Text (Join-Path $real 'server\lexicon.txt')) -match 'myne' -and $said -notmatch 'Yours in it:[^.]*lexicon\.txt') $said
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
    Save-StartWithWindows $false
    $answers += Get-StartWithWindows
    Check 'Start with Windows as it was: nothing installed, without the box, with it, turned off by hand, and after an install that stopped' (($answers -join '|') -eq '|off|on|off|off') ($answers -join '|')

    # ---- The whole uninstall out of a game's folder, with an earlier one that was left for a clip in it --------------------
    if ($Engine -eq 'rust') {   # (uninstall.ps1's: whole_install_checks.ps1)
        foreach ($folder in $mixed, $old) { Remove-KitTree $folder; New-Kit $folder }
        foreach ($rel in 'Game.exe', 'Data\maps.bin') { Write-Stub (Join-Path $mixed $rel) 'the game' }
        Add-Mine $mixed
        Write-Stub (Join-Path $old 'refs\mine.wav') 'my clip'
        Reset-Known $mixed
        $r = Invoke-RustExe @('--uninstall', '--yes')
        $said = $r.Lines -join "`n"
        $left = @(foreach ($folder in $mixed, $old) { Get-ChildItem -LiteralPath $folder -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($pf.Length + 1) } }) | Sort-Object
        $expected = 'KafkaTTS\refs\mine.wav', 'Mixed Game\Data\maps.bin', 'Mixed Game\Game.exe', 'Mixed Game\models\My--Voice\model.safetensors', 'Mixed Game\refs\mine.wav',
            'Mixed Game\server\engines\mine\engine.json', 'Mixed Game\server\lexicon - Copy.txt', 'Mixed Game\server\lexicon.txt' | Sort-Object
        Check "uninstall takes only the kit's own out of both, and names what stays" ($r.Code -eq 0 -and ($left -join '|') -eq ($expected -join '|') -and
            $said -match "Mixed Game stays, with what is not Koaxia TTS's: .*Game\.exe" -and $said -match 'KafkaTTS stays, because it still has things of yours: refs\\mine\.wav') "exit $($r.Code): $($left -join '|') $said $($r.Error)"
        Check 'and leaves no settings behind' (-not (Test-Path -LiteralPath $SettingsKey))
    }
} finally {
    if ($substDrive) { Invoke-Quiet { & $substExe $substDrive /D } | Out-Null }
    $env:ProgramFiles = $savedProgramFiles
    Remove-Item Env:KAFKA_APP_TEST_PROGRAM_FILES, Env:KAFKA_APP_TEST_STOP_MOVE -ErrorAction SilentlyContinue
    foreach ($t in $TaskName, $TrayTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    if (-not $hadSettings) { Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue }
    else { foreach ($name in 'InstallDir', 'MovedFrom', 'StartWithWindows') { Remove-ItemProperty -LiteralPath $SettingsKey -Name $name -ErrorAction SilentlyContinue } }
    try { Remove-KitTree $root } catch { }
}
if ($failed) { Write-Host "$failed keep-files check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all keep-files checks passed'
exit 0
