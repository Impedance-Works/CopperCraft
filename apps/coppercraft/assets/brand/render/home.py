#!/usr/bin/env python3
"""What somebody new sees on Home: the CopperCraft board, its lit tracks and the film of its parts dropping in.

    python3 apps/coppercraft/assets/brand/render/home.py [new] [drop]

Writes new.jpg and new-lit.png (`new`), and drop.mjpeg (`drop`), in assets/home; both without a name. The board is the
usb-hub example in blue with our logo where its title was. Needs Blender (made with 5.3 on an M1 Max; the film takes
about ten minutes) and Pillow. home_scene.py lights and renders the meshes that the `studio` example of coppercraft-3d
writes (built with cargo, or the one STUDIO names). The people's own boards look alike but are not rendered here: that
is coppercraft_3d::studio.
"""
import json, os, subprocess, sys, tempfile
from io import BytesIO
from pathlib import Path

from PIL import Image, ImageChops

HERE = Path(__file__).resolve().parent
ROOT, HOME = HERE.parents[4], HERE.parents[1] / "home"
FILM = (1280, 800)


def studio():
    if "STUDIO" in os.environ:
        return os.environ["STUDIO"]
    subprocess.run(["cargo", "build", "-p", "coppercraft-3d", "--example", "studio"], cwd=ROOT, check=True)
    return Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")) / "debug/examples/studio"


def render(tmp, what):
    subprocess.run([os.environ.get("BLENDER", "blender"), "-b", "--factory-startup", "--python-exit-code", "1", "--python",
                    HERE / "home_scene.py", "--", tmp / "hub", HERE.parent / "Archivo-SemiBold.ttf", tmp, what], check=True)


def jpeg(im, quality):
    out = BytesIO()
    im.save(out, "JPEG", quality=quality, optimize=True)
    return out.getvalue()


def new(tmp):
    render(tmp, "new")
    render(tmp, "lit")
    plain, lit = (Image.open(tmp / f"{n}.png").convert("RGB") for n in ("new", "lit"))
    (HOME / "new.jpg").write_bytes(jpeg(plain, 86))
    # What the glow of the tracks added, without the noise between two renders.
    glow = ImageChops.subtract(lit.getchannel("G"), plain.getchannel("G"), offset=-8)
    glow = glow.resize((glow.width // 2, glow.height // 2), Image.Resampling.LANCZOS)
    # The first two pixels say where the chip is (note_chip in src/shell/home/stage.rs).
    for x, part in enumerate(json.loads((tmp / "chip.json").read_text())):
        glow.putpixel((x, 0), round(part * 255))
    glow.save(HOME / "new-lit.png", optimize=True)


def drop(tmp):
    render(tmp, "drop")
    frames = (Image.open(p).convert("RGB").resize(FILM, Image.Resampling.LANCZOS) for p in sorted((tmp / "drop").glob("*.png")))
    (HOME / "drop.mjpeg").write_bytes(b"".join(jpeg(f, 70) for f in frames))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="home-") as made:
        made = Path(made)
        subprocess.run([studio(), ROOT / "examples/usb-hub/design.json", made, "hub", "mesh"], check=True, cwd=made)
        for name in sys.argv[1:] or ["new", "drop"]:
            {"new": new, "drop": drop}[name](made)
