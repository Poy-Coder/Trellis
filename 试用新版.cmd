@echo off
setlocal
cd /d "%~dp0"
if /I "%~1"=="--check" (
  python -X utf8 scripts\preview_focus.py --check
  exit /b
)
python -X utf8 scripts\preview_focus.py
if errorlevel 1 pause
