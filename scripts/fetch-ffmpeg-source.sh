#!/usr/bin/env bash
# Collects the corresponding source of the FFmpeg DLLs that Miravryn distributes: the exact
# BtbN/FFmpeg-Builds win64 lgpl-shared 8.1 release identified below, its build scripts and
# patches, FFmpeg itself and every dependency those scripts pin for that variant.
#
#   bash scripts/fetch-ffmpeg-source.sh <work-dir> list      # enabled components only
#   bash scripts/fetch-ffmpeg-source.sh <work-dir> fetch     # download and archive them
#
# Needs bash, git, tar, xz, python and cargo (librsvg vendors its crates).
set -euo pipefail

BUILDS_REPO=https://github.com/BtbN/FFmpeg-Builds.git
BUILDS_TAG=autobuild-2026-12-08-12-40
BUILDS_COMMIT=451e14d68f79
FFMPEG_REPO=https://github.com/FFmpeg/FFmpeg.git
FFMPEG_COMMIT=b017be31ff

[[ $# -eq 2 && ( $2 == list || $2 == fetch ) ]] || { echo "usage: $0 <work-dir> list|fetch" >&2; exit 2; }
mkdir -p "$1"
WORK=$(cd "$1" && pwd)
MODE=$2
BTBN=$WORK/btbn
OUT=$WORK/ffmpeg-corresponding-source
[[ -d $BTBN ]] || git clone -q -c advice.detachedHead=false --depth 1 --branch "$BUILDS_TAG" "$BUILDS_REPO" "$BTBN"
[[ $(git -C "$BTBN" rev-parse HEAD) == "$BUILDS_COMMIT"* ]] || { echo "unexpected FFmpeg-Builds commit" >&2; exit 1; }

# The helpers BtbN's build image puts on PATH.
mkdir -p "$WORK/bin"
cp "$BTBN/images/base/git-mini-clone.sh" "$WORK/bin/git-mini-clone"
# BtbN's retry helper stops each attempt after four minutes, too short for full histories.
printf '#!/bin/sh\nfor i in 1 2 3; do timeout 1800 "$@" && exit 0; sleep 10; done\nexit 1\n' > "$WORK/bin/retry-tool"
chmod +x "$WORK/bin/"*

# Source-only stand-ins for tools the pins call but that are not needed to obtain source:
# autoreconf/libtoolize only regenerate build files; svn and meson are emulated over HTTP/git.
for tool in autoreconf libtoolize; do
    printf '#!/bin/sh\nexit 0\n' > "$WORK/bin/$tool"
done
cat > "$WORK/bin/svn" <<'SVN'
#!/usr/bin/env python
"""svn checkout '<repo>/trunk/x@REV' <dir>, read through SourceForge's WebDAV revision view."""
import os, re, sys, urllib.parse, urllib.request
assert sys.argv[1] == "checkout"
url, rev = sys.argv[2].rsplit("@", 1)
root, path = url.split("/svn/", 1)
def get(u):
    with urllib.request.urlopen(u, timeout=60) as r:
        return r.read()
def walk(u, out):
    os.makedirs(out, exist_ok=True)
    for href in re.findall(r'<li><a href="([^"]+)">', get(u).decode("utf-8", "replace")):
        if href == "../" or "://" in href:
            continue
        name = urllib.parse.unquote(href.rstrip("/"))
        assert name not in ("", ".", "..") and "/" not in name and "\\" not in name, href
        if href.endswith("/"):
            walk(u + href, os.path.join(out, name))
        else:
            with open(os.path.join(out, name), "wb") as f:
                f.write(get(u + href))
walk(f"{root}/svn/!svn/bc/{rev}/{path}/", sys.argv[3])
SVN
cat > "$WORK/bin/meson" <<'MESON'
#!/usr/bin/env python
"""meson subprojects download <name>, from subprojects/<name>.wrap."""
import configparser, os, subprocess, sys, urllib.request
assert sys.argv[1:3] == ["subprojects", "download"]
name = sys.argv[3]
wrap = configparser.ConfigParser(interpolation=None)
assert wrap.read(f"subprojects/{name}.wrap"), "missing wrap"
if wrap.has_section("wrap-git"):
    info = wrap["wrap-git"]
    dest = os.path.join("subprojects", info.get("directory", name))
    subprocess.run(["git-mini-clone", info["url"], info["revision"], dest], check=True)
else:
    info = wrap["wrap-file"]
    os.makedirs("subprojects/packagecache", exist_ok=True)
    urllib.request.urlretrieve(info["source_url"], os.path.join("subprojects/packagecache", info["source_filename"]))
MESON
chmod +x "$WORK/bin/"*
export PATH="$WORK/bin:$PATH:$HOME/.cargo/bin" GIT_TERMINAL_PROMPT=0
export GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=core.autocrlf GIT_CONFIG_VALUE_0=false \
    GIT_CONFIG_KEY_1=core.longpaths GIT_CONFIG_VALUE_1=true
# Faster official mirrors of two slow hosts; the pinned commits identify the content.
export GIT_CONFIG_COUNT=4 \
    GIT_CONFIG_KEY_2=url.https://github.com/mingw-w64/mingw-w64.git.insteadOf \
    GIT_CONFIG_VALUE_2=https://git.code.sf.net/p/mingw-w64/mingw-w64.git \
    GIT_CONFIG_KEY_3=url.https://git.savannah.gnu.org/git/libiconv.git.insteadOf \
    GIT_CONFIG_VALUE_3=git://git.git.savannah.gnu.org/libiconv.git

# Prints the download commands of one build script, or nothing when the variant disables it.
stage_commands() {
    (
        set +euo pipefail
        cd "$BTBN"
        TARGET=win64 VARIANT=lgpl-shared ADDINS_STR=8.1
        source util/vars.sh "$TARGET" "$VARIANT" 8.1 >/dev/null 2>&1
        for addin in "${ADDINS[@]}"; do source "addins/$addin.sh"; done
        source "variants/$TARGET-$VARIANT.sh"
        SELF=$1
        STAGENAME=$(basename "$1" .sh)
        source util/dl_functions.sh
        source "$1"
        ffbuild_enabled || exit 0
        ffbuild_dockerdl
    )
}

# Clones every dependency listed in a Chromium-style DEPS file in the current directory.
sync_deps() {
    python - <<'PY' | tr -d '\r' | while read -r dir url revision; do git-mini-clone "$url" "$revision" "$dir"; done
scope = {}
scope["Var"] = lambda name: scope["vars"][name]
exec(open("DEPS", encoding="utf-8").read(), scope)
for directory, pin in scope["deps"].items():
    url, revision = pin.rsplit("@", 1)
    print(directory, url, revision, sep=" ")
PY
    [[ -f third_party/glslang/CMakeLists.txt && -f third_party/spirv-tools/CMakeLists.txt ]]
}

mkdir -p "$OUT/dependencies"
: > "$OUT/COMPONENTS.txt"
failed=()
while IFS= read -r script; do
    commands=$(stage_commands "$script") || true
    [[ -n $commands ]] || continue
    name=$(basename "$script" .sh)
    {
        echo "[$name]"
        sed 's/^/    /' <<<"$commands"
    } >> "$OUT/COMPONENTS.txt"
    [[ $MODE == fetch ]] || continue
    archive=$OUT/dependencies/$name.tar.xz
    [[ -s $archive ]] && continue
    echo "fetching $name"
    tree=$WORK/tree/$name
    rm -rf "$tree"
    mkdir -p "$tree"
    # Full clones are only needed to reach the pinned commit: skip blobs of the other ones.
    commands=${commands//git clone \'/git clone --filter=blob:none --no-checkout \'}
    # shaderc's pin ends in "git-sync-deps || exit 0", which hides a failure and would leave
    # out glslang and SPIRV-Tools. Fetch the revisions in its DEPS file explicitly instead.
    commands=${commands//'./utils/git-sync-deps || exit 0'/sync_deps}
    if (cd "$tree" && set -e && eval "set -e; $commands") > "$WORK/$name.log" 2>&1; then
        tar --exclude=.git --exclude=.svn -C "$tree" -cf - . | xz -T0 -4 > "$archive.tmp"
        mv "$archive.tmp" "$archive"
        rm -rf "$tree" "$WORK/$name.log"
    else
        failed+=("$name")
    fi
done < <(cd "$BTBN" && find scripts.d -name '*.sh' | LC_ALL=C sort)

if [[ $MODE == fetch ]]; then
    if [[ ! -s $OUT/ffmpeg-$FFMPEG_COMMIT.tar.xz ]]; then
        echo "fetching FFmpeg $FFMPEG_COMMIT"
        rm -rf "$WORK/tree/ffmpeg"
        git init -q "$WORK/tree/ffmpeg"
        git -C "$WORK/tree/ffmpeg" fetch -q --filter=blob:none "$FFMPEG_REPO" release/8.1
        git -C "$WORK/tree/ffmpeg" -c core.autocrlf=false archive --format=tar \
            --prefix="ffmpeg-$FFMPEG_COMMIT/" "$FFMPEG_COMMIT" | xz -T0 -6 > "$OUT/ffmpeg-$FFMPEG_COMMIT.tar.xz.tmp"
        mv "$OUT/ffmpeg-$FFMPEG_COMMIT.tar.xz.tmp" "$OUT/ffmpeg-$FFMPEG_COMMIT.tar.xz"
        rm -rf "$WORK/tree/ffmpeg"
    fi
    git -C "$BTBN" -c core.autocrlf=false archive --format=tar --prefix=FFmpeg-Builds/ HEAD |
        xz -T0 -6 > "$OUT/FFmpeg-Builds-$BUILDS_COMMIT.tar.xz"
fi

echo "components: $(grep -c '^\[' "$OUT/COMPONENTS.txt")"
if ((${#failed[@]})); then
    echo "FAILED: ${failed[*]}" >&2
    exit 1
fi
