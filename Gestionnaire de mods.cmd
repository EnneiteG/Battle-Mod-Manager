@echo off
cd /d "%~dp0"
py -3.11 -B tools\mod_app.py
if errorlevel 1 pause
