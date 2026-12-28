@echo off
if not exist "%~dp0Avatar mod\setup.ps1" (
  echo Unpack the whole zip first, then start this file from the unpacked folder.
  pause
  exit /b 1
)
echo Collecting the logs. This takes a few seconds.
echo.
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0Avatar mod\setup.ps1" -Do report
echo.
echo That file is on your desktop now. Nothing was sent anywhere.
echo Have a look inside, then attach it to an issue on the project's GitHub page.
pause
