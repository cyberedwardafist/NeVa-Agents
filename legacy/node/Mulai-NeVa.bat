@echo off
title NeVa Agents
cd /d "%~dp0"
where node >nul 2>nul || (echo Node.js belum terpasang. Pasang dari https://nodejs.org lalu jalankan lagi. & pause & exit /b 1)
rem Cache dan berkas sementara npm ikut tersimpan di folder instalasi ini, bukan di disk C.
if not exist ".cache\tmp" mkdir ".cache\tmp"
set "TEMP=%~dp0.cache\tmp"
set "TMP=%~dp0.cache\tmp"
set "npm_config_cache=%~dp0.cache\npm"
if not exist node_modules (echo Memasang dependensi pertama kali... & call npm install --omit=dev)
node server\index.js --open
pause
