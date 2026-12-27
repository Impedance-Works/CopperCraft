"""Write the feed for one build: an entry for each package, which scripts/ci/sign_feed.sh signs.

Sparkle takes the entry for macos; the other apps look for their own sparkle:os."""

import argparse
from datetime import datetime, timezone
from email.utils import format_datetime
from pathlib import Path
import plistlib
import xml.etree.ElementTree as ET

SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
SYSTEMS = {".zip": "macos", ".exe": "windows", ".deb": "linux"}
ET.register_namespace("sparkle", SPARKLE)

parser = argparse.ArgumentParser()
parser.add_argument("plist", type=Path)
parser.add_argument("folder", help="address the packages are downloaded from")
parser.add_argument("output", type=Path)
parser.add_argument("packages", nargs="+", metavar="package=signature")
args = parser.parse_args()

with args.plist.open("rb") as plist:
    bundle = plistlib.load(plist)

rss = ET.Element("rss", version="2.0")
channel = ET.SubElement(rss, "channel")
ET.SubElement(channel, "title").text = bundle["CFBundleDisplayName"]
ET.SubElement(channel, f"{{{SPARKLE}}}bundleIdentifier").text = bundle["CFBundleIdentifier"]
for package in args.packages:
    name, signature = package.split("=", 1)
    path = Path(name)
    system = SYSTEMS[path.suffix]
    item = ET.SubElement(channel, "item")
    ET.SubElement(item, "title").text = f"{bundle['CFBundleDisplayName']} {bundle['CopperCraftBuildVersion']}"
    ET.SubElement(item, f"{{{SPARKLE}}}version").text = bundle["CFBundleVersion"]
    ET.SubElement(item, f"{{{SPARKLE}}}shortVersionString").text = bundle["CFBundleShortVersionString"]
    if system == "macos":
        ET.SubElement(item, f"{{{SPARKLE}}}minimumSystemVersion").text = bundle["LSMinimumSystemVersion"]
        if path.name.endswith("-macos-arm64.zip"):  # a Mac with an Intel processor is not offered this one
            ET.SubElement(item, f"{{{SPARKLE}}}hardwareRequirements").text = "arm64"
    ET.SubElement(item, "pubDate").text = format_datetime(datetime.now(timezone.utc))
    ET.SubElement(
        item, "enclosure",
        {
            "url": f"{args.folder}/{path.name}",
            f"{{{SPARKLE}}}os": system,
            f"{{{SPARKLE}}}edSignature": signature,
            "length": str(path.stat().st_size),
            "type": "application/octet-stream",
        },
    )
ET.indent(rss)
ET.ElementTree(rss).write(args.output, encoding="utf-8", xml_declaration=True)
