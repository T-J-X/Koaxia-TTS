<#
.SYNOPSIS
  What the installer runs as administrator, and what it leaves to the player's account, on Windows PowerShell 5.1:
  only a Python that administrators alone can change, only setups their publisher signed, TEMP and the search paths that
  no other program can change, files in the player's folders handled without following a link, and the voice test as the
  player. Also what Kafka Doctor needs: the server's processes whichever supervisor runs, and a request over its pipe.
  Run by installer_checks.ps1. Needs administrator rights and makes its own folders, tasks and processes, which it
  removes. A CI runner or a test PC only, and not one where Koaxia TTS is installed: it takes away the certificate that
  voice is signed with. Exits 1 on any failure.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File install\tests\elevated_checks.ps1
#>
$ErrorActionPreference = 'Stop'
$install = Split-Path $PSScriptRoot -Parent
$failed = 0
function Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    if ($Ok) { Write-Host "ok    $Name" } else { Write-Host "FAIL  $Name $Detail" -ForegroundColor Red; $script:failed++ }
}
. (Join-Path $install 'common.ps1')
if (Get-RegValue $SettingsKey 'InstallDir') { throw 'Koaxia TTS is installed here: these checks would take away the certificate its voice is signed with' }

$icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
$cmdExe = Join-Path $env:SystemRoot 'System32\cmd.exe'
$psExe = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$base = Join-Path ([IO.Path]::GetTempPath()) "kafka_elevated_$PID"
$pyLocked = Join-Path $env:ProgramFiles "KafkaPythonCheck_$PID"
$pyOpen = Join-Path $env:SystemDrive "\kafka_python_open_$PID"
$pyVenv = Join-Path $env:ProgramFiles "KafkaVenvCheck_$PID"
$pyInner = Join-Path $env:ProgramFiles "KafkaInnerPythonCheck_$PID"
$autoRunKey = 'HKCU:\Software\Microsoft\Command Processor'
$savedAutoRun = (Get-ItemProperty -LiteralPath $autoRunKey -Name 'AutoRun' -ErrorAction SilentlyContinue).AutoRun
$hadSettings = Test-Path -LiteralPath $SettingsKey
$savedEnv = @{ PATH = $env:PATH; PYTHONPATH = $env:PYTHONPATH; ProgramFiles = $env:ProgramFiles }
$realRegValue = ${function:Get-RegValue}
$script:hklmPython = ''; $script:hkcuPython = ''
$started = @()
function Write-Stub([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
}
function Get-Owner([string]$Path) { (Get-Acl -LiteralPath $Path).GetOwner([Security.Principal.SecurityIdentifier]).Value }
New-Item -ItemType Directory -Force -Path $base | Out-Null

try {
    # ---- Python: two copies of the runner's, one in Program Files and one in a folder users can change -------------
    $openRan = Join-Path $base 'open_python_ran.txt'
    $pathRan = Join-Path $base 'pythonpath_ran.txt'
    $pyBase = "$(@(Invoke-Quiet { & python -c 'import sys; print(sys.base_prefix)' }) | Select-Object -Last 1)".Trim()
    foreach ($to in $pyLocked, $pyOpen) {
        Invoke-Quiet { & (Join-Path $env:SystemRoot 'System32\robocopy.exe') $pyBase $to /E /XD site-packages test tests __pycache__ Doc tcl /NFL /NDL /NJH /NJS /NP } | Out-Null
        Invoke-Quiet { & $icacls $to /setowner '*S-1-5-32-544' /T /C /L /Q } | Out-Null
    }
    Invoke-Quiet { & $icacls $pyOpen /inheritance:r /grant '*S-1-5-18:(OI)(CI)F' /grant '*S-1-5-32-544:(OI)(CI)F' /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null
    # It runs as soon as that Python starts, with -I too
    Write-Stub (Join-Path $pyOpen 'Lib\sitecustomize.py') "open(r'$openRan', 'w').write('ran')`n"
    $lockedExe = Join-Path $pyLocked 'python.exe'
    $openExe = Join-Path $pyOpen 'python.exe'
    Check 'setup: a Python in Program Files and one in a folder users can change' ((Test-Path -LiteralPath $lockedExe) -and (Test-Path -LiteralPath $openExe)) "from $pyBase"
    Check 'Test-TrustedPython: one in Program Files is accepted' (Test-TrustedPython $lockedExe)
    Check 'Test-TrustedPython: one in a folder users can change is refused' (-not (Test-TrustedPython $openExe))
    $lib = Join-Path $pyLocked 'Lib'
    Invoke-Quiet { & $icacls $lib /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null
    Check 'Test-TrustedPython: one whose Lib users can change is refused' (-not (Test-TrustedPython $lockedExe))
    Invoke-Quiet { & $icacls $lib /remove:g '*S-1-5-32-545' /Q } | Out-Null
    $dlls = Join-Path $pyLocked 'DLLs'
    Invoke-Quiet { & $icacls $dlls /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null
    Check 'Test-TrustedPython: one whose DLLs users can change is refused' (-not (Test-TrustedPython $lockedExe))
    Invoke-Quiet { & $icacls $dlls /remove:g '*S-1-5-32-545' /Q } | Out-Null
    # An environment made from it: as good as its python.exe, the Python it was made from, and everything in it
    Invoke-Quiet { & $lockedExe -m venv --without-pip $pyVenv } | Out-Null
    Set-AdminOwner $pyVenv
    Check 'Test-TrustedVenv: one in Program Files, made from a Python there, is accepted' (Test-TrustedVenv $pyVenv)
    Invoke-Quiet { & $icacls $lib /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null
    Check 'Test-TrustedVenv: one made from a Python users can change is refused' (-not (Test-TrustedVenv $pyVenv))
    Check "Test-TrustedPython: so is that environment's own python.exe" (-not (Test-TrustedPython (Join-Path $pyVenv 'Scripts\python.exe')))
    Invoke-Quiet { & $icacls $lib /remove:g '*S-1-5-32-545' /Q } | Out-Null
    $venvLink = Join-Path $pyVenv 'Lib\site-packages\linked'
    New-Item -ItemType Junction -Path $venvLink -Target $base | Out-Null
    Check 'Test-TrustedVenv: one with a link in it is refused' (-not (Test-TrustedVenv $pyVenv))
    [IO.Directory]::Delete($venvLink, $false)
    Check 'Test-TrustedVenv: accepted again without them' (Test-TrustedVenv $pyVenv)
    # A pyvenv.cfg that names another Python: beside a Python that is no environment's, or one folder up, where the kit's has the
    # install folder
    $beside = Join-Path $pyLocked 'pyvenv.cfg'
    Write-Stub $beside "home = $pyOpen`r`n"
    $led = "$(Invoke-Quiet { & $lockedExe -I -c 'import sys; print(sys._base_executable)' })"
    Check 'setup: a Python follows a pyvenv.cfg beside it' ($led -ieq $openExe) "[$led]"
    Check 'Test-TrustedPython: one with a pyvenv.cfg beside it is refused; the environment made from it reads its own' (-not (Test-TrustedPython $lockedExe) -and (Test-TrustedVenv $pyVenv))
    Remove-Item -LiteralPath $beside -Force
    $innerExe = Join-Path $pyInner 'python\python.exe'
    Write-Stub $innerExe 'stands in for one'
    Set-AdminOwner $pyInner
    $plain = Test-TrustedPython $innerExe
    Write-Stub (Join-Path $pyInner 'pyvenv.cfg') "home = $pyOpen`r`n"
    $led = Test-TrustedPython $innerExe
    Remove-Item -LiteralPath (Join-Path $pyInner 'pyvenv.cfg') -Force
    Check 'Test-TrustedPython: one with a pyvenv.cfg one folder up is refused' ($plain -and -not $led -and (Test-TrustedPython $innerExe)) "without: $plain, with: $led"
    Invoke-Quiet { & $icacls $pyInner /grant '*S-1-5-32-545:(WD)' /Q } | Out-Null
    Check 'Test-TrustedPython: one where users can put a file one folder up is refused' (-not (Test-TrustedPython $innerExe) -and (Test-LockedPath (Split-Path $innerExe)))
    # Owned by the account the installer runs as: that account's other programs, which are not elevated, could change it
    Invoke-Quiet { & $icacls $lockedExe /setowner "$env:USERDOMAIN\$env:USERNAME" /Q } | Out-Null
    Check 'Test-TrustedPython: one this account owns is refused' (-not (Test-TrustedPython $lockedExe)) (Get-Owner $lockedExe)
    Invoke-Quiet { & $icacls $lockedExe /setowner '*S-1-5-32-544' /Q } | Out-Null
    $pyLink = Join-Path $base 'python-link'
    New-Item -ItemType Junction -Path $pyLink -Target $pyLocked | Out-Null
    Check 'Test-TrustedPython: one reached through a junction is refused' (-not (Test-TrustedPython (Join-Path $pyLink 'python.exe')))
    [IO.Directory]::Delete($pyLink, $false)

    # Find-Python whole, with stand-in registrations
    function Get-RegValue([string]$Path, [string]$Name) {
        if ($Path -notlike '*\Python\PythonCore\*') { return (& $realRegValue $Path $Name) }
        if ($Name -ne 'ExecutablePath' -or $Path -notlike '*\PythonCore\3.12\InstallPath') { return $null }
        if ($Path -like 'HKLM:\SOFTWARE\Python\*' -and $script:hklmPython) { return $script:hklmPython }
        if ($Path -like 'HKCU:*' -and $script:hkcuPython) { return $script:hkcuPython }
        return $null
    }
    function Find-PythonStrict {
        Set-StrictMode -Version 2   # as install.ps1 runs
        try { return "$(Find-Python 3>$null)" } catch { return "threw: $_" }
    }
    Remove-Item -LiteralPath $openRan -Force -ErrorAction SilentlyContinue
    $script:hklmPython = $openExe; $script:hkcuPython = $openExe
    $env:PATH = "$pyOpen;$($savedEnv.PATH)"
    $env:ProgramFiles = Join-Path $base 'no Program Files'
    $got = Find-PythonStrict
    Check 'Find-Python: a Python users can change (PATH, HKCU, HKLM) is refused and never started' ($got -like 'threw: No Python*' -and -not (Test-Path -LiteralPath $openRan)) "got [$got]"
    $env:ProgramFiles = $savedEnv.ProgramFiles
    Write-Stub (Join-Path $base 'pythonpath\sitecustomize.py') "open(r'$pathRan', 'w').write('ran')`n"
    $env:PYTHONPATH = Join-Path $base 'pythonpath'
    $script:hklmPython = $lockedExe
    $got = Find-PythonStrict
    Check "Find-Python: one in Program Files is found, and started without the player's PYTHONPATH" ($got -ieq $lockedExe -and -not (Test-Path -LiteralPath $pathRan)) "got [$got]"
    $env:KAFKA_CHECK_SECRET = 'kept out'
    $seen = "$(Invoke-InstallerPython $lockedExe @('-c', 'import os, sys; print(sys.flags.isolated, os.environ.get(''KAFKA_CHECK_SECRET''), os.getcwd().lower(), os.environ[''PIP_CONFIG_FILE''], len(sys.argv), sys.argv[1])', 'one argument with spaces'))"
    Check "Invoke-InstallerPython: isolated, in System32, with its own variables and the arguments whole" ($LASTEXITCODE -eq 0 -and
        $seen -eq "1 None $([Environment]::SystemDirectory.ToLower()) nul 2 one argument with spaces") $seen
    Check "Invoke-InstallerPython: puts this process's variables back" ($env:KAFKA_CHECK_SECRET -eq 'kept out' -and $env:PYTHONPATH -and -not $env:PIP_CONFIG_FILE -and
        $env:ComSpec -like '*\cmd.exe') "ComSpec $env:ComSpec"

    # What a program of the player's can have cmd run first (AutoRun in their registry): no cmd of the installer's may
    $autoRan = Join-Path $base 'autorun_ran.txt'
    New-Item -Path $autoRunKey -ErrorAction SilentlyContinue | Out-Null
    Set-ItemProperty -LiteralPath $autoRunKey -Name 'AutoRun' -Value "echo ran>>`"$autoRan`""
    & $cmdExe /c 'exit 0'
    Check 'setup: a cmd without /d runs AutoRun' (Test-Path -LiteralPath $autoRan)
    Remove-Item -LiteralPath $autoRan -Force -ErrorAction SilentlyContinue
    $seen = "$(Invoke-InstallerPython $lockedExe @('-c', 'import platform; print(platform._syscmd_ver()[2] == '''', platform.system(), platform.version())'))"
    Check "Invoke-InstallerPython: Python's platform module starts no cmd, and still knows this Windows" ($LASTEXITCODE -eq 0 -and $seen -match '^True Windows 10\.' -and
        -not (Test-Path -LiteralPath $autoRan)) $seen
    # A folder's name is a name: the variable in it stays unread, so its value is no command and no other folder's name
    $env:KAFKA_CHECK_NAME = 'other'
    $env:KAFKA_CHECK_COMMAND = "`" & echo ran>`"$autoRan`" & rem `""
    Write-Stub (Join-Path $base 'names\other\kept.txt') 'x'
    foreach ($name in '%KAFKA_CHECK_NAME%', '%KAFKA_CHECK_COMMAND%', "a! & b' (c)", 'plain') {
        $odd = Join-Path $base "names\$name"
        Write-Stub (Join-Path $odd 'sub\file.txt') 'x'
        [IO.File]::SetAttributes((Join-Path $odd 'sub\file.txt'), [IO.FileAttributes]::ReadOnly)
        try { Remove-KitTree $odd; $why = '' } catch { $why = "$_" }
        Check "Remove-KitTree: a folder called $name goes, and nothing else" (-not $why -and -not (Test-Path -LiteralPath $odd) -and (Test-Path -LiteralPath (Join-Path $base 'names\other\kept.txt'))) $why
    }
    $inUse = Join-Path $base 'names\in use\file.txt'
    Write-Stub $inUse 'x'
    $hold = [IO.File]::Open($inUse, 'Open', 'Read', 'None')
    try { Remove-KitTree (Split-Path $inUse); $why = '' } catch { $why = "$_" } finally { $hold.Dispose() }
    Check 'Remove-KitTree: one that is in use is said' ($why -like 'could not remove *in use*') $why
    $psi = New-InstallerStartInfo -PsExe $psExe -Script (Join-Path $base 'no such script.ps1') -InstallDir $base -VoiceName 'x' -PlayerName 'y' -LogFile (Join-Path $base 'started.log')
    $run = [Diagnostics.Process]::Start($psi); $run.WaitForExit()
    Check "none of the installer's cmd starts ran AutoRun" ((Test-Path -LiteralPath (Join-Path $base 'started.log')) -and -not (Test-Path -LiteralPath $autoRan))
} finally {
    if ($null -ne $savedAutoRun) { Set-ItemProperty -LiteralPath $autoRunKey -Name 'AutoRun' -Value $savedAutoRun } else { Remove-ItemProperty -LiteralPath $autoRunKey -Name 'AutoRun' -ErrorAction SilentlyContinue }
    Remove-Item Env:KAFKA_CHECK_NAME, Env:KAFKA_CHECK_COMMAND -ErrorAction SilentlyContinue
    Set-Item -Path function:Get-RegValue -Value $realRegValue
    foreach ($k in 'PATH', 'ProgramFiles') { Set-Item -Path "env:$k" -Value $savedEnv[$k] }
    if ($savedEnv.PYTHONPATH) { $env:PYTHONPATH = $savedEnv.PYTHONPATH } else { Remove-Item Env:PYTHONPATH -ErrorAction SilentlyContinue }
    Remove-Item Env:KAFKA_CHECK_SECRET -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $pyLocked, $pyOpen, $pyVenv, $pyInner -Recurse -Force -ErrorAction SilentlyContinue
}

try {
    # ---- Setups: an unsigned stand-in that leaves a mark, and Windows' own cmd.exe as one Microsoft signed ----------
    $setupRan = Join-Path $base 'setup_ran.txt'
    $unsigned = Join-Path $base 'unsigned_setup.exe'
    $source = 'public static class KafkaSetupStandIn { public static int Main() { System.IO.File.WriteAllText(@"__MARK__", "ran"); return 7; } }'
    Add-Type -OutputType ConsoleApplication -OutputAssembly $unsigned -TypeDefinition $source.Replace('__MARK__', $setupRan)
    $microsoft = Join-Path $base 'signed_setup.exe'
    Copy-Item -LiteralPath $cmdExe -Destination $microsoft
    function Get-SetupRefusal([string]$Path, [string]$Publisher) {
        try { [void](Invoke-SignedSetup $Path $Publisher '/d /c exit 0'); return '' } catch { return "$_" }   # '' when it ran
    }
    $why = Get-SetupRefusal $unsigned 'Microsoft Corporation'
    Check 'Invoke-SignedSetup: an unsigned setup is refused and never started' ($why -match 'not signed by' -and -not (Test-Path -LiteralPath $setupRan)) $why
    $changed = Join-Path $base 'changed_setup.exe'
    Copy-Item -LiteralPath $microsoft -Destination $changed
    $fs = [IO.File]::Open($changed, [IO.FileMode]::Append); $fs.WriteByte(0); $fs.Dispose()
    $why = Get-SetupRefusal $changed 'Microsoft Corporation'
    Check 'Invoke-SignedSetup: a signed setup with one byte more is refused' ($why -match 'not signed by') $why
    $why = Get-SetupRefusal $microsoft 'Python Software Foundation'
    Check "Invoke-SignedSetup: another publisher's setup is refused" ($why -match 'not signed by') $why
    $ownSigned = Join-Path $base 'own_signed_setup.exe'
    Copy-Item -LiteralPath $unsigned -Destination $ownSigned
    try {
        [void](Protect-BridgeDll -Path $ownSigned)
        $why = Get-SetupRefusal $ownSigned 'Microsoft Corporation'
        Check 'Invoke-SignedSetup: a valid signature by someone else is refused and never started' ((Get-AuthenticodeSignature -LiteralPath $ownSigned).Status -eq 'Valid' -and
            $why -match 'not signed by' -and -not (Test-Path -LiteralPath $setupRan)) $why
    } finally { Remove-BridgeCertificates }
    # Windows lets a running program's file be renamed, unless someone holds it without sharing that
    try { $code = Invoke-SignedSetup $microsoft 'Microsoft Corporation' "/d /c ren `"$microsoft`" swapped.exe && exit 3 || exit 7"; $why = '' } catch { $code = $null; $why = "$_" }
    Check 'Invoke-SignedSetup: a setup by its publisher runs, held in place, and returns its exit code' ($code -eq 7 -and (Test-Path -LiteralPath $microsoft)) "exit $code (3: it was not held) $why"
    # Certificates in Microsoft's name, as Get-PublisherProblem meets them after Windows has said Valid. A root of this check's own
    # goes into the PC's list for a moment
    function New-CheckCertificate([string]$Name, $Maker, [int]$Days = 2) {
        # $Maker: $null for one that vouches for itself, else the certificate that signs it (all with the same key id)
        $key = [Security.Cryptography.RSA]::Create(2048)
        $request = New-Object Security.Cryptography.X509Certificates.CertificateRequest("CN=$Name, O=Microsoft Corporation", $key, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
        $request.CertificateExtensions.Add((New-Object Security.Cryptography.X509Certificates.X509BasicConstraintsExtension([bool](-not $Maker), $false, 0, $true)))
        $from = [DateTimeOffset]::UtcNow.AddDays(-20); $to = [DateTimeOffset]::UtcNow.AddDays($(if ($Maker) { $Days } else { $Days + 1 }))
        if (-not $Maker) {
            $request.CertificateExtensions.Add((New-Object Security.Cryptography.X509Certificates.X509SubjectKeyIdentifierExtension('0102030405060708090A0B0C0D0E0F1011121314', $false)))
            return $request.CreateSelfSigned($from, $to)
        }
        return $request.Create($Maker, $from, $to, [byte[]](1, 2, 3, 4, 5, 6, 7, 8))
    }
    $pcRoot = New-CheckCertificate 'Kafka check root' $null
    $copyOfRoot = New-CheckCertificate 'Kafka check root' $null   # the same name and key id, another key
    $stranger = New-CheckCertificate 'Kafka check stranger' $null
    $roots = New-Object Security.Cryptography.X509Certificates.X509Store('Root', 'LocalMachine')
    $roots.Open('ReadWrite')
    try {
        $roots.Add((New-Object Security.Cryptography.X509Certificates.X509Certificate2(, $pcRoot.RawData)))
        function Get-AuthenticodeSignature { param($LiteralPath) [pscustomobject]@{ Status = 'Valid'; SignerCertificate = $script:signerNow } }
        foreach ($case in @('made by a root of the PC passes', (New-CheckCertificate 'Kafka check' $pcRoot), $true), @('of the same kind that has expired since passes', (New-CheckCertificate 'Kafka check' $pcRoot -2), $true),
                          @("made by a copy of that root's name is refused", (New-CheckCertificate 'Kafka check' $copyOfRoot), $false), @('whose maker is not known here is refused', (New-CheckCertificate 'Kafka check' $stranger), $false),
                          @('that vouches for itself is refused', $stranger, $false)) {
            $script:signerNow = $case[1]
            $why = Get-PublisherProblem $unsigned 'Microsoft Corporation'
            $plain = New-Object Security.Cryptography.X509Certificates.X509Chain
            $plain.ChainPolicy.RevocationMode = 'NoCheck'
            [void]$plain.Build($case[1])
            $ends = @($plain.ChainElements | ForEach-Object { $_.Certificate })[-1].Thumbprint -eq $pcRoot.Thumbprint
            Check "Get-PublisherProblem: a certificate $($case[0])" ($(if ($case[2]) { $why -eq '' } else { $why -like '*not under a certificate this PC trusts*' })) (
                "[$why] ends in the PC's root: $ends; $(@($plain.ChainStatus | ForEach-Object { $_.Status }) -join ', ')")
            if ($case[0] -like '*copy*') { Write-Host "note: Windows lists the PC's root at the end of that chain: $ends ($(@($plain.ChainStatus | ForEach-Object { $_.Status }) -join ', '))" }
        }
    } finally {
        Remove-Item function:Get-AuthenticodeSignature -ErrorAction SilentlyContinue
        foreach ($c in @($roots.Certificates | Where-Object { $_.Thumbprint -eq $pcRoot.Thumbprint })) { $roots.Remove($c) }
        $roots.Close()
    }
    # A kit in a folder that a junction leads to (Users moved to another drive): its setup is copied, then checked
    $moved = Join-Path $base 'moved'
    New-Item -ItemType Junction -Path $moved -Target $base | Out-Null
    try { $code = Invoke-Setup (Join-Path $moved 'signed_setup.exe') 'signed_setup.exe' 'Microsoft Corporation' '/d /c exit 5'; $why = '' } catch { $code = $null; $why = "$_" }
    Check 'Invoke-Setup: a setup in a kit behind a junction runs' ($code -eq 5) "exit $code $why"
    [IO.Directory]::Delete($moved, $false)
    $fileLink = Join-Path $base 'linked_setup.exe'
    & $cmdExe /d /c mklink "$fileLink" "$microsoft" | Out-Null
    try { [void](Invoke-Setup $fileLink 'linked_setup.exe' 'Microsoft Corporation' '/d /c exit 5'); $why = '' } catch { $why = "$_" }
    Check 'Invoke-Setup: one that is itself a link is refused' ((Test-LinkPath $fileLink) -and $why -like '*is a link*') $why
    New-Item -ItemType Directory -Force -Path (Join-Path $base 'vc kit\vcredist') | Out-Null
    Copy-Item -LiteralPath $unsigned -Destination (Join-Path $base 'vc kit\vcredist\vc_redist.x64.exe')
    Install-VCRuntime -Kit (Join-Path $base 'vc kit') 3>$null
    Check 'Install-VCRuntime: an unsigned vc_redist.x64.exe in the kit is never started' (-not (Test-Path -LiteralPath $setupRan))
    function Invoke-WebRequest { param($Uri, $OutFile, [switch]$UseBasicParsing, $TimeoutSec) Copy-Item -LiteralPath $unsigned -Destination $OutFile }
    try { $why = Install-WebView2Runtime } finally { Remove-Item function:Invoke-WebRequest }
    Check 'Install-WebView2Runtime: an unsigned download is never started' ("$why" -match 'not signed by Microsoft' -and -not (Test-Path -LiteralPath $setupRan)) $why

    # The publishers as the real setups name them (a runner without the internet only gets a note)
    foreach ($real in @(@('https://aka.ms/vs/17/release/vc_redist.x64.exe', 'Microsoft Corporation'), @($WebView2Bootstrapper, 'Microsoft Corporation'),
                        @('https://www.python.org/ftp/python/3.12.10/python-3.12.10-amd64.exe', 'Python Software Foundation'))) {
        $file = Join-Path $base 'real_setup.exe'
        $progress = $ProgressPreference; $ProgressPreference = 'SilentlyContinue'
        try {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            Invoke-WebRequest -Uri $real[0] -OutFile $file -UseBasicParsing -TimeoutSec 120
        } catch { Write-Host "note: could not download $($real[0]): $($_.Exception.Message)"; continue } finally { $ProgressPreference = $progress }
        $why = Get-PublisherProblem $file $real[1]
        Check "Get-PublisherProblem: $($real[0]) passes" ($why -eq '') $why
    }
    # One of them whole: copied into a folder of its own, checked, run, and the folder gone again
    $before = @(Get-ChildItem -LiteralPath $env:ProgramData -Filter 'KafkaTTS-*' -Force).Count
    try { $code = Invoke-Setup 'https://aka.ms/vs/17/release/vc_redist.x64.exe' 'vc_redist.x64.exe' 'Microsoft Corporation' '/install /quiet /norestart' } catch { $code = "threw: $_" }
    if ("$code" -like 'threw: *') { Write-Host "note: the Visual C++ runtime's setup was not downloaded: $code" }
    else { Check "Invoke-Setup: Microsoft's setup runs and its folder goes" ($code -in 0, 1638, 1641, 3010 -and @(Get-ChildItem -LiteralPath $env:ProgramData -Filter 'KafkaTTS-*' -Force).Count -eq $before) "exit $code" }

    # ---- The environment an elevated script starts with: a new PowerShell with variables a player's program could set
    $old = New-AdminFolder
    [IO.Directory]::SetLastWriteTimeUtc($old, [DateTime]::UtcNow.AddDays(-3))
    $notOurs = Join-Path $env:ProgramData "KafkaTTS-check-$PID"
    New-Item -ItemType Directory -Force -Path $notOurs | Out-Null
    [IO.Directory]::SetLastWriteTimeUtc($notOurs, [DateTime]::UtcNow.AddDays(-3))
    $fakeTemp = Join-Path $env:ProgramData "KafkaTTS-$([Guid]::NewGuid().ToString('N'))"   # made with ProgramData's permissions
    New-Item -ItemType Directory -Force -Path $fakeTemp | Out-Null
    Check 'Test-AdminFolder: a folder by such a name that users can change is not one' (-not (Test-AdminFolder $fakeTemp) -and (Test-AdminFolder $old))
    $script = Join-Path $base 'environment.ps1'
    Write-Stub $script ((@'
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
. '__COMMON__'
Protect-InstallerEnvironment
$temp = $env:TEMP
$tasks = try { [void]@(Get-ScheduledTask -TaskPath '\Microsoft\Windows\Defrag\' -ErrorAction SilentlyContinue); 'yes' } catch { "$_" }
$child = "$(& "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command '[IO.Path]::GetTempPath()')".Trim().TrimEnd('\')
$compiled = [bool](Get-ReparseTag $env:SystemRoot) -eq $false
$said = [ordered]@{ temp = $temp; tmp = $env:TMP; adminOnly = (Test-AdminOnlyAcl $temp); child = $child; path = $env:PATH; modules = $env:PSModulePath
    root = $env:SystemRoot; comspec = $env:ComSpec; profiler = "$env:COR_PROFILER"; programs = $env:ProgramFiles; tasks = $tasks; compiled = $compiled
    left = "$(@('KAFKA_UI_SHOT', 'KAFKA_TTS_LOG_DIR', '__COMPAT_LAYER', 'DOTNET_STARTUP_HOOKS' | Where-Object { [Environment]::GetEnvironmentVariable($_) }) -join ',')"
    desktop = [Environment]::GetFolderPath('CommonDesktopDirectory'); data = $env:ProgramData; menu = [Environment]::GetFolderPath('CommonPrograms') }
Remove-InstallerTemp
$said.removed = -not (Test-Path -LiteralPath $temp)
$said | ConvertTo-Json -Compress
'@).Replace('__COMMON__', (Join-Path $install 'common.ps1')))
    $set = @{ PATH = "$base;$env:PATH"; PSModulePath = $base; SystemRoot = $env:SystemRoot; ComSpec = "$base\cmd.exe"; ProgramFiles = $base; COR_PROFILER = '{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c30}'; TEMP = $fakeTemp; TMP = $base
        KAFKA_UI_SHOT = "$base\shot.png"; KAFKA_TTS_LOG_DIR = $base; __COMPAT_LAYER = 'RunAsInvoker'; DOTNET_STARTUP_HOOKS = "$base\hook.dll"; PUBLIC = $base; ProgramData = $base }
    $realDesktop = [Environment]::GetFolderPath('CommonDesktopDirectory'); $realMenu = [Environment]::GetFolderPath('CommonPrograms'); $realData = $env:ProgramData
    $had = @{}
    foreach ($k in $set.Keys) { $had[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $set[$k]) }
    try { $out = @(Invoke-Quiet { & $psExe -NoProfile -ExecutionPolicy Bypass -File $script }) } finally { foreach ($k in $had.Keys) { [Environment]::SetEnvironmentVariable($k, "$($had[$k])") } }
    $said = try { "$($out | Select-Object -Last 1)" | ConvertFrom-Json } catch { $null }
    Check 'Protect-InstallerEnvironment: runs in strict mode' ($null -ne $said) ($out -join ' | ')
    Remove-Item -LiteralPath $fakeTemp -Recurse -Force -ErrorAction SilentlyContinue
    if ($said) {
        $system = [Environment]::SystemDirectory
        Check 'Protect-InstallerEnvironment: TEMP is a new folder only administrators can change, for what it starts too' ($said.adminOnly -and $said.temp -like "$env:ProgramData\KafkaTTS-*" -and
            $said.temp -ne $fakeTemp -and $said.tmp -eq $said.temp -and $said.child -ieq $said.temp) "[$($said.temp)] [$($said.child)]"
        Check "Protect-InstallerEnvironment: the kit's switches for screenshots and logs, and .NET's hooks, are gone" ($said.left -eq '') $said.left
        Check "Protect-InstallerEnvironment: the folders for all users are Windows' own, whatever PUBLIC and ProgramData say" ($said.desktop -eq $realDesktop -and $said.menu -eq $realMenu -and
            $said.data -eq $realData) "[$($said.desktop)] [$($said.menu)] [$($said.data)]"
        Check "Protect-InstallerEnvironment: programs and modules come from Windows' folders" ($said.path -like "$system;*" -and $said.path -notlike "*$base*" -and
            $said.modules -eq "$system\WindowsPowerShell\v1.0\Modules" -and $said.comspec -eq "$system\cmd.exe" -and $said.programs -eq [Environment]::GetFolderPath('ProgramFiles') -and -not $said.profiler) (
            "[$($said.path)] [$($said.modules)] [$($said.comspec)] [$($said.programs)] [$($said.profiler)]")
        Check 'Protect-InstallerEnvironment: the task cmdlets and C# still work after it' ($said.tasks -eq 'yes' -and $said.compiled) $said.tasks
        Check 'Remove-InstallerTemp: the folder is gone at the end' $said.removed
    }
    Check "Protect-InstallerEnvironment: an old run's folder goes, another program's stays" (-not (Test-Path -LiteralPath $old) -and (Test-Path -LiteralPath $notOurs))
    Remove-Item -LiteralPath $notOurs -Force -ErrorAction SilentlyContinue

    # ---- A folder's name is never a pattern: [ and ] in one --------------------------------------------------------
    $model = Join-Path $base 'Voices [old]\Qwen--Base'
    foreach ($f in 'speech_tokenizer\config.json', 'model.safetensors') { Write-Stub (Join-Path $model $f) '{}' }
    Write-Stub (Join-Path $model 'config.json') '{"tts_model_type": "base"}'
    Check 'Test-Checkpoint: a voice model in a folder with [ ] in its name is found' (-not (Test-Checkpoint $model 'kafka') -and (Get-CheckpointKind $model) -eq 'base') "$(Test-Checkpoint $model 'kafka')"

    # ---- Files in the player's folders: by a handle to the file itself -------------------------------------------
    $theirs = Join-Path $base 'theirs'
    $far = Join-Path $base 'far'
    Write-Stub (Join-Path $far 'app-quit.flag') 'not to be deleted'
    New-Item -ItemType Junction -Path $theirs -Target $far | Out-Null
    Check 'Remove-UserFile: nothing goes through a junction' (-not (Remove-UserFile (Join-Path $theirs 'app-quit.flag')) -and (Test-Path -LiteralPath (Join-Path $far 'app-quit.flag')))
    Check 'Remove-UserFile: a link itself goes, what it points at stays' ((Remove-UserFile $theirs) -and -not (Test-Path -LiteralPath $theirs) -and (Test-Path -LiteralPath (Join-Path $far 'app-quit.flag')))
    $readOnly = Join-Path $base 'plain\read only.lnk'
    Write-Stub $readOnly 'x'
    [IO.File]::SetAttributes($readOnly, [IO.FileAttributes]::ReadOnly)
    Check 'Remove-UserFile: a read-only file goes' ((Remove-UserFile $readOnly) -and -not (Test-Path -LiteralPath $readOnly))
    Write-Stub (Join-Path $base 'full\inside.txt') 'x'
    Check 'Remove-UserFile: a folder with something in it stays, an empty one goes' (-not (Remove-UserFile (Join-Path $base 'full')) -and
        (Test-Path -LiteralPath (Join-Path $base 'full\inside.txt')) -and (Remove-UserFile (Join-Path $base 'plain')) -and -not (Test-Path -LiteralPath (Join-Path $base 'plain')))
    Check 'Remove-UserFile: nothing there is fine' (Remove-UserFile (Join-Path $base 'no such folder\file.txt'))
    $logFile = Join-Path $base 'logs\app.log'
    Write-Stub $logFile "one`ntwo`nthree`n"
    $at = [long]0
    $first = [Text.Encoding]::UTF8.GetString((Read-UserFile $logFile ([ref]$at)))
    [IO.File]::AppendAllText($logFile, "four`n")
    $second = [Text.Encoding]::UTF8.GetString((Read-UserFile $logFile ([ref]$at)))
    $from = [long]-5
    $tail = [Text.Encoding]::UTF8.GetString((Read-UserFile $logFile ([ref]$from) 100))
    Check 'Read-UserFile: a log as it grows, and its end' ($first -eq "one`ntwo`nthree`n" -and $second -eq "four`n" -and $at -eq 19 -and $tail -eq "four`n") "[$first] [$second] $at [$tail]"
    New-Item -ItemType Junction -Path (Join-Path $base 'logs link') -Target (Split-Path $logFile) | Out-Null
    & $cmdExe /d /c mklink "$(Join-Path $base 'file link.log')" "$logFile" | Out-Null
    & $cmdExe /d /c mklink /H "$(Join-Path $base 'logs\second name.log')" "$(Join-Path $far 'app-quit.flag')" | Out-Null
    foreach ($case in @('one reached through a junction', (Join-Path $base 'logs link\app.log')), @('a link', (Join-Path $base 'file link.log')),
                      @('a second name of another file', (Join-Path $base 'logs\second name.log')), @('none', (Join-Path $base 'logs\none.log'))) {
        $at = [long]0
        $there = Test-Path -LiteralPath $case[1]
        Check "Read-UserFile: $($case[0]) is not read" ($there -eq ($case[0] -ne 'none') -and $null -eq (Read-UserFile $case[1] ([ref]$at))) "there: $there"
    }
    [IO.Directory]::Delete((Join-Path $base 'logs link'), $false)

    # Permissions with an entry that .NET does not list, but Windows counts: everyone may change the folder
    Add-Type -Namespace KafkaCheck -Name Sddl -MemberDefinition @'
[DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool ConvertStringSecurityDescriptorToSecurityDescriptorW(string sddl, uint revision, out IntPtr descriptor, IntPtr size);
[DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
public static extern bool SetFileSecurityW(string path, uint information, IntPtr descriptor);
'@
    $entryDir = Join-Path $env:SystemDrive "\kafka_entry_$PID"
    [void][IO.Directory]::CreateDirectory($entryDir, (New-AdminOnlyAcl))
    $plainFine = (Test-AdminOnlyAcl $entryDir) -and (Test-LockedPath $entryDir)
    $descriptor = [IntPtr]::Zero
    $set = [KafkaCheck.Sddl]::ConvertStringSecurityDescriptorToSecurityDescriptorW('D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)(OA;OICI;FA;;;BU)', 1, [ref]$descriptor, [IntPtr]::Zero) -and
        [KafkaCheck.Sddl]::SetFileSecurityW($entryDir, [uint32]2147483652, $descriptor)   # the list, and that it is not inherited
    $lists = "$(& $icacls $entryDir 2>&1)"
    Check 'Test-AdminOnlyAcl and Test-LockedPath: an object entry for users counts' ($plainFine -and $set -and -not (Test-AdminOnlyAcl $entryDir) -and -not (Test-LockedPath $entryDir)) "set: $set $lists"
    Remove-Item -LiteralPath $entryDir -Recurse -Force -ErrorAction SilentlyContinue

    # A folder in Program Files that was opened to users: the kit's own gets its permissions back, a game's is refused
    $pfKit = Join-Path $env:ProgramFiles "KafkaOpenCheck_$PID"
    $pfGame = Join-Path $env:ProgramFiles "KafkaGameCheck_$PID"
    try {
        Write-Stub (Join-Path $pfKit 'kit-version.txt') 'kit-v0.13.4'
        Write-Stub (Join-Path $pfKit 'venv\pyvenv.cfg') 'home = C:\Python'
        Write-Stub (Join-Path $pfKit 'models\mine\weights.bin') 'x'
        Write-Stub (Join-Path $pfGame 'game.exe') 'x'
        Set-AdminOwner $pfKit
        Set-AdminOwner $pfGame
        $shared = Join-Path $env:SystemDrive "\kafka_shared_$PID"   # a kit before 0.13.0, right in a folder with games in it
        foreach ($f in 'kit-version.txt', 'kafka_sapi.dll', 'server\kafka_server.py', 'Some Game\game.exe') { Write-Stub (Join-Path $shared $f) 'x' }
        $why = Get-InstallFolderProblem $shared
        $threw = ''
        try { [void](Protect-InstallFolder $shared) } catch { $threw = "$_" }
        Check 'Get-InstallFolderProblem: a kit in a folder with other folders in it is refused, and nothing there is locked' ($why -like 'has other folders in it*(Some Game)' -and $threw -and
            -not (Test-LockedPath $shared) -and (Test-Path -LiteralPath (Join-Path $shared 'server\kafka_server.py'))) "[$why] [$threw]"
        [IO.Directory]::Delete((Join-Path $shared 'Some Game'), $true)
        Check 'Get-InstallFolderProblem: without them it is fine' (-not (Get-InstallFolderProblem $shared)) (Get-InstallFolderProblem $shared)
        Remove-Item -LiteralPath $shared -Recurse -Force -ErrorAction SilentlyContinue
        $asWindows = (Test-OnlyAdminsChange $pfKit) -and (Protect-InstallFolder $pfKit) -eq '' -and (Test-Path -LiteralPath (Join-Path $pfKit 'venv'))
        Invoke-Quiet { & $icacls $pfKit /grant '*S-1-5-32-545:(OI)(CI)(IO)M' /Q } | Out-Null
        Check 'Test-OnlyAdminsChange: an entry for the files and folders in it counts too' ($asWindows -and -not (Test-OnlyAdminsChange $pfKit) -and (Test-LockedPath $pfKit))
        Invoke-Quiet { & $icacls $pfKit /remove:g '*S-1-5-32-545' /Q } | Out-Null
        foreach ($d in $pfKit, $pfGame) { Invoke-Quiet { & $icacls $d /grant '*S-1-5-32-545:(OI)(CI)M' /Q } | Out-Null }
        $problem = Get-InstallFolderProblem $pfKit
        $wasOpen = -not (Test-OnlyAdminsChange $pfKit)
        $got = Protect-InstallFolder $pfKit 3>$null
        Check "Protect-InstallFolder: the kit's folder in Program Files is left as it is, and locked when users could change it" ($asWindows -and -not $problem -and $wasOpen -and $got -eq 'changed' -and
            (Test-OnlyAdminsChange $pfKit) -and -not (Test-Path -LiteralPath (Join-Path $pfKit 'venv')) -and (Test-LockedPath (Join-Path $pfKit 'models\mine\weights.bin'))) "[$asWindows] [$problem] [$wasOpen] [$got]"
        $why = Get-InstallFolderProblem $pfGame
        $inside = Join-Path $pfGame $DefaultInstallDirName
        $problem = Get-InstallFolderProblem $inside
        $got = Protect-InstallFolder $inside
        Check "Get-InstallFolderProblem: a game's folder that is open to users is refused, a new one in it is made and locked" ($why -like 'has other things in it*' -and -not $problem -and $got -eq 'made' -and
            (Test-AdminOnlyAcl $inside)) "[$why] [$problem] [$got]"
        # The clean reinstall of a folder that others could change: locked before anything in it is removed by its path
        $openInst = Join-Path $env:SystemDrive "\kafka_open_install_$PID"
        foreach ($f in 'kit-version.txt', 'server\kafka_server.py', 'server\old\code.py', 'install\install.ps1', 'install\common.ps1') { Write-Stub (Join-Path $openInst $f) 'x' }
        $wasOpen = -not (Test-OnlyAdminsChange $openInst)
        $realClean = ${function:Remove-KitCode}
        $script:lockedFirst = $null
        function Remove-KitCode([string]$InstallDir) { $script:lockedFirst = (Test-OnlyAdminsChange $InstallDir) -and (Test-Path -LiteralPath (Join-Path $InstallDir 'install\install.ps1')); & $realClean $InstallDir }
        try { [void](Remove-EarlierKits -InstallDir $openInst -User "$env:USERDOMAIN\$env:USERNAME"); $why = '' } catch { $why = "$_" } finally { Set-Item -Path function:Remove-KitCode -Value $realClean }
        Check 'Remove-EarlierKits: the install folder is locked before anything in it is removed' ($wasOpen -and $script:lockedFirst -and -not $why -and -not (Test-Path -LiteralPath (Join-Path $openInst 'install')) -and
            -not (Test-Path -LiteralPath (Join-Path $openInst 'server\old'))) "was open: $wasOpen, locked first: $script:lockedFirst $why"
        Remove-Item -LiteralPath $openInst -Recurse -Force -ErrorAction SilentlyContinue
    } finally { Remove-Item -LiteralPath $pfKit, $pfGame -Recurse -Force -ErrorAction SilentlyContinue }
    # What moves out of a folder users can change is administrators' afterwards, and so are its permissions
    $openFolder = Join-Path $env:SystemDrive "\kafka_open_$PID"
    $lockedFolder = Join-Path $env:SystemDrive "\kafka_locked_$PID"
    Write-Stub (Join-Path $openFolder 'model\config.json') '{}'
    Invoke-Quiet { & $icacls $openFolder /grant '*S-1-5-32-545:(OI)(CI)F' /T /Q } | Out-Null
    Invoke-Quiet { & $icacls $openFolder /setowner "$env:USERDOMAIN\$env:USERNAME" /T /Q } | Out-Null
    [void][IO.Directory]::CreateDirectory($lockedFolder, (New-AdminOnlyAcl))
    $movedIt = Move-KitItem (Join-Path $openFolder 'model') (Join-Path $lockedFolder 'model') -ResetAcl
    $config = Join-Path $lockedFolder 'model\config.json'
    Check 'Move-KitItem -ResetAcl: what moved belongs to administrators and only they can change it' ($movedIt -and (Get-Owner $config) -eq 'S-1-5-32-544' -and (Test-LockedPath $config) -and
        (Test-LockedPath (Split-Path $config))) "owner $(if (Test-Path -LiteralPath $config) { Get-Owner $config })"
    Remove-Item -LiteralPath $openFolder, $lockedFolder -Recurse -Force -ErrorAction SilentlyContinue

    # ---- As the player: a task of the signed-in user's, run once -----------------------------------------------------
    $signedIn = "$((Get-CimInstance Win32_ComputerSystem).UserName)"
    $uac = Get-RegValue 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' 'EnableLUA'
    # Windows' built-in Administrator (a runner's account, renamed) always has its rights, unless a policy says otherwise
    $builtIn = $signedIn -and "$(Get-UserSid $signedIn)" -match '-500$' -and (Get-RegValue 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' 'FilterAdministratorToken') -ne 1
    Write-Host "note: signed in: [$signedIn], EnableLUA: [$uac] (0: even a program without administrator rights has them), the built-in Administrator: [$builtIn] (has them too)"
    if (-not $signedIn -and $env:CI -eq 'true') { Check 'somebody is signed in, for the checks of what runs as the player' $false }
    if ($signedIn) {
        $codes = @(foreach ($want in 7, 0, 2) { "$(Invoke-AsPlayer $signedIn $cmdExe "/d /c exit $want" $env:SystemRoot -WaitSeconds 60)" })
        Check 'Invoke-AsPlayer: the exit code comes back (7, 0, 2)' (($codes -join ',') -eq '7,0,2') ($codes -join ',')
        $who = Join-Path $base 'whoami.txt'
        $script:asked = 0
        $whoArguments = "/d /c whoami /user /groups /fo csv /nh > `"$who`" & ping -n 4 127.0.0.1 >nul"   # on its own line: inside "$( )" the backticks would go
        $code = "$(Invoke-AsPlayer $signedIn $cmdExe $whoArguments $env:SystemRoot -WaitSeconds 60 -WhileWaiting { $script:asked++ })"
        $whoSaid = "$(Get-Content -LiteralPath $who -Raw -ErrorAction SilentlyContinue)"
        Check 'Invoke-AsPlayer: it runs as the signed-in player, and what to do meanwhile is done' ($whoSaid.Contains("$(Get-UserSid $signedIn)") -and $script:asked -gt 0) "[$code] asked $script:asked times; $whoSaid"
        if ($uac -eq 1 -and -not $builtIn) { Check 'Invoke-AsPlayer: it runs without administrator rights' ($whoSaid -and -not $whoSaid.Contains('S-1-16-12288')) $whoSaid }
        foreach ($cannot in @('a program that is not there', (Join-Path $base 'not-there.exe'), $env:SystemRoot), @('a working folder that is not there', $cmdExe, (Join-Path $base 'no-folder'))) {
            $got = @(Invoke-AsPlayer $signedIn $cannot[1] '/d /c exit 0' $cannot[2] -WaitSeconds 30 3>&1 | Where-Object { $null -ne $_ })
            Check "Invoke-AsPlayer: $($cannot[0]) is no result, and Windows' reason is said" ($got.Count -eq 1 -and $got[0] -is [Management.Automation.WarningRecord] -and
                "$($got[0])" -match '^could not run .+: .{10,}') ($got -join '; ')
        }
        $began = Get-Date
        $code = "$(Invoke-AsPlayer $signedIn (Join-Path $env:SystemRoot 'System32\PING.EXE') '-n 90 127.0.0.1' $env:SystemRoot -WaitSeconds 5)"
        $took = [int]((Get-Date) - $began).TotalSeconds
        Start-Sleep -Seconds 1
        $left = @(Get-CimInstance Win32_Process -Filter "Name = 'PING.EXE'" | Where-Object { "$($_.CommandLine)" -like '*-n 90 127.0.0.1*' })
        Check 'Invoke-AsPlayer: one that takes too long is ended, and is no result' ($code -eq '' -and $took -lt 40 -and $left.Count -eq 0) "[$code] after $took s, $($left.Count) left"
        # The real voice test, for a voice that is not there: it says so at once, without a server or speakers
        $lastTest = Join-Path $env:LOCALAPPDATA 'KafkaTTS\last-test.json'
        $hadTest = Test-Path -LiteralPath $lastTest
        $began = (Get-Date).AddSeconds(-1)
        $oddName = 'Kafka "Not" Installed\'
        $code = "$(Invoke-VoiceTest $install $oddName $signedIn 41739)"
        $result = try { Get-Content -LiteralPath $lastTest -Raw -ErrorAction Stop | ConvertFrom-Json } catch { $null }
        Check "Invoke-VoiceTest: test-voice.ps1 runs as the player, with the voice's name whole" ($code -eq '1' -and $result -and (Get-Item -LiteralPath $lastTest).LastWriteTime -ge $began -and
            "$($result.headline)" -like "*'Kafka Not Installed'*") "exit [$code] $($result.headline)"
        Check 'Start-KitWindow: one of its windows opens' (Start-KitWindow $signedIn $install 'test-voice.ps1' 'Kafka Not Installed')
        Check 'Start-KitWindow: one that cannot open is said' (-not (Start-KitWindow $signedIn (Join-Path $base 'no-folder') 'test-voice.ps1' 'x' 3>$null))
        if (-not $hadTest) { Remove-Item -LiteralPath $lastTest -Force -ErrorAction SilentlyContinue }
        $left = @(Get-ScheduledTask -TaskName "$VoiceTestTaskName*" -ErrorAction SilentlyContinue)
        Check 'Invoke-AsPlayer: its task is gone afterwards' ($left.Count -eq 0)
    }

    # ---- Kafka Doctor: the server whichever supervisor runs it, and a request over the pipe ---------------------------
    $standIn = Join-Path $base "app\$AppExeName"
    New-Item -ItemType Directory -Force -Path (Split-Path $standIn) | Out-Null
    Add-Type -OutputType ConsoleApplication -OutputAssembly $standIn -TypeDefinition 'public static class KafkaAppStandIn { public static void Main() { System.Threading.Thread.Sleep(120000); } }'
    $server = Start-Program $standIn '--server --port 41729' '' -Hidden; $started += $server
    $app = Start-Program $standIn '--minimized' '' -Hidden; $started += $app
    Start-Sleep -Seconds 1
    $servers = @(Get-KafkaServerProcesses | ForEach-Object { $_.ProcessId })
    $apps = @(Get-VoiceStudioProcesses | ForEach-Object { $_.ProcessId })
    Check "the app's exe with --server is the server, not the open app" ($servers -contains $server.Id -and $servers -notcontains $app.Id -and
        $apps -contains $app.Id -and $apps -notcontains $server.Id) "servers $($servers -join ','), apps $($apps -join ','), started $($server.Id) and $($app.Id)"
    Stop-KafkaServer
    Check 'Stop-KafkaServer ends it and leaves the app' ($server.WaitForExit(5000) -and -not $app.HasExited)

    $pipeName = "KafkaTTS-$([Security.Principal.WindowsIdentity]::GetCurrent().User.Value)"
    $answers = [ordered]@{ "HTTP/1.1 200 OK`r`nContent-Length: 2`r`n`r`n{}" = ''; "HTTP/1.1 403 Forbidden`r`n`r`n{}" = 'its pipe answered *403*' }
    foreach ($answer in $answers.Keys) {
        $serve = [PowerShell]::Create().AddScript({
            param($Name, $Reply)
            $pipe = New-Object IO.Pipes.NamedPipeServerStream($Name, [IO.Pipes.PipeDirection]::InOut, 1, [IO.Pipes.PipeTransmissionMode]::Byte, [IO.Pipes.PipeOptions]::Asynchronous)
            try {
                $pipe.WaitForConnection()
                $buffer = New-Object byte[] 1024
                $n = $pipe.Read($buffer, 0, 1024)
                $out = [Text.Encoding]::ASCII.GetBytes($Reply)
                $pipe.Write($out, 0, $out.Length)
                $pipe.WaitForPipeDrain()
                [Text.Encoding]::ASCII.GetString($buffer, 0, $n)
            } finally { $pipe.Dispose() }
        }).AddArgument($pipeName).AddArgument($answer)
        $running = $serve.BeginInvoke()
        Start-Sleep -Milliseconds 500
        $why = Send-ServerPost 41739 '/wake'   # nothing listens on that port
        $asked = if ($running.AsyncWaitHandle.WaitOne(5000)) { "$($serve.EndInvoke($running))" } else { $serve.Stop(); 'no request' }
        $serve.Dispose()
        Check "Send-ServerPost: over the pipe when the port refuses ($(($answer -split "`r`n")[0]))" ($why -like $answers[$answer] -and $asked -like 'POST /wake HTTP/1.1*{}') "[$why] [$asked]"
    }
    $why = Send-ServerPost 41739 '/wake'
    Check 'Send-ServerPost: no server at all is said' ([bool]$why) $why
} finally {
    Set-StrictMode -Off
    foreach ($p in $started) { try { if (-not $p.HasExited) { $p.Kill() } } catch { } }
    Start-Sleep -Milliseconds 500
    Remove-Item -LiteralPath $base -Recurse -Force -ErrorAction SilentlyContinue
    if (-not $hadSettings) { Remove-Item -LiteralPath $SettingsKey -Recurse -Force -ErrorAction SilentlyContinue }
}
if ($failed) { Write-Host "$failed elevated check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all elevated checks passed'
exit 0
