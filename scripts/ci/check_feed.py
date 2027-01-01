"""Checks what is about to be published for installed copies: every address in feed.xml and in Packages is one
that the download address serves, and names a file in <dist> with that size.

  DOWNLOADS_ADDRESS=https://... check_feed.py <dist> <tag> [release]

With `release`, the apt list must be there and name this version's Linux package: Linux copies are
offered nothing from a release without one.
"""
import hashlib, os, re, sys
import xml.etree.ElementTree as ET
from pathlib import Path

SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
# The names that the download address takes from a release.
NAME = re.compile(r"CopperCraft-[\w.-]+\.(?:zip|exe|deb)")
# Copies from earlier releases have a build number below this, and only take a higher one.
FIRST_BUILD = 11


def check(dist, tag, address, release=False):
    """What is wrong, a line each."""
    wrong = []
    prefix = f"releases/download/{tag}/github/"

    def file_at(path, size, where):
        name = path.removeprefix(prefix)
        if not path.startswith(prefix) or not NAME.fullmatch(name):
            wrong.append(f"{where} names {path}, which the download address does not serve from this release")
        elif not (dist / name).is_file():
            wrong.append(f"{where} names {name}, which is not in {dist}")
        elif str((dist / name).stat().st_size) != size:
            wrong.append(f"{where} gives another size for {name}")
        else:
            return dist / name

    items = ET.parse(dist / "feed.xml").getroot().findall("channel/item")
    systems = []
    for item in items:
        package = item.find("enclosure")
        url = package.get("url")
        if not url.startswith(f"{address}/"):
            wrong.append(f"feed.xml names {url}, which is not at {address}")
            continue
        path = url.removeprefix(f"{address}/")
        file_at(path, package.get("length"), "feed.xml")
        needs = (item.findtext(f"{SPARKLE}hardwareRequirements") or "").lower()
        if path.endswith("-macos-arm64.zip") and "arm64" not in re.split(r"[\s,]+", needs):
            wrong.append(f"feed.xml offers {path} to every Mac, and one with an Intel processor cannot start it")
        systems.append(package.get(f"{SPARKLE}os"))
        build = item.findtext(f"{SPARKLE}version")
        if int(build.split(".")[0]) < FIRST_BUILD:
            wrong.append(f"feed.xml has build {build}, which installed copies would not take")
    if sorted(systems) != ["linux", "macos", "windows"]:
        wrong.append(f"feed.xml must name one package for each system, and names {sorted(systems)}")

    lists = [name for name in ("Packages", "InRelease") if (dist / name).is_file()]
    if len(lists) == 1:
        wrong.append(f"apt needs both Packages and InRelease, and only {lists[0]} is there")
    if release and not lists:
        wrong.append("there is no apt list, so Linux copies would not be offered this release: is the secret DOWNLOADS_APT_SIGNING_KEY set?")
    if "Packages" in lists:
        fields = dict(re.findall(r"^(Filename|Size|SHA256): (.+)$", (dist / "Packages").read_text(), re.M))
        deb = file_at(fields.get("Filename", ""), fields.get("Size"), "Packages")
        ours = f"CopperCraft-{tag.removeprefix('v')}-linux-amd64.deb"
        if release and deb and deb.name != ours:
            wrong.append(f"Packages names {deb.name}, not {ours}")
        if deb and hashlib.sha256(deb.read_bytes()).hexdigest() != fields.get("SHA256"):
            wrong.append(f"Packages gives another checksum for {deb.name}")
        listed = f" {hashlib.sha256((dist / 'Packages').read_bytes()).hexdigest()} "
        if "InRelease" in lists and listed not in (dist / "InRelease").read_text():
            wrong.append("InRelease signs another Packages")
    return wrong


if __name__ == "__main__":
    if len(sys.argv) < 3 or sys.argv[3:] not in ([], ["release"]):
        sys.exit(__doc__)
    problems = check(Path(sys.argv[1]), sys.argv[2], os.environ["DOWNLOADS_ADDRESS"], bool(sys.argv[3:]))
    sys.exit("\n".join(f"::error::{line}" for line in problems) if problems else None)
