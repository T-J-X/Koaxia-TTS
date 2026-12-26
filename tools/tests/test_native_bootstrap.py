"""The code run by the pasted line and by native kits, before the exe takes over."""

import re
import shutil
import subprocess
from pathlib import Path

import pytest


ROOT = Path(__file__).resolve().parents[2]
NATIVE = ROOT / "install/native"
GET = (ROOT / "get-kafka.ps1").read_text(encoding="ascii")


def test_native_windows_entry_points():
    for name in ("Install.cmd", "Uninstall.cmd"):
        text = (NATIVE / name).read_text(encoding="ascii")
        assert "DisableDelayedExpansion" in text
        assert "native-files.sha256" in text
        assert r"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" in text
        assert r"%SystemRoot%\Sysnative\WindowsPowerShell\v1.0\powershell.exe" in text
        assert "%*" not in text
        command, = re.findall(r'-Command "([^"\r\n]+)"', text)
        assert "%" not in command and "-Verb RunAs" in command
        assert "Start-Process -FilePath $env:KTTS_APP" in command
        assert "$p.WaitForExit()" in command and "exit $p.ExitCode" in command
    launch = (NATIVE / "Install.cmd").read_text(encoding="ascii")
    assert r'if exist "%KTTS_KIT%\server\kafka_server.py" goto incomplete' in launch
    assert r'\install\setup-window.txt" goto incomplete' in launch
    assert r'"%KTTS_APP%" --setup --kit "%KTTS_KIT%"' in launch
    assert all(flag in launch for flag in ("--fast-update", "--check", "--no-questions", "--yes"))
    uninstall = (NATIVE / "Uninstall.cmd").read_text(encoding="ascii")
    assert r'%~dp0Koaxia TTS.exe' in uninstall
    assert "--uninstall" in uninstall and "--keep-files" in uninstall


def test_the_first_beta_uses_the_full_kit_without_probing_an_old_python():
    fast = GET[GET.index("$updateAsset ="):GET.index("if ($fastUpdateMode) {")]
    before = fast[:fast.index("-c $probe")]
    assert "$updateAsset -and $updateShaAsset" in before
    assert "$fastZipUrl -and -not $isBeta -and -not $haveKit" in before
    assert "Join-Path $existingInstallDir 'native-files.sha256'" in before
    assert "if ($isBeta) { $need += $unpacked } else { $need += 13GB }" in GET


def test_native_entry_points_with_stand_in_processes():
    shell = shutil.which("powershell.exe") or shutil.which("pwsh")
    if not shell:
        pytest.skip("Runs in the Windows PowerShell and pwsh jobs")
    script = ROOT / "install/tests/native_bootstrap_checks.ps1"
    result = subprocess.run([shell, "-NoProfile", "-NonInteractive", "-File", str(script)],
                            capture_output=True, text=True, timeout=180)
    assert result.returncode == 0, result.stdout + result.stderr
    assert "exit 5 retries once" in result.stdout and "Windows permission declined" in result.stdout
    assert "Uninstall.cmd elevates the intended exe" in result.stdout
