# Koaxia TTS by TJX: downloads the newest kit, checks it, unpacks it and installs it.
# In PowerShell (Start menu > type PowerShell > Enter), paste this line and press Enter:
#
#     irm https://raw.githubusercontent.com/T-J-X/Koaxia-TTS/main/get-kafka.ps1 | iex
#
# The same line updates an older install, and after a stop (a closed window, a lost connection) it
# carries on where it was: finished downloads are kept, a part cut short is resumed.
# Options, set before the line:  $env:KAFKA_KIT_VERSION = 'v0.12.0'   a given kit instead of the newest
#                                $env:KAFKA_KIT_DIR = 'D:\KafkaKit'   where the kit goes (default: %LOCALAPPDATA%\KafkaKit)
#                                $env:KAFKA_UPDATE_CHANNEL = 'stable'   stable versions only: 1.0.0 and later, no pre-release
#                                $env:KAFKA_KIT_PAUSE = '1'   wait for Enter after a stop (the update buttons set it)
# A native kit always runs its own installer. In earlier kits InstallerEngine in HKCU, then HKLM, SOFTWARE\KafkaTTS
# (the first one set) = 'rust' runs the app's installer. Other values keep the PowerShell installer.
# Keep this file plain ASCII with no byte-order mark: irm hands iex the text with the mark still at the front,
# where it turns the first line into an unknown command (a red error at the top of every run).
# Needs Windows 10 or 11 and Windows PowerShell 5.1 (built in); no git, no GitHub account.

& {
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest's own progress bar is very slow in 5.1
$Repo = 'T-J-X/Koaxia-TTS'
# Where releases come from and where the installer's settings are read: GitHub and HKLM, always, unless the one-line
# installer's own test (tools/tests/get_kafka_test.ps1) says it is a test run. What it downloads ends in an installer
# that runs as administrator, so nothing else in the environment may point it elsewhere.
$TestRun = $env:KAFKA_KIT_TEST -eq '1'
$Api = if ($TestRun -and $env:KAFKA_KIT_API) { $env:KAFKA_KIT_API.TrimEnd('/') } else { 'https://api.github.com' }   # tests: a local mock
$SettingsKey = if ($TestRun -and $env:KAFKA_KIT_SETTINGS_KEY) { $env:KAFKA_KIT_SETTINGS_KEY } else { 'HKLM:\SOFTWARE\KafkaTTS' }   # what the installer writes
$Root = if ($env:KAFKA_KIT_DIR) { $env:KAFKA_KIT_DIR } else { Join-Path $env:LOCALAPPDATA 'KafkaKit' }
$Unattended = $env:KAFKA_KIT_NONINTERACTIVE -eq '1'   # tests: no questions, no pauses
$FromApp = $env:KAFKA_KIT_PAUSE -eq '1'   # started by the app's Download update: the player has seen no line to paste
$Again = if ($FromApp) { 'Then click Try again (or Download update) in Koaxia TTS: it carries on where it stopped.' } else { 'Then paste the same line into PowerShell again: it carries on where it stopped.' }
# The app's own installer in the kit (app\Koaxia TTS.exe --install --kit <folder>), and the installer window: exit code 0
# installed, 3 cancelled before it began, anything else failed (the log is %ProgramData%\KafkaTTS\install-live.log)
$RustInstallerExe = 'app\Koaxia TTS.exe'
$RustInstallerCancelled = 3
$RustInstallerWindow = 'install\setup-window.txt'   # in kits whose app has a window for that installer (--setup)
$RustInstallerNeedsFullKit = 5   # this PC needs the full kit; nothing was changed
# Windows PowerShell 5.1, 64-bit, by its own path: this may run in PowerShell 7, whose folder has no powershell.exe
$WindowsPowerShell = Join-Path $env:SystemRoot "$(if ([Environment]::Is64BitProcess) { 'System32' } else { 'Sysnative' })\WindowsPowerShell\v1.0\powershell.exe"

$script:Esc = [char]27
function Cfg([int]$r, [int]$g, [int]$b) { return "$($script:Esc)[38;2;$r;$g;${b}m" }
function Cbg([int]$r, [int]$g, [int]$b) { return "$($script:Esc)[48;2;$r;$g;${b}m" }
function Crst { return "$($script:Esc)[0m" }
function Enable-Vt {
    try {
        if (-not ('KafkaGetVt' -as [type])) {
            Add-Type -Namespace '' -Name KafkaGetVt -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool GetConsoleMode(System.IntPtr h, out uint m);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(System.IntPtr h, uint m);
'@ -ErrorAction SilentlyContinue
        }
        $h = [KafkaGetVt]::GetStdHandle(-11); $m = [uint32]0
        if ([KafkaGetVt]::GetConsoleMode($h, [ref]$m)) { [void][KafkaGetVt]::SetConsoleMode($h, ($m -bor 4)) }
    } catch { }
}
function Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color }
function Step([string]$Text) {
    Enable-Vt
    $cMag = Cfg 200 46 134; $cCyn = Cfg 62 230 255; $cWht = Cfg 242 245 249; $rst = Crst
    $bar = ([string][char]0x2500) * 34
    Write-Host ''
    Write-Host "  $cMag$bar$cCyn$bar$rst"
    Write-Host "  $cCyn$([char]0x25B8) $cWht$Text$rst"
}
# Stops with what failed and the one thing to do.
function Fail([string]$What, [string]$Fix) { throw "$What`n  Do this: $Fix" }
function GB([double]$Bytes) { return [Math]::Round($Bytes / 1GB, 1) }
# Versions (as install\common.ps1 and the tray read them): kit-v0.12.0 is Alpha 0.12.0, kit-v0.100.0 is
# Beta 0.1.0; the first kits, kit-v1 .. kit-v11, count as 0.1.0 .. 0.11.0. A tag with no version (a test's) is shown as it is.
function Get-KitVersion([string]$Tag) {
    if ($Tag -and $Tag -match '(?<![A-Za-z0-9])v(\d{1,6})(?:\.(\d{1,6}))?(?:\.(\d{1,6}))?') {
        if ($null -eq $Matches[2]) { return New-Object Version 0, ([int]$Matches[1]), 0 }
        $patch = if ($null -ne $Matches[3]) { [int]$Matches[3] } else { 0 }
        return New-Object Version ([int]$Matches[1]), ([int]$Matches[2]), $patch
    }
    return New-Object Version 0, 0, 0
}
function Get-KitName([string]$Tag) {
    $v = Get-KitVersion $Tag
    if ($v -eq (New-Object Version 0, 0, 0)) { return $Tag }
    $num = "$($v.Major).$($v.Minor).$($v.Build)"
    if ($v.Major -eq 0 -and $v.Minor -ge 100 -and $v.Minor % 100 -eq 0) { return "Beta 0.$($v.Minor / 100).$($v.Build)" }
    if ($v.Major -eq 0) { return "Alpha $num" }
    return $num
}
# What is installed (as common.ps1's Get-InstalledKitTag and the tray read it): the install folder's
# kit-version.txt first, else this script's own note, which is written only after the installer closes.
# Which installer runs the kit: 'rust' when InstallerEngine (HKCU, then HKLM SOFTWARE\KafkaTTS: the first one set) is
# rust, trimmed, in any case; else 'ps' (the PowerShell installer, the default). A test run may set it with
# KAFKA_INSTALLER_ENGINE instead.
function Get-InstallerEngine {
    $said = ''
    if ($TestRun -and $env:KAFKA_INSTALLER_ENGINE) { $said = "$env:KAFKA_INSTALLER_ENGINE".Trim() }
    if (-not $said) {
        foreach ($key in 'HKCU:\SOFTWARE\KafkaTTS', $SettingsKey) {
            $value = try { "$((Get-ItemProperty -LiteralPath $key -Name 'InstallerEngine' -ErrorAction Stop).InstallerEngine)".Trim() } catch { '' }
            if ($value) { $said = $value; break }
        }
    }
    if ($said -ieq 'rust') { return 'rust' }
    return 'ps'
}
# Decide from the unpacked files. An Alpha also has the exe and setup window, and may have the same saved settings.
function Test-NativeKit([string]$Folder, [bool]$Required) {
    $mark = Join-Path $Folder 'native-files.sha256'
    if (-not $Required -and -not (Test-Path -LiteralPath $mark)) { return $false }
    if (-not (Test-Path -LiteralPath $mark -PathType Leaf) -or
        -not (Test-Path -LiteralPath (Join-Path $Folder $RustInstallerExe) -PathType Leaf) -or
        -not (Test-Path -LiteralPath (Join-Path $Folder $RustInstallerWindow) -PathType Leaf) -or
        (Test-Path -LiteralPath (Join-Path $Folder 'server\kafka_server.py'))) {
        Fail 'The native kit is incomplete or mixed with another version.' "extract the full kit into an empty folder and run Install.cmd."
    }
    return $true
}
function Get-InstalledKitTag([string]$InstallDir, [string]$NoteFile) {
    # (no Join-Path on a folder that may be gone: it stops at a drive that is not there)
    if ($InstallDir -and -not (Test-Path -LiteralPath $InstallDir)) { return '' }
    foreach ($f in @($(if ($InstallDir) { "$InstallDir\kit-version.txt" }), $NoteFile)) {
        if (-not $f -or -not (Test-Path -LiteralPath $f)) { continue }
        $t = Get-Content -LiteralPath $f -TotalCount 1 -ErrorAction SilentlyContinue
        if ($t -and "$t".Trim()) { return "$t".Trim() }
    }
    return ''
}

$script:UiStateFile = $null
function Set-DownloadHud([hashtable]$Data) {
    if (-not $script:UiStateFile) { return }
    try {
        $tmp = "$($script:UiStateFile).tmp"
        [IO.File]::WriteAllText($tmp, ($Data | ConvertTo-Json -Compress))
        Move-Item -LiteralPath $tmp -Destination $script:UiStateFile -Force
    } catch { }
}

function Start-DownloadHud {
    if ($Unattended) { return }
    try {
        $uiDir = Join-Path $Root 'ui'
        $assetsDir = Join-Path $uiDir 'assets'
        $fontsDir = Join-Path $assetsDir 'fonts'
        New-Item -ItemType Directory -Force -Path $fontsDir | Out-Null
        $rawBase = "https://raw.githubusercontent.com/$Repo/main/install"
        # download-ui.ps1 and every file it shows (install/tests/test_ui_design.py checks the hero art against its HeroSpec).
        # Always: fetched every time, because it changes under the same name; the others only when they are missing.
        $files = @(
            @{ Url = "$rawBase/download-ui.ps1"; Dst = (Join-Path $uiDir 'download-ui.ps1'); Always = $true },
            @{ Url = "$rawBase/assets/kafka_hero_lace_balcony.jpg"; Dst = (Join-Path $assetsDir 'kafka_hero_lace_balcony.jpg'); Always = $false },
            @{ Url = "$rawBase/assets/kafka_hero_lace_balcony_clean.jpg"; Dst = (Join-Path $assetsDir 'kafka_hero_lace_balcony_clean.jpg'); Always = $false },
            @{ Url = "$rawBase/assets/kafka_hero_lace_balcony_mask.png"; Dst = (Join-Path $assetsDir 'kafka_hero_lace_balcony_mask.png'); Always = $false },
            @{ Url = "$rawBase/assets/koaxia_lockup.png"; Dst = (Join-Path $assetsDir 'koaxia_lockup.png'); Always = $false },
            @{ Url = "$rawBase/assets/kafka_app.ico"; Dst = (Join-Path $assetsDir 'kafka_app.ico'); Always = $true },
            @{ Url = "$rawBase/assets/kafka_ring_green.png"; Dst = (Join-Path $assetsDir 'kafka_ring_green.png'); Always = $false },
            @{ Url = "$rawBase/assets/tjx_logo.png"; Dst = (Join-Path $assetsDir 'tjx_logo.png'); Always = $false },
            @{ Url = "$rawBase/assets/tjx_logo_cyan.png"; Dst = (Join-Path $assetsDir 'tjx_logo_cyan.png'); Always = $false },
            @{ Url = "$rawBase/assets/tjx_logo_mag.png"; Dst = (Join-Path $assetsDir 'tjx_logo_mag.png'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/Sora-SemiBold.ttf"; Dst = (Join-Path $fontsDir 'Sora-SemiBold.ttf'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/Geist-Regular.ttf"; Dst = (Join-Path $fontsDir 'Geist-Regular.ttf'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/Geist-Medium.ttf"; Dst = (Join-Path $fontsDir 'Geist-Medium.ttf'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/Geist-SemiBold.ttf"; Dst = (Join-Path $fontsDir 'Geist-SemiBold.ttf'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/GeistMono-Regular.ttf"; Dst = (Join-Path $fontsDir 'GeistMono-Regular.ttf'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/GeistMono-Medium.ttf"; Dst = (Join-Path $fontsDir 'GeistMono-Medium.ttf'); Always = $false },
            @{ Url = "$rawBase/assets/fonts/Exo2-Black.ttf"; Dst = (Join-Path $fontsDir 'Exo2-Black.ttf'); Always = $false }
        )
        foreach ($item in $files) {
            if ($item.Always -or -not (Test-Path -LiteralPath $item.Dst)) {
                Invoke-WebRequest -Uri $item.Url -OutFile $item.Dst -UseBasicParsing -TimeoutSec 20
            }
        }
        $script:UiStateFile = Join-Path $uiDir 'progress.json'
        Set-DownloadHud @{ stage = 1; pct = 2; title = 'Connecting to GitHub'; sub = "Repository: $Repo"; detail = 'Finding the newest Koaxia TTS release' }
        Start-Process -FilePath $WindowsPowerShell -WindowStyle Hidden `
            -ArgumentList '-STA', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$(Join-Path $uiDir 'download-ui.ps1')`"", '-StateFile', "`"$($script:UiStateFile)`"", '-OwnerPid', "$PID"
    } catch {
        $script:UiStateFile = $null
    }
}

function Assert-KitDir([string]$Dir) {
    # The folder a kit is unpacked in. KAFKA_KIT_DIR may be a folder the player keeps other things in: one by this name that is
    # not only a kit's is left, and the player told, before anything is downloaded.
    $others = @(Get-ChildItem -LiteralPath $Dir -Force -ErrorAction SilentlyContinue | Where-Object { if ($_.PSIsContainer) { $_.Name -notlike 'KafkaTTS*' } else { $_.Name -notin 'desktop.ini', 'Thumbs.db' } })
    if ($env:KAFKA_KIT_DIR -and $others.Count) { Fail "$Dir has something in it that is not a kit ($($others[0].Name))." "give the download a folder of its own (`$env:KAFKA_KIT_DIR), or move that out. $Again" }
}

function Assert-KitClosed([string]$Dir) {
    # The setup window of an earlier try (InstallerEngine rust) runs from the kit it installs. Windows deletes no program that
    # runs, and the kit would lose the files before it: asked before anything is downloaded, and again before the folder goes.
    $name = [IO.Path]::GetFileNameWithoutExtension($RustInstallerExe)
    $open = @(Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object { try { "$($_.Path)".StartsWith("$Dir\", 'OrdinalIgnoreCase') } catch { $false } })
    if ($open.Count) { Fail 'The window "Koaxia TTS Setup" of an earlier try is still open.' "go on in that window, or close it. $Again" }
}

function Remove-KitDir([string]$Dir) {
    # The kit an earlier run unpacked
    if (-not (Test-Path -LiteralPath $Dir)) { return }
    Assert-KitDir $Dir
    Assert-KitClosed $Dir
    Remove-Item -LiteralPath $Dir -Recurse -Force
}

function Test-AdminsOnly([string]$Path, [switch]$InstallFolder) {
    # Whether only administrators, SYSTEM and TrustedInstaller own $Path and may change it (a copy of install\common.ps1's
    # Test-LockedPath; -InstallFolder: of Test-OnlyAdminsChange, which also asks about what is made in the folder and about a
    # lock of it that stopped part way). When Windows does not say, the answer is yes: the installer looks again as
    # administrator before it changes anything, and a wrong no costs the player the whole kit.
    $trusted = 'S-1-5-18', 'S-1-5-32-544', 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
    $changes = [int][Security.AccessControl.FileSystemRights]'CreateFiles, AppendData, WriteExtendedAttributes, DeleteSubdirectoriesAndFiles, WriteAttributes, Delete, ChangePermissions, TakeOwnership' -bor 0x50000000
    try {
        $acl = Get-Acl -LiteralPath $Path -ErrorAction Stop
        $owner = $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value
        $all = (New-Object Security.AccessControl.RawSecurityDescriptor ($acl.GetSecurityDescriptorBinaryForm()), 0).DiscretionaryAcl
        $rules = @($acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier]))
        $locking = $InstallFolder -and (Get-Item -LiteralPath $SettingsKey -ErrorAction Stop).GetValue("Locking $($Path.TrimEnd('\'))")
    } catch { return $true }
    if ($trusted -notcontains $owner -or $locking) { return $false }
    if ($null -eq $all -or @($all | Where-Object { $_ -isnot [Security.AccessControl.CommonAce] }).Count) { return $false }
    # Outside Program Files the installer gives its folder permissions of its own, not the drive's
    $programs = @(@($env:ProgramFiles, ${env:ProgramFiles(x86)}) | Where-Object { $_ -and $Path.StartsWith("$($_.TrimEnd('\'))\", 'OrdinalIgnoreCase') })
    if ($InstallFolder -and -not $programs.Count -and -not $acl.AreAccessRulesProtected) { return $false }
    foreach ($rule in $rules) {
        if ($rule.AccessControlType -ne 'Allow') { continue }
        if (($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and (-not $InstallFolder -or $rule.IdentityReference.Value -eq 'S-1-3-0')) { continue }
        if (([int]$rule.FileSystemRights -band $changes) -and $trusted -notcontains $rule.IdentityReference.Value) { return $false }
    }
    return $true
}

function Show-BootstrapBanner {
    Enable-Vt
    $interactive = (-not $Unattended)
    try { if ([Console]::IsInputRedirected -or [Console]::IsOutputRedirected) { $interactive = $false } } catch { $interactive = $false }
    if ($interactive) {
        # (a second run for the full kit keeps the line that says why)
        try { $Host.UI.RawUI.WindowTitle = 'Koaxia TTS by TJX // Downloader'; if ($env:KAFKA_FULL_KIT -ne '1') { Clear-Host } } catch { }
    }
    $cMag  = Cfg 200 46 134; $cCyn = Cfg 62 230 255; $cWht = Cfg 242 245 249
    $cMut  = Cfg 155 168 194; $cRust = Cfg 244 185 157; $cGrn = Cfg 50 230 124
    $bgHdr = Cbg 20 26 40; $bgSlt = Cbg 30 38 56; $rst = Crst
    $tl = [char]0x256D; $tr = [char]0x256E; $bl = [char]0x2570; $br = [char]0x256F
    $hz = [string][char]0x2500; $vt = [char]0x2502; $ml = [char]0x251C; $mr = [char]0x2524
    $w = 72; $bar = $hz * $w
    $tc = (Get-Date).ToString('HH:mm:ss')
    $l1 = ('  KOAXIA TTS  //  SPOKEN PLAYERS SAPI-5  //  ONE-LINE INSTALLER').PadRight($w)
    $l2 = ('  KOAXIA TTS  //  BY TJX').PadRight($w)
    $l3 = ('  Local voice + Piper CPU backup + Signed Rust SAPI-5 bridge').PadRight($w)
    $l4 = ('  https://github.com/T-J-X/Koaxia-TTS').PadRight($w)
    Write-Host ''
    Write-Host "  $cCyn$tl$bar$tr$rst"
    Write-Host "  $cCyn$vt$bgHdr$cGrn$($l1.Substring(0, $w))$rst$cCyn$vt$rst"
    Write-Host "  $cCyn$ml$bar$mr$rst"
    Write-Host "  $cCyn$vt$bgSlt$cWht$($l2.Substring(0, $w))$rst$cCyn$vt$rst"
    Write-Host "  $cCyn$vt$bgSlt$cMut$($l3.Substring(0, $w))$rst$cCyn$vt$rst"
    Write-Host "  $cCyn$vt$bgSlt$cRust$($l4.Substring(0, $w))$rst$cCyn$vt$rst"
    Write-Host "  $cMag$bl$bar$br$rst"
    Write-Host ''
}

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    Show-BootstrapBanner
    if (-not [Environment]::Is64BitOperatingSystem) { Fail 'This Windows is 32-bit.' 'the Kafka voice needs 64-bit Windows 10 or 11.' }
    # Windows shows a 32-bit program other settings (WOW6432Node): from here an installed kit is not found
    if (-not [Environment]::Is64BitProcess) { Fail 'This is the 32-bit PowerShell, "Windows PowerShell (x86)". The Kafka voice cannot be installed from it.' 'open Windows PowerShell without (x86) and paste the line there.' }
    Start-DownloadHud

    # ---- 1. Which kit ----------------------------------------------------------------------------
    $Channel = if ($env:KAFKA_UPDATE_CHANNEL) { $env:KAFKA_UPDATE_CHANNEL.Trim().ToLower() } else {
        try {
            $ch = (Get-ItemProperty -LiteralPath 'HKCU:\SOFTWARE\KafkaTTS' -Name 'UpdateChannel' -ErrorAction SilentlyContinue).UpdateChannel
            if ($ch -and "$ch".Trim()) { "$ch".Trim().ToLower() } else { 'alpha' }
        } catch { 'alpha' }
    }
    if ($Channel -notin @('alpha', 'stable')) { $Channel = 'alpha' }
    Step "Finding the newest Kafka kit ($Channel channel)"
    $headers = @{ 'User-Agent' = 'kafka-kit-installer'; 'Accept' = 'application/vnd.github+json' }
    try {
        if ($env:KAFKA_KIT_VERSION) {
            $want = $env:KAFKA_KIT_VERSION.Trim() -replace '^kit-', ''
            if ($want -match '^\d') { $want = "v$want" }   # 0.12.0 is the release kit-v0.12.0 (and Beta 0.1.0's number is 0.100.0)
            $release = Invoke-RestMethod -Uri "$Api/repos/$Repo/releases/tags/kit-$want" -Headers $headers -TimeoutSec 30
        } else {
            $all = @(Invoke-RestMethod -Uri "$Api/repos/$Repo/releases?per_page=50" -Headers $headers -TimeoutSec 30)
            $release = $all | ForEach-Object { $_ } | Where-Object {
                $ra = @($_.assets)
                $ready = (@($ra | Where-Object { $_.name -eq 'kit.json' -or $_.name -eq 'SHA256SUMS.txt' }).Count -gt 0)
                # Every 0.x is an Alpha or a Beta (docs/VERSIONING.md), also where GitHub does not call it a pre-release (kit-v1 to kit-v8)
                $stable = (-not $_.prerelease) -and ((Get-KitVersion "$($_.tag_name)").Major -ge 1)
                (-not $_.draft) -and $ready -and ($_.tag_name -like 'kit-*') -and (($Channel -eq 'alpha') -or $stable)
            } | Sort-Object @{ Expression = { Get-KitVersion "$($_.tag_name)" }; Descending = $true },
                            @{ Expression = { try { [datetime]$_.published_at } catch { [datetime]::MinValue } }; Descending = $true } |
                Select-Object -First 1
        }
    } catch {
        $code = try { [int]$_.Exception.Response.StatusCode } catch { 0 }
        if ($code -eq 404) { Fail "No Kafka kit $(if ($env:KAFKA_KIT_VERSION) { "'$($env:KAFKA_KIT_VERSION)' " })was found on GitHub ($Repo)." 'ask whoever sent you this line: the kit may not be published yet, or the repository may still be private.' }
        if ($code -eq 403) { Fail 'GitHub refused to answer (too many tries from this network in the last hour).' "wait an hour. $Again" }
        Fail "Could not reach GitHub: $($_.Exception.Message)" "check the internet connection. $Again"
    }
    if (-not $release -and $Channel -eq 'stable') {
        Fail 'There is no stable version of Koaxia TTS yet.' ("paste this line to get the newest pre-release:`n" +
            "    `$env:KAFKA_UPDATE_CHANNEL = 'alpha'; irm https://raw.githubusercontent.com/$Repo/main/get-kafka.ps1 | iex`n" +
            "  In the app: click the download arrow at the top right, then 'Stable channel' on the card. That goes back to Alpha.")
    }
    if (-not $release) { Fail "No Kafka kit was found on GitHub ($Repo)." 'ask whoever sent you this line: the kit may not be published yet.' }
    $tag = "$($release.tag_name)"
    $kitName = Get-KitName $tag
    # For the download description, full download and room estimate. The files choose the installer after extraction.
    $isBeta = $kitName -like 'Beta *'
    $includes = if ($isBeta) { 'SoVITS, Piper and the Rust SAPI 5 voice' } else { 'Qwen3-TTS 1.7B, Piper (CPU) and the Rust SAPI 5 voice' }
    $kitLabel = if ($kitName -ne $tag) { "$kitName ($tag)" } else { $tag }
    $assets = @($release.assets)
    $parts = @($assets | Where-Object { $_.name -match '\.zip\.\d{3}$' } | Sort-Object name)
    if ($parts.Count -eq 0) { Fail "The kit $tag has no parts on GitHub." 'ask whoever sent you this line to publish the kit again.' }
    $zipName = $parts[0].name -replace '\.\d{3}$', ''
    $zipSize = [int64]0; foreach ($p in $parts) { $zipSize += [int64]$p.size }
    # The hashes: kit.json (sizes and SHA-256 of the zip and of each part), else SHA256SUMS.txt.
    $sha = @{}; $zipSha = $null; $unpacked = [int64]($zipSize * 1.05)
    $info = $assets | Where-Object { $_.name -eq 'kit.json' } | Select-Object -First 1
    $sums = $assets | Where-Object { $_.name -eq 'SHA256SUMS.txt' } | Select-Object -First 1
    if ($info) {
        $kit = Invoke-RestMethod -Uri $info.browser_download_url -Headers @{ 'User-Agent' = 'kafka-kit-installer' } -TimeoutSec 60
        $zipSha = "$($kit.sha256)"
        if ($kit.unpacked) { $unpacked = [int64]$kit.unpacked }
        foreach ($p in @($kit.parts)) { $sha[$p.name] = "$($p.sha256)" }
    } elseif ($sums) {
        $text = [Text.Encoding]::UTF8.GetString((Invoke-WebRequest -Uri $sums.browser_download_url -UseBasicParsing -Headers @{ 'User-Agent' = 'kafka-kit-installer' } -TimeoutSec 60).Content)
        foreach ($line in $text -split "`r?`n") {
            if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
                if ($Matches[2] -eq $zipName) { $zipSha = $Matches[1] } else { $sha[$Matches[2]] = $Matches[1] }
            }
        }
    }
    if (-not $zipSha) { Fail "The kit $tag has no SHA-256 to check it against." 'ask whoever sent you this line to publish the kit again.' }
    Say "  $($kitLabel): $($parts.Count) parts, $(GB $zipSize) GB in all"
    Set-DownloadHud @{ stage = 1; pct = 5; version = $kitName; title = "Found $kitName ($($parts.Count) parts)"; sub = "$(GB $zipSize) GB in all: $includes"; detail = 'Checking the free space and getting ready' }

    # ---- 2. Already there? -----------------------------------------------------------------------
    New-Item -ItemType Directory -Force -Path $Root | Out-Null
    $hasVoice = $false
    $existingInstallDir = $null
    if (Test-Path $SettingsKey) {
        try { $existingInstallDir = (Get-ItemProperty -LiteralPath $SettingsKey -Name 'InstallDir' -ErrorAction SilentlyContinue).InstallDir } catch { }
        # (an install writes TokenKey near its end: a first one that stopped has only its folder here, and the note below may be of
        # one that has been uninstalled since)
        $hasVoice = [bool](Get-Item -LiteralPath $SettingsKey).GetValue('TokenKey')
    }
    # Its drive may be unplugged: the whole kit would come down, for a second install in Program Files, where a small update is enough
    $gone = if ($hasVoice -and "$existingInstallDir" -match '^[A-Za-z]:\\') { [IO.Path]::GetPathRoot($existingInstallDir) } else { '' }
    if ($gone -and (Test-Path -LiteralPath $gone)) { $gone = '' }
    if ($gone) {
        Say "  Koaxia TTS is installed in $existingInstallDir, and drive $gone is not there now." 'Yellow'
        Say "  Connect it and start this again to update that copy. Without it, the whole kit ($(GB $zipSize) GB) is downloaded and installed in Program Files."
        Set-DownloadHud @{ stage = 1; pct = 5; version = $kitName; title = "Drive $gone, with Koaxia TTS on it, is not there"; sub = 'Connect it and start this again. To go on without it, type y in the PowerShell window and press Enter' }
        $answer = if ($Unattended) { 'y' } else { Read-Host '  Go on without that drive? (y/n)' }
        if ($answer -notmatch '^[yY]') {
            Set-DownloadHud @{ close = $true }
            Say '  Nothing was changed.'
            return
        }
    }
    $installedFile = Join-Path $Root 'installed.txt'
    $installedTag = Get-InstalledKitTag $existingInstallDir $installedFile
    $zeroVer = New-Object Version 0, 0, 0
    $instVer = Get-KitVersion $installedTag
    $tagVer = Get-KitVersion $tag
    $instNonZero = ($instVer -gt $zeroVer)
    $tagNonZero = ($tagVer -gt $zeroVer)
    $isAlreadyInstalled = $false
    if ($hasVoice -and $installedTag) {
        if ($env:KAFKA_KIT_VERSION) {
            $isAlreadyInstalled = ($instNonZero -and $tagNonZero -and ($instVer -eq $tagVer)) -or ($installedTag -eq $tag)
        } elseif ($instNonZero -and $tagNonZero) {
            $isAlreadyInstalled = ($instVer -ge $tagVer)
        } elseif ((-not $instNonZero) -and (-not $tagNonZero)) {
            $isAlreadyInstalled = ($installedTag -eq $tag)
        }
    }
    if ($isAlreadyInstalled) {
        if ($instVer -gt $tagVer) {
            # The installed one is newer (a release was taken back, or Stable is behind it): an older kit is never offered
            Say "  $(Get-KitName $installedTag) is installed, and nothing newer is on the $Channel channel (the newest there is $kitName): nothing to download." 'Green'
            $answer = 'n'
        } else {
            Say "  The Kafka voice $kitLabel is already installed: nothing to download." 'Green'
            # (the download window may lie over this one, which asks)
            Set-DownloadHud @{ stage = 1; pct = 5; version = $kitName; title = "$kitName is already installed"; sub = 'To repair it, type y in the PowerShell window and press Enter' }
            $answer = if ($Unattended) { 'n' } else { Read-Host '  Install it again anyway (it repairs a broken install)? (y/n)' }
        }
        if ($answer -notmatch '^[yY]') {
            Set-DownloadHud @{ close = $true; current = $true }
            Say "  To hear her: right-click the Koaxia K by the clock > Test voice. Problems: 'Kafka Doctor' on the desktop."
            return
        }
    } elseif ($installedTag -and $hasVoice) {
        Say "  $(Get-KitName $installedTag) is installed: this updates it to $kitLabel."
    }

    $downloads = Join-Path $Root "download-$tag"
    $kitDir = Join-Path $Root 'kit'
    Assert-KitDir $kitDir
    $zip = Join-Path $downloads $zipName
    $unpackedMark = Join-Path $Root "unpacked-$tag.txt"
    $kitFolder = Join-Path $kitDir ($zipName -replace '\.zip$', '')
    $haveKit = (Test-Path -LiteralPath $unpackedMark) -and (Test-Path -LiteralPath (Join-Path $kitFolder 'install\install.ps1'))
    if (-not $haveKit) { Assert-KitClosed $kitDir }

    # Fast update mode: when a healthy existing install already has the Qwen 1.7B model, Piper ONNX,
    # and verified Python/PyTorch venv, download only the tiny ~10 MB code/UI/bridge update archive
    # instead of re-downloading the 7.3 GB offline kit. Set $env:KAFKA_FULL_KIT = '1' to force full kit.
    $updateAsset = $assets | Where-Object { $_.name -eq 'KafkaTTS_update.zip' } | Select-Object -First 1
    $updateShaAsset = $assets | Where-Object { $_.name -eq 'KafkaTTS_update.zip.sha256' } | Select-Object -First 1
    # Only the release's own archive with its SHA-256 beside it. A full-only kit needs no Python probe.
    $fastZipUrl = if ($updateAsset -and $updateShaAsset) { "$($updateAsset.browser_download_url)" } else { '' }
    $canFastUpdate = $false
    if ($fastZipUrl -and -not $isBeta -and -not $haveKit -and $existingInstallDir -and ($env:KAFKA_FULL_KIT -ne '1') -and
        (Test-Path -LiteralPath $existingInstallDir) -and -not (Test-Path -LiteralPath (Join-Path $existingInstallDir 'native-files.sha256'))) {
        # A move to another drive that was cut off left some of it in the earlier folder (MovedFrom): the installer goes on with that,
        # so it counts too.
        $places = @(@($existingInstallDir) + @((Get-Item -LiteralPath $SettingsKey).GetValue('MovedFrom')) | Where-Object { "$_" -match '^[A-Za-z]:\\.' -and (Test-Path -LiteralPath "$_") })
        # The first whole environment in them, as install.ps1 takes it (install\common.ps1 Test-WholeVenv; this is its copy): with the
        # interpreter it was made from still there (pyvenv.cfg's home, a path on a drive of this PC)
        $venvDir = ''
        foreach ($venv in @($places | ForEach-Object { "$_\venv" })) {
            $cfgLine = @(Get-Content -LiteralPath "$venv\pyvenv.cfg" -Encoding UTF8 -ErrorAction SilentlyContinue | Where-Object { "$_" -match '^\s*home\s*=' }) | Select-Object -First 1
            $venvHome = ("$cfgLine" -replace '^\s*home\s*=\s*', '').Trim()
            if ($venvHome -notmatch '^[A-Za-z]:\\') { continue }
            $lacks = @("$venv\.kafka-ok", "$venv\Scripts\python.exe", "$venv\Scripts\pythonw.exe", "$venvHome\python.exe" | Where-Object { -not (Test-Path -LiteralPath $_) })
            if (-not $lacks.Count) { $venvDir = $venv; break }
        }
        $hasVenvOk = [bool]$venvDir
        if ($hasVenvOk) {
            # The installer runs that Python as administrator, so it keeps only one that no other program can change
            # (install\common.ps1 Test-TrustedVenv), in an install folder no other can change (Test-OnlyAdminsChange). Asked before it
            # runs here
            $runs = @((Split-Path $venvDir), $venvDir, "$venvDir\Scripts", "$venvDir\Scripts\python.exe", "$venvDir\Lib", "$venvDir\Lib\site-packages", $venvHome, "$venvHome\python.exe")
            if (@($runs | Where-Object { -not (Test-AdminsOnly $_ -InstallFolder:($_ -eq (Split-Path $venvDir))) }).Count) {
                $hasVenvOk = $false
                Say '  Programs without administrator rights could change the installed Python: getting the full kit, which makes it again.' 'Yellow'
            }
        }
        if ($hasVenvOk) {
            # The installer keeps the venv only when its packages are the kit's pins (install\common.ps1
            # $VenvPins, Test-KeptVenv; this is its copy): an older one is made again, from the full kit's wheels.
            $pins = [ordered]@{ 'torch' = '2.10.0+cu128'; 'torchaudio' = '2.10.0+cu128'; 'faster-qwen3-tts' = '0.5.4'; 'transformers' = '5.15.1+koaxia.1'; 'piper-tts' = '1.9.0'; 'qwen-tts-hf' = '0.1.1.post1+koaxia.1'; 'accelerate' = '1.12.0+koaxia.1' }
            $retired = @('brotli', 'fastapi', 'gradio', 'gradio-client', 'groovy', 'hf-gradio', 'opentelemetry-api', 'orjson', 'pandas', 'pillow', 'pydub', 'pystray', 'python-dateutil', 'python-multipart', 'pytz', 'safehttpx', 'semantic-version', 'six', 'starlette', 'tomlkit', 'tzdata', 'uvicorn')
            $probe = 'import importlib.metadata as m, sys; d = {x.metadata[''Name''].lower().replace(''_'', ''-''): x.version for x in m.distributions() if x.metadata[''Name'']}; print('';''.join(p + ''='' + d.get(p, '''') for p in sys.argv[1:]))'
            $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
            $said = "$(@(& (Join-Path $venvDir 'Scripts\python.exe') -c $probe @(@($pins.Keys) + $retired) 2>$null) | Select-Object -Last 1)"
            $ErrorActionPreference = $saved
            $have = @{}
            foreach ($pair in $said.Split(';')) { $kv = $pair.Split('=', 2); if ($kv.Count -eq 2) { $have[$kv[0].Trim()] = $kv[1].Trim() } }
            foreach ($name in @($pins.Keys)) { if ($have[$name] -ne $pins[$name]) { $hasVenvOk = $false } }
            foreach ($name in $retired) { if ($have[$name]) { $hasVenvOk = $false } }
            if (-not $hasVenvOk) { Say '  The installed Python packages do not match this kit: getting the full kit.' 'Yellow' }
        }
        $hasModelOk = @($places | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'models\Qwen--Qwen3-TTS-12Hz-1.7B-Base\model.safetensors') }).Count -gt 0
        $hasPiperOk = @($places | Where-Object { Test-Path -LiteralPath (Join-Path $_ 'piper\en_US-kafka-medium.onnx') }).Count -gt 0
        $canFastUpdate = $hasVenvOk -and $hasModelOk -and $hasPiperOk
    }
    $fastUpdateMode = $canFastUpdate -and (-not $haveKit) -and [bool]$fastZipUrl

    if ($fastUpdateMode) {
        $updSizeMB = if ($updateAsset -and $updateAsset.size) { [Math]::Round(([double]$updateAsset.size) / 1MB, 1) } else { 0 }
        $sizeNote = if ($updSizeMB -gt 0) { "$updSizeMB MB" } else { 'lightweight archive' }
        Step "Fast update to $kitName ($sizeNote - keeping your Qwen3-TTS 1.7B model, Piper voice and Python runtime)"
        New-Item -ItemType Directory -Force -Path $downloads | Out-Null
        $updZip = Join-Path $downloads 'KafkaTTS_update.zip'
        $updTotal = if ($updateAsset -and $updateAsset.size) { [int64]$updateAsset.size } else { [int64](15 * 1MB) }
        Set-DownloadHud @{ stage = 2; doneBytes = 0; totalBytes = $updTotal; partialPath = $updZip; title = "Fast update to $kitName ($sizeNote)"; sub = 'Keeping your Qwen3-TTS 1.7B model, Piper voice and Python runtime'; detail = 'Downloading only the updated server, app, bridge and guide files' }
        $curl = Join-Path $env:SystemRoot 'System32\curl.exe'
        if (Test-Path -LiteralPath $curl) {
            $curlArgs = @('-L', '--fail', '--retry', '5', '--retry-delay', '3', '--connect-timeout', '30', '-H', 'User-Agent: kafka-kit-installer', '-o', $updZip, $fastZipUrl)
            if ($script:UiStateFile) { $curlArgs = @('-sS') + $curlArgs }
            & $curl @curlArgs
            if ($LASTEXITCODE -ne 0) { Fail "Fast update download failed (curl exit code $LASTEXITCODE)." "check the internet connection. $Again" }
        } else {
            Invoke-WebRequest -Uri $fastZipUrl -OutFile $updZip -UseBasicParsing -Headers @{ 'User-Agent' = 'kafka-kit-installer' } -TimeoutSec 120
        }
        Set-DownloadHud @{ stage = 4; pct = 82; title = 'Checking the fast update (SHA-256)'; detail = 'Checking KafkaTTS_update.zip against its SHA-256' }
        $shaText = [Text.Encoding]::UTF8.GetString((Invoke-WebRequest -Uri $updateShaAsset.browser_download_url -UseBasicParsing -Headers @{ 'User-Agent' = 'kafka-kit-installer' } -TimeoutSec 60).Content)
        # Fails closed: a checksum file that does not hold a SHA-256 stops the update like a wrong one.
        $wantUpdSha = if ($shaText -match '^([0-9a-fA-F]{64})\b') { $Matches[1].ToUpper() } else { '' }
        if (-not $wantUpdSha) {
            Remove-Item -LiteralPath $updZip -Force -ErrorAction SilentlyContinue
            Fail 'The fast update checksum (KafkaTTS_update.zip.sha256) could not be read.' $Again
        }
        if ((Get-FileHash -LiteralPath $updZip -Algorithm SHA256).Hash -ne $wantUpdSha) {
            Remove-Item -LiteralPath $updZip -Force -ErrorAction SilentlyContinue
            Fail 'The fast update archive came down damaged (SHA-256 mismatch).' $Again
        }
        Say '  fast update archive verified (SHA-256 OK)' 'Green'
        Step 'Unpacking fast update'
        Set-DownloadHud @{ stage = 5; pct = 92; title = 'Unpacking the fast update'; sub = 'Ready in seconds'; detail = 'Extracting the updated TTS server, app and bridge files' }
        $fresh = Join-Path $Root 'kit.new'
        if (Test-Path -LiteralPath $fresh) { Remove-Item -LiteralPath $fresh -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $fresh | Out-Null
        $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
        $unzipped = $false
        if (Test-Path -LiteralPath $tar) {
            & $tar -xf $updZip -C $fresh
            $unzipped = $LASTEXITCODE -eq 0
        }
        if (-not $unzipped) {
            Remove-Item -LiteralPath $fresh -Recurse -Force -ErrorAction SilentlyContinue
            New-Item -ItemType Directory -Force -Path $fresh | Out-Null
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::ExtractToDirectory($updZip, $fresh)
        }
        $topDir = Get-ChildItem -LiteralPath $fresh -Directory | Select-Object -First 1
        if (-not $topDir -or -not (Test-Path -LiteralPath (Join-Path $topDir.FullName 'install\install.ps1'))) {
            Remove-Item -LiteralPath $fresh -Recurse -Force -ErrorAction SilentlyContinue
            Fail 'The fast update archive did not contain install\install.ps1.' $Again
        }
        if (-not (Test-Path -LiteralPath (Join-Path $topDir.FullName 'kit-version.txt'))) {
            Set-Content -LiteralPath (Join-Path $topDir.FullName 'kit-version.txt') -Value $tag
        }
        Remove-KitDir $kitDir
        Move-Item -LiteralPath $fresh -Destination $kitDir
        $kitFolder = Join-Path $kitDir $topDir.Name
        Remove-Item -LiteralPath $downloads -Recurse -Force -ErrorAction SilentlyContinue
        Say "  unpacked fast update to $kitFolder" 'Green'
    } elseif (-not $haveKit) {
        # ---- 3. Room on the disk -----------------------------------------------------------------
        New-Item -ItemType Directory -Force -Path $downloads | Out-Null
        $have = [int64]0
        foreach ($p in $parts) {
            foreach ($f in (Join-Path $downloads $p.name), (Join-Path $downloads "$($p.name).partial")) {
                if (Test-Path -LiteralPath $f) { $have += (Get-Item -LiteralPath $f).Length }
            }
        }
        if (Test-Path -LiteralPath $zip) { $have += (Get-Item -LiteralPath $zip).Length }
        $drive = [IO.Path]::GetPathRoot([IO.Path]::GetFullPath($Root))
        $need = [Math]::Max([int64]0, $zipSize - $have) + $unpacked + 1GB
        $installDrive = [IO.Path]::GetPathRoot($env:ProgramFiles)
        if ($isBeta -and -not $gone -and "$existingInstallDir" -match '^[A-Za-z]:\\') {
            $installDrive = [IO.Path]::GetPathRoot($existingInstallDir)
        }
        if ($drive -ieq $installDrive -and ($isBeta -or -not $hasVoice -or $gone)) {
            # Native files are copied before the Alpha's files can be removed. A fresh Alpha builds Python too.
            if ($isBeta) { $need += $unpacked } else { $need += 13GB }
        }
        $free = (New-Object IO.DriveInfo $drive).AvailableFreeSpace
        Say "  disk $drive : $(GB $free) GB free, about $(GB $need) GB needed"
        if ($free -lt $need) {
            Fail "Not enough room on $drive : the kit needs about $(GB $need) GB free and there is $(GB $free) GB." "empty the Recycle Bin and delete what you do not need (Settings > System > Storage shows what is big). $Again"
        }
        if (-not $Unattended -and -not $script:UiStateFile) {
            Write-Host ''
            Write-Host '  +======================================================================+' -ForegroundColor Magenta
            Write-Host '  |  :: READY TO DOWNLOAD KOAXIA TTS BY TJX                              |' -ForegroundColor Cyan
            Write-Host '  +----------------------------------------------------------------------+' -ForegroundColor DarkMagenta
            Write-Host ("  |  Release : $tag ($($parts.Count) parts, $(GB $zipSize) GB total)".PadRight(72) + '|') -ForegroundColor Gray
            Write-Host ("  |  Includes: $includes".PadRight(72) + '|') -ForegroundColor Gray
            Write-Host ("  |  GitHub  : https://github.com/T-J-X/Koaxia-TTS".PadRight(72) + '|') -ForegroundColor Gray
            Write-Host '  +======================================================================+' -ForegroundColor Magenta
            $go = Read-Host '  Press Enter to start downloading (or type Q to cancel)'
            if ($go -match '^[qQ]') { Set-DownloadHud @{ close = $true }; Say '  Cancelled.' 'Yellow'; return }
        }

        # ---- 4. Download, resuming what is there -------------------------------------------------
        $curl = Join-Path $env:SystemRoot 'System32\curl.exe'
        $i = 0
        $doneBytes = [int64]0
        foreach ($p in $parts) {
            $i++
            $file = Join-Path $downloads $p.name
            $partial = "$file.partial"
            $want = [int64]$p.size
            if ((Test-Path -LiteralPath $zip) -and (Get-Item -LiteralPath $zip).Length -eq $zipSize) { break }   # joined already
            if ((Test-Path -LiteralPath $file) -and (Get-Item -LiteralPath $file).Length -eq $want) {
                $doneBytes += $want
                Say "  part $i of $($parts.Count) ($($p.name)): downloaded already"
                Set-DownloadHud @{ stage = 2; doneBytes = $doneBytes; totalBytes = $zipSize; title = "Part $i of $($parts.Count) is here already"; detail = "$($p.name) is on disk and checked, so it is skipped" }
                continue
            }
            for ($try = 1; $try -le 2; $try++) {
                Step "Downloading part $i of $($parts.Count): $($p.name), $(GB $want) GB"
                Set-DownloadHud @{ stage = 2; doneBytes = $doneBytes; totalBytes = $zipSize; partialPath = $partial; title = "Downloading part $i of $($parts.Count) ($($p.name))"; detail = 'It carries on by itself if the connection drops. Every part is checked (SHA-256).' }
                if ((Test-Path -LiteralPath $partial) -and (Get-Item -LiteralPath $partial).Length -gt $want) { Remove-Item -LiteralPath $partial -Force }
                $got = if (Test-Path -LiteralPath $partial) { (Get-Item -LiteralPath $partial).Length } else { 0 }
                if ($got -gt 0 -and $got -lt $want) { Say "  carrying on from $(GB $got) GB" }
                $why = ''
                # curl.exe (Windows 10 1803 and later): -C - carries on from the end of the file, so a dropped
                # connection costs nothing; tried again while it gets further. Else BITS.
                for ($round = 1; $got -lt $want -and $round -le 6; $round++) {
                    if (Test-Path -LiteralPath $curl) {
                        $curlArgs = @('-L', '--fail', '--retry', '5', '--retry-delay', '5', '--connect-timeout', '30', '-C', '-', '-o', $partial, $p.browser_download_url)
                        if ($script:UiStateFile) { $curlArgs = @('-sS') + $curlArgs }
                        & $curl @curlArgs
                        $why = "curl exit code $LASTEXITCODE"
                    } else {
                        try { Start-BitsTransfer -Source $p.browser_download_url -Destination $partial -DisplayName "Kafka kit $($p.name)"; $why = '' }
                        catch { $why = $_.Exception.Message }
                    }
                    $before = $got
                    $got = if (Test-Path -LiteralPath $partial) { (Get-Item -LiteralPath $partial).Length } else { 0 }
                    if ($got -lt $want -and $got -le $before) { break }   # no further: the connection is down
                    if ($got -lt $want) {
                        Say "  the connection dropped at $(GB $got) GB: carrying on" 'Yellow'
                        Set-DownloadHud @{ stage = 2; doneBytes = $doneBytes; totalBytes = $zipSize; partialPath = $partial; title = "Carrying on with part $i of $($parts.Count) ($($p.name))"; detail = "The connection dropped at $(GB $got) GB: carrying on by itself" }
                        Start-Sleep -Seconds 5
                    }
                }
                if ($got -ne $want) {
                    Fail "Downloading $($p.name) stopped at $(GB $got) of $(GB $want) GB ($why)." "check the internet connection. $Again"
                }
                if ($sha[$p.name]) {
                    Say '  checking it'
                    Set-DownloadHud @{ stage = 2; doneBytes = ($doneBytes + $want); totalBytes = $zipSize; title = "Checking part $i of $($parts.Count) (SHA-256)"; detail = "Checking $($p.name) against its SHA-256" }
                    if ((Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash -ne $sha[$p.name].ToUpper()) {
                        Remove-Item -LiteralPath $partial -Force
                        if ($try -eq 1) { Say "  $($p.name) came down damaged: downloading it again" 'Yellow'; continue }
                        Fail "$($p.name) came down damaged twice (its SHA-256 does not match)." "check the internet connection; if antivirus or a firewall inspects downloads, pause it for this. $Again"
                    }
                }
                Move-Item -LiteralPath $partial -Destination $file -Force
                $doneBytes += $want
                break
            }
        }

        # ---- 5. Join and check -------------------------------------------------------------------
        if (-not ((Test-Path -LiteralPath $zip) -and (Get-Item -LiteralPath $zip).Length -eq $zipSize)) {
            Step "Joining the $($parts.Count) parts into $zipName"
            Set-DownloadHud @{ stage = 3; pct = 76; watchFile = $zip; totalBytes = $zipSize; title = "Joining $($parts.Count) parts into $zipName"; detail = 'Putting the downloaded parts together on disk' }
            $out = [IO.File]::Open($zip, 'Create', 'Write', 'None')
            try {
                $buffer = New-Object byte[] (4MB)
                foreach ($p in $parts) {
                    $in = [IO.File]::OpenRead((Join-Path $downloads $p.name))
                    try { while (($n = $in.Read($buffer, 0, $buffer.Length)) -gt 0) { $out.Write($buffer, 0, $n) } } finally { $in.Dispose() }
                    Say "  added $($p.name)"
                }
            } finally { $out.Dispose() }
        }
        Step 'Checking the kit (a minute or two)'
        Set-DownloadHud @{ stage = 4; pct = 86; title = 'Checking the kit (SHA-256)'; sub = "Checking all $(GB $zipSize) GB (a minute or two)"; detail = "Checking $zipName against its SHA-256" }
        if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $zipSha.ToUpper()) {
            Remove-Item -LiteralPath $zip -Force
            foreach ($p in $parts) { Remove-Item -LiteralPath (Join-Path $downloads $p.name) -Force -ErrorAction SilentlyContinue }
            Fail 'The joined kit is damaged (its SHA-256 does not match), so the parts were deleted.' $Again
        }
        Say '  the kit is complete and checked' 'Green'
        foreach ($p in $parts) { Remove-Item -LiteralPath (Join-Path $downloads $p.name) -Force -ErrorAction SilentlyContinue }

        # ---- 6. Unpack ---------------------------------------------------------------------------
        Step 'Unpacking the kit (a few minutes)'
        Set-DownloadHud @{ stage = 5; pct = 92; title = 'Unpacking the kit'; sub = 'Extracting the voice model, the runtime and the signed Rust bridge (a few minutes)'; detail = 'Unpacking into a staging folder next to the download' }
        $fresh = Join-Path $Root 'kit.new'
        if (Test-Path -LiteralPath $fresh) { Remove-Item -LiteralPath $fresh -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $fresh | Out-Null
        $tar = Join-Path $env:SystemRoot 'System32\tar.exe'
        $unzipped = $false
        if (Test-Path -LiteralPath $tar) {
            & $tar -xf $zip -C $fresh
            $unzipped = $LASTEXITCODE -eq 0
        }
        if (-not $unzipped) {
            Remove-Item -LiteralPath $fresh -Recurse -Force -ErrorAction SilentlyContinue
            New-Item -ItemType Directory -Force -Path $fresh | Out-Null
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::ExtractToDirectory($zip, $fresh)
        }
        # Every file the kit lists, at its size (kit-manifest.txt): an unpack that stopped is caught here.
        $top = Join-Path $fresh ($zipName -replace '\.zip$', '')
        $manifest = Join-Path $top 'kit-manifest.txt'
        if (-not (Test-Path -LiteralPath $manifest)) { Fail 'The unpacked kit has no kit-manifest.txt.' $Again }
        foreach ($line in Get-Content -LiteralPath $manifest) {
            if ($line -notmatch '^(\d+) (.+)$') { continue }
            $f = Get-Item -LiteralPath (Join-Path $top ($Matches[2] -replace '/', '\')) -ErrorAction SilentlyContinue
            if (-not $f -or $f.Length -ne [int64]$Matches[1]) {
                Remove-Item -LiteralPath $fresh -Recurse -Force -ErrorAction SilentlyContinue
                Fail "Unpacking the kit failed at $($Matches[2]) (antivirus, or the disk is full)." "make room on the disk, and if Windows Security > Protection history lists a Kafka file, allow it. $Again"
            }
        }
        Remove-KitDir $kitDir
        Move-Item -LiteralPath $fresh -Destination $kitDir
        Set-Content -LiteralPath $unpackedMark -Value $tag
        Remove-Item -LiteralPath $downloads -Recurse -Force -ErrorAction SilentlyContinue
        Say "  unpacked to $kitFolder" 'Green'
    } else {
        Say "  kit $tag is downloaded and unpacked already ($kitFolder)"
    }
    # Older downloads and their marks (by a kit's tag, not by any other name that starts so)
    Get-ChildItem -LiteralPath $Root -Filter 'download-kit-*' -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne "download-$tag" } |
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
    Get-ChildItem -LiteralPath $Root -Filter 'unpacked-kit-*.txt' -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -ne "unpacked-$tag.txt" } |
        Remove-Item -Force -ErrorAction SilentlyContinue

    # ---- 7. Install (one "allow changes" question from Windows) --------------------------------------
    $wow = 'Wow', 'WowT', 'WowB', 'WowClassic', 'WowClassicT', 'WowClassicB'
    if (Get-Process -Name $wow -ErrorAction SilentlyContinue) {
        # No key to press: the app's update card says that it installs once the game is closed (wow: so that a newer app knows
        # it waits). The state is written again each minute, as the card takes one that has not moved for 4 minutes for a
        # window that wants a key
        Say '  World of Warcraft is running. Close it completely: the installer then opens by itself (click Yes when Windows asks).' 'Yellow'
        for ($waited = 0; Get-Process -Name $wow -ErrorAction SilentlyContinue; $waited++) {
            if ($waited % 60 -eq 0) { Set-DownloadHud @{ stage = 5; pct = 96; wow = $true; title = 'Close World of Warcraft'; sub = 'The installer then opens by itself: click Yes when Windows asks'; detail = 'The kit is downloaded and checked.' } }
            Start-Sleep -Seconds 1
        }
    }
    # (the installer closes the app and puts a new one in its place: once it has started, there may be no button to click)
    $afterThat = if ($FromApp) { "Then open PowerShell from the Start menu and paste this line, which carries on where it stopped:`n    irm https://raw.githubusercontent.com/$Repo/main/get-kafka.ps1 | iex" } else { $Again }
    Step 'Installing: click Yes when Windows asks to allow changes. The Koaxia TTS installer opens its own window.'
    Set-DownloadHud @{ stage = 5; pct = 100; done = $true; title = 'Ready: opening the installer'; sub = 'Click Yes when Windows asks to allow changes'; detail = 'This window closes and the Koaxia TTS installer opens.' }
    Start-Sleep -Milliseconds 600
    Set-DownloadHud @{ close = $true; done = $true }   # still done: the app's update bar must not read it as a cancel
    $uiScript = Join-Path $kitFolder 'install\installer-ui.ps1'
    $instLogRoot = Join-Path $env:LOCALAPPDATA 'KafkaTTS'
    $instErrFile = Join-Path $instLogRoot 'installer-error.log'
    $instStatusFile = Join-Path $instLogRoot 'installer-status.txt'
    $liveLog = Join-Path $instLogRoot 'install-live.log'
    $rustExe = Join-Path $kitFolder $RustInstallerExe
    $useRust = Test-NativeKit $kitFolder $isBeta
    Remove-Item -LiteralPath $instErrFile, $instStatusFile, $installedFile -Force -ErrorAction SilentlyContinue   # (the last is written again at the end)
    if (-not $useRust -and (Get-InstallerEngine) -eq 'rust') {
        if (Test-Path -LiteralPath $rustExe -PathType Leaf) { $useRust = $true }
        else { Say "  InstallerEngine is rust, but this kit has no $($RustInstallerExe): the PowerShell installer installs it." 'Yellow' }
    }
    if ($useRust) {
        # The app's own installer, elevated: --install --kit <the kit folder> [--fast-update] [--yes]
        $rustArgs = @('--install', '--kit', "`"$kitFolder`"")
        if ($fastUpdateMode) { $rustArgs += '--fast-update' }
        if ($Unattended) { $rustArgs += '--yes' }
        $window = -not $Unattended -and (Test-Path -LiteralPath (Join-Path $kitFolder $RustInstallerWindow) -PathType Leaf)
        try {
            if ($window) {
                # Its window, not elevated: that one starts the installer, and Windows asks then
                $rustArgs[0] = '--setup'
                $run = Start-Process -FilePath $rustExe -PassThru -ArgumentList $rustArgs
                $null = $run.Handle   # without it there is no exit code
                $run.WaitForExit()    # not -Wait: that also waits for the app the window opens at the end
            } else {
                $run = Start-Process -FilePath $rustExe -Verb RunAs -Wait -PassThru -ArgumentList $rustArgs
            }
        } catch {
            if ($window) { Fail "The installer's window did not open: $($_.Exception.Message)" $Again }
            Fail 'The installer needs administrator rights, and Windows did not give them (No was clicked?).' "$Again Click Yes when Windows asks (on an account that is not an administrator, the PC's owner types their password there)."
        }
        if ($run.ExitCode -eq $RustInstallerCancelled) {
            Say '  Installation was cancelled before starting.' 'Yellow'
            return
        }
        if ($run.ExitCode -eq $RustInstallerNeedsFullKit -and $fastUpdateMode) {
            Say '  This PC needs the full kit for this update. Getting it now.' 'Yellow'
            $env:KAFKA_FULL_KIT = '1'
            try { & $MyInvocation.MyCommand.ScriptBlock } finally { $env:KAFKA_FULL_KIT = $null }   # this script again
            return
        }
        if ($run.ExitCode -ne 0) {
            # The exe's installer logs where only administrators write (it never writes as administrator in a folder the player can)
            $rustLog = Join-Path $env:ProgramData 'KafkaTTS\install-live.log'
            $code = if ($window) { '' } else { " (exit code $($run.ExitCode))" }   # (the window has said why)
            Fail "The installer stopped$code." "check the installer log ($rustLog). $afterThat"
        }
    } else {
        if (-not $Unattended -and (Test-Path -LiteralPath $uiScript)) {
            try {
                $uiArgs = @('-STA', '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$uiScript`"")
                if ($fastUpdateMode) { $uiArgs += '-FastUpdate' }
                $run = Start-Process -FilePath $WindowsPowerShell -Verb RunAs -WindowStyle Hidden -Wait -PassThru `
                    -ArgumentList $uiArgs
            } catch {
                Fail 'The installer needs administrator rights, and Windows did not give them (No was clicked?).' "$Again Click Yes when Windows asks (on an account that is not an administrator, the PC's owner types their password there)."
            }
        } else {
            $script = (Join-Path $kitFolder 'install\install.ps1').Replace("'", "''")
            $fastFlag = if ($fastUpdateMode) { ' -SkipPython -Yes' } else { '' }
            $pause = if ($Unattended) { '' } else { "Write-Host ''; Read-Host 'Press Enter to close this window' | Out-Null; " }
            # Encoded, so that no path (spaces, apostrophes) is broken on the way. A stop is shown, and kept.
            $command = "`$Host.UI.RawUI.WindowTitle = 'Koaxia TTS by TJX - Installer'; `$code = 0; " +
                       "try { & '$script'$fastFlag } catch { Write-Host ''; Write-Host `$_ -ForegroundColor Red; `$code = 1 }; " +
                       "$pause exit `$code"
            $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($command))
            try {
                $run = Start-Process -FilePath $WindowsPowerShell -Verb RunAs -Wait -PassThru `
                    -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-EncodedCommand', $encoded
            } catch {
                Fail 'The installer needs administrator rights, and Windows did not give them (No was clicked?).' "$Again Click Yes when Windows asks (on an account that is not an administrator, the PC's owner types their password there)."
            }
        }
        if ($run.ExitCode -ne 0) {
            # Kits up to 0.13.4 say it in a file only; when another account approved the install, that file is in its folder
            $statusWord = if (Test-Path -LiteralPath $instStatusFile) { "$(Get-Content -LiteralPath $instStatusFile -Raw -ErrorAction SilentlyContinue)".Trim() } else { '' }
            if ($statusWord -eq 'cancelled' -or $run.ExitCode -eq $RustInstallerCancelled) {
                Say '  Installation was cancelled before starting.' 'Yellow'
                return
            }
            $errDetail = if (Test-Path -LiteralPath $instErrFile) { (Get-Content -LiteralPath $instErrFile -Raw -ErrorAction SilentlyContinue).Trim() } else { '' }
            if ($errDetail) {
                Fail "The installer failed to start: $errDetail" "check $instErrFile. $afterThat"
            }
            # Where only administrators write, or in kits up to 0.13.4 the player's folder: the newer one
            $logs = @((Join-Path $env:ProgramData 'KafkaTTS\install-live.log'), $liveLog | Where-Object { Test-Path -LiteralPath $_ } | Sort-Object { (Get-Item -LiteralPath $_).LastWriteTime } -Descending)
            if ($logs.Count) { $liveLog = $logs[0] }
            Fail "The installer stopped (exit code $($run.ExitCode))." "$(if (Test-Path -LiteralPath $liveLog) { "check the installer log ($liveLog). " })$afterThat"
        }
    }
    Set-Content -LiteralPath $installedFile -Value $tag
    Step 'KOAXIA TTS // DONE'
    Say "  Koaxia TTS $kitName by TJX is installed. Start WoW, type /sp and pick 'Spoken Players Kafka'." 'Green'
    Say '  The Koaxia K by the clock opens the app. No dot: her real voice is ready. An amber dot: Piper speaks for now. A red dot: the TTS server is off or has a problem.'
    Say '  GitHub: https://github.com/T-J-X/Koaxia-TTS' 'Cyan'
    if (-not $fastUpdateMode) {
        Say "  The kit stays in $kitFolder (about $(GB $unpacked) GB); you can delete that folder if you need the room."
    }
} catch {
    $said = "$($_.Exception.Message)"
    # (a stop that says what to do may name another line than this one)
    $next = if ($said -match 'Do this: ') { 'You can close this window: the PowerShell window says the same.' } else { "You can close this window. $Again" }
    Set-DownloadHud @{ stage = 2; error = $said; title = 'Download stopped'; detail = $next }
    Say ''
    Say "  STOPPED: $said" 'Red'
    Say ''
    if ($Unattended) { exit 1 }   # tests: run as a file, the exit code tells
    if ($env:KAFKA_KIT_PAUSE -eq '1') {
        # Started by an update button in its own window, which would close before this could be read
        try { Read-Host '  Press Enter to close this window' | Out-Null } catch { }
    }
}
}
