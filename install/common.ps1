# Shared by install.ps1, uninstall.ps1 and test-voice.ps1. Dot-source it.

$Clsid = '{fb2427b7-6214-4ca4-8b52-aaf531bd0ae1}'   # bridge/src/engine.rs CLSID_KAFKA_VOICE
$TaskName = 'KafkaTTS Server'
$TrayTaskName = 'KafkaTTS Tray'
$VoicesTokens = 'HKLM:\SOFTWARE\Microsoft\Speech\Voices\Tokens'
$SettingsKey = 'HKLM:\SOFTWARE\KafkaTTS'
$BackupRoot = 'HKLM:\SOFTWARE\KafkaTTS'

# Python code run with -c. Windows PowerShell 5.1 passes a double quote inside a native command's
# argument without escaping it, so Python gets broken code ("SyntaxError", seen in Kafka Doctor on a
# real PC): use only single quotes in these (two single quotes inside '...' make one).
$PythonProbe = 'import sys; print(sys.executable if (3,10) <= sys.version_info[:2] <= (3,13) else '''')'
$TorchProbe = 'import sys, torch; ok = torch.cuda.is_available(); print(sys.version.split()[0], torch.__version__, torch.version.cuda, ok, torch.cuda.get_device_name(0) if ok else ''-'')'
# A GPU line from nvidia-smi --query-gpu=name,driver_version,... ('NVIDIA GeForce RTX 3070, 581.57, ...').
# Its shape decides, not the exit code: a driver that is installed but not running prints an error
# (with commas in it) instead, while a card with a warning (a corrupted infoROM: exit code 14) still
# prints its line.
$GpuLinePattern = '^[^,]+,\s*\d+(\.\d+)+\s*,'
# The installed version of each package named after the code (name=version;...; '' when it is not there).
$VenvPinsProbe = 'import importlib.metadata as m, sys; d = {x.metadata[''Name''].lower().replace(''_'', ''-''): x.version for x in m.distributions() if x.metadata[''Name'']}; print('';''.join(p + ''='' + d.get(p, '''') for p in sys.argv[1:]))'
# What a kept venv must have, exactly (Alpha 0.13.0's pins: tools/kit-inputs/requirements-lock.txt). get-kafka.ps1
# keeps its own copy for choosing a fast update; install/tests/test_clean_reinstall.py checks the three agree.
$VenvPins = [ordered]@{ 'torch' = '2.9.1+cu128'; 'torchaudio' = '2.9.1+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1'; 'piper-tts' = '1.9.0' }
$PackagesProbe = 'import importlib.metadata as m; print('', ''.join(p + '' '' + m.version(p) for p in (''faster-qwen3-tts'', ''qwen-tts-hf'', ''transformers'', ''numpy'')))'

$ProjectName = 'Koaxia TTS'
$ProjectAuthor = 'TJX'
$ProjectGitHub = 'https://github.com/T-J-X/True-Kafka-TTS'

# 24-bit TrueColor ANSI palette matching tutorial.html:
# Deep Storm Slate (#1E2638), Electric Magenta (#C82E86), Neon Cyan (#3EE6FF), Industrial Rust (#9B5334), HUD White (#F2F5F9)
$script:Esc = [string][char]0x1B
$script:VtReady = $false

function Enable-VirtualTerminal {
    if ($script:VtReady) { return }
    try {
        [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
        if (-not ('KafkaConsole' -as [type])) {
            Add-Type -Namespace '' -Name KafkaConsole -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool GetConsoleMode(System.IntPtr h, out uint m);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(System.IntPtr h, uint m);
'@
        }
        $hOut = [KafkaConsole]::GetStdHandle(-11)
        $mode = [uint32]0
        if ([KafkaConsole]::GetConsoleMode($hOut, [ref]$mode)) {
            [void][KafkaConsole]::SetConsoleMode($hOut, ($mode -bor [uint32]0x0004))
        }
    } catch { }
    $script:VtReady = $true
}

function Get-AnsiFg([int]$r, [int]$g, [int]$b) { return "$($script:Esc)[38;2;$r;$g;${b}m" }
function Get-AnsiBg([int]$r, [int]$g, [int]$b) { return "$($script:Esc)[48;2;$r;$g;${b}m" }
function Get-AnsiReset { return "$($script:Esc)[0m" }

function Write-Step([string]$text) {
    Enable-VirtualTerminal
    $cCyan = Get-AnsiFg 62 230 255
    $cMag  = Get-AnsiFg 200 46 134
    $cWht  = Get-AnsiFg 242 245 249
    $rst   = Get-AnsiReset
    $rule  = ([string][char]0x2500) * 74
    Write-Host ''
    Write-Host "  $cMag$rule$rst"
    Write-Host "  $cCyan$([char]0x25B8) $cWht$text$rst"
}

# True when running in a live interactive console (never blocks CI or redirected tests).
function Test-InteractiveConsole {
    if ($env:KAFKA_KIT_NONINTERACTIVE -eq '1') { return $false }
    try {
        if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected) { return $false }
        return [Environment]::UserInteractive
    } catch { return $false }
}

function Write-GlitchDivider([string]$Color = 'DarkMagenta') {
    Enable-VirtualTerminal
    $cMag = Get-AnsiFg 200 46 134
    $cCyn = Get-AnsiFg 62 230 255
    $rst  = Get-AnsiReset
    $seg  = ([string][char]0x2500) * 36
    Write-Host "  $cMag$seg$cCyn$seg$rst"
}

function Write-GlitchTransition([string]$Label = 'TRACKING') {
    if (-not (Test-InteractiveConsole)) { return }
    Enable-VirtualTerminal
    $cCyn = Get-AnsiFg 62 230 255
    $cMag = Get-AnsiFg 200 46 134
    $rst  = Get-AnsiReset
    $blk  = ([string][char]0x2592) * 14
    Write-Host ''
    Write-Host "  $cCyn$blk  [$Label // SYNC]  $blk$rst"
    Start-Sleep -Milliseconds 50
    Write-Host "  $cMag$blk  [$Label // LOCK]  $blk$rst"
    Start-Sleep -Milliseconds 50
}

function Write-GlitchStep([int]$Index, [int]$Total, [string]$Title) {
    Enable-VirtualTerminal
    $width = 28
    $filled = [Math]::Max(0, [Math]::Min($width, [int][Math]::Round($width * $Index / [Math]::Max(1, $Total))))
    $pct = [int][Math]::Round(100 * $Index / [Math]::Max(1, $Total))
    $tc = (Get-Date).ToString('HH:mm:ss')
    $sb = New-Object System.Text.StringBuilder
    for ($i = 0; $i -lt $width; $i++) {
        if ($i -lt $filled) {
            $t = if ($width -gt 1) { $i / ($width - 1.0) } else { 0.0 }
            $r = [int](200 + (62 - 200) * $t)
            $g = [int](46  + (230 - 46) * $t)
            $b = [int](134 + (255 - 134) * $t)
            [void]$sb.Append((Get-AnsiFg $r $g $b)).Append([char]0x2588)
        } else {
            [void]$sb.Append((Get-AnsiFg 51 65 94)).Append([char]0x2591)
        }
    }
    $cMag  = Get-AnsiFg 200 46 134
    $cCyn  = Get-AnsiFg 62 230 255
    $cWht  = Get-AnsiFg 242 245 249
    $cMut  = Get-AnsiFg 155 168 194
    $bgSlt = Get-AnsiBg 20 26 40
    $rst   = Get-AnsiReset
    Write-Host ''
    Write-Host ("  $bgSlt $cMag$([char]0x25CF) STEP $cWht{0:00}/{1:00} $cMut| $($sb.ToString()) $cCyn{2,3}% $cMut| $tc $rst" -f $Index, $Total, $pct)
    Write-Host "  $cCyn$([char]0x25B8) $cWht$Title$rst"
}

function Write-GlitchBox([string]$Title, [string[]]$Lines, [string]$Accent = 'Magenta') {
    Enable-VirtualTerminal
    $inner = 74
    $tl = [char]0x256D; $tr = [char]0x256E; $bl = [char]0x2570; $br = [char]0x256F
    $hz = [string][char]0x2500; $vt = [char]0x2502; $ml = [char]0x251C; $mr = [char]0x2524
    $cBorder = switch ($Accent) {
        'Cyan'  { Get-AnsiFg 62 230 255 }
        'Green' { Get-AnsiFg 50 230 124 }
        default { Get-AnsiFg 200 46 134 }
    }
    $cCyn  = Get-AnsiFg 62 230 255
    $cWht  = Get-AnsiFg 242 245 249
    $cMut  = Get-AnsiFg 190 202 224
    $bgSlt = Get-AnsiBg 30 38 56
    $bgHdr = Get-AnsiBg 20 26 40
    $rst   = Get-AnsiReset
    $bar   = $hz * $inner

    Write-Host ''
    Write-Host "  $cBorder$tl$bar$tr$rst"
    $hdr = "  $([char]0x25C8) $Title"
    if ($hdr.Length -gt $inner) { $hdr = $hdr.Substring(0, $inner) }
    Write-Host "  $cBorder$vt$bgHdr$cCyn$($hdr.PadRight($inner))$rst$cBorder$vt$rst"
    Write-Host "  $cBorder$ml$bar$mr$rst"

    foreach ($line in $Lines) {
        $chunks = New-Object System.Collections.Generic.List[string]
        $rest = "$line"
        $maxW = $inner - 4
        if ($rest.Length -le $maxW) {
            $chunks.Add($rest)
        } else {
            $first = $true
            while ($rest.Length -gt $maxW) {
                $cut = $rest.LastIndexOf(' ', $maxW)
                if ($cut -lt 10) { $cut = $maxW }
                $chunks.Add(($rest.Substring(0, $cut)).TrimEnd())
                $rest = $rest.Substring($cut).TrimStart()
                if ($first) { $first = $false; $rest = '    ' + $rest }
            }
            if ($rest.Length -gt 0) { $chunks.Add($rest) }
        }
        foreach ($ch in $chunks) {
            $padded = ('  ' + $ch).PadRight($inner)
            if ($padded.Length -gt $inner) { $padded = $padded.Substring(0, $inner) }
            $fg = if ($ch -match '^\[[1-4Q]\]') { $cWht } else { $cMut }
            Write-Host "  $cBorder$vt$bgSlt$fg$padded$rst$cBorder$vt$rst"
        }
    }
    Write-Host "  $cBorder$bl$bar$br$rst"
}

function Show-GlitchBanner([string]$Subtitle = 'QWEN3-TTS 1.7B GPU + KAFKA PIPER CPU + SIGNED RUST SAPI-5 BRIDGE', [switch]$NoAnimate) {
    Enable-VirtualTerminal
    $tc = (Get-Date).ToString('HH:mm:ss')
    $cMag  = Get-AnsiFg 200 46 134
    $cCyn  = Get-AnsiFg 62 230 255
    $cRust = Get-AnsiFg 194 107 70
    $cWht  = Get-AnsiFg 242 245 249
    $cGrn  = Get-AnsiFg 50 230 124
    $bgHdr = Get-AnsiBg 20 26 40
    $bgSlt = Get-AnsiBg 30 38 56
    $rst   = Get-AnsiReset
    $tl = [char]0x256D; $tr = [char]0x256E; $bl = [char]0x2570; $br = [char]0x256F
    $hz = [string][char]0x2500; $vt = [char]0x2502; $ml = [char]0x251C; $mr = [char]0x2524
    $inner = 78
    $bar = $hz * $inner

    Write-Host ''
    Write-Host "  $cCyn$tl$bar$tr$rst"
    $osd = ("  KOAXIA TTS  //  SPOKEN PLAYERS SAPI-5  //  $tc").PadRight($inner)
    if ($osd.Length -gt $inner) { $osd = $osd.Substring(0, $inner) }
    Write-Host "  $cCyn$vt$bgHdr$cGrn$osd$rst$cCyn$vt$rst"
    Write-Host "  $cCyn$ml$bar$mr$rst"
    $titleLine = ('  KOAXIA TTS  //  BY TJX  //  ' + $ProjectGitHub).PadRight($inner)
    if ($titleLine.Length -gt $inner) { $titleLine = $titleLine.Substring(0, $inner) }
    $subLine = ("  $([char]0x25B8) $Subtitle").PadRight($inner)
    if ($subLine.Length -gt $inner) { $subLine = $subLine.Substring(0, $inner) }
    Write-Host "  $cCyn$vt$bgSlt$cWht$titleLine$rst$cCyn$vt$rst"
    Write-Host "  $cCyn$vt$bgSlt$cRust$subLine$rst$cCyn$vt$rst"
    Write-Host "  $cMag$bl$bar$br$rst"
    Write-Host ''
}

function Show-ArchitecturePreview {
    Write-GlitchBox 'ARCHITECTURE :: HOW KOAXIA TTS WORKS IN WOW' @(
        'World of Warcraft + Spoken Players Chat TTS Addon'
        '  |'
        '  +--> Windows SAPI 5 (64-bit) :: "Spoken Players Kafka"'
        '         |'
        '         +--> kafka_sapi.dll (Rust COM Bridge, Signed on this PC)'
        '                |  * strips {sp:N}, tracks spmap & spwho boss lines'
        '                |  * Authenticode signed (private key deleted)'
        '                |'
        '                +--> HTTP 127.0.0.1:41729 (TTS server)'
        '                       |-- [GREEN] Qwen3-TTS 1.7B GPU (~150 ms)'
        '                       |-- [AMBER] Kafka Piper ONNX CPU (~75 ms)'
        '                       +-- [RED]   Windows backup (auto-wakes)'
        ''
        'GitHub: https://github.com/T-J-X/True-Kafka-TTS'
    ) 'Cyan'
}

function Read-GlitchChoice([string]$Prompt, [string[]]$Valid, [string]$Default) {
    Enable-VirtualTerminal
    $cCyn = Get-AnsiFg 62 230 255
    $cWht = Get-AnsiFg 242 245 249
    $rst  = Get-AnsiReset
    while ($true) {
        Write-Host ''
        Write-Host ("  $cCyn[$([char]0x25B8)] $cWht$Prompt [$Default]: $rst") -NoNewline
        $raw = Read-Host
        $pick = if ($null -eq $raw -or -not $raw.Trim()) { $Default } else { $raw.Trim().ToUpper() }
        if ($Valid -contains $pick) { return $pick }
        Write-Host ("  !! Please enter one of: " + ($Valid -join ', ')) -ForegroundColor Yellow
    }
}

# The classic Windows 10 console pauses a script while text is selected, and one click inside the
# window starts a selection ("Select" in the title): the install looks hung. Turn QuickEdit off.
function Disable-QuickEdit {
    try {
        if (-not ('KafkaConsole' -as [type])) {
            Add-Type -Namespace '' -Name KafkaConsole -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool GetConsoleMode(System.IntPtr h, out uint m);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(System.IntPtr h, uint m);
'@
        }
        $h = [KafkaConsole]::GetStdHandle(-10)
        $mode = [uint32]0
        if ([KafkaConsole]::GetConsoleMode($h, [ref]$mode)) {
            [void][KafkaConsole]::SetConsoleMode($h, (($mode -band (-bnot [uint32]0x40)) -bor [uint32]0x80))
        }
    } catch { }
}

# A full kit lists every file and its size in kit-manifest.txt (tools/make_kit.sh). Returns what is
# missing or cut short (an extraction that stopped, or a file skipped), or nothing when complete.
function Test-KitManifest([string]$Kit) {
    $manifest = Join-Path $Kit 'kit-manifest.txt'
    $bad = New-Object System.Collections.Generic.List[string]
    foreach ($line in Get-Content -LiteralPath $manifest) {
        if ($line -notmatch '^(\d+) (.+)$') { continue }
        $file = Get-Item -LiteralPath (Join-Path $Kit ($Matches[2] -replace '/', '\')) -ErrorAction SilentlyContinue
        if (-not $file) { $bad.Add("$($Matches[2]) is missing") }
        elseif ($file.Length -ne [int64]$Matches[1]) { $bad.Add("$($Matches[2]) is cut short") }
    }
    return $bad
}

# The NVIDIA card(s) as nvidia-smi reports them ("name, driver, MiB"), or nothing without a driver.
function Get-NvidiaGpus {
    $smi = @("$env:SystemRoot\System32\nvidia-smi.exe", "$env:ProgramW6432\NVIDIA Corporation\NVSMI\nvidia-smi.exe") |
        Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
    if (-not $smi) { return @() }
    return @(Invoke-Quiet { & $smi --query-gpu=name,driver_version,memory.total --format=csv,noheader,nounits } |
        Where-Object { $_ -match $GpuLinePattern })
}

function Assert-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not (New-Object Security.Principal.WindowsPrincipal $id).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Run this as administrator: double-click "Install Kafka" and click Yes.'
    }
}

# Creates a registry key if it is missing. (New-Item -Force on a key that exists empties it,
# subkeys and all: never use it on a key that may hold anything.)
function Confirm-Key([string]$Path) {
    if (-not (Test-Path $Path)) { New-Item -Path $Path -Force | Out-Null }
}

# A registry value, or $null when the key or the value is missing (StrictMode-safe).
function Get-RegValue([string]$Path, [string]$Name) {
    $key = Get-Item -Path $Path -ErrorAction SilentlyContinue
    if ($key) { return $key.GetValue($Name) }
    return $null
}

# Runs a native command and returns its stdout, ignoring its stderr. (In Windows PowerShell 5.1,
# with $ErrorActionPreference = 'Stop', redirected stderr output is a terminating error.)
function Invoke-Quiet([scriptblock]$Command) {
    $saved = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $Command 2>$null } finally { $ErrorActionPreference = $saved }
}

function Assert-Exit([string]$what) {
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)" }
}

# The user at the console (who plays), even when this runs elevated as another account.
function Get-PlayingUser {
    $console = (Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue).UserName
    if ($console) { return $console }
    return "$env:USERDOMAIN\$env:USERNAME"
}

# The voice token's key: the voicepack's own for "Spoken Players Kafka", else one from the name.
function Get-TokenKeyName([string]$VoiceName) {
    if ($VoiceName -eq 'Spoken Players Kafka') { return 'SpokenPlayers_kafka' }
    return 'KafkaTTS_' + (($VoiceName -replace '[^A-Za-z0-9]+', '_').Trim('_'))
}

# A checkpoint's model type: "base" (clones a reference clip) or "custom_voice" (fine-tuned speakers).
function Get-CheckpointKind([string]$Folder) {
    $config = Join-Path $Folder 'config.json'
    if (-not (Test-Path $config)) { return $null }
    try { return (Get-Content $config -Raw | ConvertFrom-Json).tts_model_type } catch { return $null }
}

# Why a folder is not a usable checkpoint, or $null when it is.
function Test-Checkpoint([string]$Folder, [string]$Speaker) {
    $config = Join-Path $Folder 'config.json'
    if (-not (Test-Path $config)) { return 'no config.json' }
    if (-not (Get-ChildItem $Folder -Filter '*.safetensors' -ErrorAction SilentlyContinue)) { return 'no *.safetensors weights' }
    if (-not (Test-Path (Join-Path $Folder 'speech_tokenizer\config.json'))) { return 'no speech_tokenizer\ folder' }
    try { $json = Get-Content $config -Raw | ConvertFrom-Json } catch { return "config.json does not parse: $_" }
    if ($json.tts_model_type -eq 'base') { return $null }  # clones the reference clip
    if ($json.tts_model_type -ne 'custom_voice') { return "it is a '$($json.tts_model_type)' model, not base or custom_voice" }
    $speakers = @($json.talker_config.spk_id.PSObject.Properties.Name)
    if ($speakers -notcontains $Speaker.ToLower()) { return "no speaker '$Speaker' (it has: $($speakers -join ', '))" }
    return $null
}

# The bridge DLL: built here, or the prebuilt one in the kit, newest first.
function Find-BridgeDll([string]$Kit) {
    $paths = @(
        'bridge\target\x86_64-pc-windows-msvc\release\kafka_sapi.dll',
        'bridge\target\release\kafka_sapi.dll',
        'bridge\target\x86_64-pc-windows-gnu\release\kafka_sapi.dll',
        'bridge\dist\kafka_sapi.dll'
    ) | ForEach-Object { Join-Path $Kit $_ }
    $candidates = @($paths | Where-Object { Test-Path $_ })
    if ($candidates.Count -eq 0 -and (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Push-Location (Join-Path $Kit 'bridge')
        try { & cargo build --release; Assert-Exit 'building the bridge' } finally { Pop-Location }
        $candidates = @($paths | Where-Object { Test-Path $_ })
    }
    if ($candidates.Count -eq 0) { throw "no kafka_sapi.dll in $Kit\bridge (dist\ or a cargo build)" }
    return ($candidates | Get-Item | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}

# A Python 3.10-3.13 (PyTorch's CUDA builds support those), installing 3.12 with winget if allowed.
function Find-Python([switch]$AllowInstall) {
    $probe = $PythonProbe
    if (Get-Command py -ErrorAction SilentlyContinue) {
        foreach ($v in '3.12', '3.13', '3.11', '3.10') {
            $exe = Invoke-Quiet { & py "-$v" -c $probe }
            if ($LASTEXITCODE -eq 0 -and $exe) { return $exe.Trim() }
        }
    }
    foreach ($cmd in Get-Command python, python3 -All -ErrorAction SilentlyContinue) {
        if ($cmd.Source -like '*\WindowsApps\*') { continue }  # the Store's placeholder
        $exe = Invoke-Quiet { & $cmd.Source -c $probe }
        if ($LASTEXITCODE -eq 0 -and $exe) { return $exe.Trim() }
    }
    # Installs the py launcher and PATH miss: the registry (python.org writes PythonCore keys for
    # every install), then the default folders, the playing user's own included (this runs elevated).
    $found = @()
    foreach ($root in 'HKLM:\SOFTWARE\Python\PythonCore', 'HKCU:\SOFTWARE\Python\PythonCore', 'HKLM:\SOFTWARE\WOW6432Node\Python\PythonCore') {
        foreach ($v in '3.12', '3.13', '3.11', '3.10') {
            $key = "$root\$v\InstallPath"
            $exe = Get-RegValue $key 'ExecutablePath'
            if (-not $exe) { $dir = Get-RegValue $key ''; if ($dir) { $exe = Join-Path $dir 'python.exe' } }  # '' is the key's default value
            if ($exe) { $found += $exe }
        }
    }
    $profiles = @($env:LOCALAPPDATA)
    $player = (Get-PlayingUser) -replace '^.*\\', ''
    if ($player) { $profiles += "$env:SystemDrive\Users\$player\AppData\Local" }
    foreach ($v in '312', '313', '311', '310') {
        $found += "$env:ProgramFiles\Python$v\python.exe"
        foreach ($p in $profiles) { $found += "$p\Programs\Python\Python$v\python.exe" }
    }
    foreach ($exe in $found) {
        if (-not (Test-Path $exe)) { continue }
        $ok = Invoke-Quiet { & $exe -c $probe }
        if ($LASTEXITCODE -eq 0 -and $ok) { return $ok.Trim() }
    }
    $manual = "Install Python 3.12 yourself: python.org/downloads/windows, 'Python 3.12.10 Windows installer (64-bit)'. " +
              "Tick 'Add python.exe to PATH', click Install Now (or Repair, if it offers that), then run Install Kafka again."
    if (-not $AllowInstall) { throw "No Python 3.10-3.13 found. $manual Or pass -Python <python.exe>." }
    $answer = Read-Host '  No Python 3.10-3.13 found. Install Python 3.12 now? (y/n)'
    if ($answer -notmatch '^[yY]') { throw "Python is needed for the server. $manual" }
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        # Out-Host: winget's text goes to the screen, not into this function's return value (the path).
        & winget install -e --id Python.Python.3.12 --scope machine --silent --accept-package-agreements --accept-source-agreements | Out-Host
        if ($LASTEXITCODE -eq 0) { return Find-Python }
        Write-Warning "winget could not install Python (exit code $LASTEXITCODE); trying python.org's installer directly"
    }
    # python.org's own installer. 3.12.10 is the last 3.12 with a Windows installer.
    $url = 'https://www.python.org/ftp/python/3.12.10/python-3.12.10-amd64.exe'
    $setup = Join-Path $env:TEMP 'python-3.12.10-amd64.exe'
    try {
        Write-Host "  downloading $url"
        Invoke-WebRequest -Uri $url -OutFile $setup -UseBasicParsing
    } catch { throw "Downloading Python failed ($($_.Exception.Message)). $manual" }
    $run = Start-Process -FilePath $setup -Wait -PassThru -ArgumentList '/quiet', 'InstallAllUsers=1', 'PrependPath=1', 'Include_launcher=1', 'Include_test=0'
    if ($run.ExitCode -ne 0 -and $run.ExitCode -ne 3010) {
        throw "Python's installer failed (exit code $($run.ExitCode); its log is in $env:TEMP, named 'Python 3.12.10*.log'). $manual"
    }
    if (Test-Path "$env:ProgramFiles\Python312\python.exe") { return "$env:ProgramFiles\Python312\python.exe" }
    return Find-Python
}

# Whether a venv was made from this Python (pyvenv.cfg's home is its folder) and still runs.
function Test-VenvBase([string]$Venv, [string]$Python) {
    $cfg = Join-Path $Venv 'pyvenv.cfg'
    if (-not (Test-Path $cfg)) { return $false }
    $home_ = (Get-Content $cfg | Where-Object { $_ -match '^\s*home\s*=' } | Select-Object -First 1) -replace '^\s*home\s*=\s*', ''
    $want = Split-Path ([IO.Path]::GetFullPath($Python)) -Parent
    if (-not $home_ -or ($home_.TrimEnd('\') -ne $want.TrimEnd('\'))) { return $false }
    Invoke-Quiet { & (Join-Path $Venv 'Scripts\python.exe') -c 'import sys' } | Out-Null
    return ($LASTEXITCODE -eq 0)
}

# PyTorch on Windows needs the Microsoft Visual C++ 2015-2022 runtime. A full kit carries its
# installer (vcredist\vc_redist.x64.exe); otherwise it is downloaded.
function Install-VCRuntime([string]$Kit) {
    $sys = Join-Path $env:SystemRoot 'System32'
    $setup = Join-Path $Kit 'vcredist\vc_redist.x64.exe'
    # The kit's copy always runs: an older runtime left by an old game can stop PyTorch loading.
    if (-not (Test-Path $setup) -and (Test-Path "$sys\msvcp140.dll") -and (Test-Path "$sys\vcruntime140_1.dll")) { return }
    if (-not (Test-Path $setup)) {
        $setup = Join-Path $env:TEMP 'vc_redist.x64.exe'
        try {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            Invoke-WebRequest -Uri 'https://aka.ms/vs/17/release/vc_redist.x64.exe' -OutFile $setup -UseBasicParsing
        } catch {
            Write-Warning "could not download the Visual C++ runtime ($($_.Exception.Message)); if PyTorch fails to load, install 'vc_redist.x64.exe' from Microsoft"
            return
        }
    }
    Write-Host "  installing the Microsoft Visual C++ runtime (PyTorch needs it)"
    for ($try = 1; $try -le 5; $try++) {
        $run = Start-Process -FilePath $setup -ArgumentList '/install', '/quiet', '/norestart' -Wait -PassThru
        if ($run.ExitCode -ne 1618) { break }  # another installer (Windows Update) is busy: wait
        Write-Host "  another installation is running: waiting 30 s"
        Start-Sleep -Seconds 30
    }
    if ($run.ExitCode -in 3010, 1641) { $script:RestartNeeded = $true }
    elseif ($run.ExitCode -notin 0, 1638) { Write-Warning "the Visual C++ runtime installer returned $($run.ExitCode)" }
}

function Stop-KafkaServer {
    if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    }
    $find = { @(Get-CimInstance Win32_Process -Filter "Name LIKE 'python%'" -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -like '*kafka_server.py*' }) }
    foreach ($p in (& $find)) {
        # Stopping the task ends the server a moment later: it may be gone by now ("Not found"), which is fine.
        try { Invoke-CimMethod -InputObject $p -MethodName Terminate -ErrorAction Stop | Out-Null } catch { }
    }
    # Until it has exited it holds the venv's DLLs, which a reinstall replaces.
    for ($i = 0; $i -lt 30 -and @(& $find).Count -gt 0; $i++) { Start-Sleep -Milliseconds 500 }  # @(): one result is not an array
}

# start-server.cmd, which the voice runs when a line finds the server down: it starts the server's
# scheduled task, or the server itself when the task cannot be run (missing, or refused to WoW's user).
# cmd reads the file in the console's code page, and expands %: written so, with % doubled.
# schtasks /Run says only that Task Scheduler took the request (an instance it still counts as running,
# or a principal that is not logged on, starts nothing), so the cmd waits for the port to listen and
# otherwise starts the server itself. A listening socket is told by its foreign address, 0.0.0.0:0
# (netstat translates "LISTENING"); plain find, no findstr regex. /End first: an old instance that lost
# its port (a crash Windows kept alive) would make the task ignore the run. What it did goes to
# start.log next to the other logs. After Quit in the app (app-quit.flag) it starts nothing.
function Write-StartServerCmd([string]$Path, [string]$Task, [string]$Pythonw, [string[]]$ServerArgs, [string]$WorkingDirectory, [int]$Port, [string]$BasePythonw = '') {
    $q = { param($text) $text.Replace('%', '%%') }   # cmd expands % in these values
    $lines = @(
        '@echo off',
        'rem Starts the Kafka TTS server (written by install.ps1). The voice runs this when a line finds it down.',
        'setlocal',
        'set "logdir=%LOCALAPPDATA%\KafkaTTS"',
        'if defined KAFKA_TTS_LOG_DIR set "logdir=%KAFKA_TTS_LOG_DIR%"',
        'if not exist "%logdir%" mkdir "%logdir%" >nul 2>&1',
        'set "log=%logdir%\start.log"',
        "if exist `"%LOCALAPPDATA%\KafkaTTS\$AppQuitFlagName`" goto quit",
        "schtasks.exe /End /TN `"$(& $q $Task)`" >nul 2>&1",
        "schtasks.exe /Run /TN `"$(& $q $Task)`" >nul 2>&1 || goto direct",
        '>>"%log%" echo %date% %time% asked the scheduled task to start the server',
        'set /a waited=0',
        ':wait',
        'call :listening && goto listens',
        'if %waited% geq 20 goto direct',
        'set /a waited+=1',
        'ping -n 2 127.0.0.1 >nul',
        'goto wait',
        ':listens',
        '>>"%log%" echo %date% %time% the server listens',
        'exit /b 0',
        ':listening',
        "netstat -an -p TCP | find `"127.0.0.1:$Port `" | find `"0.0.0.0:0 `" >nul",
        'exit /b %errorlevel%',
        ':direct',
        '>>"%log%" echo %date% %time% starting the server directly'
    )
    if ($BasePythonw) {
        # The base interpreter as the venv (__PYVENV_LAUNCHER__): one process, not the venv's launcher and its child
        $lines += @(
            "set `"__PYVENV_LAUNCHER__=$(& $q $Pythonw)`"",
            "start `"`" /D `"$(& $q $WorkingDirectory)`" `"$(& $q $BasePythonw)`" $(& $q ($ServerArgs -join ' '))"
        )
    } else {
        $lines += "start `"`" /D `"$(& $q $WorkingDirectory)`" `"$(& $q $Pythonw)`" $(& $q ($ServerArgs -join ' '))"
    }
    $lines += @(
        'exit /b 0',
        ':quit',
        '>>"%log%" echo %date% %time% not starting the server: Koaxia TTS was quit, opening the app starts it',
        'exit /b 1'
    )
    $oem = [Text.Encoding]::GetEncoding([Globalization.CultureInfo]::CurrentCulture.TextInfo.OEMCodePage)
    [IO.File]::WriteAllLines($Path, [string[]]$lines, $oem)
}

# The voice token's StartCommand (bridge/src/engine.rs runs it hidden with CreateProcess).
function Get-StartCommand([string]$StartCmd) {
    return "`"$env:SystemRoot\System32\cmd.exe`" /d /s /c `"`"$StartCmd`"`""
}

# The server's scheduled task: runs the server as the playing user, never stopped for running long. It has
# no trigger of its own: Koaxia TTS (the app, started hidden in the tray at logon by $TrayTaskName) starts
# the server and starts it again when it stops, and Quit in the app keeps it down until the app is opened
# again (app-quit.flag). The task is what start-server.cmd runs when a line from WoW finds the server down,
# and what the installer and Kafka Doctor start.
function Register-ServerTask([string]$Task, [string]$Pythonw, [string[]]$ServerArgs, [string]$WorkingDirectory, [string]$User) {
    $action = New-ScheduledTaskAction -Execute $Pythonw -Argument ($ServerArgs -join ' ') -WorkingDirectory $WorkingDirectory
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) `
        -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1) -MultipleInstances IgnoreNew -StartWhenAvailable -Priority 4
    $principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Limited
    Register-ScheduledTask -TaskName $Task -Action $action -Settings $settings -Principal $principal `
        -Description 'Koaxia TTS: the TTS server (Qwen3-TTS and the Piper backup), started on demand.' -Force | Out-Null
}

# Keeps the task from starting the server again (its 5-minute runs) while files are replaced or removed.
# True when it disabled a task that was enabled.
function Suspend-ServerTask {
    $task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    if (-not $task -or "$($task.State)" -eq 'Disabled') { return $false }
    Disable-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue | Out-Null
    return $true
}

# Where the logs are for whoever runs this (bridge/src/log.rs and the server use the same folder).
function Get-LogDir {
    if ($env:KAFKA_TTS_LOG_DIR) { return $env:KAFKA_TTS_LOG_DIR }
    return (Join-Path $env:LOCALAPPDATA 'KafkaTTS')
}

# A user's SID and profile folder ('DOMAIN\name'), or $null: the installer runs elevated, maybe as
# another account than the one who plays.
function Get-UserSid([string]$User) {
    try { return (New-Object Security.Principal.NTAccount($User)).Translate([Security.Principal.SecurityIdentifier]).Value } catch { return $null }
}
function Get-UserProfileDir([string]$User) {
    $sid = Get-UserSid $User
    if (-not $sid) { return $null }
    try { return (Get-CimInstance Win32_UserProfile -Filter "SID='$sid'" -ErrorAction Stop).LocalPath } catch { return $null }
}

# The server's record of load tries that did not end well (restarts.txt, see server/kafkatts/httpd.py):
# cleared when the server is started on purpose, so that it loads at once instead of waiting.
function Clear-LoadTries([string]$User) {
    $dirs = @(Get-LogDir)
    if ($User) {
        $userDir = Get-UserProfileDir $User
        if ($userDir) { $dirs += Join-Path $userDir 'AppData\Local\KafkaTTS' }
    }
    foreach ($d in $dirs) {
        $file = Join-Path $d 'restarts.txt'
        # Elevated, in a folder the player can write: never through a link they made (Test-SafeUserPath)
        if (Test-SafeUserPath $file) { Remove-Item -LiteralPath $file -Force -ErrorAction SilentlyContinue }
    }
}

function Copy-RegistryKey([string]$From, [string]$To) {
    $f = $From -replace '^HKLM:\\', 'HKLM\' -replace '^HKCU:\\', 'HKCU\'
    $t = $To -replace '^HKLM:\\', 'HKLM\' -replace '^HKCU:\\', 'HKCU\'
    & reg.exe copy $f $t /s /f | Out-Null
    Assert-Exit "copying $From to $To"
}

function Test-VoiceEngine([string]$Token) {
    # Whether the voice under this key can still speak: its engine is registered (for everyone, or for a user who is
    # logged on) and the engine's file is there. False once its program has been uninstalled, and for no voice at all.
    $class = "$(Get-RegValue -Path $Token -Name 'CLSID')"
    if ($class -notmatch '^\{[0-9A-Fa-f-]{36}\}$') { return $false }
    foreach ($key in @(Get-Item -Path "HKLM:\SOFTWARE\Classes\CLSID\$class", "Registry::HKEY_USERS\*_Classes\CLSID\$class" -ErrorAction SilentlyContinue)) {
        $file = "$(Get-RegValue -Path "Registry::$($key.Name)\InprocServer32" -Name '')".Trim('" ')
        if ($file -notmatch '^[A-Za-z]:\\' -or (Test-Path -LiteralPath $file)) { return $true }
    }
    return $false
}

function Save-OtherVoice([string]$TokenKey) {
    # Another engine's voice under the name this kit's voice takes (the voicepack's own Kafka): kept whole, as the
    # backup voice and to put back on uninstall. What is registered now is the newest: the copy an earlier install
    # kept (Remove-KitVoiceRegistration has just put that back), or what the voicepack's setup has written since.
    # Its CLSID, or $null when there is no such voice.
    $token = "$VoicesTokens\$TokenKey"
    $owner = Get-RegValue -Path $token -Name 'CLSID'
    if (-not $owner -or $owner -eq $Clsid) { return $null }
    $backup = "$BackupRoot\Tokens\$TokenKey"
    Confirm-Key "$BackupRoot\Tokens"
    if (Test-Path -LiteralPath $backup) { Remove-Item -LiteralPath $backup -Recurse -Force }   # reg copy would only add to it
    Copy-RegistryKey -From $token -To $backup
    return $owner
}

function Get-LostVoiceNote([string]$TokenKey) {
    # How to get the voicepack's own Kafka back when no copy of it is kept though the voicepack is on this PC (its
    # other voices are registered): kits 0.12.3 to 0.13.4 lost the copy on an update. '' when there is nothing to say.
    if ($TokenKey -ne 'SpokenPlayers_kafka' -or (Test-VoiceEngine "$BackupRoot\Tokens\$TokenKey")) { return '' }
    $others = @(Get-ChildItem -LiteralPath $VoicesTokens -ErrorAction SilentlyContinue | Where-Object {
        ($_.PSChildName -like 'SpokenPlayers_*' -or "$($_.GetValue(''))" -like 'Spoken Players *') -and
        "$($_.GetValue('CLSID'))" -and $_.GetValue('CLSID') -ne $Clsid })
    if (-not $others.Count) { return '' }
    return "the voicepack's own Kafka is not on this PC any more (an earlier update could lose it). To have it back as the backup voice, run the voicepack's setup, then install Koaxia TTS again"
}

# The fallback voice's token id: the kept voicepack voice (while its engine is there), else a Windows voice.
function Find-FallbackToken([string]$BackupToken) {
    if ($BackupToken -and (Test-VoiceEngine $BackupToken)) {
        return ($BackupToken -replace '^HKLM:\\', 'HKEY_LOCAL_MACHINE\')
    }
    foreach ($key in 'TTS_MS_EN-US_ZIRA_11.0', 'TTS_MS_EN-GB_HAZEL_11.0', 'TTS_MS_EN-US_DAVID_11.0') {
        if (Test-Path "$VoicesTokens\$key") { return "HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Speech\Voices\Tokens\$key" }
    }
    # A Windows without English voices: any other voice, English first.
    $others = @(Get-ChildItem $VoicesTokens -ErrorAction SilentlyContinue | Where-Object {
        $c = $_.GetValue('CLSID'); $c -and $c -ne $Clsid })
    $english = @($others | Where-Object { (Get-RegValue "$($_.PSPath)\Attributes" 'Language') -match '^(409|809)' })
    $pick = @($english + $others) | Select-Object -First 1
    if ($pick) { return ($pick.Name -replace '^HKEY_LOCAL_MACHINE', 'HKEY_LOCAL_MACHINE') }
    return $null
}

# Polls /health until the model is ready (or failed), up to $Seconds.
function Wait-Server([int]$Port, [int]$Seconds) {
    $deadline = (Get-Date).AddSeconds($Seconds)
    $state = 'not answering'
    while ((Get-Date) -lt $deadline) {
        try {
            $health = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3
            $state = $health.state
            if ($state -eq 'ready') { return "ready ($($health.backend), $([Math]::Round($health.speed, 2))x real time)" }
            if ($state -eq 'error') { return "error: $($health.error)" }
        } catch { }
        Start-Sleep -Seconds 2
    }
    return "$state after $Seconds s (see %LOCALAPPDATA%\KafkaTTS\server.log)"
}

# ---- Code signing ------------------------------------------------------------------------------
# WoW loads a SAPI engine only if its DLL carries a code signature this PC trusts; unsigned, the
# voice is listed but silent (the Spoken Players voicepack's notes, observed with Windows' tools;
# its setups that trusted nothing lost their voices on Windows 11 within a day). So the DLL is
# signed on the PC it is installed on, as the voicepack does: a self-signed certificate made for
# code signing only, trusted on this PC (Trusted Root and Trusted Publishers), whose private key is
# deleted right after signing, so it can never sign anything else. Uninstall removes it.

$CertSubject = 'CN=Kafka TTS voice (signed on this PC only)'

function Remove-BridgeCertificates {
    foreach ($store in 'Cert:\LocalMachine\Root', 'Cert:\LocalMachine\TrustedPublisher', 'Cert:\CurrentUser\My', 'Cert:\LocalMachine\My') {
        Get-ChildItem $store -ErrorAction SilentlyContinue | Where-Object { $_.Subject -eq $CertSubject } |
            ForEach-Object { Remove-Item -LiteralPath $_.PSPath -DeleteKey -ErrorAction SilentlyContinue; Remove-Item -LiteralPath $_.PSPath -ErrorAction SilentlyContinue }
    }
}

# Signs $Path (and any $AdditionalPaths, such as installed PowerShell scripts) and makes this PC
# trust the signature. Returns the certificate's thumbprint.
function Protect-BridgeDll([string]$Path, [string[]]$AdditionalPaths = @()) {
    Remove-BridgeCertificates  # one certificate at a time: the last install's goes
    # The key is made in the machine's store, where only administrators reach it: in the player's own store any
    # program of theirs could use it (or copy its file) while signing runs, and sign code this PC trusts.
    $cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $CertSubject -CertStoreLocation 'Cert:\LocalMachine\My' `
        -KeyExportPolicy NonExportable -KeyAlgorithm RSA -KeyLength 3072 -HashAlgorithm SHA256 -NotAfter (Get-Date).AddYears(30)
    $targets = @($Path) + @($AdditionalPaths | Where-Object { $_ -and (Test-Path -LiteralPath $_) })
    try {
        # Trusted from its bytes in memory, never through a .cer in %TEMP%: a file there could be swapped for one
        # that carries another certificate too, and Import-Certificate would trust that one machine-wide.
        $public = New-Object Security.Cryptography.X509Certificates.X509Certificate2 (, $cert.RawData)
        foreach ($name in 'Root', 'TrustedPublisher') {
            $store = New-Object Security.Cryptography.X509Certificates.X509Store($name, [Security.Cryptography.X509Certificates.StoreLocation]::LocalMachine)
            $store.Open([Security.Cryptography.X509Certificates.OpenFlags]::ReadWrite)
            try { $store.Add($public) } finally { $store.Close() }
        }
        foreach ($target in $targets) {
            $signature = Set-AuthenticodeSignature -LiteralPath $target -Certificate $cert -HashAlgorithm SHA256
            if ($signature.Status -ne 'Valid') { throw "signing $target failed: $($signature.Status) $($signature.StatusMessage)" }
        }
    } finally {
        # The private key goes whatever happened: the trusted certificate can sign nothing else.
        Remove-Item -LiteralPath "Cert:\LocalMachine\My\$($cert.Thumbprint)" -DeleteKey -ErrorAction SilentlyContinue
    }
    foreach ($target in $targets) {
        $check = Get-AuthenticodeSignature -LiteralPath $target
        if ($check.Status -ne 'Valid') { throw "$target is signed but not trusted here: $($check.Status) $($check.StatusMessage)" }
    }
    return $cert.Thumbprint
}

# ---- Does Windows offer the voice to WoW? ------------------------------------------------------
# One list of checks, used by the installer (it stops on a problem), Kafka Doctor and the tray icon
# (tray-helper.ps1). Each is @{ Name; Level = ok | problem | warning; Detail; Fix }. Everything is read
# where 64-bit programs read it (WoW is 64-bit): a key written by a 32-bit program lands in WOW6432Node,
# which WoW never sees.

function New-VoiceCheck([string]$Name, [string]$Level, [string]$Detail, [string]$Fix = '') {
    return [pscustomobject]@{ Name = $Name; Level = $Level; Detail = $Detail; Fix = $(if ($Level -eq 'ok') { '' } else { $Fix }) }
}

# $WineKey: the registry key that hides Windows voices from WoW, for the user who plays (HKCU when
# that is whoever runs this).
function Get-VoiceChecks([string]$TokenKey = 'SpokenPlayers_kafka', [string]$WineKey = 'HKCU:\Software\Wine') {
    $again = "run 'Install Kafka' from the kit again: it signs and registers the voice again"
    $checks = New-Object System.Collections.Generic.List[object]
    $hklm = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, [Microsoft.Win32.RegistryView]::Registry64)
    try {
        # The voice's token, where WoW looks for voices.
        $tokenPath = "SOFTWARE\Microsoft\Speech\Voices\Tokens\$TokenKey"
        $token = $hklm.OpenSubKey($tokenPath)
        $name = 'voice registered for 64-bit programs (WoW)'
        if (-not $token) {
            $checks.Add((New-VoiceCheck $name 'problem' "there is no voice $TokenKey in HKLM\$tokenPath (uninstalling or updating the Spoken Players voicepack removes it)" $again))
        } else {
            $owner = $token.GetValue('CLSID')
            $voiceName = $token.GetValue('')
            $attributes = $token.OpenSubKey('Attributes')
            $missing = @('Name', 'Gender', 'Age', 'Language', 'Vendor' | Where-Object { -not $attributes -or $null -eq $attributes.GetValue($_) })
            if ($owner -ne $Clsid) {
                $checks.Add((New-VoiceCheck $name 'problem' "'$voiceName' belongs to another voice engine ($owner): the Spoken Players voicepack's setup puts its own Kafka back" $again))
            } elseif ($missing.Count) {
                $checks.Add((New-VoiceCheck $name 'problem' "'$voiceName' lacks the attributes $($missing -join ', ')" $again))
            } else {
                $checks.Add((New-VoiceCheck $name 'ok' "'$voiceName' ($TokenKey)"))
            }
        }
        # The engine: its COM class (64-bit) and file.
        $class = $hklm.OpenSubKey("SOFTWARE\Classes\CLSID\$Clsid\InprocServer32")
        $dll = if ($class) { $class.GetValue('') } else { $null }
        $name = 'voice engine file'
        if (-not $dll) {
            $checks.Add((New-VoiceCheck $name 'problem' "the voice engine's class $Clsid is not registered" $again))
            $dll = $null
        } elseif (-not (Test-Path -LiteralPath $dll)) {
            $checks.Add((New-VoiceCheck $name 'problem' "$dll is missing (deleted, or taken by antivirus: see Windows Security > Protection history)" $again))
            $dll = $null
        } else {
            $checks.Add((New-VoiceCheck $name 'ok' $dll))
        }
        # Its signature: WoW keeps an engine without a valid signature silent.
        if ($dll) {
            $sig = Get-AuthenticodeSignature -LiteralPath $dll
            $name = 'voice engine signed (WoW needs it)'
            if ("$($sig.Status)" -eq 'Valid') {
                $checks.Add((New-VoiceCheck $name 'ok' "Valid, $($sig.SignerCertificate.Subject)"))
            } else {
                $checks.Add((New-VoiceCheck $name 'problem' "$($sig.Status): $($sig.StatusMessage) WoW keeps the voice silent" $again))
            }
            $name = 'signing certificate trusted on this PC'
            if ($sig.SignerCertificate) {
                $thumb = $sig.SignerCertificate.Thumbprint
                $absent = @('Root', 'TrustedPublisher' | Where-Object { -not (Test-Path -LiteralPath "Cert:\LocalMachine\$_\$thumb") })
                if ($absent.Count) {
                    $checks.Add((New-VoiceCheck $name 'problem' "certificate $thumb is not in LocalMachine\$($absent -join ' or LocalMachine\')" $again))
                } else {
                    $checks.Add((New-VoiceCheck $name 'ok' "certificate $thumb in Trusted Root and Trusted Publishers"))
                }
            } else {
                $checks.Add((New-VoiceCheck $name 'problem' 'the voice engine carries no certificate' $again))
            }
        }
    } finally { $hklm.Dispose() }
    # What a 64-bit program gets when it asks Windows for its voices: the list WoW shows.
    $name = 'Windows lists the voice'
    if (-not [Environment]::Is64BitProcess) {
        $checks.Add((New-VoiceCheck $name 'warning' 'not checked: this is a 32-bit PowerShell' 'run Kafka Doctor from its desktop icon'))
    } else {
        try {
            $voices = @((New-Object -ComObject SAPI.SpVoice).GetVoices() | ForEach-Object { [pscustomobject]@{ Id = $_.Id; Name = $_.GetDescription() } })
            $ours = @($voices | Where-Object { $_.Id -like "*\Tokens\$TokenKey" })
            if ($ours.Count -eq 1) {
                $checks.Add((New-VoiceCheck $name 'ok' "as '$($ours[0].Name)', one of $($voices.Count) voices"))
            } else {
                $checks.Add((New-VoiceCheck $name 'problem' "it is not among the $($voices.Count) voices Windows lists" $again))
            }
            if ($voices.Count -gt 60) {
                $checks.Add((New-VoiceCheck 'not too many voices' 'warning' "$($voices.Count) voices: WoW stalls for a while at every login and /reload with this many" 'uninstall voicepack voices you do not use'))
            }
        } catch {
            $checks.Add((New-VoiceCheck $name 'problem' "Windows' speech API did not answer: $($_.Exception.Message)" 'restart the PC, then run Kafka Doctor'))
        }
    }
    # Blizzard: while this key exists, WoW offers only its own two voices, none of Windows'.
    $name = 'WoW may list Windows voices'
    if ($WineKey -and (Test-Path -LiteralPath $WineKey)) {
        $checks.Add((New-VoiceCheck $name 'problem' "the registry key $($WineKey -replace '^Registry::', '') exists (some game tools add it): WoW then shows only 'enUS Male/Female'" "delete that key (Kafka Doctor offers to), then restart WoW"))
    } else {
        $checks.Add((New-VoiceCheck $name 'ok' 'no Wine key'))
    }
    return $checks
}

# Prints the checks; returns the ones that are problems.
function Show-VoiceChecks($Checks) {
    foreach ($c in $Checks) {
        switch ($c.Level) {
            'ok'      { Write-Host "  OK       $($c.Name): $($c.Detail)" -ForegroundColor Green }
            'warning' { Write-Host "  WARNING  $($c.Name): $($c.Detail)" -ForegroundColor Yellow; Write-Host "           -> $($c.Fix)" -ForegroundColor Yellow }
            default   { Write-Host "  PROBLEM  $($c.Name): $($c.Detail)" -ForegroundColor Red; Write-Host "           -> $($c.Fix)" -ForegroundColor Yellow }
        }
    }
    return @($Checks | Where-Object { $_.Level -eq 'problem' })
}

# The playing user's Wine key: HKCU when that is who runs this, else under HKEY_USERS (loaded while
# they are logged on).
function Get-WineKey([string]$User) {
    $sid = if ($User) { Get-UserSid $User } else { $null }
    $mine = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    if (-not $sid -or $sid -eq $mine) { return 'HKCU:\Software\Wine' }
    return "Registry::HKEY_USERS\$sid\Software\Wine"
}

# ---- The tray icon & unified Koaxia TTS desktop process -------------------------------------
# Processes are found by their program and a script's file name as a whole word in their command line (after
# a slash, quote or space, before a quote, space or the end): never by a folder an earlier kit was put in.
# The test scripts that name these scripts in their own command lines are left alone.

# Windows PowerShell and pwsh themselves (not the ISE, where a script is only open for editing).
$PowerShellImageNames = @('powershell.exe', 'pwsh.exe')

function Test-CommandLineNames([string]$CommandLine, [string]$File) {
    if (-not $CommandLine) { return $false }
    if ($CommandLine -match '(?i)(ui_checks|installer_checks|reinstall_checks|sapi_smoke)\.ps1') { return $false }
    return $CommandLine -match ('(?i)(^|[\\/"'' ])' + [regex]::Escape($File) + '(["'' ]|$)')
}

function Get-TrayProcesses {
    # helper-ui.ps1 under Windows PowerShell or pwsh (the app of Alpha 0.12.x, kept in the kit as a fallback), the
    # Python tray (kafka_tray.py under pythonw, before 0.12.3), and the Python processes they started.
    $procs = @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue)
    $matched = @($procs | Where-Object {
        $_.ProcessId -ne $PID -and (
            (($PowerShellImageNames -contains "$($_.Name)") -and (Test-CommandLineNames "$($_.CommandLine)" 'helper-ui.ps1')) -or
            ($_.Name -like 'python*' -and (Test-CommandLineNames "$($_.CommandLine)" 'kafka_tray.py')))
    })
    if ($matched.Count -eq 0) { return @() }
    $pids = @($matched | ForEach-Object { [uint32]$_.ProcessId })
    $children = @($procs | Where-Object {
        ($_.Name -like 'python*') -and
        ($pids -contains [uint32]$_.ParentProcessId) -and
        ($pids -notcontains [uint32]$_.ProcessId) -and
        ("$($_.CommandLine)" -notmatch '(?i)(ui_checks|installer_checks|reinstall_checks|sapi_smoke)\.ps1')
    })
    return @($matched + $children)
}

function Stop-KafkaTray {
    param([switch]$Quiet)
    if (Get-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask -TaskName $TrayTaskName -ErrorAction SilentlyContinue
    }
    foreach ($p in @(Get-TrayProcesses)) {
        try { Invoke-CimMethod -InputObject $p -MethodName Terminate -ErrorAction Stop | Out-Null } catch { }
    }
    for ($i = 0; $i -lt 20; $i++) {
        $rem = @(Get-TrayProcesses)
        if ($rem.Count -eq 0) { break }
        if ($i -eq 1 -or $i -eq 5) {
            foreach ($p in $rem) {
                Invoke-Quiet { & taskkill.exe /F /T /PID $p.ProcessId } | Out-Null
            }
        }
        Start-Sleep -Milliseconds 500
    }
}

function Register-TrayTask([string]$Task, [string]$Pythonw, [string]$Script, [string]$User, [string]$Arguments = '') {
    $argStr = if ($Arguments) { "`"$Script`" $Arguments" } else { "`"$Script`"" }
    $action = New-ScheduledTaskAction -Execute $Pythonw -Argument $argStr -WorkingDirectory (Split-Path $Script)
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $User
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) `
        -MultipleInstances IgnoreNew -Priority 7
    $principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Limited
    Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Settings $settings -Principal $principal `
        -Description 'Koaxia TTS: the tray icon that shows whether the Kafka voice works.' -Force | Out-Null
}

# Koaxia TTS at logon for the player: the app (helper-ui.ps1) starts hidden in the tray and starts the server.
function Register-StudioTrayTask([string]$Task = 'KafkaTTS Tray', [string]$Exe, [string]$User) {
    # Koaxia TTS at logon for the player: the app (Koaxia TTS.exe --minimized) starts hidden in the tray and
    # starts the server. The one logon task of the kit; the server's task has no trigger.
    $action = New-ScheduledTaskAction -Execute $Exe -Argument '--minimized' -WorkingDirectory (Split-Path $Exe)
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $User
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) `
        -MultipleInstances IgnoreNew -Priority 7
    $principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Limited
    Register-ScheduledTask -TaskName $Task -Action $action -Trigger $trigger -Settings $settings -Principal $principal `
        -Description 'Koaxia TTS: the app and its tray icon, hidden in the tray at logon; it starts the TTS server.' -Force | Out-Null
}

# ---- Versions and updates -----------------------------------------------------------------------
# A kit is tagged kit-v0.12.0 on GitHub and reads "Alpha 0.12.0" (every 0.x.y is an Alpha). The first
# kits were kit-v1 .. kit-v11: they count as 0.1.0 .. 0.11.0. get-kafka.ps1 and kafka_tray.py read
# versions the same way (get-kafka.ps1 is fetched on its own, so it keeps its own copy).

function Get-KitVersion([string]$Tag) {
    # A [version] from a tag or a kit-version.txt line ('kit-v0.12.0', 'v0.12.0 (abc1234)', 'kit-v11'); 0.0.0 if none.
    if ($Tag -and $Tag -match '(?<![A-Za-z0-9])v(\d{1,6})(?:\.(\d{1,6}))?(?:\.(\d{1,6}))?') {
        if ($null -eq $Matches[2]) { return New-Object Version 0, ([int]$Matches[1]), 0 }
        $patch = if ($null -ne $Matches[3]) { [int]$Matches[3] } else { 0 }
        return New-Object Version ([int]$Matches[1]), ([int]$Matches[2]), $patch
    }
    return New-Object Version 0, 0, 0
}

function Parse-KitVersion([string]$Tag) {
    $v = Get-KitVersion $Tag
    return ,([int[]]@($v.Major, $v.Minor, $v.Build))
}

function Format-KitVersion([string]$Tag) {
    # 'Alpha 0.12.0' (a 1.x or later is just '1.2.0'); '' when the tag has no version.
    $v = Get-KitVersion $Tag
    if ($v -eq (New-Object Version 0, 0, 0)) { return '' }
    $num = "$($v.Major).$($v.Minor).$($v.Build)"
    if ($v.Major -eq 0) { return "Alpha $num" }
    return $num
}

function Get-InstalledKitTag([string[]]$Folders) {
    # What is installed: the install folder's kit-version.txt (install.ps1 writes it while it installs),
    # else get-kafka.ps1's note (it writes that only after the installer window closes, so it lags).
    foreach ($base in $Folders) {
        if (-not $base) { continue }
        $vf = Join-Path $base 'kit-version.txt'
        if (Test-Path -LiteralPath $vf) {
            $v = Get-Content -LiteralPath $vf -TotalCount 1 -ErrorAction SilentlyContinue
            if ($v -and "$v".Trim()) { return "$v".Trim() }
        }
    }
    if ($env:LOCALAPPDATA) {
        $note = Join-Path $env:LOCALAPPDATA 'KafkaKit\installed.txt'
        if (Test-Path -LiteralPath $note) {
            $t = Get-Content -LiteralPath $note -TotalCount 1 -ErrorAction SilentlyContinue
            if ($t -and "$t".Trim()) { return "$t".Trim() }
        }
    }
    return ''
}

function Select-KitUpdate([string]$Json, [string]$InstalledTag, [string]$Channel = 'alpha') {
    # The newest ready kit in GitHub's releases JSON that is newer than InstalledTag, or $null. Ready: not a
    # draft, a kit-* tag, kit.json uploaded (the last file a build publishes). 'stable' skips pre-releases.
    # Windows PowerShell 5.1's ConvertFrom-Json hands back a JSON array as one object: ForEach-Object unrolls it.
    # Fields are read through PSObject.Properties: install.ps1 runs in strict mode, where a missing one throws.
    $list = @(ConvertFrom-Json -InputObject $Json | ForEach-Object { $_ })
    $zero = New-Object Version 0, 0, 0
    $installedVer = Get-KitVersion $InstalledTag
    $installedNonZero = ($installedVer -gt $zero)
    $best = $null
    $bestVersion = $zero
    $bestPub = [datetime]::MinValue
    foreach ($r in $list) {
        if ($null -eq $r -or -not $r.PSObject) { continue }
        $f = $r.PSObject.Properties
        if ($f['draft'] -and $f['draft'].Value) { continue }
        $tag = if ($f['tag_name']) { "$($f['tag_name'].Value)" } else { '' }
        if ($tag -notlike 'kit-*') { continue }
        if ($Channel -eq 'stable' -and $f['prerelease'] -and $f['prerelease'].Value) { continue }
        $assets = if ($f['assets']) { @($f['assets'].Value) } else { @() }
        $ready = @($assets | Where-Object { $_ -and $_.PSObject.Properties['name'] -and $_.PSObject.Properties['name'].Value -eq 'kit.json' })
        if ($ready.Count -eq 0) { continue }
        $v = Get-KitVersion $tag
        $pubRaw = if ($f['published_at']) { "$($f['published_at'].Value)" } else { '' }
        $pub = try { if ($pubRaw) { [datetime]$pubRaw } else { [datetime]::MinValue } } catch { [datetime]::MinValue }
        if ($null -eq $best -or ($v -gt $bestVersion) -or ($v -eq $bestVersion -and $pub -gt $bestPub)) {
            $bestVersion = $v; $bestPub = $pub; $best = $r
        }
    }
    if ($null -eq $best) { return $null }
    if ($bestVersion -gt $zero) {
        if (-not $installedNonZero -or $bestVersion -gt $installedVer) { return $best }
        return $null
    }
    if ($installedNonZero) { return $null }
    $bestTag = "$($best.PSObject.Properties['tag_name'].Value)"
    if ($bestTag -ne "$InstalledTag".Trim()) { return $best }
    return $null
}

# ---- The app: Koaxia TTS.exe (and helper-ui.ps1 before it) --------------------------------------------
# An update replaces the files an open app runs from, and a second start only brings the first to the front:
# the installer closes it first and opens it again once the update is in. The app is found by its program's
# name (Koaxia TTS.exe, or True Kafka TTS.exe of earlier kits, wherever it is) and, for the PowerShell app of
# earlier kits, by helper-ui.ps1 in a Windows PowerShell command line.
# Koaxia TTS is the name players see (owner, 2026-12-15). What players do not see keeps its name, so settings and
# WoW keep working: the registry keys (SOFTWARE\KafkaTTS), the task names, the AppUserModelID, %LOCALAPPDATA%\KafkaTTS,
# the mutex and event names, and the voice "Spoken Players Kafka" with its CLSID and token.

$AppExeName = 'Koaxia TTS.exe'
# The kit's name, the name of earlier kits (0.13 and before) and the name cargo builds: an earlier kit's app is found
# and ended by its name too
$AppImageNames = @('Koaxia TTS.exe', 'True Kafka TTS.exe', 'true_kafka_tts.exe')
$LegacyAppExeNames = @('True Kafka TTS.exe', 'true_kafka_tts.exe')   # removed from the install folder (Remove-KitCode)
$AppUserModelId = 'TJX.TrueKafkaTTS.VoiceStudio'                 # app/shell/src/host.rs APP_USER_MODEL_ID
$AppShortcutName = 'Koaxia TTS.lnk'
$GuideShortcutName = 'Koaxia TTS guide.lnk'
$StartMenuFolderName = 'Koaxia TTS'
$LegacyStartMenuFolderNames = @('Kafka voice')                   # the Start menu folder of earlier kits
# The install folder's name in Program Files, and the one earlier kits used (an update moves it: Move-EarlierKitFolder)
$DefaultInstallDirName = 'Koaxia TTS'
$LegacyInstallDirName = 'KafkaTTS'
# Every Start menu and desktop shortcut any kit made, by name (kit-v1 to today): removed before a clean install.
$KitShortcutNames = @('Koaxia TTS.lnk', 'Koaxia TTS guide.lnk', 'True Kafka TTS.lnk', 'True Kafka Voice Studio.lnk',
    'Kafka voice tray.lnk', 'Kafka voice guide.lnk', 'Test Kafka Voice.lnk', 'Kafka Doctor.lnk')
# The Evergreen WebView2 Runtime, which the app's window needs (built into Windows 11; most Windows 10 PCs have it).
$WebView2ClientId = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
$WebView2Bootstrapper = 'https://go.microsoft.com/fwlink/p/?LinkId=2124703'

function Get-VoiceStudioProcesses {
    # The app: Koaxia TTS.exe by its program's name (its speak mode too), and helper-ui.ps1 under Windows
    # PowerShell or pwsh.
    return @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object {
            $_.ProcessId -ne $PID -and (
                ($AppImageNames -contains "$($_.Name)") -or
                (($PowerShellImageNames -contains "$($_.Name)") -and (Test-CommandLineNames "$($_.CommandLine)" 'helper-ui.ps1')))
        })
}

function Stop-VoiceStudio {
    # $true when the app was running (it is closed now). It is asked first (its exit event: it takes its tray
    # icon away and leaves the server running), then its window is closed, then it is ended.
    $open = @(Get-VoiceStudioProcesses)
    if ($open.Count -eq 0) { return $false }
    $exit = $null
    try {
        if ([Threading.EventWaitHandle]::TryOpenExisting($AppExitEventName, [ref]$exit)) {
            [void]$exit.Set()
            for ($i = 0; $i -lt 16 -and @(Get-VoiceStudioProcesses).Count -gt 0; $i++) { Start-Sleep -Milliseconds 250 }
        }
    } catch { } finally { if ($exit) { $exit.Dispose() } }
    foreach ($p in @(Get-VoiceStudioProcesses)) {
        try { [void](Get-Process -Id $p.ProcessId -ErrorAction Stop).CloseMainWindow() } catch { }
    }
    for ($i = 0; $i -lt 10 -and @(Get-VoiceStudioProcesses).Count -gt 0; $i++) { Start-Sleep -Milliseconds 500 }
    foreach ($p in @(Get-VoiceStudioProcesses)) {
        try { Invoke-CimMethod -InputObject $p -MethodName Terminate -ErrorAction Stop | Out-Null } catch { }
    }
    for ($i = 0; $i -lt 10 -and @(Get-VoiceStudioProcesses).Count -gt 0; $i++) { Start-Sleep -Milliseconds 300 }
    return $true
}

function Start-VoiceStudio([string[]]$InstallDir) {
    # Through Explorer and the Start menu entry when there is one, so that from an elevated installer it still
    # opens as the signed-in user (not as administrator); else the exe straight from the install folder: the first
    # of the folders given that has it, by today's name or an earlier kit's (an install that stopped before it moved).
    $lnk = Join-Path (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName) $AppShortcutName
    if (Test-Path -LiteralPath $lnk) {
        try { Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe') -ArgumentList "`"$lnk`""; return } catch { }
    }
    foreach ($dir in @($InstallDir | Where-Object { $_ })) {
        foreach ($name in @($AppExeName) + $LegacyAppExeNames) {
            $exe = Join-Path $dir $name
            if (Test-Path -LiteralPath $exe) { Start-Process -FilePath $exe -WorkingDirectory $dir; return }
        }
    }
}

function Install-AppExe([string]$Kit, [string]$InstallDir) {
    # The app from the kit's app\ folder into the install folder; its path, or $null for a kit without it (one
    # made from the repository without --app): the voice works, and the install says there is no app.
    $kitApp = Join-Path $Kit "app\$AppExeName"
    $appExe = Join-Path $InstallDir $AppExeName
    if (-not (Test-Path -LiteralPath $kitApp)) {
        if (Test-Path -LiteralPath $appExe) {
            Write-Warning "this kit has no app ($AppExeName in its app folder): keeping the installed one"
            return $appExe
        }
        Write-Warning "this kit has no app ($AppExeName in its app folder): the voice works, but there is no Koaxia TTS window or tray icon"
        return $null
    }
    try {
        Copy-Item -LiteralPath $kitApp $appExe -Force
    } catch {
        throw "cannot replace $appExe (is Koaxia TTS still open? Quit it from its tray icon and run Install Kafka again): $_"
    }
    return $appExe
}

function New-AppShortcut([string]$InstallDir, [string]$AppExe) {
    # Start menu > Koaxia TTS > Koaxia TTS: the exe (no arguments: it opens the window, or brings an open
    # one to the front), with the app's AppUserModelID so Windows shows its window as this entry. Its path.
    $programs = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName
    New-Item -ItemType Directory -Force -Path $programs | Out-Null
    $lnk = Join-Path $programs $AppShortcutName
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
    $shortcut.TargetPath = $AppExe
    $shortcut.Arguments = ''
    $shortcut.WorkingDirectory = $InstallDir
    $shortcut.Description = 'Koaxia TTS: test lines live, WoW setup, voice health and models; lives in the tray'
    $shortcut.IconLocation = "$AppExe,0"
    $shortcut.Save()
    try { Set-ShortcutAppId $lnk $AppUserModelId } catch { Write-Warning "the Start menu entry has no app id ($($_.Exception.Message)): the app works the same" }
    return $lnk
}

function Test-WebView2Runtime {
    # True when the Evergreen WebView2 Runtime is installed for the PC (64-bit or 32-bit registry view) or for
    # this user: its client key has a version ('pv') that is not 0.0.0.0.
    $keys = @("HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$WebView2ClientId",
              "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$WebView2ClientId",
              "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$WebView2ClientId")
    foreach ($key in $keys) {
        $pv = Get-RegValue $key 'pv'
        if ($pv -and "$pv".Trim() -and "$pv".Trim() -ne '0.0.0.0') { return $true }
    }
    return $false
}

function Install-WebView2Runtime {
    # Microsoft's Evergreen bootstrapper: downloaded, checked (signed by Microsoft, and the signature Valid), run
    # silently. Returns '' when the runtime is there afterwards, else what went wrong.
    $setup = Join-Path ([IO.Path]::GetTempPath()) "MicrosoftEdgeWebview2Setup_$PID.exe"
    $hold = $null
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -Uri $WebView2Bootstrapper -OutFile $setup -UseBasicParsing -TimeoutSec 120
        # Held open, readable but not writable, from the check until it has run: what runs is what was checked.
        $hold = [IO.File]::Open($setup, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
        $sig = Get-AuthenticodeSignature -LiteralPath $setup
        if ($sig.Status -ne 'Valid' -or "$($sig.SignerCertificate.Subject)" -notmatch '(^|, )O=Microsoft Corporation(,|$)') {
            return "the downloaded setup is not signed by Microsoft ($($sig.Status))"
        }
        $run = Start-Process -FilePath $setup -ArgumentList '/silent', '/install' -Wait -PassThru
        if (Test-WebView2Runtime) { return '' }
        return "its setup ended with code $($run.ExitCode)"
    } catch {
        return $_.Exception.Message
    } finally {
        if ($hold) { $hold.Dispose() }
        Remove-Item -LiteralPath $setup -Force -ErrorAction SilentlyContinue
    }
}

function Set-ShortcutAppId([string]$Shortcut, [string]$AppId) {
    # The shortcut's AppUserModelID (System.AppUserModel.ID), so that Windows groups the app's window, taskbar
    # button and notifications under the Start menu entry. WScript.Shell cannot set it: IPropertyStore can.
    if (-not ('KafkaKit.ShortcutAppId' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
namespace KafkaKit {
    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    public struct PropertyKey { public Guid Fmtid; public uint Pid; }
    [StructLayout(LayoutKind.Explicit, Size = 24)]
    public struct PropVariant { [FieldOffset(0)] public ushort Vt; [FieldOffset(8)] public IntPtr Pointer; }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore {
        [PreserveSig] int GetCount(out uint count);
        [PreserveSig] int GetAt(uint index, out PropertyKey key);
        [PreserveSig] int GetValue(ref PropertyKey key, out PropVariant value);
        [PreserveSig] int SetValue(ref PropertyKey key, ref PropVariant value);
        [PreserveSig] int Commit();
    }
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    class CShellLink { }
    public static class ShortcutAppId {
        [DllImport("ole32.dll")] static extern int PropVariantClear(ref PropVariant value);
        static PropertyKey Key() { PropertyKey k; k.Fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"); k.Pid = 5; return k; }
        public static void Set(string path, string id) {
            object link = new CShellLink();
            try {
                ((IPersistFile)link).Load(path, 2);
                PropertyKey key = Key();
                PropVariant value = new PropVariant();
                value.Vt = 31;
                value.Pointer = Marshal.StringToCoTaskMemUni(id);
                try {
                    Marshal.ThrowExceptionForHR(((IPropertyStore)link).SetValue(ref key, ref value));
                    Marshal.ThrowExceptionForHR(((IPropertyStore)link).Commit());
                } finally { Marshal.FreeCoTaskMem(value.Pointer); }
                ((IPersistFile)link).Save(path, true);
            } finally { Marshal.ReleaseComObject(link); }
        }
        public static string Get(string path) {
            object link = new CShellLink();
            try {
                ((IPersistFile)link).Load(path, 0);
                PropertyKey key = Key();
                PropVariant value;
                Marshal.ThrowExceptionForHR(((IPropertyStore)link).GetValue(ref key, out value));
                try { return value.Vt == 31 ? Marshal.PtrToStringUni(value.Pointer) : null; }
                finally { PropVariantClear(ref value); }
            } finally { Marshal.ReleaseComObject(link); }
        }
    }
}
'@
    }
    [KafkaKit.ShortcutAppId]::Set($Shortcut, $AppId)
}

function Get-ShortcutAppId([string]$Shortcut) {
    if (-not ('KafkaKit.ShortcutAppId' -as [type])) { return $null }
    return [KafkaKit.ShortcutAppId]::Get($Shortcut)
}

# ---- Clean reinstall (Alpha 0.13.0) ---------------------------------------------------------------------
# An update does not build on what an earlier kit left: 0.12.2's tray kept coming back (its server task ran every
# 5 minutes, and its tray was a pair of venv pythonw processes). Before installing, everything earlier kits
# left is found by task name, process command line and shortcut name, never by a path an earlier kit wrote, and
# removed. Kept: the voice models (wherever they are, whatever engine they belong to), the player's settings
# (HKCU\SOFTWARE\KafkaTTS, and HKLM's player name and voice token key), server\lexicon.txt, the logs and the
# server's own settings next to them (voice-settings.json, active-model.json).

function Get-KitShortcutFolders([string]$User) {
    # The Start menu and desktop folders a kit's shortcuts can be in: the PC's, this account's, and the player's.
    $folders = @([Environment]::GetFolderPath('CommonPrograms'), [Environment]::GetFolderPath('CommonDesktopDirectory'),
                 [Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop'))
    $profileDir = if ($User) { Get-UserProfileDir $User } else { $null }
    if ($profileDir) {
        $folders += @((Join-Path $profileDir 'Desktop'), (Join-Path $profileDir 'AppData\Roaming\Microsoft\Windows\Start Menu\Programs'))
    }
    # The kit's Start menu folder by today's name and by earlier kits' names (Kafka voice)
    $all = @()
    foreach ($f in $folders) {
        if (-not $f) { continue }
        $all += $f
        foreach ($name in @($StartMenuFolderName) + $LegacyStartMenuFolderNames) { $all += Join-Path $f $name }
    }
    return @($all | Select-Object -Unique)
}

function Get-ReparseTag([string]$Path) {
    # The reparse tag of a file or folder itself (0 when it has none or is not there), read from a handle to it, not
    # to what it points at (FILE_FLAG_OPEN_REPARSE_POINT). Opening it needs no right on its parent folder (listing
    # does), so a player cannot hide a link by denying the installer the list of their folder. Fails closed: when it
    # cannot be opened for another reason (access denied, an odd name), 0xFFFFFFFF, which every check reads as a
    # link (its name-surrogate bit is set).
    if (-not ('KafkaKit.ReparseInfo' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace KafkaKit {
    public static class ReparseInfo {
        [StructLayout(LayoutKind.Sequential)]
        struct TagInfo { public uint Attributes; public uint ReparseTag; }
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool GetFileInformationByHandleEx(IntPtr handle, int infoClass, out TagInfo info, uint size);
        [StructLayout(LayoutKind.Sequential)]
        struct HandleInfo {
            public uint Attributes; public uint Created0, Created1, Accessed0, Accessed1, Written0, Written1;
            public uint VolumeSerial; public uint SizeHigh; public uint SizeLow; public uint Links; public uint IndexHigh; public uint IndexLow;
        }
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool GetFileInformationByHandle(IntPtr handle, out HandleInfo info);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
        public const uint Unknown = 0xFFFFFFFF;
        public static uint Tag(string path) {
            string p = path.Length > 3 ? path.TrimEnd('\\') : path;   // C:\ stays the drive's root
            // FILE_READ_ATTRIBUTES, any sharing, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS
            IntPtr h = CreateFileW(p, 0x80, 7, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero);
            if (h == new IntPtr(-1)) {
                int error = Marshal.GetLastWin32Error();
                return (error == 2 || error == 3) ? 0u : Unknown;   // not found (file, or a folder on the way): no link
            }
            try {
                TagInfo info;
                if (GetFileInformationByHandleEx(h, 9, out info, 8)) return (info.Attributes & 0x400) != 0 ? info.ReparseTag : 0u;   // FileAttributeTagInfo
                // A drive that has no tags to give (FAT, exFAT) has no reparse points either: its attributes say so
                HandleInfo plain;
                if (GetFileInformationByHandle(h, out plain) && (plain.Attributes & 0x400) == 0) return 0u;
                return Unknown;
            } finally { CloseHandle(h); }
        }
    }
}
'@
    }
    return [KafkaKit.ReparseInfo]::Tag($Path)
}

function Test-LinkPath([string]$Path) {
    # A junction, mount point or symbolic link (a name-surrogate reparse tag), not a OneDrive placeholder or another
    # reparse point that is the file or folder itself.
    return ((Get-ReparseTag $Path) -band 0x20000000) -ne 0
}

function Test-NoReparsePoint([string]$Path) {
    # True when nothing on the way to $Path (from its drive's root) is a junction or link: the elevated installer
    # then removes a file in a folder the player can write only where it really is, never through a link they made.
    # (A OneDrive Desktop's folders are reparse points too, but not links: they are fine.)
    $at = $Path
    while ($at) {
        if (Test-LinkPath $at) { return $false }   # a part not there yet is no link; one that cannot be read is one
        $up = Split-Path $at -Parent
        if (-not $up -or $up -eq $at) { break }
        $at = $up
    }
    return $true
}

function Test-SafeUserPath([string]$Path) {
    # True when the elevated installer may write or delete $Path, a file in a folder the player (or any program they
    # run) can write, such as %LOCALAPPDATA%\KafkaTTS: nothing on the way to it, the file included, is a junction or
    # link. A made-up link there would otherwise turn the write or delete into one anywhere on the PC.
    return [bool]($Path -and (Test-NoReparsePoint $Path))
}

function Write-UserFile([string]$Path, [string]$Text) {
    # Writes $Text to $Path (making its folder) only when Test-SafeUserPath allows it; $false when it did not.
    if (-not (Test-SafeUserPath $Path)) { Write-Warning "not writing $($Path): a folder on the way to it is a link to somewhere else"; return $false }
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    if (-not (Test-SafeUserPath $Path)) { return $false }
    # Removed and made new (CreateNew), never opened where it is: a hard link the player left in its place would
    # otherwise have its target rewritten
    try {
        if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Force }
        $bytes = (New-Object Text.UTF8Encoding($false)).GetBytes($Text)
        $fs = New-Object IO.FileStream($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::Read)
        try { $fs.Write($bytes, 0, $bytes.Length) } finally { $fs.Dispose() }
    } catch { Write-Warning "not writing $($Path): $($_.Exception.Message)"; return $false }
    return $true
}

function Open-AsUser([string]$Path) {
    # A page, file, folder or https address opened as the signed-in user, not as administrator: through Explorer,
    # which hands it to the running desktop (as Start-VoiceStudio opens the app).
    if (-not $Path) { return }
    if ($Path -notmatch '^https://[^"\s]+$' -and -not (Test-Path -LiteralPath $Path)) { return }
    Start-Process -FilePath (Join-Path $env:SystemRoot 'explorer.exe') -ArgumentList "`"$Path`""
}

function Get-CleanPlayerName([string]$Raw) {
    # The name as the app keeps it (app/core/src/health.rs clean_player_name): typographic apostrophes and the
    # backtick become ', {..} [..] <..> become a space, control characters and {}[]<>" go, runs of space are one,
    # at most 24 characters. No double quote survives, so the name can never end an argument it is passed in.
    $t = [regex]::Replace("$Raw", '[\u2018\u2019\u201A\u201B\u00B4`]', "'")
    $t = [regex]::Replace($t, '\{[^}]*\}|\[[^\]]*\]|<[^>]*>', ' ')
    $t = [regex]::Replace($t, '[\x00-\x1F\x7F{}\[\]<>"]', '')
    $t = ([regex]::Replace($t, '\s+', ' ')).Trim()
    if ($t.Length -gt 24) { $t = $t.Substring(0, 24).TrimEnd() }
    return $t
}

function New-InstallerStartInfo([string]$PsExe, [string]$Script, [string]$InstallDir, [string]$VoiceName, [string]$PlayerName,
                                [string[]]$Switches = @(), [string]$LogFile) {
    # How installer-ui.ps1 starts install.ps1 elevated, its output going to $LogFile (cmd's redirection, the bytes the
    # window reads as they come). Every value that can come from outside (the folder typed in, the voice, the
    # player's name from the registry or the box) reaches cmd only as an environment variable read with delayed
    # expansion (!KTTS_*!), which cmd expands after it has parsed the line: & | < > ^ in them are text, never
    # commands. They also lose any double quote (none is valid in a path, a voice or a clean name), so none ends
    # its argument, nor a backslash at its end (powershell.exe reads \" as a quote inside the argument, which would
    # join the next ones to it). $Switches are the script's fixed switches (-Yes, -NoTask, -SkipPython).
    # Nor a dash at its start: powershell -File reads an argument that starts with one as a parameter's name, so a
    # name such as -NoTask would set that switch. One pass takes every space, dash and backslash at the ends
    # (- -NoTask and a\ \ come out as NoTask and a).
    $clean = { param($v) ("$v" -replace '"', '') -replace '^[\s-]+|[\s\\]+$', '' }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = Join-Path $env:SystemRoot 'System32\cmd.exe'
    $psi.EnvironmentVariables['KTTS_PS'] = & $clean $PsExe
    $psi.EnvironmentVariables['KTTS_SCRIPT'] = & $clean $Script
    $psi.EnvironmentVariables['KTTS_DIR'] = & $clean $InstallDir
    $psi.EnvironmentVariables['KTTS_VOICE'] = & $clean $VoiceName
    $psi.EnvironmentVariables['KTTS_NAME'] = & $clean (Get-CleanPlayerName $PlayerName)
    $psi.EnvironmentVariables['KTTS_LOG'] = & $clean $LogFile
    $flags = @($Switches | Where-Object { $_ -match '^-[A-Za-z]+$' }) -join ' '
    $psi.Arguments = "/v:on /d /c `"`"!KTTS_PS!`" -NoProfile -ExecutionPolicy Bypass -File `"!KTTS_SCRIPT!`" -InstallDir `"!KTTS_DIR!`" " +
                     "-VoiceName `"!KTTS_VOICE!`" -PlayerName `"!KTTS_NAME!`" $flags > `"!KTTS_LOG!`" 2>&1`""
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    return $psi
}

function Test-AdminOwned([string]$Path) {
    # True when $Path's owner is the administrators group, SYSTEM, TrustedInstaller or the account running the
    # installer: not another account (a player who is not an administrator), which could change its permissions.
    try {
        $owner = (Get-Acl -LiteralPath $Path).GetOwner([Security.Principal.SecurityIdentifier]).Value
    } catch { return $false }
    $me = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
    return $owner -in @('S-1-5-32-544', 'S-1-5-18', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464', $me)
}

function Test-InProgramFiles([string]$Full) {
    foreach ($pf in @($env:ProgramFiles, ${env:ProgramFiles(x86)}) | Where-Object { $_ }) {
        $root = [IO.Path]::GetFullPath($pf).TrimEnd('\')
        if ($Full -ieq $root -or $Full.StartsWith("$root\", 'OrdinalIgnoreCase')) { return $true }
    }
    return $false
}

function Get-LinksInside([string]$Folder, [string[]]$Skip = @()) {
    # Every junction or link in $Folder's tree (never followed: nothing behind one is looked at), and any folder in
    # it that cannot be read (it could hide one). $Skip names folders right in $Folder that are not looked into.
    # icacls /T follows a junction in the tree, so Protect-InstallFolder runs only where this finds none.
    $found = New-Object Collections.Generic.List[string]
    $todo = New-Object Collections.Generic.Stack[string]
    $todo.Push($Folder)
    while ($todo.Count -gt 0) {
        $dir = $todo.Pop()
        try { $entries = [IO.Directory]::GetFileSystemEntries($dir) } catch { $found.Add($dir); continue }
        foreach ($entry in $entries) {
            if ($dir -eq $Folder -and (Split-Path $entry -Leaf) -in $Skip) { continue }
            try { $attr = [IO.File]::GetAttributes($entry) } catch { $found.Add($entry); continue }
            if ($attr -band [IO.FileAttributes]::ReparsePoint) {
                if (Test-LinkPath $entry) { $found.Add($entry) }   # a OneDrive placeholder is no link
                continue                                           # never looked into
            }
            if ($attr -band [IO.FileAttributes]::Directory) { $todo.Push($entry) }
        }
    }
    return $found.ToArray()   # callers take it with @()
}

function Get-InstallFolderProblem([string]$Folder) {
    # Why the installer must not install into $Folder ('' when it may): it is, or is inside, a link to another folder
    # (Protect-InstallFolder would then lock that folder's tree); or, outside Program Files, it is there already and
    # another account made it (its owner could change it again), or it holds things that are not the kit's (its
    # whole tree would become read-only for users, a game folder's updater included).
    try { $full = [IO.Path]::GetFullPath($Folder).TrimEnd('\') } catch { return 'is not a folder path' }
    if ("$full\" -eq [IO.Path]::GetPathRoot("$full\")) { return "is a drive's root: install Koaxia TTS into a folder of its own (for example $($full)\$DefaultInstallDirName)" }
    if (-not (Test-NoReparsePoint $full)) { return 'is, or is inside, a link to another folder: choose another folder' }
    if (Test-InProgramFiles $full) { return '' }
    # FAT and exFAT keep no permissions: the folder could not be made admin-only
    try { $format = (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($full))).DriveFormat } catch { $format = '' }
    if ($format -and $format -notin 'NTFS', 'ReFS') { return "is on a $format drive, which keeps no permissions: choose a folder on an NTFS drive (Program Files is best)" }
    if (Test-Path -LiteralPath $full -PathType Leaf) { return 'is a file: choose a folder' }
    if (-not (Test-Path -LiteralPath $full -PathType Container)) { return '' }
    if (-not (Test-AdminOwned $full)) { return 'was made by another account, which could change what runs from it: choose a new folder (Program Files is best)' }
    $kit = (Test-Path -LiteralPath (Join-Path $full 'kafka_sapi.dll')) -or (Test-Path -LiteralPath (Join-Path $full 'kit-version.txt')) -or
           (Test-Path -LiteralPath (Join-Path $full 'server\kafka_server.py')) -or (Test-Path -LiteralPath (Join-Path $full 'install\install.ps1'))
    if (-not $kit -and @(Get-ChildItem -LiteralPath $full -Force -ErrorAction SilentlyContinue).Count -gt 0) {
        return "has other things in it: choose a new or empty folder (for example $($full)\$DefaultInstallDirName)"
    }
    # A folder anyone could change may have links in it, made then: the installer (and icacls) would follow them.
    # Said, not removed (a player may have moved their models with one). venv\ is made again, never looked into.
    if (-not (Test-AdminOnlyAcl $full)) {
        $links = @(Get-LinksInside $full @('venv'))
        if ($links.Count -gt 0) {
            return "has links to other folders in it, which the installer would follow: remove them (what they point at stays) and run Install Kafka again: $(@($links | Select-Object -First 3) -join ', ')"
        }
    }
    return ''
}

function Test-AdminOnlyAcl([string]$Path) {
    # True when $Path already has the permissions Protect-InstallFolder gives: not inherited, owned by
    # administrators, and nobody but administrators and SYSTEM may change anything in it.
    try { $acl = Get-Acl -LiteralPath $Path } catch { return $false }
    if (-not $acl.AreAccessRulesProtected) { return $false }
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544') { return $false }
    # Generic write and all (0x40000000, 0x10000000) too: an inherit-only entry keeps them as they are
    $writes = [int][Security.AccessControl.FileSystemRights]'CreateFiles, AppendData, WriteExtendedAttributes, DeleteSubdirectoriesAndFiles, WriteAttributes, Delete, ChangePermissions, TakeOwnership' -bor 0x50000000
    foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -eq 'Allow' -and ([int]$rule.FileSystemRights -band $writes) -and
            $rule.IdentityReference.Value -notin @('S-1-5-18', 'S-1-5-32-544')) { return $false }
    }
    return $true
}

function New-AdminOnlyAcl {
    # Program Files' kind of permissions for a folder: not inherited, owned by administrators, changed only by
    # administrators and SYSTEM, read and run by users (what Test-AdminOnlyAcl checks).
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    $inherit = [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit'
    $none = [Security.AccessControl.PropagationFlags]::None
    foreach ($rule in @(@('S-1-5-18', 'FullControl'), @('S-1-5-32-544', 'FullControl'), @('S-1-5-32-545', 'ReadAndExecute'))) {
        $sid = New-Object Security.Principal.SecurityIdentifier $rule[0]
        $acl.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($sid, $rule[1], $inherit, $none, 'Allow')))
    }
    $acl.SetOwner((New-Object Security.Principal.SecurityIdentifier 'S-1-5-32-544'))
    return $acl
}

function Get-AdminDataFolder([string]$Folder) {
    # $true when the elevated installer may write a file in $Folder, a folder outside the install folder such as
    # C:\ProgramData\KafkaTTS: any user may make a folder in C:\ProgramData first, as a junction or link that turns
    # the write into one anywhere on the PC. Made with New-AdminOnlyAcl when it is not there; one already there
    # must have no link on the way and be owned by administrators or this account, and is then given those
    # permissions (any file in it the installer writes is removed first by the caller).
    $full = [IO.Path]::GetFullPath($Folder).TrimEnd('\')
    try {
        if (-not (Test-Path -LiteralPath $full)) { [void][IO.Directory]::CreateDirectory($full, (New-AdminOnlyAcl)) }
        if (-not (Test-NoReparsePoint $full) -or -not (Test-AdminOwned $full)) { return $false }
        if (-not (Test-AdminOnlyAcl $full)) { Set-Acl -LiteralPath $full -AclObject (New-AdminOnlyAcl) }
    } catch { return $false }
    return [bool]((Test-NoReparsePoint $full) -and (Test-AdminOnlyAcl $full))
}

# While Protect-InstallFolder has locked a folder and not yet dealt with what is in it, HKLM ($SettingsKey) has this value.
# When it stops part way (a file in use, the window closed), the next run then does all of it and does not take the
# locked folder for a safe one.
function Get-LockingName([string]$Folder) { return "Locking $($Folder.TrimEnd('\'))" }
function Test-LockUnfinished([string]$Folder) { return [bool](Get-RegValue $SettingsKey (Get-LockingName $Folder)) }
function Clear-LockUnfinished([string]$Folder) {
    # Throws when the value stays. With -LiteralPath the name is taken as it is: a folder's may hold [ and ]
    if (-not (Test-LockUnfinished $Folder)) { return }
    Remove-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $Folder)
    if (Test-LockUnfinished $Folder) { throw "could not clear '$(Get-LockingName $Folder)' in $SettingsKey" }
}

$CodeExtensions = @('.exe', '.dll', '.com', '.scr', '.ps1', '.psm1', '.psd1', '.ps1xml', '.cmd', '.bat', '.vbs', '.js', '.wsf', '.hta', '.lnk', '.py', '.pyw', '.pyc', '.pyd', '.pth')

function Protect-InstallFolder([string]$Folder) {
    # A folder of the user's choosing outside Program Files gets Program Files' kind of permissions: administrators
    # and SYSTEM may change it, users may only read and run it. Elsewhere a new folder inherits its drive's
    # permissions (often anyone may write a folder on D:\), and code planted there would run when the elevated
    # installer runs pip or the server. Program Files already has them. Makes the folder when it is not there, with
    # those permissions from the start. Returns '' (Program Files: left as it is), 'made', 'already' (it had them)
    # or 'changed' (it had not: what is in it may have been changed by anyone, so its venv\ goes and is made again, and
    # the voice engines added by hand stay but are turned off, Disable-AddedEngines). Throws for a folder
    # Get-InstallFolderProblem refuses.
    $full = [IO.Path]::GetFullPath($Folder).TrimEnd('\')
    $problem = Get-InstallFolderProblem $full
    if ($problem) { throw "$full $problem" }
    if (Test-InProgramFiles $full) {
        New-Item -ItemType Directory -Force -Path $full | Out-Null
        return ''
    }
    $acl = New-AdminOnlyAcl
    if (-not (Test-Path -LiteralPath $full)) {
        $parent = Split-Path $full -Parent
        if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
        [void][IO.Directory]::CreateDirectory($full, $acl)
        # Made by someone else in the meantime (CreateDirectory then leaves it as it is), or a link: refused
        if (-not (Test-AdminOwned $full) -or -not (Test-NoReparsePoint $full)) { throw "$full was made by another account while the installer ran: choose a new folder" }
        # (a value left for an earlier folder by this name says nothing about this one)
        if (Test-AdminOnlyAcl $full) { Clear-LockUnfinished $full; return 'made' }
    }
    if ((Test-AdminOnlyAcl $full) -and -not (Test-LockUnfinished $full)) { return 'already' }
    Confirm-Key $SettingsKey
    Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $full) -Value 1
    Set-Acl -LiteralPath $full -AclObject $acl
    # The venv anyone could change goes (rmdir does not follow a link in it), and a link made since
    # Get-InstallFolderProblem looked goes as a link: icacls /T below would follow it
    $venv = Join-Path $full 'venv'
    if (Test-Path -LiteralPath $venv) { Remove-KitTree $venv }
    foreach ($link in @(Get-LinksInside $full)) {
        Write-Warning "removing $($link): a link made while anyone could change the folder"
        if (Test-Path -LiteralPath $link -PathType Container) { [IO.Directory]::Delete($link, $false) } else { Remove-Item -LiteralPath $link -Force }
    }
    # What is in it already: owned by administrators (an owner may always change a file's permissions), then the
    # folder's permissions (an earlier install's files kept their own). /L: a link in it is changed, not followed.
    $icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
    Invoke-Quiet { & $icacls $full /setowner '*S-1-5-32-544' /T /C /L /Q } | Out-Null
    if (@(Get-ChildItem -LiteralPath $full -Force -ErrorAction SilentlyContinue).Count -gt 0) {
        Invoke-Quiet { & $icacls (Join-Path $full '*') /reset /T /C /L /Q } | Out-Null
    }
    # Nobody else can change anything now. A link made while icacls ran, or a folder that cannot be read: the next run
    # starts again (the value in HKLM stays)
    $late = @(Get-LinksInside $full)
    if ($late.Count) { throw "$($late[0]) was made, or could not be read, while the folder was being locked: run Install Kafka again" }
    # Code anyone could have put there goes, whatever its name: the kit's own is copied again. The bridge DLL stays until
    # then (WoW's voice), and so does what is the player's: models, lexicon edits, and voice engines, turned off below.
    $code = @(Get-ChildItem -LiteralPath $full -File -Force | Where-Object { $_.Extension -in $CodeExtensions -and $_.Name -ne 'kafka_sapi.dll' }) +
        @(Get-ChildItem -LiteralPath (Join-Path $full 'server') -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -notin 'lexicon.txt', 'lexicon.default.txt', 'engines' })
    foreach ($item in $code) { if ($item.PSIsContainer) { Remove-KitTree $item.FullName } else { Remove-Item -LiteralPath $item.FullName -Force } }
    $enginesOff = @(Disable-AddedEngines $full)
    if ($enginesOff.Count) {
        Write-Warning ("voice engines kept but turned off: $($enginesOff -join ', ') in $(Join-Path $full 'server\engines'). Other people or programs " +
                       "could change that folder, and a voice engine's code runs with the TTS server. To use one, look through its files, rename " +
                       "engine.json.off in it to engine.json (as administrator), then restart the TTS server.")
    }
    Clear-LockUnfinished $full
    return 'changed'
}

function Remove-KitShortcuts([string]$User) {
    # Every shortcut any kit made, by its name, in the Start menu and desktop folders; then the kit's Start menu
    # folder (Koaxia TTS, or Kafka voice of earlier kits) if nothing else is in it. Returns how many went.
    $removed = 0
    foreach ($folder in @(Get-KitShortcutFolders $User)) {
        foreach ($name in $KitShortcutNames) {
            $lnk = Join-Path $folder $name
            if ((Test-Path -LiteralPath $lnk -PathType Leaf) -and (Test-NoReparsePoint $lnk)) {
                Remove-Item -LiteralPath $lnk -Force -ErrorAction SilentlyContinue
                if (-not (Test-Path -LiteralPath $lnk)) { $removed++ }
            }
        }
        if ((@($StartMenuFolderName) + $LegacyStartMenuFolderNames) -contains (Split-Path $folder -Leaf) -and
            (Test-Path -LiteralPath $folder -PathType Container) -and
            (Test-NoReparsePoint $folder) -and
            @(Get-ChildItem -LiteralPath $folder -Force -ErrorAction SilentlyContinue).Count -eq 0) {
            Remove-Item -LiteralPath $folder -Force -ErrorAction SilentlyContinue
        }
    }
    return $removed
}

function Remove-KitTasks([string]$Note = ' (it is made again below)') {
    # The kit's two scheduled tasks by name, whatever their triggers and actions: stopped, then removed (the
    # install registers them again with today's definitions). Returns the folders their actions ran from.
    $from = @()
    foreach ($name in $TaskName, $TrayTaskName) {
        $task = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        if (-not $task) { continue }
        foreach ($a in @($task.Actions)) {
            if ($a.PSObject.Properties['WorkingDirectory'] -and $a.WorkingDirectory) { $from += "$($a.WorkingDirectory)".Trim('"') }
        }
        Stop-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue
        Write-Host "  removed the scheduled task '$name'$Note"
    }
    return @($from | Select-Object -Unique)
}

function Remove-KitVoiceRegistration {
    # The bridge's COM class and every voice token that names it, in both registry views: the token is made
    # fresh. A voice this kit's token had taken over (the voicepack's Kafka) is put back meanwhile, as uninstall
    # does, so the PC still has that voice if the install stops before it is made again.
    $classKeys = @("HKLM:\SOFTWARE\Classes\CLSID\$Clsid", "HKLM:\SOFTWARE\Classes\WOW6432Node\CLSID\$Clsid")
    foreach ($root in $VoicesTokens, 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Speech\Voices\Tokens') {
        foreach ($token in @(Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue)) {
            if ("$($token.GetValue('CLSID'))" -ne $Clsid) { continue }
            $path = "$root\$($token.PSChildName)"
            Remove-Item -LiteralPath $path -Recurse -Force -ErrorAction SilentlyContinue
            $backup = "$BackupRoot\Tokens\$($token.PSChildName)"
            if ($root -eq $VoicesTokens -and (Test-VoiceEngine $backup)) { Copy-RegistryKey -From $backup -To $path }
        }
    }
    foreach ($key in $classKeys) { Remove-Item -LiteralPath $key -Recurse -Force -ErrorAction SilentlyContinue }
}

function Test-KeptVenv([string]$Venv) {
    # A Python environment is kept (owner, 2026-12-14) when it is whole (.kafka-ok: every package went in), the
    # interpreter it was made from is still there (pyvenv.cfg's home), and its packages are this kit's pins
    # ($VenvPins), whichever kit made it: a fast update then reuses it instead of a 3 GB online rebuild. Its
    # processes were ended by command line already, so nothing of an earlier kit runs from it. A stale, half made
    # or broken one goes (get-kafka.ps1 gives that PC the full kit).
    if (-not (Test-Path -LiteralPath (Join-Path $Venv '.kafka-ok'))) { return $false }
    $cfg = Join-Path $Venv 'pyvenv.cfg'
    $python = Join-Path $Venv 'Scripts\python.exe'
    if (-not (Test-Path -LiteralPath $cfg) -or -not (Test-Path -LiteralPath $python)) { return $false }
    $line = @(Get-Content -LiteralPath $cfg -ErrorAction SilentlyContinue | Where-Object { "$_" -match '^\s*home\s*=' }) | Select-Object -First 1
    $home_ = "$line" -replace '^\s*home\s*=\s*', ''
    if (-not $home_ -or -not (Test-Path -LiteralPath (Join-Path $home_.Trim() 'python.exe'))) { return $false }
    $names = @($VenvPins.Keys)
    $said = "$(@(Invoke-Quiet { & $python -c $VenvPinsProbe @names }) | Select-Object -Last 1)"
    $have = @{}
    foreach ($pair in $said.Split(';')) {
        $kv = $pair.Split('=', 2)
        if ($kv.Count -eq 2) { $have[$kv[0].Trim()] = $kv[1].Trim() }
    }
    foreach ($name in $names) {
        if ($have[$name] -ne $VenvPins[$name]) {
            Write-Host "  the Python environment has $name $(if ($have[$name]) { $have[$name] } else { '(none)' }), this kit needs $($VenvPins[$name]): it is made again"
            return $false
        }
    }
    return $true
}

function Remove-KitTree([string]$Path) {
    # A folder and what is in it, without following a junction or link inside it (rmdir /s removes a junction
    # itself, never what it points at); a link in the folder's place is removed as a link.
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if (-not $item) { return }
    if (Test-LinkPath $item.FullName) { [IO.Directory]::Delete($item.FullName, $false); return }
    & (Join-Path $env:SystemRoot 'System32\cmd.exe') /d /c "rmdir /s /q `"$($item.FullName)`"" 2>&1 | Out-Null
    if (Test-Path -LiteralPath $Path) { throw "could not remove $Path (a file in it is in use?): close what uses it and run Install Kafka again" }
}

# Voice engines the player added by hand: one folder each in server\engines, with its engine.json, code, packages and
# often its weights (docs/ADD_AN_ENGINE.md). An install or update keeps all of them (owner, 2026-12-22). No kit puts an
# engine of its own there: the example the kits carry (server\engines\tone) stays in the kit, so a folder by that name
# is the player's copy.
$script:EnginesLeft = @()   # the ones Move-AddedEngines left in an earlier install folder, by path

function Get-AddedEngines([string]$InstallDir) {
    # Each folder in $InstallDir\server\engines: its Name, whether it is On (it has an engine.json) and whether it was
    # turned Off (Disable-AddedEngines). Never looks behind a link: an engine that is one has only its name, and
    # server\engines that is one gives nothing.
    $root = Join-Path $InstallDir 'server\engines'
    if (-not (Test-Path -LiteralPath $root -PathType Container) -or -not (Test-NoReparsePoint $root)) { return }
    foreach ($folder in @(Get-ChildItem -LiteralPath $root -Force -ErrorAction SilentlyContinue | Where-Object { $_.PSIsContainer })) {
        $link = Test-LinkPath $folder.FullName
        $on = -not $link -and (Test-Path -LiteralPath (Join-Path $folder.FullName 'engine.json') -PathType Leaf)
        $off = -not $link -and -not $on -and (Test-Path -LiteralPath (Join-Path $folder.FullName 'engine.json.off') -PathType Leaf)
        [pscustomobject]@{ Name = $folder.Name; On = $on; Off = $off }
    }
}


function Disable-AddedEngines([string]$InstallDir) {
    # Turns off every voice engine in a folder that users could change until now, and removes nothing: engine.json becomes
    # engine.json.off, and the TTS server skips a folder without engine.json. An engine's code runs with the server, so
    # someone looks at it first. Returns their names; throws when one cannot be turned off. Only once the folder is locked.
    foreach ($engine in @(Get-AddedEngines $InstallDir | Where-Object { $_.On })) {
        $manifest = Join-Path $InstallDir "server\engines\$($engine.Name)\engine.json"
        $to = "$manifest.off"
        for ($n = 2; Test-Path -LiteralPath $to; $n++) { $to = "$manifest.off$n" }
        try { [IO.File]::Move($manifest, $to) } catch {
            throw "could not turn off the voice engine in $(Split-Path $manifest) ($($_.Exception.Message)): close what uses it and run Install Kafka again"
        }
        $engine.Name
    }
}


function Get-AddedEnginesNote([string]$InstallDir) {
    # What became of the player's voice engines, for the end of the install ('' when there are none)
    $engines = @(Get-AddedEngines $InstallDir)
    $off = @($engines | Where-Object { $_.Off } | ForEach-Object { $_.Name })
    $kept = @($engines | Where-Object { -not $_.Off } | ForEach-Object { $_.Name })
    $parts = @()
    if ($kept.Count) { $parts += "kept $($kept -join ', ')" }
    if ($off.Count) { $parts += "kept but turned off: $($off -join ', ') (to use it, look through its files, then rename engine.json.off in it to engine.json)" }
    if ($script:EnginesLeft.Count) { $parts += "not moved: $($script:EnginesLeft -join ', ') (the log says why)" }
    return ($parts -join '; ')
}

function Remove-KitCode([string]$InstallDir) {
    # The code of earlier kits in the folder this install goes into, each only when it is the kit's (its own
    # files are in it): install\ (install.ps1 and common.ps1), server\ (kafka_server.py; all but lexicon.txt and
    # lexicon.default.txt, so edits are kept, and engines\, the voice engines added by hand, left as it is and not
    # looked into: one may hold a link), venv\ (pyvenv.cfg; only a half-made or broken one, see Test-KeptVenv), and
    # start-server.cmd (written again). Not models\, piper\, refs\, python\ or anything else. Never a drive's root.
    if (-not $InstallDir -or -not (Test-Path -LiteralPath $InstallDir -PathType Container)) { return }
    $full = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    if ("$full\" -eq [IO.Path]::GetPathRoot("$full\")) { throw "$InstallDir is a drive's root: install Koaxia TTS into a folder of its own (for example $($full)\$DefaultInstallDirName)" }
    $ours = @{
        'install' = @('install.ps1', 'common.ps1')
        'server'  = @('kafka_server.py')
        'venv'    = @('pyvenv.cfg')
    }
    # A venv\ is the kit's only beside the kit's own files (or with the kit's marker): pyvenv.cfg alone is any venv.
    $kitHere = Test-KitFolder $full
    foreach ($dir in 'install', 'venv', 'server') {
        $path = Join-Path $full $dir
        if (-not (Test-Path -LiteralPath $path -PathType Container)) { continue }
        if (-not (Test-NoReparsePoint $path)) { Write-Warning "leaving $($path): it is a link to another folder"; continue }
        $marks = @($ours[$dir] | Where-Object { Test-Path -LiteralPath (Join-Path $path $_) -PathType Leaf })
        if ($dir -eq 'venv' -and -not ($kitHere -or (Test-Path -LiteralPath (Join-Path $path '.kafka-ok')))) { $marks = @() }
        if ($marks.Count -eq 0) { Write-Warning "leaving $($path): it does not look like the kit's"; continue }
        if ($dir -eq 'venv' -and (Test-KeptVenv $path)) { Write-Host '  keeping the Python environment (complete; nothing runs from it now)'; continue }
        if ($dir -eq 'server') {
            foreach ($child in @(Get-ChildItem -LiteralPath $path -Force -ErrorAction SilentlyContinue)) {
                if ($child.Name -in 'lexicon.txt', 'lexicon.default.txt', 'engines') { continue }
                if ($child.PSIsContainer) { Remove-KitTree $child.FullName } else { Remove-Item -LiteralPath $child.FullName -Force -ErrorAction Stop }
            }
        } else {
            Remove-KitTree $path
        }
        Write-Host "  removed $path$(if ($dir -eq 'server') { ' (lexicon.txt kept)' })"
        if ($dir -eq 'server') {
            $engines = @(Get-AddedEngines $full | ForEach-Object { $_.Name })
            if ($engines.Count) { Write-Host "  keeping the voice engines added by hand: $($engines -join ', ') (server\engines)" }
        }
    }
    Remove-Item -LiteralPath (Join-Path $full 'start-server.cmd') -Force -ErrorAction SilentlyContinue
    # The app under the names of earlier kits (True Kafka TTS.exe; true_kafka_tts.exe, cargo's): no second copy of it.
    # The first one takes today's name when that is not there (Install-AppExe replaces it with the kit's, or keeps it
    # when a kit has no app); any other goes.
    if ($kitHere) {
        $appHere = Join-Path $full $AppExeName
        foreach ($name in $LegacyAppExeNames) {
            $old = Join-Path $full $name
            if (-not (Test-Path -LiteralPath $old -PathType Leaf)) { continue }
            if (-not (Test-Path -LiteralPath $appHere)) {
                Move-Item -LiteralPath $old -Destination $appHere -ErrorAction Stop
                Write-Host "  renamed $old to $AppExeName"
            } else {
                Remove-Item -LiteralPath $old -Force -ErrorAction Stop
                Write-Host "  removed $old (the app is $AppExeName now)"
            }
        }
    }
}

# ---- Koaxia TTS: the install folder moves (the rename, after Alpha 0.13.3) ------------------------------------------
# Earlier kits installed into Program Files\KafkaTTS; this one into Program Files\Koaxia TTS. An update moves the
# earlier install folder there, so that it keeps the voice models (every engine's), the voice engines added by hand,
# Piper, the reference clips, the kit's Python and a whole Python environment (no 3 GB rebuild) and server\lexicon.txt
# edits, and leaves no second copy. A folder the player chose (D:\Games\KafkaTTS) stays where it is. The registry keys,
# the tasks' names, the SAPI voice and %LOCALAPPDATA%\KafkaTTS keep their names.

function Get-DefaultInstallDir { return (Join-Path $env:ProgramFiles $DefaultInstallDirName) }
function Get-LegacyDefaultInstallDir { return (Join-Path $env:ProgramFiles $LegacyInstallDirName) }

function Test-KitFolder([string]$Folder) {
    # True when $Folder is an install of the kit: the bridge DLL, the installed version, or the server (in a server\
    # that is no link) is in it. Remove-KitCode and Move-EarlierKitFolder touch only such a folder.
    if (-not $Folder -or -not (Test-Path -LiteralPath $Folder -PathType Container)) { return $false }
    $kitServer = Join-Path $Folder 'server'
    return [bool]((Test-Path -LiteralPath (Join-Path $Folder 'kafka_sapi.dll')) -or (Test-Path -LiteralPath (Join-Path $Folder 'kit-version.txt')) -or
                  ((Test-Path -LiteralPath (Join-Path $kitServer 'kafka_server.py')) -and (Test-NoReparsePoint $kitServer)))
}

function Resolve-KitInstallDir([string]$Requested) {
    # The folder this install goes into, full and without a trailing backslash. -InstallDir always wins. Without
    # it: the folder the kit is installed in (HKLM InstallDir) when the player chose it; with none, or earlier kits'
    # default (Program Files\KafkaTTS, whatever its case), Program Files\Koaxia TTS.
    if ($Requested -and $Requested.Trim()) { return [IO.Path]::GetFullPath($Requested.Trim()).TrimEnd('\') }
    $new = Get-DefaultInstallDir
    $registered = "$(Get-RegValue $SettingsKey 'InstallDir')".Trim()
    if (-not $registered) { return $new }
    try { $full = [IO.Path]::GetFullPath($registered).TrimEnd('\') } catch { return $new }
    if ($full -ieq (Get-LegacyDefaultInstallDir).TrimEnd('\')) { return $new }
    return $full
}

function Get-EarlierKitFolders([string]$InstallDir) {
    # The folders an earlier install of the kit is in that this install moves into $InstallDir: the registered one
    # (HKLM InstallDir) and earlier kits' default (Program Files\KafkaTTS), each when it is there, is the kit's,
    # is not $InstallDir (nor inside it, nor around it) and is not a drive's root.
    $to = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    $found = @()
    foreach ($candidate in @("$(Get-RegValue $SettingsKey 'InstallDir')".Trim(), (Get-LegacyDefaultInstallDir))) {
        if (-not $candidate) { continue }
        try { $full = [IO.Path]::GetFullPath($candidate).TrimEnd('\') } catch { continue }
        if ("$full\" -eq [IO.Path]::GetPathRoot("$full\")) { continue }
        if ($full -ieq $to -or $to.StartsWith("$full\", 'OrdinalIgnoreCase') -or $full.StartsWith("$to\", 'OrdinalIgnoreCase')) { continue }
        if ($found -contains $full) { continue }
        if (-not (Test-KitFolder $full)) { continue }
        $found += $full
    }
    return $found   # callers take it with @()
}

function Update-MovedVenv([string]$Venv, [string]$From, [string]$To) {
    # A Python environment moved from $From to $To: pyvenv.cfg's home, executable and command lines that start with
    # $From (any case) are made to start with $To, so the kit's Python moved into python\ is found again and
    # Test-KeptVenv keeps the venv. A home outside $From (a Python installed on the PC) stays as it is.
    $cfg = Join-Path $Venv 'pyvenv.cfg'
    if (-not (Test-Path -LiteralPath $cfg -PathType Leaf)) { return $false }
    # A path that is $From or inside it: at the start of the value or after a space, then a backslash, a space or the end
    $inside = New-Object Text.RegularExpressions.Regex(('(?:^|(?<=\s))' + [regex]::Escape($From.TrimEnd('\')) + '(?=\\|\s|$)'),
        [Text.RegularExpressions.RegexOptions]::IgnoreCase)
    $newPrefix = $To.TrimEnd('\').Replace('$', '$$')   # a replacement pattern: $ is doubled
    $changed = $false
    $lines = @()
    foreach ($line in @(Get-Content -LiteralPath $cfg -ErrorAction Stop)) {
        $text = "$line"
        if ($text -match '^(\s*(?:home|executable|command)\s*=\s*)(.*)$') {
            $head = $Matches[1]; $value = $Matches[2]
            $first = $inside.Match($value)
            if ($first.Success -and $first.Index -eq 0) {
                # Every path in it inside $From (command names the venv's folder too)
                $text = $head + $inside.Replace($value, $newPrefix)
                $changed = $true
            }
        }
        $lines += $text
    }
    if (-not $changed) { return $false }
    [IO.File]::WriteAllText($cfg, (($lines -join "`r`n") + "`r`n"), (New-Object Text.UTF8Encoding($false)))
    return $true
}

function Copy-FolderWhole([string]$From, [string]$To) {
    # The folder $From copied to $To, on another drive, with everything in it, or it throws: the caller deletes $From next.
    # robocopy's exit code alone does not say so. One that is ended part way (Task Manager, the installer's window closed)
    # gives 1, as a finished copy does. So it runs twice, and only a second run that found nothing left to copy (0) counts.
    # /XJ: a junction made meanwhile is left out.
    $robocopy = Join-Path $env:SystemRoot 'System32\robocopy.exe'
    for ($run = 1; $run -le 2; $run++) {
        Invoke-Quiet { & $robocopy $From $To /E /XJ /COPY:DAT /R:1 /W:1 /NFL /NDL /NJH /NJS /NP } | Out-Null
        if ($LASTEXITCODE -lt 0 -or $LASTEXITCODE -ge 8) { throw "robocopy stopped (exit code $LASTEXITCODE): is the disk full?" }
    }
    if ($LASTEXITCODE -ne 0) { throw 'the copy was stopped part way' }
}

function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl) {
    # One file or folder of an earlier install into this one: renamed on the same drive (a link is moved as a link,
    # never followed), else copied whole beside its place, put there, and only then removed: a copy that stops part way
    # leaves the old one whole. One with a link in it stays. $ResetAcl: what moved takes the new folder's permissions.
    # $true when it moved; never throws.
    try {
        $parent = Split-Path $Target -Parent
        if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
        $isDir = Test-Path -LiteralPath $Item -PathType Container
        if ([IO.Path]::GetPathRoot($Item) -ieq [IO.Path]::GetPathRoot($Target)) {
            if ($isDir) { [IO.Directory]::Move($Item, $Target) } else { [IO.File]::Move($Item, $Target) }
        } elseif (Test-LinkPath $Item) {
            Write-Warning "not moving $($Item): it is a link to another folder, which cannot go to another drive (what it points at stays)"
            return $false
        } elseif ($isDir) {
            $links = @(Get-LinksInside $Item)
            if ($links.Count) { throw "it holds a link, which cannot go to another drive: $($links[0])" }
            $part = "$Target.copying"
            Remove-KitTree $part   # of a run that stopped
            try { Copy-FolderWhole $Item $part } catch { $why = $_.Exception.Message; try { Remove-KitTree $part } catch { }; throw $why }
            [IO.Directory]::Move($part, $Target)
            try { Remove-KitTree $Item } catch { }   # what is in use there stays until the old folder goes
        } else {
            Copy-Item -LiteralPath $Item -Destination $Target -Force
            Remove-Item -LiteralPath $Item -Force
        }
        if ($ResetAcl) {
            # From a folder users can change: a link made there while it moved goes as a link (never followed)
            $links = @()
            if (Test-LinkPath $Target) { $links += $Target } elseif ($isDir) { $links += @(Get-LinksInside $Target) }
            foreach ($link in @($links | Where-Object { $_ -and (Test-LinkPath $_) })) {
                Write-Warning "removing $($link): a link made while it moved"
                if (Test-Path -LiteralPath $link -PathType Container) { [IO.Directory]::Delete($link, $false) } else { Remove-Item -LiteralPath $link -Force }
            }
            Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\icacls.exe') $Target /reset /T /C /L /Q } | Out-Null
        }
        return $true
    } catch {
        Write-Warning "could not move $Item to $($Target): $($_.Exception.Message) (it stays where it is; the install carries on)"
        return $false
    }
}

function Get-LostWith([string]$Old, [string]$New) {
    # The first file or link in the folder $Old that $New, the same folder of this install, does not have by that path (or
    # has in another size, as when a copy stopped part way): it would be lost with $Old. A folder that cannot be read counts
    # too. '' when there is none. The kit's own Piper voice and reference clips do not count: every kit brings them.
    $todo = New-Object Collections.Generic.Stack[string]
    $todo.Push('')
    while ($todo.Count) {
        $at = $todo.Pop()
        $folder = if ($at) { Join-Path $Old $at } else { $Old }
        try { $entries = @(Get-ChildItem -LiteralPath $folder -Force -ErrorAction Stop) } catch { return $folder }
        foreach ($entry in $entries) {
            $rel = if ($at) { Join-Path $at $entry.Name } else { $entry.Name }
            $link = Test-LinkPath $entry.FullName
            if ($entry.PSIsContainer -and -not $link) { $todo.Push($rel); continue }
            if ($rel -match '^(en_US-kafka-medium\.onnx|kafka_ref_)') { continue }
            $here = Get-Item -LiteralPath (Join-Path $New $rel) -Force -ErrorAction SilentlyContinue
            if (-not $here) { return $entry.FullName }
            if (-not $link -and ($here.PSIsContainer -or $here.Length -ne $entry.Length)) { return $entry.FullName }
        }
    }
    return ''
}

function Test-LexiconLost([string]$From, [string]$To) {
    # Whether server\lexicon.txt in $From has edits that would be lost with it: it is not the lexicon of $To, nor the
    # unedited one of either kit
    $hash = { param($f) if (Test-Path -LiteralPath $f -PathType Leaf) { (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash } }
    $old = & $hash (Join-Path $From 'server\lexicon.txt')
    $known = @((Join-Path $From 'server\lexicon.default.txt'), (Join-Path $To 'server\lexicon.txt'), (Join-Path $To 'server\lexicon.default.txt') | ForEach-Object { & $hash $_ })
    return [bool]($old -and $known -notcontains $old)
}

function Test-KitItemLinked([string]$Path) {
    # True when $Path is a junction or link, or a folder with one inside (Get-LinksInside): moved out of a folder users
    # can change into the install folder, it would let a later copy as administrator write where it points.
    if (Test-LinkPath $Path) { return $true }
    if (-not (Test-Path -LiteralPath $Path -PathType Container)) { return $false }
    return (@(Get-LinksInside $Path).Count -gt 0)
}

# What an update keeps from an earlier install folder, when the new folder has none of its own (models\ model by
# model; the voice engines added by hand are Move-AddedEngines'). The bridge DLL too: the voice keeps working if the
# install stops before it is copied again.
$KitKeptItems = @('models', 'piper', 'refs', 'python', 'venv', 'kafka_sapi.dll', 'server\lexicon.txt', 'server\lexicon.default.txt')
# The folders and files an install of the kit has: anything else in an earlier install folder (a fine-tuned
# checkpoint, the player's own files) keeps that folder from being removed.
$KitFolderNames = @('models', 'piper', 'refs', 'python', 'venv', 'server', 'install', 'assets', 'app', 'wheels', '__pycache__')
$KitFileNames = @('kafka_sapi.dll', 'kit-version.txt', 'start-server.cmd', 'tutorial.html', 'kafka_tray.py')
$KitFileExtensions = @('.ps1', '.cmd', '.exe')   # the kit's scripts (every kit's), its app and its launchers

function Move-AddedEngines([string]$From, [string]$To, [bool]$Trusted) {
    # The voice engines added by hand in an earlier install folder ($From) into this install's ($To), one by one, each
    # with everything in it. One that cannot move stays whole where it is, and so does $From: when $To has one of the same
    # name (neither replaces the other), when it is in use, and when it is or holds a link and would have to be copied to
    # another drive. When users could change $From (not $Trusted) none is touched: an engine's code runs with the TTS
    # server, so the player looks at it and copies it over. Returns what moved and the paths of what did not.
    $result = [pscustomobject]@{ Moved = @(); NotMoved = @() }
    $old = Join-Path $From 'server\engines'
    $new = Join-Path $To 'server\engines'
    if (-not (Test-Path -LiteralPath $old)) { return $result }
    $direct = Test-NoReparsePoint $old
    if ($direct -and @(Get-ChildItem -LiteralPath $old -Force -ErrorAction Stop).Count -eq 0) { return $result }
    $why = ''
    if (-not $Trusted) {
        $why = "users could change that folder, and a voice engine's code runs with the TTS server. To use one, look through its files and copy its folder to $new (as administrator)"
    } elseif (-not $direct -or -not (Test-NoReparsePoint $new)) { $why = "it, or $new, is a link to another folder" }
    if ($why) {
        Write-Warning "not moving the voice engines in $($old): $why"
        $result.NotMoved = @($old)
        $script:EnginesLeft += $old
        return $result
    }
    $rename = [IO.Path]::GetPathRoot($old) -ieq [IO.Path]::GetPathRoot($new)
    foreach ($engine in @(Get-ChildItem -LiteralPath $old -Force -ErrorAction Stop)) {
        $target = Join-Path $new $engine.Name
        $moved = $false
        if (Test-Path -LiteralPath $target) {
            Write-Warning "not moving the voice engine $($engine.FullName): $new has one called $($engine.Name) already, and neither replaces the other"
        } elseif ($rename) {
            $moved = Move-KitItem $engine.FullName $target   # renamed, or left as it is
        } elseif (Test-KitItemLinked $engine.FullName) {
            Write-Warning "not moving the voice engine $($engine.FullName): it is, or holds, a link, which cannot go to another drive"
        } else {
            $moved = Copy-EngineToDrive $engine.FullName $target (Join-Path $To 'server\engines-copying')
        }
        if ($moved) { $result.Moved += "server\engines\$($engine.Name)" }
        else { $result.NotMoved += $engine.FullName; $script:EnginesLeft += $engine.FullName }
    }
    return $result
}

function Copy-EngineToDrive([string]$Item, [string]$Target, [string]$Part) {
    # One engine to another drive: copied whole into $Part (Remove-KitCode clears it after a stop), then put in its place,
    # and only then removed from the old one. So it is never half in each, and a copy that fails leaves the old one whole.
    $copy = Join-Path $Part (Split-Path $Item -Leaf)
    try {
        New-Item -ItemType Directory -Force -Path $Part, (Split-Path $Target) | Out-Null
        if (Test-Path -LiteralPath $Item -PathType Container) {
            Copy-FolderWhole $Item $copy
            [IO.Directory]::Move($copy, $Target)
        } else {
            Copy-Item -LiteralPath $Item -Destination $copy
            [IO.File]::Move($copy, $Target)
        }
    } catch {
        Write-Warning "could not copy the voice engine $Item to $($Target): $($_.Exception.Message) (it stays where it is)"
        return $false
    } finally {
        try { Remove-KitTree $Part } catch { }
    }
    try { Remove-KitTree $Item } catch { }   # what is in use there stays until the old folder goes
    return $true
}

function Write-EnginesOldPathNote([string]$From, [string]$To) {
    # An engine.json may give a full path into the folder that moved (its weights): said, never changed
    foreach ($engine in @(Get-AddedEngines $To | Where-Object { $_.On })) {
        $manifest = Join-Path $To "server\engines\$($engine.Name)\engine.json"
        $said = "$(Get-Content -LiteralPath $manifest -Raw -ErrorAction SilentlyContinue)".Replace('\\', '\').Replace('/', '\')
        if ($said.IndexOf("$From\", [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            Write-Warning "the voice engine $($engine.Name) names the folder that moved: in $manifest, change $From to $To"
        }
    }
}


function Move-EarlierKitFolder([string]$From, [string]$To) {
    # An earlier install folder ($From, the registered one or Program Files\KafkaTTS) into this install's ($To). Runs
    # in Remove-EarlierKits once nothing of an earlier kit runs, before Remove-KitCode. Only a folder that is the
    # kit's (Test-KitFolder) with no link on the way to it, into a folder the installer may install into.
    #  - $To not there: the whole folder is renamed (Program Files to Program Files on one drive; else as below).
    #  - $To there: what it lacks of $KitKeptItems moves, and the voice engines added by hand (Move-AddedEngines); then
    #    what is left of $From goes (Remove-KitTree, never following a link), unless something could not move or $From
    #    holds folders that are not the kit's.
    # The venv's pyvenv.cfg then names the new folder, and the voice's COM class points at the bridge DLL there, so
    # WoW's voice keeps working even if the install stops before step 5. Code (venv\, python\) moves only from a
    # folder users cannot change, and from any other folder nothing that is or holds a link moves (Test-KitItemLinked).
    # Says what moved, and never throws: what cannot move stays, and the install carries on into $To (the models are
    # copied or downloaded again). $true when something moved.
    try {
        $src = [IO.Path]::GetFullPath($From).TrimEnd('\')
        $dst = [IO.Path]::GetFullPath($To).TrimEnd('\')
    } catch { Write-Warning "not moving $From to $($To): $($_.Exception.Message)"; return $false }
    try {
        if (-not (Test-Path -LiteralPath $src -PathType Container)) { return $false }
        if ($src -ieq $dst -or $dst.StartsWith("$src\", 'OrdinalIgnoreCase') -or $src.StartsWith("$dst\", 'OrdinalIgnoreCase')) { return $false }
        if (-not (Test-KitFolder $src)) { Write-Warning "leaving $($src): it does not look like the kit's"; return $false }
        if (-not (Test-NoReparsePoint $src)) { Write-Warning "leaving $($src): it is, or is inside, a link to another folder"; return $false }
        $problem = Get-InstallFolderProblem $dst
        if ($problem) { Write-Warning "leaving $($src): the new folder $dst $problem"; return $false }
        # Program Files, or a folder with its permissions: nobody but administrators could change what runs from it
        $trusted = ((Test-InProgramFiles $src) -and (Test-AdminOwned $src)) -or ((Test-AdminOnlyAcl $src) -and -not (Test-LockUnfinished $src))
        Write-Host "  moving the earlier install $src to $dst (voice models, voice engines added by hand, Python and lexicon kept)"
        $whole = $false
        if (-not (Test-Path -LiteralPath $dst) -and $trusted -and (Test-InProgramFiles $src) -and (Test-InProgramFiles $dst) -and
            ([IO.Path]::GetPathRoot($src) -ieq [IO.Path]::GetPathRoot($dst))) {
            $parent = Split-Path $dst -Parent
            if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
            # A process just ended (the app's WebView2 helpers) can hold the folder for a moment: tried a few times
            $why = ''
            for ($try = 1; $try -le 5 -and -not $whole; $try++) {
                try { [IO.Directory]::Move($src, $dst); $whole = $true } catch { $why = $_.Exception.Message; Start-Sleep -Seconds 1 }
            }
            if ($whole) { Write-Host "  moved $src to $dst in one go" }
            else { Write-Host "  $src cannot move in one go ($why): moving what is kept, one by one" }
        }
        $moved = @()
        $notMoved = @()
        if (-not $whole) {
            # Made with Program Files' kind of permissions, or given them, before anything goes in (as install.ps1 would)
            [void](Protect-InstallFolder $dst)
            foreach ($rel in $KitKeptItems) {
                $item = Join-Path $src $rel
                $target = Join-Path $dst $rel
                if (-not (Test-Path -LiteralPath $item)) { continue }
                if (($rel -eq 'venv' -or $rel -eq 'python') -and -not $trusted) {
                    Write-Host "  not moving $item (users could change it there): it is made again"
                    continue
                }
                if ($rel -eq 'models' -and (Test-Path -LiteralPath $target -PathType Container) -and -not (Test-LinkPath $item)) {
                    foreach ($model in @(Get-ChildItem -LiteralPath $item -Force -ErrorAction SilentlyContinue)) {
                        $modelTarget = Join-Path $target $model.Name
                        if (Test-Path -LiteralPath $modelTarget) {   # the new folder has this one, unless a move stopped part way
                            $lost = if ($model.PSIsContainer) { Get-LostWith $model.FullName $modelTarget } else { '' }
                            if ($lost) { $notMoved += $lost }
                            continue
                        }
                        if (-not $trusted -and (Test-KitItemLinked $model.FullName)) {
                            Write-Warning "not moving $($model.FullName): it is, or holds, a link to another folder"
                            $notMoved += $model.FullName
                            continue
                        }
                        if (Move-KitItem $model.FullName $modelTarget -ResetAcl:(-not $trusted)) { $moved += "models\$($model.Name)" } else { $notMoved += $model.FullName }
                    }
                    continue
                }
                if (Test-Path -LiteralPath $target) {
                    # The new folder has its own. The player's in the old one (a clip, lexicon edits an earlier update could
                    # not move) keeps that folder; the kit's code does not
                    $lost = if ($rel -in 'piper', 'refs') { Get-LostWith $item $target }
                            elseif ($rel -eq 'server\lexicon.txt' -and (Test-LexiconLost $src $dst)) { $item }
                    if ($lost) { $notMoved += $lost }
                    continue
                }
                if (-not $trusted -and (Test-KitItemLinked $item)) {
                    Write-Warning "not moving $($item): it is, or holds, a link to another folder"
                    $notMoved += $item
                    continue
                }
                if (Move-KitItem $item $target -ResetAcl:(-not $trusted)) { $moved += $rel } else { $notMoved += $item }
            }
            $engines = Move-AddedEngines -From $src -To $dst -Trusted $trusted
            $moved += $engines.Moved
            $notMoved += $engines.NotMoved
            if ($moved.Count) { Write-Host "  moved $($moved -join ', ') from $src to $dst" }
            # What is left of the earlier install (its old code, the old exe, models the new folder has too) goes
            $others = @(Get-ChildItem -LiteralPath $src -Force -ErrorAction SilentlyContinue | Where-Object {
                if ($_.PSIsContainer) { $KitFolderNames -notcontains $_.Name }
                else { ($KitFileNames -notcontains $_.Name) -and ($KitFileExtensions -notcontains $_.Extension.ToLowerInvariant()) }
            } | ForEach-Object { $_.Name })
            if ($notMoved.Count) {
                Write-Warning "$src stays, with what did not move: $($notMoved -join ', '). Copy what you need from it before you delete it by hand."
            } elseif ($others.Count) {
                Write-Warning "$src stays: it holds things that are not the kit's ($($others -join ', ')). Delete it by hand if you no longer need it."
            } else {
                try { Remove-KitTree $src; Write-Host "  removed what was left of $src" } catch {
                    Write-Warning "could not remove what is left of $($src): $($_.Exception.Message). Delete it by hand once the install has finished."
                }
            }
        }
        if (-not $whole -and $moved.Count -eq 0) { return $false }
        # The venv names the folder it was made in, and the kit's Python it was made from (only a venv that moved)
        $venv = Join-Path $dst 'venv'
        try {
            if (($whole -or $moved -contains 'venv') -and (Update-MovedVenv $venv $src $dst)) { Write-Host "  the Python environment now names $dst (it is kept, not made again)" }
        } catch { Write-Warning "could not update $(Join-Path $venv 'pyvenv.cfg') ($($_.Exception.Message)): the Python environment may be made again" }
        Write-EnginesOldPathNote $src $dst
        # The voice's COM class at the bridge DLL in the new folder, now (install.ps1 step 5 writes it again)
        $inproc = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32"
        $dll = "$(Get-RegValue $inproc '')"
        if ($dll -and $dll.StartsWith("$src\", 'OrdinalIgnoreCase')) {
            $newDll = $dst + $dll.Substring($src.Length)
            if ((Test-Path -LiteralPath $newDll) -or -not (Test-Path -LiteralPath $dll)) {
                Set-ItemProperty -LiteralPath $inproc -Name '(default)' -Value $newDll
                Write-Host "  the voice's engine is now $newDll"
            }
        }
        # Where the kit is installed, now (install.ps1 step 5 writes it again)
        if (Test-Path -LiteralPath $SettingsKey) { Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $dst }
        return $true
    } catch {
        Write-Warning "moving $src to $dst stopped: $($_.Exception.Message) (what did not move stays there; the install carries on)"
        return $false
    }
}

function Remove-EarlierKits([string]$InstallDir, [string]$User, [string[]]$MoveFrom = @()) {
    # The clean reinstall's first half. Returns $true when the app was open (the installer opens it again at the
    # end). $MoveFrom: earlier install folders that move into $InstallDir (Get-EarlierKitFolders), once nothing of an
    # earlier kit runs.
    # 1. The app, asked to close (its exit event), then ended; the old tray and the server by command line.
    $appWasOpen = $false
    try { $appWasOpen = Stop-VoiceStudio } catch { }
    # 2. The tasks by name: nothing may start the old app or server while files go.
    $taskDirs = @(Remove-KitTasks)
    Stop-KafkaTray
    Stop-KafkaServer
    $left = @(@(Get-VoiceStudioProcesses) + @(Get-TrayProcesses) + @(Get-KafkaServerProcesses))
    if ($left.Count) {
        throw ("an earlier Koaxia TTS is still running ($(@($left | ForEach-Object { "$($_.Name) $($_.ProcessId)" }) -join ', ')) " +
               "and could not be ended: restart the PC, then run Install Kafka again.")
    }
    # 3. Shortcuts by name, the quit flag and the restarts record. (The voice's registration is made fresh in
    # install.ps1 step 5, Remove-KitVoiceRegistration, just before it is written again.)
    $shortcuts = Remove-KitShortcuts $User
    if ($shortcuts) { Write-Host "  removed $shortcuts shortcut(s) of earlier kits" }
    Clear-AppQuitFlag -User $User
    Clear-LoadTries -User $User
    # 4. Earlier install folders move into this one (Program Files\KafkaTTS to Program Files\Koaxia TTS), before
    # anything in it is removed: the voice models, voice engines added by hand, the Python environment and lexicon
    # edits come along.
    foreach ($from in @($MoveFrom | Where-Object { $_ })) { [void](Move-EarlierKitFolder -From $from -To $InstallDir) }
    # 5. Code in the install folder.
    Remove-KitCode $InstallDir
    $here = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    foreach ($d in $taskDirs) {
        $top = try { [IO.Path]::GetFullPath($d).TrimEnd('\') } catch { '' }
        if ($top -and (Test-Path -LiteralPath $top) -and $top -ne $here -and -not $top.StartsWith("$here\", 'OrdinalIgnoreCase')) {
            Write-Warning "an earlier kit ran from $($top): nothing runs it now, and its voice models stay there. Delete that folder by hand if you no longer need it."
        }
    }
    return $appWasOpen
}

# ---- One app: Koaxia TTS (helper-ui.ps1) with its tray icon --------------------------------------
# X hides the window to the tray; Quit in the tray menu ends the app and stops the server it started. Quit
# leaves app-quit.flag next to the logs: until the app is opened again (it removes the flag), a server started
# any other way exits at once (server/kafkatts/launch.py) and start-server.cmd does not try.

$AppQuitFlagName = 'app-quit.flag'          # server/kafkatts/launch.py QUIT_FLAG_NAME
$AppMutexName = 'Local\KafkaTTS-App'        # one app: a second start only shows the first one's window
$AppShowEventName = 'Local\KafkaTTS-App-Show'
$AppExitEventName = 'Local\KafkaTTS-App-Exit'   # the installer closes the app this way before replacing its files
$WowProcessNames = @('Wow', 'WowT', 'WowB', 'WowClassic', 'WowClassicT', 'WowClassicB')

function Test-WowRunning {
    return [bool](Get-Process -Name $WowProcessNames -ErrorAction SilentlyContinue)
}

function Get-AppQuitFlagPath([string]$User) {
    # The server's state folder (%LOCALAPPDATA%\KafkaTTS), the player's when the installer runs as someone else
    $base = $env:LOCALAPPDATA
    if ($User) {
        $userDir = Get-UserProfileDir $User
        if ($userDir) { $base = Join-Path $userDir 'AppData\Local' }
    }
    return (Join-Path (Join-Path $base 'KafkaTTS') $AppQuitFlagName)
}

function Set-AppQuitFlag {
    $path = Get-AppQuitFlagPath
    try {
        New-Item -ItemType Directory -Force -Path (Split-Path $path) | Out-Null
        [IO.File]::WriteAllText($path, "Koaxia TTS was quit at $((Get-Date).ToString('o')); opening it starts the voice again`r`n")
    } catch { }
}

function Clear-AppQuitFlag([string]$User) {
    foreach ($path in @((Get-AppQuitFlagPath), (Get-AppQuitFlagPath -User $User))) {
        if (Test-SafeUserPath $path) { Remove-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue }
    }
}

function Get-BasePythonw([string]$VenvPythonw) {
    # The interpreter a venv's Scripts\pythonw.exe starts (pyvenv.cfg's home), or $null. The venv's own one is a
    # launcher that waits for it: started directly, the server is one process in Task Manager, not two.
    if (-not $VenvPythonw) { return $null }
    $cfg = Join-Path (Split-Path (Split-Path $VenvPythonw -Parent) -Parent) 'pyvenv.cfg'
    if (-not (Test-Path -LiteralPath $cfg)) { return $null }
    foreach ($line in @(Get-Content -LiteralPath $cfg -ErrorAction SilentlyContinue)) {
        if ("$line" -match '^\s*home\s*=\s*(.+?)\s*$') {
            $exe = Join-Path $Matches[1] (Split-Path $VenvPythonw -Leaf)
            if (Test-Path -LiteralPath $exe) { return $exe }
        }
    }
    return $null
}

function Get-KafkaServerProcesses {
    return @(Get-CimInstance Win32_Process -Filter "Name LIKE 'python%'" -ErrorAction SilentlyContinue |
        Where-Object { "$($_.CommandLine)" -like '*kafka_server.py*' })
}

function Start-KafkaServerDirect([string]$TokenKey = 'SpokenPlayers_kafka') {
    # Starts the server as the signed-in user, now. On the base interpreter as the venv when the install says how
    # (install.ps1 writes ServerPythonw, ServerArgs and ServerDir), else the voice's StartCommand (start-server.cmd),
    # else the scheduled task. Says which: 'direct', 'command', 'task' or ''.
    Clear-AppQuitFlag
    Clear-LoadTries   # loads at once, without waiting after earlier failed tries
    $venvPythonw = Get-RegValue $SettingsKey 'ServerPythonw'
    $argLine = Get-RegValue $SettingsKey 'ServerArgs'
    $dir = Get-RegValue $SettingsKey 'ServerDir'
    if ($venvPythonw -and $argLine -and $dir -and (Test-Path -LiteralPath $venvPythonw)) {
        $base = Get-BasePythonw $venvPythonw
        $had = $env:__PYVENV_LAUNCHER__
        try {
            if ($base) { $env:__PYVENV_LAUNCHER__ = $venvPythonw }
            $exe = if ($base) { $base } else { $venvPythonw }
            Start-Process -FilePath $exe -ArgumentList $argLine -WorkingDirectory $dir -WindowStyle Hidden
            return 'direct'
        } catch {
        } finally {
            if ($had) { $env:__PYVENV_LAUNCHER__ = $had } else { Remove-Item Env:__PYVENV_LAUNCHER__ -ErrorAction SilentlyContinue }
        }
    }
    $hklm = [Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine, [Microsoft.Win32.RegistryView]::Registry64)
    $token = $hklm.OpenSubKey("SOFTWARE\Microsoft\Speech\Voices\Tokens\$TokenKey")
    $startCommand = if ($token) { $token.GetValue('StartCommand') } else { $null }
    if ($startCommand -match '^"([^"]+)"\s*(.*)$') {
        Start-Process -FilePath $Matches[1] -ArgumentList $Matches[2] -WindowStyle Hidden
        return 'command'
    }
    if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
        Start-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
        return 'task'
    }
    return ''
}
