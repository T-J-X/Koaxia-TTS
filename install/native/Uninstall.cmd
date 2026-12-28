@echo off
setlocal EnableExtensions DisableDelayedExpansion
rem Run from the install folder. Windows asks before the installed app removes the voice.
set "KTTS_APP=%~dp0Koaxia TTS.exe"
if not exist "%KTTS_APP%" goto missing
if exist "%KTTS_APP%\" goto missing
if not exist "%~dp0native-files.sha256" goto missing
if exist "%~dp0native-files.sha256\" goto missing
set "KTTS_LINE=--uninstall"
:next
if "%~1"=="" goto run
if /i "%~1"=="-KeepFiles" goto keep
if /i "%~1"=="--keep-files" goto keep
if /i "%~1"=="-Yes" goto yes
if /i "%~1"=="--yes" goto yes
echo Uninstall.cmd accepts -KeepFiles and -Yes.
exit /b 1
:keep
set "KTTS_LINE=%KTTS_LINE% --keep-files"
shift /1
goto next
:yes
set "KTTS_LINE=%KTTS_LINE% --yes"
shift /1
goto next
:missing
echo Open Uninstall.cmd beside Koaxia TTS.exe in the installed folder.
pause
exit /b 1
:run
set "KTTS_PS=%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe"
if exist "%SystemRoot%\Sysnative\cmd.exe" set "KTTS_PS=%SystemRoot%\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
rem Encode the literal path before leaving SETLOCAL; do not interpolate it into PowerShell source.
set "KTTS_APP64="
for /f "delims=" %%A in ('^""%KTTS_PS%" -NoProfile -NonInteractive -Command "[Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($env:KTTS_APP))"^"') do set "KTTS_APP64=%%A"
if not defined KTTS_APP64 exit /b 1
rem End the batch context before starting its self-removing child, without exiting the caller's CMD.
(goto) 2>nul & "%KTTS_PS%" -NoProfile -NonInteractive -Command "$ErrorActionPreference = 'Stop'; try { $app = [Text.Encoding]::Unicode.GetString([Convert]::FromBase64String('%KTTS_APP64%')); $p = Start-Process -FilePath $app -ArgumentList '%KTTS_LINE%' -Verb RunAs -PassThru; $null = $p.Handle; $p.WaitForExit(); try { [Console]::WriteLine('Uninstall app exit: ' + $p.ExitCode) } catch { }; exit $p.ExitCode } catch { $e = $_.Exception.GetBaseException(); if ($e -is [ComponentModel.Win32Exception] -and $e.NativeErrorCode -eq 1223) { exit 3 }; [Console]::Error.WriteLine('Uninstall could not start. ' + $e.Message); exit 1 }"
