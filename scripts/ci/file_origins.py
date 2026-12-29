"""Fails when a board, schematic, library, footprint, 3D model, font or picture in git has no row in
docs/file-origins.md, which says where each one comes from and under which licence.

  file_origins.py     (git add new files first)

A row that matches nothing is no failure: the public copy of this repository leaves some folders out.
"""
import re, subprocess, sys
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[2]
TABLE = "docs/file-origins.md"
KINDS = set("""
png jpg jpeg gif webp avif bmp tif tiff svg ico icns psd ai eps mjpeg mp4 webm mov
ttf otf ttc woff woff2
step stp stpz iges igs wrl stl obj 3mf glb gltf fbx blend f3d sldprt
schdoc pcbdoc schlib pcblib intlib schdot pcbdot prjpcb brd sch lbr lib olb dra psm dsn epro epru
kicad_pcb kicad_sch kicad_sym kicad_mod kicad_pro kicad_wks
gbr gbl gtl gko drl zip 7z pdf
""".split())
SCRIPTS = ("examples/", "bench/specs/")  # boards written as JSON scripts
HINT = ("where it comes from", "its licence")
# Older files nobody could trace. Do not add to these: a file of unknown origin can't go in.
UNKNOWN = {"images/stitch.webp", "crates/coppercraft-engine/tests/saved/joins-0.1.3.ccpcb", "crates/coppercraft-engine/tests/saved/joins-before-split-values.ccpcb"}


def needs_row(path):
    kind = PurePosixPath(path).suffix.lower().lstrip(".")
    return kind in KINDS or len(kind) > 3 and kind.startswith("cc") or kind == "json" and path.startswith(SCRIPTS)


def rows(text):
    """The path, origin and licence of each row. A path that ends in / is a folder and all in it."""
    return [tuple(cell.strip() for cell in row) for row in re.findall(r"^\|\s*`([^`]+)`\s*\|([^|\n]*)\|([^|\n]*)\|\s*$", text, re.M)]


def problems(files, text):
    table, out = rows(text), []
    for path, *cells in table:
        if any(cell.lower() in ("", *HINT) for cell in cells):
            out.append(f"{TABLE}: the row of `{path}` must say where it comes from and its licence")
        elif "unknown" in (cell.lower() for cell in cells) and path not in UNKNOWN:
            out.append(f"{TABLE}: `{path}` can't go in while its origin or licence is unknown. Find out, or leave the file out")
    listed = {path for path, *_ in table}
    for file in sorted(filter(needs_row, files)):
        if file not in listed and not any(path.endswith("/") and file.startswith(path) for path in listed):
            out.append(f"{file} has no origin. Add this line to the table in {TABLE}, with the last two cells filled in:\n| `{file}` | {HINT[0]} | {HINT[1]} |")
    return out


def tracked(root):
    return subprocess.run(["git", "-C", root, "ls-files", "-z"], check=True, capture_output=True, text=True).stdout.split("\0")[:-1]


def check(root):
    return problems(tracked(root), (root / TABLE).read_text(encoding="utf-8"))


if __name__ == "__main__":
    if found := check(ROOT):
        sys.exit("\n\n".join(found))
    print("Every board, part, model, font and picture says where it comes from.")
