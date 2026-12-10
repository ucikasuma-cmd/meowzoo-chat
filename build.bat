@echo off
title Build Meowzoo Chat
cd /d "%~dp0"
where cargo >nul 2>nul || (echo Rust belum terpasang. Install dari https://rustup.rs lalu jalankan lagi. & pause & exit /b)
echo Membangun Meowzoo Chat (pertama kali bisa 3-10 menit)...
cargo build --release || (echo Build gagal. & pause & exit /b)
if not exist dist mkdir dist
copy /y target\release\meowzoo-chat.exe dist\ >nul
xcopy /e /i /y helper dist\helper >nul
xcopy /e /i /y logos dist\logos >nul
echo.
echo Selesai! Aplikasi ada di folder dist\meowzoo-chat.exe
explorer dist
pause
