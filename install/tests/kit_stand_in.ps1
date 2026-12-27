<#
.SYNOPSIS
  Shared by update_checks.ps1 and switches_checks.ps1: small stand-ins for the kit and its releases, as tools/kit.py and
  kit.yml make the real ones, and the helpers both use. Dot-source it, after install\common.ps1, with these set:
  $repo, $install, $root (a folder of the run's own), $releases, $requests, $StepExe (the kit's "Koaxia TTS.exe" here: the
  test build), $BridgeDll, $Python, $exeName, $pins (the kit's packages), $model (the voice model's folder), $log (the
  installer's).

.DESCRIPTION
  A stand-in kit has a real kit's folders with small things in them: the runner's Python, wheels of a few bytes under the
  names and versions the kit pins, pip's own wheel ($root\pip), and a server that only answers /health. With -RealServer
  the server is the repository's own code, with its model replaced by the stub (a test tone): no graphics card needed.
  With $Runtime set (a folder tools/kit.py runtime filled) it has the real ONNX Runtime and DirectML beside the app too.
#>
# ---- Helpers --------------------------------------------------------------------------------------------------------
function Invoke-Native([scriptblock]$Command) {
    $saved = $ErrorActionPreference; $ErrorActionPreference = 'Continue'
    try { return @(& $Command 2>&1 | ForEach-Object { "$_" }) } finally { $ErrorActionPreference = $saved }
}
function Write-Stub([string]$Path, [string]$Text) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
}
function Write-Random([string]$Path, [int]$Seed, [int]$Bytes = 65536) {
    $b = New-Object byte[] $Bytes
    (New-Object Random $Seed).NextBytes($b)
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [IO.File]::WriteAllBytes($Path, $b)
}
function Wait-Until([scriptblock]$Condition, [int]$Seconds) {
    $until = (Get-Date).AddSeconds($Seconds)
    while (-not (& $Condition) -and (Get-Date) -lt $until) { Start-Sleep -Milliseconds 500 }
    return [bool](& $Condition)
}
function Get-Exe([string]$Mode) {
    @(Get-CimInstance Win32_Process -ErrorAction SilentlyContinue | Where-Object { ($AppImageNames -contains "$($_.Name)") -and "$($_.CommandLine)" -match $Mode })
}
function Remove-Folder([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        & cmd.exe /d /c "rmdir /s /q `"$Path`"" 2>&1 | Out-Null
        if (Test-Path -LiteralPath $Path) {   # a folder this test locked
            & (Join-Path $env:SystemRoot 'System32\icacls.exe') $Path /reset /T /C /L /Q 2>&1 | Out-Null
            & cmd.exe /d /c "rmdir /s /q `"$Path`"" 2>&1 | Out-Null
        }
    }
}
# Runs an exe and waits for it: its exit code and output
function Invoke-Exe([string]$Exe, [string[]]$Arguments, [int]$Seconds = 900) {
    $out = Join-Path $root 'out.txt'; $err = Join-Path $root 'err.txt'
    $quoted = $Arguments | ForEach-Object { if ($_ -match '\s') { "`"$_`"" } else { $_ } }
    $p = Start-Process -FilePath $Exe -ArgumentList $quoted -PassThru -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle
    if (-not $p.WaitForExit($Seconds * 1000)) { Stop-Process -Id $p.Id -Force; Write-Host "  $($Arguments[0]) did not end within $Seconds s" }
    $text = @(Get-Content -LiteralPath $out, $err -ErrorAction SilentlyContinue) -join "`n"
    return @{ Code = $p.ExitCode; Said = ($text -replace "$([char]27)\[[0-9;]*m", '') }
}
function Show-Log([string]$Path = $log) {
    Write-Host "  ---- $Path ----"
    Get-Content -LiteralPath $Path -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "  | $_" }
}
function Get-Log { return (@(Get-Content -LiteralPath $log -ErrorAction SilentlyContinue) -join "`n") }
function Get-Installed([string]$Dir, [string]$Package) {
    return @(Get-ChildItem -LiteralPath (Join-Path $Dir 'venv\Lib\site-packages') -Directory -Filter "$($Package -replace '-', '_')-*.dist-info" -ErrorAction SilentlyContinue | ForEach-Object { ($_.Name -replace '\.dist-info$', '') -replace '^[^-]+-', '' }) -join ','
}
function Get-Requests { return @(Get-Content -LiteralPath $requests -ErrorAction SilentlyContinue) }
function Reset-Requests { Set-Content -LiteralPath $requests -Value $null }
function Set-Faults([string]$Json = '{}') { [IO.File]::WriteAllText((Join-Path $releases 'faults.json'), $Json) }

# ---- The stand-in kits ----------------------------------------------------------------------------------------------
# A wheel of a few bytes: <name>-<version>-py3-none-any.whl with one module that says its version
function New-Wheel([string]$Folder, [string]$Name, [string]$Version, [string]$Module, [string]$Code) {
    & $Python (Join-Path $root 'wheel.py') $Folder $Name $Version $Module $Code
    if ($LASTEXITCODE -ne 0) { throw "no wheel for $Name" }
}
$wheelMaker = @'
import base64, hashlib, sys, zipfile
from pathlib import Path
folder, name, version, module, code = sys.argv[1:]
dist = name.replace("-", "_")
files = {f"{module}.py": code.replace("\\n", "\n"),
         f"{dist}-{version}.dist-info/METADATA": f"Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n",
         f"{dist}-{version}.dist-info/WHEEL": "Wheel-Version: 1.0\nGenerator: test\nRoot-Is-Purelib: true\nTag: py3-none-any\n"}
record = "".join(f"{p},sha256={base64.urlsafe_b64encode(hashlib.sha256(t.encode()).digest()).rstrip(b'=').decode()},{len(t.encode())}\n" for p, t in files.items())
files[f"{dist}-{version}.dist-info/RECORD"] = record + f"{dist}-{version}.dist-info/RECORD,,\n"
Path(folder).mkdir(parents=True, exist_ok=True)
with zipfile.ZipFile(Path(folder) / f"{dist}-{version}-py3-none-any.whl", "w") as z:
    for p, t in files.items():
        z.writestr(p, t)
'@
# The PyTorch the probe asks: one card that can count
$torch = 'class T:\n    def __mul__(self, n): return self\n    def sum(self): return 16.0\nclass cuda:\n    is_available = staticmethod(lambda: True)\n    get_device_name = staticmethod(lambda i: \"Stand-in RTX\")\ndef ones(n, device=None): return T()\n__version__ = \"2.10.0+cu128\"'
# A server that only says it is ready
$server = @'
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
port = int(sys.argv[sys.argv.index("--port") + 1]) if "--port" in sys.argv else 41729
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        body = json.dumps({"state": "ready", "speed": 2.5, "backend": "stand-in", "python": sys.version}).encode()
        self.send_response(200); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
HTTPServer(("127.0.0.1", port), H).serve_forever()
'@
# The server's own code with the stub (a test tone) in the Python model's place, whichever supervisor starts it: the worker
# process is told so, after its own options, leaving the supervisor free to start a ported voice (like GPT-SoVITS) instead
function Set-StubModel([string]$Script) {
    $code = [IO.File]::ReadAllText($Script)
    $at = $code.IndexOf('from __future__ import annotations')
    if ($at -lt 0) { throw "$Script is not the server as this test knows it" }
    $line = $code.IndexOf("`n", $at) + 1
    [IO.File]::WriteAllText($Script, $code.Insert($line, "import sys as _sys`nif '--worker' in _sys.argv or not any(a == '--piper' or a.startswith('--piper=') for a in _sys.argv):`n    _sys.argv += ['--stub', '--stub-speed', '10']  # the test's model`n"))
}
# The wheel maker, the runner's Python (what a kit's python\ is copied from) and pip's own wheel, at the kit's version: it is
# what runs everything after it. Returns that version.
function Initialize-StandIn {
    [IO.File]::WriteAllText((Join-Path $root 'wheel.py'), $wheelMaker)
    $script:pyBase = ([string](Invoke-Native { & $Python -c 'import sys; print(sys.base_prefix)' } | Select-Object -Last 1)).Trim()
    $pin = @(Select-String -Path (Join-Path $repo 'tools\kit-inputs\kit-files.sha256') -Pattern 'wheels/pip-([0-9.]+)-' | ForEach-Object { $_.Matches[0].Groups[1].Value })[0]
    [void](Invoke-Native { & $Python -m pip download "pip==$pin" --no-deps -d (Join-Path $root 'pip') })
    return $pin
}
function Copy-Python([string]$To) {
    [void](Invoke-Native { & (Join-Path $env:SystemRoot 'System32\robocopy.exe') $script:pyBase $To /E /XD site-packages test tests __pycache__ Doc tcl /NFL /NDL /NJH /NJS /NP })
}
# The voice model's folder, as far as an installer looks into it
function New-Model([string]$Dir) {
    Write-Stub (Join-Path $Dir "$model\config.json") '{"tts_model_type": "base"}'
    Write-Stub (Join-Path $Dir "$model\speech_tokenizer\config.json") '{}'
    Write-Random (Join-Path $Dir "$model\model.safetensors") 9 1000000
}
# For the exe's test build: the clips, the Piper voice and the voice model in $Folder are a kit's, by their own size and SHA-256
# (as $KitContent has the real ones, which count too)
function Get-KitContent([string]$Folder) {
    return (@(foreach ($rel in @($KitContent.Keys)) {
        $large = $rel -like 'models\*'
        $file = Get-Item -LiteralPath (Join-Path $Folder "$rel$(if ($large) { '\model.safetensors' })") -ErrorAction SilentlyContinue
        if ($file) { "$rel=$($file.Length)$(if (-not $large) { " $((Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash)" })" }
    }) -join ';')
}
# What every kit has, full or fast: the program without the big things
function New-Code([string]$Kit, [string]$Version, [switch]$RealServer) {
    New-Item -ItemType Directory -Force -Path (Join-Path $Kit 'app'), (Join-Path $Kit 'install'), (Join-Path $Kit 'bridge\dist'), (Join-Path $Kit 'server\kafkatts'), (Join-Path $Kit 'refs') | Out-Null
    Write-Stub (Join-Path $Kit 'kit-version.txt') "kit-$Version (update test)`n"
    Copy-Item -LiteralPath $StepExe (Join-Path $Kit "app\$exeName")
    if ($Runtime) { Get-ChildItem -LiteralPath $Runtime -File | Copy-Item -Destination (Join-Path $Kit 'app') }
    Copy-Item -LiteralPath $BridgeDll (Join-Path $Kit 'bridge\dist\kafka_sapi.dll')
    Set-Content -LiteralPath (Join-Path $Kit 'bridge\dist\kafka_sapi.dll.sha256') -Value "$((Get-FileHash -LiteralPath $BridgeDll -Algorithm SHA256).Hash.ToLower())  kafka_sapi.dll"
    if ($RealServer) {
        Copy-Item -Path (Join-Path $repo 'server\kafkatts') (Join-Path $Kit 'server') -Recurse -Force
        Get-ChildItem -LiteralPath (Join-Path $Kit 'server') -Recurse -Directory -Filter '__pycache__' | Remove-Item -Recurse -Force
        Copy-Item -LiteralPath (Join-Path $repo 'server\kafka_server.py') (Join-Path $Kit 'server\kafka_server.py')
        Set-StubModel (Join-Path $Kit 'server\kafka_server.py')
    } else {
        Write-Stub (Join-Path $Kit 'server\kafka_server.py') $server
        Write-Stub (Join-Path $Kit 'server\kafkatts\__init__.py') "# the kit stand-in $Version"
    }
    foreach ($f in 'requirements.txt', 'requirements-fast.txt', 'lexicon.txt') { Copy-Item -LiteralPath (Join-Path $repo "server\$f") (Join-Path $Kit "server\$f") }
    Copy-Item -LiteralPath (Join-Path $repo 'server\engines') (Join-Path $Kit 'server\engines') -Recurse
    foreach ($f in 'install.ps1', 'common.ps1', 'uninstall.ps1', 'test-voice.ps1', 'simulate-wow.ps1', 'Test Kafka Voice.cmd', 'doctor.ps1', 'Kafka Doctor.cmd',
                   'Uninstall.cmd', 'kafka_tray.py', 'tray-helper.ps1', 'helper-ui.ps1', 'tutorial.html', 'setup-window.txt') {
        Copy-Item -LiteralPath (Join-Path $install $f) (Join-Path $Kit "install\$f")
    }
    Write-Random (Join-Path $Kit 'refs\kafka_ref_clean.wav') 5
    Write-Stub (Join-Path $Kit 'refs\kafka_ref_clean.txt') 'Everything is easier with a script.'
}
# A full kit: the code, the runner's Python, wheels at the pinned versions with their lock, Piper and the voice model
function New-FullKit([string]$Kit, [string]$Version, [hashtable]$Change = @{}, [string]$Without = '') {
    New-Code $Kit $Version
    Copy-Python (Join-Path $Kit 'python')
    $wheels = Join-Path $Kit 'wheels'
    New-Item -ItemType Directory -Force -Path $wheels | Out-Null
    Copy-Item -Path (Join-Path $root 'pip\*.whl') $wheels
    $lock = @()
    foreach ($name in $pins.Keys) {
        $v = if ($Change[$name]) { $Change[$name] } else { $pins[$name] }
        New-Wheel $wheels $name $v ($name -replace '-', '_') $(if ($name -eq 'torch') { $torch.Replace('2.10.0+cu128', $v) } else { "v = '$v'" })
        $lock += "$name==$v"
    }
    [IO.File]::WriteAllLines((Join-Path $wheels 'requirements-lock.txt'), [string[]]$lock)
    if ($Without) { Move-Item -LiteralPath (Join-Path $wheels $Without) (Join-Path $root $Without) }
    Write-Random (Join-Path $Kit 'piper\en_US-kafka-medium.onnx') 7
    Write-Stub (Join-Path $Kit 'piper\en_US-kafka-medium.onnx.json') '{}'
    New-Model $Kit
    $files = Get-ChildItem -LiteralPath $Kit -Recurse -File | ForEach-Object { "$($_.Length) $($_.FullName.Substring($Kit.Length + 1).Replace('\', '/'))" }
    [IO.File]::WriteAllLines((Join-Path $Kit 'kit-manifest.txt'), [string[]]$files)
}
function Compress-Kit([string]$Folder, [string]$Zip) {
    & $Python -c "import shutil, sys, os; shutil.make_archive(sys.argv[2][:-4], 'zip', os.path.dirname(sys.argv[1]), os.path.basename(sys.argv[1]))" $Folder $Zip
    if ($LASTEXITCODE -ne 0) { throw "no archive of $Folder" }
}
# The small archive of a release, and its checksum
function New-FastArchive([string]$Version, [string]$Work, [string]$Out, [switch]$RealServer) {
    $fast = Join-Path $Work 'KafkaTTS_update'
    New-Code $fast $Version -RealServer:$RealServer
    Compress-Kit $fast (Join-Path $Out 'KafkaTTS_update.zip')
    $hash = (Get-FileHash -LiteralPath (Join-Path $Out 'KafkaTTS_update.zip') -Algorithm SHA256).Hash.ToLower()
    [IO.File]::WriteAllText((Join-Path $Out 'KafkaTTS_update.zip.sha256'), "$hash  KafkaTTS_update.zip`n")
}
# A release: the full kit in parts with kit.json, and the fast update with its checksum, as kit.yml makes them
function New-Release([string]$Version, [hashtable]$Change = @{}, [string]$Without = '', [switch]$FullOnly) {
    $out = Join-Path $releases "kit-$Version"
    $src = Join-Path $root "src-$Version"
    $full = Join-Path $src "KafkaTTS_$Version"
    New-FullKit $full $Version $Change $Without
    $zip = Join-Path $root "KafkaTTS_$Version.zip"
    Compress-Kit $full $zip
    & $Python (Join-Path $repo 'tools\kit.py') split $zip --out $out --part-bytes 12000000 --version $Version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'kit.py split failed' }
    if (-not $FullOnly) { New-FastArchive $Version $src $out }
    Remove-Folder $src
    Remove-Item -LiteralPath $zip -Force
}
