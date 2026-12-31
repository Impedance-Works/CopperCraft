"""Checks what is about to be published for installed copies: every address in feed.xml is one that the
download address serves, and names a file in <dist> with that size.

  DOWNLOADS_ADDRESS=https://... check_feed.py <dist> <tag>
"""
import os, re, sys
import xml.etree.ElementTree as ET
from pathlib import Path

SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
# The names that the download address takes from a release.
NAME = re.compile(r"CopperCraft-[\w.-]+\.(?:zip|exe|deb)")
# Copies from earlier releases have a build number below this, and only take a higher one.
FIRST_BUILD = 11


def check(dist, tag, address):
    """What is wrong, a line each."""
    wrong = []
    prefix = f"releases/download/{tag}/github/"

    items = ET.parse(dist / "feed.xml").getroot().findall("channel/item")
    systems = []
    for item in items:
        package = item.find("enclosure")
        url = package.get("url")
        if not url.startswith(f"{address}/"):
            wrong.append(f"feed.xml names {url}, which is not at {address}")
            continue
        path = url.removeprefix(f"{address}/")
        name = path.removeprefix(prefix)
        if not path.startswith(prefix) or not NAME.fullmatch(name):
            wrong.append(f"feed.xml names {path}, which the download address does not serve from this release")
        elif not (dist / name).is_file():
            wrong.append(f"feed.xml names {name}, which is not in {dist}")
        elif str((dist / name).stat().st_size) != package.get("length"):
            wrong.append(f"feed.xml gives another size for {name}")
        needs = (item.findtext(f"{SPARKLE}hardwareRequirements") or "").lower()
        if name.endswith("-macos-arm64.zip") and "arm64" not in re.split(r"[\s,]+", needs):
            wrong.append(f"feed.xml offers {name} to every Mac, and one with an Intel processor cannot start it")
        systems.append(package.get(f"{SPARKLE}os"))
        build = item.findtext(f"{SPARKLE}version")
        if int(build.split(".")[0]) < FIRST_BUILD:
            wrong.append(f"feed.xml has build {build}, which installed copies would not take")
    if sorted(systems) != ["linux", "macos", "windows"]:
        wrong.append(f"feed.xml must name one package for each system, and names {sorted(systems)}")

    return wrong


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    problems = check(Path(sys.argv[1]), sys.argv[2], os.environ["DOWNLOADS_ADDRESS"])
    sys.exit("\n".join(f"::error::{line}" for line in problems) if problems else None)
