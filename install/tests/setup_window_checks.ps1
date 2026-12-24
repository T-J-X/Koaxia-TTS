<#
.SYNOPSIS
  The installer's window (the exe's --setup) in the real WebView2, driven by its own buttons: the Setup screen says what
  this PC has, a declined permission changes nothing and offers Try again, closing it before anything began ends with 3,
  and as an administrator there is no window at all. Then a real install through it: cancelled while the game runs,
  stopped half way, and carried on with the window closed. Windows PowerShell 5.1, a CI runner only.

.DESCRIPTION
  -StepExe is the test build. CI's runner is an administrator with nobody to ask, so it is told with
  KAFKA_APP_TEST_SETUP_ELEVATED to open the window all the same, and with KAFKA_APP_TEST_SETUP_SAYS_NO that the answer to
  Windows' question is No. The kit is a small stand-in (kit_stand_in.ps1), installed into the real Program Files and
  taken off again. Exits 1 on any failure.
#>
param(
    [Parameter(Mandatory = $true)][string]$StepExe,
    [Parameter(Mandatory = $true)][string]$BridgeDll,
    [string]$Python = 'python',
    [int]$PagePort = 41917,
    [int]$ServerPort = 41768
)
$ErrorActionPreference = 'Stop'
if ($env:CI -ne 'true') { throw 'this test starts the installer: run it on a CI runner' }
$install = Split-Path $PSScriptRoot -Parent
$repo = Split-Path $install -Parent
$StepExe = (Resolve-Path -LiteralPath $StepExe).Path
$BridgeDll = (Resolve-Path -LiteralPath $BridgeDll).Path
$failed = 0
function Check([string]$Name, $Ok, [string]$Detail = '') {
    if ([bool]$Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')
$home1 = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS'
if (Test-Path -LiteralPath $home1) { throw "$home1 exists: this test needs a PC without the kit" }
$root = Join-Path $env:RUNNER_TEMP 'kafka setup & co'
$exeName = 'Koaxia TTS.exe'
$log = Join-Path $env:ProgramData 'KafkaTTS\install-live.log'
$progress = Join-Path $env:ProgramData 'KafkaTTS\install-progress.json'
$pins = [ordered]@{ 'torch' = '2.9.1+cu128'; 'torchaudio' = '2.9.1+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1'; 'piper-tts' = '1.9.0' }
$model = 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base'
$hkcu = 'HKCU:\SOFTWARE\KafkaTTS'
$savedName = Get-RegValue $hkcu 'PlayerName'
. (Join-Path $PSScriptRoot 'kit_stand_in.ps1')
$kit = Join-Path $root 'kit [1]'
$exe = Join-Path $kit 'app\Koaxia TTS.exe'
$no = Join-Path $root 'says-no'
$appLog = Join-Path $env:LOCALAPPDATA 'KafkaTTS\app.log'
New-Item -ItemType Directory -Force -Path (Split-Path $exe) | Out-Null
Copy-Item -LiteralPath $StepExe $exe
[IO.File]::WriteAllText((Join-Path $kit 'kit-version.txt'), "kit-v0.14.0 (window test)`n")
[IO.File]::WriteAllText($no, '')

. (Join-Path (Split-Path (Split-Path $PSScriptRoot)) 'app\shell\tests\windows.ps1')
$title = 'Koaxia TTS Setup'   # (setup.rs)
function Test-Shown($Process) { return [KafkaWindows]::Shown([uint32]$Process.Id, $title) }
function Get-Ours { return @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { "$($_.ExecutablePath)" -eq $exe }) }
function Start-Setup([string[]]$More = @()) {
    $p = Start-Process -FilePath $exe -ArgumentList (@('--setup', '--kit', "`"$kit`"") + $More) -PassThru
    $null = $p.Handle
    return $p
}
# JavaScript in the window's page, through the port the test build opens for it
function Invoke-Page([string]$Expression) {
    $found = Wait-Until {
        # (Windows PowerShell gives a JSON list as one object)
        try { $list = Invoke-RestMethod "http://127.0.0.1:$PagePort/json/list" -TimeoutSec 2; $script:page = @($list | ForEach-Object { $_ } | Where-Object { $_.type -eq 'page' -and "$($_.url)" -match 'installer\.html' }) | Select-Object -First 1 } catch { $script:page = $null }
        [bool]$script:page
    } 60
    if (-not $found) { throw "the window's page did not open its port ($(@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; '))" }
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
function Get-Screen {
    # (asked while the page still loads, it has only a part of its elements: not ready)
    return (Invoke-Page "JSON.stringify(!document.body || !document.body.classList.contains('is-ready') ? { ready: false } : { ready: true, screen: document.body.dataset.screen, title: document.getElementById('title').textContent, step: ['run-step', 'bar-word'].map((id) => document.getElementById(id).textContent).join(': '), notes: document.getElementById('notes').textContent, retry: !document.getElementById('retry').hidden, cancel: !document.getElementById('cancel').hidden, line: document.getElementById('line').textContent, version: document.getElementById('version').textContent, probes: [...document.querySelectorAll('.probe')].map((p) => p.textContent), folder: document.getElementById('folder-path').textContent, why: document.getElementById('folder-why').textContent, drawn: document.getElementById('stage').dataset.drawn })") | ConvertFrom-Json
}
function Wait-Screen([string]$Name, [int]$Seconds = 30) { return Wait-Until { $script:now = Get-Screen; $script:now.ready -and $script:now.screen -eq $Name } $Seconds }

$env:KAFKA_APP_TEST_BROWSER_ARGS = "--remote-debugging-port=$PagePort"
$env:KAFKA_APP_TEST_SETUP_SAYS_NO = $no
try {
    # ---- As an administrator there is no window: the console installer runs ------------------------------------------
    $p = Start-Setup
    Check 'as an administrator no window opens, and the permission is asked for the console installer' ($p.WaitForExit(30000)) 'it did not end'
    Check 'a declined permission ends with 3' ($p.ExitCode -eq 3) "it ended with $($p.ExitCode)"

    # ---- The window cannot be made: the console installer runs, at once ---------------------------------------------
    $env:KAFKA_APP_TEST_SETUP_ELEVATED = '1'
    $env:KAFKA_APP_TEST_SETUP_NO_WINDOW = '1'
    $p = Start-Setup
    Check 'without a window the permission is asked for the console installer, and it ends with its code' ($p.WaitForExit(30000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"
    Check 'the app''s log says why' ("$(Get-Content -LiteralPath $appLog -Tail 5 -ErrorAction SilentlyContinue)" -match 'the console installer runs')
    Remove-Item Env:\KAFKA_APP_TEST_SETUP_NO_WINDOW

    # ---- The Setup screen --------------------------------------------------------------------------------------------
    $p = Start-Setup
    Check 'the window opens on the Setup screen' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    Write-Host "      $($now | ConvertTo-Json -Compress)"
    Check 'it shows the kit''s version' ($now.version -eq '0.14.0') $now.version
    Check 'it says what this PC has: the card, the free space, the game' (@($now.probes).Count -eq 3) ($now.probes -join '; ')
    Check 'it offers the usual folder' ($now.folder -eq (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS')) $now.folder
    Check 'the window is on the screen' (Wait-Until { Test-Shown $p } 10)
    $offer = Invoke-Page "window.__TAURI__.core.invoke('setup_use_folder', { path: 'Q:\\nowhere\\Koaxia TTS' }).then((c) => JSON.stringify(c.folder))" | ConvertFrom-Json
    Check 'a drive that is not there is refused in words' (-not $offer.ok -and $offer.why) ($offer | ConvertTo-Json -Compress)

    # ---- A declined permission ---------------------------------------------------------------------------------------
    [void](Invoke-Page "document.getElementById('install').click()")
    Check 'a declined permission stays on the screen' (Wait-Screen 'declined') ($now | ConvertTo-Json -Compress)
    Check 'and says that nothing was changed' ($now.line -match 'nothing was changed') $now.line
    [void](Invoke-Page "document.getElementById('retry').click()")
    Start-Sleep -Seconds 2
    Check 'Try again asks again' (Wait-Screen 'declined') ($now | ConvertTo-Json -Compress)
    $only = Invoke-Page "Promise.all(['app_info', 'server_call', 'quit_app'].map((c) => window.__TAURI__.core.invoke(c, {}).then(() => c + ' answers', () => ''))).then((a) => a.join(''))"
    Check 'the app''s own commands are not in this window' (-not $only) $only
    [void](Invoke-Page "document.getElementById('finish').click()")
    Check 'Close ends it with 3' ($p.WaitForExit(20000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"

    # ---- Closed on the Setup screen ----------------------------------------------------------------------------------
    $p = Start-Setup
    Check 'it opens again' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    [void][KafkaWindows]::Close([uint32]$p.Id, $title)
    Check 'closed as with Alt+F4 on the Setup screen it ends with 3' ($p.WaitForExit(20000) -and $p.ExitCode -eq 3) "ended $($p.HasExited), code $($p.ExitCode)"
    Check 'nothing of it runs on' (Wait-Until { -not (Get-Ours) } 15) (@(Get-Ours | ForEach-Object { $_.CommandLine }) -join '; ')
    Check 'nothing was installed' (-not (Test-Path (Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'Koaxia TTS')))

    # ---- A real install: the game runs, and it is cancelled ------------------------------------------------------------
    Write-Host '==== A real install through the window'
    Remove-Item -LiteralPath $no -Force
    [void](Initialize-StandIn)
    $script:kit = Join-Path $root 'full\KafkaTTS_v0.99.0'
    $script:exe = Join-Path $kit "app\$exeName"
    $wheel = 'transformers-5.15.1-py3-none-any.whl'
    New-FullKit $kit 'v0.99.0' @{} $wheel   # (this one is not among its wheels yet)
    $env:KAFKA_APP_TEST_SKIP_GPU = '1'
    $env:KAFKA_APP_TEST_KIT_CONTENT = Get-KitContent $kit
    $env:KAFKA_APP_TEST_INSTALL_ARGS = "--no-launch --no-voice-test --port $ServerPort --voice-name SetupTestVoice"
    $wow = Join-Path $root 'game\Wow.exe'
    New-Item -ItemType Directory -Force -Path (Split-Path $wow) | Out-Null
    Copy-Item -LiteralPath (Join-Path $env:SystemRoot 'System32\PING.EXE') $wow
    $game = Start-Process -FilePath $wow -ArgumentList '-n', '900', '127.0.0.1' -PassThru -WindowStyle Hidden
    $p = Start-Setup
    Check 'the window of a whole kit opens' (Wait-Screen 'setup' 60) ($now | ConvertTo-Json -Compress)
    [void](Invoke-Page "(() => { const n = document.getElementById('name'); n.value = 'Thrall'; n.dispatchEvent(new Event('input', { bubbles: true })); if (document.getElementById('start').getAttribute('aria-checked') === 'true' || document.getElementById('start').checked) document.getElementById('start').click(); document.getElementById('install').click(); })()")
    Check 'while the game runs it asks to close it' (Wait-Screen 'game' 90) ($now | ConvertTo-Json -Compress)
    Check 'Cancel is offered there' $now.cancel
    Check 'the installer it started has no window of its own' (@(Get-Ours | Where-Object { "$($_.CommandLine)" -match '--install ' } | Where-Object { (Get-Process -Id $_.ProcessId).MainWindowHandle -ne 0 }).Count -eq 0)
    # The player's account may read where it is, and change nothing of it (an administrator's runs this: the list says it)
    $rules = @((Get-Acl -LiteralPath $progress).Access | Where-Object { "$($_.IdentityReference)" -notmatch 'SYSTEM$|Administrators$' -and "$($_.FileSystemRights)" -match 'Write|Modify|FullControl|Delete|Create' })
    Check 'only administrators can write the file it reads' ($rules.Count -eq 0) (Get-Acl -LiteralPath $progress).Sddl
    [void](Invoke-Page "document.getElementById('cancel').click()")
    Check 'Cancel ends it before anything changed' (Wait-Screen 'cancelled' 30) ($now | ConvertTo-Json -Compress)
    Check 'nothing is installed' (-not (Test-Path -LiteralPath $home1) -and -not (Test-Path -LiteralPath $SettingsKey))

    # ---- The game closes, and it stops half way ----------------------------------------------------------------------
    [void](Invoke-Page "document.getElementById('retry').click()")
    Check 'Try again waits for the game again' (Wait-Screen 'game' 90) ($now | ConvertTo-Json -Compress)
    Stop-Process -Id $game.Id -Force
    Check 'it goes on by itself once the game has closed' (Wait-Screen 'installing' 30) ($now | ConvertTo-Json -Compress)
    $stopped = Wait-Screen 'stopped' 600
    Show-Log
    Check 'a package that is missing stops it, and it says so' ($stopped -and $now.line -match 'packages' -and $now.retry) ($now | ConvertTo-Json -Compress)
    Write-Host "      $($now | ConvertTo-Json -Compress)"

    # ---- Try again, and the window closed half way --------------------------------------------------------------------
    Copy-Item -LiteralPath (Join-Path $root $wheel) (Join-Path $kit "wheels\$wheel")
    [void](Invoke-Page "document.getElementById('retry').click()")
    Check 'Try again installs again' (Wait-Until { [void](Wait-Screen 'installing' 5); $now.screen -eq 'installing' -and $now.step -match 'Python' } 300) ($now | ConvertTo-Json -Compress)
    [void][KafkaWindows]::Close([uint32]$p.Id, $title)
    Check 'closing it asks first' (Wait-Until { Invoke-Page "document.getElementById('ask').open" } 15)
    [void](Invoke-Page "document.getElementById('ask-close').click()")
    Check 'then the window goes, and the install carries on' (Wait-Until { -not (Test-Shown $p) } 8)
    Check 'the installer still runs then' (@(Get-Ours | Where-Object { "$($_.CommandLine)" -match '--install ' }).Count -eq 1)
    $ended = $p.WaitForExit(900000)
    Show-Log
    Check 'it ends with 0 when the install is done' ($ended -and $p.ExitCode -eq 0) "ended $ended, code $($p.ExitCode)"
    Check 'the kit is installed' ("$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt') -ErrorAction SilentlyContinue)" -like 'kit-v0.99.0*' -and (Get-Installed $home1 'transformers') -eq '5.15.1')
    Check 'with the name that was typed' ((Get-RegValue $hkcu 'PlayerName') -eq 'Thrall') (Get-RegValue $hkcu 'PlayerName')
    Check 'and without the logon start that was turned off' (-not (Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue))

    # ---- Once more, to the end ---------------------------------------------------------------------------------------
    $script:kit = Join-Path $root 'fast\KafkaTTS_update'
    $script:exe = Join-Path $kit "app\$exeName"
    New-Code $kit 'v0.99.1'
    $p = Start-Setup '--fast-update'
    Check 'the window fills in the earlier answers' ((Wait-Screen 'setup' 60) -and (Invoke-Page "document.getElementById('name').value") -eq 'Thrall') ($now | ConvertTo-Json -Compress)
    [void](Invoke-Page "document.getElementById('install').click()")
    Check 'it says that it is installed' (Wait-Screen 'done' 300) ($now | ConvertTo-Json -Compress)
    Show-Log
    Check 'the later kit is there' ("$(Get-Content -LiteralPath (Join-Path $home1 'kit-version.txt'))" -like 'kit-v0.99.1*')
    [void](Invoke-Page "document.getElementById('finish').click()")
    Check 'Finish ends it with 0' ($p.WaitForExit(20000) -and $p.ExitCode -eq 0) "ended $($p.HasExited), code $($p.ExitCode)"
    $r = Invoke-Exe (Join-Path $home1 $exeName) @('--uninstall', '--yes')
    Check 'and it comes off again' ($r.Code -eq 0 -and -not (Test-Path -LiteralPath $home1)) "exit $($r.Code) $($r.Said)"
} catch {
    Check 'the run' $false "$_ $($_.ScriptStackTrace)"
} finally {
    Get-Ours | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    if ($game) { Stop-Process -Id $game.Id -Force -ErrorAction SilentlyContinue }
    foreach ($t in $TaskName, $TrayTaskName) { Unregister-ScheduledTask -TaskName $t -Confirm:$false -ErrorAction SilentlyContinue }
    if (Test-Path -LiteralPath $home1) {
        @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { "$($_.ExecutablePath)" -like "$home1\*" }) | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Remove-Folder $home1
        Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue
    }
    if ($null -ne $savedName) { Set-ItemProperty -LiteralPath $hkcu -Name 'PlayerName' -Value $savedName } else { Remove-ItemProperty -LiteralPath $hkcu -Name 'PlayerName' -ErrorAction SilentlyContinue }
    Remove-Folder $root
    if ($failed) { Get-Content -LiteralPath $appLog -Tail 40 -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  | $_" } }
    'KAFKA_APP_TEST_BROWSER_ARGS', 'KAFKA_APP_TEST_SETUP_SAYS_NO', 'KAFKA_APP_TEST_SETUP_ELEVATED', 'KAFKA_APP_TEST_SETUP_NO_WINDOW', 'KAFKA_APP_TEST_SKIP_GPU', 'KAFKA_APP_TEST_KIT_CONTENT', 'KAFKA_APP_TEST_INSTALL_ARGS' | ForEach-Object { Remove-Item "Env:\$_" -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed check(s) failed" -ForegroundColor Red; exit 1 }
'the installer''s window: every check passed'
