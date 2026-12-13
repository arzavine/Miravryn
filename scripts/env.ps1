# Reproducible local shell environment for Miravryn Phase 02 development on Windows.
# Usage (from repository root): . .\scripts\env.ps1

$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
$ffmpegRoot = "D:\Tools\ffmpeg-8.1-lgpl-shared"
$ffmpegBin = Join-Path $ffmpegRoot "bin"
$llvmBin = "C:\Program Files\LLVM\bin"

if (Test-Path $cargoBin) {
    if ($env:PATH -notlike "*$cargoBin*") {
        $env:PATH = "$cargoBin;$env:PATH"
    }
}

if (Test-Path $llvmBin) {
    $env:LIBCLANG_PATH = $llvmBin
    if ($env:PATH -notlike "*$llvmBin*") {
        $env:PATH = "$llvmBin;$env:PATH"
    }
}

if (Test-Path $ffmpegRoot) {
    $env:FFMPEG_DIR = $ffmpegRoot
    $env:FFMPEG_INCLUDE_DIR = Join-Path $ffmpegRoot "include"
    $env:FFMPEG_LIBS_DIR = Join-Path $ffmpegRoot "lib"
    if ($env:PATH -notlike "*$ffmpegBin*") {
        $env:PATH = "$ffmpegBin;$env:PATH"
    }
}

$env:MIRAVRYN_SERVER_PATH = Join-Path $repoRoot "android\server\build\outputs\miravryn-server.jar"

Write-Host "Miravryn env loaded:"
Write-Host "  FFMPEG_DIR           = $env:FFMPEG_DIR"
Write-Host "  FFMPEG_INCLUDE_DIR   = $env:FFMPEG_INCLUDE_DIR"
Write-Host "  FFMPEG_LIBS_DIR      = $env:FFMPEG_LIBS_DIR"
Write-Host "  LIBCLANG_PATH        = $env:LIBCLANG_PATH"
Write-Host "  MIRAVRYN_SERVER_PATH = $env:MIRAVRYN_SERVER_PATH"
