@echo off
title Update Meowzoo Chat
cd /d "%~dp0"
echo Menutup Meowzoo Chat yang sedang berjalan...
taskkill /im meowzoo-chat.exe /f >nul 2>nul
timeout /t 1 >nul
echo Mengunduh versi terbaru...
powershell -NoProfile -Command "$ErrorActionPreference='Stop'; $z=Join-Path $env:TEMP 'meowzoo-update.zip'; Invoke-WebRequest 'https://github.com/ucikasuma-cmd/meowzoo-chat/releases/latest/download/Meowzoo-Chat-Windows.zip' -OutFile $z; $d=Join-Path $env:TEMP 'meowzoo-update'; if (Test-Path $d) { Remove-Item $d -Recurse -Force }; Expand-Archive $z $d; Copy-Item (Join-Path $d '*') . -Recurse -Force; Remove-Item $z, $d -Recurse -Force" || (echo Gagal mengunduh. Cek koneksi internet. & pause & exit /b)
echo Selesai! config.json (API key dan pengaturan) tetap aman.
start "" meowzoo-chat.exe
