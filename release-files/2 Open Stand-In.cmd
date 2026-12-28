@echo off
if not exist "%~dp0Stand-In\Stand-In.cmd" (
  echo Unpack the whole zip first, then start this file from the unpacked folder.
  pause
  exit /b 1
)
call "%~dp0Stand-In\Stand-In.cmd"
