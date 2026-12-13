@echo off
set "REPO_ROOT=%~dp0.."
set "PATH=%USERPROFILE%\.cargo\bin;C:\Program Files\LLVM\bin;D:\Tools\ffmpeg-8.1-lgpl-shared\bin;%PATH%"
set "FFMPEG_DIR=D:\Tools\ffmpeg-8.1-lgpl-shared"
set "FFMPEG_INCLUDE_DIR=D:\Tools\ffmpeg-8.1-lgpl-shared\include"
set "FFMPEG_LIBS_DIR=D:\Tools\ffmpeg-8.1-lgpl-shared\lib"
set "LIBCLANG_PATH=C:\Program Files\LLVM\bin"
set "MIRAVRYN_SERVER_PATH=%REPO_ROOT%\android\server\build\outputs\miravryn-server.jar"
echo Miravryn cmd env loaded.
