@echo off
call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul 2>&1
cd /d "%~dp0"
if not exist out mkdir out
call :one 1 "1 Install the avatar mod" || exit /b 1
call :one 2 "2 Open Stand-In" || exit /b 1
call :one 3 "3 Report a problem" || exit /b 1
echo STARTERS OK
exit /b 0
:one
rc /nologo /dWHAT=%1 /fo out\%1.res starter.rc || exit /b 1
cl /nologo /O1 /MT /EHsc /std:c++20 /W4 /DWHAT=%1 /DUNICODE /D_UNICODE /Fo:out\%1.obj /Fe:"out\%~2.exe" starter.cpp out\%1.res /link /SUBSYSTEM:WINDOWS /Brepro user32.lib || exit /b 1
exit /b 0
