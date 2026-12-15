@echo off
title True Kafka TTS by TJX - Voice Test
rem Double-click: starts the TTS server if it is down and waits for it (1 to 8 minutes), Kafka says a
rem live status line for Louie and the window says which voice spoke it; then she speaks whatever you type.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0test-voice.ps1" -StartServer -Interactive
if errorlevel 1 pause
