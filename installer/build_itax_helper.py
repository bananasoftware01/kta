#!/usr/bin/env python3
"""Builds the self-contained itax-transform helper bundled in the installer.

The helper embeds Python, lxml and the iTaxViewer XSLT data, so the installed
app can render declaration and notification XML without anything installed on
the user's machine.
"""
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "target" / "release"
WORK = ROOT / "target" / "itax-helper-build"


def main() -> None:
    DIST.mkdir(parents=True, exist_ok=True)
    WORK.mkdir(parents=True, exist_ok=True)
    sep = os.pathsep
    cmd = [
        sys.executable,
        "-m",
        "PyInstaller",
        "--noconfirm",
        "--clean",
        "--onefile",
        "--name",
        "itax-transform",
        "--distpath",
        str(DIST),
        "--workpath",
        str(WORK),
        "--specpath",
        str(WORK),
        "--add-data",
        f"{ROOT / 'assets' / 'itax' / 'data.tar.gz'}{sep}.",
        str(ROOT / "assets" / "itax" / "transform.py"),
    ]
    subprocess.check_call(cmd)
    helper = DIST / ("itax-transform.exe" if os.name == "nt" else "itax-transform")
    if not helper.is_file():
        raise SystemExit(f"helper was not produced: {helper}")
    print(helper)


if __name__ == "__main__":
    main()
