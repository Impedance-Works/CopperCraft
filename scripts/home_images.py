"""Makes the Home page pictures of the example boards. Run through scripts/home-images.sh, which
passes the built `studio` example of coppercraft-3d. It builds each script's board and takes a
studio picture of it, the same way for every board, for apps/coppercraft/assets/home/NAME.png.
A new example needs a line here and one in EXAMPLES in apps/coppercraft/src/shell/home/mod.rs."""
import re, subprocess, sys, tempfile
from pathlib import Path
from PIL import Image

STUDIO, ROOT, ONLY = sys.argv[1], Path(sys.argv[2]), sys.argv[3:]
# (picture name, script). Only our own boards in examples/ belong here.
EXAMPLES = [
    ("led-board", "examples/led-board/design.json"),
    ("usb-led-board", "examples/usb_led_board.json"),
    ("rp2040-min", "examples/rp2040-min/design.json"),
    ("rp2040-hierarchy", "examples/rp2040-hierarchy/design.json"),
    ("usb-4layer", "examples/usb-4layer/design.json"),
    ("usb-hub", "examples/usb-hub/design.json"),
]


def pam(path):
    head, data = path.read_bytes().split(b"ENDHDR\n", 1)
    w, h = (int(re.search(rb"%s (\d+)" % k, head)[1]) for k in (b"WIDTH", b"HEIGHT"))
    return Image.frombytes("RGBA", (w, h), data)


dest = ROOT / "apps/coppercraft/assets/home"
dest.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(prefix="home-images-") as made:
    for name, script in EXAMPLES:
        if ONLY and name not in ONLY:
            continue
        subprocess.run([STUDIO, ROOT / script, made, name], check=True, cwd=made)
        card = pam(Path(made) / f"{name}-card.pam")
        card.save(dest / f"{name}.png", optimize=True)
        print(f"{name} {(dest / f'{name}.png').stat().st_size // 1024} KB")
