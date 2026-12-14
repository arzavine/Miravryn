# Miravryn Packaging

Windows x64 is the only packaged platform for the initial release.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package-windows.ps1
```

The script builds the two executables with a static C runtime, stages them with the Android
server, the five FFmpeg DLLs, ADB (from `scripts/fetch-adb.py`) and license texts, and writes the portable ZIP, the Inno Setup
installer, a runtime manifest and `SHA256SUMS.txt` to `dist/windows/` (not tracked by Git). It
replaces that folder on each run and lists any missing build prerequisite before doing work.

- `windows/miravryn.iss`: per-user installer definition.
- `windows/README.txt`: end-user notes included in both packages.
- `adb-msys2.lock.json`: the pinned MSYS2 files that make up the shipped ADB.
- `licenses/`: license texts that are not taken from a build input.

Linux AppImage and macOS DMG packaging are deferred until those platforms are validated.
