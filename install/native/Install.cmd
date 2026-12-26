@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
rem The same launcher is in the kit and its install subfolder.
rem A trailing backslash would escape the final quote in the exe's --kit argument.
set "KTTS_KIT=%~dp0"
set "KTTS_KIT=%KTTS_KIT:~0,-1%"
if exist "%KTTS_KIT%\native-files.sha256" goto check
for %%D in ("%KTTS_KIT%") do if /i "%%~nxD"=="install" set "KTTS_KIT=%%~dpD"
if "%KTTS_KIT:~-1%"=="\" set "KTTS_KIT=%KTTS_KIT:~0,-1%"
:check
set "KTTS_APP=%KTTS_KIT%\app\Koaxia TTS.exe"
if not exist "%KTTS_KIT%\native-files.sha256" goto incomplete
if exist "%KTTS_KIT%\native-files.sha256\" goto incomplete
if not exist "%KTTS_KIT%\install\setup-window.txt" goto incomplete
if exist "%KTTS_KIT%\install\setup-window.txt\" goto incomplete
if not exist "%KTTS_APP%" goto incomplete
if exist "%KTTS_APP%\" goto incomplete
if exist "%KTTS_KIT%\server\kafka_server.py" goto incomplete
if not "%~1"=="" goto options
rem The window runs as the player. Windows asks when the player presses Install.
"%KTTS_APP%" --setup --kit "%KTTS_KIT%"
exit /b %ERRORLEVEL%

:options
rem Only known switches cross the elevation prompt. Use install\install.ps1 for options with values.
set "KTTS_SWITCHES="
:next
if "%~1"=="" goto console
if /i "%~1"=="-Check" goto verify
if /i "%~1"=="--check" goto verify
if /i "%~1"=="-FastUpdate" goto fast
if /i "%~1"=="-SkipPython" goto fast
if /i "%~1"=="--fast-update" goto fast
if /i "%~1"=="-Yes" goto yes
if /i "%~1"=="--yes" goto yes
if /i "%~1"=="-NoQuestions" goto quiet
if /i "%~1"=="--no-questions" goto quiet
echo Use install\install.ps1 for additional options.
exit /b 1
:verify
set "KTTS_SWITCHES=%KTTS_SWITCHES% --check"
goto more
:fast
set "KTTS_SWITCHES=%KTTS_SWITCHES% --fast-update"
goto more
:yes
set "KTTS_SWITCHES=%KTTS_SWITCHES% --yes"
goto more
:quiet
set "KTTS_SWITCHES=%KTTS_SWITCHES% --no-questions"
:more
shift /1
goto next

:console
set "KTTS_PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if exist "%SystemRoot%\Sysnative\cmd.exe" set "KTTS_PS=%SystemRoot%\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
"%KTTS_PS%" -NoProfile -NonInteractive -Command "$ErrorActionPreference = 'Stop'; try { $line = '--install --kit ' + [char]34 + $env:KTTS_KIT + [char]34 + $env:KTTS_SWITCHES; $p = Start-Process -FilePath $env:KTTS_APP -ArgumentList $line -Verb RunAs -PassThru; $null = $p.Handle; $p.WaitForExit(); exit $p.ExitCode } catch { $e = $_.Exception.GetBaseException(); if ($e -is [ComponentModel.Win32Exception] -and $e.NativeErrorCode -eq 1223) { exit 3 }; [Console]::Error.WriteLine('Setup could not start. ' + $e.Message); exit 1 }"
exit /b %ERRORLEVEL%

:incomplete
echo The Koaxia TTS kit is incomplete. Right-click the joined zip, choose Extract All,
echo and open Install.cmd in the new folder.
pause
exit /b 1
