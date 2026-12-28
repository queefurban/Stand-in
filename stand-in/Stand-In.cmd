@echo off
rem Starts Stand-In. It runs on Blender's own Python, so nothing else has to be installed.
start "" powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0launch.ps1" %*
