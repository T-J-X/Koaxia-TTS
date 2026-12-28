<#
.SYNOPSIS
  All three Rust switches on, as a player has them who sets ServerEngine = rust, Transport = pipe and InstallerEngine =
  rust under HKCU\SOFTWARE\KafkaTTS. The kit players have now (a published one, by its own install.ps1) is updated to
  this kit by the line players paste (get-kafka.ps1), and that to a later one from the app's own button. After each the
  app opens, and a line goes from another program through the bridge DLL the kit ships, over this user's named pipe, to
  the server in the exe. Quit leaves nothing running, and the uninstall nothing behind. Windows PowerShell 5.1,
  administrator rights, a CI runner only (it installs into the real Program Files, and refuses to run where the kit is
  installed).

.DESCRIPTION
  Real: the published kit's files and installer, this kit's server, scripts and bridge DLL, the registry values, the
  tasks, the port and the pipe players use, the app's window and its page, SAPI, signing.
  Stand-ins (kit_stand_in.ps1): the voice model (the server's own stub, a test tone), PyTorch, the graphics card, and
  GitHub for both updates (tools/tests/mock_release.py). -StepExe is this kit's exe: the test build, so that
  it can be told of these and its page can be reached. Exits 1 on any failure.
  -Runtime (the folder of "tools/kit.py runtime") gives this kit the real ONNX Runtime and DirectML, which the published one
  may not have: both updates bring them. With -VoiceFolder (an exported voice folder) that folder is a voice of the player's
  own, in "Koaxia voices" in their user folder before the first update. After it the voice worker starts from the install,
  the voice is picked on the Models tab and the server speaks with it, and it stays the voice from there on: through the
  app's update, Quit and the uninstall, which all meet a voice that holds ONNX Runtime open, and none of which changes the
  folder. (Without -VoiceFolder the app's update finds ONNX Runtime taken out of the install, and brings it again.)
  With -ByWindow the first update goes as a player has it who pastes the line: the published kit's app and its Python server
  run on when the switches change, the installer opens its window, and its own buttons start and finish it. Else that app has
  been opened again with the switches on, and nobody is asked.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\switches_checks.ps1 -StepExe app\target\release\true_kafka_tts.exe -BridgeDll bridge\dist\kafka_sapi.dll
#>
param(
    [Parameter(Mandatory = $true)][string]$StepExe,
    [Parameter(Mandatory = $true)][string]$BridgeDll,
    [string]$Python = 'python',
    # The kit players have, and its fast update's SHA-256
    [string]$Published = 'kit-v0.13.7',
    [string]$PublishedSha256 = '4c6ffb2837e2c4986507b8d91e8765da7cc164dbcd553f64befff7060222ab5c',
    [string]$Runtime = '',
    [string]$VoiceFolder = '',
    [int]$GitHubPort = 41915,
    [int]$PagePort = 41916,
    [int]$LinePort = 41918,
    [switch]$ByWindow,
    [int]$WindowPort = 41919
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this test installs into the real Program Files: run it on a CI runner' }
$install = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $install -Parent
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path
if ($Runtime) { $Runtime = (Resolve-Path -LiteralPath $Runtime).Path }
if ($VoiceFolder) { $VoiceFolder = (Resolve-Path -LiteralPath $VoiceFolder).Path }
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')

$home1 = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS'
if (Test-Path -LiteralPath $home1) { throw "$home1 exists: this test needs a PC without the kit" }
$root = "$(if (Test-Path 'D:\') { 'D:' } else { 'C:' })\kafka_switches"
$releases = Join-Path $root 'releases'
$requests = Join-Path $root 'requests.log'
$data = Join-Path $env:ProgramData 'KafkaTTS'
$log = Join-Path $data 'install-live.log'
$logs = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
$appLog = Join-Path $logs 'app.log'
$exeName = 'Koaxia TTS.exe'
$appExe = Join-Path $home1 $exeName
$port = 41729
$voice = 'Spoken Players Kafka'
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$switches = [ordered]@{ 'ServerEngine' = 'rust'; 'Transport' = 'pipe'; 'InstallerEngine' = 'rust' }
# The default published kit's exact historical pins (f1882d2), not this source tree's new pins.
$publishedPins = [ordered]@{ 'torch' = '2.9.1+cu128'; 'torchaudio' = '2.9.1+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1'; 'piper-tts' = '1.9.0' }
$pins = $VenvPins
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
# What the test build reads. Set for the player's account too: the app is started by its task, which knows no other.
$hooks = @{
    'KAFKA_APP_TEST_SKIP_GPU'     = '1'
    'KAFKA_APP_TEST_VOICE_WAIT'   = '120'
    'KAFKA_APP_TEST_GITHUB'       = "http://127.0.0.1:$GitHubPort"
    'KAFKA_APP_TEST_INSTALL_ARGS' = '--yes'
    'KAFKA_APP_TEST_SETUP_ELEVATED' = '1'   # the installer's window, although a runner's account is an administrator
    'KAFKA_APP_TEST_BROWSER_ARGS' = "--remote-debugging-port=$PagePort"
}
$mock = $null
$line = $null
# A voice of the player's own (-VoiceFolder): its folder, what is in it, and whether "Koaxia voices" is this run's
$voices = Join-Path $env:USERPROFILE 'Koaxia voices'
$ownVoice = ''; $ownVoiceFiles = ''; $ownVoiceId = ''; $madeVoices = $false

# ---- Helpers --------------------------------------------------------------------------------------------------------
. (Join-Path $PSScriptRoot 'kit_stand_in.ps1')
. (Join-Path $PSScriptRoot 'voice_worker.ps1')
. (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'app\shell\tests\windows.ps1')   # [KafkaWindows]
# Every process of the kit's: its exe in any mode, and whatever runs from the install folder or for the app's window
function Get-Ours {
    @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        $_.ProcessId -ne $PID -and (($AppImageNames -contains "$($_.Name)") -or "$($_.CommandLine)$($_.ExecutablePath)" -like "*$home1*" -or
            ("$($_.Name)" -eq 'msedgewebview2.exe' -and "$($_.CommandLine)" -match 'Koaxia|Kafka')) })
}
function Format-Processes($Processes) { return (@($Processes | ForEach-Object { "$($_.ProcessId) $($_.Name) [$($_.CommandLine)]" }) -join '; ') }
function Get-App { @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { ($AppImageNames -contains "$($_.Name)") -and "$($_.CommandLine)" -notmatch '--(server|voice-worker|backup-voice|speak|install|update|uninstall|setup)' }) }
function Get-Server { @(Get-Exe '--server( |$)') }
function Get-Health { try { return Invoke-RestMethod "http://127.0.0.1:$port/health" -TimeoutSec 3 } catch { return $null } }
function Test-Ready { $h = Get-Health; return ($h -and "$($h.state)" -eq 'ready') }
# The HTTP status of a request over TCP (0: nobody answered)
function Get-Status([string]$Method, [string]$Route) {
    $more = if ($Method -eq 'POST') { @{ Body = '{}'; ContentType = 'application/json' } } else { @{} }
    try { return [int](Invoke-WebRequest -Uri "http://127.0.0.1:$port$Route" -Method $Method -UseBasicParsing -TimeoutSec 5 @more).StatusCode }
    catch [Net.WebException] { if ($_.Exception.Response) { return [int]$_.Exception.Response.StatusCode }; return 0 }
}
# The TTS server's pipes there are: listed, not opened, which would connect to a server. Each account has its own (the app's
# launch::pipe_name); Alpha 0.13.4's had one name for everybody
$myPipe = "\\.\pipe\KafkaTTS-$([Security.Principal.WindowsIdentity]::GetCurrent().User.Value)"
function Get-Pipes { return @([IO.Directory]::GetFiles('\\.\pipe\', 'KafkaTTS*')) }
# A script of the install's in a Windows PowerShell of its own: its exit code and what it printed
function Invoke-Script([string]$Name, [string[]]$Arguments) {
    $said = Invoke-Native { & powershell.exe -NoProfile -ExecutionPolicy Bypass -File (Join-Path $home1 $Name) @Arguments }
    return @{ Code = $LASTEXITCODE; Said = ($said -join "`n") }
}
function Get-BridgeLog([long]$From = 0) {
    $file = Join-Path $logs 'bridge.log'
    if (-not (Test-Path -LiteralPath $file)) { return '' }
    $stream = [IO.File]::Open($file, 'Open', 'Read', 'ReadWrite, Delete')
    try { $text = (New-Object IO.StreamReader $stream).ReadToEnd() } finally { $stream.Dispose() }
    if ($From -gt $text.Length) { $From = 0 }   # the log was cut back meanwhile
    return $text.Substring([int]$From)
}
# A line from another program, as WoW is one, and what of it the server and the bridge saw
function Test-Line([string]$When) {
    $before = [int](Get-Health).lines_by_voice.qwen
    $from = (Get-BridgeLog).Length
    $r = Invoke-Script 'test-voice.ps1' @('-NoPlay', '-Text', "A line $($When -replace '[^A-Za-z0-9 ]', '').")
    $new = Get-BridgeLog $from
    Check "${When}: Test Kafka Voice hears Kafka" ($r.Code -eq 0 -and $r.Said -match 'RESULT: KAFKA spoke') "exit $($r.Code) $($r.Said)"
    Check "${When}: the line went over the pipe" ($new -match 'is open: runs go over it' -and $new -notmatch 'server unavailable') $new
    $after = [int](Get-Health).lines_by_voice.qwen
    Check "${When}: the server counted it" ($after -eq $before + 1) "$before, then $after"
}
# ONNX Runtime, DirectML and their licences lie beside the app, as the kit has them
function Test-Runtime([string]$When) {
    if (-not $Runtime) { return }
    $wrong = @(Get-ChildItem -LiteralPath $Runtime -File | Where-Object {
        $to = Join-Path $home1 $_.Name
        -not (Test-Path -LiteralPath $to) -or (Get-FileHash -LiteralPath $to).Hash -ne (Get-FileHash -LiteralPath $_.FullName).Hash } | ForEach-Object { $_.Name })
    Check "${When}: ONNX Runtime, DirectML and their licences are beside the app" ($wrong.Count -eq 0) ($wrong -join ', ')
}
# The player's own voice is theirs: no update and no uninstall changes a file of it
function Get-OwnVoiceFiles {
    return (@(Get-ChildItem -LiteralPath $ownVoice -Recurse -File -ErrorAction SilentlyContinue | Sort-Object FullName | ForEach-Object { "$($_.Name) $($_.Length) $($_.LastWriteTimeUtc.Ticks)" }) -join '; ')
}
function Test-OwnVoice([string]$When) {
    if (-not $ownVoice) { return }
    $now = Get-OwnVoiceFiles
    Check "${When}: the voice in `"Koaxia voices`" is as it was" ($ownVoiceFiles -and $now -eq $ownVoiceFiles) $now
}
# A runner has no graphics card, so nothing there loads DirectML.dll: of that file these checks show the content beside the
# app (Test-Runtime), not its use
function Write-DirectMLNote($Loaded) {
    if (-not @($Loaded | Where-Object { (Split-Path "$_" -Leaf) -ieq 'DirectML.dll' }).Count) { Write-Host '  (no graphics card here: nothing loaded DirectML.dll, so only its content beside the app is shown)' }
}
# Once it is picked ($ownVoiceId), the server speaks with it after every start: what speaks is the installed exe, with ONNX
# Runtime from beside it and no other
function Test-OwnVoiceSpeaks([string]$When) {
    if (-not $ownVoiceId) { return }
    $with = Wait-Until { $h = Get-Health; $h -and "$($h.state)" -eq 'ready' -and "$($h.model_id)" -eq $ownVoiceId -and "$($h.backend)" -match '^sovits-v2pro \((CPU|DirectML)\)$' } 300
    $h = Get-Health
    Check "${When}: the server is ready with the player's own voice" $with ($h | ConvertTo-Json -Compress -Depth 4)
    $speaks = if ($h -and $h.worker.pid) { Get-Process -Id ([int]$h.worker.pid) -ErrorAction SilentlyContinue }
    $its = @(if ($speaks) { $speaks.Modules | Where-Object { $_.ModuleName -match '^(onnxruntime|DirectML)' } | ForEach-Object { $_.FileName } })
    Check "${When}: what speaks is the installed exe, with ONNX Runtime from beside it" ($speaks -and "$($speaks.Path)" -ieq $appExe -and
        @($its | Where-Object { (Split-Path $_ -Leaf) -ieq 'onnxruntime.dll' }).Count -eq 1 -and @($its | Where-Object { (Split-Path $_) -ine $home1 }).Count -eq 0) "$($speaks.Path): $($its -join ', ')"
    if ($h) { Write-Host "  $($h.backend): $($h.worker.status)" }
    Write-DirectMLNote $its
}
# The app, its server and the pipe, all of them this install's, and none older than $Since
function Test-Running([string]$When, [datetime]$Since) {
    $up = Wait-Until { @(Get-App).Count -eq 1 -and @(Get-Server).Count -eq 1 -and (Test-Ready) } 120
    Check "${When}: the app runs, its server is the exe's own, and is ready" $up "$(Format-Processes (Get-Ours)); health $(Get-Health | ConvertTo-Json -Compress -Depth 4)"
    $old = @(@(Get-App) + @(Get-Server) | Where-Object { "$($_.ExecutablePath)" -ne $appExe -or $_.CreationDate -lt $Since })
    Check "${When}: both from the installed exe, started after it" ($old.Count -eq 0) (Format-Processes $old)
    Check "${When}: this user's pipe is served, and no other" ((@(Get-Pipes) -join '|') -eq $myPipe) (@(Get-Pipes) -join ', ')
    $got = @((Get-Status 'GET' '/health'), (Get-Status 'GET' '/models'), (Get-Status 'POST' '/speak'))
    Check "${When}: the port answers GET /health and nothing else" (($got -join ',') -eq '200,403,403') ($got -join ',')
}
# JavaScript in the app's page, or in the one named, through the port the test build opens for it; the value, or $null when the
# program ended first
function Invoke-Page([string]$Expression, [int]$DebugPort = $PagePort, [string[]]$Pages = @('', 'index.html')) {
    $page = $null
    $found = Wait-Until {
        # (Windows PowerShell gives a JSON list as one object)
        try { $list = Invoke-RestMethod "http://127.0.0.1:$DebugPort/json/list" -TimeoutSec 2; $script:page = @($list | ForEach-Object { $_ } | Where-Object { $_.type -eq 'page' -and ([Uri]$_.url).AbsolutePath.TrimStart('/') -in $Pages }) | Select-Object -First 1 } catch { $script:page = $null }
        [bool]$script:page
    } 60
    if (-not $found) { throw "the app's page did not open its port ($(Format-Processes (Get-App)))" }
    $none = [Threading.CancellationToken]::None
    $socket = New-Object Net.WebSockets.ClientWebSocket
    try {
        [void]$socket.ConnectAsync([Uri]$script:page.webSocketDebuggerUrl, $none).GetAwaiter().GetResult()
        $ask = @{ id = 1; method = 'Runtime.evaluate'; params = @{ expression = $Expression; awaitPromise = $true; returnByValue = $true } } | ConvertTo-Json -Compress -Depth 6
        $bytes = New-Object 'ArraySegment[byte]' (, [Text.Encoding]::UTF8.GetBytes($ask))
        [void]$socket.SendAsync($bytes, [Net.WebSockets.WebSocketMessageType]::Text, $true, $none).GetAwaiter().GetResult()
        $buffer = New-Object byte[] 1048576
        while ($true) {
            $text = ''
            do {
                $r = $socket.ReceiveAsync((New-Object 'ArraySegment[byte]' (, $buffer)), $none).GetAwaiter().GetResult()
                if ($r.MessageType -eq [Net.WebSockets.WebSocketMessageType]::Close) { return $null }
                $text += [Text.Encoding]::UTF8.GetString($buffer, 0, $r.Count)
            } while (-not $r.EndOfMessage)
            $reply = $text | ConvertFrom-Json
            if ("$($reply.id)" -eq '1') {
                if ($reply.result.exceptionDetails) { throw "page error: $($reply.result.exceptionDetails.exception.description)" }
                return $reply.result.result.value
            }
        }
    } catch [Net.WebSockets.WebSocketException] { return $null } finally { $socket.Dispose() }
}
# What the installer's window shows; $null when it has gone
function Get-SetupScreen {
    $told = Invoke-Page "JSON.stringify(!document.body || !document.body.classList.contains('is-ready') ? { screen: '' } : { screen: document.body.dataset.screen, title: document.getElementById('title').textContent, button: document.getElementById('install').textContent, folder: document.getElementById('folder-path').textContent, line: document.getElementById('line').textContent, more: document.getElementById('more').textContent, notes: document.getElementById('notes').textContent })" $WindowPort 'installer.html'
    if ($told) { return ($told | ConvertFrom-Json) }
}
# One of the app's own commands, as its page calls it: what it answered, or $null when the app ended first
function Invoke-App([string]$Command, [string]$Arguments = '{}') {
    return Invoke-Page @"
(async () => {
  for (let i = 0; i < 300 && !window.__TAURI__; i++) await new Promise((r) => setTimeout(r, 100));
  try { return JSON.stringify(await window.__TAURI__.core.invoke('$Command', $Arguments)); } catch (e) { return 'ERROR ' + String(e); }
})()
"@
}
# The app opened by the player (the Start menu's entry starts the exe): the one that runs shows its window
function Open-App { Start-Process -FilePath $appExe; [void](Wait-Until { @(Get-App).Count -eq 1 } 30) }
function Remove-Leftovers {
    foreach ($p in @(Get-Ours)) { try { Stop-Process -Id $p.ProcessId -Force -ErrorAction Stop } catch { } }
    foreach ($t in $TaskName, $TrayTaskName, 'KafkaTTS Voice Test') { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 500
    foreach ($d in $home1, $root, (Join-Path $data 'update')) { Remove-Folder $d }
    Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
}

$saved = @{}
foreach ($n in @($switches.Keys) + 'PlayerName') { $saved[$n] = Get-RegValue $hkcu $n }
Remove-Leftovers
New-Item -ItemType Directory -Force -Path $root, $releases | Out-Null
try {
    # ---- 1. The kit players have ------------------------------------------------------------------------------------
    Write-Host "==== 1. $Published, by its own installer"
    [void](Initialize-StandIn)
    $zip = Join-Path $root 'published.zip'
    [void](Invoke-Native { & (Join-Path $env:SystemRoot 'System32\curl.exe') -q -sSfL --retry 5 --retry-all-errors -o $zip "https://github.com/T-J-X/Koaxia-TTS/releases/download/$Published/KafkaTTS_update.zip" })
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $PublishedSha256) { throw "$Published did not come down whole" }
    $unpacked = Join-Path $root 'published'
    New-Item -ItemType Directory -Force -Path $unpacked | Out-Null
    [void](Invoke-Native { & (Join-Path $env:SystemRoot 'System32\tar.exe') -xf $zip -C $unpacked })
    $earlier = Join-Path $unpacked 'KafkaTTS_update'
    Set-StubModel (Join-Path $earlier 'server\kafka_server.py')
    # The full install before it left the Python environment, Piper and the voice model here (a fast update brings none)
    Copy-Python (Join-Path $home1 'python')
    $venvPython = Join-Path $home1 'venv\Scripts\python.exe'
    [void](Invoke-Native { & (Join-Path $home1 'python\python.exe') -m venv (Join-Path $home1 'venv') })
    $wheels = Join-Path $root 'wheels'
    foreach ($name in 'torch', 'torchaudio', 'faster-qwen3-tts', 'transformers') {
        $version = $publishedPins[$name]
        New-Wheel $wheels $name $version ($name -replace '-', '_') $(if ($name -eq 'torch') { $torch.Replace($pins['torch'], $version) } else { "v = '$version'" })
    }
    $pip = @('-m', 'pip', 'install', '--quiet', '--disable-pip-version-check')
    $said = Invoke-Native { & $venvPython @pip --no-deps (Get-ChildItem -LiteralPath $wheels -Filter '*.whl' | ForEach-Object { $_.FullName }) }
    $said += Invoke-Native { & $venvPython @pip numpy scipy psutil "piper-tts==$($publishedPins['piper-tts'])" 'pystray==0.19.5' }
    Check 'setup: a Python environment with the published kit pins' (@($publishedPins.Keys | Where-Object { (Get-Installed $home1 $_) -ne $publishedPins[$_] }).Count -eq 0) ($said -join '; ')
    Set-Content -LiteralPath (Join-Path $home1 'venv\.kafka-ok') -Value 'installed 2026-12-15T10:00:00, kit kit-v0.13.3 (abc1234)'
    New-Model $home1
    New-Item -ItemType Directory -Force -Path (Join-Path $home1 'piper'), (Join-Path $home1 'server') | Out-Null
    Copy-Item -Path (Join-Path $repo 'piper\en_US-kafka-medium.onnx*') (Join-Path $home1 'piper')
    Copy-Item -LiteralPath (Join-Path $earlier 'server\kafka_server.py') (Join-Path $home1 'server\kafka_server.py')
    Write-Stub (Join-Path $home1 'kit-version.txt') 'kit-v0.13.3 (abc1234)'
    Confirm-Key $SettingsKey
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $home1
    # The graphics card install.ps1 asks the driver for. Since 0.13.6 the installer takes Windows' folders from Windows and
    # not from variables, so the stand-in is where a driver has its own, for as long as that installer runs
    $nvidia = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'NVIDIA Corporation'
    $driver = Join-Path $nvidia 'NVSMI'
    if (Test-Path -LiteralPath (Join-Path $driver 'nvidia-smi.exe')) { throw "$driver has an nvidia-smi.exe: this test needs a PC without an NVIDIA driver" }
    $madeForIt = $nvidia, $driver | Where-Object { -not (Test-Path -LiteralPath $_) } | Select-Object -First 1
    New-Item -ItemType Directory -Force -Path $driver | Out-Null
    Add-Type -TypeDefinition 'public static class Smi { public static void Main() { System.Console.WriteLine("NVIDIA GeForce RTX 4070, 581.57, 12282"); } }' -OutputAssembly (Join-Path $driver 'nvidia-smi.exe') -OutputType ConsoleApplication
    try {
        $r = Invoke-Exe 'powershell.exe' @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', (Join-Path $earlier 'install\install.ps1'), '-Yes', '-SkipPython')
    } finally {
        Remove-Item -LiteralPath (Join-Path $driver 'nvidia-smi.exe') -Force -ErrorAction SilentlyContinue
        if ($madeForIt) { Remove-Folder $madeForIt }
    }
    Write-Host (($r.Said -split "`n" | ForEach-Object { "  | $_" }) -join "`n")
    Check "$Published installs" ($r.Code -eq 0 -and "$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt'))" -like "$Published*") "exit $($r.Code)"
    Check 'its app runs, and its server is ready' (Wait-Until { @(Get-App).Count -eq 1 -and (Test-Ready) } 120) (Format-Processes (Get-Ours))
    $r = Invoke-Script 'test-voice.ps1' @('-NoPlay', '-Text', 'Before the switches.')
    Check 'and Kafka speaks' ($r.Code -eq 0) "exit $($r.Code) $($r.Said)"

    # ---- 2. The switches, and the update ----------------------------------------------------------------------------
    Write-Host '==== 2. The three switches on, and the update to this kit'
    Confirm-Key $hkcu
    foreach ($n in $switches.Keys) { Set-ItemProperty -LiteralPath $hkcu -Name $n -Value $switches[$n] }
    foreach ($n in $hooks.Keys) { Set-Item "Env:$n" $hooks[$n]; [Environment]::SetEnvironmentVariable($n, $hooks[$n], 'User') }
    if ($ByWindow) {
        Check "$Published runs on meanwhile: its app, and its server in Python" (@(Get-App).Count -eq 1 -and @(Get-Server).Count -eq 0 -and (Test-Ready) -and
            @(Get-Ours | Where-Object { "$($_.CommandLine)" -match 'kafka_server\.py' }).Count -ge 1 -and @(Get-Pipes).Count -eq 0) (Format-Processes (Get-Ours))
    } else {
        [void](Stop-VoiceStudio)
        Stop-KafkaServer
        Start-ScheduledTask -TaskName $TrayTaskName
        Check "$Published opened again runs the server in its exe, with the pipe" (Wait-Until { @(Get-App).Count -eq 1 -and @(Get-Server).Count -eq 1 -and (Test-Ready) -and @(Get-Pipes).Count -eq 1 } 120) (Format-Processes (Get-Ours))
    }
    # The historical kit above is deliberately unmodified. Simulate the secure full-kit runtime migration before testing
    # a later small archive; the end-to-end full replacement and rollback are covered by update_checks.ps1 case 9.
    $publisheds = @(Get-Ours | ForEach-Object { [int]$_.ProcessId })
    $migrationWheels = Join-Path $root 'migration-wheels'
    $changed = @($pins.Keys | Where-Object { (Get-Installed $home1 $_) -ne $pins[$_] })
    foreach ($name in $changed) {
        $version = $pins[$name]
        New-Wheel $migrationWheels $name $version ($name -replace '-', '_') $(if ($name -eq 'torch') { $torch.Replace($pins['torch'], $version) } else { "v = '$version'" })
    }
    [void](Invoke-Native { & $venvPython -m pip uninstall -y @VenvRetired })
    if ($changed.Count) {
        [void](Invoke-Native { & $venvPython @pip --no-index --no-deps (Get-ChildItem -LiteralPath $migrationWheels -Filter '*.whl' | ForEach-Object { $_.FullName }) })
    }
    $secure = @($pins.Keys | Where-Object { (Get-Installed $home1 $_) -ne $pins[$_] }).Count -eq 0 -and
        @($VenvRetired | Where-Object { Get-Installed $home1 $_ }).Count -eq 0
    Check 'the secure simulated runtime has every current pin and no retired packages' $secure
    if (-not $secure) { throw 'the secure stand-in runtime migration failed' }
    if ($VoiceFolder) {
        # A voice of the player's own, where the starter pack leaves one: there before the update, as on their PC
        $madeVoices = -not (Test-Path -LiteralPath $voices)
        $ownVoice = Join-Path $voices 'A voice of the runner'
        if (Test-Path -LiteralPath $ownVoice) { $ownVoice = ''; throw "$voices has 'A voice of the runner' already" }
        New-Item -ItemType Directory -Force -Path $voices | Out-Null
        Copy-Item -LiteralPath $VoiceFolder -Destination $ownVoice -Recurse
        $ownVoiceFiles = Get-OwnVoiceFiles
        Check 'setup: a voice folder in "Koaxia voices"' (Test-Path -LiteralPath (Join-Path $ownVoice 'voice.json')) $ownVoiceFiles
    }
    # The next kit as a release has it: the small update with its checksum, and the whole kit in parts with kit.json (this
    # PC needs none of that, so here it is next to nothing)
    $lineReleases = Join-Path $root 'line'
    $out = Join-Path $lineReleases 'kit-v0.99.0'
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $whole = Join-Path $root 'whole\KafkaTTS_v0.99.0'
    Write-Stub (Join-Path $whole 'kit-version.txt') "kit-v0.99.0 (update test)`n"
    Compress-Kit $whole "$whole.zip"
    [void](Invoke-Native { & $Python (Join-Path $repo 'tools\kit.py') split "$whole.zip" --out $out --part-bytes 12000000 --version 'v0.99.0' })
    if ($LASTEXITCODE -ne 0) { throw 'kit.py split failed' }
    New-FastArchive 'v0.99.0' (Join-Path $root 'next') $out -RealServer
    $kit = Join-Path $root 'next\KafkaTTS_update'
    # (what a kit brings is told by content: these are its clips and, installed already, its voice model)
    $hooks['KAFKA_APP_TEST_KIT_CONTENT'] = "$(Get-KitContent $kit);$(Get-KitContent $home1)"
    $env:KAFKA_APP_TEST_KIT_CONTENT = $hooks['KAFKA_APP_TEST_KIT_CONTENT']
    [Environment]::SetEnvironmentVariable('KAFKA_APP_TEST_KIT_CONTENT', $env:KAFKA_APP_TEST_KIT_CONTENT, 'User')
    # The line players paste, as main will have it with this kit: it finds that release on a stand-in for GitHub, takes the
    # small update and, as InstallerEngine says in HKCU, has the kit's own exe install it. Nothing here names the installer.
    $asked = Join-Path $root 'line-requests.log'
    $line = Start-Process -FilePath $Python -ArgumentList "`"$(Join-Path $repo 'tools\tests\mock_release.py')`"", "`"$lineReleases`"", "$LinePort", "`"$asked`"" -PassThru -WindowStyle Hidden
    $api = "http://127.0.0.1:$LinePort"
    if (-not (Wait-Until { try { [void](Invoke-RestMethod "$api/repos/T-J-X/Koaxia-TTS/releases" -TimeoutSec 2); $true } catch { $false } } 30)) { throw 'the stand-in for GitHub did not start' }
    $kitRoot = Join-Path $root 'kit of the line'   # (a space, as a user's folder may have one)
    $lineEnv = @{ 'KAFKA_KIT_TEST' = '1'; 'KAFKA_KIT_API' = $api; 'KAFKA_KIT_DIR' = $kitRoot }
    if ($ByWindow) {
        # Its page gets a port of its own: the app's opens behind it. And the installer gets what a player's gets, no more
        $lineEnv['KAFKA_APP_TEST_BROWSER_ARGS'] = "--remote-debugging-port=$WindowPort"
        $lineEnv['KAFKA_APP_TEST_INSTALL_ARGS'] = ''
    } else { $lineEnv['KAFKA_KIT_NONINTERACTIVE'] = '1' }
    $getKafka = Join-Path $repo 'get-kafka.ps1'
    $lineOut = Join-Path $root 'line.out'
    $installers = New-Object Collections.Generic.List[string]
    $since = Get-Date
    $ended = $false
    foreach ($n in $lineEnv.Keys) { Set-Item "Env:$n" $lineEnv[$n] }
    try {
        $run = Start-Process -FilePath 'powershell.exe' -PassThru -NoNewWindow -RedirectStandardOutput $lineOut -RedirectStandardError "$lineOut.err" `
            -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$getKafka`""
        $null = $run.Handle
        $note = { foreach ($i in @(Get-Exe '--(install|setup) --kit')) { if (-not $installers.Contains("$($i.CommandLine)")) { $installers.Add("$($i.CommandLine)") } } }
        if ($ByWindow) {
            [void](Wait-Until { . $note; $run.HasExited -or @(Get-Exe '--setup --kit').Count } 300)
            $screen = $null
            $opened = -not $run.HasExited -and (Wait-Until { $script:screen = Get-SetupScreen; $screen -and $screen.screen -eq 'setup' } 60)
            Check 'the installer opens its window, and offers the update of the folder that is there' ($opened -and $screen.title -match 'Update' -and $screen.button -match 'Update' -and $screen.folder -ieq $home1) ($screen | ConvertTo-Json -Compress)
            if (-not $opened) { throw "no window ($(Format-Processes (Get-Ours)))" }
            # The line pasted again while that window is open
            $its = @(Get-ChildItem -LiteralPath (Join-Path $kitRoot 'kit') -Recurse -File | ForEach-Object { $_.FullName })
            $env:KAFKA_KIT_NONINTERACTIVE = '1'
            $again = Invoke-Exe 'powershell.exe' @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', $getKafka) 120
            Remove-Item Env:\KAFKA_KIT_NONINTERACTIVE
            Check 'the line pasted again meanwhile names the window to close, and takes nothing from its kit' ($again.Code -eq 1 -and $again.Said -match '"Koaxia TTS Setup"' -and
                $its.Count -gt 20 -and @($its | Where-Object { -not (Test-Path -LiteralPath $_) }).Count -eq 0) "exit $($again.Code), $($its.Count) files: $($again.Said)"
            [void](Invoke-Page "document.getElementById('install').click()" $WindowPort 'installer.html')
            [void](Wait-Until { . $note; $script:screen = Get-SetupScreen; -not $screen -or $screen.screen -in 'done', 'stopped', 'declined', 'cancelled' } 600)
            Check 'it installs, and says so' ($screen -and $screen.screen -eq 'done') ($screen | ConvertTo-Json -Compress)
            Write-Host "      $($screen | ConvertTo-Json -Compress)"
            [void](Invoke-Page "document.getElementById('finish').click()" $WindowPort 'installer.html')
        }
        $ended = Wait-Until { . $note; $run.HasExited } $(if ($ByWindow) { 60 } else { 900 })
        if (-not $ended) { Stop-Process -Id $run.Id -Force -ErrorAction SilentlyContinue }
    } finally {
        Get-Exe '--setup --kit' | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        foreach ($n in $lineEnv.Keys) { if ($hooks.ContainsKey($n)) { Set-Item "Env:$n" $hooks[$n] } else { Remove-Item "Env:$n" -ErrorAction SilentlyContinue } }
        try { Stop-Process -Id $line.Id -Force -ErrorAction Stop } catch { }
    }
    $said = (@(Get-Content -LiteralPath $lineOut, "$lineOut.err" -ErrorAction SilentlyContinue) -join "`n") -replace "$([char]27)\[[0-9;]*m", ''
    Write-Host (($said -split "`n" | ForEach-Object { "  | $_" }) -join "`n")
    Show-Log
    Check 'the update by the line ends well' ($ended -and $run.ExitCode -eq 0 -and "$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt'))" -like 'kit-v0.99.0*') "ended: $ended, exit $($run.ExitCode)"
    $got = @(Get-Content -LiteralPath $asked -ErrorAction SilentlyContinue)
    Check 'the line took the small update, and no part of the whole kit' (@($got | Where-Object { $_ -match '/KafkaTTS_update\.zip ' }).Count -ge 1 -and @($got | Where-Object { $_ -match '\.zip\.\d{3} ' }).Count -eq 0) ($got -join '; ')
    $its = [regex]::Escape((Join-Path $kitRoot 'kit\KafkaTTS_update'))
    $byExe = if ($ByWindow) { "--install --kit `"$its`" --no-questions --window [0-9a-f]{16} --fast-update " } else { "--install --kit `"?$its`"? --fast-update --yes" }
    Check 'and had the kit''s own exe install it, as InstallerEngine says' (@($installers | Where-Object { $_ -match $byExe }).Count -ge 1) ($installers -join '; ')
    Check 'what ran before it was ended' (@(Get-Ours | Where-Object { $publisheds -contains [int]$_.ProcessId }).Count -eq 0) "$($publisheds -join ', '): $(Format-Processes (Get-Ours))"
    Test-Running 'after the update' $since
    Test-Runtime 'after the update'
    Test-OwnVoice 'after the update'
    if ($VoiceFolder) {
        $r = Invoke-VoiceWorker $appExe $VoiceFolder (Join-Path $root 'worker')
        Check 'the voice worker of the updated install is ready' ($r.State -eq 'ready') "$($r.State): $($r.Said)"
        $ours = @($r.Loaded | Where-Object { (Split-Path $_ -Leaf) -match '^(onnxruntime|DirectML)' })
        Check 'with ONNX Runtime from beside it' (@($ours | Where-Object { (Split-Path $_ -Leaf) -eq 'onnxruntime.dll' }).Count -eq 1 -and @($ours | Where-Object { (Split-Path $_) -ine $home1 }).Count -eq 0) ($ours -join ', ')
        Write-Host "  $($r.Backend): $(@($r.Loaded | Where-Object { $_ -match 'onnxruntime|DirectML|msvcp140|vcruntime140' }) -join ', ')"
        Write-DirectMLNote $r.Loaded
    }
    # Signing adds to the end of a file and changes only its header
    $bytes = [IO.File]::ReadAllBytes($BridgeDll); $now = [IO.File]::ReadAllBytes((Join-Path $home1 'kafka_sapi.dll'))
    $sha = New-Object Security.Cryptography.SHA256Managed
    Check 'the voice engine is the DLL the kit ships' ($now.Length -gt $bytes.Length -and
        [BitConverter]::ToString($sha.ComputeHash($bytes, 1024, $bytes.Length - 1024)) -eq [BitConverter]::ToString($sha.ComputeHash($now, 1024, $bytes.Length - 1024)))
    Check 'and WoW may load it' ((Get-AuthenticodeSignature -LiteralPath (Join-Path $home1 'kafka_sapi.dll')).Status -eq 'Valid' -and
        (Get-RegValue "HKLM:\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32" '') -ieq (Join-Path $home1 'kafka_sapi.dll'))
    Test-Line 'after the update'
    $r = Invoke-Script 'simulate-wow.ps1' @('-NoPlay', '-Quick')
    Check 'everything WoW and the addon do with the voice works over the pipe' ($r.Code -eq 0) "exit $($r.Code) $($r.Said)"
    if ($ownVoice) {
        # The player's own voice: picked on the Models tab as they pick it, and from then on the server speaks with it
        Write-Host '==== A voice of the player''s own, after that update'
        Open-App
        $panel = Invoke-App 'models_panel'
        $card = if ("$panel" -like '{*') { @(($panel | ConvertFrom-Json).cards | Where-Object { "$($_.name)" -eq (Split-Path $ownVoice -Leaf) })[0] }
        Check 'the Models tab has a card for the voice in "Koaxia voices", to press' ($card -and $card.enabled -and -not $card.locked) "$panel"
        if (-not $card) { throw 'no card for the voice: nothing to go on with' }
        $said = Invoke-App 'model_use' "{ id: '$($card.id)' }"
        Check 'and pressing it picks the voice' ("$said" -match '"ok":true') "$said"
        $ownVoiceId = "$($card.id)"
        Test-OwnVoiceSpeaks 'after the update'
        Test-Line 'with a voice of the player''s own'
        $ownVoiceFiles = Get-OwnVoiceFiles   # (as it is once it has spoken)
    }

    # ---- 3. The next update, from the app's own button --------------------------------------------------------------
    Write-Host '==== 3. Download update in the app'
    $mock = Start-Process -FilePath $Python -ArgumentList "`"$(Join-Path $repo 'tools\tests\mock_release.py')`"", "`"$releases`"", "$GitHubPort", "`"$requests`"" -PassThru -WindowStyle Hidden
    $out = Join-Path $releases 'kit-v0.99.1'
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    New-FastArchive 'v0.99.1' (Join-Path $root 'src') $out -RealServer
    Write-Stub (Join-Path $out 'kit.json') '{}'   # the last file a release gets: it is ready
    $first = @(Get-App)[0].ProcessId
    Open-App
    if ($Runtime -and -not $ownVoiceId) {   # this update brings them again
        foreach ($f in Get-ChildItem -LiteralPath $Runtime -File) { Remove-Item -LiteralPath (Join-Path $home1 $f.Name) -Force -ErrorAction SilentlyContinue }
        Check 'setup: ONNX Runtime, DirectML and their licences are taken out of the install' (@(Get-ChildItem -LiteralPath $Runtime -File | Where-Object { Test-Path -LiteralPath (Join-Path $home1 $_.Name) }).Count -eq 0)
    }
    # (with a voice of the player's own they stay: that voice speaks, and holds them open while this update runs)
    $spoke = if ($ownVoiceId) { [int](Get-Health).worker.pid } else { 0 }
    $since = Get-Date
    $said = Invoke-App 'download_update'
    Check 'the button starts the exe''s own update, with no window of its own' ("$said" -match '"window":false') "$said"
    $seen = @{ Window = ''; Installer = '' }
    $done = Wait-Until { $w = @(Get-Exe '--setup --kit')[0]; if ($w) { $seen.Window = "$($w.CommandLine)" }
                         $i = @(Get-Exe '--install --kit' | Where-Object { "$($_.CommandLine)" -notmatch '--check' })[0]; if ($i) { $seen.Installer = "$($i.CommandLine)" }
                         "$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt') -ErrorAction SilentlyContinue)" -like 'kit-v0.99.1*' -and @(Get-Exe '--(install|update)').Count -eq 0 } 600
    Show-Log (Join-Path $data 'update\update.log'); Show-Log
    Check 'the later kit is installed' $done "$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt') -ErrorAction SilentlyContinue); $(Format-Processes (Get-Ours))"
    Check 'the kit''s own window showed it, opened by the app, and no console' ($seen.Window -match '--watch (\w{16})' -and $seen.Installer -match "--window $($Matches[1])( |$)") "[$($seen.Window)] [$($seen.Installer)]"
    $where = Get-Content -LiteralPath (Join-Path $data 'install-progress.json') -Raw | ConvertFrom-Json
    Check 'the window was told how it ended' ($where.state -eq 'done' -and $where.step -eq 7 -and $where.fast) ($where | ConvertTo-Json -Compress)
    # (a runner has no graphics card, so the voice test leaves a note: the window stays for the player to read it)
    $watching = @(Get-Exe '--setup --kit')[0]
    if (@($where.notes).Count) {
        Start-Sleep -Seconds 8   # (one with nothing to read is gone after 4)
        Check 'with something to read the window stays' ($watching -and [KafkaWindows]::Shown([uint32]$watching.ProcessId, 'Koaxia TTS Setup')) "$($where.notes)"
        if ($watching) { [void][KafkaWindows]::Close([uint32]$watching.ProcessId, 'Koaxia TTS Setup') }
    }
    Check 'the window is gone: closed, or by itself with nothing to read' (Wait-Until { @(Get-Exe '--setup --kit').Count -eq 0 } 60) (Format-Processes (Get-Exe '--setup --kit'))
    Check 'and it had seen the end' ("$(Get-Content -LiteralPath $appLog -Tail 40 -ErrorAction SilentlyContinue)" -match 'the install is over: Done \(0\)') "$(Get-Content -LiteralPath $appLog -Tail 5 -ErrorAction SilentlyContinue)"
    Check 'the app that asked was closed, and one runs again' (Wait-Until { @(Get-App).Count -eq 1 -and @(Get-App)[0].ProcessId -ne $first } 60) (Format-Processes (Get-App))
    Test-Running 'after the app''s update' $since
    Test-Runtime 'after the app''s update'
    Test-OwnVoice 'after the app''s update'
    Test-OwnVoiceSpeaks 'after the app''s update'
    if ($ownVoiceId) { Check 'after the app''s update: what spoke before it was ended, and another speaks' ($spoke -and [int](Get-Health).worker.pid -ne $spoke -and @(Get-Exe '--voice-worker' | Where-Object { $_.ProcessId -eq $spoke }).Count -eq 0) "$spoke, now $((Get-Health).worker.pid)" }
    Test-Line 'after the app''s update'

    # ---- 4. Quit ----------------------------------------------------------------------------------------------------
    Write-Host '==== 4. Quit'
    Open-App
    [void](Invoke-App 'quit_app' '{ confirmed: true }')
    Check 'Quit leaves nothing running' (Wait-Until { @(Get-Ours).Count -eq 0 } 30) (Format-Processes (Get-Ours))
    Check 'the pipe and the port are gone' (@(Get-Pipes).Count -eq 0 -and (Get-Status 'GET' '/health') -eq 0)
    $r = Invoke-Script 'test-voice.ps1' @('-NoPlay', '-Text', 'After Quit.')
    Start-Sleep -Seconds 10   # (what a line starts is up by then)
    Check 'a line after it starts nothing' ($r.Code -ne 0 -and @(Get-Ours).Count -eq 0) "exit $($r.Code); $(Format-Processes (Get-Ours))"
    $since = Get-Date
    Start-Process -FilePath $appExe
    Test-Running 'opened again after Quit' $since
    Test-OwnVoiceSpeaks 'opened again after Quit'
    Test-Line 'opened again after Quit'

    # ---- 5. The uninstall, with everything running --------------------------------------------------------------------
    Write-Host '==== 5. The uninstall'
    $r = Invoke-Exe $appExe @('--uninstall', '--yes')
    Write-Host $r.Said
    Check 'it ends well' ($r.Code -eq 0) "exit $($r.Code)"
    Check 'nothing runs' (Wait-Until { @(Get-Ours).Count -eq 0 } 20) (Format-Processes (Get-Ours))
    $left = @()
    foreach ($path in $home1, (Join-Path $data 'update'), (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName),
             (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'Test Kafka Voice.lnk'), (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'Kafka Doctor.lnk'),
             $SettingsKey, "HKLM:\SOFTWARE\Classes\CLSID\$Clsid", "$VoicesTokens\$(Get-TokenKeyName -VoiceName $voice)") { if (Test-Path -LiteralPath $path) { $left += $path } }
    $left += @(Get-ScheduledTask -TaskName 'KafkaTTS*' -ErrorAction SilentlyContinue | ForEach-Object { "task $($_.TaskName)" })
    $left += @(Get-ChildItem Cert:\LocalMachine\Root, Cert:\LocalMachine\TrustedPublisher | Where-Object { $_.Subject -eq $CertSubject } | ForEach-Object { "certificate $($_.Thumbprint)" })
    if (@(Get-Pipes).Count) { $left += 'the pipe' }
    Check 'nothing is left: files, shortcuts, tasks, registry, voice, certificate, pipe' ($left.Count -eq 0) ($left -join ', ')
    Test-OwnVoice 'after the uninstall'
} catch {
    Write-Host "FAIL  stopped: $_" -ForegroundColor Red
    Write-Host $_.ScriptStackTrace
    $failed++
} finally {
    Remove-WindowProbe
    if ($failed) { foreach ($f in 'app.log', 'server.log', 'bridge.log') { Show-Log (Join-Path $logs $f) } }
    foreach ($p in $mock, $line) { if ($p) { try { Stop-Process -Id $p.Id -Force -ErrorAction Stop } catch { } } }
    foreach ($n in 'KAFKA_KIT_TEST', 'KAFKA_KIT_API', 'KAFKA_KIT_DIR', 'KAFKA_KIT_NONINTERACTIVE') { Remove-Item "Env:$n" -ErrorAction SilentlyContinue }
    foreach ($n in $hooks.Keys) { Remove-Item "Env:$n" -ErrorAction SilentlyContinue; [Environment]::SetEnvironmentVariable($n, $null, 'User') }
    foreach ($n in $saved.Keys) {
        if ($null -ne $saved[$n]) { Set-ItemProperty -LiteralPath $hkcu -Name $n -Value $saved[$n] } else { Remove-ItemProperty -LiteralPath $hkcu -Name $n -ErrorAction SilentlyContinue }
    }
    Remove-Leftovers
    if ($ownVoice) {   # (the test's own: nothing of the kit runs any more that could hold it)
        Remove-Folder $ownVoice
        if ($madeVoices -and -not @(Get-ChildItem -LiteralPath $voices -Force -ErrorAction SilentlyContinue).Count) { Remove-Folder $voices }
    }
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all checks passed with the three switches on'
exit 0
