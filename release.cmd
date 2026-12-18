@echo off
setlocal
cd /d "%~dp0" || exit /b 1
python -X utf8 scripts\release.py --interactive
set "code=%errorlevel%"
pause
exit /b %code%
