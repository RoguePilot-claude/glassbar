@echo off
rem Builds Glassbar (Rust) and replaces ..\Glassbar.exe with the new build, then restarts it.
cd /d "%~dp0"
"%USERPROFILE%\.cargo\bin\cargo.exe" build --release || exit /b 1
taskkill /IM Glassbar.exe /F >nul 2>&1
ping -n 2 127.0.0.1 >nul
copy /y target\release\Glassbar.exe ..\Glassbar.exe >nul
start "" "%~dp0..\Glassbar.exe"
