<#
  B6.4. Run from the same checkout after the same SAPI line on each clean offline install.
  & .\install\tests\native_measures.ps1 -Install $install
  Without -Install use the machine's registration. Leave the server quiet for ten seconds.
  Only reads the kit, local health and process counters. Write-Host keeps the report
  out of Test-Installed's return value. No logs, chat, machine name or paths.
#>
param([string]$Install)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-StrictMode -Version 2

# Check each component before looking inside it. Never recurse with Get-ChildItem
# or let an installed manifest choose which files we inspect.
function Get-PlainItem([string]$Path) {
    $at = [IO.Path]::GetPathRoot($Path)
    if ($at -notmatch '^(?:[a-z]:\\|/)$' -or [IO.DriveInfo]::new($at).DriveType -ne 'Fixed') { throw 'Not local' }
    foreach ($part in $Path.Substring($at.Length) -split '[/\\]') {
        if (-not $part -or $part -match '[:/\\]|[. ]$') { throw 'Invalid component' }
        $at = [IO.Path]::Combine($at, $part)
        $attributes = [IO.File]::GetAttributes($at)
        if ($attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked item' }
    }
    if ($attributes -band [IO.FileAttributes]::Directory) { return [IO.DirectoryInfo]::new($at) }
    return [IO.FileInfo]::new($at)
}

function Get-PinnedNames([string]$List) {
    $source = Get-PlainItem ([IO.Path]::Combine($repo, $List))
    foreach ($line in [IO.File]::ReadLines($source.FullName)) {
        if ($line -cnotmatch '^[a-fA-F0-9]{64}\s+(?:[0-9]+\s+)?([a-zA-Z0-9_+.-][a-zA-Z0-9_+./ -]*)$') {
            throw 'Invalid file list'
        }
        $Matches[1]
    }
}

# Use installed lengths, including local signatures. Count files by name.
# Leave out the editable lexicon, added engines, extra models and personal voices.
function Get-KitNames {
    'kit-version.txt', 'Koaxia TTS.exe', 'kafka_sapi.dll', 'start-server.cmd', 'Uninstall.cmd', 'tutorial.html'
    'server/lexicon.default.txt'
    Get-PinnedNames 'tools/kit-inputs/native-backup.sha256'
    foreach ($name in (Get-PinnedNames 'tools/kit-inputs/kit-files.sha256')) {
        # Alpha first shipped the ONNX runtime beside the app in 0.13.8.
        if ($name -clike 'app/*' -and ($minor -gt 13 -or ($minor -eq 13 -and $patch -ge 8))) { $name.Substring(4) }
        if (-not $beta -and $name -clike 'models/Qwen--Qwen3-TTS-12Hz-1.7B-Base/*') { $name }
    }
    if ($beta) {
        'native-files.sha256', 'piper/README.md', 'phonemes/COPYING', 'phonemes/koaxia-phonemes.exe'
        'notices/Rust-library.html', 'notices/Source.sha256'
        foreach ($name in (Get-PinnedNames 'tools/kit-inputs/native-assets.sha256')) { "assets/$name" }
        foreach ($name in (Get-PinnedNames 'tools/kit-inputs/native-terms.sha256')) { "notices/$name" }
        foreach ($name in (Get-PinnedNames 'tools/kit-inputs/sovits-v2pro.sha256')) { "voices/sovits-v2pro/$name" }
        foreach ($name in (Get-PinnedNames 'phonemes/native/data.sha256')) { "phonemes/espeak-ng-data/$name" }
    } else {
        'refs/kafka_ref_clean.txt', 'refs/kafka_ref_clean.wav', 'refs/kafka_ref_short.txt', 'refs/kafka_ref_short.wav'
        Get-PinnedNames 'tools/kit-inputs/alpha-scripts.sha256' | Sort-Object -Unique
    }
}

function Get-KitBytes {
    [long]$bytes = 0
    foreach ($name in (Get-KitNames)) {
        $item = Get-PlainItem ([IO.Path]::Combine($Install, $name))
        $bytes += $item.Length
    }
    if (-not $beta) {
        # Alpha's offline setup unpacks the interpreter and builds its own environment.
        # Only these three kit trees have no installed file list. Include generated files.
        $todo = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
        foreach ($dir in 'assets', 'python', 'venv') {
            $todo.Push((Get-PlainItem ([IO.Path]::Combine($Install, $dir))))
        }
        while ($todo.Count) {
            foreach ($entry in $todo.Pop().EnumerateFileSystemInfos()) {
                if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked entry' }
                if ($entry -is [IO.DirectoryInfo]) { $todo.Push($entry) } else { $bytes += $entry.Length }
            }
        }
    }
    return $bytes
}

# Borrow the tree walk from tools/app_window_check.ps1. Never attribute an old
# child to a reused parent ID. Include the worker and any helper below the server.
function Get-TreeSample([int]$Root, [int]$Worker) {
    $rows = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, CreationDate -OperationTimeoutSec 5)
    $ids = [Collections.Generic.List[int]]::new()
    $ids.Add($Root)
    $members = @()
    $ticks = $privateBytes = $resident = 0L
    for ($i = 0; $i -lt $ids.Count; $i++) {
        $id = $ids[$i]
        $p = Get-Process -Id $id
        try {
            if ($id -eq $Root -and $p.Path -notin $servers) { throw 'Different installation' }
            $start = $p.StartTime.ToUniversalTime()
            $members += "$id/$($start.Ticks)"
            $ticks += $p.TotalProcessorTime.Ticks
            $privateBytes += $p.PrivateMemorySize64
            $resident += $p.WorkingSet64
        } finally { $p.Dispose() }
        foreach ($row in $rows) {
            if ($row.ParentProcessId -eq $id -and $row.CreationDate.ToUniversalTime() -ge $start -and -not $ids.Contains($row.ProcessId)) {
                $ids.Add($row.ProcessId)
            }
        }
    }
    if (-not $ids.Contains($Worker)) { throw 'Missing worker' }
    return [pscustomobject]@{
        At = $timer.Elapsed.TotalSeconds; Members = ($members | Sort-Object) -join ','; Processes = $ids.Count
        Cpu = $ticks / [TimeSpan]::TicksPerSecond; Private = $privateBytes; Resident = $resident
    }
}

# Never print untrusted health strings, including errors or a custom backend name.
function Get-Reading($Record, [string]$Key, [string]$Unit) {
    if ($null -ne $Record) {
        $field = $Record.PSObject.Properties[$Key]
        if ($field -and $field.Value -is [ValueType] -and [string]$field.Value -cmatch '\A[0-9]+(?:\.[0-9]+)?\z') {
            return "$($field.Value)$Unit"
        }
    }
    return 'unavailable'
}

function Get-KitHealth {
    $h = Invoke-RestMethod -Uri 'http://127.0.0.1:41729/health' -UseBasicParsing -MaximumRedirection 0 -TimeoutSec 3
    if ($h.state -ne 'ready' -or $h.voice -ne 'qwen' -or $h.lines_by_voice.qwen -lt 1 -or
        $h.supervisor.pid -le 0 -or $h.worker.pid -le 0 -or $h.worker.pid -eq $h.supervisor.pid) { throw 'Not ready' }
    $backend = 'unavailable'
    $known = '\A(sovits-v2pro \((CPU|DirectML|CUDA)\)|LuxTTS Turbo \((CPU|GPU)\)|' +
        'qwen3-tts( \(fast, CUDA graphs\))?(, cloning a reference clip)?)\z'
    $field = $h.PSObject.Properties['backend']
    if ($field -and $field.Value -is [string] -and $field.Value -cmatch $known) {
        $backend = $Matches[0]
    }
    # Pipe mode hides last_line on TCP. Both supervisors record a wall-clock
    # time when counting a completed line. Neither publishes latency here.
    $line = $h.PSObject.Properties['last_line']
    $at = if ($line) { Get-Reading $line.Value 'at' ' s since the Unix epoch' } else { 'unavailable' }
    return [pscustomobject]@{
        Supervisor = [int]$h.supervisor.pid; Worker = [int]$h.worker.pid; Backend = $backend
        Main = [long]$h.lines_by_voice.qwen; Backup = [long]$h.lines_by_voice.piper; At = $at
        Load = Get-Reading $h 'last_load_s' ' s'
        Speed = Get-Reading $h 'speed' 'x'
        Hits = Get-Reading $h 'cache_hits' ''
    }
}

try {
    if (-not $Install) { $Install = (Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\KafkaTTS' -Name InstallDir).InstallDir }
    $repo = Split-Path (Split-Path $PSScriptRoot)
    $stamp = Get-PlainItem ([IO.Path]::Combine($Install, 'kit-version.txt'))
    $versionLine = '\A(?:kit-)?v0\.([1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})(?: \([a-fA-F0-9]{7,40}\))?\z'
    if ($stamp.Length -gt 128 -or [IO.File]::ReadAllText($stamp.FullName).Trim() -cnotmatch $versionLine) {
        throw 'Invalid stamp'
    }
    $Install = $stamp.DirectoryName
    $minor, $patch = [int]$Matches[1], [int]$Matches[2]
    $beta = $minor % 100 -eq 0
    $label = if ($beta) { "Beta 0.$($minor / 100).$patch" } else { "Alpha 0.$minor.$patch" }
    Write-Host "[measured] $label (kit-v0.$minor.$patch)."
} catch {
    Write-Host 'Kit unavailable. Check the local installation, version stamp and folder links.'
    return
}

try {
    $os = Get-CimInstance Win32_OperatingSystem -Property Version, TotalVisibleMemorySize -OperationTimeoutSec 5
    $ram = [Math]::Round($os.TotalVisibleMemorySize / 1024)
    $bits = if ([Environment]::Is64BitOperatingSystem) { 64 } else { 32 }
    Write-Host "[measured] Windows $([version]$os.Version) $bits-bit, logical CPUs $([Environment]::ProcessorCount), $ram MiB visible RAM."
} catch { Write-Host 'Machine details unavailable. Check Windows management access.' }

# Report hardware family and model only. Avoid serial numbers and free-form names.
try {
    $chips = @(Get-CimInstance Win32_Processor -Property Caption -OperationTimeoutSec 5)
    $models = foreach ($chip in $chips) {
        if ($chip.Caption -cnotmatch '\A(?:Intel64|AMD64|ARM64|x86) Family [0-9]+ Model [0-9]+ Stepping [0-9]+\z') {
            throw 'Unknown processor family'
        }
        $Matches[0]
    }
    if (-not $models) { throw 'No CPU details' }
    Write-Host "[measured] CPU $(($models | Sort-Object -Unique) -join ', ')."
} catch { Write-Host 'CPU family and model unavailable.' }

try {
    $bytes = Get-KitBytes
    Write-Host ("[measured] $bytes logical bytes ({0:F1} MiB) at kit paths, excluding player folders and the editable lexicon." -f ($bytes / 1MB))
    if (-not $beta) { Write-Host 'Alpha includes all files in the bundled runtime, environment and assets.' }
} catch { Write-Host 'Kit size unavailable. Use a complete, unlinked offline install with its matching checkout.' }

try {
    $servers = @([IO.Path]::Combine($Install, 'Koaxia TTS.exe'))
    if (-not $beta) {
        foreach ($folder in 'python', 'venv\Scripts') {
            foreach ($exe in 'python.exe', 'pythonw.exe') { $servers += [IO.Path]::Combine($Install, $folder, $exe) }
        }
    }
    $before = Get-KitHealth
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $first = Get-TreeSample $before.Supervisor $before.Worker
    Start-Sleep -Seconds 10
    $last = Get-TreeSample $before.Supervisor $before.Worker
    $after = Get-KitHealth
    if ($before.Supervisor -ne $after.Supervisor -or $before.Worker -ne $after.Worker -or
        $first.Members -ne $last.Members -or $before.Backend -ne $after.Backend -or
        $before.Main -ne $after.Main -or $before.Backup -ne $after.Backup -or
        $last.Cpu -lt $first.Cpu) { throw 'Sample changed' }
    $seconds = $last.At - $first.At
    $cpu = 100 * ($last.Cpu - $first.Cpu) / $seconds
    Write-Host ("[as reported] Backend $($after.Backend). Last model load $($after.Load) (rounded), " +
        "smoothed synthesis speed $($after.Speed), cumulative cache hits $($after.Hits).")
    Write-Host "[as reported] Supervisor completion timestamp $($after.At). First audio and line duration are unavailable from /health."
    Write-Host ('[measured] Supervisor tree ({0} processes), {1:F2} s without a completed line, {2:F2}% of one logical CPU.' -f
        $last.Processes, $seconds, $cpu)
    Write-Host ('[measured] At sample end, {0:F1} MiB private and {1:F1} MiB summed working sets. Shared pages can count twice.' -f
        ($last.Private / 1MB), ($last.Resident / 1MB))
} catch {
    Write-Host 'Idle sample unavailable. Check the installed server and worker, then retry after a successful main voice line with no other speech.'
}
