#!/usr/bin/env python3
"""The CopperCraft brand files, all made from the mark and colours of the website.

    python3 apps/coppercraft/assets/brand/brand.py               (macOS: needs swiftc, iconutil and Pillow)
    python3 apps/coppercraft/assets/brand/brand.py --font F.ttf  draw the words again (also needs fontTools)
    python3 apps/coppercraft/assets/brand/brand.py --badge       only the "Designed in" badge

Written here: logo.svg (the tile), logo-mono.svg (black, for paper), wordmark.svg (mark and name),
png/logo-<size>.png (window, splash, Home, Linux and Windows icons), png/name.png (splash and
Home; white, so the app can tint it), Coppercraft.icns and Staging.icns (the blueprint icon of dev
builds on a Mac; scripts/stamp_icon.py adds the date). For sheets:
templates/sheets/logo-mono-256.png. For the README: docs/images/header.svg. The "Designed in" badge:
images/designed-in.svg for the README of any board, and crates/coppercraft-parts/src/badge.txt, its
letters as polygons for the badge parts. The document icons are made by scripts/doctype_icons.py
and splash.jpg by render/splash.py.

The name is Archivo 800 at 112% width, as in the website's header, kept as outlines in wordmark.svg.
Archivo is under the SIL Open Font License: see Archivo-OFL.txt. F.ttf is Archivo[wdth,wght].ttf.
"""
import os, re, shutil, subprocess, sys, tempfile

from PIL import Image

BRAND = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(BRAND, "../../../.."))
sys.path.insert(0, os.path.join(ROOT, "scripts"))
from doctype_icons import BODY, COPPER, CUTS, Renderer  # noqa: E402

BLACK, SILK, GOLD = "#14110f", "#f4f1e8", "#d9ae4c"
SIZES = (16, 24, 32, 48, 64, 128, 168, 256)  # 168 is the splash's, at 2x
WIDTH, HEIGHT = 74, 64  # the mark's own box


def svg(w, h, body, note):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}"><!-- {note} Made by brand.py. -->{body}</svg>\n'


def mark(body=BLACK, cuts=SILK):
    return f'<path fill="{body}" d="{BODY}"/><path fill="{cuts}" d="{CUTS}"/>'


def tile(size=96, margin=0.0, radius=20 / 96, scale=1.0):
    """The mark on its copper tile. `margin` is on each side and `radius` of the tile, both as a part of the
    whole; `scale` makes the mark larger on the tile than the website's."""
    side = size * (1 - 2 * margin)
    k = side / 96 * scale
    x, y = (size - WIDTH * k) / 2, (size - HEIGHT * k) / 2
    m = size * margin
    return (f'<rect x="{m:g}" y="{m:g}" width="{side:g}" height="{side:g}" rx="{side * radius:g}" fill="{COPPER}"/>'
            f'<g transform="translate({x:g} {y:g}) scale({k:g})">{mark()}</g>')


def blueprint(margin, small):
    """The Mac icon of a dev build, 96 by 96: the mark in white and light blue on blueprint paper. Large ones
    leave room under the mark for the date; small ones have no fine lines and a larger mark."""
    side, m, radius = 96 * (1 - 2 * margin), 96 * margin, 185.4 / 824
    grid = "".join(f'<path d="M{p} 0V96M0 {p}H96" stroke="#bfe3ff" stroke-opacity="{0.45 if p % 16 == 0 else 0.2}" '
                   f'stroke-width="{0.45 if p % 16 == 0 else 0.25}"/>' for p in range(4, 96, 4))
    x, y, k = ((96 - WIDTH * 1.14) / 2, (96 - HEIGHT * 1.14) / 2, 1.14) if small else (13.5, 10, 0.93)
    return (f'<defs><linearGradient id="paper" x2="0" y2="1"><stop stop-color="#1f62b5"/><stop offset="1" stop-color="#123f80"/></linearGradient>'
            f'<clipPath id="tile"><rect width="96" height="96" rx="{96 * radius:g}"/></clipPath></defs>'
            f'<g transform="translate({m:g} {m:g}) scale({side / 96:g})"><g clip-path="url(#tile)"><rect width="96" height="96" fill="url(#paper)"/>'
            f'{"" if small else grid}</g><g transform="translate({x:g} {y:g}) scale({k:g})">{mark("#fff", "#7cc8ff")}</g></g>')


def copper(margin, small):
    return tile(margin=margin, radius=185.4 / 824, scale=1.14 if small else 1.0)


def words_path(ttf, words="CopperCraft", weight=800, width=112, spacing=-20):
    """The words as one path, 1000 units to the em, with the baseline at y = 0."""
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    from fontTools.ttLib import TTFont
    from fontTools.varLib.instancer import instantiateVariableFont

    font = instantiateVariableFont(TTFont(ttf), {"wght": weight, "wdth": width})
    glyphs, cmap, k = font.getGlyphSet(), font.getBestCmap(), 1000 / font["head"].unitsPerEm
    pen, x = SVGPathPen(glyphs, ntos=lambda v: f"{v:.0f}"), 0.0
    for c in words:
        g = glyphs[cmap[ord(c)]]
        g.draw(TransformPen(pen, (k, 0, 0, -k, x, 0)))
        x += g.width * k + spacing - (14 if c == "f" else 0)  # the bars of f and t just meet
    return pen.getCommands()


def rings(path, x, y, k):
    """The closed outlines of a path of M, H, V, L, Q and Z, moved and scaled, with curves as short lines."""
    out, at = [], (0.0, 0.0)
    for cmd, nums in re.findall(r"([A-Z])([^A-Z]*)", path):
        v = [float(n) for n in re.findall(r"-?[\d.]+", nums)]
        if cmd == "M":
            out.append([])
        if cmd in "ML":
            to = [(v[i], v[i + 1]) for i in range(0, len(v), 2)]
        elif cmd in "HV":
            to = [(n, at[1]) if cmd == "H" else (at[0], n) for n in v]
        elif cmd == "Q":
            to, a = [], at
            for i in range(0, len(v), 4):
                b, c = (v[i], v[i + 1]), (v[i + 2], v[i + 3])
                to += [tuple((1 - t) ** 2 * p + 2 * t * (1 - t) * q + t * t * r for p, q, r in zip(a, b, c)) for t in (0.25, 0.5, 0.75, 1)]
                a = c
        elif cmd == "Z":
            continue
        else:
            sys.exit(f"brand.py cannot read {cmd} in a path")
        out[-1] += to
        at = to[-1]
    return [[(x + px * k, y + py * k) for px, py in r] for r in out]


def badge(name, made):
    """The badge that says a board was made here: 364 by 88, the gold mark, then two lines as tall as it."""
    lines = [(made, 98.6, 30, 0.019), (name, 97.8, 68.5, 0.037)]
    paths = "".join(f'<path{i} d="{d}" transform="translate({x} {y}) scale({k})"/>' for (d, x, y, k), i in zip(lines, (' id="made"', "")))
    text = (f'<rect width="364" height="88" rx="14" fill="{BLACK}"/><rect x="1.5" y="1.5" width="361" height="85" rx="12.5" fill="none" stroke="{SILK}" stroke-width="3"/>'
            f'<g transform="translate(15 12)">{mark(GOLD, GOLD)}</g><g fill="{SILK}">{paths}</g>')
    with open(os.path.join(ROOT, "images/designed-in.svg"), "w") as out:
        out.write(svg(364, 88, text, "For the README of a board made in CopperCraft."))
    with open(os.path.join(ROOT, "crates/coppercraft-parts/src/badge.txt"), "w") as out:
        out.write("# The letters of the Designed in CopperCraft badge, an outline a line, in hundredths of its units, y down. Made by brand.py.\n")
        for ring in (r for line in lines for r in rings(*line)):
            points = list(dict.fromkeys((round(x * 100), round(y * 100)) for x, y in ring))
            out.write(" ".join(f"{x},{y}" for x, y in points) + "\n")


def main():
    args = sys.argv[1:]
    if args not in ([], ["--badge"]) and (len(args) != 2 or args[0] != "--font"):
        sys.exit(__doc__)
    path = lambda *p: os.path.join(BRAND, *p)
    if len(args) == 2:
        name, made = words_path(args[1]), words_path(args[1], "Designed in", 600, 100, 30)
    else:
        name = re.search(r'id="name" d="([^"]+)"', open(path("wordmark.svg")).read()).group(1)
        made = re.search(r'id="made" d="([^"]+)"', open(os.path.join(ROOT, "images/designed-in.svg")).read()).group(1)
    badge(name, made)
    if args == ["--badge"]:
        return
    xs, ys = [], []
    for cmd, nums in re.findall(r"([A-Z])([^A-Z]*)", name):
        v = [float(n) for n in re.findall(r"-?\d+", nums)]
        xs += v if cmd == "H" else [] if cmd == "V" else v[::2]
        ys += v if cmd == "V" else [] if cmd == "H" else v[1::2]
    x0, y0, w, h = min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys)

    # As in the website's header: 20 px type and a 36 px mark, 12 px apart, both centred.
    k, em = HEIGHT / 36, 20 * HEIGHT / 36 / 1000
    cap = 686 * em  # Archivo's capitals
    word = f'{mark()}<path fill="{BLACK}" id="name" d="{name}" transform="translate({WIDTH + 12 * k - x0 * em:.2f} {(HEIGHT + cap) / 2:.2f}) scale({em:.5f})"/>'
    files = {
        "logo.svg": svg(96, 96, tile(), "The CopperCraft mark on its tile."),
        "logo-mono.svg": svg(WIDTH, HEIGHT, mark("#000", "#000"), "The mark in one colour, for paper."),
        "wordmark.svg": svg(f"{WIDTH + 12 * k + w * em:.1f}", HEIGHT, word, "The mark and the name (Archivo, see Archivo-OFL.txt)."),
    }
    for f, text in files.items():
        with open(path(f), "w") as out:
            out.write(text)

    # The README's header: the mark over the name on copper, 72 from every edge.
    k = 1456 / w
    head = (f'<rect width="1600" height="{72 + 200 + 56 + h * k + 72:.0f}" fill="{COPPER}"/><g transform="translate(66 60) scale(3.5)">{mark()}</g>'
            f'<path fill="{BLACK}" d="{name}" transform="translate({72 - x0 * k:.2f} {328 - y0 * k:.2f}) scale({k:.5f})"/>')
    with open(os.path.join(ROOT, "docs/images/header.svg"), "w") as out:
        out.write(svg(1600, f"{400 + h * k:.0f}", head, "The README's header."))

    os.makedirs(path("png"), exist_ok=True)
    with Renderer() as r:
        def png(text, out, w, h=None):
            r.png(text, out, w, h or w)
            with Image.open(out) as im:
                # One colour and an alpha channel is enough for the white name.
                (im.convert("LA") if out.endswith("name.png") else im.copy()).save(out, optimize=True)

        for s in SIZES:
            # Small icons: a larger mark, so the cuts stay open.
            scale = 1.14 if s <= 32 else 1.0
            png(svg(96, 96, tile(scale=scale), ""), path("png", f"logo-{s}.png"), s)
        # The splash's size at 2x: the app has no mipmaps, so a larger one would get jagged edges.
        png(svg(f"{w:g}", f"{h:g}", f'<path fill="#fff" d="{name}" transform="translate({-x0:g} {-y0:g})"/>', ""), path("png", "name.png"), 660, round(h * 660 / w))
        png(files["logo-mono.svg"], os.path.join(ROOT, "templates/sheets/logo-mono-256.png"), 296, 256)

        # Apple's icon grid: a tile of 824 on 1024 with 185.4 corners, so it sits level with other Dock icons.
        for name, draw in (("Coppercraft", copper), ("Staging", blueprint)):
            iconset = os.path.join(tempfile.mkdtemp(), f"{name}.iconset")
            os.makedirs(iconset)
            for s in (16, 32, 128, 256, 512):
                for k in (1, 2):
                    px = s * k
                    small = px <= 32
                    text = svg(96, 96, draw(1 / 16 if small else 100 / 1024, small), "")
                    png(text, os.path.join(iconset, f"icon_{s}x{s}{'@2x' if k == 2 else ''}.png"), px)
            subprocess.run(["iconutil", "-c", "icns", iconset, "-o", path(f"{name}.icns")], check=True)
            shutil.rmtree(os.path.dirname(iconset))


if __name__ == "__main__":
    main()
