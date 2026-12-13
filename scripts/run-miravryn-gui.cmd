@echo off
setlocal
if not defined MIRAVRYN_FFMPEG_BIN set "MIRAVRYN_FFMPEG_BIN=D:\Tools\ffmpeg-8.1-lgpl-shared\bin"
if exist "%MIRAVRYN_FFMPEG_BIN%\." set "PATH=%MIRAVRYN_FFMPEG_BIN%;%PATH%"
set "MIRAVRYN_GUI=%~dp0..\target\release\miravryn-ui.exe"
if not exist "%MIRAVRYN_GUI%" (
    echo Miravryn GUI was not found. Build it with cargo build --release -p miravryn-gui.
    pause
    exit /b 1
)
start "" "%MIRAVRYN_GUI%"
