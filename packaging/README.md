# Miravryn Packaging

Windows x64 is the packaged release platform.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1
```

The script builds the two executables with a static C runtime, stages them with the Android
server, the five FFmpeg DLLs, ADB (from `scripts/fetch-adb.py`) and license texts, and writes the portable ZIP, the Inno Setup
installer, a runtime manifest and `SHA256SUMS.txt` to `dist/releases/<version>/`. Place the matching
corresponding-source archives in that folder before packaging. The script refuses to replace an
existing package or staging tree and leaves earlier releases in place.

- `windows/miravryn.iss`: per-user installer definition.
- `windows/README.txt`: end-user notes included in both packages.
- `adb-msys2.lock.json`: the pinned MSYS2 files that make up the shipped ADB.
- `licenses/`: license texts that are not taken from a build input.

Linux AppImage and macOS DMG packaging are deferred until those platforms are validated.
