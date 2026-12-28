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
# What a kept venv must have, exactly (Alpha 0.13.0's pins: tools/kit-inputs/requirements-lock.txt). get-kafka.ps1
# keeps its own copy for choosing a fast update; install/tests/test_clean_reinstall.py checks the three agree.
$VenvPins = [ordered]@{ 'torch' = '2.10.0+cu128'; 'torchaudio' = '2.10.0+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1+koaxia.1'; 'piper-tts' = '1.9.0'; 'qwen-tts-hf' = '0.1.1.post1+koaxia.1'; 'accelerate' = '1.12.0+koaxia.1' }
$VenvRetired = @('brotli', 'fastapi', 'gradio', 'gradio-client', 'groovy', 'hf-gradio', 'opentelemetry-api', 'orjson', 'pandas', 'pillow', 'pydub', 'pystray', 'python-dateutil', 'python-multipart', 'pytz', 'safehttpx', 'semantic-version', 'six', 'starlette', 'tomlkit', 'tzdata', 'uvicorn')
$PackagesProbe = 'import importlib.metadata as m; print('', ''.join(p + '' '' + m.version(p) for p in (''faster-qwen3-tts'', ''qwen-tts-hf'', ''transformers'', ''numpy'')))'

$ProjectName = 'Koaxia TTS'
$ProjectAuthor = 'TJX'
$ProjectGitHub = 'https://github.com/T-J-X/Koaxia-TTS'
# What repairs an install, in every tool's words. Most players never saw the kit: the one-line installer and the app's
# Download update run its installer themselves, and after a fast update there is no 'Install Kafka' on the PC.
$InstallAgain = "install Koaxia TTS again (Start menu > Koaxia TTS guide has the install command to paste into PowerShell; or run 'Install Kafka' in the kit)"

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
        '                       |-- [READY] Qwen3-TTS 1.7B GPU (~0.2 s)'
        '                       |-- [AMBER] Kafka Piper ONNX CPU (at once)'
        '                       +-- [RED]   Backup voice (a line wakes the server)'
        ''
        'GitHub: https://github.com/T-J-X/Koaxia-TTS'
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

function Test-Elevated {
    return ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Assert-Admin {
    if (-not (Test-Elevated)) { throw 'Run this as administrator: double-click "Install Kafka" and click Yes.' }
}

# ---- What a script that runs as administrator starts with -------------------------------------------------------------
# An elevated program still gets the environment variables the player's account set, and its %TEMP% is a folder that any
# program of the player's can change. install.ps1, installer-ui.ps1 and uninstall.ps1 call Protect-InstallerEnvironment
# first thing after Assert-Admin, and no other command before it.

function New-AdminFolder {
    # A new folder in C:\ProgramData that only administrators can change, under a name nobody can have made first.
    # Nothing here compiles C# (Add-Type): Protect-InstallerEnvironment makes TEMP with it.
    $path = Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) "KafkaTTS-$([Guid]::NewGuid().ToString('N'))"
    [void][IO.Directory]::CreateDirectory($path, (New-AdminOnlyAcl))
    if (-not (Test-AdminOnlyAcl $path)) { throw "$path could not be made a folder only administrators can change" }
    return $path
}

function Test-AdminFolder([string]$Path) {
    # True for a folder New-AdminFolder made: by its place and name, itself (not a link), and with its permissions.
    if (-not $Path) { return $false }
    try {
        return ((Split-Path $Path -Parent) -ieq [Environment]::GetFolderPath('CommonApplicationData') -and
            (Split-Path $Path -Leaf) -match '^KafkaTTS-[0-9a-f]{32}$' -and
            -not ([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint) -and (Test-AdminOnlyAcl $Path))
    } catch { return $false }
}

$script:InstallerTemp = ''

function Protect-InstallerEnvironment {
    # Windows' own folders come from Windows, not from variables; programs and PowerShell modules are looked for only in
    # Windows' folders; and TEMP is a new folder only administrators can change (PowerShell compiles C# there, setups and
    # Python unpack there). Nothing that uses Add-Type may run before this. The other variables stay as they are:
    # PowerShell keeps -ExecutionPolicy in one, and Python gets a short list of its own (Invoke-InstallerPython).
    $system = [Environment]::SystemDirectory
    $windows = [IO.Path]::GetDirectoryName($system)
    $set = [ordered]@{
        'PSModulePath' = "$system\WindowsPowerShell\v1.0\Modules"
        'PSModuleAnalysisCachePath' = 'nul'   # PowerShell's list of commands, a file it would write in the player's profile
        'SystemRoot' = $windows; 'windir' = $windows; 'SystemDrive' = [IO.Path]::GetPathRoot($windows).TrimEnd('\')
        'ComSpec' = "$system\cmd.exe"; 'PATHEXT' = '.COM;.EXE;.BAT;.CMD'; 'NoDefaultCurrentDirectoryInExePath' = '1'
        'PATH' = "$system;$windows;$system\Wbem;$system\WindowsPowerShell\v1.0"
    }
    foreach ($name in @($set.Keys)) { [Environment]::SetEnvironmentVariable($name, $set[$name]) }
    # Then the two folders for all users as HKLM has them, and the others: GetFolderPath may expand these variables
    foreach ($name in 'ProgramData', 'Public') {
        $path = "$(Get-RegValue 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList' $name)"
        if ($path -match '^[A-Za-z]:\\') { [Environment]::SetEnvironmentVariable($name, $path) }
    }
    $folders = @{
        'ProgramFiles' = 'ProgramFiles'; 'ProgramW6432' = 'ProgramFiles'; 'ProgramFiles(x86)' = 'ProgramFilesX86'
        'CommonProgramFiles' = 'CommonProgramFiles'; 'CommonProgramW6432' = 'CommonProgramFiles'; 'CommonProgramFiles(x86)' = 'CommonProgramFilesX86'
        'ProgramData' = 'CommonApplicationData'; 'ALLUSERSPROFILE' = 'CommonApplicationData'
    }
    foreach ($name in @($folders.Keys)) { [Environment]::SetEnvironmentVariable($name, [Environment]::GetFolderPath($folders[$name])) }
    # What makes .NET load another library into the PowerShell and the setups this starts, and the kit's own switches for
    # screenshots and tests
    foreach ($name in @([Environment]::GetEnvironmentVariables().Keys)) {
        if ($name -match '^(COR_|CORECLR_|COMPLUS_|DOTNET_|__COMPAT_LAYER|KAFKA_UI_|KAFKA_TTS_)') { [Environment]::SetEnvironmentVariable($name, $null) }
    }
    # install.ps1, started by the installer window, has the window's folder already
    if (-not (Test-AdminFolder $env:TEMP)) {
        $script:InstallerTemp = New-AdminFolder
        $env:TEMP = $script:InstallerTemp
    }
    $env:TMP = $env:TEMP
    # Folders of runs that could not remove theirs (the window was closed)
    foreach ($old in @(Get-ChildItem -LiteralPath $env:ProgramData -Filter 'KafkaTTS-*' -Force -ErrorAction SilentlyContinue)) {
        if ($old.LastWriteTimeUtc -lt [DateTime]::UtcNow.AddDays(-2) -and (Test-AdminFolder $old.FullName)) { try { Remove-KitTree $old.FullName } catch { } }
    }
}

function Remove-InstallerTemp {
    # At the end of the script that made it (not of one it started). Its console may stay open: TEMP is then Windows' own
    if (-not $script:InstallerTemp) { return }
    try { Remove-KitTree $script:InstallerTemp } catch { }
    $script:InstallerTemp = ''
    $env:TEMP = $env:TMP = Join-Path $env:SystemRoot 'Temp'
}

function Start-Program([string]$Exe, [string]$Arguments = '', [string]$WorkingDirectory = '', [switch]$Hidden) {
    # Starts a program by its full path and returns its process. Start-Process would ask the shell how to open an .exe, and
    # the player's own settings answer that, for an administrator too.
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $Exe
    $psi.Arguments = $Arguments
    $psi.WorkingDirectory = if ($WorkingDirectory) { $WorkingDirectory } else { [Environment]::SystemDirectory }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = [bool]$Hidden
    return [Diagnostics.Process]::Start($psi)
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

function Set-AdminOwner([string]$Folder) {
    # What the installer has just made in the install folder belongs to the administrators group, so that the next update
    # trusts it. Windows sees to that for an administrator's files, unless a policy of the PC gives them to the account.
    $files = @(Get-ChildItem -LiteralPath $Folder -File -Force | Select-Object -First 1 | ForEach-Object { $_.FullName })
    if (@(@($Folder) + $files | Where-Object { -not (Test-LockedPath $_) }).Count -eq 0) { return }
    $icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
    Invoke-Quiet { & $icacls $Folder /setowner '*S-1-5-32-544' /T /C /L /Q } | Out-Null
    Invoke-Quiet { & $icacls $Folder /reset /T /C /L /Q } | Out-Null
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
    if (-not (Test-Path -LiteralPath $config)) { return $null }
    try { return (Get-Content -LiteralPath $config -Raw | ConvertFrom-Json).tts_model_type } catch { return $null }
}

# Why a folder is not a usable checkpoint, or $null when it is.
function Test-Checkpoint([string]$Folder, [string]$Speaker) {
    $config = Join-Path $Folder 'config.json'
    if (-not (Test-Path -LiteralPath $config)) { return 'no config.json' }
    if (-not (Get-ChildItem -LiteralPath $Folder -Filter '*.safetensors' -ErrorAction SilentlyContinue)) { return 'no *.safetensors weights' }
    if (-not (Test-Path -LiteralPath (Join-Path $Folder 'speech_tokenizer\config.json'))) { return 'no speech_tokenizer\ folder' }
    try { $json = Get-Content -LiteralPath $config -Raw | ConvertFrom-Json } catch { return "config.json does not parse: $_" }
    try {   # (another kind of model has none of these)
        if ($json.tts_model_type -eq 'base') { return $null }  # clones the reference clip
        if ($json.tts_model_type -ne 'custom_voice') { return "it is a '$($json.tts_model_type)' model, not base or custom_voice" }
        $speakers = @($json.talker_config.spk_id.PSObject.Properties.Name)
    } catch { return "config.json is not a Qwen3-TTS model's: $($_.Exception.Message)" }
    if ($speakers -notcontains $Speaker.ToLower()) { return "no speaker '$Speaker' (it has: $($speakers -join ', '))" }
    return $null
}

function Test-KitWheels([string]$Kit) {
    return (@(Get-ChildItem -LiteralPath (Join-Path $Kit 'wheels') -Filter 'torch-*.whl' -ErrorAction SilentlyContinue).Count -gt 0)
}

function Test-SmallKit([string]$Kit) {
    # Whether $Kit is the small update (KafkaTTS_update.zip, made by kit.yml): a kit's version, and no Python packages in it
    return [bool]((Test-Path -LiteralPath (Join-Path $Kit 'kit-version.txt')) -and -not (Test-Path -LiteralPath (Join-Path $Kit 'kit-manifest.txt')) -and
        -not (Test-KitWheels $Kit))
}

# The bridge DLL: a kit's prebuilt one (install.ps1 checks it against its SHA-256), or in a checkout of the repository
# the newest of that and the ones built there. It is not built here: this runs as administrator, and cargo is in the
# player's profile.
function Find-BridgeDll([string]$Kit) {
    $built = 'bridge\target\x86_64-pc-windows-msvc\release\kafka_sapi.dll', 'bridge\target\release\kafka_sapi.dll',
        'bridge\target\x86_64-pc-windows-gnu\release\kafka_sapi.dll'
    if (Test-Path -LiteralPath (Join-Path $Kit 'kit-version.txt')) { $built = @() }
    $candidates = @(@('bridge\dist\kafka_sapi.dll') + $built | ForEach-Object { Join-Path $Kit $_ } | Where-Object { Test-Path -LiteralPath $_ })
    if ($candidates.Count -eq 0) { throw "no kafka_sapi.dll in $Kit\bridge\dist (in a checkout of the repository, run 'cargo build --release' in bridge\ first)" }
    return ($candidates | ForEach-Object { Get-Item -LiteralPath $_ } | Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
}

# Runs Python as administrator ($Exe passed Test-TrustedPython), isolated: -I leaves out the current folder, the PYTHON*
# variables and the player's own packages. It starts in System32 and gets only the variables in $keep and those set
# here, because pip, PyTorch, OpenSSL and Hugging Face read others of their own (python.rs hardened() does the same).
# A statement: its output is Python's, and $LASTEXITCODE its exit code.
function Invoke-InstallerPython([string]$Exe, [string[]]$Arguments) {
    $keep = 'SystemRoot', 'windir', 'SystemDrive', 'PATH', 'PATHEXT', 'TEMP', 'TMP', 'ProgramData', 'ALLUSERSPROFILE', 'ProgramFiles', 'ProgramFiles(x86)',
        'ProgramW6432', 'CommonProgramFiles', 'CommonProgramFiles(x86)', 'CommonProgramW6432', 'OS', 'NUMBER_OF_PROCESSORS', 'PROCESSOR_ARCHITECTURE',
        'HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY', 'NO_PROXY'
    $set = @{
        'USERPROFILE' = $env:TEMP; 'APPDATA' = $env:TEMP; 'LOCALAPPDATA' = $env:TEMP   # where PyTorch and pip would look for the player's
        'PIP_CONFIG_FILE' = 'nul'; 'PIP_NO_CACHE_DIR' = '1'; 'PIP_DISABLE_PIP_VERSION_CHECK' = '1'   # 'nul': no pip.ini, C:\ProgramData's neither
        'PYTHONNOUSERSITE' = '1'; 'PYTHONIOENCODING' = 'utf-8'; 'HF_HOME' = "$env:TEMP\hf"; 'XDG_CACHE_HOME' = $env:TEMP
        # Python's platform module asks a shell for Windows' version (pip and PyTorch both use it), and cmd would first run what
        # the player's registry tells it to. There is no such program, so platform asks Windows itself
        'ComSpec' = "$([Environment]::SystemDirectory)\no-shell.exe"
    }
    $had = [Environment]::GetEnvironmentVariables()
    Push-Location -LiteralPath ([Environment]::SystemDirectory)
    try {
        foreach ($name in @($had.Keys)) { if ($keep -notcontains $name) { [Environment]::SetEnvironmentVariable($name, $null) } }
        foreach ($name in @($set.Keys)) { [Environment]::SetEnvironmentVariable($name, $set[$name]) }
        & $Exe -I @Arguments
    } finally {
        foreach ($name in @($set.Keys)) { [Environment]::SetEnvironmentVariable($name, $null) }
        foreach ($name in @($had.Keys)) { [Environment]::SetEnvironmentVariable($name, "$($had[$name])") }
        Pop-Location
    }
}

# A Python 3.10-3.13 (PyTorch's CUDA builds support those) that only administrators can change; python.org's 3.12 is
# offered when $AllowInstall. It runs as administrator, so it is looked for only where installs for every user are:
# HKLM's PythonCore keys (python.org writes them) and Program Files. Not the py launcher, PATH, HKCU or the player's
# profile, which any program of the player's can change, nor winget, which is an alias in that profile.
function Find-Python([switch]$AllowInstall) {
    $versions = '3.12', '3.13', '3.11', '3.10'
    $found = @()
    foreach ($root in 'HKLM:\SOFTWARE\Python\PythonCore', 'HKLM:\SOFTWARE\WOW6432Node\Python\PythonCore') {
        foreach ($v in $versions) {
            $exe = "$(Get-RegValue "$root\$v\InstallPath" 'ExecutablePath')"
            $dir = "$(Get-RegValue "$root\$v\InstallPath" '')"   # '' is the key's default value
            if (-not $exe -and $dir) { $exe = $dir.TrimEnd('\') + '\python.exe' }
            if ($exe) { $found += $exe }
        }
    }
    foreach ($v in $versions) { $found += "$env:ProgramFiles\Python$($v.Replace('.', ''))\python.exe" }
    $refused = @()
    foreach ($exe in @($found | Select-Object -Unique)) {
        if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { continue }
        if (-not (Test-TrustedPython $exe)) { $refused += $exe; continue }
        $version = "$(Invoke-Quiet { Invoke-InstallerPython $exe @('-c', $PythonProbe) } | Select-Object -Last 1)"
        if ($LASTEXITCODE -eq 0 -and $version.Trim()) { return $exe }
    }
    if ($refused.Count) {
        Write-Warning "not using $($refused -join ', '): programs without administrator rights could change it, and the installer runs it as administrator"
    }
    $manual = "Install Python 3.12 for all users: python.org/downloads/windows, 'Python 3.12.10 Windows installer (64-bit)', " +
              "Customize installation, Next, tick 'Install Python 3.12 for all users'. Then run Install Kafka again."
    if (-not $AllowInstall) { throw "No Python 3.10-3.13 installed for all users was found. $manual" }
    $answer = Read-Host '  No Python 3.10-3.13 installed for all users was found. Install Python 3.12 now? (y/n)'
    if ($answer -notmatch '^[yY]') { throw "Python is needed for the server. $manual" }
    # python.org's own installer. 3.12.10 is the last 3.12 with a Windows installer.
    try {
        $code = Invoke-Setup 'https://www.python.org/ftp/python/3.12.10/python-3.12.10-amd64.exe' 'python-3.12.10-amd64.exe' 'Python Software Foundation' `
            '/quiet InstallAllUsers=1 PrependPath=1 Include_launcher=1 Include_test=0'
    } catch { throw "Installing Python failed ($($_.Exception.Message)). $manual" }
    if ($code -ne 0 -and $code -ne 3010) { throw "Python's installer failed (exit code $code). $manual" }
    $exe = "$env:ProgramFiles\Python312\python.exe"
    if (-not (Test-TrustedPython $exe)) { throw "Python's installer finished, but $exe is not there or not an administrator's. $manual" }
    return $exe
}

# Whether a venv was made from this Python (pyvenv.cfg's home is its folder) and still runs. The caller has checked that
# only administrators can change it (Test-TrustedVenv).
function Test-VenvBase([string]$Venv, [string]$Python) {
    $home_ = Get-VenvHome $Venv
    $want = Split-Path ([IO.Path]::GetFullPath($Python)) -Parent
    if (-not $home_ -or ($home_.TrimEnd('\') -ne $want.TrimEnd('\'))) { return $false }
    Invoke-Quiet { Invoke-InstallerPython (Join-Path $Venv 'Scripts\python.exe') @('-c', 'import sys') } | Out-Null
    return ($LASTEXITCODE -eq 0)
}

function Get-PublisherProblem([string]$File, [string]$Publisher) {
    # Why $File is not a setup by $Publisher that this PC trusts, or ''. The name is the certificate's organisation,
    # read as a field of its own: a name such as CN="x, O=Microsoft Corporation, y" does not pass.
    $sig = Get-AuthenticodeSignature -LiteralPath $File
    if ("$($sig.Status)" -ne 'Valid' -or -not $sig.SignerCertificate) { return "is not signed by $Publisher ($($sig.Status))" }
    if ($sig.SignerCertificate.Subject -match '[\x00-\x1F]') { return "is not signed by $Publisher (its name has a line break in it)" }
    $fields = @($sig.SignerCertificate.SubjectName.Format($true) -split "`r?`n" | ForEach-Object { ($_ -replace '^\s*([\w.]+)\s*=\s*', '$1=').Trim() })
    if ($fields -cnotcontains "O=$Publisher") { return "is not signed by $Publisher ($($sig.SignerCertificate.Subject))" }
    # Valid counts the roots this Windows account trusts too, and any program of the player's can add one. The certificate
    # must lead to a root the PC trusts for every account; a chain that ends anywhere else does not count.
    $chain = New-Object Security.Cryptography.X509Certificates.X509Chain
    try {
        try {
            $inFile = New-Object Security.Cryptography.X509Certificates.X509Certificate2Collection
            $inFile.Import($File)
            $chain.ChainPolicy.ExtraStore.AddRange($inFile)
        } catch { }
        $chain.ChainPolicy.RevocationMode = [Security.Cryptography.X509Certificates.X509RevocationMode]::NoCheck
        # (a certificate that has expired since it signed is fine: Valid above says that it was good then)
        $chain.ChainPolicy.VerificationFlags = 'IgnoreNotTimeValid, IgnoreNotTimeNested, IgnoreCtlNotTimeValid'
        # Build is false when a signature in the chain is wrong: a certificate can carry the name of one of the PC's roots
        $whole = $chain.Build($sig.SignerCertificate)
        $last = @($chain.ChainElements | ForEach-Object { $_.Certificate })[-1]
        foreach ($store in 'Root', 'AuthRoot') { if ($whole -and (Test-Path -LiteralPath "Cert:\LocalMachine\$store\$($last.Thumbprint)")) { return '' } }
        return "is signed in the name of $Publisher, but not under a certificate this PC trusts for every account ($($last.Subject))"
    } finally { $chain.Reset() }
}

function Invoke-SignedSetup([string]$Path, [string]$Publisher, [string]$Arguments) {
    # Runs the setup $Path as administrator and returns its exit code; throws when it is not signed by $Publisher. It is
    # held open, readable but not writable, from the check until it has run: what runs is what was checked.
    $hold = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::Read)
    try {
        $why = Get-PublisherProblem $Path $Publisher
        if ($why) { throw "$(Split-Path $Path -Leaf) $why" }
        $run = Start-Program $Path $Arguments (Split-Path $Path -Parent)
        $run.WaitForExit()
        return $run.ExitCode
    } finally { $hold.Dispose() }
}

function Invoke-Setup([string]$Source, [string]$Name, [string]$Publisher, [string]$Arguments) {
    # A setup from its https address, or the kit's copy of it, run from a new folder of its own that only administrators
    # can change: no other program can put a file in its place or a DLL beside it. Returns its exit code, or throws.
    $dir = New-AdminFolder
    try {
        $file = Join-Path $dir $Name
        if ($Source -match '^https://') {
            Write-Host "  downloading $Source"
            $ProgressPreference = 'SilentlyContinue'   # its progress bar makes a download many times slower in 5.1
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            Invoke-WebRequest -Uri $Source -OutFile $file -UseBasicParsing -TimeoutSec 600
        } else {
            if (Test-LinkPath $Source) { throw "$Source is a link" }   # (a folder on the way may be: the copy is what is checked)
            [IO.File]::Copy($Source, $file)
        }
        for ($try = 1; $true; $try++) {
            $code = Invoke-SignedSetup $file $Publisher $Arguments
            if ($code -ne 1618 -or $try -ge 5) { return $code }   # 1618: another installer (Windows Update) is busy
            Write-Host "  another installation is running: waiting 30 s"
            Start-Sleep -Seconds 30
        }
    } finally { try { Remove-KitTree $dir } catch { } }
}

# PyTorch on Windows needs the Microsoft Visual C++ 2015-2022 runtime. A full kit carries its
# installer (vcredist\vc_redist.x64.exe); otherwise it is downloaded.
function Install-VCRuntime([string]$Kit) {
    $sys = Join-Path $env:SystemRoot 'System32'
    $setup = Join-Path $Kit 'vcredist\vc_redist.x64.exe'
    # The kit's copy always runs: an older runtime left by an old game can stop PyTorch loading.
    if (-not (Test-Path -LiteralPath $setup)) {
        if ((Test-Path -LiteralPath "$sys\msvcp140.dll") -and (Test-Path -LiteralPath "$sys\vcruntime140_1.dll")) { return }
        $setup = 'https://aka.ms/vs/17/release/vc_redist.x64.exe'
    }
    Write-Host "  installing the Microsoft Visual C++ runtime (PyTorch needs it)"
    try { $code = Invoke-Setup $setup 'vc_redist.x64.exe' 'Microsoft Corporation' '/install /quiet /norestart' } catch {
        Write-Warning "could not install the Visual C++ runtime ($($_.Exception.Message)); if PyTorch fails to load, install 'vc_redist.x64.exe' from Microsoft"
        return
    }
    if ($code -in 3010, 1641) { $script:RestartNeeded = $true }
    elseif ($code -notin 0, 1638) { Write-Warning "the Visual C++ runtime installer returned $code" }
}

function Stop-KafkaServer {
    if (Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue) {
        Stop-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
    }
    foreach ($p in @(Get-KafkaServerProcesses)) {
        # Stopping the task ends the server a moment later: it may be gone by now ("Not found"), which is fine.
        try { Invoke-CimMethod -InputObject $p -MethodName Terminate -ErrorAction Stop | Out-Null } catch { }
    }
    # Until it has exited it holds the venv's DLLs (and the app's exe), which a reinstall replaces.
    for ($i = 0; $i -lt 30 -and @(Get-KafkaServerProcesses).Count -gt 0; $i++) { Start-Sleep -Milliseconds 500 }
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
    Write-Whole $Path (($lines -join "`r`n") + "`r`n") $oem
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
        [void](Remove-UserFile (Join-Path $d 'restarts.txt'))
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
    $again = "${InstallAgain}: it signs and registers the voice again"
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
# A kit is tagged kit-v0.12.0 on GitHub and reads "Alpha 0.12.0"; kit-v0.100.0 reads "Beta 0.1.0". The first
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
    # 'Alpha 0.12.0', 'Beta 0.1.0' for kit-v0.100.0 (docs/VERSIONING.md), just '1.2.0' from 1.0.0 on; '' when the tag has no version.
    $v = Get-KitVersion $Tag
    if ($v -eq (New-Object Version 0, 0, 0)) { return '' }
    $num = "$($v.Major).$($v.Minor).$($v.Build)"
    if ($v.Major -eq 0 -and $v.Minor -ge 100 -and $v.Minor % 100 -eq 0) { return "Beta 0.$($v.Minor / 100).$($v.Build)" }
    if ($v.Major -eq 0) { return "Alpha $num" }
    return $num
}

function Get-InstalledKitTag([string[]]$Folders) {
    # What is installed: the install folder's kit-version.txt (install.ps1 writes it once WoW can use the voice),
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
# Every Start menu and desktop shortcut any kit made, by name (kit-v1 to today): removed before a clean install. On a desktop a
# kit only ever made $KitDesktopNames: any other one there is the player's own copy, and an update leaves it (Update-DesktopShortcuts).
$KitShortcutNames = @('Koaxia TTS.lnk', 'Koaxia TTS guide.lnk', 'True Kafka TTS.lnk', 'True Kafka Voice Studio.lnk',
    'Kafka voice tray.lnk', 'Kafka voice guide.lnk', 'Test Kafka Voice.lnk', 'Kafka Doctor.lnk')
$KitDesktopNames = @('Test Kafka Voice.lnk', 'Kafka Doctor.lnk')
# The Evergreen WebView2 Runtime, which the app's window needs (built into Windows 11; most Windows 10 PCs have it).
$WebView2ClientId = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
$WebView2Bootstrapper = 'https://go.microsoft.com/fwlink/p/?LinkId=2124703'

# The app's exe when it is not the app: the TTS server in Rust and what speaks for it, and the exe's own installer. Its first
# argument says so, as in its main: the app speaks test lines too, and those may hold any word.
$AppServerModes = '^\s*("[^"]*"|[^"\s]\S*)\s+--(server|voice-worker|backup-voice)(\s|$)'
$AppOtherModes = '^\s*("[^"]*"|[^"\s]\S*)\s+--(server|voice-worker|backup-voice|install|uninstall|install-step)(\s|$)'

function Get-VoiceStudioProcesses {
    # The app: Koaxia TTS.exe by its program's name (its speak mode too, but not when it runs as the server or the
    # installer), and helper-ui.ps1 under Windows PowerShell or pwsh.
    return @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object {
            $_.ProcessId -ne $PID -and (
                ($AppImageNames -contains "$($_.Name)" -and "$($_.CommandLine)" -notmatch $AppOtherModes) -or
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
    # As the signed-in user, never as administrator (Open-AsUser): the Start menu entry when there is one, else the exe
    # from the install folder: the first of the folders given that has it, by today's name or an earlier kit's (an
    # install that stopped before it moved).
    # $true when there was one to open, $false when there is none (a kit without the app, an install that stopped half
    # way). A caller that does not ask takes it with [void]: left alone it is printed, into the install's log too.
    $open = @(Join-Path (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName) $AppShortcutName)
    foreach ($dir in @($InstallDir | Where-Object { $_ })) {
        foreach ($name in @($AppExeName) + $LegacyAppExeNames) { $open += Join-Path $dir $name }
    }
    $first = @($open | Where-Object { Test-Path -LiteralPath $_ }) | Select-Object -First 1
    if (-not $first) { return $false }
    Open-AsUser $first
    return $true
}

# ---- One window in front at the end (docs/R3_INSTALLER.md) -----------------------------------------------------------
# Windows lets a program take the foreground only when the one that has it says so. The installer's window has it at the
# end of an install: it says so, opens the app and goes once the app's window is there. A game in front keeps its place.

$script:FrontCalls = $null
function Initialize-FrontCalls {
    # The process that owns the foreground must grant it. WPF has no public API for that grant.
    # Bind exactly these three calls in memory, using Windows' own user32 and no kit DLL or compiler.
    if ($null -ne $script:FrontCalls) { return [bool]$script:FrontCalls }
    try {
        if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) { return $false }
        $user32 = [IO.Path]::Combine([Environment]::SystemDirectory, 'user32.dll')
        $name = [Reflection.AssemblyName]::new('KoaxiaInstallerForeground')
        $run = [Reflection.Emit.AssemblyBuilderAccess]::Run
        $assembly = if ($PSVersionTable.PSVersion.Major -eq 5) {
            [AppDomain]::CurrentDomain.DefineDynamicAssembly($name, $run)
        } else {
            [Reflection.Emit.AssemblyBuilder]::DefineDynamicAssembly($name, $run)
        }
        $module = $assembly.DefineDynamicModule('Foreground')
        $api = $module.DefineType('WindowOwner', [Reflection.TypeAttributes]'Public, Abstract, Sealed')
        $flags = [Reflection.MethodAttributes]'Public, Static, PinvokeImpl'
        $managed = [Reflection.CallingConventions]::Standard
        $winapi = [Runtime.InteropServices.CallingConvention]::Winapi
        $charset = [Runtime.InteropServices.CharSet]::None
        $window = $api.DefinePInvokeMethod('GetForegroundWindow', $user32, $flags, $managed,
            [IntPtr], [Type[]]@(), $winapi, $charset)
        $owner = $api.DefinePInvokeMethod('GetWindowThreadProcessId', $user32, $flags, $managed,
            [uint32], [Type[]]@([IntPtr], [uint32].MakeByRefType()), $winapi, $charset)
        $grant = $api.DefinePInvokeMethod('AllowSetForegroundWindow', $user32, $flags, $managed,
            [int], [Type[]]@([uint32]), $winapi, $charset)
        foreach ($method in $window, $owner, $grant) {
            $method.SetImplementationFlags($method.GetMethodImplementationFlags() -bor [Reflection.MethodImplAttributes]::PreserveSig)
        }
        $script:FrontCalls = $api.CreateType()
        return $true
    } catch {
        # A restricted host may refuse interop. Leave the normal open-as-player path available.
        $script:FrontCalls = $false
        return $false
    }
}

function Get-FrontProcess {
    # The process whose window is in front; $null when no window is, or Windows does not say
    if (-not (Initialize-FrontCalls)) { return $null }
    $id = [uint32]0
    $api = $script:FrontCalls
    try {
        $window = $api::GetForegroundWindow()
        if ($window -eq [IntPtr]::Zero) { return $null }
        [void]$api::GetWindowThreadProcessId($window, [ref]$id)
    } catch { return $null }
    if (-not $id) { return $null }
    return Get-Process -Id ([int]$id) -ErrorAction SilentlyContinue
}

function Test-GameInFront {
    # World of Warcraft is in front: the player is in the game, and nothing opens over it by itself
    $front = Get-FrontProcess
    return [bool]($front -and ($WowProcessNames -contains $front.ProcessName))
}

function Test-AppInFront {
    $front = Get-FrontProcess
    return [bool]($front -and ((@($AppExeName) + $LegacyAppExeNames) -contains "$($front.ProcessName).exe"))
}

function Open-AppInFront([string[]]$InstallDir) {
    # Start-VoiceStudio, and whichever program asks next may take the foreground (ASFW_ANY): the app does when it shows
    # its window. Windows hears that only from the program in front, which this one is while the player looks at it.
    # $true when the app was started, as Start-VoiceStudio says.
    if (Initialize-FrontCalls) {
        $api = $script:FrontCalls
        try { [void]$api::AllowSetForegroundWindow([uint32]::MaxValue) } catch { }
    }
    return (Start-VoiceStudio $InstallDir)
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

function Install-KitRuntime([string]$Kit, [string]$InstallDir) {
    # ONNX Runtime and DirectML with their licences, from the kit's app\ folder to beside the app, the one place it takes them from.
    # Another program's file by such a name stays. Only the voice in the exe needs them, so an install never stops over one.
    foreach ($name in $KitRuntimeNames + 'onnxruntime-licenses.txt') {
        $from = Join-Path $Kit "app\$name"
        $to = Join-Path $InstallDir $name
        try {   # (also one that cannot be read)
            if (-not (Test-Path -LiteralPath $from) -or (Test-SameFile $from $to)) { continue }
            if ((Test-Path -LiteralPath $to) -and $KitRuntimeNames -contains $name -and -not (Test-KitRuntime $to)) {
                Write-Warning "leaving $to as it is: it is another program's, not the kit's"
                continue
            }
            Copy-Item -LiteralPath $from -Destination $to -Force
        } catch { Write-Warning "could not copy $name to $($InstallDir): $($_.Exception.Message)" }
    }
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
    try {
        $code = Invoke-Setup $WebView2Bootstrapper 'MicrosoftEdgeWebview2Setup.exe' 'Microsoft Corporation' '/silent /install'
        if (Test-WebView2Runtime) { return '' }
        return "its setup ended with code $code"
    } catch {
        return $_.Exception.Message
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

function Get-DesktopFolders([string]$User) {
    # The PC's desktop folder, this account's, and the player's
    $profileDir = if ($User) { Get-UserProfileDir $User } else { $null }
    return @(@([Environment]::GetFolderPath('CommonDesktopDirectory'), [Environment]::GetFolderPath('Desktop'), $(if ($profileDir) { Join-Path $profileDir 'Desktop' })) |
        Where-Object { $_ } | Select-Object -Unique)
}

function Get-KitShortcutFolders([string]$User) {
    # The Start menu and desktop folders a kit's shortcuts can be in: the PC's, this account's, and the player's.
    $folders = @([Environment]::GetFolderPath('CommonPrograms'), [Environment]::GetFolderPath('Programs'))
    $profileDir = if ($User) { Get-UserProfileDir $User } else { $null }
    if ($profileDir) { $folders += Join-Path $profileDir 'AppData\Roaming\Microsoft\Windows\Start Menu\Programs' }
    # The kit's Start menu folder by today's name and by earlier kits' names (Kafka voice). On a desktop no kit made one: a
    # folder by such a name there is the player's
    $all = @()
    foreach ($f in $folders) {
        if (-not $f) { continue }
        $all += $f
        foreach ($name in @($StartMenuFolderName) + $LegacyStartMenuFolderNames) { $all += Join-Path $f $name }
    }
    return @($all + @(Get-DesktopFolders $User) | Select-Object -Unique)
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

function Import-UserFileCode {
    # [KafkaKit.UserFile] removes or writes a file in a folder the player can change, through a handle to the file itself
    # that is checked to be where its path says. A path that is checked and then used again could be another file by then.
    if ('KafkaKit.UserFile' -as [type]) { return }
    Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;
namespace KafkaKit {
    public static class UserFile {
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder path, uint size, uint flags);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern uint GetLongPathNameW(string path, StringBuilder full, uint size);
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool SetFileInformationByHandle(SafeFileHandle handle, int infoClass, byte[] info, uint size);
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool GetFileInformationByHandle(SafeFileHandle handle, [In, Out] uint[] info);
        [DllImport("advapi32.dll", SetLastError = true)]
        static extern bool GetKernelObjectSecurity(SafeFileHandle handle, int what, byte[] descriptor, int size, out int needed);
        const uint Itself = 0x02200000;   // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT: a link itself, or a folder
        static string LongName(string path) {
            // Windows gives an open file's path with every name in full: a short name (RUNNER~1) is written out first
            if (path.IndexOf('~') < 0) return path;
            StringBuilder b = new StringBuilder(32768);
            uint n = GetLongPathNameW(path, b, (uint)b.Capacity);
            if (n > 0 && n < b.Capacity) return b.ToString();
            string parent = Path.GetDirectoryName(path);   // not there yet: its folder's
            return string.IsNullOrEmpty(parent) ? path : Path.Combine(LongName(parent), Path.GetFileName(path));
        }
        static bool IsAt(SafeFileHandle handle, string path) {
            StringBuilder b = new StringBuilder(32768);
            uint n = GetFinalPathNameByHandleW(handle, b, (uint)b.Capacity, 0);
            if (n == 0 || n >= b.Capacity) return false;
            string real = b.ToString();
            if (real.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) real = @"\\" + real.Substring(8);
            else if (real.StartsWith(@"\\?\", StringComparison.Ordinal)) real = real.Substring(4);
            return string.Equals(real, LongName(path), StringComparison.OrdinalIgnoreCase);
        }
        static bool Drop(SafeFileHandle handle) {
            byte[] yes = { 1 };
            if (SetFileInformationByHandle(handle, 4, yes, 1)) return true;   // FileDispositionInfo
            byte[] plain = new byte[40];   // FILE_BASIC_INFO: no times, FILE_ATTRIBUTE_NORMAL (it was read-only)
            plain[32] = 0x80;
            return SetFileInformationByHandle(handle, 0, plain, 40) && SetFileInformationByHandle(handle, 4, yes, 1);
        }
        // A file, a link itself or an empty folder. True when nothing is there afterwards
        public static bool Delete(string path) {
            string full = Path.GetFullPath(path);
            // DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES, any sharing, OPEN_EXISTING
            using (SafeFileHandle h = CreateFileW(full, 0x00010180, 7, IntPtr.Zero, 3, Itself, IntPtr.Zero)) {
                if (h.IsInvalid) { int e = Marshal.GetLastWin32Error(); return e == 2 || e == 3; }   // not there
                return IsAt(h, full) && Drop(h);
            }
        }
        // Made new, never written where it is: a hard link left in its place keeps what it points at
        public static bool Write(string path, byte[] data) {
            string full = Path.GetFullPath(path);
            if (!Delete(full)) return false;
            // GENERIC_WRITE | DELETE | FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES, others may read, CREATE_NEW
            using (SafeFileHandle h = CreateFileW(full, 0x40010180, 1, IntPtr.Zero, 1, 0x80, IntPtr.Zero)) {
                if (h.IsInvalid) return false;
                if (!IsAt(h, full)) { Drop(h); return false; }
                using (FileStream file = new FileStream(h, FileAccess.Write)) file.Write(data, 0, data.Length);
                return true;
            }
        }
        // Where a path really leads, through links, drives made with subst and short names: with the drive's letter, or with the
        // volume's own name, which is the same for every path to it. "" when it cannot be opened
        public static string Real(string path, bool volume) {
            // FILE_READ_ATTRIBUTES, any sharing, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS (folders too)
            using (SafeFileHandle h = CreateFileW(Path.GetFullPath(path), 0x80, 7, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero)) {
                StringBuilder b = new StringBuilder(32768);
                uint n = h.IsInvalid ? 0 : GetFinalPathNameByHandleW(h, b, (uint)b.Capacity, volume ? 2u : 0u);
                string real = n == 0 || n >= b.Capacity ? "" : b.ToString();
                return real.StartsWith(@"\\?\", StringComparison.Ordinal) && real.Length > 6 && real[5] == ':' ? real.Substring(4) : real;
            }
        }
        // A folder held where it is: until the handle is closed nobody can rename it, or one above it, and put another in its
        // place. null when it is not where its path says, as a link is not: that leads to another folder
        public static SafeFileHandle Hold(string path) {
            string full = Path.GetFullPath(path);
            // FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES, others may read and write but not rename it, OPEN_EXISTING,
            // FILE_FLAG_BACKUP_SEMANTICS (a folder)
            SafeFileHandle h = CreateFileW(full, 0x81, 3, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero);
            if (!h.IsInvalid && IsAt(h, full)) return h;
            h.Dispose();
            return null;
        }
        // The owner and permissions of a link itself, not of what it points at; null when they cannot be read
        public static byte[] LinkSecurity(string path) {
            // READ_CONTROL, any sharing, OPEN_EXISTING; OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION
            using (SafeFileHandle h = CreateFileW(Path.GetFullPath(path), 0x20000, 7, IntPtr.Zero, 3, Itself, IntPtr.Zero)) {
                int n = 0;
                if (h.IsInvalid) return null;
                GetKernelObjectSecurity(h, 5, null, 0, out n);
                byte[] all = new byte[n];
                return n > 0 && GetKernelObjectSecurity(h, 5, all, n, out n) ? all : null;
            }
        }
        // What is in a file from an offset on (from its start when it is shorter than that), at most max bytes; a negative
        // offset counts from its end. null for a link, a folder, or a file that has another name too (a hard link)
        public static byte[] Read(string path, ref long offset, int max) {
            string full = Path.GetFullPath(path);
            // GENERIC_READ, any sharing, OPEN_EXISTING
            using (SafeFileHandle h = CreateFileW(full, 0x80000000, 7, IntPtr.Zero, 3, Itself, IntPtr.Zero)) {
                uint[] info = new uint[13];   // BY_HANDLE_FILE_INFORMATION: [0] the attributes, [10] how many names
                if (h.IsInvalid || !IsAt(h, full) || !GetFileInformationByHandle(h, info)) return null;
                if ((info[0] & 0x410) != 0 || info[10] != 1) return null;   // a folder, a link
                using (FileStream file = new FileStream(h, FileAccess.Read)) {
                    if (offset < 0) offset = Math.Max(0, file.Length + offset);
                    if (offset > file.Length) offset = 0;
                    file.Seek(offset, SeekOrigin.Begin);
                    byte[] data = new byte[(int)Math.Min(max, file.Length - offset)];
                    int n = file.Read(data, 0, data.Length);
                    Array.Resize(ref data, n);
                    offset += n;
                    return data;
                }
            }
        }
    }
}
'@
}

function Get-RealPath([string]$Path, [switch]$ToCompare) {
    # Where $Path really is: through links, drives made with subst and short names. For what is not there yet, by the nearest
    # folder above it that is. -ToCompare: by the volume's own name, the same for every path to one folder.
    Import-UserFileCode
    $full = [IO.Path]::GetFullPath($Path)
    $at = $full
    $rest = ''
    while ($at) {
        $real = [KafkaKit.UserFile]::Real($at, [bool]$ToCompare)
        if ($real) { return ($real.TrimEnd('\') + $rest) }
        $rest = '\' + (Split-Path $at -Leaf) + $rest
        $at = Split-Path $at -Parent
    }
    return $full.TrimEnd('\')
}

function Remove-UserFile([string]$Path) {
    # Removes $Path, one file (or link, or empty folder) in a folder the player can change, never through a link on the way
    # to it. $true when nothing is there afterwards.
    if (-not $Path) { return $false }
    try { Import-UserFileCode; return [KafkaKit.UserFile]::Delete($Path) } catch { return $false }
}

function Write-UserFile([string]$Path, [string]$Text, [byte[]]$Bytes) {
    # Writes $Text (or $Bytes) to $Path in a folder the player can change (making the folder), never through a link; $false when
    # it did not.
    if (-not (Test-SafeUserPath $Path)) { Write-Warning "not writing $($Path): a folder on the way to it is a link to somewhere else"; return $false }
    try {
        New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
        Import-UserFileCode
        if ($null -eq $Bytes) { $Bytes = (New-Object Text.UTF8Encoding($false)).GetBytes($Text) }
        if ([KafkaKit.UserFile]::Write($Path, $Bytes)) { return $true }
        Write-Warning "not writing $($Path): it is in use, or it is reached through a link"
    } catch { Write-Warning "not writing $($Path): $($_.Exception.Message)" }
    return $false
}

function Read-UserFile([string]$Path, [ref]$Offset, [int]$Max = 65536) {
    # The bytes of $Path, a file in a folder the player can change, from $Offset on (which moves on; negative: from the end),
    # at most $Max. $null when there is none, or when it is, or is reached through, a link: what an administrator reads goes
    # into a log that every account can read.
    try {
        Import-UserFileCode
        $at = [long]$Offset.Value
        $data = [KafkaKit.UserFile]::Read($Path, [ref]$at, $Max)
    } catch { return $null }
    if ($null -eq $data) { return $null }
    $Offset.Value = $at
    return , $data
}

function Open-AsUser([string]$Path) {
    # A page, file, folder or https address opened as the signed-in user, not as administrator: through Explorer,
    # which hands it to the running desktop. When another account than the player's approved the install, Explorer is
    # started as the player too.
    if (-not $Path) { return }
    if ($Path -notmatch '^https://[^"\s]+$' -and -not (Test-Path -LiteralPath $Path)) { return }
    $explorer = Join-Path $env:SystemRoot 'explorer.exe'
    if (Test-Elevated) {
        $player = Get-PlayingUser
        $sid = Get-UserSid $player
        if ($sid -and $sid -ne [Security.Principal.WindowsIdentity]::GetCurrent().User.Value -and
            $null -ne (Invoke-AsPlayer $player $explorer "`"$Path`"" $env:SystemRoot)) { return }
    }
    [void](Start-Program $explorer "`"$Path`"" $env:SystemRoot)
}

$VoiceTestTaskName = 'KafkaTTS Voice Test'   # app/core/src/install/names.rs VOICE_TEST_TASK

function Invoke-AsPlayer([string]$User, [string]$Exe, [string]$Arguments, [string]$WorkingDirectory, [int]$WaitSeconds = 0, [scriptblock]$WhileWaiting) {
    # Runs a program as the player and without administrator rights, also when the installer is another account: a
    # scheduled task of theirs, run once and removed (which does not end what it started). Returns the program's exit
    # code; without -WaitSeconds, 0 once it runs. $null when it did not start, or did not end in time (it is ended then).
    $code = $null
    try {
        $action = if ($Arguments) { New-ScheduledTaskAction -Execute "`"$Exe`"" -Argument $Arguments -WorkingDirectory $WorkingDirectory }
                  else { New-ScheduledTaskAction -Execute "`"$Exe`"" -WorkingDirectory $WorkingDirectory }
        $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) `
            -MultipleInstances IgnoreNew -Priority 4
        $principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Limited
        Register-ScheduledTask -TaskName $VoiceTestTaskName -Action $action -Settings $settings -Principal $principal `
            -Description 'Koaxia TTS: one of its programs, run as you by the installer (removed at once).' -Force | Out-Null
        Start-ScheduledTask -TaskName $VoiceTestTaskName
        $until = (Get-Date).AddSeconds(30)   # to start; $WaitSeconds counts from then
        $started = $false
        while ((Get-Date) -lt $until) {
            Start-Sleep -Milliseconds 300
            $state = "$((Get-ScheduledTask -TaskName $VoiceTestTaskName).State)"
            if ($state -eq 'Running') {
                if (-not $WaitSeconds) { $code = 0; break }
                if (-not $started) { $started = $true; $until = (Get-Date).AddSeconds($WaitSeconds) }
                if ($WhileWaiting) { & $WhileWaiting | Out-Null }
                continue
            }
            $last = [int64](Get-ScheduledTaskInfo -TaskName $VoiceTestTaskName).LastTaskResult
            if ($state -eq 'Queued' -or $last -in 267009, 267011, 267045) { continue }   # running, not run yet, queued
            # 0x8007....: Windows could not start it (that program or folder is not there, or not theirs to open)
            if (($last -shr 16) -eq 0x8007) { throw (New-Object ComponentModel.Win32Exception ([int]($last -band 0xFFFF))) }
            $code = $last
            break
        }
        if ($null -eq $code) { Stop-ScheduledTask -TaskName $VoiceTestTaskName -ErrorAction SilentlyContinue }
    } catch { Write-Warning "could not run $(Split-Path $Exe -Leaf) as $($User): $($_.Exception.Message)" } finally {
        Unregister-ScheduledTask -TaskName $VoiceTestTaskName -Confirm:$false -ErrorAction SilentlyContinue
    }
    return $code
}

function Get-KitScriptArguments([string]$InstallDir, [string]$Script, [string]$VoiceName, [string]$Rest = '') {
    # powershell.exe's arguments for one of the kit's scripts and a voice: no quote or trailing backslash of the name can
    # end its argument, and no leading dash can make it a switch (as New-InstallerStartInfo)
    $voice = (("$VoiceName" -replace '"', '') -replace '^[\s-]+|[\s\\]+$', '')
    return "-NoProfile -ExecutionPolicy Bypass -File `"$(Join-Path $InstallDir $Script)`" -Voice `"$voice`" $Rest".TrimEnd()
}

function Start-KitWindow([string]$User, [string]$InstallDir, [string]$Script, [string]$VoiceName, [string]$Rest = '', [switch]$StaysOpen) {
    # One of the kit's scripts in a console window of the player's own. $true when it started.
    $first = if ($StaysOpen) { '-NoExit ' } else { '' }
    $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    return ($null -ne (Invoke-AsPlayer $User $powershell ($first + (Get-KitScriptArguments $InstallDir $Script $VoiceName $Rest)) $InstallDir))
}

function Get-ServerSays([int]$Port) {
    # What the TTS server's /health says, as text for the screen: '' when nothing answers. Another program may hold the
    # port, so a field may be missing or hold anything.
    $health = try { Invoke-RestMethod -Uri "http://127.0.0.1:$Port/health" -TimeoutSec 3 } catch { $null }
    $said = @(foreach ($name in 'state', 'error') {
        if ($health -and $health.PSObject.Properties[$name]) { ("$($health.PSObject.Properties[$name].Value)" -replace '[\x00-\x1F\x7F]', ' ').Trim() }
    } ) | Where-Object { $_ }
    $text = @($said) -join ': '
    return $text.Substring(0, [Math]::Min(300, $text.Length))
}

function Invoke-VoiceTest([string]$InstallDir, [string]$VoiceName, [string]$User, [int]$Port) {
    # test-voice.ps1 as the player, through Windows as WoW speaks: it starts the server when it is down, says the line in
    # her Piper voice while the real one loads (up to 10 minutes), then again in the real one. Says how far the server is
    # meanwhile. Returns the test's exit code (0 Kafka, 2 Piper, 3 the backup voice, 5 unknown), or $null when it did not run.
    $powershell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
    $arguments = '-WindowStyle Hidden ' + (Get-KitScriptArguments $InstallDir 'test-voice.ps1' $VoiceName '-StartServer -WaitSeconds 600')
    $script:voiceTestSaid = Get-Date
    return (Invoke-AsPlayer $User $powershell $arguments $InstallDir -WaitSeconds 800 -WhileWaiting {
        if (((Get-Date) - $script:voiceTestSaid).TotalSeconds -ge 15) {
            $script:voiceTestSaid = Get-Date
            $says = Get-ServerSays $Port
            Write-Host "  ... the TTS server: $(if ($says) { $says } else { 'not answering yet' })"
        }
    })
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

function Test-ProgramFilesLocked([string]$Full) {
    # Whether $Full is in Program Files and has its permissions (the nearest folder above it, when it is not there yet).
    # Not one that is open to users: some games' launchers open their folder there, and a player may have opened the kit's.
    # Such a folder is treated as any other folder outside Program Files.
    if (-not (Test-InProgramFiles $Full)) { return $false }
    $there = $Full
    while ($there -and -not (Test-Path -LiteralPath $there)) { $there = Split-Path $there -Parent }
    return [bool]($there -and (Test-LockedPath $there -Inside))
}

function Test-OnlyAdminsChange([string]$Full) {
    # Whether nobody but administrators could change what is in the install folder $Full, now or since an earlier install:
    # it is in Program Files with its permissions, or has the ones Protect-InstallFolder gives, and no lock of it stopped part way
    return [bool](((Test-ProgramFilesLocked $Full) -or (Test-AdminOnlyAcl $Full)) -and -not (Test-LockUnfinished $Full))
}

# Everything a kit puts in an install folder, by name (every kit's, kit-v1 to today). Anything else in one is the player's or
# another program's: an update keeps it, and uninstall leaves it.
$KitFolderNames = @('models', 'piper', 'refs', 'python', 'venv', 'server', 'assets')
$KitFileNames = @($AppExeName) + $LegacyAppExeNames + @('kafka_sapi.dll', 'kit-version.txt', 'common.ps1', 'uninstall.ps1', 'test-voice.ps1', 'simulate-wow.ps1', 'doctor.ps1',
    'tray-helper.ps1', 'helper-ui.ps1', 'kafka_tray.py', 'tutorial.html', 'Test Kafka Voice.cmd', 'Kafka Doctor.cmd', 'Uninstall.cmd', 'start-server.cmd', 'onnxruntime-licenses.txt')
$KitRuntimeNames = @('onnxruntime.dll', 'DirectML.dll')   # beside the app too, and there games have theirs by the same names: the kit's by their content
$KitServerNames = @('kafka_server.py', 'kafkatts', 'requirements.txt', 'requirements-fast.txt', '__pycache__', 'engines-copying')
$KitServerKept = @('lexicon.txt', 'lexicon.default.txt', 'engines')   # in server\ too, and the player's once they change it
# What a kit brings that a player may put their own in the place of: its Piper voice, the clips Kafka is cloned from, the files
# of $KitRuntimeNames, and the voice model (its model.safetensors: a fine-tuned one has the same size). Each with its size in bytes and its SHA-256
# (tools/kit-inputs/kit-files.sha256). The same in every kit so far, the text files also with Windows' line ends; those of a new one are added (test_keep_files.py).
$KitContent = @{
    'onnxruntime.dll'                       = @('21111832 302c69f9779d63ef4ab90316e59444c4acbaca7fe3455020d79d10bcfcb00715')
    'DirectML.dll'                          = @('18527776 b73972115320e906a49602f2027a3266622881b0d325ba685e0f165a9482a8d7')
    'piper\en_US-kafka-medium.onnx'         = @('63516050 4e77730294ebd545f26aea4e3c3396c21c763fbd9be97a80492a67e73056e71c')
    'piper\en_US-kafka-medium.onnx.json'    = @('5944 c62411701a5a8c32cd775f273e111c754d0e52b79581d1db7f9690f84b5eb62b',
        '6523 524626a2d85258745039a8154f03f2126bded219e79d1e169ea68c54505ae73b')
    'refs\kafka_ref_clean.wav'              = @('456748 68b3569034f9291df6a9c6d86d3668f53840d5451f54f445de22ca3b30bbd980')
    'refs\kafka_ref_clean.txt'              = @('113 906560f237f6402d5a8d3e9613af812686d91d1224cc4beefe12fde3f01f1fef',
        '114 c9d45b3b97fb2548a76187da08791ae15eb4a51056259186bfe18b69b3f326d2')
    'refs\kafka_ref_short.wav'              = @('228046 0c137762483b3ffa7eb59a3df03c806c284bbd0772707d98222c64c2e057246b')
    'refs\kafka_ref_short.txt'              = @('61 3f4b9614d6798d46e4559870d731b845cea7923ef98870151120a0c179c9740b',
        '62 5d022cd5649ed765a6a7cfd12b4ee2ac7ff04c27f1a0736d4b71543f35514ba0')
    'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base' = @('3857413744 38fc7fc51c5e776e840414b6fd443962e9411b9654888fd7913e4da643cb857c')
}
$ModelNames = '^(?!(models|datasets)--)[\w.-]+--[\w.-]+$'   # as the installer names any model: owner--name
$KitAssetNames = '^((kafka|koaxia|tjx)_[^\\]+\.(png|jpg|ico|svg)|voice\\Kafka_[^\\]+\.wav|fonts\\((JetBrainsMono|Exo2|Sora|Geist|GeistMono)-[^\\]+\.(ttf|woff2)|OFL-[^\\]+\.txt))$'
$KitMarks = @('kafka_sapi.dll', 'kit-version.txt')   # what tells a folder an install is in (Test-KitFolder; else server\kafka_server.py)
$KitLeftNames = '^(kafka_sapi\.new\.dll|removed-\d+-\d+\.exe)$'   # what an install by the app's own installer leaves when it stops
$WindowsFileNames = @('desktop.ini', 'Thumbs.db')   # Explorer's own, in any folder
$SetAsideName = 'set aside'   # where an install puts what must not run, or stay, where it is (Move-Aside)

function Join-Names([string[]]$Names, [int]$Max = 20) {
    # Names for the screen: all of them, or the first ones and how many more there are
    $Names = @($Names)
    if ($Names.Count -le $Max) { return ($Names -join ', ') }
    return "$(@($Names | Select-Object -First $Max) -join ', ') and $($Names.Count - $Max) more"
}

function Test-KitName([string]$Name, [string[]]$Names) {
    # Whether a file in an install folder is the kit's: by one of $Names, also as an install was still writing it when it
    # stopped (its name and .new or .copying)
    return [bool]($Names -contains ($Name -replace '\.(new|copying)$', '') -or $Name -match $KitLeftNames)
}

$WeightsNames = '\.(safetensors|bin|pt|pth|ckpt|gguf|onnx)([^a-z0-9]|$)'   # what a voice model's weights are saved in, also with more behind it (.bak)
$script:Sums = @{}

function Get-Sum([string]$Path) {
    # The SHA-256 of a file, worked out once: the voice model has 4 GB, and is asked about more than once
    $file = Get-Item -LiteralPath $Path -Force
    $key = "$($file.FullName)|$($file.Length)|$($file.LastWriteTimeUtc.Ticks)"
    if (-not $script:Sums.ContainsKey($key)) {
        if ($file.Length -gt 1GB) { Write-Host "  reading $Path to know whose it is (it has $([Math]::Round($file.Length / 1GB, 1)) GB: a moment)" }
        $script:Sums[$key] = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
    }
    return $script:Sums[$key]
}

function Test-HalfCopy([string]$Path) {
    # Whether a file is a copy that was stopped: Windows gives a copy its whole size at the start, so its end is all zeros
    try { $file = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite) } catch { return $false }
    try {
        $end = New-Object byte[] ([int][Math]::Min([long]65536, $file.Length))
        [void]$file.Seek(-$end.Length, [IO.SeekOrigin]::End)
        [void]$file.Read($end, 0, $end.Length)
    } finally { $file.Dispose() }
    return ($end.Length -gt 0 -and [BitConverter]::ToString($end) -notmatch '[1-9A-F]')
}

function Test-SameContent([string]$Path, [string[]]$Known) {
    # Whether a file is one of $Known (each a size and a SHA-256), or a copy of it that was stopped
    $file = Get-Item -LiteralPath $Path -Force -ErrorAction SilentlyContinue
    if (-not $file -or $file.PSIsContainer) { return $false }
    foreach ($one in $Known) {
        $size, $sum = $one -split ' '
        if ($file.Length -ne [long]$size) { continue }
        # (a small one is never half there; one that cannot be read is not known to be the kit's)
        if ($file.Length -gt 1MB -and (Test-HalfCopy $Path)) { return $true }
        if ($(try { Get-Sum $Path } catch { '' }) -eq $sum) { return $true }
    }
    return $false
}

function Test-KitRuntime([string]$Path) {
    # Whether a file right in an install folder is the kit's ONNX Runtime or DirectML, or a copy of it that was stopped
    $name = (Split-Path $Path -Leaf) -replace '\.(new|copying)$', ''
    return [bool]($KitRuntimeNames -contains $name -and (Test-SameContent $Path $KitContent[$name]))
}

function Test-OtherWeights([string]$ModelDir) {
    # Whether a voice model's folder has weights beside its model.safetensors: a model saved in parts, one the player switches to
    # by renaming, or one in a folder of its own. Something big (no other file the kit brings there has 3 MB) is none of the kit's
    # either, whatever its name. Nothing is looked for through a link. (model.safetensors.new is the kit's when it has its content, or
    # is half a copy of it: the app's own installer was closed)
    $todo = New-Object Collections.Generic.Stack[string]
    $todo.Push($ModelDir)
    while ($todo.Count) {
        $at = $todo.Pop()
        foreach ($entry in @(Get-ChildItem -LiteralPath $at -Force -ErrorAction SilentlyContinue)) {
            if ($at -eq $ModelDir -and ('model.safetensors', 'speech_tokenizer', '.cache' -contains $entry.Name -or
                ($entry.Name -eq 'model.safetensors.new' -and (Test-SameContent $entry.FullName $KitContent["models\$(Split-Path $ModelDir -Leaf)"])))) { continue }
            if (-not $entry.PSIsContainer) { if ($entry.Name -match $WeightsNames -or $entry.Length -gt 10MB) { return $true } }
            elseif (-not (Test-LinkPath $entry.FullName)) { $todo.Push($entry.FullName) }
        }
    }
    return $false
}

function Test-KitWeights([string]$Folder, [string]$Rel) {
    # Whether the kit's voice model may be written into its folder in an install folder: its model.safetensors is the kit's, or
    # there are no weights in it at all (what a stopped install left). With any others it is the player's.
    $dir = Join-Path $Folder $Rel
    $weights = Join-Path $dir 'model.safetensors'
    if (Test-Path -LiteralPath $weights) { return (Test-SameContent $weights $KitContent[$Rel]) }
    return (-not (Test-OtherWeights $dir))
}

function Test-KitContent([string]$Folder, [string]$Rel) {
    # Whether $Rel in an install folder is what a kit brings by that name ($KitContent), and nothing else: with anything else in it,
    # it is the player's own. So is the folder of the kit's voice model once there are other weights in it too.
    if (-not $KitContent.ContainsKey($Rel)) { return $false }
    if ($Rel -like 'models\*') { return ((Test-KitWeights $Folder $Rel) -and -not (Test-OtherWeights (Join-Path $Folder $Rel))) }
    return (Test-SameContent (Join-Path $Folder $Rel) $KitContent[$Rel])
}

function Get-OthersInside([string]$Folder) {
    # The names right in an install folder that no kit put there. One that cannot be read is an answer too.
    try { $entries = @(Get-ChildItem -LiteralPath $Folder -Force -ErrorAction Stop) } catch { return @('(it cannot be read)') }
    return @($entries | Where-Object {
        if ($_.PSIsContainer) {
            # (X.copying is what a stopped move to another drive left; install\ only with the kit's own scripts in it)
            $KitFolderNames -notcontains ($_.Name -replace '\.copying$', '') -and $_.Name -ne "$SetAsideName.copying" -and -not ($_.Name -eq 'install' -and (Test-Path -LiteralPath (Join-Path $_.FullName 'install.ps1')) -and (Test-Path -LiteralPath (Join-Path $_.FullName 'common.ps1')))
        } else { -not (Test-KitName $_.Name $KitFileNames) -and $WindowsFileNames -notcontains $_.Name -and -not (Test-KitRuntime $_.FullName) }
    } | ForEach-Object { $_.Name })
}

function Get-ExtrasInside([string]$Folder, [string]$Dir) {
    # What in $Dir (server or assets) of an install folder no kit put there, by its path in the install folder: a copy of the
    # lexicon, say. Nothing for a $Dir that is, or is reached through, a link.
    $path = Join-Path $Folder $Dir
    if (-not (Test-Path -LiteralPath $path -PathType Container) -or -not (Test-NoReparsePoint $path)) { return }
    if ($Dir -eq 'server') {
        return @(Get-ChildItem -LiteralPath $path -Force -ErrorAction SilentlyContinue |
            Where-Object { -not (Test-KitName $_.Name $KitServerNames) -and ($KitServerKept + $WindowsFileNames) -notcontains $_.Name } | ForEach-Object { "$Dir\$($_.Name)" })
    }
    foreach ($inner in '', 'voice\', 'fonts\') {
        foreach ($entry in @(Get-ChildItem -LiteralPath (Join-Path $path $inner) -Force -ErrorAction SilentlyContinue)) {
            $name = "$inner$($entry.Name)"
            if ($name -in 'voice', 'fonts' -and -not (Test-LinkPath $entry.FullName)) { continue }
            if (($name -replace '\.new$', '') -notmatch $KitAssetNames -and $WindowsFileNames -notcontains $entry.Name) { "$Dir\$name" }
        }
    }
}

function Get-NotKept([string]$Folder) {
    # The names in a folder without the kit's program that are not what an install keeps there: voice models, Piper voices,
    # clips, the lexicon and voice engines, or a Python environment with the kit's mark, or what is left of one (Test-KitsVenv).
    # With none, it is a folder to install into again; with any, it is somebody else's.
    $python = (Test-Path -LiteralPath (Join-Path $Folder 'venv\.kafka-ok')) -or
        (-not (Test-Path -LiteralPath (Join-Path $Folder 'venv\pyvenv.cfg')) -and (Test-KitsVenv $Folder))
    return @(Get-ChildItem -LiteralPath $Folder -Force -ErrorAction SilentlyContinue | Where-Object {
        $inside = if ($_.PSIsContainer -and $_.Name -in 'models', 'server') { @(Get-ChildItem -LiteralPath $_.FullName -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.Name } | Where-Object { $WindowsFileNames -notcontains $_ }) } else { @() }
        if (-not $_.PSIsContainer) { -not (Test-KitName $_.Name $KitFileNames) -and $WindowsFileNames -notcontains $_.Name -and -not (Test-KitRuntime $_.FullName) }
        elseif ($_.Name -eq 'models') { @($inside | Where-Object { $_ -notmatch $ModelNames }).Count -gt 0 }
        elseif ($_.Name -eq 'server') { @($inside | Where-Object { ($KitServerKept + $KitServerNames) -notcontains $_ }).Count -gt 0 }
        elseif ($_.Name -in 'python', 'venv') { -not $python }
        else { $_.Name -notin 'piper', 'refs', $SetAsideName }
    } | ForEach-Object { $_.Name })
}

function Get-KitPlaceProblem([string]$Kit, [string]$Folder) {
    # The kit that installs must not be in the install folder, nor around it: '' when it is not
    $into = [IO.Path]::GetFullPath($Folder).TrimEnd('\')
    if (-not "$Kit\".StartsWith("$into\", 'OrdinalIgnoreCase') -and -not "$into\".StartsWith("$Kit\", 'OrdinalIgnoreCase')) { return '' }
    return "The kit was unzipped into $into. Unzip it somewhere else (Downloads is fine) and run Install Kafka from there."
}

function Get-InstallFolderProblem([string]$Folder) {
    # Why the installer must not install into $Folder ('' when it may): it is, or is inside, a link to another folder
    # (Protect-InstallFolder would then lock that folder's tree); it is inside one of the folders of another install; or it is
    # there already without the kit in it and holds somebody else's things (the kit would write over them, and uninstall takes
    # its folder away). Not so for one that has only what an install keeps, or the kit's own name. Then, outside Program Files
    # or in a part of it that is open to users: another account made it (its owner could change it again), or it holds other
    # programs' folders (its whole tree would become read-only for users, a game folder's updater included). Kits before
    # 0.13.0 went into any folder, and up to 0.13.5 into any in Program Files, so one with a kit in it may have those too.
    try { $full = [IO.Path]::GetFullPath($Folder).TrimEnd('\') } catch { return 'is not a folder path' }
    if ("$full\" -eq [IO.Path]::GetPathRoot("$full\")) { return "is a drive's root: install Koaxia TTS into a folder of its own (for example $($full)\$DefaultInstallDirName)" }
    if (-not (Test-NoReparsePoint $full)) { return 'is, or is inside, a link to another folder: choose another folder' }
    if (Test-Path -LiteralPath $full -PathType Leaf) { return 'is a file: choose a folder' }
    for ($inner = $full; ($outer = Split-Path $inner -Parent); $inner = $outer) {
        if ($KitFolderNames -contains (Split-Path $inner -Leaf) -and (Test-KitFolder $outer)) { return "is inside $outer, where Koaxia TTS is installed: choose that folder, or one outside it" }
    }
    $there = Test-Path -LiteralPath $full -PathType Container
    # (HKLM names the folder an install goes into before the first thing moves there: one that stopped then goes on. One that the kit
    # has left, but for a file that was in use and what marks it, is no install any more. Its program is also gone while the folder is
    # being locked, before anything moves)
    $marked = Test-KitFolder $full
    $left = $marked -and @(Get-MovedFrom) -contains $full -and -not (Test-KitProgram $full) -and -not (Test-LockUnfinished $full)
    $kit = ($marked -and -not $left) -or $full -ieq "$(Get-RegValue $SettingsKey 'InstallDir')".TrimEnd('\')
    if ($there -and -not $kit -and (Split-Path $full -Leaf) -notin $DefaultInstallDirName, $LegacyInstallDirName) {
        $not = @(if ($left) { @(Get-OthersInside $full | Where-Object { $_ -ne $SetAsideName }) + @(if (Test-TheirVenv $full) { 'venv' }) } else { Get-NotKept $full })
        if ($not.Count) { return "has other things in it ($(Join-Names $not 3)): choose a new or empty folder (for example $($full)\$DefaultInstallDirName)" }
    }
    if (Test-ProgramFilesLocked $full) { return '' }
    # FAT and exFAT keep no permissions: the folder could not be made admin-only
    try { $format = (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($full))).DriveFormat } catch { $format = '' }
    if ($format -and $format -notin 'NTFS', 'ReFS') { return "is on a $format drive, which keeps no permissions: choose a folder on an NTFS drive (Program Files is best)" }
    if (-not $there) { return '' }
    if (-not (Test-AdminOwned $full)) { return 'was made by another account, which could change what runs from it: choose a new folder (Program Files is best)' }
    # A folder anyone could change may have links in it, made then: the installer (and icacls) would follow them.
    # Said, not removed (a player may have moved their models with one). venv\ and python\ are made again, never looked into.
    if (-not (Test-AdminOnlyAcl $full)) {
        $others = @(Get-OthersInside $full | Where-Object { $_ -ne $SetAsideName -and (Test-Path -LiteralPath (Join-Path $full $_) -PathType Container) })
        if ($others.Count -gt 0) {
            return "has other folders in it, which would be locked with it: move them out, or choose a new folder ($(Join-Names $others 3))"
        }
        $links = @(Get-LinksInside $full @('venv', 'python'))
        if ($links.Count -gt 0) {
            return "has links to other folders in it, which the installer would follow: remove them (what they point at stays) and run Install Kafka again: $(@($links | Select-Object -First 3) -join ', ')"
        }
    }
    return ''
}

# The rights that change something. Generic write and all (0x40000000, 0x10000000) too: an inherit-only entry keeps
# them as they are
$ChangeRights = [int][Security.AccessControl.FileSystemRights]'CreateFiles, AppendData, WriteExtendedAttributes, DeleteSubdirectoriesAndFiles, WriteAttributes, Delete, ChangePermissions, TakeOwnership' -bor 0x50000000
# SYSTEM, the administrators group, TrustedInstaller
$TrustedSids = @('S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464')

function Test-PlainAcl($Acl) {
    # Whether GetAccessRules lists all there is in $Acl: .NET leaves out object entries, which Windows counts
    try { $all = (New-Object Security.AccessControl.RawSecurityDescriptor ($Acl.GetSecurityDescriptorBinaryForm()), 0).DiscretionaryAcl } catch { return $false }
    if ($null -eq $all) { return $false }   # no list: everyone may do everything
    return (@($all | Where-Object { $_ -isnot [Security.AccessControl.CommonAce] }).Count -eq 0)
}

function Test-AdminOnlyAcl([string]$Path) {
    # True when $Path already has the permissions Protect-InstallFolder gives: not inherited, owned by
    # administrators, and nobody but administrators and SYSTEM may change anything in it.
    try { $acl = Get-Acl -LiteralPath $Path } catch { return $false }
    if (-not $acl.AreAccessRulesProtected -or -not (Test-PlainAcl $acl)) { return $false }
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544') { return $false }
    foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -eq 'Allow' -and ([int]$rule.FileSystemRights -band $ChangeRights) -and
            $rule.IdentityReference.Value -notin @('S-1-5-18', 'S-1-5-32-544')) { return $false }
    }
    return $true
}

function Test-LockedPath([string]$Path, [switch]$Inside) {
    # True when only administrators, SYSTEM and TrustedInstaller own $Path and may change it, however it got its
    # permissions (Program Files' are inherited). The account running the installer does not count: elevated, it is the
    # player's, whose other programs are not elevated. An inherit-only entry says nothing about $Path itself, but with
    # $Inside about what is made in it (not CREATOR OWNER's, which Program Files has: an administrator makes it there).
    try { $acl = Get-Acl -LiteralPath $Path -ErrorAction Stop } catch { return $false }
    return (Test-LockedAcl $acl -Inside:$Inside)
}

function Test-LockedAcl($Acl, [switch]$Inside, [int]$Rights = $ChangeRights) {
    # The same for permissions that were read already ($Rights: the ones that nobody else may have)
    if ($TrustedSids -notcontains $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -or -not (Test-PlainAcl $acl)) { return $false }
    foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {
        if ($rule.AccessControlType -ne 'Allow') { continue }
        if (($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and (-not $Inside -or $rule.IdentityReference.Value -eq 'S-1-3-0')) { continue }
        if (([int]$rule.FileSystemRights -band $Rights) -and $TrustedSids -notcontains $rule.IdentityReference.Value) { return $false }
    }
    return $true
}

function Test-FixedPath([string]$Path) {
    # Whether nobody but administrators could rename $Path, or a folder above it, and put another in its place: an administrator
    # who deletes in there by its path then deletes in this folder only. (A drive's root cannot be renamed.)
    $moves = [int][Security.AccessControl.FileSystemRights]'DeleteSubdirectoriesAndFiles, ChangePermissions, TakeOwnership' -bor 0x10000000
    for ($at = $Path; $at; $at = $up) {
        $up = Split-Path $at -Parent
        try { $acl = Get-Acl -LiteralPath $at -ErrorAction Stop } catch { return $false }
        if (-not (Test-LockedAcl $acl -Rights $(if ($up) { $moves -bor [int][Security.AccessControl.FileSystemRights]::Delete } else { $moves }))) { return $false }
    }
    return $true
}

function Test-TrustedPython([string]$Exe, [switch]$FromVenv) {
    # Whether the installer may run this python.exe as administrator: nobody else can change it, its folder or the folders
    # it loads code from, and no link is on the way. A venv's Scripts\python.exe loads from the venv's Lib, one folder up, and
    # starts the Python its pyvenv.cfg names: that one is asked for the same. Any other Python would follow a pyvenv.cfg beside
    # it or one folder up too, so there must be none, and nobody else may put one there (-FromVenv: it reads the venv's).
    if (-not $Exe -or $Exe -notmatch '^[A-Za-z]:\\') { return $false }
    try { $full = [IO.Path]::GetFullPath($Exe) } catch { return $false }
    if (-not (Test-Path -LiteralPath $full -PathType Leaf) -or -not (Test-NoReparsePoint $full)) { return $false }
    $dir = Split-Path $full -Parent
    $inVenv = (Split-Path $dir -Leaf) -ieq 'Scripts'
    $base = if ($inVenv) { Split-Path $dir -Parent } else { $dir }
    foreach ($path in $full, $dir, $base) { if (-not (Test-LockedPath $path)) { return $false } }
    if ($inVenv) {
        $home_ = Get-VenvHome $base   # (one in Scripts\ would come first, and venv puts none there)
        if ($FromVenv -or -not $home_ -or (Test-Path -LiteralPath (Join-Path $dir 'pyvenv.cfg')) -or
            -not (Test-TrustedPython ($home_.TrimEnd('\') + '\python.exe') -FromVenv)) { return $false }
    } elseif (-not $FromVenv) {
        $above = Split-Path $dir -Parent   # ('' when the Python is right in a drive's root)
        if ($above -and -not (Test-LockedPath $above)) { return $false }
        foreach ($at in @($dir, $above | Where-Object { $_ })) { if (Test-Path -LiteralPath (Join-Path $at 'pyvenv.cfg')) { return $false } }
    }
    foreach ($rel in 'Lib', 'Lib\site-packages', 'DLLs') {
        $code = Join-Path $base $rel
        if ((Test-Path -LiteralPath $code) -and (-not (Test-NoReparsePoint $code) -or -not (Test-LockedPath $code))) { return $false }
    }
    return $true
}

function Get-VenvHome([string]$Venv) {
    # The folder of the Python a venv was made from (pyvenv.cfg's home), or ''
    foreach ($line in @(Get-Content -LiteralPath (Join-Path $Venv 'pyvenv.cfg') -Encoding UTF8 -ErrorAction SilentlyContinue)) {
        if ("$line" -match '^\s*home\s*=\s*(.*?)\s*$') { return $Matches[1] }
    }
    return ''
}

function Test-TrustedVenv([string]$Venv) {
    # Whether the installer may run this venv as administrator: its python.exe passes Test-TrustedPython (and so does the one it
    # was made from), and nothing in it is a link.
    return [bool]((Test-TrustedPython (Join-Path $Venv 'Scripts\python.exe')) -and @(Get-LinksInside $Venv).Count -eq 0)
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
    # the write into one anywhere on the PC. Made with New-AdminOnlyAcl when it is not there. One that is there with other
    # permissions gets another name, whoever made it, and a new one is made: giving it the right ones would not take it
    # back from a program that has it open already (any file in it the installer writes is removed first by the caller).
    $full = [IO.Path]::GetFullPath($Folder).TrimEnd('\')
    try {
        if ((Test-Path -LiteralPath $full) -and (-not (Test-NoReparsePoint $full) -or -not (Test-AdminOnlyAcl $full))) {
            [IO.Directory]::Move($full, "$full.untrusted-$([Guid]::NewGuid().ToString('N').Substring(0, 8))")
        }
        if (-not (Test-Path -LiteralPath $full)) { [void][IO.Directory]::CreateDirectory($full, (New-AdminOnlyAcl)) }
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

function Move-Aside([string]$Path, [string]$Folder, [string]$Why) {
    # A file or folder in the install folder $Folder that is not the kit's, into its 'set aside' folder by the same path, where
    # nothing runs it (with a number behind its name when that one is taken), and says so. A folder behind a link to another drive
    # (a voice model, with models\ there) cannot go to that one: it gets another name where it is. Throws when it is in use.
    $aside = Join-Path (Join-Path $Folder $SetAsideName) $Path.Substring($Folder.Length + 1)
    New-Item -ItemType Directory -Force -Path (Split-Path $aside -Parent) | Out-Null
    $failed = ''
    foreach ($to in $aside, "$Path ($SetAsideName)") {
        $free = $to
        for ($n = 2; Test-Path -LiteralPath $free; $n++) { $free = "$to ($n)" }
        try {
            if (Test-Path -LiteralPath $Path -PathType Container) { [IO.Directory]::Move($Path, $free) } else { [IO.File]::Move($Path, $free) }
            Write-Warning "moved $Path to $($free): $Why"
            return
        } catch { if (-not $failed) { $failed = $_.Exception.Message } }
    }
    throw "could not move $Path out of the way ($failed): close what uses it and run Install Kafka again"
}

function Protect-InstallFolder([string]$Folder) {
    # A folder of the user's choosing outside Program Files gets Program Files' kind of permissions: administrators
    # and SYSTEM may change it, users may only read and run it. Elsewhere a new folder inherits its drive's
    # permissions (often anyone may write a folder on D:\), and code planted there would run when the elevated
    # installer runs pip or the server. Program Files already has them, and a folder there that was opened to users gets
    # them back. Makes the folder when it is not there, with those permissions from the start. Returns '' (Program Files:
    # left as it is), 'made', 'already' (it had them) or 'changed' (it had not: what is in it may have been changed by
    # anyone, so its venv\ and python\ go and are made again (another program's are set aside), and the voice engines added by hand
    # stay but are turned off, Disable-AddedEngines). Throws for a folder Get-InstallFolderProblem refuses.
    $full = [IO.Path]::GetFullPath($Folder).TrimEnd('\')
    $problem = Get-InstallFolderProblem $full
    if ($problem) { throw "$full $problem" }
    if ((Test-ProgramFilesLocked $full) -and -not (Test-LockUnfinished $full)) {
        if (Test-Path -LiteralPath $full) { return '' }
        New-Item -ItemType Directory -Force -Path $full | Out-Null
        Set-AdminOwner $full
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
        if (Test-AdminOnlyAcl $full) {
            Clear-LockUnfinished $full
            Write-Host "  made $full with Program Files' permissions (administrators change it, users read and run it)"
            return 'made'
        }
    }
    if ((Test-AdminOnlyAcl $full) -and -not (Test-LockUnfinished $full)) { return 'already' }
    Confirm-Key $SettingsKey
    Set-ItemProperty -LiteralPath $SettingsKey -Name (Get-LockingName $full) -Value 1
    Set-Acl -LiteralPath $full -AclObject $acl
    # The venv and the Python anyone could change go (rmdir does not follow a link in them), and a link made since
    # Get-InstallFolderProblem looked goes as a link: icacls /T below would follow it
    $theirs = @(if (Test-TheirPython $full) { 'python' }) + @(if (Test-TheirVenv $full) { 'venv' })
    foreach ($code in 'venv', 'python') { if ($theirs -notcontains $code -and (Test-Path -LiteralPath (Join-Path $full $code))) { Remove-KitTree (Join-Path $full $code) } }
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
    # Code anyone could have put there must not run: what has the name of the kit's own goes and is copied again, anything else
    # is set aside. The bridge DLL stays until then (WoW's voice), and so does what is the player's: models, lexicon edits,
    # and voice engines, turned off below.
    foreach ($code in $theirs) { Move-Aside (Join-Path $full $code) $full "it may be another program's, and anyone could change this folder until now" }
    $code = @(Get-ChildItem -LiteralPath $full -File -Force | Where-Object { $_.Extension -in $CodeExtensions -and $_.Name -ne 'kafka_sapi.dll' }) +
        @(Get-ChildItem -LiteralPath (Join-Path $full 'server') -Force -ErrorAction SilentlyContinue | Where-Object { $KitServerKept -notcontains $_.Name })
    foreach ($item in $code) {
        if (-not (Test-KitName $item.Name ($KitFileNames + $KitServerNames)) -and -not (Test-KitRuntime $item.FullName)) {
            Move-Aside $item.FullName $full "it is not the kit's, and anyone could change this folder until now. Look at it before you use it again"
        } elseif ($item.PSIsContainer) { Remove-KitTree $item.FullName } else { Remove-Item -LiteralPath $item.FullName -Force }
    }
    $enginesOff = @(Disable-AddedEngines $full)
    if ($enginesOff.Count) {
        Write-Warning ("voice engines kept but turned off: $($enginesOff -join ', ') in $(Join-Path $full 'server\engines'). Other people or programs " +
                       "could change that folder, and a voice engine's code runs with the TTS server. To use one, look through its files, rename " +
                       "engine.json.off in it to engine.json (as administrator), then restart the TTS server.")
    }
    Clear-LockUnfinished $full
    Write-Host "  $full now has Program Files' permissions (administrators change it, users read and run it). Others could change it before, so a Python environment in it is made again"
    return 'changed'
}

function Remove-KitShortcuts([string]$User, [switch]$Update) {
    # Every shortcut any kit made, by its name, in the Start menu and desktop folders; then the kit's Start menu
    # folder (Koaxia TTS, or Kafka voice of earlier kits) if nothing else is in it. Returns how many went. -Update: not the
    # player's own on a desktop, until there is a new one to put in its place (Update-DesktopShortcuts).
    $removed = 0
    $desktops = @(Get-DesktopFolders $User)
    foreach ($folder in @(Get-KitShortcutFolders $User)) {
        foreach ($name in $(if ($Update -and $desktops -contains $folder) { $KitDesktopNames } else { $KitShortcutNames })) {
            $lnk = Join-Path $folder $name
            if ((Test-Path -LiteralPath $lnk -PathType Leaf) -and (Remove-UserFile $lnk)) { $removed++ }
        }
        if ((@($StartMenuFolderName) + $LegacyStartMenuFolderNames) -contains (Split-Path $folder -Leaf) -and
            (Test-Path -LiteralPath $folder -PathType Container)) { [void](Remove-UserFile $folder) }   # only when it is empty
    }
    return $removed
}

function Update-DesktopShortcuts([string]$User, [string]$InstallDir) {
    # The player's own shortcuts to the app and to the guide on a desktop, once the new ones are in the Start menu: one that has
    # an earlier name, or leads to a kit in another folder than $InstallDir, becomes a copy of the new one. Any other stays.
    # (Its bytes are looked through for the path. Windows is not asked to read a shortcut anybody could have made.)
    $kits = '(?i)(' + ((@($AppImageNames) + 'helper-ui.ps1' + 'kafka_tray.py' + 'tutorial.html' | ForEach-Object { [regex]::Escape($_) }) -join '|') + ')'
    $start = Join-Path ([Environment]::GetFolderPath('CommonPrograms')) $StartMenuFolderName
    foreach ($desktop in @(Get-DesktopFolders $User)) {
        foreach ($name in @($KitShortcutNames | Where-Object { $KitDesktopNames -notcontains $_ })) {
            $lnk = Join-Path $desktop $name
            if (-not (Test-Path -LiteralPath $lnk -PathType Leaf)) { continue }
            $today = if ($name -like '* guide.lnk') { $GuideShortcutName } else { $AppShortcutName }
            $target = Join-Path $InstallDir $(if ($name -like '* guide.lnk') { 'tutorial.html' } else { $AppExeName })
            $new = Join-Path $start $today
            if (-not (Test-Path -LiteralPath $new -PathType Leaf)) { continue }
            $place = Join-Path $desktop $today
            $said = foreach ($file in $lnk, $place) {
                $from = [long]0
                $bytes = Read-UserFile $file ([ref]$from)
                if ($bytes) { [Text.Encoding]::Default.GetString($bytes) + [Text.Encoding]::Unicode.GetString($bytes) + [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1) } else { '' }
            }
            # (one that says nothing of a kit's program is something else of the player's; so is one by today's name in the way. An
            # empty one is what an update left that was closed while it wrote it)
            $empty = -not (Test-LinkPath $lnk) -and (Get-Item -LiteralPath $lnk -Force).Length -eq 0
            if (($said[0] -notmatch $kits -and -not $empty) -or ($said[1] -and $said[1] -notmatch $kits)) { continue }
            if ($said[1].IndexOf($target, [StringComparison]::OrdinalIgnoreCase) -lt 0) {
                if (-not (Write-UserFile $place -Bytes ([IO.File]::ReadAllBytes($new)))) { continue }
                Write-Host "  your desktop shortcut leads to $InstallDir now: $place"
            }
            if ($name -ine $today) { [void](Remove-UserFile $lnk) }
        }
    }
}

function Get-StartWithWindows {
    # Whether the app starts with Windows on this PC, as the player last had it: 'on', 'off', or '' when no kit is installed. Its
    # logon task says so. An install takes that away and makes it again, so one that stopped in between has left the answer in
    # HKLM. (Asked of the task service directly: the installer window waits for this, and the task cmdlets take a second to load.)
    try {
        $service = New-Object -ComObject Schedule.Service
        $service.Connect()
        $tasks = $service.GetFolder('\')
    } catch { return '' }
    $app = try { $tasks.GetTask($TrayTaskName) } catch { $null }
    if ($app) { if ($app.Enabled) { return 'on' } else { return 'off' } }
    $said = "$(Get-RegValue $SettingsKey 'StartWithWindows')"
    if ($said) { return $said }
    $server = try { $tasks.GetTask($TaskName) } catch { $null }
    if ($server) { return 'off' }   # an install with the box unticked has only the server's task
    return ''
}

function Save-StartWithWindows([bool]$On) {
    # The answer Get-StartWithWindows gives while an install has the app's logon task taken away. Not on a first install: it has
    # none to keep, and get-kafka.ps1 takes this key for a finished one
    if (-not (Test-Path -LiteralPath $SettingsKey)) { return }
    Set-ItemProperty -LiteralPath $SettingsKey -Name 'StartWithWindows' -Value $(if ($On) { 'on' } else { 'off' })
}

function Remove-KitTasks([string]$Note = ' (it is made again below)') {
    # The kit's scheduled tasks by name (and one a stopped install left, Invoke-AsPlayer), whatever their triggers and
    # actions: stopped, then removed (the install registers them again with today's definitions). Returns the folders
    # of this PC their actions ran from (any account can make a task by that name, with a folder on another PC in it).
    $from = @()
    foreach ($name in $TaskName, $TrayTaskName, $VoiceTestTaskName) {
        $task = Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
        if (-not $task) { continue }
        foreach ($a in @($task.Actions)) {
            $dir = if ($a.PSObject.Properties['WorkingDirectory']) { "$($a.WorkingDirectory)".Trim('"') } else { '' }
            if ($dir -match '^[A-Za-z]:\\') { $from += $dir }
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

function Get-VenvPackages([string]$Venv) {
    # The version of each package in a venv by its name, read from its <name>-<version>.dist-info folders. A package that is
    # there twice has no version that matches a pin.
    $have = @{}
    foreach ($info in @(Get-ChildItem -LiteralPath (Join-Path $Venv 'Lib\site-packages') -Force -ErrorAction SilentlyContinue)) {
        if ($info.Name -notmatch '^([^-]+)-(.+)\.dist-info$') { continue }
        $version = $Matches[2]
        $name = ($Matches[1] -replace '[-_.]+', '-').ToLowerInvariant()
        $have[$name] = if ($have.ContainsKey($name)) { "$($have[$name]) and $version" } else { $version }
    }
    return $have
}

function Test-WholeVenv([string]$Venv) {
    # Whether a Python environment is whole: every package went in (.kafka-ok), its programs are there (what is left of one with a
    # file in use may lack one), and so is the Python it was made from (pyvenv.cfg's home, a path on a drive of this PC)
    foreach ($rel in '.kafka-ok', 'Scripts\python.exe', 'Scripts\pythonw.exe') { if (-not (Test-Path -LiteralPath "$Venv\$rel" -PathType Leaf)) { return $false } }
    $home_ = (Get-VenvHome $Venv).TrimEnd('\')
    return [bool]("$home_\" -match '^[A-Za-z]:\\' -and (Test-Path -LiteralPath "$home_\python.exe" -PathType Leaf))
}

function Test-KeptVenv([string]$Venv) {
    # A Python environment is kept (owner, 2026-12-14) when it is whole (Test-WholeVenv) and its packages are this kit's pins
    # ($VenvPins), whichever kit made it: a fast update then reuses it instead of a 3 GB online rebuild. Its
    # processes were ended by command line already, so nothing of an earlier kit runs from it. A stale, half made
    # or broken one goes (get-kafka.ps1 gives that PC the full kit). Read only, its Python never started: this comes
    # before the folder is made admin-only (Protect-InstallFolder), and anyone may have changed it until then.
    if (-not (Test-WholeVenv $Venv)) { return $false }
    $have = Get-VenvPackages $Venv
    foreach ($name in $VenvRetired) {
        if ($have.ContainsKey($name)) { Write-Host "  the Python environment has retired package ${name}: it is made again"; return $false }
    }
    foreach ($name in @($VenvPins.Keys)) {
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
    # cmd gets the path in a variable that it puts in after it has read the command (/v:on): in the command itself, a name
    # with %...% in it would be replaced by that variable first
    $env:KTTS_REMOVE = $item.FullName
    try { Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\cmd.exe') /v:on /d /c 'rmdir /s /q "!KTTS_REMOVE!"' } | Out-Null }
    finally { Remove-Item Env:KTTS_REMOVE -ErrorAction SilentlyContinue }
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

function Get-EarlierLeftNote {
    # For the end of the install ('' when there is nothing to say): the earlier folders that are still there
    $folders = @($script:EarlierLeft | Select-Object -Unique)
    if (-not $folders.Count) { return '' }
    return "$($folders -join ', ') $(if ($folders.Count -eq 1) { 'is' } else { 'are' }) still there, with what did not move (the log lists it)"
}

function Write-Left([string]$Said, [string[]]$Names) {
    # What stays in an earlier folder, all of it, for the log
    Write-Warning $Said
    foreach ($name in $Names) { Write-Host "    $name" }
}

function Remove-OldUninstaller([string]$Folder) {
    # An earlier folder that stays keeps no uninstaller: it would take away the install that HKLM names, which is this one
    foreach ($name in 'Uninstall.cmd', 'uninstall.ps1') { [void](Remove-UserFile (Join-Path $Folder $name)) }
}

function Get-MovedAsideNote([string]$InstallDir) {
    # The same for what is in its 'set aside' folder, from this install or one before it (one that stopped has told nobody)
    $aside = Join-Path $InstallDir $SetAsideName
    $names = @(Get-Contents $aside)
    # (one behind a link to another drive has got another name where it is)
    $there = @(foreach ($dir in 'models', 'piper', 'refs') {
        Get-ChildItem -LiteralPath (Join-Path $InstallDir $dir) -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -match " \($SetAsideName\)( \(\d+\))?$" } | ForEach-Object { "$dir\$($_.Name)" }
    })
    if (-not $names.Count -and -not $there.Count) { return '' }
    $where = @(if ($names.Count) { "$(Join-Names $names 5) in $aside" }; if ($there.Count) { "$(Join-Names $there 5) in $InstallDir" }) -join ', '
    return "$($where): not the kit's, and nothing uses it there. Take out what you need and delete the rest"
}

function Copy-VoiceFile([string]$From, [string]$InstallDir, [string]$Rel) {
    # A clip or a Piper voice to its place in the install folder. The player's own that is there by the same name is set aside
    $to = Join-Path $InstallDir $Rel
    if ($From -ieq $to) { return }
    if ((Test-Path -LiteralPath $to) -and -not (Test-KitContent $InstallDir $Rel) -and -not (Test-SameFile $From $to)) {
        Move-Aside $to $InstallDir "it is your own, and another goes there now. To hear yours again, put it back (as administrator)"
    }
    Copy-Item -LiteralPath $From -Destination $to -Force
}

function Remove-KitCode([string]$InstallDir) {
    # The code of earlier kits in the folder this install goes into, each only when it is the kit's (all of its own
    # files are in it): install\ (install.ps1 and common.ps1), server\ (kafka_server.py; only what a kit put there, by
    # name: lexicon edits stay, and so do engines\, the voice engines added by hand, not looked into as one may hold a link,
    # and any other file, such as a copy of the lexicon), venv\ (pyvenv.cfg; only a half-made or broken one, see Test-KeptVenv; another
    # program's is set aside), and start-server.cmd (written again). Not models\, piper\, refs\, python\ or anything else. Never a drive's root.
    if (-not $InstallDir -or -not (Test-Path -LiteralPath $InstallDir -PathType Container)) { return }
    $full = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    if ("$full\" -eq [IO.Path]::GetPathRoot("$full\")) { throw "$InstallDir is a drive's root: install Koaxia TTS into a folder of its own (for example $($full)\$DefaultInstallDirName)" }
    # No kit puts a pyvenv.cfg right in the folder: the Python in python\ would take it for its own (Test-TrustedPython), also
    # one that was there before the folder was locked, long ago
    $stray = Join-Path $full 'pyvenv.cfg'
    if (Test-Path -LiteralPath $stray) { Move-Aside $stray $full "it is not the kit's, and the Python in here would have followed it to another one" }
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
        if ($dir -eq 'venv' -and (Test-TheirVenv $full)) { Move-Aside $path $full "it may be another program's, and the kit's own goes there"; continue }
        $marks = @($ours[$dir] | Where-Object { Test-Path -LiteralPath (Join-Path $path $_) -PathType Leaf })
        if ($dir -eq 'venv' -and -not ($kitHere -or (Test-Path -LiteralPath (Join-Path $path '.kafka-ok')))) { $marks = @() }
        if ($marks.Count -lt $ours[$dir].Count) {
            # (server\ without it holds only what stays: Protect-InstallFolder, or a run that stopped, has cleared it already)
            if ($dir -ne 'server') { Write-Warning "leaving $($path): it does not look like the kit's" }
            continue
        }
        if ($dir -eq 'venv' -and (Test-KeptVenv $path)) { Write-Host '  keeping the Python environment (complete; nothing runs from it now)'; continue }
        if ($dir -eq 'server') {
            $children = @(Get-ChildItem -LiteralPath $path -Force -ErrorAction SilentlyContinue | Where-Object { $KitServerKept -notcontains $_.Name })
            foreach ($child in @($children | Where-Object { Test-KitName $_.Name $KitServerNames })) {
                if ($child.PSIsContainer) { Remove-KitTree $child.FullName } else { Remove-Item -LiteralPath $child.FullName -Force -ErrorAction Stop }
            }
            $kept = @($children | Where-Object { -not (Test-KitName $_.Name $KitServerNames) } | ForEach-Object { $_.Name })
            if ($kept.Count) { Write-Host "  keeping what is not the kit's in $($path): $($kept -join ', ')" }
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

function Get-HalfCopies([string]$InstallDir) {
    # Half copies in the install folder, up to all the voice models: a move to here was stopped, and the next one did not go on
    # with it (it came from another folder first, say). Nothing through a link
    foreach ($name in $KitFolderNames + $SetAsideName) { Join-Path $InstallDir "$name.copying" | Where-Object { Test-Path -LiteralPath $_ } }
    foreach ($dir in 'models', 'piper', 'refs', 'server') {
        $path = Join-Path $InstallDir $dir
        if (Test-NoReparsePoint $path) { Get-ChildItem -LiteralPath $path -Filter '*.copying' -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName } }
    }
}
function Remove-HalfCopies([string]$InstallDir) {
    # (one in use goes next time)
    foreach ($half in @(Get-HalfCopies $InstallDir)) {
        try { if (Test-Path -LiteralPath $half -PathType Container) { Remove-KitTree $half } else { Remove-Item -LiteralPath $half -Force -ErrorAction Stop } } catch { }
    }
}

function Get-RoomFor([string]$InstallDir, [bool]$SmallKit) {
    # What an install into $InstallDir needs on its drive and what is free there, in whole GB: @{ Drive; Needs; Free }. What is there
    # already, or in an earlier install folder on the same drive that moves here (step 2), needs no room: the voice models, and for
    # the small update the Python environment, which it keeps. What the new folder lacks and one on another drive has is copied, in
    # the order they move in. Half copies go before anything big comes (Remove-HalfCopies).
    $drive = [IO.Path]::GetPathRoot($InstallDir)
    $earlier = @(Get-EarlierKitFolders $InstallDir)
    $folders = @(@($InstallDir) + $earlier | Where-Object { [IO.Path]::GetPathRoot($_) -ieq $drive })
    $has = { param([string]$Rel) @($folders | Where-Object { Test-Path -LiteralPath (Join-Path $_ $Rel) }).Count -gt 0 }
    $kitModel = 'Qwen--Qwen3-TTS-12Hz-1.7B-Base'
    $needs = if (-not (& $has 'models')) { 13 } elseif ($SmallKit -and (& $has 'venv\.kafka-ok') -and (& $has "models\$kitModel\model.safetensors")) { 1 } else { 7 }
    $kits = 0   # (GB of the kit's own that are copied: its environment has 6, its voice model 5)
    $own = 0    # (bytes of the player's models that are)
    $known = @(Get-ChildItem -LiteralPath (Join-Path $InstallDir 'models') -Force -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
    $whole = Test-WholeVenv (Join-Path $InstallDir 'venv')
    foreach ($from in $earlier) {
        $copied = [IO.Path]::GetPathRoot($from) -ine $drive
        if (-not $whole -and (Test-WholeVenv "$from\venv")) { $whole = $true; if ($copied) { $kits += 6 } }
        foreach ($model in @(Get-ChildItem -LiteralPath "$from\models" -Directory -Force -ErrorAction SilentlyContinue | Where-Object { $known -notcontains $_.Name -and -not (Test-LinkPath $_.FullName) })) {
            $known += $model.Name
            if (-not $copied) { continue }
            if ($model.Name -eq $kitModel) { $kits += 5; continue }
            foreach ($file in @(Get-ChildItem -LiteralPath $model.FullName -Recurse -File -Force -ErrorAction SilentlyContinue)) { $own += $file.Length }
        }
    }
    if ($kits) { $needs = [Math]::Max($needs, $kits + 2) }
    $needs += [Math]::Round($own / 1GB)
    $free = (New-Object IO.DriveInfo $drive).AvailableFreeSpace
    foreach ($half in @(Get-HalfCopies $InstallDir)) {
        foreach ($file in @(Get-ChildItem -LiteralPath $half -Recurse -File -Force -ErrorAction SilentlyContinue)) { $free += $file.Length }
    }
    return @{ Drive = $drive; Needs = $needs; Free = [Math]::Floor($free / 1GB) }
}

# ---- An install folder with other things in it: only the kit's own goes ---------------------------------------------
# Uninstall takes an install folder away whole only when nothing in it is the player's or another program's
# (Get-PlayersThings). From any other, Remove-KitParts takes the kit's own.

function Test-LexiconEdited([string]$Folder) {
    # Whether server\lexicon.txt in an install folder is not the one its kit brought (or there is none to compare it with)
    $lexicon = Join-Path $Folder 'server\lexicon.txt'
    if (-not (Test-Path -LiteralPath $lexicon -PathType Leaf)) { return $false }
    return (-not (Test-SameFile $lexicon (Join-Path $Folder 'server\lexicon.default.txt')))
}

function Get-PlayersThings([string]$Folder) {
    # What in an install folder is not the kit's own, by its path in there: what no kit put in it, and among the kit's folders
    # voice models, clips and Piper voices that are not the kit's (also one by the name of the kit's), lexicon edits, voice
    # engines, and other files in server\. A folder of those that is a link is named, never looked into.
    $mine = @(Get-OthersInside $Folder) + @(Get-ExtrasInside $Folder 'server') + @(Get-ExtrasInside $Folder 'assets')
    foreach ($dir in 'models', 'piper', 'refs', 'server\engines') {
        $path = Join-Path $Folder $dir
        if (-not (Test-Path -LiteralPath $path)) { continue }
        if (-not (Test-NoReparsePoint $path)) { $mine += $dir; continue }
        foreach ($entry in @(Get-ChildItem -LiteralPath $path -Force -ErrorAction SilentlyContinue)) {
            $rel = "$dir\$($entry.Name)"
            # (X.new and X.copying are what a copy left when it was stopped)
            $half = $rel -like 'models\*.copying' -or ($rel -match '\.(new|copying)$' -and $KitContent.ContainsKey(($rel -replace '\.(new|copying)$', '')))
            if (-not $half -and -not (Test-KitContent $Folder $rel) -and $WindowsFileNames -notcontains $entry.Name) { $mine += $rel }
        }
    }
    if ((Test-NoReparsePoint (Join-Path $Folder 'server')) -and (Test-LexiconEdited $Folder)) { $mine += 'server\lexicon.txt' }
    return $mine   # callers take it with @()
}

function Test-KitsVenv([string]$Folder) {
    # Whether venv\ in an install folder is the kit's environment: it has the kit's mark, it is what was left of one when a file in
    # it was in use (no pyvenv.cfg any more, as in one that conda or an old virtualenv makes, but those have a Python in them), or it
    # is not finished yet: made from the Python of the installed kit (also when a move that stopped has told it so), or from the one
    # beside it with nothing else there. In a folder that the kit has left, a program that shares it may have made one of its own
    $venv = Join-Path $Folder 'venv'
    $has = { param([string[]]$Names) @($Names | Where-Object { Test-Path -LiteralPath (Join-Path $venv $_) }).Count -gt 0 }
    if (& $has '.kafka-ok') { return $true }
    if (-not (& $has 'pyvenv.cfg')) { return ((& $has 'Scripts', 'Lib') -and -not (& $has 'python.exe', 'conda-meta', 'Lib\os.py')) }
    $python = (Get-VenvHome $venv).TrimEnd('\')
    $installed = "$(Get-RegValue $SettingsKey 'InstallDir')".TrimEnd('\')
    if ($installed -and $python -ieq "$installed\python") { return $true }
    return ($python -ieq (Join-Path $Folder 'python') -and -not @(Get-OthersInside $Folder | Where-Object { $_ -ne $SetAsideName }).Count)
}

function Test-KitProgram([string]$Folder) { return (Test-Path -LiteralPath (Join-Path $Folder 'server\kafka_server.py')) }
function Test-TheirVenv([string]$Folder) {
    # Whether venv\ in an install folder may be another program's: it is not the kit's, and there are other things than the kit's in
    # the folder, or the kit's program has left it. (Else it may be what a stopped install of an old kit made from a Python of the PC's)
    if (-not (Test-Path -LiteralPath (Join-Path $Folder 'venv')) -or (Test-KitsVenv $Folder)) { return $false }
    return ((-not (Test-KitProgram $Folder) -and @(Get-MovedFrom) -contains $Folder) -or @(Get-OthersInside $Folder | Where-Object { $_ -ne $SetAsideName }).Count -gt 0)
}

function Test-TheirPython([string]$Folder) {
    # Whether python\ in an install folder may be another program's: there are other things than the kit's in the folder, and
    # the kit's environment was not made from that Python
    $python = Join-Path $Folder 'python'
    return [bool]((Test-Path -LiteralPath $python) -and @(Get-OthersInside $Folder | Where-Object { $_ -ne $SetAsideName }).Count -and
        -not ((Test-KitsVenv $Folder) -and (Get-VenvHome (Join-Path $Folder 'venv')).TrimEnd('\') -ieq $python))
}

function Get-Contents([string]$Folder) {
    # What is in an install folder, by its path in there: right in it, and in its folders for models, voices, clips and code
    foreach ($entry in @(Get-ChildItem -LiteralPath $Folder -Force -ErrorAction SilentlyContinue)) {
        if ($entry.Name -notin 'models', 'piper', 'refs', 'server' -or -not $entry.PSIsContainer -or (Test-LinkPath $entry.FullName)) { $entry.Name; continue }
        foreach ($inner in @(Get-ChildItem -LiteralPath $entry.FullName -Force -ErrorAction SilentlyContinue)) { "$($entry.Name)\$($inner.Name)" }
    }
}

function Get-KitParts([string]$Folder, [string[]]$Keep = @(), [switch]$KitsPython) {
    # The kit's own in an install folder, by full path: each thing by its name and only when it is the kit's (Get-PlayersThings
    # names the rest), and nothing through a link. What marks the folder as the kit's comes last: when taking them away is closed
    # half way, the next run still knows it. $Keep: files and folders right in $Folder to leave out. -KitsPython: python\ is the
    # kit's (the environment that says so has moved).
    $mine = @(Get-PlayersThings $Folder)
    $go = @(Get-ChildItem -LiteralPath $Folder -File -Force -ErrorAction SilentlyContinue | Where-Object { ((Test-KitName $_.Name $KitFileNames) -or (Test-KitRuntime $_.FullName)) -and $Keep -notcontains $_.Name } |
        ForEach-Object { $_.FullName })
    # (python\ first: the environment tells whose it is)
    if ($KitsPython -or -not (Test-TheirPython $Folder)) { $go += Join-Path $Folder 'python' }
    if (Test-KitsVenv $Folder) { $go += Join-Path $Folder 'venv' }
    $go += @($KitFolderNames + $SetAsideName | ForEach-Object { Join-Path $Folder "$_.copying" })
    foreach ($dir in 'models', 'piper', 'refs', 'server', 'install') {
        $path = Join-Path $Folder $dir
        if (-not (Test-Path -LiteralPath $path -PathType Container) -or -not (Test-NoReparsePoint $path) -or $Keep -contains $dir) { continue }
        if ($dir -eq 'install') { if (@(Get-OthersInside $Folder) -notcontains 'install') { $go += $path }; continue }
        # (lexicon.default.txt last: it tells that lexicon.txt is the kit's)
        foreach ($entry in @(Get-ChildItem -LiteralPath $path -Force -ErrorAction SilentlyContinue | Sort-Object { $_.Name -eq 'lexicon.default.txt' })) {
            if ($mine -notcontains "$dir\$($entry.Name)" -and $entry.Name -ne 'engines') { $go += $entry.FullName }
        }
    }
    $assets = Join-Path $Folder 'assets'
    if ((Test-Path -LiteralPath $assets) -and @(Get-LinksInside $assets).Count -eq 0 -and (Test-NoReparsePoint $assets)) {
        $go += @(Get-ChildItem -LiteralPath $assets -Recurse -File -Force -ErrorAction SilentlyContinue |
            Where-Object { ($_.FullName.Substring($assets.Length + 1) -replace '\.new$', '') -match $KitAssetNames } | ForEach-Object { $_.FullName })
    }
    # (just before them what an uninstall runs from: one that was closed can be started again)
    $marks = @(@('Uninstall.cmd', 'uninstall.ps1', 'common.ps1') + $KitMarks | ForEach-Object { Join-Path $Folder $_ })
    return @(@($go | Where-Object { $marks -notcontains $_ }) + @($marks | Where-Object { $go -contains $_ }) | Where-Object { Test-Path -LiteralPath $_ })   # callers take it with @()
}

function Remove-KitParts([string]$Folder, [string[]]$Keep = @(), [switch]$KitsPython, [switch]$Again) {
    # The kit's own (Get-KitParts) out of an install folder that stays; then the folders that are empty by then, $Folder itself
    # among them. Never throws: what is in use stays, and is named. -Again: the next install comes back to it, so with something
    # in use what marks the folder as the kit's stays too, and with its Python the environment that says so.
    $full = [IO.Path]::GetFullPath($Folder)
    $root = -not (Split-Path $full -Parent)
    if (-not $root) { $full = $full.TrimEnd('\') }   # (D: without its backslash is the folder this runs in)
    $inUse = @()
    foreach ($path in @(Get-KitParts $full $Keep -KitsPython:$KitsPython)) {
        $tells = @($KitMarks | ForEach-Object { Join-Path $full $_ }) + @(if ($inUse -contains (Join-Path $full 'python')) { Join-Path $full 'venv' })
        if ($Again -and $inUse.Count -and $tells -contains $path) { continue }
        try {
            if (Test-Path -LiteralPath $path -PathType Container) { Remove-MarkedFolder $path '.kafka-ok' -ForGood:(-not $Again) }   # (of the environment)
            elseif (Test-NoReparsePoint $path) { Remove-Item -LiteralPath $path -Force -ErrorAction Stop }
        } catch { $inUse += $path }
    }
    if ($inUse.Count) { Write-Warning "still in use, and left: $(Join-Names $inUse). $(if ($Again) { 'The next install takes it away.' } else { 'Delete it by hand once nothing uses it.' })" }
    foreach ($dir in 'assets\voice', 'assets\fonts', 'assets', 'models', 'piper', 'refs', 'server\engines', 'server', '') {
        if (-not $dir -and $root) { continue }
        $path = if ($dir) { Join-Path $full $dir } else { $full }
        # (only an empty one goes; one with something in it is left, and so is a link)
        if ((Test-Path -LiteralPath $path -PathType Container) -and (Test-NoReparsePoint $path)) { try { [IO.Directory]::Delete($path, $false) } catch { } }
    }
}

function Remove-MarkedFolder([string]$Folder, [string[]]$Marks = @(), [switch]$ForGood) {
    # A folder of the kit's, whole, in an order that leaves no doubt when a file of it is in use or the window is closed half way.
    # What tells that it is the kit's ($Marks, right in it) goes last, and only once all the rest has: the next run knows it again
    # and finishes this. A python.exe goes first (an environment's is in Scripts): half a Python does not pass for one. In an install
    # folder the environment goes before the Python it was made from, each in this order. -ForGood (uninstall): nothing comes back to
    # finish it, so all goes that can. Throws when something is in use.
    # It is held in place meanwhile: where others can rename it, they could put a link to another folder there.
    Import-UserFileCode
    $held = [KafkaKit.UserFile]::Hold($Folder)
    if (-not $held) {
        # (it is a link, which goes as one, or it cannot be held; but never through a link that is above it by now)
        if (-not (Test-LinkPath $Folder) -and -not (Test-NoReparsePoint $Folder)) { throw "$Folder is reached through a link now" }
        Remove-KitTree $Folder
        return
    }
    try {
        $inUse = @()
        foreach ($turn in 'first', 'then', 'last') {
            $now = @(Get-ChildItem -LiteralPath $Folder -Force -ErrorAction SilentlyContinue |
                Where-Object { $turn -eq $(if ($_.Name -in 'python.exe', 'Scripts') { 'first' } elseif ($Marks -contains $_.Name) { 'last' } else { 'then' }) } |
                Sort-Object { if ($_.Name -eq 'venv') { 0 } elseif ($_.Name -eq 'python') { 1 } else { 2 } })
            foreach ($entry in $now) {
                try {
                    if (-not $entry.PSIsContainer) { Remove-Item -LiteralPath $entry.FullName -Force -ErrorAction Stop }
                    elseif ($entry.Name -in 'venv', 'python') { Remove-MarkedFolder $entry.FullName '.kafka-ok' -ForGood:$ForGood }
                    else { Remove-KitTree $entry.FullName }
                } catch { $inUse += $entry.FullName }
            }
            if ($inUse.Count -and -not $ForGood) { break }
        }
        if ($inUse.Count) { throw "$(Join-Names $inUse) is still in use" }
    } finally { $held.Dispose() }
    Invoke-Again { [IO.Directory]::Delete($Folder, $false) }   # (empty by now)
}

function Remove-InstallerData {
    # What the app's own installer (InstallerEngine rust) keeps in C:\ProgramData\KafkaTTS: the kit an update downloaded, up to
    # 14 GB when it stopped, and its temporary files. The log and a copy of the Wine key stay. Only while nobody but
    # administrators could change that folder: any account may make one there first.
    $data = Join-Path $env:ProgramData 'KafkaTTS'
    if (-not (Test-Path -LiteralPath $data) -or -not (Test-NoReparsePoint $data) -or -not (Test-AdminOnlyAcl $data)) { return }
    foreach ($entry in @(Get-ChildItem -LiteralPath $data -Force -ErrorAction SilentlyContinue | Where-Object { $_.Name -in 'update', 'tmp' -or $_.Name -match '^(setup|removed)-\d' })) {
        try {
            if ($entry.PSIsContainer) { Remove-KitTree $entry.FullName } else { Remove-Item -LiteralPath $entry.FullName -Force -ErrorAction Stop }
        } catch { Write-Warning "still in use, and left: $($entry.FullName). Delete it by hand once nothing uses it." }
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

function Get-LinkedInstall([string]$Folder) {
    # The install behind $Folder when that is a link: a player with little room on C: may have moved the kit's folder to another
    # drive and left a link to it. '' when it is no link, when no install is behind it, or when others than administrators could
    # have made it: they could send the installer to a folder of theirs.
    if (-not (Test-LinkPath $Folder)) { return '' }
    $parent = Split-Path $Folder -Parent
    if (-not $parent -or -not (Test-NoReparsePoint $parent) -or -not (Test-LockedPath $parent)) { return '' }
    $real = Get-RealPath $Folder   # (this has loaded KafkaKit.UserFile)
    $own = [KafkaKit.UserFile]::LinkSecurity($Folder)
    if (-not $own) { return '' }
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetSecurityDescriptorBinaryForm($own)
    if ((Test-LockedAcl $acl) -and $real -match '^[A-Za-z]:\\.' -and (Test-KitFolder $real)) { return $real }
    return ''
}

function Resolve-KitInstallDir([string]$Requested) {
    # The folder this install goes into, full and without a trailing backslash. -InstallDir always wins. Without
    # it: the folder the kit is installed in (HKLM InstallDir) when the player chose it, or where that one leads when it is a
    # link (Get-LinkedInstall); with none, or earlier kits' default (Program Files\KafkaTTS, whatever its case), or one on a
    # drive that is not there (Save-InstallElsewhere), Program Files\Koaxia TTS.
    if ($Requested -and $Requested.Trim()) { return [IO.Path]::GetFullPath($Requested.Trim()).TrimEnd('\') }
    $new = Get-DefaultInstallDir
    $registered = "$(Get-RegValue $SettingsKey 'InstallDir')".Trim()
    if (-not $registered) { return $new }
    try { $full = [IO.Path]::GetFullPath($registered).TrimEnd('\') } catch { return $new }
    $real = Get-LinkedInstall $full
    if ($real -and -not (Get-InstallFolderProblem $real)) { return $real }
    if ($full -ieq (Get-LegacyDefaultInstallDir).TrimEnd('\') -or -not (Test-Path -LiteralPath ([IO.Path]::GetPathRoot($full)))) { return $new }
    return $full
}

function Get-MovedFrom {
    # Earlier install folders that still have something to move (HKLM MovedFrom): a move to another drive was stopped, or
    # something in one was in use
    return @(@(Get-RegValue $SettingsKey 'MovedFrom') | Where-Object { "$_" -match '^[A-Za-z]:\\.' } | ForEach-Object { "$_" })
}
function Save-MovedFrom([string[]]$Folders) {
    # They move in this order, each once
    $list = @()
    foreach ($folder in $Folders) { if ($folder -and $list -notcontains $folder) { $list += $folder } }
    if ($list.Count) {
        Confirm-Key $SettingsKey
        Set-ItemProperty -LiteralPath $SettingsKey -Name 'MovedFrom' -Value ([string[]]$list) -Type MultiString
    } elseif (@(Get-MovedFrom).Count) { Remove-ItemProperty -LiteralPath $SettingsKey -Name 'MovedFrom' }
}
function Set-MovedFrom([string]$Folder, [bool]$SomethingLeft) {
    if ($SomethingLeft) { Save-MovedFrom (@(Get-MovedFrom) + $Folder) } else { Save-MovedFrom @(Get-MovedFrom | Where-Object { $_ -ine $Folder }) }
}

function Save-MoveOrder([string[]]$MoveFrom) {
    # All of them are remembered before the first one moves, in this order: one around another is known only through that one. (With
    # no install in HKLM there is only the usual folder, which is looked into anyway)
    if (Test-Path -LiteralPath $SettingsKey) { Save-MovedFrom (@($MoveFrom) + @(Get-MovedFrom)) }
}

function Save-InstallElsewhere {
    # An earlier install on a drive that is not plugged in: this one takes its place in HKLM, and an update looks into it later
    $registered = "$(Get-RegValue $SettingsKey 'InstallDir')".Trim().TrimEnd('\')
    if ($registered -notmatch '^[A-Za-z]:\\.' -or (Test-Path -LiteralPath ([IO.Path]::GetPathRoot($registered)))) { return }
    $script:EarlierLeft += $registered
    Set-MovedFrom $registered $true
    Write-Warning "the earlier install is in $registered, on a drive that is not there now. An update looks into it once the drive is back."
}

function Get-EarlierKitFolders([string]$InstallDir) {
    # The folders an earlier install of the kit is in that this install moves into $InstallDir: the registered one
    # (HKLM InstallDir) and the folder around it (the window of 0.13.4 and 0.13.5 made a second install in there), those a move
    # left something in (HKLM MovedFrom) and earlier kits' default (Program Files\KafkaTTS), each when it is there, is the
    # kit's, is not $InstallDir and is not a drive's root. One that is a link: the install it leads to (Get-LinkedInstall).
    # One may be inside the other: a player may choose a folder inside the one it is in now. They move in this order, the newest
    # first: what it brings stays, and the same by another one is named.
    $to = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    $found = @()
    $registered = "$(Get-RegValue $SettingsKey 'InstallDir')".Trim()
    $around = if ($registered -match '^[A-Za-z]:\\.') { Split-Path $registered -Parent } else { '' }
    foreach ($candidate in @($registered, $around) + @(Get-MovedFrom) + @(Get-LegacyDefaultInstallDir)) {
        if (-not $candidate) { continue }
        try { $full = [IO.Path]::GetFullPath($candidate).TrimEnd('\') } catch { continue }
        if ("$full\" -eq [IO.Path]::GetPathRoot("$full\")) { continue }
        $real = Get-LinkedInstall $full
        if ($real) { $full = $real }
        if ($full -ieq $to -or $found -contains $full) { continue }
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
    # A path that is $From or inside it: at the start of the value or after a space, then a backslash, a space or the end. Not
    # one that is in $To already: $To may be inside $From, or its name with more behind it (Koaxia TTS beside Koaxia), and this
    # is asked twice in a move (its Python goes first)
    $old = $From.TrimEnd('\'); $new = $To.TrimEnd('\')
    $there = if ($new.Length -gt $old.Length -and $new.StartsWith($old, [StringComparison]::OrdinalIgnoreCase)) { '(?!' + [regex]::Escape($new.Substring($old.Length)) + '(?:\\|$))' } else { '' }
    $inside = New-Object Text.RegularExpressions.Regex(('(?:^|(?<=\s))' + [regex]::Escape($old) + $there + '(?=\\|\s|$)'),
        [Text.RegularExpressions.RegexOptions]::IgnoreCase)
    $newPrefix = $new.Replace('$', '$$')   # a replacement pattern: $ is doubled
    $changed = $false
    $lines = @()
    foreach ($line in @(Get-Content -LiteralPath $cfg -Encoding UTF8 -ErrorAction Stop)) {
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
    Write-Whole $cfg (($lines -join "`r`n") + "`r`n") (New-Object Text.UTF8Encoding($false))
    return $true
}

function Invoke-Again([scriptblock]$Do) {
    # Something with a file or folder that an antivirus may hold for a moment: tried for some 3 seconds
    for ($try = 1; $true; $try++) { try { & $Do; return } catch { if ($try -ge 5) { throw }; Start-Sleep -Milliseconds 600 } }
}

function Write-Whole([string]$Path, [string]$Text, [Text.Encoding]$Encoding) {
    # A file in the install folder that is whole at every moment: written beside its place, as a new file, then put there
    [IO.File]::Delete("$Path.new")
    [IO.File]::WriteAllText("$Path.new", $Text, $Encoding)
    Invoke-Again { if (Test-Path -LiteralPath $Path) { [IO.File]::Replace("$Path.new", $Path, [NullString]::Value) } else { [IO.File]::Move("$Path.new", $Path) } }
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

function Move-ByName([string]$From, [string]$To) {
    # A file or folder (a link as a link) to another place on the same drive
    Invoke-Again { if (Test-Path -LiteralPath $From -PathType Container) { [IO.Directory]::Move($From, $To) } else { [IO.File]::Move($From, $To) } }
}

function Move-KitItem([string]$Item, [string]$Target, [switch]$ResetAcl, [scriptblock]$Placed = { }) {
    # One file or folder of an earlier install into this one: renamed on the same drive (a link is moved as a link,
    # never followed), else copied whole beside its place, put there, and only then removed: a copy that stops part way
    # leaves the old one whole. One with a link in it stays. $ResetAcl: what moved is administrators' and takes the new
    # folder's permissions. $Placed runs once it has its new place, before the old one goes. $true when it moved; never throws.
    try {
        $parent = Split-Path $Target -Parent
        if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
        $isDir = Test-Path -LiteralPath $Item -PathType Container
        if ([IO.Path]::GetPathRoot($Item) -ieq [IO.Path]::GetPathRoot($Target)) {
            Move-ByName $Item $Target
            & $Placed | Out-Null
        } elseif (Test-LinkPath $Item) {
            Write-Warning "not moving $($Item): it is a link to another folder, which cannot go to another drive (what it points at stays)"
            return $false
        } elseif ($isDir) {
            $links = @(Get-LinksInside $Item)
            if ($links.Count) { throw "it holds a link, which cannot go to another drive: $($links[0])" }
            $part = "$Target.copying"
            Remove-KitTree $part   # of a run that stopped
            try { Copy-FolderWhole $Item $part; Move-ByName $part $Target } catch { $why = $_.Exception.Message; try { Remove-KitTree $part } catch { }; throw $why }
            & $Placed | Out-Null
            try { Remove-MarkedFolder $Item '.kafka-ok' } catch { }   # what is in use there stays until the old folder goes
        } else {
            Copy-Item -LiteralPath $Item -Destination "$Target.copying" -Force
            Move-ByName "$Target.copying" $Target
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
            # The owner first: a rename keeps it, and an owner may always change a file's permissions
            $icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
            Invoke-Quiet { & $icacls $Target /setowner '*S-1-5-32-544' /T /C /L /Q } | Out-Null
            Invoke-Quiet { & $icacls $Target /reset /T /C /L /Q } | Out-Null
        }
        return $true
    } catch {
        Write-Warning "could not move $Item to $($Target): $($_.Exception.Message) (it stays where it is; the install carries on)"
        return $false
    }
}

function Test-SameFile([string]$One, [string]$Other) {
    # Whether two files hold the same. (Not by their sizes alone: a copy that was stopped part way has the whole size already.)
    $files = @(Get-Item -LiteralPath $One, $Other -Force -ErrorAction SilentlyContinue | Where-Object { -not $_.PSIsContainer })
    if ($files.Count -ne 2 -or $files[0].Length -ne $files[1].Length) { return $false }
    return ((Get-Sum $One) -eq (Get-Sum $Other))
}

function Get-LostWith([string]$Old, [string]$New) {
    # What would be lost with $Old, a file or a folder: each file, link or folder in it that $New, the same one of this install,
    # does not have by that path (or has with something else in it), by its full path. What $New has through a link does not
    # count: that may lead back into $Old. A folder that cannot be read counts as lost.
    # (a link is no loss when $New has one to the same place, or is that place)
    $sameLink = { param([string]$One, [string]$Other) $leads = Get-RealPath $One; $leads -and (Test-Path -LiteralPath $Other) -and $leads -ieq (Get-RealPath $Other) }
    if (Test-LinkPath $Old) { if (& $sameLink $Old $New) { return }; return $Old }   # (what a link points at stays, but not the way to it)
    if (-not (Test-Path -LiteralPath $Old -PathType Container)) { if ((Test-NoReparsePoint $New) -and (Test-SameFile $Old $New)) { return }; return $Old }
    # (what huggingface_hub keeps beside a model it downloaded is not the player's: here, beside the kit's own)
    $skip = if (Test-KitContent (Split-Path (Split-Path $Old -Parent) -Parent) "models\$(Split-Path $Old -Leaf)") { @('.cache', '.gitattributes', 'README.md') } else { @() }
    $lost = New-Object Collections.Generic.List[string]
    $todo = New-Object Collections.Generic.Queue[string]
    $todo.Enqueue('')
    while ($todo.Count) {
        $at = $todo.Dequeue()
        $folder = if ($at) { Join-Path $Old $at } else { $Old }
        $there = if ($at) { Join-Path $New $at } else { $New }
        try { $entries = @(Get-ChildItem -LiteralPath $folder -Force -ErrorAction Stop) } catch { $lost.Add($folder); continue }
        if ($entries.Count -and (-not (Test-Path -LiteralPath $there -PathType Container) -or -not (Test-NoReparsePoint $there))) { $lost.Add($folder); continue }
        foreach ($entry in $entries) {
            $rel = if ($at) { Join-Path $at $entry.Name } else { $entry.Name }
            $link = Test-LinkPath $entry.FullName
            if ($skip -contains $rel -or $WindowsFileNames -contains $entry.Name) { continue }
            if ($entry.PSIsContainer -and -not $link) { $todo.Enqueue($rel); continue }
            $here = Join-Path $New $rel
            $same = if ($link) { & $sameLink $entry.FullName $here } else { (Test-NoReparsePoint $here) -and (Test-SameFile $entry.FullName $here) }
            if (-not $same) { $lost.Add($entry.FullName) }
        }
    }
    return $lost.ToArray()   # callers take it with @()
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
$KitKeptItems = @('models', 'piper', 'refs', 'python', 'venv', 'kafka_sapi.dll', 'server\lexicon.txt', 'server\lexicon.default.txt', $SetAsideName)

function Move-AddedEngines([string]$From, [string]$To, [bool]$Trusted) {
    # The voice engines added by hand in an earlier install folder ($From) into this install's ($To), one by one, each
    # with everything in it. One that cannot move stays whole where it is, and so does $From: when $To has one of the same
    # name (neither replaces the other), when it is in use, and when it is or holds a link and would have to be copied to
    # another drive. When users can change $From (not $Trusted: on a drive without permissions) none is touched: an engine's
    # code runs with the TTS server, so the player looks at it and copies it over. Returns what moved and the paths of what
    # did not.
    $result = [pscustomobject]@{ Moved = @(); NotMoved = @() }
    $old = Join-Path $From 'server\engines'
    $new = Join-Path $To 'server\engines'
    if (-not (Test-Path -LiteralPath $old)) { return $result }
    $direct = Test-NoReparsePoint $old
    if ($direct -and -not @(Get-LostWith $old $new).Count) { return $result }   # (the player has copied them over, say)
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
            if (-not @(Get-LostWith $engine.FullName $target).Count) { continue }
            Write-Warning "not moving the voice engine $($engine.FullName): $new has another one called $($engine.Name), and neither replaces the other"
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
        Remove-KitTree $Part   # of a run that stopped
        New-Item -ItemType Directory -Force -Path $Part, (Split-Path $Target) | Out-Null
        if (Test-Path -LiteralPath $Item -PathType Container) {
            Copy-FolderWhole $Item $copy
        } else {
            Copy-Item -LiteralPath $Item -Destination $copy
        }
        Move-ByName $copy $Target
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
    foreach ($engine in @(Get-AddedEngines $To | Where-Object { $_.On -or $_.Off })) {
        $manifest = Join-Path $To "server\engines\$($engine.Name)\engine.json$(if ($engine.Off) { '.off' })"
        $said = "$(Get-Content -LiteralPath $manifest -Raw -ErrorAction SilentlyContinue)".Replace('\\', '\').Replace('/', '\')
        if ($said.IndexOf("$From\", [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            Write-Warning "the voice engine $($engine.Name) names the folder that moved: in $manifest, change $From to $To"
        }
    }
}


$script:EarlierLeft = @()   # earlier install folders that are still there, by path
$script:TheirPython = $false   # whether python\ in the install folder may be another program's (Remove-EarlierKits asks)

function Copy-EditedLexicon([string]$From, [string]$To) {
    # The player's word list out of an earlier folder that nothing may move from (others can change it, or a link leads to it),
    # into the install folder $To that has none. It is only text, and is read through a handle, so nobody can put a link to
    # another file in its place. $true when it came along; never throws.
    try {
        $target = Join-Path $To 'server\lexicon.txt'
        if ((Test-Path -LiteralPath $target) -or -not (Test-LexiconEdited $From)) { return $false }
        $at = [long]0
        $bytes = Read-UserFile (Join-Path $From 'server\lexicon.txt') ([ref]$at) 1048577
        if (-not $bytes -or $bytes.Length -gt 1048576 -or $bytes -contains 0) { return $false }
        [void](Protect-InstallFolder $To)
        New-Item -ItemType Directory -Force -Path (Split-Path $target -Parent) | Out-Null
        [IO.File]::WriteAllBytes($target, $bytes)
        return $true
    } catch { return $false }
}

function Test-VenvWaits([string]$Folder, [string]$Python) {
    # Whether an environment that was made from $Python is still in an earlier folder, where a run that stopped left it. (That folder
    # may be on a drive that is not there, and others may be able to change it: it has not been locked yet)
    $venv = "$Folder\venv"
    return ((Test-Path -LiteralPath $venv) -and (Test-NoReparsePoint $venv) -and (Test-OnlyAdminsChange $Folder) -and (Get-VenvHome $venv).TrimEnd('\') -ieq $Python)
}

function Clear-VenvPlaces([string]$From, [string]$To, [bool]$KitsVenv) {
    # Before things move from $From to $To: an environment and the Python that its pyvenv.cfg names belong together. When $To has no
    # whole environment, what is left of one gives way to the one that comes (another program's, not $KitsVenv, is set aside). When the
    # environment that is there then, or one that comes later from another earlier folder, names the Python in $From, that one has to
    # come: the kit's own python\ gives way, and another program's is set aside. In any other case only what is left of a python\ gives
    # way to a whole one.
    $python = Join-Path $From 'python'
    $there = Join-Path $To 'python'
    $venv = Join-Path $To 'venv'
    $comes = (Test-WholeVenv (Join-Path $From 'venv')) -and -not (Test-WholeVenv $venv)
    if ($comes -and (Test-Path -LiteralPath $venv)) {
        if ($KitsVenv) { Remove-MarkedFolder $venv '.kafka-ok' } else { Move-Aside $venv $To "it may be another program's, and the kit's own goes there" }
    }
    if (-not (Test-Path -LiteralPath $there) -or -not (Test-Path -LiteralPath (Join-Path $python 'python.exe'))) { return }
    $needed = (Get-VenvHome (Join-Path $(if ($comes) { $From } else { $To }) 'venv')).TrimEnd('\') -ieq $python -or
        (-not $comes -and -not (Test-WholeVenv $venv) -and @(Get-MovedFrom | Where-Object { $_ -ine $From -and (Test-VenvWaits $_ $python) -and (Test-WholeVenv "$_\venv") }).Count -gt 0)
    if (Test-TheirPython $To) {
        if ($needed) { Move-Aside $there $To "it may be another program's, and the kit's own goes there"; $script:TheirPython = $false }
    } elseif ($needed -or -not (Test-Path -LiteralPath (Join-Path $there 'python.exe'))) { Remove-MarkedFolder $there }
}

function Move-EarlierKitFolder([string]$From, [string]$To) {
    # An earlier install folder ($From, one of Get-EarlierKitFolders) into this install's ($To). Runs in Remove-EarlierKits once
    # nothing of an earlier kit runs, before Remove-KitCode. Only a folder that is the kit's (Test-KitFolder) with no link on
    # the way to it, into a folder the installer may install into.
    #  - $To not there: the whole folder is renamed (Program Files to Program Files on one drive; else as below). Not one with
    #    other things in it, unless it has the kit's own name: a game's folder with the kit in it stays the game's.
    #  - $To there: what it lacks of $KitKeptItems moves (single models, clips and Piper voices too), other files in server\ and
    #    the voice engines added by hand (Move-AddedEngines). Then what is left of $From goes: whole (Remove-KitTree, never
    #    following a link), or only the kit's own (Remove-KitParts) when something in it is not the kit's. When something of the
    #    player's could not move, or $To has another one by the same name, $From stays, but for its uninstaller. All that did not
    #    move is named, and the next install looks again (MovedFrom).
    #  - Out of another program's folder: the same, but only what has a name of the kit's (or a model named as the installer names
    #    one). Its models\, piper\ and server\ may hold that program's things too.
    # The venv's pyvenv.cfg then names the new folder, and the voice's COM class points at the bridge DLL there, so
    # WoW's voice keeps working even if the install stops before step 5.
    # A $From that others could change is locked first, as an install folder is (Protect-InstallFolder): the kit's venv\, python\
    # and other code go, its voice engines are turned off, and nobody can put a link on the way while things move out by
    # their path. One that cannot be locked stays whole. On a drive without permissions (exFAT) nothing can be locked, but no
    # link can be made there either: code stays, and nothing that is or holds a link moves (Test-KitItemLinked).
    # Says what moved, and never throws: what cannot move stays, and the install carries on into $To (the models are
    # copied or downloaded again). $true when something moved.
    try {
        $src = [IO.Path]::GetFullPath($From).TrimEnd('\')
        $dst = [IO.Path]::GetFullPath($To).TrimEnd('\')
    } catch { Write-Warning "not moving $From to $($To): $($_.Exception.Message)"; return $false }
    $stays = {
        param([string]$Why)
        $real = Get-RealPath $src
        $mine = @(Get-PlayersThings $real)
        if (Copy-EditedLexicon $real $dst) {
            Write-Host "  copied your lexicon.txt from $src to $dst"
            $mine = @($mine | Where-Object { $_ -ne 'server\lexicon.txt' })
        }
        $script:EarlierLeft += $src
        Set-MovedFrom $src $true
        Remove-OldUninstaller $real
        Write-Left "leaving $($src), with the earlier Koaxia TTS in it: $Why.$(if ($mine.Count) { ' Copy over what you need of yours in it:' })" $mine
    }
    $venvMoved = {
        # The venv in $In names the folder it was made in, and the kit's Python it was made from. One that a stopped run left in
        # another earlier folder is told only when it names the Python that has just moved: one with a Python of its own stays as it is
        param([string]$In)
        $venv = "$In\venv"
        if ($In -notin $src, $dst -and -not (Test-VenvWaits $In "$src\python")) { return }
        try { if (Update-MovedVenv $venv $src $dst) { Write-Host "  the Python environment now names $dst (it is kept, not made again)" } } catch {
            Write-Warning "could not update $venv\pyvenv.cfg ($($_.Exception.Message)): the Python environment may be made again"
        }
    }
    $tellVenvs = { foreach ($in in @($src, $dst) + @(Get-MovedFrom)) { & $venvMoved $in } }
    $driveThere = { Test-Path -LiteralPath ([IO.Path]::GetPathRoot($src)) }
    try {
        if (-not (Test-Path -LiteralPath $src -PathType Container)) { if (& $driveThere) { Set-MovedFrom $src $false }; return $false }
        # One folder by two paths (a drive made with subst, a short name), or one inside the other
        $realSrc = Get-RealPath $src -ToCompare
        $realDst = Get-RealPath $dst -ToCompare
        if ($src -ieq $dst -or $realSrc -ieq $realDst) { Set-MovedFrom $src $false; return $false }
        $around = $realDst.StartsWith("$realSrc\", 'OrdinalIgnoreCase')
        if (-not (Test-KitFolder $src)) { Write-Warning "leaving $($src): it does not look like the kit's"; Set-MovedFrom $src $false; return $false }
        if (-not (Test-NoReparsePoint $src)) { & $stays 'it is, or is inside, a link to another folder'; return $false }
        $problem = Get-InstallFolderProblem $dst
        if ($problem) { Write-Warning "leaving $($src): the new folder $dst $problem"; return $false }   # (the install stops over it next)
        $wasOpen = -not (Test-OnlyAdminsChange $src)
        $trusted = -not $wasOpen
        $format = try { (New-Object IO.DriveInfo ([IO.Path]::GetPathRoot($src))).DriveFormat } catch { '' }
        if ($wasOpen -and $format -in 'NTFS', 'ReFS') {
            try { [void](Protect-InstallFolder $src); $trusted = $true } catch {
                & $stays "others could change it, and it could not be locked first ($($_.Exception.Message))"
                if (@(Get-AddedEngines $src).Count) { $script:EnginesLeft += (Join-Path $src 'server\engines') }
                return $false
            }
        }
        Write-Host "  moving the earlier install $src to $dst (voice models, voice engines added by hand, Python and lexicon kept)"
        $whole = $false
        # Whose python\ and venv\ these are, asked while what says so is still there. (The environment that names the Python may be in
        # the new folder by now, and of the kit's own the new folder has all that is left once a file in it was in use)
        $python = Join-Path $src 'python'
        $theirPython = (Test-TheirPython $src) -and (Get-VenvHome (Join-Path $dst 'venv')).TrimEnd('\') -ine $python -and
            @(Get-LostWith $python (Join-Path $dst 'python')).Count -gt 0
        $theirVenv = -not (Test-KitsVenv $src)
        $kitsVenvThere = Test-KitsVenv $dst   # (before HKLM names $dst: an unfinished one is the kit's only where the kit is)
        # (the new folder may be in it already, and another earlier one that has not moved yet: that would go along, and out of sight)
        $inside = @(@($dst) + @(Get-MovedFrom) | Where-Object { $_.StartsWith("$src\", 'OrdinalIgnoreCase') })
        $kits = (Split-Path $src -Leaf) -in $DefaultInstallDirName, $LegacyInstallDirName -or
            -not @(Get-OthersInside $src | Where-Object { $name = $_; $name -ne $SetAsideName -and -not @($inside | Where-Object { "$_\".StartsWith("$src\$name\", 'OrdinalIgnoreCase') }).Count }).Count
        if (Test-TheirVenv $src) { $kits = $false }
        if ($kits -and -not $around -and -not $inside.Count -and -not (Test-Path -LiteralPath $dst) -and $trusted -and (Test-InProgramFiles $src) -and (Test-InProgramFiles $dst) -and
            ([IO.Path]::GetPathRoot($src) -ieq [IO.Path]::GetPathRoot($dst))) {
            $parent = Split-Path $dst -Parent
            if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
            # (it is known before it is there: nothing else says where the install is when this stops right after the rename)
            if (Test-Path -LiteralPath $SettingsKey) { Set-MovedFrom $dst $true }
            # A process just ended (the app's WebView2 helpers) can hold the folder for a moment: tried a few times
            $why = ''
            for ($try = 1; $try -le 5 -and -not $whole; $try++) {
                try { [IO.Directory]::Move($src, $dst); $whole = $true } catch { $why = $_.Exception.Message; Start-Sleep -Seconds 1 }
            }
            if ($whole -and (Test-Path -LiteralPath $SettingsKey)) { Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $dst }
            Set-MovedFrom $dst $false
            if ($whole) {
                Write-Host "  moved $src to $dst in one go"
                & $tellVenvs
                $script:TheirPython = $theirPython
            } else { Write-Host "  $src cannot move in one go ($why): moving what is kept, one by one" }
        }
        $moved = @()
        $notMoved = @()
        if (-not $whole) {
            # Made with Program Files' kind of permissions, or given them, before anything goes in (as install.ps1 would)
            [void](Protect-InstallFolder $dst)
            # From here on $dst is the install folder, and every install looks into $src until there is nothing more in it to move:
            # also when this one stops part way (a copy to another drive takes minutes), whichever folder the next one is given.
            Set-MovedFrom $src $true
            Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $dst
            # The DLL (or the version) marks $dst as the kit's; the one in $src stays for WoW until then.
            foreach ($mark in 'kafka_sapi.dll', 'kit-version.txt' | ForEach-Object { Join-Path $src $_ }) {
                if (-not (Test-KitFolder $dst) -and (Test-Path -LiteralPath $mark)) { Copy-Item -LiteralPath $mark -Destination $dst }
            }
            Remove-OldUninstaller $src
            # Beside another program's things (not $kits) its models may be in models\ too, and its own piper\ and server\ be here:
            # only what has a name of the kit's goes along, and a model named as the installer names one. The rest stays, and is named
            $maybeTheirs = @(if (-not $kits) { Get-ExtrasInside $src 'server' | ForEach-Object { Join-Path $src $_ } })
            $itsPython = (Get-VenvHome (Join-Path $src 'venv')).TrimEnd('\')
            if ($trusted) { Clear-VenvPlaces $src $dst $kitsVenvThere }
            foreach ($rel in $KitKeptItems + @(if ($kits) { Get-ExtrasInside $src 'server' })) {
                $item = Join-Path $src $rel
                $target = Join-Path $dst $rel
                if (-not (Test-Path -LiteralPath $item) -or ($rel -eq 'python' -and $theirPython) -or ($rel -eq 'venv' -and $theirVenv -and -not $kits)) { continue }
                if (($rel -eq 'venv' -or $rel -eq 'python') -and -not $trusted) {
                    Write-Host "  not moving $item (users could change it there): it is made again"
                    continue
                }
                if ($rel -eq 'venv' -and $notMoved -contains $python -and $itsPython -ieq $python) {
                    Write-Warning "not moving $($item): the Python it was made from could not move, and it is no good without it"
                    $notMoved += $item
                    continue
                }
                if ($KitKeptItems -notcontains $rel -and -not $trusted) { $notMoved += @(Get-LostWith $item $target); continue }   # beside the server's code
                if ((Test-Path -LiteralPath $target) -and -not (Test-NoReparsePoint $target)) {
                    # A link in the new folder may lead back to this very item: it is no copy of it
                    Write-Warning "not moving $($item): $target is, or is reached through, a link"
                    $notMoved += $item
                    continue
                }
                if (-not $kits -and $rel -in 'models', 'piper', 'refs' -and (Test-LinkPath $item)) { $maybeTheirs += $item; continue }
                if ($rel -in 'models', 'piper', 'refs', $SetAsideName -and -not (Test-LinkPath $item)) {
                    if ($kits -and -not (Test-Path -LiteralPath $target) -and ($trusted -or -not (Test-KitItemLinked $item)) -and (Move-KitItem $item $target -ResetAcl:$wasOpen)) { $moved += $rel; continue }
                    # The new folder has its own, or not all of it can move: one by one, what that lacks. One that is in both, but not
                    # the same (or cut short, by a move that stopped), keeps the old folder; not a clip or Piper voice of the kit's
                    foreach ($one in @(Get-ChildItem -LiteralPath $item -Force -ErrorAction SilentlyContinue)) {
                        $oneTarget = Join-Path $target $one.Name
                        if ($WindowsFileNames -contains $one.Name -or ($rel -eq 'models' -and $one.Name -like '*.copying')) { continue }   # (half a copy)
                        if (-not $kits -and $rel -ne $SetAsideName -and -not $KitContent.ContainsKey("$rel\$($one.Name)") -and -not ($rel -eq 'models' -and $one.Name -match $ModelNames)) {
                            $maybeTheirs += $one.FullName
                            continue
                        }
                        if (Test-Path -LiteralPath $oneTarget) {
                            if ($rel -eq 'models') { Write-Host "  comparing the two copies of $($one.Name)" }
                            elseif (Test-KitContent $src "$rel\$($one.Name)") { continue }
                            $notMoved += @(Get-LostWith $one.FullName $oneTarget)
                        } elseif (-not $trusted -and (Test-KitItemLinked $one.FullName)) {
                            Write-Warning "not moving $($one.FullName): it is, or holds, a link to another folder"
                            $notMoved += $one.FullName
                        } elseif (Move-KitItem $one.FullName $oneTarget -ResetAcl:$wasOpen) { $moved += "$rel\$($one.Name)" } else { $notMoved += $one.FullName }
                    }
                    try { [IO.Directory]::Delete($item, $false) } catch { }   # (only when it is empty by now)
                    continue
                }
                if ($rel -eq 'server\lexicon.txt' -and (Test-Path -LiteralPath $target) -and -not (Test-LexiconEdited $dst) -and (Test-LexiconLost $src $dst)) {
                    [IO.File]::Delete($target)   # edits in the old one, none in this one: it gives way
                }
                if (Test-Path -LiteralPath $target) {
                    # The player's (lexicon edits when both have some, a file beside the server's code) keeps the old folder when
                    # the new one has another; the kit's code does not
                    if ($rel -eq 'server\lexicon.txt') { if (Test-LexiconLost $src $dst) { $notMoved += $item } }
                    elseif ($rel -in 'models', 'piper', 'refs', $SetAsideName -or $KitKeptItems -notcontains $rel) { $notMoved += @(Get-LostWith $item $target) }
                    continue
                }
                if (-not $trusted -and (Test-KitItemLinked $item)) {
                    Write-Warning "not moving $($item): it is, or holds, a link to another folder"
                    $notMoved += $item
                    continue
                }
                # (its Python moves before the venv does, which is told at once: a run that stops there leaves a venv that still finds it)
                $tell = switch ($rel) { 'python' { $tellVenvs } 'venv' { { & $venvMoved $dst } } default { { } } }
                if (Move-KitItem $item $target -ResetAcl:$wasOpen -Placed $tell) { $moved += $rel } else { $notMoved += $item }
            }
            $engines = Move-AddedEngines -From $src -To $dst -Trusted $trusted
            $moved += $engines.Moved
            $notMoved += $engines.NotMoved
            if ($moved.Count) { Write-Host "  moved $($moved -join ', ') from $src to $dst" }
            if (-not (& $driveThere)) {   # (nothing on it is found by now, which does not mean that it moved)
                $script:EarlierLeft += $src
                Write-Warning "the drive with $src is not there any more: what has not moved is still on it, and the next install looks again"
                return ($moved.Count -gt 0)
            }
            # What is left of the earlier install (its old code, the old exe, models the new folder has too) goes
            if ($notMoved.Count) {
                $script:EarlierLeft += $src
                Write-Left "$src stays, because these could not move, or $dst has others by the same name. Copy over what you need; the next install looks again:" $notMoved
                if ($maybeTheirs.Count) { Write-Left "These stay there too, because they may be another program's. Copy over what is yours:" $maybeTheirs }
            } else {
                $others = @(Get-OthersInside $src) + @(Get-ExtrasInside $src 'assets')
                if ($kits -and -not $around -and -not $others.Count) {
                    try { Remove-MarkedFolder $src $KitMarks; Write-Host "  removed what was left of $src" } catch {
                        $script:EarlierLeft += $src
                        Write-Warning "could not remove what is left of $($src): $($_.Exception.Message). Delete it by hand once the install has finished, or let the next one do it."
                    }
                } else {
                    Remove-KitParts $src -KitsPython:(-not $theirPython) -Again
                    $kitsLeft = @(Get-KitParts $src -KitsPython:(-not $theirPython))   # (it was in use, and has been named)
                    # (the new install itself is in there when the player chose a folder inside the old one)
                    $left = @(Get-Contents $src | Where-Object { $kitsLeft -notcontains (Join-Path $src $_) -and -not "$dst\".StartsWith("$src\$_\", 'OrdinalIgnoreCase') })
                    if ($left.Count -or $kitsLeft.Count) { $script:EarlierLeft += $src }
                    if ($left.Count) { Write-Left "the earlier Koaxia TTS is out of $src. What no kit put there stays:" $left }
                    elseif (-not $kitsLeft.Count) { Write-Host "  removed the earlier kit from $src" }
                }
                # (last: closed before that, or with something of the kit's in use, the next install still knows it and finishes it)
                if ((& $driveThere) -and -not (Test-KitFolder $src)) { Set-MovedFrom $src $false }
            }
        } else { Set-MovedFrom $src $false }
        Write-EnginesOldPathNote $src $dst
        # The voice's COM class at the bridge DLL in the new folder, now (install.ps1 step 5 writes it again)
        $inproc = "HKLM:\SOFTWARE\Classes\CLSID\$Clsid\InprocServer32"
        $dll = "$(Get-RegValue $inproc '')"
        if ($dll -and $dll -ieq (Join-Path $src 'kafka_sapi.dll')) {
            $newDll = Join-Path $dst 'kafka_sapi.dll'
            if ((Test-Path -LiteralPath $newDll) -or -not (Test-Path -LiteralPath $dll)) {
                Set-ItemProperty -LiteralPath $inproc -Name '(default)' -Value $newDll
                Write-Host "  the voice's engine is now $newDll"
            }
        }
        # Where the kit is installed, now (install.ps1 step 5 writes it again)
        if (Test-Path -LiteralPath $SettingsKey) { Set-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -Value $dst }
        return ($whole -or $moved.Count -gt 0)
    } catch {
        $script:EarlierLeft += $src
        Write-Warning "moving $src to $dst stopped: $($_.Exception.Message) (what did not move stays there, and the next install tries again)"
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
    $shortcuts = Remove-KitShortcuts $User -Update
    if ($shortcuts) { Write-Host "  removed $shortcuts shortcut(s) of earlier kits" }
    Clear-AppQuitFlag -User $User
    Clear-LoadTries -User $User
    # 4. Earlier install folders move into this one (Program Files\KafkaTTS to Program Files\Koaxia TTS), before
    # anything in it is removed: the voice models, voice engines added by hand, the Python environment and lexicon
    # edits come along.
    $script:TheirPython = Test-TheirPython $InstallDir   # (asked while the environment that says so is still there)
    Save-InstallElsewhere
    $MoveFrom = @($MoveFrom | Where-Object { $_ })
    Save-MoveOrder $MoveFrom
    foreach ($from in $MoveFrom) { [void](Move-EarlierKitFolder -From $from -To $InstallDir) }
    Set-MovedFrom ([IO.Path]::GetFullPath($InstallDir).TrimEnd('\')) $false   # (an earlier one that is the install folder again)
    # 5. Code in the install folder, once nobody else can change it: things go by their path, and others could put a link
    # to another folder on the way.
    [void](Protect-InstallFolder $InstallDir)
    Remove-KitCode $InstallDir
    Remove-HalfCopies $InstallDir
    # An install the tasks ran from that nothing else knows of (the ones that moved have been spoken of already)
    # (by where it really is: the tasks may name a link to the install folder)
    $here = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
    $known = @(@($here) + @($MoveFrom | Where-Object { $_ }) | ForEach-Object { Get-RealPath $_ -ToCompare })
    foreach ($d in $taskDirs) {
        $top = try { [IO.Path]::GetFullPath($d).TrimEnd('\') } catch { '' }
        if ($top -and (Split-Path $top -Leaf) -eq 'server') { $top = Split-Path $top -Parent }   # the server's task runs in there
        if (-not $top -or $top.StartsWith("$here\", 'OrdinalIgnoreCase') -or -not (Test-KitFolder $top)) { continue }
        $real = Get-RealPath $top -ToCompare
        if ($known -contains $real) { continue }
        $known += $real
        $mine = @(Get-PlayersThings $top)
        $script:EarlierLeft += $top
        Remove-OldUninstaller $top
        Write-Left "an earlier Koaxia TTS ran from $($top): nothing runs it now, and it stays there.$(if ($mine.Count) { ' Copy over what you need of yours in it:' })" $mine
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
        [void](Remove-UserFile $path)
    }
}

function Get-BasePythonw([string]$VenvPythonw) {
    # The interpreter a venv's Scripts\pythonw.exe starts (pyvenv.cfg's home), or $null. The venv's own one is a
    # launcher that waits for it: started directly, the server is one process in Task Manager, not two.
    if (-not $VenvPythonw) { return $null }
    $cfg = Join-Path (Split-Path (Split-Path $VenvPythonw -Parent) -Parent) 'pyvenv.cfg'
    if (-not (Test-Path -LiteralPath $cfg)) { return $null }
    foreach ($line in @(Get-Content -LiteralPath $cfg -Encoding UTF8 -ErrorAction SilentlyContinue)) {
        if ("$line" -match '^\s*home\s*=\s*(.+?)\s*$') {
            $exe = Join-Path $Matches[1] (Split-Path $VenvPythonw -Leaf)
            if (Test-Path -LiteralPath $exe) { return $exe }
        }
    }
    return $null
}

function Get-KafkaServerProcesses {
    # The TTS server and what it runs, whichever supervisor it is (app/core/src/launch.rs is_server_process): Python on
    # kafka_server.py (the server or its model worker) or its Piper voice, the app's exe as the server, the voice worker or
    # the backup voice, and the helper that makes the backup voice's phonemes. They end with the server, but may outlive it.
    return @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object {
        ("$($_.Name)" -like 'python*' -and ("$($_.CommandLine)" -like '*kafka_server.py*' -or "$($_.CommandLine)" -like '*kafkatts.piper_proc*')) -or
        ("$($_.Name)" -eq 'koaxia-phonemes.exe') -or
        ($AppImageNames -contains "$($_.Name)" -and "$($_.CommandLine)" -match $AppServerModes) })
}

function Send-ServerPost([int]$Port, [string]$Path) {
    # A POST to the TTS server with nothing in it (/wake). '' when the server took it, else why not. With the pipe switched on
    # its port refuses all but /health, and the rest goes through the pipe that only this account can open.
    $why = ''
    try {
        [void](Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:$Port$Path" -ContentType 'application/json' -Body '{}' -TimeoutSec 5)
        return ''
    } catch { $why = $_.Exception.Message }
    $request = [Text.Encoding]::ASCII.GetBytes("POST $Path HTTP/1.1`r`nHost: 127.0.0.1`r`nContent-Type: application/json`r`nContent-Length: 2`r`nConnection: close`r`n`r`n{}")
    # app/core/src/launch.rs; the second name is that of servers before the pipe became one for each account
    foreach ($name in "KafkaTTS-$([Security.Principal.WindowsIdentity]::GetCurrent().User.Value)", 'KafkaTTS') {
        # Identification: a program that took the name while no server runs cannot act as this account
        $pipe = New-Object IO.Pipes.NamedPipeClientStream('.', $name, [IO.Pipes.PipeDirection]::InOut, [IO.Pipes.PipeOptions]::Asynchronous,
            [Security.Principal.TokenImpersonationLevel]::Identification)
        try {
            try { $pipe.Connect(2000) } catch { continue }   # no such pipe
            $answer = New-Object byte[] 256
            $sent = $pipe.WriteAsync($request, 0, $request.Length)
            $read = $pipe.ReadAsync($answer, 0, $answer.Length)
            if (-not $sent.Wait(5000) -or -not $read.Wait(5000)) { return 'its pipe does not answer' }
            $said = ([Text.Encoding]::ASCII.GetString($answer, 0, $read.Result) -split "`r`n")[0]
            if ($said -match '^HTTP/1\.1 2\d\d ') { return '' }
            return "its pipe answered [$said]"
        } catch { return $_.Exception.GetBaseException().Message } finally { $pipe.Dispose() }
    }
    return $why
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
