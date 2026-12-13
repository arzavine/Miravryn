param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$ForwardArgs
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$FfmpegBin = if ($env:MIRAVRYN_FFMPEG_BIN) { $env:MIRAVRYN_FFMPEG_BIN } else { "D:\Tools\ffmpeg-8.1-lgpl-shared\bin" }

if (Test-Path $FfmpegBin) {
    $env:PATH = "$FfmpegBin;$env:PATH"
}

$ReleaseExe = Join-Path $RepoRoot "target\release\miravryn.exe"
$DebugExe = Join-Path $RepoRoot "target\debug\miravryn.exe"

if (Test-Path $ReleaseExe) {
    & $ReleaseExe @ForwardArgs
    exit $LASTEXITCODE
} elseif (Test-Path $DebugExe) {
    & $DebugExe @ForwardArgs
    exit $LASTEXITCODE
} else {
    Write-Error "Neither $ReleaseExe nor $DebugExe was found. Run 'cargo build --release -p miravryn-cli' first."
    exit 1
}
