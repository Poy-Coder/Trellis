@echo off
setlocal
cd /d "%~dp0"
if /I "%~1"=="--check" (
  cargo run --release --locked -p xtask -- test
  exit /b
)
powershell.exe -NoProfile -File "%~dp0run.ps1" -Demo
if errorlevel 1 pause
