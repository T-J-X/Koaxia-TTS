@echo off
title Koaxia TTS by TJX - Launcher
rem Installs Koaxia TTS by TJX. Double-click it: it asks for administrator rights itself.
rem Options go to install.ps1 (use full paths), e.g.
rem   Install.cmd -Checkpoint "D:\KafkaTTS\results\run-1206-2010\checkpoints\checkpoint-epoch-1.25"
setlocal
echo.
echo   //==[ KOAXIA TTS // BY TJX // https://github.com/T-J-X/True-Kafka-TTS ]==//
echo   Launching interactive PowerShell installer...
echo.
rem Run from inside the zip (Windows puts just this file in a temp folder) or from a half-extracted
rem kit, nothing else is next to it: say so plainly instead of failing later.
set "KTTS_BAD="
if not exist "%~dp0install.ps1" set "KTTS_BAD=1"
if not exist "%~dp0common.ps1" set "KTTS_BAD=1"
if not exist "%~dp0..\server\kafka_server.py" set "KTTS_BAD=1"
if not exist "%~dp0..\refs\kafka_ref_clean.wav" set "KTTS_BAD=1"
echo "%~dp0" | find /i "\Temp\" >nul && if not exist "%~dp0..\models" set "KTTS_BAD=1"
rem A full kit (it lists its files in kit-manifest.txt) also carries Python, the packages and the
rem VC++ runtime, which come last in the zip: an extraction that stopped early misses them.
if exist "%~dp0..\kit-manifest.txt" (
    if not exist "%~dp0..\python\python.exe" set "KTTS_BAD=1"
    if not exist "%~dp0..\vcredist\vc_redist.x64.exe" set "KTTS_BAD=1"
    if not exist "%~dp0..\wheels\requirements-lock.txt" set "KTTS_BAD=1"
    if not exist "%~dp0..\piper\en_US-kafka-medium.onnx" set "KTTS_BAD=1"
)
rem Full paths: PATH may lack System32, and a 32-bit program starting this would get 32-bit tools.
set "KTTS_PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if exist "%SystemRoot%\Sysnative\cmd.exe" set "KTTS_PS=%SystemRoot%\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
set "KTTS_FLTMC=%SystemRoot%\System32\fltmc.exe"
if exist "%SystemRoot%\Sysnative\fltmc.exe" set "KTTS_FLTMC=%SystemRoot%\Sysnative\fltmc.exe"
if defined KTTS_BAD (
    echo.
    echo   The Kafka kit is not unzipped ^(or only part of it is^).
    echo.
    echo   1. Close this window.
    echo   2. Right-click the Kafka zip file and choose "Extract All...".
    echo   3. Click Extract and wait until it finishes ^(it is big: a few minutes^).
    echo   4. Open the folder it made and double-click "Install Kafka" there.
    echo      ^(If you extracted it before, delete that folder first and extract again.^)
    echo.
    pause
    exit /b 1
)
rem fltmc only works elevated (unlike "net session", it needs no Server service).
"%KTTS_FLTMC%" >nul 2>&1
if errorlevel 1 (
    echo   Requesting administrator rights ^(click Yes when Windows asks^)...
    rem No extra args + GUI present: launch the graphical WPF installer window directly.
    if "%~1"=="" if exist "%~dp0installer-ui.ps1" (
        set "KTTS_UI=%~dp0installer-ui.ps1"
        "%KTTS_PS%" -NoProfile -ExecutionPolicy Bypass -Command "try { Start-Process (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -WindowStyle Hidden -ArgumentList '-STA','-NoProfile','-ExecutionPolicy','Bypass','-File',('\"' + $env:KTTS_UI + '\"') -ErrorAction Stop } catch { Write-Host ''; Write-Host '  The installer needs administrator rights. Run Install Kafka again and click Yes when Windows asks.' -ForegroundColor Yellow; Read-Host '  Press Enter to close' | Out-Null }"
        exit /b
    )
    rem Not elevated (CLI args given): start an elevated PowerShell running install.ps1 with the same options.
    set "KTTS_SCRIPT=%~dp0install.ps1"
    set "KTTS_ARGS=%*"
    "%KTTS_PS%" -NoProfile -ExecutionPolicy Bypass -Command "$a = '-NoProfile -ExecutionPolicy Bypass -NoExit -File \"' + $env:KTTS_SCRIPT + '\"'; if ($env:KTTS_ARGS) { $a += ' ' + $env:KTTS_ARGS }; try { Start-Process (Join-Path $PSHOME 'powershell.exe') -Verb RunAs -ArgumentList $a -ErrorAction Stop } catch { Write-Host ''; Write-Host '  The installer needs administrator rights. Run Install Kafka again and click Yes when Windows asks' -ForegroundColor Yellow; Write-Host '  (on an account that is not an administrator, the PC owner types their password there).' -ForegroundColor Yellow; Write-Host ''; Read-Host '  Press Enter to close' | Out-Null }"
    exit /b
)
if "%~1"=="" if exist "%~dp0installer-ui.ps1" (
    "%KTTS_PS%" -STA -WindowStyle Hidden -NoProfile -ExecutionPolicy Bypass -File "%~dp0installer-ui.ps1"
    exit /b %errorlevel%
)
"%KTTS_PS%" -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" %*
pause
