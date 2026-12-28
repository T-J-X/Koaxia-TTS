<#
  Gate C on a clean, disposable Windows runner. The kit comes from the same manual dry run.
  Setup, SAPI, both updaters and removal are real. Only the old install, the release host and
  the process-trace controls are fixtures. Do not run this against a player's installation.
#>
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-StrictMode -Version 2
if ($env:CI -ne 'true' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:GITHUB_EVENT_NAME -ne 'workflow_dispatch' -or $env:DRY_RUN -ne 'true' -or $env:RUNNER_OS -ne 'Windows' -or
    -not [Environment]::Is64BitProcess -or $PSVersionTable.PSVersion.Major -ne 5) {
    throw 'This test installs into Program Files on a fresh hosted Windows runner only.'
}
$me = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw 'Expected a runner with administrator rights.' }
$version = $env:BETA_VERSION
if ($version -cnotmatch '^v0\.[1-9][0-9]{0,3}00\.(0|[1-9][0-9]{0,5})$') { throw 'Expected a Beta kit number.' }
$repo = Split-Path (Split-Path $PSScriptRoot)
$release = Join-Path $env:RUNNER_TEMP 'lifecycle-release'
$updates = Join-Path $env:RUNNER_TEMP 'lifecycle-small'
$tools = Join-Path $env:RUNNER_TEMP 'lifecycle-tools'
$work = Join-Path $env:RUNNER_TEMP 'native trial'
$kit = Join-Path $work "KafkaTTS_$version"
$kitApp = Join-Path $kit 'app\Koaxia TTS.exe'
$small = Join-Path $work 'KafkaTTS_update'
$smallApp = Join-Path $small 'app\Koaxia TTS.exe'
$install = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS'
$app = Join-Path $install 'Koaxia TTS.exe'
$settings = 'HKLM:\SOFTWARE\KafkaTTS'
$token = 'HKLM:\SOFTWARE\Microsoft\Speech\Voices\Tokens\SpokenPlayers_kafka'
$clsid = '{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}'
$class = "HKLM:\SOFTWARE\Classes\CLSID\$clsid"
$personal = Join-Path $env:USERPROFILE 'Koaxia voices\Lifecycle test\mine.txt'
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
$configuration = Join-Path $install "$model\speech_tokenizer\configuration.json"
$python = Join-Path $install 'venv\Scripts\pythonw.exe'
$stamp = Join-Path $install 'kit-version.txt'
$manifest = 'native-files.sha256'
$installedHashes = @{}
$system = [Environment]::SystemDirectory
$shell = Join-Path $system 'WindowsPowerShell\v1.0\powershell.exe'
$cmd = Join-Path $system 'cmd.exe'
# Keep the runner's developer tools and Windows' optional py.exe launcher off the test process's PATH.
$env:PATH = "$system;$system\Wbem;$PSHOME"
$trace = 'native-' + [guid]::NewGuid().ToString('N')
$control = Join-Path $work 'pythonw.exe'
$playerModel = 'models\Player--Download\model.safetensors'
$owned = @('voices\Player voice\mine.txt', $playerModel, 'server\engines\Local engine\mine.txt',
    'server\kafkatts\clauses.py', 'server\kafkatts\personal.py')
$registry = $settings, $token, $class
$links = @(
    (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'Koaxia TTS'),
    (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'Test Kafka Voice.lnk'),
    (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'Kafka Doctor.lnk')
)

function Require([bool]$Condition, [string]$What) {
    if (-not $Condition) { throw "FAILED  $What" }
}
function Wait-For([string]$What, [scriptblock]$Test, [int]$Seconds = 30) {
    $until = [datetime]::UtcNow.AddSeconds($Seconds)
    do {
        if (& $Test) { return }
        Start-Sleep -Milliseconds 300
    } while ([datetime]::UtcNow -lt $until)
    throw "Timed out after $Seconds seconds waiting for $What."
}
function Write-Fixture([string]$Path, [string]$Text) {
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Path))
    [IO.File]::WriteAllText($Path, $Text)
}
function Get-Health {
    try { return Invoke-RestMethod -Uri 'http://127.0.0.1:41729/health' -UseBasicParsing -MaximumRedirection 0 -TimeoutSec 3 } catch { return $null }
}
function Get-Programs {
    Get-CimInstance Win32_Process -Filter "Name='Koaxia TTS.exe' OR Name='koaxia-phonemes.exe'"
}
function Get-Pipes {
    [IO.Directory]::GetFiles('\\.\pipe\', 'KafkaTTS*')
}
function Get-Registration([string]$Path, [string]$Name) {
    $key = Get-Item -LiteralPath $Path
    try { return $key.GetValue($Name) } finally { $key.Close() }
}
function Assert-NoRecoveryKey {
    Require (-not (Test-Path -Path 'HKLM:\SOFTWARE\Koaxia-Setup-*')) 'setup left an unfinished registry backup'
}
function Assert-NoRegistration {
    Assert-NoRecoveryKey
    foreach ($path in $registry + $links) { Require (-not (Test-Path -LiteralPath $path)) "registration or shortcut left at $path" }
    $tasks = @(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue)
    Require ($tasks.Count -eq 0) 'a Koaxia task is present'
    $certs = @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher |
        Where-Object { $_.Subject.Replace('"', '') -eq 'CN=Kafka TTS voice (signed on this PC only)' })
    Require ($certs.Count -eq 0) 'a Koaxia machine certificate is present'
    Require (@(Get-Pipes).Count -eq 0 -and -not (Get-Health)) 'the voice service is still available'
}

# Subscribe before starting anything from the kit. ProcessStartTrace also sees tasks and processes that
# exit before Get-Process could poll them. Only the exact PID of a deliberately short Rust control is exempt.
function Read-Starts([int]$Expected = 0) {
    $found = $false
    foreach ($event in @(Get-Event | Where-Object { $_.SourceIdentifier -eq $trace })) {
        $started = $event.SourceEventArgs.NewEvent
        Remove-Event -EventIdentifier $event.EventIdentifier
        if ($started.ProcessName -notmatch '^(i?python.*|pypy.*|pyw?\.exe|pip[0-9.]*\.exe)$') { continue }
        if ($Expected -gt 0 -and -not $found -and $started.ProcessName -eq 'pythonw.exe' -and $started.ProcessID -eq $Expected) {
            $found = $true
        } else {
            throw "Python process started during the native trial: $($started.ProcessName), PID $($started.ProcessID)."
        }
    }
    return $found
}
function Confirm-Trace {
    [void](Read-Starts)
    $info = [Diagnostics.ProcessStartInfo]::new($control, '--trace-control')
    $info.UseShellExecute = $false
    $p = [Diagnostics.Process]::Start($info)
    try {
        Require ($p.WaitForExit(5000) -and $p.ExitCode -eq 0) 'the process-trace control failed'
        Wait-For 'the short-lived pythonw.exe control in ProcessStartTrace' { Read-Starts $p.Id } 15
    } finally { $p.Dispose() }
    Write-Host 'ProcessStartTrace caught the short-lived Rust control.'
}

# Keep the current directory outside the install so Uninstall.cmd can remove its own files.
function Invoke-Program([string]$Label, [string]$File, [string]$Arguments, [hashtable]$EnvVars = @{},
                        [int]$Expected = 0, [int]$Seconds = 900) {
    Write-Host "Running $Label"
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.UseShellExecute = $false
    $info.FileName = $File
    $info.Arguments = $Arguments
    $info.WorkingDirectory = $work
    foreach ($key in $EnvVars.Keys) { $info.EnvironmentVariables[$key] = $EnvVars[$key] }
    $p = [Diagnostics.Process]::Start($info)
    try {
        if (-not $p.WaitForExit($Seconds * 1000)) {
            $p.Kill()
            throw "$Label timed out."
        }
        [void](Read-Starts)
        Require ($p.ExitCode -eq $Expected) "$Label exited with $($p.ExitCode), expected $Expected"
    } finally { $p.Dispose() }
}

function Assert-File([string]$Path, [string]$Hash, [long]$Size) {
    $item = Get-Item -LiteralPath $Path
    Require ($item.Length -eq $Size -and (Get-FileHash -LiteralPath $Path).Hash -eq $Hash) "size or SHA-256 differs for $($item.Name)"
}

function Expand-Release {
    $meta = Get-Content -LiteralPath "$release\kit.json" -Raw | ConvertFrom-Json
    Require ($meta.version -ceq $version -and $meta.zip -ceq "KafkaTTS_$version.zip") 'the wrong release was downloaded'
    Require (@(Get-ChildItem -LiteralPath $release -Filter 'KafkaTTS_update.zip*').Count -eq 0) 'this trial must be full only'
    # Win32 can match a trailing .* even without another extension. The
    # corresponding source is a plain .zip and is never a numbered part.
    $parts = @(Get-ChildItem -LiteralPath $release -File | Where-Object { $_.Name -cmatch '\.zip\.[0-9]{3}$' })
    Require ($parts.Count -gt 0 -and $parts.Count -eq $meta.parts.Count) 'missing or extra kit parts'
    $archive = Join-Path $work $meta.zip
    $joined = [IO.File]::Open($archive, 'CreateNew', 'Write')
    try {
        $index = 0
        foreach ($part in $meta.parts) {
            $index++
            Require ($part.name -ceq ('{0}.{1:000}' -f $meta.zip, $index)) 'unexpected part name or order'
            $path = Join-Path $release $part.name
            Assert-File $path $part.sha256 $part.size
            $stream = [IO.File]::OpenRead($path)
            try { $stream.CopyTo($joined) } finally { $stream.Dispose() }
        }
    } finally { $joined.Dispose() }
    Assert-File $archive $meta.sha256 $meta.size
    & "$system\tar.exe" -xf $archive -C $work
    Require ($LASTEXITCODE -eq 0) 'could not unpack the checked archive'
    [IO.File]::Delete($archive)
    Require ([IO.File]::ReadAllText((Join-Path $kit 'kit-version.txt')).Trim() -ceq $version) 'wrong version in the archive'
    $blocked = @(Get-ChildItem -LiteralPath $kit -Recurse -Force | Where-Object {
        $_.Name -match '^python|^(venv|wheels|__pycache__)$|(\.py[codwz]?|\.whl)$'
    })
    Require ($blocked.Count -eq 0) 'Python files in the native kit'

    # Compare the public models against the repository pins independently of the kit and installer.
    $pins = @{ 'sovits-v2pro' = 'voices\sovits-v2pro'; 'native-backup' = '.'; 'native-assets' = 'install\assets'; 'native-terms' = 'notices' }
    foreach ($list in $pins.Keys) {
        $base = Join-Path $kit $pins[$list]
        foreach ($line in (Get-Content -LiteralPath "$repo\tools\kit-inputs\$list.sha256")) {
            $hash, $size, $name = $line -split '\s+', 3
            Assert-File (Join-Path $base $name) $hash $size
        }
    }
    $sourceHash = [IO.File]::ReadAllText((Join-Path $kit 'notices\Source.sha256')).TrimEnd()
    Require ($sourceHash -cmatch '^([a-f0-9]{64})  koaxia-phonemes-source\.zip$') 'unexpected source inventory'
    $expectedSource = $Matches[1]
    foreach ($folder in $release, (Join-Path $updates 'inputs')) {
        $source = Join-Path $folder 'koaxia-phonemes-source.zip'
        Require ((Get-FileHash -LiteralPath $source).Hash -eq $expectedSource) 'the corresponding source does not match'
    }
    # The app and bridge are signed on this PC. Everything else is copied byte for byte.
    foreach ($line in (Get-Content -LiteralPath "$kit\$manifest")) {
        Require ($line -cmatch '^([a-fA-F0-9]{64}) ([1-9][0-9]*) ([A-Za-z0-9+_. /-]+)$') 'malformed native inventory'
        $hash, $size, $name = $Matches[1], $Matches[2], $Matches[3]
        Require ($name -notmatch '(^|/)(\.{0,2})(/|$)') 'unsafe path in native inventory'
        if ($name -clike 'app/*') { $target = $name.Substring(4) }
        elseif ($name -cmatch '^install/(Uninstall\.cmd$|tutorial\.html$|assets/)') { $target = $name.Substring(8) }
        elseif ($name -ceq 'server/lexicon.txt') {
            # Neither the fresh install nor this Alpha fixture has a player-edited lexicon.
            $installedHashes.Add('server/lexicon.default.txt', @{ Hash = $hash; Size = $size })
            $target = $name
        }
        elseif ($name -ceq 'kit-version.txt' -or $name -cmatch '^(voices/sovits-v2pro|piper|phonemes|notices)/') { $target = $name }
        else { continue }
        $installedHashes.Add($target, @{ Hash = $hash; Size = $size })
    }
    foreach ($target in 'Koaxia TTS.exe', 'Uninstall.cmd', 'tutorial.html', 'onnxruntime.dll', 'DirectML.dll', 'notices/Source.sha256',
            'kit-version.txt', 'server/lexicon.txt', 'server/lexicon.default.txt', 'piper/README.md',
            'voices/sovits-v2pro/voice.json', 'voices/sovits-v2pro/sovits-onnx.json', 'piper/en_US-kafka-medium.onnx',
            'phonemes/koaxia-phonemes.exe', 'phonemes/espeak-ng-data/en-us') {
        Require ($installedHashes.ContainsKey($target)) "the inventory lacks $target"
    }
    Require (@($installedHashes.Keys | Where-Object { $_ -clike 'assets/*' }).Count -gt 0) 'the guide has no assets'
    $installedHashes.Remove('Koaxia TTS.exe')
    $installedHashes.Add($manifest, @{ Hash = (Get-FileHash -LiteralPath "$kit\$manifest").Hash; Size = (Get-Item -LiteralPath "$kit\$manifest").Length })
    Write-Host "Checked all $index kit parts and the voice, guide and notice pins."
    return $meta
}

# Only the full release goes to either Alpha updater. Check the actual
# bytes of the separately packaged small archive before using it.
function Expand-SmallUpdate {
    $archive = Join-Path $updates 'small.zip'
    $line = [IO.File]::ReadAllText((Join-Path $updates 'small.zip.sha256')).TrimEnd()
    Require ($line -cmatch '^([a-f0-9]{64})  small\.zip$') 'unexpected small archive inventory'
    Require ((Get-FileHash -LiteralPath $archive).Hash -eq $Matches[1]) 'wrong small archive hash'
    Require (-not (Test-Path -LiteralPath $small)) 'expected a fresh small update folder'
    & "$system\tar.exe" -xf $archive -C $work
    Require ($LASTEXITCODE -eq 0) 'could not unpack the small archive'
    Require ((Test-Path -LiteralPath $smallApp) -and -not (Test-Path -LiteralPath "$small\voices") -and
        -not (Test-Path -LiteralPath "$small\piper")) 'small update includes voice files or has no app'
    $sizes = @([IO.File]::ReadAllLines((Join-Path $kit 'kit-manifest.txt')) | Where-Object {
        $_ -cnotmatch '^[1-9][0-9]* (piper/|voices/sovits-v2pro/)'
    })
    Require ([IO.File]::ReadAllText((Join-Path $small 'kit-manifest.txt')) -ceq (($sizes -join "`n") + "`n")) 'small update file list differs'
    Require ((Get-FileHash -LiteralPath (Join-Path $small $manifest)).Hash -eq $installedHashes[$manifest].Hash) 'small update hashes differ'
    $files = @(Get-ChildItem -LiteralPath $small -Force -File -Recurse)
    Require ($files.Count -eq ($sizes.Count + 1)) 'extra or missing files in the small archive'
    foreach ($entry in $files) {
        $rel = $entry.FullName.Substring($small.Length + 1)
        if ($rel -ceq 'kit-manifest.txt') { continue }
        $original = Get-Item -LiteralPath (Join-Path $kit $rel)
        Assert-File $entry.FullName (Get-FileHash -LiteralPath $original.FullName).Hash $original.Length
    }
    Write-Host "Checked $($files.Count) small update files against the full kit."
}

function Test-SmallUpdate([int]$Previous) {
    $arguments = '--install --kit "{0}" --yes --fast-update' -f $small
    # The backup is also omitted from the small archive. Temporarily move
    # one file the live process never loads out of the backup folder.
    $notice = Join-Path $install 'piper\README.md'
    $saved = Join-Path $install 'README.held'
    [IO.File]::Move($notice, $saved)
    try {
        Invoke-Program 'missing Piper file needs full kit' $smallApp "$arguments --check" -Expected 5
        Require (-not (Test-Path -LiteralPath $notice)) 'preflight replaced a missing file'
        Require ((Get-Health).supervisor.pid -eq $Previous) 'preflight replaced the live server'
    } finally { [IO.File]::Move($saved, $notice) }
    $voice = Join-Path $install 'voices\sovits-v2pro\voice.json'
    $original = [IO.File]::ReadAllBytes($voice)
    $changed = $original.Clone()
    $changed[0] = $changed[0] -bxor 1
    try {
        [IO.File]::WriteAllBytes($voice, $changed)
        Invoke-Program 'same-size voice edit needs full kit' $smallApp "$arguments --check" -Expected 5
        Require ([IO.File]::ReadAllBytes($voice)[0] -eq $changed[0]) 'preflight replaced the edited file'
        Require ((Get-Health).supervisor.pid -eq $Previous) 'preflight replaced the live server'
    } finally { [IO.File]::WriteAllBytes($voice, $original) }
    $backup = Join-Path $install 'piper\en_US-kafka-medium.onnx'
    $times = @([IO.File]::GetLastWriteTimeUtc($voice), [IO.File]::GetLastWriteTimeUtc($backup))
    Invoke-Program 'small update preflight' $smallApp "$arguments --check"
    Invoke-Program 'small update over the native installation' $smallApp $arguments
    $current = Test-Installed $false 'Small'
    Require ($current -ne $Previous) 'small update left the old server running'
    Require ([IO.File]::GetLastWriteTimeUtc($voice) -eq $times[0] -and
        [IO.File]::GetLastWriteTimeUtc($backup) -eq $times[1]) 'small update rewrote a reused voice'
    Confirm-Trace
}

# Deny a rename of the last generated file. At this point the new bridge
# and app have been signed and placed, but no version has been committed.
function Test-NativeRollback {
    $start = Join-Path $install 'start-server.cmd'
    $inventory = Join-Path $install $manifest
    $before = @{}
    foreach ($part in $app, "$install\kafka_sapi.dll", $stamp, $start, $inventory, "$install\server\lexicon.txt") {
        $before[$part] = (Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash
    }
    $thumb = Get-Registration $settings 'Certificate'
    $lock = [IO.File]::Open($start, 'Open', 'Read', 'Read')
    try {
        Invoke-Program 'late replacement failure during a small update' $smallApp ('--install --kit "{0}" --yes --fast-update' -f $small) -Expected 1
    } finally { $lock.Dispose() }
    $report = [IO.File]::ReadAllText((Join-Path $env:ProgramData 'KafkaTTS\install-live.log'))
    Require ($report.Contains('Could not replace start-server.cmd') -and
        -not $report.Contains('could not be completely restored')) 'the intended late failure did not roll back cleanly'
    Assert-NoRecoveryKey
    Require (-not (Test-Path -Path "$install\.koaxia-setup-*")) 'setup left a transaction folder after rollback'
    foreach ($part in $before.Keys) {
        Require ((Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash -ceq $before[$part]) "rollback changed $part"
    }
    Require ((Get-Registration $settings 'Certificate') -eq $thumb) 'rollback changed the registered certificate'
    Assert-InstalledSignatures $thumb
    $task = Get-ScheduledTask -TaskName 'KafkaTTS Server'
    Require ($task.Actions[0].Execute -eq $app -and $task.Actions[0].Arguments -eq '--server --port 41729') 'the old task did not come back'
    if (-not (Get-Health)) { Start-ScheduledTask -TaskName 'KafkaTTS Server' }
    $previous = Test-Speech 'Rollback'
    Test-PlayerFiles $false
    Confirm-Trace

    # Both missing and invalid inventories must stop an uninstall while the
    # working server and its registration are still intact.
    $bytes = [IO.File]::ReadAllBytes($inventory)
    try {
        foreach ($fault in 'missing', 'malformed') {
            if ($fault -eq 'missing') { [IO.File]::Delete($inventory) }
            else { [IO.File]::WriteAllText($inventory, 'invalid') }
            Invoke-Program "refuse uninstall with $fault inventory" $app '--uninstall --yes' -Expected 1 -Seconds 90
            Require ((Get-Health).supervisor.pid -eq $previous) 'a refused uninstall stopped speech'
            Require ((Get-Registration $settings 'Certificate') -eq $thumb -and
                (Test-Path -LiteralPath "$install\Uninstall.cmd")) 'a refused uninstall changed registration or files'
        }
    } finally { [IO.File]::WriteAllBytes($inventory, $bytes) }
    [void](Test-Speech 'Refusal')
    Confirm-Trace
    Write-Host 'A failed replacement restored the working voice. Both invalid inventories were refused before uninstall.'
}

function Test-PlayerFiles([bool]$FromAlpha) {
    Require ([IO.File]::ReadAllText($personal) -ceq 'player voice') 'the personal voices folder changed'
    if ($FromAlpha) {
        foreach ($path in $owned) {
            Require ([IO.File]::ReadAllText((Join-Path $install $path)) -ceq $path) "a player file changed at $path"
        }
    }
}

function New-Alpha {
    Require (-not (Test-Path -LiteralPath $install)) 'expected a fresh stand-in folder'
    Assert-NoRegistration
    Write-Fixture $stamp 'kit-v0.13.6'
    [IO.File]::Copy((Join-Path $tools 'alpha.exe'), $app)
    # Use the exact tagged scripts. Edited and unrelated names alongside them
    # are player files and must survive both the update and the uninstall.
    [void][IO.Directory]::CreateDirectory((Join-Path $install 'server\kafkatts'))
    $scripts = 'kafka_server.py', 'kafkatts\__init__.py', 'kafkatts\guard.py'
    foreach ($name in $scripts) {
        [IO.File]::Copy("$repo\alpha-source\server\$name", "$install\server\$name")
    }
    Write-Fixture (Join-Path $install 'venv\pyvenv.cfg') "home = $install\python"
    Write-Fixture (Join-Path $install 'venv\.kafka-ok') 'ok'
    # Only the four untouched launchers from the checked Alpha archive.
    # The process-trace control is a separate file and is never installed.
    $launchers = Join-Path $tools 'alpha-launchers'
    $oldPrograms = @{
        'python\python.exe' = 'python\python.exe'
        'python\pythonw.exe' = 'python\pythonw.exe'
        'venv\Scripts\python.exe' = 'python\Lib\venv\scripts\nt\python.exe'
        'venv\Scripts\pythonw.exe' = 'python\Lib\venv\scripts\nt\pythonw.exe'
    }
    foreach ($name in $oldPrograms.Keys) {
        $file = Join-Path $install $name
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($file))
        [IO.File]::Copy((Join-Path $launchers $oldPrograms[$name]), $file)
    }
    # An interrupted Alpha model download. A single genuine kit file, with no BOM or final newline.
    Write-Fixture $configuration '{"framework": "pytorch", "task": "feature-extraction", "allow_remote": true}'
    foreach ($path in $owned) { Write-Fixture (Join-Path $install $path) $path }
    # A genuine Alpha setup created these files with Administrators as their owner. Runner policy
    # can otherwise assign ownership to the account. Change only this fresh stand-in.
    & "$system\icacls.exe" $install /setowner '*S-1-5-32-544' /T /Q | Out-Null
    Require ($LASTEXITCODE -eq 0) 'could not assign the Alpha fixture to Administrators'
    (New-Item -Path $settings).Close()
    $values = @{
        InstallDir = $install; TokenKey = 'SpokenPlayers_kafka'; InstallerEngine = 'ps'
        ServerEngine = 'python'; ServerPythonw = $python; ServerDir = "$install\server"
    }
    foreach ($key in $values.Keys) { Set-ItemProperty -LiteralPath $settings -Name $key -Value $values[$key] }

    # Before a successful line, every Alpha component and every player file must survive.
    Invoke-Program 'small update from Alpha' $smallApp ('--install --kit "{0}" --no-questions --fast-update --check' -f $small) -Expected 5
    Assert-File $configuration '6bc26d64eb5024b4d1dab5a52371958b429256d6c9d59787f1f5294a54e0cebd' 76
    foreach ($name in $oldPrograms.Keys) {
        $original = Join-Path $launchers $oldPrograms[$name]
        Assert-File (Join-Path $install $name) (Get-FileHash -LiteralPath $original).Hash (Get-Item -LiteralPath $original).Length
    }
    foreach ($name in $scripts) {
        $original = "$repo\alpha-source\server\$name"
        Assert-File "$install\server\$name" (Get-FileHash -LiteralPath $original).Hash (Get-Item -LiteralPath $original).Length
    }
    Require ([IO.File]::ReadAllText((Join-Path $install 'venv\pyvenv.cfg')) -ceq "home = $install\python" -and
        [IO.File]::ReadAllText((Join-Path $install 'venv\.kafka-ok')) -ceq 'ok') 'failed preflight changed the Alpha environment'
    Require ([IO.File]::ReadAllText($stamp) -ceq 'kit-v0.13.6' -and
        (Get-Registration $settings 'ServerPythonw') -eq $python) 'failed preflight modified the Alpha'
    Test-PlayerFiles $true
}

# In this isolated trial the worker receives only the supervisor's primary lines.
# worker.rs polls its snapshot once a second. Wait for the worker's lines to
# agree with the supervisor before trusting cache_hits, including after Setup.
function Test-ReadyVoice($Health) {
    return ($Health -and $Health.state -eq 'ready' -and $Health.voice -eq 'qwen' -and
        $Health.model_id -eq 'sovits-v2pro' -and $Health.backend -match '^sovits-v2pro \((CPU|DirectML)\)$' -and
        ($Health.cache_hits -is [int] -or $Health.cache_hits -is [long]) -and $Health.cache_hits -ge 0 -and
        $Health.lines -eq $Health.lines_by_voice.qwen -and $null -eq $Health.last_line)
}

# The HTTP health check deliberately conceals the last spoken text in pipe mode.
# Memory and disk cache hits both count as primary lines. Check both counters.
function Test-PrimaryLine($Before, $After, [switch]$Repeat) {
    return ((Test-ReadyVoice $Before) -and (Test-ReadyVoice $After) -and
        $After.supervisor.pid -eq $Before.supervisor.pid -and $After.worker.pid -eq $Before.worker.pid -and
        $After.backend -eq $Before.backend -and $After.cache_hits -eq ($Before.cache_hits + [int]$Repeat.IsPresent) -and
        $After.lines_by_voice.qwen -eq ($Before.lines_by_voice.qwen + 1) -and
        $After.lines_by_voice.piper -eq $Before.lines_by_voice.piper)
}

function Test-Speech([string]$Stage, [switch]$Repeat) {
    Wait-For 'the installed SoVITS voice and current worker counters' { Test-ReadyVoice (Get-Health) } 300
    $before = Get-Health
    Require (Test-ReadyVoice $before) 'the voice changed before the SAPI test'
    $processes = @(Get-Programs | Where-Object { $_.ExecutablePath -eq $app })
    $servers = @($processes | Where-Object { $_.CommandLine -match ' --server\b' })
    $workers = @($processes | Where-Object { $_.CommandLine -match ' --voice-worker\b' })
    Require ($servers.Count -eq 1 -and $servers[0].ProcessId -eq $before.supervisor.pid) 'unexpected supervisor'
    Require ($workers.Count -eq 1 -and $workers[0].ProcessId -eq $before.worker.pid) 'unexpected voice worker'
    $runtime = @((Get-Process -Id $before.worker.pid).Modules | Where-Object { $_.ModuleName -eq 'onnxruntime.dll' })
    Require ($runtime.Count -eq 1 -and $runtime[0].FileName -eq "$install\onnxruntime.dll") 'worker loaded a different ONNX Runtime'
    $pipe = "\\.\pipe\KafkaTTS-$($me.Identity.User.Value)"
    Require (((Get-Pipes) -join '|') -eq $pipe) 'unexpected voice pipe'
    $kind = if ($Repeat) { 'one cache hit' } else { 'fresh synthesis' }
    $argsForSpeech = '-NoProfile -NonInteractive -File "{0}\native_speech.ps1" -Stage {1}' -f $PSScriptRoot, $Stage
    Invoke-Program "$Stage SAPI test (expect $kind)" $shell $argsForSpeech -Seconds 90
    Wait-For "one SoVITS line with $kind and no Piper line" {
        Test-PrimaryLine $before (Get-Health) -Repeat:$Repeat
    } 10
    Write-Host "$Stage SAPI test confirmed $kind on $($before.backend). Piper's count did not change."
    return $before.supervisor.pid
}

# Setup signs both binaries on this PC. Uninstall uses the registered
# thumbprint to distinguish them from files that belong to somebody else.
function Assert-InstalledSignatures([string]$Thumb) {
    Require ($Thumb -match '^[0-9a-f]{40}$') 'missing or invalid registered certificate'
    foreach ($store in 'Root', 'TrustedPublisher') {
        $certs = @(Get-ChildItem -Path "Cert:\LocalMachine\$store" |
            Where-Object { $_.Subject.Replace('"', '') -eq 'CN=Kafka TTS voice (signed on this PC only)' })
        Require ($certs.Count -eq 1 -and $certs[0].Thumbprint -eq $Thumb) "unexpected kit certificate in $store"
    }
    foreach ($part in $app, "$install\kafka_sapi.dll") {
        $sig = Get-AuthenticodeSignature -LiteralPath $part
        Require ($sig.Status -eq 'Valid' -and $sig.SignerCertificate.Thumbprint -eq $Thumb) "unexpected signer for $part"
    }
}

# Read the four links without saving or opening them. A missing shortcut
# must not pass merely because uninstall left no shortcut behind.
function Assert-Shortcut($Reader, [string]$Path, [string]$Target, [string]$Arguments) {
    Require (Test-Path -LiteralPath $Path -PathType Leaf) "missing shortcut $Path"
    $shortcut = $Reader.CreateShortcut($Path)
    Require ($shortcut.TargetPath -eq $Target -and [string]$shortcut.Arguments -ceq $Arguments -and
        $shortcut.WorkingDirectory -eq $install) "wrong shortcut $Path"
}

function Test-Installed([bool]$FromAlpha, [string]$Stage) {
    Assert-NoRecoveryKey
    $report = [IO.File]::ReadAllText((Join-Path $env:ProgramData 'KafkaTTS\install-live.log'))
    Require ($report.Contains('KOAXIA TTS // INSTALLATION COMPLETE') -and $report.Contains('SAPI memory stream')) 'setup did not confirm speech through Windows'
    if ($FromAlpha) {
        $retained = "$install\models ($($playerModel.Length) bytes)"
        Require ($report.Contains($retained)) 'the retained model folder and its size were not reported'
    }
    Require ([IO.File]::ReadAllText($stamp).Trim() -ceq $version) 'wrong installed version'
    foreach ($name in $installedHashes.Keys) {
        $item = $installedHashes[$name]
        Assert-File (Join-Path $install $name) $item.Hash $item.Size
    }
    foreach ($old in 'python', 'venv', 'server\kafka_server.py', 'server\kafkatts\__init__.py', 'server\kafkatts\guard.py', $model) {
        Require (-not (Test-Path -LiteralPath (Join-Path $install $old))) "Alpha files still present at $old"
    }
    Require ((Get-Registration $settings 'InstallDir') -eq $install -and $null -eq (Get-Registration $settings 'ServerPythonw') -and
        $null -eq (Get-Registration $settings 'ServerDir') -and (Get-Registration $settings 'ServerArgs') -eq '--port 41729') 'wrong native server registration'
    $task = Get-ScheduledTask -TaskName 'KafkaTTS Server'
    Require (@($task.Actions).Count -eq 1 -and $task.Actions[0].Execute -eq $app -and
        $task.Actions[0].Arguments -eq '--server --port 41729') 'the task must run the installed server'
    $launcher = [IO.File]::ReadAllText((Join-Path $install 'start-server.cmd'))
    Require ($launcher -match 'Koaxia TTS\.exe" --server --port 41729\b' -and $launcher -notmatch 'python|kafka_server\.py') 'wrong fallback server command'
    $dll = Join-Path $install 'kafka_sapi.dll'
    Require ((Get-Registration $token 'CLSID') -eq $clsid -and
        (Get-Registration "$class\InprocServer32" '') -eq $dll) 'wrong SAPI registration'
    # The SAPI check speaks to a running server. It cannot prove the token
    # still points to the installed launcher when the server is stopped.
    $start = '"{0}" /d /s /c ""{1}\start-server.cmd""' -f $cmd, $install
    Require ((Get-Registration $token 'StartCommand') -eq $start -and
        (Get-Registration $token 'ServerHost') -eq '127.0.0.1' -and (Get-Registration $token 'ServerPort') -eq 41729 -and
        (Get-Registration $token 'FirstAudioMs') -eq 6000) 'wrong SAPI server settings'
    Assert-InstalledSignatures (Get-Registration $settings 'Certificate')
    $reader = New-Object -ComObject WScript.Shell
    Assert-Shortcut $reader (Join-Path $links[0] 'Koaxia TTS.lnk') $app ''
    Assert-Shortcut $reader (Join-Path $links[0] 'Koaxia TTS guide.lnk') (Join-Path $install 'tutorial.html') ''
    Assert-Shortcut $reader $links[1] $app '--test-voice'
    Assert-Shortcut $reader $links[2] $app '--doctor'
    Test-PlayerFiles $FromAlpha
    Write-Host "Checked $($installedHashes.Count) installed files, both signatures, four shortcuts, the server task and SAPI registration."
    $server = Test-Speech $Stage
    Confirm-Trace
    return $server
}

function Remove-Installed([bool]$FromAlpha) {
    try {
        Invoke-Program 'Uninstall.cmd' $cmd ('/d /s /c ""{0}\Uninstall.cmd" --yes"' -f $install) -Seconds 180
    } catch {
        $failure = $_
        # The running Rust app logs independently of the CMD wrapper, which it may remove.
        # Record bounded diagnostics on this disposable runner, without accepting a bad exit.
        try {
            $log = Join-Path $env:ProgramData 'KafkaTTS\install-live.log'
            if (Test-Path -LiteralPath $log -PathType Leaf) {
                Write-Host 'Uninstall installer log (last 40 lines, at most 512 chars each):'
                foreach ($line in @(Get-Content -LiteralPath $log -Tail 40)) {
                    $safe = [string]$line -replace '[\x00-\x08\x0B-\x1F\x7F]', '?'
                    Write-Host $safe.Substring(0, [Math]::Min(512, $safe.Length))
                }
            } else { Write-Host 'Uninstall installer log is absent.' }
        } catch { Write-Host 'Uninstall installer log could not be read.' }
        try {
            Write-Host ('Uninstall residue: folder={0}; app={1}; wrapper={2}; inventory={3}; settings={4}; token={5}; class={6}; processes={7}' -f `
                (Test-Path -LiteralPath $install), (Test-Path -LiteralPath $app), (Test-Path -LiteralPath "$install\Uninstall.cmd"), `
                (Test-Path -LiteralPath "$install\native-files.sha256"), (Test-Path -LiteralPath $settings), `
                (Test-Path -LiteralPath $token), (Test-Path -LiteralPath $class), @(Get-Programs).Count)
        } catch { Write-Host 'Uninstall residue could not be inspected.' }
        throw $failure
    }
    Wait-For 'uninstall and its processes to finish' {
        @(Get-Programs).Count -eq 0 -and -not (Test-Path -LiteralPath $app) -and
            -not (Test-Path -LiteralPath "$install\Uninstall.cmd")
    } 45
    Assert-NoRegistration
    Test-PlayerFiles $FromAlpha
    if ($FromAlpha) {
        $left = @(Get-ChildItem -LiteralPath $install -Recurse -File -Force | ForEach-Object {
            $_.FullName.Substring($install.Length + 1)
        })
        Require ((($left | Sort-Object) -join '|') -ceq (($owned | Sort-Object) -join '|')) 'uninstall left unexpected files'
        # Reset only our known markers and empty folders. Never remove an unexpected file.
        foreach ($path in $owned) { [IO.File]::Delete((Join-Path $install $path)) }
        foreach ($dir in (Get-ChildItem -LiteralPath $install -Recurse -Directory -Force | Sort-Object FullName -Descending)) {
            [IO.Directory]::Delete($dir.FullName)
        }
        [IO.Directory]::Delete($install)
    }
    Wait-For 'the empty install folder to be gone' { -not (Test-Path -LiteralPath $install) }
    Confirm-Trace
    Write-Host 'Uninstall removed the kit and registration and kept every player file.'
}

function Invoke-Download([string]$Mode, $Meta) {
    $fromAlpha = $Mode -ne 'Clean'
    if ($fromAlpha) {
        Write-Host "Upgrading a fresh Alpha 0.13.6 stand-in with $Mode."
        New-Alpha
    } else {
        Write-Host 'Trying a fresh install with the one-line installer.'
        Assert-NoRegistration
        Require (-not (Test-Path -LiteralPath $install)) 'expected no existing installation'
    }
    # The original updater checks space on the ProgramData volume even if
    # downloads live on another disk. Leave its own requirements unchanged.
    $volumes = @($work, $install, $env:ProgramData | ForEach-Object { [IO.Path]::GetPathRoot($_) } | Sort-Object -Unique)
    foreach ($volume in $volumes) {
        $free = [IO.DriveInfo]::new($volume).AvailableFreeSpace
        Write-Host "$volume free before $Mode download (GiB): $([Math]::Round($free / 1GB, 2))"
    }
    $state = Join-Path $work $Mode
    [void][IO.Directory]::CreateDirectory($state)
    $arguments = '"{0}" {1} "{2}"' -f $release, $version, $state
    $server = Start-Process -FilePath "$tools\release.exe" -ArgumentList $arguments -NoNewWindow -PassThru
    try {
        Wait-For 'the local release server' {
            if ($server.HasExited) { throw 'The release fixture stopped.' }
            Test-Path -LiteralPath "$state\ready.txt"
        } 15
        $base = [IO.File]::ReadAllText((Join-Path $state 'ready.txt'))
        Require ($base -cmatch '^http://127\.0\.0\.1:[0-9]+$') 'expected a loopback fixture'
        if ($Mode -ne 'Rust') {
            $api = '/repos/T-J-X/Koaxia-TTS/releases'
            $download = Join-Path $state 'download'
            $vars = @{
                KAFKA_KIT_TEST = '1'; KAFKA_KIT_API = $base; KAFKA_KIT_DIR = $download
                KAFKA_KIT_NONINTERACTIVE = '1'; KAFKA_UPDATE_CHANNEL = 'alpha'; KAFKA_INSTALLER_ENGINE = 'ps'
            }
            Invoke-Program 'get-kafka.ps1' $shell ('-NoProfile -NonInteractive -File "{0}\get-kafka.ps1"' -f $repo) $vars
            Require ((Get-Content -LiteralPath "$download\installed.txt" -Raw).Trim() -ceq "kit-$version") 'wrong update receipt'
        } else {
            $api = '/repos/T-J-X/True-Kafka-TTS/releases'
            $vars = @{ KAFKA_APP_TEST_GITHUB = $base; KAFKA_APP_TEST_INSTALL_ARGS = '--yes' }
            Invoke-Program 'the original Alpha app updater' $app '--update --channel alpha' $vars
            # The updater returns after the first three seconds. Wait for the install it handed off.
            Wait-For 'the new installer to finish' {
                @(Get-Programs | Where-Object { $_.CommandLine -match ' --install\b' }).Count -eq 0
            } 900
        }
        $requests = @(Get-Content -LiteralPath "$state\requests.log")
        Require ($requests -ccontains $api) 'the updater did not read its releases list'
        foreach ($name in @('kit.json') + @($Meta.parts.name)) {
            Require ($requests -ccontains "/dl/kit-$version/$name") "the updater did not download $name"
        }
        Write-Host "$Mode downloaded the complete kit from the local release."
    } finally {
        if (-not $server.HasExited) { $server.Kill(); [void]$server.WaitForExit(5000) }
        $server.Dispose()
    }
    [void](Test-Installed $fromAlpha $Mode)
    Remove-Installed $fromAlpha
    # Only the disposable PowerShell test's private cache. Leave the
    # release and request log available for the next route.
    if ($Mode -ne 'Rust') { Remove-Item -LiteralPath $download -Recurse -Force }
}

# No machine or user state from outside this job is an input to this test.
foreach ($path in $work, $install, (Split-Path $personal), (Join-Path (Split-Path $install) 'KafkaTTS'), 'HKCU:\SOFTWARE\KafkaTTS') {
    Require (-not (Test-Path -LiteralPath $path)) 'expected an unused runner'
}
Require (@(Get-Programs).Count -eq 0) 'a previous instance is running'
Require (@(Get-Command python.exe, pythonw.exe, py.exe, pyw.exe -ErrorAction SilentlyContinue).Count -eq 0) 'Python on the trial PATH'
Assert-NoRegistration
[void][IO.Directory]::CreateDirectory($work)
[IO.File]::Copy("$tools\release.exe", $control)
Register-WmiEvent -Class Win32_ProcessStartTrace -SourceIdentifier $trace | Out-Null
try {
    Confirm-Trace
    $metadata = Expand-Release
    Expand-SmallUpdate
    Write-Fixture $personal 'player voice'
    Invoke-Program 'full kit preflight' $kitApp ('--install --kit "{0}" --no-questions --check' -f $kit)
    Require (-not (Test-Path -LiteralPath $install)) 'preflight installed files'
    Invoke-Program 'clean install from Install.cmd' $cmd ('/d /s /c ""{0}\Install.cmd" --yes"' -f $kit)
    $first = Test-Installed $false 'Direct'
    # Before any repair or update, after the primary counters and the SAPI memory check agreed.
    & "$PSScriptRoot\native_measures.ps1" -Install $install
    # A single positive control, after the idle sample and before changing the kit.
    Require ((Test-Speech 'Direct' -Repeat) -eq $first) 'server changed before the cache repeat'
    [IO.File]::Delete("$install\tutorial.html")
    Invoke-Program 'full repair from the kit' $kitApp ('--install --kit "{0}" --yes' -f $kit)
    $next = Test-Installed $false 'Repair'
    Require ($first -ne $next) 'repair left the old server running'
    Test-SmallUpdate $next
    Test-NativeRollback
    Remove-Installed $false
    # The Alpha preflight still needs the small archive's files. Only
    # discard the full tree, leaving the checked parts for the updaters.
    Remove-Item -LiteralPath $kit -Recurse -Force
    foreach ($mode in 'Clean', 'PowerShell', 'Rust') { Invoke-Download $mode $metadata }
    [IO.File]::Delete($personal)
    [IO.Directory]::Delete((Split-Path $personal))
    Confirm-Trace
} finally {
    try { [void](Read-Starts) } finally {
        Unregister-Event -SourceIdentifier $trace
        Remove-Event -SourceIdentifier $trace -ErrorAction SilentlyContinue
    }
}
Write-Host 'Both clean installs, speech, repair, small update, both full Alpha updates and uninstall passed without Python.'
