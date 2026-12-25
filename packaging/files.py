#!/usr/bin/env python3
"""Make SortWiz-Setup.ewz and SHA256SUMS, and check that a release is complete.

    python3 packaging/files.py <folder with the files> --ewiz <ExeWiz command>
"""

import argparse
import hashlib
import json
import shutil
import subprocess
import tempfile
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# The archive of each platform, and what opens in it.
SOURCES = {
    "linux-x64": ("sortwiz-linux-x64.tar.gz", "sortwiz"),
    "linux-arm64": ("sortwiz-linux-arm64.tar.gz", "sortwiz"),
    "macos-arm64": ("sortwiz-macos-apple-silicon.tar.gz", "SortWiz.app"),
    "macos-x64": ("sortwiz-macos-intel.tar.gz", "SortWiz.app"),
    "windows-x64": ("sortwiz-windows-x64.zip", "sortwiz.exe"),
    "windows-arm64": ("sortwiz-windows-arm64.zip", "sortwiz.exe"),
}
PACKAGE = "SortWiz-Setup.ewz"
LIST = "SHA256SUMS"
BUILT = {archive for archive, _ in SOURCES.values()} | {
    "sortwiz-macos-universal.dmg",
    "sortwiz-windows-x64-setup.exe",
    "sortwiz-windows-arm64-setup.exe",
    *(
        f"sortwiz-linux-{kind}.{ending}"
        for kind in ("x64", "arm64")
        for ending in ("AppImage", "AppImage.zsync", "deb", "rpm")
    ),
}
SCRIPTS = {"install.sh", "install.ps1"}


def pack(folder, ewiz, version):
    with tempfile.TemporaryDirectory(prefix="sortwiz-ewz-") as stage:
        stage = Path(stage)
        sources = []
        for target, (archive, entry) in SOURCES.items():
            root = stage / target
            root.mkdir()
            tool = ["unzip", "-q", "-d", root] if archive.endswith(".zip") else ["tar", "-C", root, "-xzf"]
            subprocess.run([*tool, folder / archive], check=True)
            sources.append({"target": target, "root": target, "entry": entry})
        recipe = stage / "recipe.json"
        recipe.write_text(json.dumps({
            "id": "com.batchrouter.sortwiz",
            "name": "SortWiz",
            "version": version,
            "mode": "install",
            "sources": sources,
        }), encoding="utf-8")
        subprocess.run([ewiz, "pack", recipe, "--output", folder / PACKAGE, "--test"], check=True)


def check(folder, version, root=ROOT):
    """What is missing from the release or its documents, and what is too much."""
    found = {path.name for path in folder.iterdir()}
    wanted = BUILT | SCRIPTS | {PACKAGE, LIST}
    problems = [f"{name} is missing" for name in sorted(wanted - found)]
    problems += [f"{name} does not belong here" for name in sorted(found - wanted)]
    problems += [f"{name} is empty" for name in sorted(wanted & found) if not (folder / name).stat().st_size]
    for guide in ("README.md", f"docs/releases/{version}.md"):
        path = root / guide
        text = path.read_text(encoding="utf-8") if path.is_file() else ""
        # Update tools find the .zsync files by themselves.
        names = {name for name in wanted if not name.endswith(".zsync")}
        problems += [f"{guide} has no link to {name}" for name in sorted(names) if f"/{name})" not in text and f"/{name} " not in text]
    return problems


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--ewiz", required=True)
    args = parser.parse_args()
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    pack(args.folder, args.ewiz, version)
    for name in SCRIPTS:
        shutil.copyfile(ROOT / name, args.folder / name)
    names = sorted(path.name for path in args.folder.iterdir() if path.name != LIST)
    lines = []
    for name in names:
        with (args.folder / name).open("rb") as file:
            lines.append(f"{hashlib.file_digest(file, 'sha256').hexdigest()}  {name}\n")
    (args.folder / LIST).write_text("".join(lines), encoding="ascii", newline="\n")
    if problems := check(args.folder, version):
        parser.exit(1, "\n".join(problems) + "\n")
    print(f"{len(names)} files of SortWiz {version} are complete.")


if __name__ == "__main__":
    main()
