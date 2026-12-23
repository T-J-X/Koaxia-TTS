@echo off
rem Kafka Doctor: checks the Kafka voice, starts its server if it is down, and writes KafkaDoctor.txt
rem on the desktop (to attach to an issue on GitHub if the voice still does not work). No administrator rights needed.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0doctor.ps1"
echo.
pause
