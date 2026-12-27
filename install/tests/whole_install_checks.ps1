<#
.SYNOPSIS
  The PowerShell installer whole, on Windows PowerShell 5.1: install.ps1 from its first line to its last over a stand-in
  kit, after one that stops half way. Then the small update, small updates that must refuse, a full install that repairs it,
  and uninstall.ps1. Then the same in another program's folder, where uninstall takes only the kit's own. Run by
  installer_checks.ps1 on a CI runner only: it installs into the real Program Files, signs, registers the voice and the
  tasks for real, and refuses to run where the kit is installed. Exits 1 on any failure.

.DESCRIPTION
  The kit: the repository's install scripts and reference clips, the bridge DLL of bridge\dist, a copy of the runner's
  Python as the kit's own, five small packages with the names and versions of the kit's pins (the "PyTorch" among them
  answers the installer's GPU probe), a voice model, a Piper voice and ONNX Runtime's DLLs of random bytes, a server that
  only sleeps, and no app. The small update is the same without python, wheels, models and piper, as kit.yml makes it. Its common.ps1 is the
  repository's with two functions replaced at the end, because a runner has no NVIDIA card and no speakers: Get-NvidiaGpus
  and Invoke-VoiceTest (elevated_checks.ps1 runs the real one for a voice that is not there).
#>
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $install -Parent
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')
if ($env:CI -ne 'true') { throw 'this check installs into the real Program Files: it runs on a CI runner only' }
$dir = Get-DefaultInstallDir
foreach ($d in $dir, (Get-LegacyDefaultInstallDir)) { if (Test-Path -LiteralPath $d) { throw "$d exists: this check needs a PC without the kit" } }
$root = if (Test-Path 'D:\') { 'D:\kafka_whole' } else { 'C:\kafka_whole' }
$kit = Join-Path $root 'kit [1]'   # [ and ] are a pattern to a file command without -LiteralPath
$shared = Join-Path $env:ProgramFiles 'Some Program [2]'
$chosen = Join-Path $env:ProgramFiles 'My Voice [3]'
$legacy = Get-LegacyDefaultInstallDir
$voiceName = 'Whole Install Voice'
$token = "$VoicesTokens\$(Get-TokenKeyName $voiceName)"
$venv = Join-Path $dir 'venv'
$marker = Join-Path $venv '.kafka-ok'
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$savedName = Get-RegValue $hkcu 'PlayerName'
$ran = Join-Path $root 'pythonpath_ran.txt'

function Write-Stub([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
}
function Write-Random([string]$Path, [int]$Seed = 5) {
    $bytes = New-Object byte[] 65536
    (New-Object Random $Seed).NextBytes($bytes)
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllBytes($Path, $bytes)
}
function Invoke-Script([string]$Title, [string]$Script, [string[]]$Arguments) {
    # One of the kit's scripts as administrator, its output in the log. Returns the exit code, and sets $script:said to what
    # it said without any space (PowerShell 5.1 cuts a long error into lines, in the middle of words)
    Write-Host "---- $Title"
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    $lines = @(& (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -NoProfile -ExecutionPolicy Bypass -File $Script @Arguments 2>&1 | ForEach-Object { "$_" })
    $code = $LASTEXITCODE
    $ErrorActionPreference = $saved
    $lines | ForEach-Object { Write-Host "    $_" }
    $script:said = ($lines -join '') -replace '\s', ''
    return $code
}
function Get-TempFolders { return @(Get-ChildItem -LiteralPath $env:ProgramData -Filter 'KafkaTTS-*' -Force -ErrorAction SilentlyContinue) }
function Set-SmallKit([bool]$Small) {
    # What the small update leaves out (kit.yml), out of the kit or back in it
    foreach ($part in 'python', 'wheels', 'models', 'piper') {
        $from, $to = (Join-Path $kit $part), (Join-Path $root "left out\$part")
        if (-not $Small) { $from, $to = $to, $from }
        if (Test-Path -LiteralPath $from) { New-Item -ItemType Directory -Force -Path (Split-Path $to) | Out-Null; [IO.Directory]::Move($from, $to) }
    }
}
function Set-KitVersion([string]$Version) { Write-Stub (Join-Path $kit 'kit-version.txt') "kit-v$Version (whole install)" }
function Get-InstalledVersion { "$(Get-Content -LiteralPath (Join-Path $dir 'kit-version.txt') -TotalCount 1 -ErrorAction SilentlyContinue)" }

try {
    # ---- The stand-in kit ------------------------------------------------------------------------------------------
    New-Item -ItemType Directory -Force -Path (Join-Path $kit 'install'), (Join-Path $kit 'bridge'), (Join-Path $kit 'server') | Out-Null
    Get-ChildItem -LiteralPath $install -Force | Where-Object { $_.Name -ne 'tests' } | Copy-Item -Destination (Join-Path $kit 'install') -Recurse
    Copy-Item -LiteralPath (Join-Path $repo 'bridge\dist') -Destination (Join-Path $kit 'bridge') -Recurse
    Copy-Item -LiteralPath (Join-Path $repo 'refs') -Destination $kit -Recurse
    foreach ($f in 'requirements.txt', 'requirements-fast.txt', 'lexicon.txt') { Copy-Item -LiteralPath (Join-Path $repo "server\$f") (Join-Path $kit 'server') }
    Write-Stub (Join-Path $kit 'server\kafka_server.py') "import time`nwhile True:`n    time.sleep(1)`n"
    Write-Stub (Join-Path $kit 'server\kafkatts\__init__.py') '# the kit stand-in'
    $kitClip = Join-Path $kit 'refs\kafka_ref_clean.wav'
    Write-Random (Join-Path $kit 'piper\en_US-kafka-medium.onnx')
    $seed = 11   # (each its own bytes: one under the other's name would be seen)
    foreach ($f in $KitRuntimeNames) { Write-Random (Join-Path $kit "app\$f") $seed; $seed++ }
    Write-Stub (Join-Path $kit 'app\onnxruntime-licenses.txt') 'their licences'
    $model = Join-Path $kit 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
    Write-Stub (Join-Path $model 'config.json') '{"tts_model_type": "base"}'
    Write-Stub (Join-Path $model 'speech_tokenizer\config.json') '{}'
    Write-Random (Join-Path $model 'model.safetensors')
    # What this kit brings is the kit's: its stand-ins by their own size and SHA-256 (a checkout on Windows may have changed the
    # line ends of the text files too)
    $content = @(foreach ($rel in @($KitContent.Keys)) {
        $file = Get-Item -LiteralPath (Join-Path $kit "$(if ($KitRuntimeNames -contains $rel) { 'app\' })$rel$(if ($rel -like 'models\*') { '\model.safetensors' })") -ErrorAction SilentlyContinue
        if ($file) { "`$KitContent['$rel'] = @('$($file.Length) $((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash)')" }
    }) -join "`r`n"
    $text = [IO.File]::ReadAllText((Join-Path $install 'common.ps1')) + "`r`n$content`r`n"
    [IO.File]::WriteAllText((Join-Path $kit 'install\common.ps1'), $text + @'

# whole_install_checks.ps1: a CI runner has no NVIDIA card and no speakers
function Get-NvidiaGpus { return @('Stand-in RTX, 581.57, 24564') }
function Invoke-VoiceTest([string]$InstallDir, [string]$VoiceName, [string]$User, [int]$Port) { Write-Host "  (no voice test here: as $User)"; return 0 }
'@)
    $pyBase = "$(@(Invoke-Quiet { & python -c 'import sys; print(sys.base_prefix)' }) | Select-Object -Last 1)".Trim()
    Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\robocopy.exe') $pyBase (Join-Path $kit 'python') /E /XD site-packages test tests __pycache__ Doc tcl /NFL /NDL /NJH /NJS /NP } | Out-Null
    # The kit's packages: a name, a version and nothing in them, but for a PyTorch that answers the installer's probe
    Write-Stub (Join-Path $root 'make_wheels.py') @'
import base64, hashlib, pathlib, sys, zipfile
out = pathlib.Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
torch = '''__version__ = '2.10.0+cu128'
class _T:
    def __mul__(self, n): return self
    def sum(self): return 16.0
def ones(n, device=None): return _T()
class cuda:
    is_available = staticmethod(lambda: True)
    get_device_name = staticmethod(lambda i: 'Stand-in RTX')
'''
lock = []
for pin in sys.argv[2:]:
    name, version = pin.split('=')
    package = name.replace('-', '_')
    files = {package + '/__init__.py': torch if name == 'torch' else '', package + '-' + version + '.dist-info/METADATA': 'Metadata-Version: 2.1\nName: ' + name + '\nVersion: ' + version + '\n',
             package + '-' + version + '.dist-info/WHEEL': 'Wheel-Version: 1.0\nGenerator: check\nRoot-Is-Purelib: true\nTag: py3-none-any\n'}
    record = package + '-' + version + '.dist-info/RECORD'
    rows = [f + ',sha256=' + base64.urlsafe_b64encode(hashlib.sha256(d.encode()).digest()).rstrip(b'=').decode() + ',' + str(len(d.encode())) for f, d in files.items()]
    with zipfile.ZipFile(out / (package + '-' + version + '-py3-none-any.whl'), 'w') as z:
        for f, d in files.items(): z.writestr(f, d)
        z.writestr(record, '\n'.join(rows + [record + ',,']) + '\n')
    lock.append(name + '==' + version)
(out / 'requirements-lock.txt').write_text('\n'.join(lock) + '\n')
'@
    $pins = @($VenvPins.Keys | ForEach-Object { "$_=$($VenvPins[$_])" })
    & python (Join-Path $root 'make_wheels.py') (Join-Path $kit 'wheels') @pins
    Assert-Exit 'making the stand-in packages'
    # What a program of the player's could have set for every program started after it
    Write-Stub (Join-Path $root 'pythonpath\sitecustomize.py') "open(r'$ran', 'a').write('ran\n')`n"
    $env:PYTHONPATH = Join-Path $root 'pythonpath'
    $env:PIP_INDEX_URL = 'http://127.0.0.1:9/simple'
    $installer = Join-Path $kit 'install\install.ps1'
    $common = @('-VoiceName', $voiceName, '-PlayerName', 'Whole Install', '-Yes')
    $temps = @(Get-TempFolders).Count

    # ---- A first install -------------------------------------------------------------------------------------------
    # A voice model of another engine is there already: it stays, and the installer asks for 7 GB of room instead of 13
    $otherModel = Join-Path $dir 'models\Another-Engine--voice\weights.bin'
    Write-Random $otherModel
    $otherHash = (Get-FileHash -LiteralPath $otherModel).Hash
    Write-Host "note: $([Math]::Floor((New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($dir))).AvailableFreeSpace / 1GB)) GB free on $([IO.Path]::GetPathRoot($dir))"
    Set-KitVersion '0.98.0'
    Set-SmallKit $true
    $hadKey = Test-Path -LiteralPath $SettingsKey
    $code = Invoke-Script 'install.ps1 of the small update, started by hand on a PC without an install' $installer $common
    Check 'the small update has nothing to keep here: it stops, and nothing was changed' ($code -ne 0 -and $said -match 'Thisisthesmallupdate' -and $said -match 'Nothingwaschanged' -and
        -not (Test-Path -LiteralPath (Join-Path $dir 'server')) -and (Test-Path -LiteralPath $SettingsKey) -eq $hadKey) "exit $code"
    Set-SmallKit $false
    # Into a folder of the player's choice, and it stops while it makes the Python environment (this Python does not start)
    $kitPython = Join-Path $kit 'python\python.exe'
    [IO.File]::Move($kitPython, "$kitPython.away")
    Write-Stub $kitPython 'no program'
    Set-KitVersion '0.98.1'
    $code = Invoke-Script "install.ps1, whole, into a folder of the player's choice, stopped half way" $installer ($common + @('-InstallDir', $chosen))
    $known = Resolve-KitInstallDir ''
    Check 'a first install that stops: the next one goes on in the folder it was to go to, and it does not count as installed' ($code -ne 0 -and $known -ieq $chosen -and (Test-KitFolder $chosen) -and
        -not (Test-Path -LiteralPath (Join-Path $chosen 'kit-version.txt')) -and -not (Get-RegValue $SettingsKey 'TokenKey')) "exit $code, $known"
    $code = Invoke-Script 'uninstall.ps1, of that one' (Join-Path $chosen 'uninstall.ps1') @()
    $until = (Get-Date).AddSeconds(60)
    while ((Test-Path -LiteralPath $chosen) -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
    Check 'and uninstall takes that one away' ($code -eq 0 -and -not (Test-Path -LiteralPath $chosen) -and -not (Test-Path -LiteralPath $SettingsKey)) "exit $code"
    [IO.File]::Delete($kitPython)
    [IO.File]::Move("$kitPython.away", $kitPython)
    Set-KitVersion '0.99.0'
    $code = Invoke-Script 'install.ps1, whole' $installer $common
    Check 'the first install ends well' ($code -eq 0 -and $said -match 'INSTALLATIONCOMPLETE') "exit $code"
    Check 'the first install: the version, the server and the lexicon are in Program Files\Koaxia TTS' ((Get-InstalledVersion) -like 'kit-v0.99.0*' -and
        (Test-Path -LiteralPath (Join-Path $dir 'server\kafka_server.py')) -and (Test-Path -LiteralPath (Join-Path $dir 'server\lexicon.txt')))
    Check 'the first install: a Python environment only administrators can change, with the pinned packages' ((Test-TrustedVenv $venv) -and (Test-KeptVenv $venv))
    Check "the first install: no Python ran with the player's PYTHONPATH" (-not (Test-Path -LiteralPath $ran))
    Check 'the first install: the voice is registered and its DLL signed' ((Get-RegValue $token 'CLSID') -eq $Clsid -and
        "$((Get-AuthenticodeSignature -LiteralPath (Join-Path $dir 'kafka_sapi.dll')).Status)" -eq 'Valid')
    $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    Check "the first install: the server's task is there, the voice test's is not" ($task -and "$(@($task.Actions)[0].Execute)".Trim([char]34) -ieq (Join-Path $venv 'Scripts\pythonw.exe') -and
        -not (Get-ScheduledTask -TaskName $VoiceTestTaskName -ErrorAction SilentlyContinue))
    Check 'the first install: its temporary folder is gone' (@(Get-TempFolders).Count -eq $temps)

    # get-kafka.ps1 takes the small update when its own copy of the permission check passes for each of these
    $getKafka = [Management.Automation.Language.Parser]::ParseFile((Join-Path $repo 'get-kafka.ps1'), [ref]$null, [ref]$null)
    . ([scriptblock]::Create($getKafka.Find({ param($a) $a -is [Management.Automation.Language.FunctionDefinitionAst] -and $a.Name -eq 'Test-AdminsOnly' }, $true).Extent.Text))
    $list = [scriptblock]::Create($getKafka.Find({ param($a) $a -is [Management.Automation.Language.AssignmentStatementAst] -and $a.Left.Extent.Text -eq '$runs' }, $true).Right.Extent.Text)
    $existingInstallDir = $dir; $venvDir = $venv; $venvHome = Get-VenvHome $venv
    $asked = @(& $list)
    $open = @($asked | Where-Object { -not (Test-AdminsOnly $_ -InstallFolder:($_ -eq $dir)) })
    Check 'the first install: get-kafka.ps1 would take the small update for the next one' ($asked.Count -eq 8 -and $asked -contains $dir -and $open.Count -eq 0) "$($asked.Count) asked, open: $($open -join ', ')"
    Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $dir) -Value 1
    $stopped = Test-AdminsOnly $dir -InstallFolder
    Clear-LockUnfinished $dir
    Check 'get-kafka.ps1: not over a lock that stopped part way' (-not $stopped -and (Test-AdminsOnly $dir -InstallFolder))
    function Get-Acl { throw 'the module could not be loaded' }
    $unsaid = Test-AdminsOnly $dir -InstallFolder
    Remove-Item function:Get-Acl
    Check 'get-kafka.ps1: permissions that cannot be read do not cost the whole kit' $unsaid

    # ---- The small update, as get-kafka.ps1 has the installer window start it ---------------------------------------
    Set-SmallKit $true
    Write-Stub (Join-Path $dir 'server\engines\mine\engine.json') '{"id": "mine"}'
    $clip = Join-Path $dir 'refs\kafka_ref_clean.wav'
    Write-Stub $clip 'the voice of the player, in the place of the kit''s'
    Set-ItemProperty $SettingsKey -Name 'LuxStream' -Value 'on'
    $made = "$(Get-Content -LiteralPath $marker -Raw)"
    $beside = $KitRuntimeNames + 'onnxruntime-licenses.txt'
    Check 'the first install: ONNX Runtime, DirectML and their licences are in the install folder' (@($beside | Where-Object { -not (Test-Path -LiteralPath (Join-Path $dir $_)) }).Count -eq 0)
    foreach ($f in $beside) { Remove-Item -LiteralPath (Join-Path $dir $f) -Force -ErrorAction SilentlyContinue }   # as a kit before them left it
    Set-KitVersion '0.99.1'
    $code = Invoke-Script 'install.ps1 -SkipPython, over it' $installer ($common + '-SkipPython')
    Check 'the update ends well and keeps the Python environment' ($code -eq 0 -and (Get-InstalledVersion) -like 'kit-v0.99.1*' -and "$(Get-Content -LiteralPath $marker -Raw)" -eq $made) "exit $code"
    Check 'the update brings ONNX Runtime, DirectML and their licences' (@($beside | Where-Object {
        -not (Test-Path -LiteralPath (Join-Path $dir $_)) -or (Get-FileHash -LiteralPath (Join-Path $dir $_)).Hash -ne (Get-FileHash -LiteralPath (Join-Path $kit "app\$_")).Hash }).Count -eq 0)
    Check 'the update keeps the voice engine added by hand and the switch set for everyone' ((Test-Path -LiteralPath (Join-Path $dir 'server\engines\mine\engine.json')) -and
        (Get-RegValue $SettingsKey 'LuxStream') -eq 'on' -and $said -match 'Yourvoiceengines:keptmine')
    Check "the update sets a clip of the player's aside that has the name of the kit's, and says so" ((Get-FileHash -LiteralPath $clip).Hash -eq (Get-FileHash -LiteralPath $kitClip).Hash -and
        [IO.File]::ReadAllText((Join-Path $dir 'set aside\refs\kafka_ref_clean.wav')) -like 'the voice of the player*' -and $said -match 'Setaside:refs.kafka_ref_clean\.wav')

    # ---- The same (started by hand: without -SkipPython) when users can change the Python environment, then the whole
    # install folder: refused before anything changes
    Set-KitVersion '0.99.2'
    foreach ($opened in (Join-Path $venv 'Lib\site-packages'), $dir) {
        Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\icacls.exe') $opened /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null
        Check "get-kafka.ps1 sees that $(Split-Path $opened -Leaf) is open to users" (-not (Test-AdminsOnly $opened -InstallFolder:($opened -eq $dir)))
        $code = Invoke-Script "install.ps1 of the small update, with $opened open to users" $installer $common
        Check "a small update with $(Split-Path $opened -Leaf) open to users stops, and nothing was changed" ($code -ne 0 -and $said -match 'Nothingwaschanged' -and
            (Get-InstalledVersion) -like 'kit-v0.99.1*' -and [bool](Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue)) "exit $code"
    }
    # ---- The full kit locks the folder and makes the environment again
    Set-SmallKit $false
    Set-KitVersion '0.99.3'
    $code = Invoke-Script 'install.ps1, whole, over it' $installer $common
    Check 'a full install over a folder that was open to users ends well, and makes the Python environment again' ($code -eq 0 -and (Get-InstalledVersion) -like 'kit-v0.99.3*' -and
        (Test-TrustedVenv $venv) -and "$(Get-Content -LiteralPath $marker -Raw)" -ne $made) "exit $code"
    Check 'the folder is locked again, and the voice engine in it is kept but turned off' ((Test-OnlyAdminsChange $dir) -and (Test-Path -LiteralPath (Join-Path $dir 'server\engines\mine\engine.json.off')) -and
        $said -match 'Yourvoiceengines:keptbutturnedoff:mine')
    Check "none of it ran a Python with the player's PYTHONPATH" (-not (Test-Path -LiteralPath $ran))
    Check "another engine's voice model is still there" ((Get-FileHash -LiteralPath $otherModel).Hash -eq $otherHash)

    # ---- The folder of an earlier kit, by its own name, with another program in it that has a python\ too: it moves whole --
    Stop-KafkaServer
    [IO.Directory]::Move($dir, $legacy)
    Set-ItemProperty $SettingsKey -Name 'InstallDir' -Value $legacy
    Remove-KitTree (Join-Path $legacy 'python')
    foreach ($rel in 'Another.exe', 'python\its.txt') { Write-Stub (Join-Path $legacy $rel) 'another program' }
    # and a voice model of the player's in the place of the kit's, which this install could not use (another speaker)
    $mineToo = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
    Write-Stub (Join-Path $legacy "$mineToo\config.json") '{"tts_model_type": "custom_voice", "talker_config": {"spk_id": {"somebody": 1}}}'
    Write-Stub (Join-Path $legacy "$mineToo\model.safetensors") 'the fine-tuned model of the player'
    Set-KitVersion '0.99.4'
    $code = Invoke-Script 'install.ps1, whole, where the earlier folder has another program with a Python of its own' $installer $common
    Check "the other program's Python is set aside, the kit's goes in its place, and the end of the install says so" ($code -eq 0 -and $said -match 'inonego' -and $said -match 'Setaside:[^:]*python' -and
        [IO.File]::ReadAllText((Join-Path $dir 'set aside\python\its.txt')) -eq 'another program' -and (Test-Path -LiteralPath (Join-Path $dir 'python\python.exe')) -and (Test-TrustedVenv $venv) -and
        -not (Test-Path -LiteralPath $legacy)) "exit $code"
    Check "a voice model of the player's in the kit's place is set aside, also one that could not speak here" ([IO.File]::ReadAllText((Join-Path $dir "set aside\$mineToo\model.safetensors")) -eq 'the fine-tuned model of the player' -and
        (Get-FileHash -LiteralPath (Join-Path $dir "$mineToo\model.safetensors")).Hash -eq (Get-FileHash -LiteralPath (Join-Path $kit "$mineToo\model.safetensors")).Hash)

    # ---- Uninstall, from the install folder as Uninstall.cmd runs it, once nothing of the player's is in it any more ----
    Remove-Item -LiteralPath (Join-Path $dir 'Another.exe') -Force
    foreach ($theirs in 'set aside', 'server\engines', 'models\Another-Engine--voice') { Remove-KitTree (Join-Path $dir $theirs) }
    $code = Invoke-Script 'uninstall.ps1' (Join-Path $dir 'uninstall.ps1') @()
    $until = (Get-Date).AddSeconds(60)
    while ((Test-Path -LiteralPath $dir) -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
    Check 'uninstall ends well and the install folder goes' ($code -eq 0 -and -not (Test-Path -LiteralPath $dir)) "exit $code"
    Check 'uninstall: the voice, the tasks, the settings and the certificate are gone' (-not (Test-Path -LiteralPath $token) -and -not (Test-Path -LiteralPath $SettingsKey) -and
        @(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue).Count -eq 0 -and
        @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher | Where-Object { $_.Subject -eq $CertSubject }).Count -eq 0)
    Check 'uninstall: its temporary folder is gone' (@(Get-TempFolders).Count -eq $temps)
    # With the install on a drive that is not there now (an unplugged one)
    $gone = @('Q', 'R', 'S', 'T', 'U', 'V' | Where-Object { -not (Test-Path -LiteralPath "$($_):\") })[0] + ':\Kafka'
    Confirm-Key $SettingsKey
    Set-ItemProperty $SettingsKey -Name 'InstallDir' -Value $gone
    Set-ItemProperty $SettingsKey -Name 'TokenKey' -Value (Get-TokenKeyName $voiceName)
    $code = Invoke-Script 'uninstall.ps1, with the install on a drive that is not there' (Join-Path $kit 'install\uninstall.ps1') @()
    Check 'uninstall without the drive of the install ends well, and names the folder that is left' ($code -eq 0 -and $said.Contains("$gone,onadrivethatisnottherenow") -and -not (Test-Path -LiteralPath $SettingsKey)) "exit $code"

    # ---- Another program's folder in Program Files, as a player may type it -----------------------------------------
    $theirs = @{ 'Program.exe' = 'another program'; 'Data\settings.ini' = 'its settings'; 'DirectML.dll' = 'its own DirectML, as games have one'; 'models\checkpoints\big.bin' = 'its model' }
    foreach ($rel in $theirs.Keys) { Write-Stub (Join-Path $shared $rel) $theirs[$rel] }
    $into = $common + @('-InstallDir', $shared)
    $code = Invoke-Script "install.ps1 -InstallDir, into another program's folder" $installer $into
    Check "another program's folder is refused, and nothing is put in it" ($code -ne 0 -and $said -match 'hasotherthingsinit' -and @(Get-ChildItem -LiteralPath $shared -Recurse -File -Force).Count -eq $theirs.Count -and
        -not (Test-Path -LiteralPath $SettingsKey)) "exit $code"
    # Kits up to 0.13.5 went into any folder there: with one in it the update goes on. A clip of the player's is in the folder of an
    # even earlier kit too, by the same name but not the same
    Write-Stub (Join-Path $shared 'kit-version.txt') 'kit-v0.13.4'
    Write-Stub (Join-Path $shared 'refs\mine.wav') 'a clip'
    Write-Stub (Join-Path $legacy 'kit-version.txt') 'kit-v0.13.3'
    Write-Stub (Join-Path $legacy 'refs\mine.wav') 'another clip'
    Write-Stub (Join-Path $legacy 'server\kafka_server.py') 'an earlier server'
    foreach ($f in 'Uninstall.cmd', 'uninstall.ps1') { Write-Stub (Join-Path $legacy $f) 'this would remove what HKLM names' }
    Write-Stub (Join-Path $legacy 'server\lexicon - Copy.txt') 'mine=myne'
    # and a pyvenv.cfg that no kit put there names another Python: the kit's own, one folder down, would follow it
    $another = Join-Path $root 'another python'
    Write-Stub (Join-Path $shared 'pyvenv.cfg') "home = $another"
    $code = Invoke-Script 'install.ps1 -InstallDir, where an earlier kit went into such a folder' $installer $into
    Check 'an install that is there already is updated' ($code -eq 0 -and $said -match 'INSTALLATIONCOMPLETE' -and (Test-Path -LiteralPath (Join-Path $shared 'server\kafka_server.py')) -and
        (Test-TrustedVenv (Join-Path $shared 'venv')) -and [IO.File]::ReadAllText((Join-Path $shared 'server\lexicon - Copy.txt')) -eq 'mine=myne') "exit $code"
    Check "a DirectML.dll of the other program stays as it is, the kit's ONNX Runtime goes beside it, and the install says so" ([IO.File]::ReadAllText((Join-Path $shared 'DirectML.dll')) -eq $theirs['DirectML.dll'] -and
        (Test-Path -LiteralPath (Join-Path $shared 'onnxruntime.dll')) -and $said -match 'DirectML\.dllasitis')
    Check "a pyvenv.cfg in the install folder is set aside, and the Python environment is made from the kit's own Python" ((Get-VenvHome (Join-Path $shared 'venv')) -ieq (Join-Path $shared 'python') -and
        -not (Test-Path -LiteralPath (Join-Path $shared 'pyvenv.cfg')) -and [IO.File]::ReadAllText((Join-Path $shared 'set aside\pyvenv.cfg')) -eq "home = $another" -and $said -match 'Setaside:pyvenv\.cfg') (Get-VenvHome (Join-Path $shared 'venv'))
    Check 'the clip that could not move keeps the earlier folder, and the end of the install says so' ([IO.File]::ReadAllText((Join-Path $legacy 'refs\mine.wav')) -eq 'another clip' -and
        $said -match 'Earlierfolder:[^:]*:?[^:]*KafkaTTSisstillthere' -and -not (Test-Path -LiteralPath (Join-Path $legacy 'Uninstall.cmd')) -and -not (Test-Path -LiteralPath (Join-Path $legacy 'uninstall.ps1')))
    $code = Invoke-Script 'uninstall.ps1, from there' (Join-Path $shared 'uninstall.ps1') @()
    $until = (Get-Date).AddSeconds(60)
    while ((Test-Path -LiteralPath (Join-Path $shared 'Uninstall.cmd')) -and (Get-Date) -lt $until) { Start-Sleep -Seconds 1 }
    $left = @(Get-ChildItem -LiteralPath $shared -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($shared.Length + 1) } | Sort-Object)
    $expected = @(@($theirs.Keys) + 'refs\mine.wav' + 'server\lexicon - Copy.txt' + 'set aside\pyvenv.cfg' | Sort-Object)
    Check "uninstall takes only the kit's own out of it, and names what stays" ($code -eq 0 -and ($left -join '|') -eq ($expected -join '|') -and $said -match 'stays,becausethisinitis,ormaybe,yoursoranotherprogram' -and $said -match 'Program\.exe' -and $said -match 'refs.mine\.wav') "exit $($code): $($left -join '|')"
    $left = @(Get-ChildItem -LiteralPath $legacy -Recurse -File -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($legacy.Length + 1) })
    Check "uninstall leaves the player's clip in the earlier folder, and says so" (($left -join '|') -eq 'refs\mine.wav' -and $said -match 'KafkaTTSstays,becausethisinitmaybeyours') ($left -join '|')
} finally {
    Remove-Item Env:PYTHONPATH, Env:PIP_INDEX_URL -ErrorAction SilentlyContinue
    try { Stop-KafkaServer } catch { }
    foreach ($t in $TaskName, $TrayTaskName, $VoiceTestTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    foreach ($k in $token, "HKLM:\SOFTWARE\Classes\CLSID\$Clsid", $SettingsKey) { Remove-Item -LiteralPath $k -Recurse -Force -ErrorAction SilentlyContinue }
    try { Remove-BridgeCertificates } catch { }
    foreach ($l in 'Test Kafka Voice.lnk', 'Kafka Doctor.lnk') { Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) $l) -Force -ErrorAction SilentlyContinue }
    Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName) -Recurse -Force -ErrorAction SilentlyContinue
    if ($null -ne $savedName) { Set-ItemProperty $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
    foreach ($d in $dir, $chosen, $shared, $legacy, $root) { if (Test-Path -LiteralPath $d) { & cmd.exe /d /c "rmdir /s /q `"$d`"" 2>&1 | Out-Null } }
}
if ($failed) { Write-Host "$failed whole-install check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all whole-install checks passed'
exit 0
