# Builds the Windows x64 release binaries and produces the portable ZIP, the installer,
# a runtime dependency manifest and SHA-256 checksums under dist\releases\<version>.
#
#   powershell -ExecutionPolicy Bypass -File scripts\package-windows.ps1
#
# Prerequisites (build machine only): Rust (MSVC), Windows SDK, LLVM (libclang), the FFmpeg
# LGPL shared SDK, the ADB runtime from scripts/fetch-adb.py, the built Android server JAR and
# Inno Setup 6.
param(
    [string]$FfmpegDir = $(if ($env:FFMPEG_DIR) { $env:FFMPEG_DIR } else { "D:\Tools\ffmpeg-8.1-lgpl-shared" }),
    [string]$AdbDir = $(if ($env:MIRAVRYN_ADB_DIR) { $env:MIRAVRYN_ADB_DIR } else { "D:\Tools\miravryn-adb-37.0.0" }),
    [string]$Iscc,
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
$Repo = Split-Path -Parent $PSScriptRoot
$Version = ([regex]'(?m)^version = "([^"]+)"').Match((Get-Content (Join-Path $Repo "Cargo.toml") -Raw)).Groups[1].Value
if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') { throw "Invalid workspace version" }
$Dist = Join-Path $Repo "dist\releases\$Version"
$Build = Join-Path $Repo "target\dist"
$Triple = "x86_64-pc-windows-msvc"
$Out = Join-Path $Build "$Triple\release"
$Stage = Join-Path $Dist "stage\Miravryn"
# Corresponding-source archives published next to the binaries; not cleared by this script.
$Sources = $Dist
$Jar = Join-Path $Repo "android\server\build\outputs\miravryn-server.jar"
$Utf8 = New-Object System.Text.UTF8Encoding($false)

$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $cargoBin) { $env:PATH = "$cargoBin;$env:PATH" }

# --- Prerequisites ---------------------------------------------------------------------------
if (-not $Iscc) {
    $Iscc = @(
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
}
$rc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\rc.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName | Select-Object -Last 1

$ffmpegDlls = @("avcodec-62.dll", "avformat-62.dll", "avutil-60.dll", "swresample-6.dll", "swscale-9.dll")

$missing = @()
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { $missing += "cargo (rustup, MSVC toolchain)" }
if (-not $rc) { $missing += "rc.exe (Windows 10/11 SDK)" }
foreach ($dll in $ffmpegDlls) {
    if (-not (Test-Path (Join-Path $FfmpegDir "bin\$dll"))) { $missing += "$dll in $FfmpegDir\bin (-FfmpegDir)" }
}
if (-not (Test-Path (Join-Path $FfmpegDir "LICENSE.txt"))) { $missing += "FFmpeg LICENSE.txt in $FfmpegDir" }
$adbListing = Join-Path $AdbDir "runtime.json"
$adbFiles = @()
if (Test-Path $adbListing) {
    $adbRuntime = Get-Content $adbListing -Raw | ConvertFrom-Json
    $adbFiles = @($adbRuntime.files)
    foreach ($item in $adbFiles) {
        $path = Join-Path $AdbDir $item.file
        if (-not (Test-Path $path) -or (Get-FileHash -LiteralPath $path).Hash -ne $item.sha256) {
            $missing += "$($item.file) with the recorded checksum in $AdbDir"
        }
    }
} else {
    $missing += "ADB runtime in $AdbDir (python scripts/fetch-adb.py <work-dir> $AdbDir)"
}
if (-not (Test-Path $Jar)) { $missing += "$Jar (gradle -p android :server:assembleRelease)" }
if (-not $SkipInstaller -and -not $Iscc) { $missing += "Inno Setup 6 ISCC.exe (-Iscc, or -SkipInstaller)" }
if ($missing) { throw "Missing prerequisites:`n  - $($missing -join "`n  - ")" }

# --- Version, icon and Windows resources -----------------------------------------------------
$Numeric = ($Version -replace '-.*$', '') + ".0"
$Name = "Miravryn-$Version-Windows-x64"
if ((Test-Path $Stage) -or (Test-Path "$Dist\$Name-Portable.zip") -or (Test-Path "$Dist\$Name-Setup.exe")) {
    throw "Release output already exists in $Dist. Preserve it before packaging again."
}
New-Item -ItemType Directory -Force (Join-Path $Build "resources") | Out-Null

# Multi-size .ico (PNG entries) generated from the approved logo; the artwork is not altered.
Add-Type -AssemblyName System.Drawing
$Icon = Join-Path $Build "resources\miravryn.ico"
$source = [System.Drawing.Image]::FromFile((Join-Path $Repo "logo.png"))
$sizes = 16, 24, 32, 48, 64, 128, 256
$images = foreach ($size in $sizes) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    $graphics.InterpolationMode = "HighQualityBicubic"
    $graphics.PixelOffsetMode = "HighQuality"
    $graphics.DrawImage($source, 0, 0, $size, $size)
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $graphics.Dispose(); $bitmap.Dispose()
    , $stream.ToArray()
}
$source.Dispose()
$writer = New-Object System.IO.BinaryWriter([System.IO.File]::Create($Icon))
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $edge = [byte]($sizes[$i] % 256)
    $writer.Write($edge); $writer.Write($edge); $writer.Write([byte]0); $writer.Write([byte]0)
    $writer.Write([uint16]1); $writer.Write([uint16]32)
    $writer.Write([uint32]$images[$i].Length); $writer.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($image in $images) { $writer.Write([byte[]]$image) }
$writer.Close()

function New-VersionResource([string]$Binary, [string]$FileName, [string]$Description) {
    $script = Join-Path $Build "resources\$Binary.rc"
    $compiled = Join-Path $Build "resources\$Binary.res"
    $commas = $Numeric -replace '\.', ','
    $iconPath = $Icon -replace '\\', '\\'
    [System.IO.File]::WriteAllText($script, @"
1 ICON "$iconPath"
1 VERSIONINFO
FILEVERSION $commas
PRODUCTVERSION $commas
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "Miravryn Contributors"
      VALUE "FileDescription", "$Description"
      VALUE "FileVersion", "$Version"
      VALUE "ProductName", "Miravryn"
      VALUE "ProductVersion", "$Version"
      VALUE "OriginalFilename", "$FileName"
      VALUE "LegalCopyright", "Copyright (c) 2026 Miravryn Contributors"
      VALUE "Comments", "Beyond Mirroring."
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"@, [System.Text.Encoding]::ASCII)
    & $rc.FullName /nologo /fo $compiled $script
    if ($LASTEXITCODE -ne 0) { throw "rc.exe failed for $Binary" }
    return $compiled
}

# --- Release build ---------------------------------------------------------------------------
if (-not $SkipBuild) {
    $env:FFMPEG_DIR = $FfmpegDir
    $env:FFMPEG_INCLUDE_DIR = Join-Path $FfmpegDir "include"
    $env:FFMPEG_LIBS_DIR = Join-Path $FfmpegDir "lib"
    if (-not $env:LIBCLANG_PATH -and (Test-Path "C:\Program Files\LLVM\bin")) {
        $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
    }
    $env:CARGO_TARGET_DIR = $Build
    # Static CRT: no Visual C++ redistributable needed. No symbols or build-machine paths.
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        "-Ctarget-feature=+crt-static",
        "-Cstrip=symbols",
        "--remap-path-prefix=$env:USERPROFILE\.cargo=cargo",
        "--remap-path-prefix=$Repo=miravryn"
    ) -join [char]0x1f
    Push-Location $Repo
    try {
        $ui = New-VersionResource "miravryn-ui" "Miravryn Launcher.exe" "Miravryn"
        cargo rustc --locked --release --target $Triple -p miravryn-gui --bin miravryn-ui -- "-Clink-arg=$ui"
        if ($LASTEXITCODE -ne 0) { throw "GUI build failed" }
        $cli = New-VersionResource "miravryn" "miravryn.exe" "Miravryn command-line interface"
        cargo rustc --locked --release --target $Triple -p miravryn-cli --bin miravryn -- "-Clink-arg=$cli"
        if ($LASTEXITCODE -ne 0) { throw "CLI build failed" }
    } finally {
        Pop-Location
        Remove-Item Env:CARGO_TARGET_DIR, Env:CARGO_ENCODED_RUSTFLAGS
    }
}

# --- Staging ---------------------------------------------------------------------------------
foreach ($binary in @("$Out\miravryn-ui.exe", "$Out\miravryn.exe")) {
    if ((Get-Item -LiteralPath $binary).VersionInfo.ProductVersion -ne $Version) {
        throw "Executable $binary does not match workspace version $Version"
    }
}
New-Item -ItemType Directory -Force "$Stage\licenses\rust" | Out-Null

$manifest = New-Object System.Collections.ArrayList
function Add-Component([string]$From, [string]$As, [string]$Origin, [string]$License) {
    $to = Join-Path $Stage $As
    Copy-Item -LiteralPath $From -Destination $to
    [void]$manifest.Add([ordered]@{
            file    = $As
            bytes   = (Get-Item -LiteralPath $to).Length
            sha256  = (Get-FileHash -LiteralPath $to -Algorithm SHA256).Hash.ToLower()
            origin  = $Origin
            license = $License
        })
}

Add-Component "$Out\miravryn-ui.exe" "Miravryn Launcher.exe" "Miravryn $Version (Launcher and Live Surface)" "GPL-3.0-only"
Add-Component "$Out\miravryn.exe" "miravryn.exe" "Miravryn $Version (CLI)" "GPL-3.0-only"
Add-Component $Jar "miravryn-server.jar" "Miravryn $Version Android server, derived from scrcpy 5.0.1" "GPL-3.0-only, with Apache-2.0 files"
Add-Component (Join-Path $Repo "logo.png") "logo.png" "Miravryn brand asset (viewer window icon)" "Project asset, see TRADEMARK_POLICY.md"
$ffmpegVersion = (& (Join-Path $FfmpegDir "bin\ffmpeg.exe") -hide_banner -version) -join "`n"
if ($ffmpegVersion -match '--enable-(gpl|nonfree)') { throw "FFmpeg build enables GPL or nonfree code; refusing to package it" }
$ffmpegId = ([regex]'ffmpeg version (\S+)').Match($ffmpegVersion).Groups[1].Value
foreach ($dll in $ffmpegDlls) {
    Add-Component (Join-Path $FfmpegDir "bin\$dll") $dll "FFmpeg $ffmpegId (BtbN win64 lgpl-shared)" "LGPL-3.0-or-later"
}
foreach ($item in $adbFiles) {
    Add-Component (Join-Path $AdbDir $item.file) $item.file $item.origin $item.license
}

# Licenses and notices
Copy-Item (Join-Path $Repo "LICENSE") "$Stage\licenses\GPL-3.0.txt"
Copy-Item (Join-Path $Repo "TRADEMARK_POLICY.md") "$Stage\licenses\TRADEMARK_POLICY.md"
Copy-Item (Join-Path $Repo "THIRD_PARTY_NOTICES.md") "$Stage\licenses\THIRD_PARTY_NOTICES.md"
Copy-Item (Join-Path $Repo "packaging\licenses\scrcpy-Apache-2.0.txt") "$Stage\licenses\scrcpy-Apache-2.0.txt"
Copy-Item (Join-Path $FfmpegDir "LICENSE.txt") "$Stage\licenses\FFmpeg-LGPL-3.0.txt"
Copy-Item -Recurse (Join-Path $Repo "packaging\licenses\adb-components") "$Stage\licenses\adb-components"
$commit = ([regex]'-g([0-9a-f]{7,})').Match($ffmpegId).Groups[1].Value
[System.IO.File]::WriteAllText("$Stage\licenses\FFmpeg-SOURCE.txt", @"
The FFmpeg DLLs next to this application are unmodified shared libraries from the
BtbN/FFmpeg-Builds release autobuild-2026-12-08-12-40 (win64, lgpl-shared, 8.1), licensed
under the GNU LGPL version 3 or later (FFmpeg-LGPL-3.0.txt and GPL-3.0.txt). You may replace
them with your own compatible builds: Miravryn loads them as ordinary DLLs.

Corresponding source, including the build scripts, patches and every dependency pinned by
that release, is published with this Miravryn release as:

    Miravryn-$Version-ffmpeg-corresponding-source.tar

Version:       $ffmpegId
FFmpeg commit: $commit

Configuration:
$(([regex]'configuration: (.*)').Match($ffmpegVersion).Groups[1].Value)
"@, $Utf8)

# Notices of the libraries statically linked into the FFmpeg DLLs, and libusb's license (in adb.exe).
Copy-Item -Recurse (Join-Path $Repo "packaging\licenses\ffmpeg-components") "$Stage\licenses\ffmpeg-components"
Copy-Item (Join-Path $Repo "packaging\licenses\libusb-LGPL-2.1.txt") "$Stage\licenses\libusb-LGPL-2.1.txt"
[System.IO.File]::WriteAllText("$Stage\licenses\ADB-SOURCE.txt", @"
adb.exe and the DLLs listed for ADB in runtime-manifest.json are unmodified binaries from the
MSYS2 project (ucrt64 android-tools $($adbRuntime.version) and its dependency packages).
adb.exe contains libusb, licensed under the GNU LGPL 2.1 or later (libusb-LGPL-2.1.txt). You may
modify it and relink adb.exe; you may also reverse engineer adb.exe to debug such changes.

The source, build recipes, link inputs and instructions are published with this Miravryn
release as:

    Miravryn-$Version-adb-corresponding-source.tar
"@, $Utf8)

# License texts of the Rust crates linked into the two executables.
$metadata = (cargo metadata --locked --format-version 1 --filter-platform $Triple --manifest-path (Join-Path $Repo "Cargo.toml")) -join "`n" | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed" }
$used = cargo tree --locked --manifest-path (Join-Path $Repo "Cargo.toml") --target $Triple -e normal -p miravryn-gui -p miravryn-cli --prefix none -f "{p}" |
    ForEach-Object { if ($_ -match '^(\S+) v(\S+)') { "$($Matches[1]) $($Matches[2])" } } | Sort-Object -Unique
$index = @()
foreach ($package in ($metadata.packages | Where-Object { $_.source -and $used -contains "$($_.name) $($_.version)" } | Sort-Object name, version)) {
    $folder = "$($package.name)-$($package.version)"
    $texts = @(Get-ChildItem (Split-Path $package.manifest_path) -File |
            Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|NOTICE|UNLICENSE)' })
    if (-not $texts) {
        # Texts collected from upstream for crates that publish none.
        $texts = @(Get-ChildItem (Join-Path $Repo "packaging\licenses\crates\$folder") -File -ErrorAction SilentlyContinue)
    }
    if ($texts) {
        New-Item -ItemType Directory -Force "$Stage\licenses\rust\$folder" | Out-Null
        $texts | ForEach-Object { Copy-Item -LiteralPath $_.FullName "$Stage\licenses\rust\$folder\" }
    }
    if (-not $texts) { throw "No license text for $folder; add it under packaging\licenses\crates" }
    $index += "$($package.name) $($package.version)  $($package.license)"
}
[System.IO.File]::WriteAllLines("$Stage\licenses\rust\INDEX.txt", [string[]]$index, $Utf8)

$readme = (Get-Content (Join-Path $Repo "packaging\windows\README.txt") -Raw) -replace '@VERSION@', $Version
[System.IO.File]::WriteAllText("$Stage\README.txt", $readme, $Utf8)

$Commit = "release source archive"
$isGit = Test-Path (Join-Path $Repo ".git")
if ($isGit) {
    $Commit = "$(git -C $Repo rev-parse --short HEAD)$(if (git -C $Repo status --porcelain) { '+local-changes' })"
}
$manifestJson = [ordered]@{
    product      = "Miravryn"
    version      = $Version
    architecture = "x64"
    source       = $Commit
    requires     = "Windows 10 or 11 x64. No Visual C++ redistributable, FFmpeg, Java or Android SDK install."
    components   = $manifest
} | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText("$Stage\runtime-manifest.json", $manifestJson, $Utf8)
[System.IO.File]::WriteAllText("$Dist\$Name-runtime-manifest.json", $manifestJson, $Utf8)

# --- Portable ZIP, installer, checksums ------------------------------------------------------
$zip = "$Dist\$Name-Portable.zip"
Add-Type -AssemblyName System.IO.Compression.FileSystem
[System.IO.Compression.ZipFile]::CreateFromDirectory($Stage, $zip, "Optimal", $true)
$artifacts = @($zip)

if (-not $SkipInstaller) {
    & $Iscc /Qp "/DAppVersion=$Version" "/DNumericVersion=$Numeric" "/DStage=$Stage" "/DOutput=$Dist" "/DIconFile=$Icon" "/DOutputName=$Name-Setup" (Join-Path $Repo "packaging\windows\miravryn.iss")
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed" }
    $artifacts += "$Dist\$Name-Setup.exe"
}

# Miravryn's own source: build and packaging inputs only, without internal research history.
New-Item -ItemType Directory -Force $Sources | Out-Null
if ($isGit) {
    $public = "android", "crates", "docs/images", "docs/connectivity.md", "docs/localization.md",
        "docs/release/RELEASE_NOTES_$Version.md", "packaging", "scripts", ".gitattributes", ".gitignore",
        "Cargo.lock", "Cargo.toml", "deny.toml", "rust-toolchain.toml", "logo.png", "LICENSE", "README.md",
        "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md", "THIRD_PARTY_NOTICES.md", "TRADEMARK_POLICY.md",
        "PROVENANCE.md"
    git -C $Repo archive --format=zip --prefix="Miravryn-$Version/" -o "$Sources\Miravryn-$Version-source.zip" HEAD -- $public
    if ($LASTEXITCODE -ne 0) { throw "git archive failed" }
}
$artifacts += @(Get-ChildItem $Sources -File | Where-Object {
    $_.Name -in @("Miravryn-$Version-source.zip", "Miravryn-$Version-adb-corresponding-source.tar", "Miravryn-$Version-ffmpeg-corresponding-source.tar")
} | ForEach-Object { $_.FullName })

$sums = foreach ($artifact in ($artifacts + "$Dist\$Name-runtime-manifest.json")) {
    "$((Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLower())  $(Split-Path -Leaf $artifact)"
}
[System.IO.File]::WriteAllLines("$Dist\SHA256SUMS.txt", [string[]]$sums, $Utf8)

Get-ChildItem $Dist -File | ForEach-Object { "{0,12:N0}  {1}" -f $_.Length, $_.FullName }
