"""The betas of staging, for .github/workflows/beta.yml. Uses git and gh, and GH_TOKEN.

  betas.py start                     starts a beta if staging has moved since the last one
  betas.py publish <dist> <tag> <commit>
                                     publishes the files as a dated prerelease, offers it to installed copies on
                                     the beta channel, and removes all but the newest ten betas

Installed copies find the newest beta in the files of the prerelease updates-staging, whose addresses name the
dated release that holds the packages.
"""
import json, re, subprocess, sys
import xml.etree.ElementTree as ET
from pathlib import Path

SPARKLE = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
BETA = re.compile(r"v\d{4}\.\d{2}\.\d{2}\.(\d+)-beta")
POINTER = "updates-staging"
KEEP = 10
# The feed last: it is what Mac and Windows copies act on.
FILES = ("InRelease", "Packages", "feed.xml")


def run(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def moved(tip, refs):
    """Whether no beta is tagged on this commit. `refs` is what git ls-remote says about the tags."""
    tagged = (line.split("\t") for line in refs.splitlines())
    return tip not in {commit for commit, ref in tagged if BETA.fullmatch(ref.removeprefix("refs/tags/"))}


def expired(releases):
    """The betas beyond the newest ten. Releases, drafts and the pointer are never among them."""
    betas = [r["tagName"] for r in releases if r["isPrerelease"] and not r["isDraft"] and BETA.fullmatch(r["tagName"])]
    return sorted(betas, key=lambda tag: int(BETA.fullmatch(tag)[1]), reverse=True)[KEEP:]


def number(feed):
    """The highest build in a feed."""
    found = ET.fromstring(feed).iter(f"{SPARKLE}version")
    return max(tuple(map(int, version.text.split("."))) for version in found)


def releases(call):
    return json.loads(call("gh", "release", "list", "--limit", "1000", "--json", "tagName,isDraft,isPrerelease"))


def start(call=run):
    tip = call("git", "ls-remote", "origin", "refs/heads/staging").split("\t")[0]
    if not moved(tip, call("git", "ls-remote", "--tags", "origin")):
        return print("No beta: the newest commit of staging has one already.")
    call("gh", "workflow", "run", "beta.yml", "--ref", "staging")
    print(f"Started a beta of staging at {tip[:9]}.")


def publish(dist, tag, commit, call=run):
    there = {r["tagName"] for r in releases(call) if not r["isDraft"]}
    if tag not in there:
        call("gh", "release", "create", tag, *sorted(map(str, dist.iterdir())), "--target", commit, "--prerelease", "--latest=false",
             "--title", f"CopperCraft beta {tag[1:-len('-beta')]}", "--notes", "A beta of CopperCraft, built from the staging branch.")
    if POINTER not in there:
        call("gh", "release", "create", POINTER, "--target", commit, "--prerelease", "--latest=false", "--title", "Newest beta",
             "--notes", "Where installed copies on the beta channel look for updates. The packages are in the dated betas.")
    assets = json.loads(call("gh", "release", "view", POINTER, "--json", "assets"))["assets"]
    offered = "feed.xml" in [a["name"] for a in assets] and call("gh", "release", "download", POINTER, "--pattern", "feed.xml", "--output", "-")
    if offered and number(offered.encode()) >= number((dist / "feed.xml").read_bytes()):
        print("The beta channel already offers this build or a newer one.")
    else:
        for name in FILES:
            if (dist / name).is_file():
                call("gh", "release", "upload", POINTER, str(dist / name), "--clobber")
    for old in expired(releases(call)):
        call("gh", "release", "delete", old, "--cleanup-tag", "--yes")


if __name__ == "__main__":
    if sys.argv[1:] == ["start"]:
        start()
    elif len(sys.argv) == 5 and sys.argv[1] == "publish":
        publish(Path(sys.argv[2]), *sys.argv[3:])
    else:
        sys.exit(__doc__)
