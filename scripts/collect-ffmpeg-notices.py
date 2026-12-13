#!/usr/bin/env python
"""Copies the license and notice files of every FFmpeg dependency into the repository.

    python scripts/collect-ffmpeg-notices.py <work-dir>/ffmpeg-corresponding-source

Run after scripts/fetch-ffmpeg-source.sh. Writes packaging/licenses/ffmpeg-components/.
"""
import re
import sys
import tarfile
from pathlib import Path

NOTICE = re.compile(r"(?i)^(licen[sc]es?|copying|copyright|notice|patents|ftl\.txt|gplv2\.txt|authors)([._-].*)?$")
CODE = re.compile(r"(?i)\.(c|h|cc|cpp|hpp|rs|py|sh|java|go|js|m4|am|in|cmake|json|yml|yaml|png|svg)$")


def wanted(parts):
    """Notice files at the top of a component, one checkout level down, or in LICENSES/."""
    name = parts[-1]
    folders = parts[:-1]
    if folders and folders[-1].lower() in ("licenses", "license"):
        return len(folders) <= 2 and not CODE.search(name)
    return len(folders) <= 1 and bool(NOTICE.match(name)) and not CODE.search(name)


def main(source):
    out = Path(__file__).resolve().parent.parent / "packaging" / "licenses" / "ffmpeg-components"
    archives = sorted((source / "dependencies").glob("*.tar.xz")) + sorted(source.glob("ffmpeg-*.tar.xz"))
    index, empty = [], []
    for archive in archives:
        component = archive.name.removesuffix(".tar.xz")
        copied = []
        with tarfile.open(archive) as tar:
            for member in tar:
                parts = [p for p in member.name.split("/") if p not in ("", ".")]
                if not member.isfile() or not parts or ".." in parts or member.size > 200_000:
                    continue
                if parts[-1].lower().startswith("authors") or not wanted(parts):
                    continue
                target = out / component / "-".join(parts)
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(tar.extractfile(member).read())
                copied.append(target.name)
        if copied:
            index.append(f"{component}: {', '.join(sorted(copied))}")
        else:
            empty.append(component)
    out.mkdir(parents=True, exist_ok=True)
    lines = ["License and notice files of FFmpeg and the libraries built into its DLLs.", ""]
    lines += index
    if empty:
        lines += ["", "No separate notice file (see the headers in the corresponding source):"] + empty
    (out / "INDEX.txt").write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"components with notices: {len(index)}; without: {len(empty)}: {' '.join(empty)}")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
