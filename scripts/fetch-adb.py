#!/usr/bin/env python
"""Prepares the ADB that Miravryn distributes, from MSYS2's ucrt64 android-tools packages.

    python scripts/fetch-adb.py <work-dir> <runtime-dir>

Downloads the files pinned in packaging/adb-msys2.lock.json and writes:
  <runtime-dir>                       adb.exe and every DLL it needs, plus runtime.json
  <work-dir>/adb-corresponding-source source, build recipes and link inputs, plus RELINK.md
  packaging/licenses/adb-components   license files for everything in <runtime-dir>
Needs Python 3.14 (zstd in the standard library).
"""
import hashlib
import io
import json
import shutil
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
MIRROR = "https://repo.msys2.org/mingw/"
TOOLS = "mingw-w64-ucrt-x86_64-android-tools-"

RELINK = """# Rebuilding or relinking adb.exe

adb.exe links libusb (LGPL-2.1-or-later) statically. These materials let you change libusb, or any
other part, and build a new adb.exe. Nothing in Miravryn's license restricts you from doing so, or
from reverse engineering adb.exe to debug your modifications.

Contents
- sources/      MSYS2 source package of android-tools (android-tools source with all vendored
                libraries including libusb, AdbWinApi source, patches and PKGBUILD) and of GCC
                (for libgcc and libstdc++).
- dependencies/ The MSYS2 packages adb.exe was linked against (headers and libraries), and the
                distributed adb binary package.

Steps (the toolchain is the freely available MSYS2 ucrt64 environment, https://www.msys2.org)
1. In the "MSYS2 UCRT64" shell:
     pacman -S --needed base-devel mingw-w64-ucrt-x86_64-{gcc,cmake,ninja,nasm,gtest}
     pacman -U dependencies/mingw-w64-ucrt-x86_64-{abseil-cpp,brotli,fmt,lz4,pcre2,protobuf,zlib,zstd}-*.pkg.tar.zst
2. Unpack sources/mingw-w64-android-tools-*.src.tar.zst and enter the folder.
3. makepkg-mingw --nobuild --skippgpcheck        (unpacks and patches the source)
4. Edit what you like, for example src/android-tools-*/vendor/libusb/.
5. makepkg-mingw --noextract --noprepare         (builds and links)
6. Copy the new adb.exe from pkg/ over the adb.exe in the Miravryn folder.
"""


def fetch(name, expected, downloads):
    path = downloads / name
    if not path.exists():
        folder = "sources/" if name.endswith(".src.tar.zst") else "ucrt64/"
        with urllib.request.urlopen(MIRROR + folder + name, timeout=900) as response:
            path.with_suffix(".tmp").write_bytes(response.read())
        path.with_suffix(".tmp").replace(path)
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise SystemExit(f"checksum mismatch: {name}")
    return path


def members(archive):
    with tarfile.open(archive, "r:zst") as tar:
        for member in tar:
            if member.isfile():
                yield member.name.removeprefix("./"), tar.extractfile(member).read()


def write_licenses(lock, downloads):
    out = REPO / "packaging" / "licenses" / "adb-components"
    if out.exists():
        shutil.rmtree(out)

    def save(component, name, data):
        (out / component).mkdir(parents=True, exist_ok=True)
        (out / component / name).write_bytes(data)

    for archive, info in lock["runtime"].items():
        for name, data in members(downloads / archive):
            if "/share/licenses/" in "/" + name:
                save(info["name"], Path(name).name, data)

    # Libraries compiled into adb.exe itself, and the Windows USB DLLs.
    source = next(n for n in lock["files"] if n.startswith("mingw-w64-android-tools-"))
    inner = dict(members(downloads / source))
    upstream = next(n for n in inner if n.endswith(".tar.xz"))
    wanted = ("adb", "libbase", "core", "libziparchive", "logging", "libusb", "boringssl")
    with tarfile.open(fileobj=io.BytesIO(inner[upstream]), mode="r:xz") as tar:
        for member in tar:
            parts = member.name.split("/")
            if (member.isfile() and len(parts) == 4 and parts[1] == "vendor" and parts[2] in wanted
                    and parts[3].startswith(("LICENSE", "COPYING", "NOTICE"))):
                data = tar.extractfile(member).read()
                save("adb.exe-" + parts[2], parts[3], data)
                if parts[2] == "libusb" and parts[3] == "COPYING":
                    (REPO / "packaging" / "licenses" / "libusb-LGPL-2.1.txt").write_bytes(data)
    zipped = next(n for n in inner if n.endswith("adbwinapi_sources.zip"))
    with zipfile.ZipFile(io.BytesIO(inner[zipped])) as archive:
        for name in archive.namelist():
            if Path(name).name.startswith(("NOTICE", "LICENSE")):
                save("AdbWinApi", name.replace("/", "-"), archive.read(name))


def main(work, runtime):
    lock = json.loads((REPO / "packaging" / "adb-msys2.lock.json").read_text())
    downloads = work / "downloads"
    downloads.mkdir(parents=True, exist_ok=True)
    for name, expected in lock["files"].items():
        fetch(name, expected, downloads)

    runtime.mkdir(parents=True, exist_ok=True)
    listing = []
    for archive, info in lock["runtime"].items():
        remaining = set(info["files"])
        for name, data in members(downloads / archive):
            if name.startswith("ucrt64/bin/") and Path(name).name in remaining:
                (runtime / Path(name).name).write_bytes(data)
                listing.append({"file": Path(name).name, "sha256": hashlib.sha256(data).hexdigest(),
                                "origin": f"MSYS2 {archive.removesuffix('-any.pkg.tar.zst')}",
                                "license": info["license"]})
                remaining.discard(Path(name).name)
        if remaining:
            raise SystemExit(f"{archive} lacks {sorted(remaining)}")
    listing.sort(key=lambda item: item["file"].lower())
    (runtime / "runtime.json").write_text(json.dumps({"version": lock["version"], "files": listing}, indent=1))

    bundle = work / "adb-corresponding-source"
    for folder in ("sources", "dependencies"):
        (bundle / folder).mkdir(parents=True, exist_ok=True)
    for name in lock["files"]:
        folder = "sources" if name.endswith(".src.tar.zst") else "dependencies"
        shutil.copy2(downloads / name, bundle / folder / name)
    (bundle / "RELINK.md").write_text(RELINK, newline="\n")
    (bundle / "SHA256SUMS").write_text(
        "".join(f"{digest}  {name}\n" for name, digest in sorted(lock["files"].items())), newline="\n")
    write_licenses(lock, downloads)
    print(f"runtime files: {len(listing)}; source bundle: {bundle}")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
