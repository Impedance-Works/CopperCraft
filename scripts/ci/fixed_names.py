"""Copies each package of a release to a name without the version, so that
https://github.com/Impedance-Works/CopperCraft/releases/latest/download/<name> is always the newest one.

  fixed_names.py <dist> <version>

The names with the version stay: installed copies and the apt repository download those. Count both for the
number of downloads. The website and the README link to the names in NAMES.
"""
import shutil, sys
from pathlib import Path

NAMES = ["CopperCraft-linux-amd64.deb", "CopperCraft-linux-x86_64.AppImage", "CopperCraft-macos-universal.zip", "CopperCraft-windows-x64-Setup.exe"]


def copy(dist, version):
    for name in NAMES:
        made = dist / name.replace("CopperCraft-", f"CopperCraft-{version}-", 1)
        if not made.is_file():
            sys.exit(f"{made} is missing, and links to {name} would stop working")
        shutil.copyfile(made, dist / name)


if __name__ == "__main__":
    copy(Path(sys.argv[1]), sys.argv[2])
