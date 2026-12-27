"""The code run by the pasted line and by native kits, before the exe takes over."""

import os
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
        commands = re.findall(r'-Command "([^"\r\n]+)"', text)
        if name == "Install.cmd":
            command, = commands
            assert "%" not in command and "Start-Process -FilePath $env:KTTS_APP" in command
        else:
            encode, command = commands
            assert encode == "[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($env:KTTS_APP))"
            assert re.findall(r"%[^%]+%", command) == ["%KTTS_APP64%", "%KTTS_LINE%"]
            assert "FromBase64String('%KTTS_APP64%')" in command
            assert "Start-Process -FilePath $app -ArgumentList '%KTTS_LINE%'" in command
            assert "(goto) 2>nul &" in text and "if not defined KTTS_APP64 exit /b 1" in text
        assert "-Verb RunAs" in command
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


@pytest.mark.skipif(os.name != "nt", reason="Requires the real Windows CMD interpreter")
@pytest.mark.parametrize("exit_code", [0, 1, 3])
def test_uninstall_wrapper_survives_self_removal(tmp_path, exit_code):
    # Run the real wrapper structure, option parser, encoder and batch handoff, but never elevate or execute an exe.
    # A fixed mock replaces the child launch only; it accepts the exact disposable fixture path and options.
    launcher = (NATIVE / "Uninstall.cmd").read_text(encoding="ascii")
    _, command = re.findall(r'-Command "([^"\r\n]+)"', launcher)
    prefix, found, _ = command.partition("; $p = Start-Process")
    assert found and "FromBase64String('%KTTS_APP64%')" in prefix
    mock = prefix + (
        "; $line = '%KTTS_LINE%'; $folder = $env:KTTS_TEST_FOLDER; "
        "if ($app -cne (Join-Path $folder 'Koaxia TTS.exe') -or $line -cne '--uninstall --yes --keep-files') { exit 87 }; "
        "[IO.File]::Delete((Join-Path $folder 'Uninstall.cmd')); [IO.File]::Delete($app); "
        "[IO.File]::Delete((Join-Path $folder 'native-files.sha256')); [IO.Directory]::Delete($folder); "
        "[Console]::WriteLine('Mock child exit: ' + $env:KTTS_TEST_CODE); exit [int]$env:KTTS_TEST_CODE "
        "} catch { [Console]::Error.WriteLine($_.Exception.Message); exit 89 }"
    )
    assert launcher.count(command) == 1
    launcher = launcher.replace(command, mock)
    assert "Start-Process" not in launcher and "-Verb RunAs" not in launcher
    cmd = Path(os.environ["SystemRoot"]) / "System32/cmd.exe"
    post = 'set "RC=%errorlevel%"\r\necho AFTER=%RC% ENV=%KTTS_APP%/%KTTS_APP64%/%KTTS_LINE%/%KTTS_PS%\r\n'
    for mode in ("direct", "call", "interactive"):
        folder = tmp_path / f"{mode}-{exit_code} & O'Brien (\u96ea) [%KTTS_TEST_EXPANSION%] !"
        folder.mkdir()
        wrapper = folder / "Uninstall.cmd"
        wrapper.write_text(launcher, encoding="ascii", newline="\r\n")
        (folder / "Koaxia TTS.exe").write_bytes(b"inert fixture")
        (folder / "native-files.sha256").write_bytes(b"inert fixture")
        env = dict(os.environ, KTTS_TEST_FOLDER=str(folder), KTTS_TEST_CODE=str(exit_code),
                   KTTS_TEST_WRAPPER=str(wrapper), KTTS_TEST_WRAPPER_ESCAPED=str(wrapper).replace("%", "%%"),
                   KTTS_TEST_EXPANSION="WRONG", KTTS_APP="original-app", KTTS_APP64="original-app64",
                   KTTS_LINE="original-line", KTTS_PS="original-ps")
        stdin = None
        if mode == "direct":
            args = f'"{cmd}" /d /s /c ""%KTTS_TEST_WRAPPER%" --yes -KeepFiles"'
        elif mode == "call":
            parent = tmp_path / "parent.cmd"
            parent.write_bytes(('@echo off\r\ncall "%KTTS_TEST_WRAPPER_ESCAPED%" --yes -KeepFiles\r\n' +
                                post + 'exit /b %RC%\r\n').encode("ascii"))
            env["KTTS_TEST_PARENT"] = str(parent)
            args = f'"{cmd}" /d /s /c ""%KTTS_TEST_PARENT%""'
        else:
            args = f'"{cmd}" /d /q'
            stdin = '"%KTTS_TEST_WRAPPER%" --yes -KeepFiles\r\n' + post + 'exit %RC%\r\n'
        result = subprocess.run(args, cwd=tmp_path, env=env, input=stdin, capture_output=True, text=True, timeout=30)
        assert result.returncode == exit_code, (mode, result.stdout, result.stderr)
        assert f"Mock child exit: {exit_code}" in result.stdout and not result.stderr
        assert not folder.exists()
        if mode != "direct":
            assert f"AFTER={exit_code} ENV=original-app/original-app64/original-line/original-ps" in result.stdout
