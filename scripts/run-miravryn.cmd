@echo off
setlocal
set "REPO_ROOT=%~dp0.."
if "%MIRAVRYN_FFMPEG_BIN%"=="" (
    set "FFMPEG_BIN=D:\Tools\ffmpeg-8.1-lgpl-shared\bin"
) else (
    set "FFMPEG_BIN=%MIRAVRYN_FFMPEG_BIN%"
)
if exist "%FFMPEG_BIN%" set "PATH=%FFMPEG_BIN%;%PATH%"
if exist "%REPO_ROOT%\target\release\miravryn.exe" (
    "%REPO_ROOT%\target\release\miravryn.exe" %*
    exit /b %errorlevel%
)
if exist "%REPO_ROOT%\target\debug\miravryn.exe" (
    "%REPO_ROOT%\target\debug\miravryn.exe" %*
    exit /b %errorlevel%
)
echo ERROR: miravryn.exe not built in target\release or target\debug 1>&2
exit /b 1
