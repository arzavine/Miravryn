#!/usr/bin/env bash
# Collects the source of the ADB binaries that Miravryn distributes (Android SDK
# platform-tools 35.0.2): adb, the Windows USB DLLs and the libraries linked into adb,
# including libusb (LGPL-2.1), each at AOSP's tag for that release.
#
#   bash scripts/fetch-adb-source.sh <work-dir>
set -euo pipefail

TAG=platform-tools-35.0.2
[[ $# -eq 1 ]] || { echo "usage: $0 <work-dir>" >&2; exit 2; }
mkdir -p "$1"
WORK=$(cd "$1" && pwd)
OUT=$WORK/adb-corresponding-source
mkdir -p "$OUT"
export GIT_TERMINAL_PROMPT=0

repositories=(
    platform/packages/modules/adb
    platform/external/libusb
    platform/development
    platform/system/libbase
    platform/system/core
    platform/system/logging
    platform/system/libziparchive
    platform/system/incremental_delivery
    platform/external/boringssl
    platform/external/brotli
    platform/external/lz4
    platform/external/zstd
    platform/external/protobuf
    platform/external/fmtlib
    platform/external/mdnsresponder
    platform/external/openscreen
    platform/external/zlib
    platform/external/googletest
)

: > "$OUT/COMPONENTS.txt"
failed=()
for repo in "${repositories[@]}"; do
    name=${repo#platform/}
    name=${name//\//-}
    archive=$OUT/$name.tar.gz
    url=https://android.googlesource.com/$repo
    # The peeled (^{}) line sorts last and names the commit of an annotated tag.
    commit=$(git ls-remote "$url" "refs/tags/$TAG" "refs/tags/$TAG^{}" | tail -1 | cut -f1) || true
    if [[ -z $commit ]]; then
        failed+=("$repo (no tag)")
        continue
    fi
    echo "$name  $url  $TAG  $commit" >> "$OUT/COMPONENTS.txt"
    [[ -s $archive ]] && continue
    echo "fetching $name"
    if [[ $name == development ]]; then
        # Only the Windows USB DLL sources are used; the whole repository is very large.
        curl -fsSL -o "$archive.tmp" "$url/+archive/$commit/host/windows.tar.gz"
        mv "$archive.tmp" "$archive"
        continue
    fi
    clone=$WORK/clone/$name.git
    [[ -d $clone ]] || git init -q --bare "$clone"
    git -C "$clone" fetch -q --depth=1 "$url" "refs/tags/$TAG"
    git -C "$clone" -c core.autocrlf=false archive --format=tar --prefix="$name/" FETCH_HEAD |
        gzip -9 > "$archive.tmp"
    mv "$archive.tmp" "$archive"
done

echo "components: $(wc -l < "$OUT/COMPONENTS.txt")"
if ((${#failed[@]})); then
    printf 'FAILED: %s\n' "${failed[@]}" >&2
    exit 1
fi
