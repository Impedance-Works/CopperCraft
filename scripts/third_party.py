#!/usr/bin/env python3
"""python3 scripts/third_party.py <folder> [target...]

Writes what every installer must carry: LICENSE.txt and COPYRIGHT.txt, which are ours, and
THIRD-PARTY.txt, the licence of each crate, font and other part in the program that is not ours.
Name the targets the program was built for, or leave them out for all. Fails if something in the
program has no licence."""
import html, json, os, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENCE = re.compile(r"(.*[-_.])?(licen[cs]es?|copying|notice|unlicense|copyright|ofl|ufl)([-_. ].*)?", re.I)
# Each crate that names one of these also offers a licence we take instead. The brand licence covers
# SolidCraft's name and artwork, which we do not use, and its third-party list is for its own program.
NOT_TAKEN = re.compile(r"[-_.](gpl|brand)|^third[-_]party", re.I)
TEXT = {"", ".txt", ".md", ".mit", ".apache", ".apache2"}
# For the few crates that ship no licence file: the standard text, from a crate that does.
STANDARD = {"Apache-2.0": "TERMS AND CONDITIONS FOR USE, REPRODUCTION", "BSL-1.0": "Boost Software License - Version 1.0"}
FONT = {".ttf", ".otf", ".ttc", ".woff", ".woff2"}
STYLE = re.compile(r"-(Regular|Light|SemiBold|Bold|Italic|BoldItalic)$")
# A font's licence has its name, as in Hack-Regular.txt, except these.
FONT_LICENCE = {"NotoEmoji-Regular.ttf": "OFL.txt", "Ubuntu-Light.ttf": "UFL.txt"}
# What the Windows installer has from Ubuntu's packages: the C runtime in the program, and the installer itself.
WINDOWS = {"mingw-w64": "mingw-w64-x86-64-dev", "NSIS": "nsis-common"}
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the
following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO
EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
USE OR OTHER DEALINGS IN THE SOFTWARE."""


def crates(metadata):
    """The packages from elsewhere that end up in the app or build it, not what only tests use."""
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    todo = [p["id"] for p in packages.values() if p["name"] == "coppercraft" and p["source"] is None]
    seen = set(todo)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            if dep["pkg"] not in seen and any(k["kind"] != "dev" for k in dep["dep_kinds"]):
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"]))


def licence_files(package):
    """Its own licence files, or those of the nearest folder above it in the same repository."""
    folder = Path(package["manifest_path"]).parent
    own = [Path(at) / name for at, _, names in os.walk(folder) for name in names]
    files = [p for p in own if wanted(p)]
    while not any(p.parent == folder for p in files) and package["source"].startswith("git+") and not (folder / ".git").exists():
        folder = folder.parent
        files += [p for p in folder.iterdir() if p.is_file() and wanted(p)]
    return sorted(files)


def wanted(path):
    return bool(LICENCE.fullmatch(path.name)) and path.suffix.lower() in TEXT and not NOT_TAKEN.search(path.name)


def read(path):
    return path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip("\n")


def notices(packages, extra):
    """The whole of THIRD-PARTY.txt. Each different text is there once, under all that use it."""
    texts, order = {}, []

    def add(user, text):
        key = " ".join(text.split())
        if key not in texts:
            texts[key] = (text, [])
            order.append(key)
        if user not in texts[key][1]:
            texts[key][1].append(user)

    without = []
    for p in packages:
        name = f"{p['name']} {p['version']}"
        found = [t for t in map(read, licence_files(p)) if len(t) > 100]  # some only point at another file
        for text in found:
            add(name, text)
        if not found:
            without.append((name, p))
    for name, p in without:
        offered = re.split(r"\s+OR\s+|\s*/\s*", (p["license"] or "").strip("()"))
        authors = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or f"the {p['name']} authors"
        if "MIT" in offered:
            add(name, f"MIT License\n\nCopyright (c) {authors}\n\n{MIT}")
            continue
        marks = [mark for licence, mark in STANDARD.items() if licence in offered]
        text = next((texts[k][0] for m in marks for k in order if m in k and len(k) < 12000), None)
        if text is None:
            raise SystemExit(f"{name} ({p['license']}) has no licence text. Add it by hand.")
        add(name, text)
    for name, text in extra:
        add(name, text)

    rule = "\n\n" + "=" * 80 + "\n"
    listing = "\n".join(f"{p['name']} {p['version']}  ({p['license']})  {p['repository'] or ''}".rstrip() for p in packages)
    head = ("Other people's work in CopperCraft\n\nCopperCraft is under the GNU General Public License, version 3 or later. "
            "It is built with the\nsoftware and fonts below, which keep their own licences. Thank you to everyone who made them.\n\n"
            + listing + "\n" + "\n".join(name for name, _ in extra))
    return rule.join([head] + ["\n".join(texts[k][1]) + "\n" + "-" * 80 + "\n" + texts[k][0] for k in order]) + "\n"


def fonts(folders):
    """Each font in these folders and its licence, which must be beside it. What only tests use is not in the program."""
    found = {}
    for folder in folders:
        for font in sorted(p for p in folder.rglob("*") if p.suffix.lower() in FONT):
            if {"tests", "examples", "benches"} & set(font.relative_to(folder).parts):
                continue
            beside = [font.with_name(FONT_LICENCE[font.name])] if font.name in FONT_LICENCE else sorted(font.parent.glob(font.stem.rsplit("-", 1)[0] + "-*.txt"))
            if not beside or not beside[0].is_file():
                raise SystemExit(f"{font.name} has no licence beside it")
            for text in map(read, beside):
                found[f"The {STYLE.sub('', font.stem)} font", text] = None
    return list(found)


def plain(page):
    """The text of an HTML page."""
    return re.sub(r"\n\s*\n\s*", "\n\n", html.unescape(re.sub(r"<(style|head)\b.*?</\1>|<[^>]+>", "", page, flags=re.S))).strip()


def extras(packages, targets):
    """What is in the installers and is not a crate."""
    rust = Path(subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout.strip())
    folders = [ROOT / "crates", ROOT / "apps"] + [Path(p["manifest_path"]).parent for p in packages]
    found = fonts(folders) + [("The Rust standard library", plain(read(rust / "share/doc/rust/COPYRIGHT-library.html")))]
    if any("windows" in t for t in targets):
        found += [(name, read(Path("/usr/share/doc", package, "copyright"))) for name, package in WINDOWS.items()]
    if os.environ.get("SPARKLE_DIR"):  # the updater in the packaged Mac app
        found.append(("Sparkle", read(Path(os.environ["SPARKLE_DIR"]) / "LICENSE")))
    return found


def main(folder, *targets):
    command = ["cargo", "metadata", "--locked", "--format-version", "1"]
    for target in targets:
        command += ["--filter-platform", target]
    packages = crates(json.loads(subprocess.run(command, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout))
    if not packages:
        raise SystemExit("cargo named no dependencies")
    folder = Path(folder)
    folder.mkdir(parents=True, exist_ok=True)
    # GitHub does not recognise the GPL when a file beside LICENSE is called COPYRIGHT, so ours is NOTICE.
    for name, ours in ("LICENSE", "LICENSE"), ("COPYRIGHT", "NOTICE"):
        (folder / f"{name}.txt").write_bytes((ROOT / ours).read_bytes())
    (folder / "THIRD-PARTY.txt").write_text(notices(packages, extras(packages, targets)), encoding="utf-8")
    print(f"licences of {len(packages)} crates written to {folder}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    main(*sys.argv[1:])
