#!/usr/bin/env python3
"""release_page.py VERSION FILE

Writes the text of a release's page on GitHub, from that version's entry in release-notes.toml."""
import re, sys, tomllib
from pathlib import Path

NOTES = Path(__file__).resolve().parents[2] / "apps/coppercraft/release-notes.toml"


def plain(text):
    """One line that Markdown shows as written. Links, @names and #numbers stay live, for credits."""
    parts = re.split(r"(https?://[^\s<>\"`]+)", " ".join(text.split()))
    # The split puts the links at the odd places.
    return "".join(part if i % 2 else re.sub(r"([\\`*_\[\]<>&~|])", r"\\\1", part) for i, part in enumerate(parts))


def page(version, notes=NOTES):
    with open(notes, "rb") as file:
        releases = tomllib.load(file).get("release", [])
    release = next((r for r in releases if r.get("version") == version), {})
    if not release.get("title", "").strip() or not release.get("item"):
        sys.exit(f"::error::{notes.name} has no notes for {version}. Add a [[release]] with version = \"{version}\", "
                 "a title and its items to apps/coppercraft/release-notes.toml, then run this again.")
    topics = {}
    for item in release["item"]:
        topics.setdefault(item["topic"], []).append(f"- **{plain(item['title'])}:** {plain(item['about'])}")
    lines = [f"CopperCraft {version} (alpha) for macOS, Windows and Linux.", "", f"## {plain(release['title'])}"]
    for topic, items in topics.items():
        lines += ["", f"### {plain(topic)}", "", *items]
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    version, out = sys.argv[1:]
    Path(out).write_text(page(version), encoding="utf-8")
