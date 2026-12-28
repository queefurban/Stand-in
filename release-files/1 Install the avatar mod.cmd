@echo off
if not exist "%~dp0Avatar mod\setup.ps1" (
  echo Unpack the whole zip first, then start this file from the unpacked folder.
  pause
  exit /b 1
)
start "" powershell.exe -NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -File "%~dp0Avatar mod\setup.ps1"
