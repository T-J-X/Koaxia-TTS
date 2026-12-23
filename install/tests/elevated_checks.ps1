<#
.SYNOPSIS
  What the installer runs as administrator, and what it leaves to the player's account, on Windows PowerShell 5.1:
  only a Python that administrators alone can change, only setups their publisher signed, TEMP and the search paths that
  no other program can change, files in the player's folders handled without following a link, and the voice test as the
  player. Also what Kafka Doctor needs: the server's processes whichever supervisor runs, and a request over its pipe.
  Run by installer_checks.ps1. Needs administrator rights and makes its own folders, tasks and processes, which it
  removes. A CI runner or a test PC only. Exits 1 on any failure.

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

$icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
$cmdExe = Join-Path $env:SystemRoot 'System32\cmd.exe'
$psExe = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$base = Join-Path ([IO.Path]::GetTempPath()) "kafka_elevated_$PID"
$pyLocked = Join-Path $env:ProgramFiles "KafkaPythonCheck_$PID"
$pyOpen = Join-Path $env:SystemDrive "\kafka_python_open_$PID"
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
    Check "Invoke-InstallerPython: puts this process's variables back" ($env:KAFKA_CHECK_SECRET -eq 'kept out' -and $env:PYTHONPATH -and -not $env:PIP_CONFIG_FILE)
} finally {
    Set-Item -Path function:Get-RegValue -Value $realRegValue
    foreach ($k in 'PATH', 'ProgramFiles') { Set-Item -Path "env:$k" -Value $savedEnv[$k] }
    if ($savedEnv.PYTHONPATH) { $env:PYTHONPATH = $savedEnv.PYTHONPATH } else { Remove-Item Env:PYTHONPATH -ErrorAction SilentlyContinue }
    Remove-Item Env:KAFKA_CHECK_SECRET -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $pyLocked, $pyOpen -Recurse -Force -ErrorAction SilentlyContinue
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
    root = $env:SystemRoot; comspec = $env:ComSpec; profiler = "$env:COR_PROFILER"; programs = $env:ProgramFiles; tasks = $tasks; compiled = $compiled }
Remove-InstallerTemp
$said.removed = -not (Test-Path -LiteralPath $temp)
$said | ConvertTo-Json -Compress
'@).Replace('__COMMON__', (Join-Path $install 'common.ps1')))
    $set = @{ PATH = "$base;$env:PATH"; PSModulePath = $base; SystemRoot = $env:SystemRoot; ComSpec = "$base\cmd.exe"; ProgramFiles = $base; COR_PROFILER = '{0c4a3a5e-52a1-4b1e-9d1c-6f7a5e1b2c30}'; TEMP = $base; TMP = $base }
    $had = @{}
    foreach ($k in $set.Keys) { $had[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $set[$k]) }
    try { $out = @(Invoke-Quiet { & $psExe -NoProfile -ExecutionPolicy Bypass -File $script }) } finally { foreach ($k in $had.Keys) { [Environment]::SetEnvironmentVariable($k, "$($had[$k])") } }
    $said = try { "$($out | Select-Object -Last 1)" | ConvertFrom-Json } catch { $null }
    Check 'Protect-InstallerEnvironment: runs in strict mode' ($null -ne $said) ($out -join ' | ')
    if ($said) {
        $system = [Environment]::SystemDirectory
        Check 'Protect-InstallerEnvironment: TEMP is a new folder only administrators can change, for what it starts too' ($said.adminOnly -and $said.temp -like "$env:ProgramData\KafkaTTS-*" -and
            $said.tmp -eq $said.temp -and $said.child -ieq $said.temp) "[$($said.temp)] [$($said.child)]"
        Check "Protect-InstallerEnvironment: programs and modules come from Windows' folders" ($said.path -like "$system;*" -and $said.path -notlike "*$base*" -and
            $said.modules -eq "$system\WindowsPowerShell\v1.0\Modules" -and $said.comspec -eq "$system\cmd.exe" -and $said.programs -eq [Environment]::GetFolderPath('ProgramFiles') -and -not $said.profiler) (
            "[$($said.path)] [$($said.modules)] [$($said.comspec)] [$($said.programs)] [$($said.profiler)]")
        Check 'Protect-InstallerEnvironment: the task cmdlets and C# still work after it' ($said.tasks -eq 'yes' -and $said.compiled) $said.tasks
        Check 'Remove-InstallerTemp: the folder is gone at the end' $said.removed
    }
    Check "Protect-InstallerEnvironment: an old run's folder goes, another program's stays" (-not (Test-Path -LiteralPath $old) -and (Test-Path -LiteralPath $notOurs))
    Remove-Item -LiteralPath $notOurs -Force -ErrorAction SilentlyContinue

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
    Write-Host "note: signed in: [$signedIn], EnableLUA: [$uac] (0: even a program without administrator rights has them)"
    if ($signedIn) {
        $codes = @(foreach ($want in 7, 0, 2) { "$(Invoke-AsPlayer $signedIn $cmdExe "/d /c exit $want" $env:SystemRoot -WaitSeconds 60)" })
        Check 'Invoke-AsPlayer: the exit code comes back (7, 0, 2)' (($codes -join ',') -eq '7,0,2') ($codes -join ',')
        $who = Join-Path $base 'whoami.txt'
        $script:asked = 0
        $whoArguments = "/d /c whoami /user /groups /fo csv /nh > `"$who`" & ping -n 4 127.0.0.1 >nul"   # on its own line: inside "$( )" the backticks would go
        $code = "$(Invoke-AsPlayer $signedIn $cmdExe $whoArguments $env:SystemRoot -WaitSeconds 60 -WhileWaiting { $script:asked++ })"
        $whoSaid = "$(Get-Content -LiteralPath $who -Raw -ErrorAction SilentlyContinue)"
        Check 'Invoke-AsPlayer: it runs as the signed-in player, and what to do meanwhile is done' ($whoSaid.Contains("$(Get-UserSid $signedIn)") -and $script:asked -gt 0) "[$code] asked $script:asked times; $whoSaid"
        if ($uac -eq 1) { Check 'Invoke-AsPlayer: it runs without administrator rights' ($whoSaid -and -not $whoSaid.Contains('S-1-16-12288')) $whoSaid }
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
}
if ($failed) { Write-Host "$failed elevated check(s) failed" -ForegroundColor Red; exit 1 }
Write-Host 'all elevated checks passed'
exit 0
