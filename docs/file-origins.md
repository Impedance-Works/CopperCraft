# Where our files come from

Every board, schematic, library, footprint, 3D model, font and picture in this repository has a row here, so anyone can see who made it and what they may do with it. A check fails when one is missing.

**Adding a file?** Add a row in the same change: the path, where the file comes from (with a link if someone else made it), and its licence. A path that ends in `/` covers everything in that folder. If you add someone else's file to a folder of ours, give it a row of its own. If you don't know where a file comes from, leave it out.

To check: `git add` your files, then run `python3 scripts/ci/file_origins.py`.

"Ours" means made for CopperCraft, under the same licence as the program. The name and the logo have [their own rules](../TRADEMARKS.md).

| File or folder | Where it comes from | Licence |
|---|---|---|
| `apps/coppercraft/assets/brand/` | Ours, drawn by `brand.py` and `render/` in it | GPL-3.0-or-later |
| `apps/coppercraft/assets/brand/Archivo-SemiBold.ttf` | [Archivo](https://github.com/Omnibus-Type/Archivo) by The Archivo Project Authors | OFL-1.1, in `Archivo-OFL.txt` beside it |
| `apps/coppercraft/assets/doctypes/` | Ours, drawn by `scripts/doctype_icons.py` | GPL-3.0-or-later |
| `apps/coppercraft/assets/home/` | Ours, pictures of the boards in `examples/` made by `scripts/home_images.py` and `render/home.py` in `brand/` | GPL-3.0-or-later |
| `apps/coppercraft/assets/whats-new/` | Ours, screenshots of the app | GPL-3.0-or-later |
| `bench/specs/` | Ours, designs for the benchmark | GPL-3.0-or-later |
| `crates/coppercraft-altium-import/tests/bus_entries/` | Ours, sheets written by CopperCraft to test buses, with the nets Altium Designer made of them | GPL-3.0-or-later |
| `crates/coppercraft-engine/tests/saved/joins-0.1.3.ccpcb` | unknown | unknown |
| `crates/coppercraft-engine/tests/saved/joins-before-split-values.ccpcb` | unknown | unknown |
| `crates/coppercraft-engine/tests/saved/usb-4layer-0.1.3.ccpcb` | Ours, `examples/usb-4layer/` saved by version 0.1.3 | GPL-3.0-or-later |
| `crates/coppercraft-kicad/fixtures/shunt/` | The KiCad 10 variant coupon by epistemedeus, from [parts-desk](https://github.com/epistemedeus/parts-desk/tree/84b46f09de2d1d313c68a9f005d65760fe754c45/proof/kicad-variants), offered for the tests here. `README.md` beside it is ours | Free for any use, with or without attribution, without warranty (their words) |
| `crates/coppercraft-models/tests/box.step` | Ours, a plain box made for the test of the STEP reader | GPL-3.0-or-later |
| `crates/coppercraft-shapes/fonts/` | Free font families, each by the authors its licence file names | OFL-1.1, or Apache-2.0 for Permanent Marker and Roboto Slab, in the file beside each |
| `docs/images/` | Ours, the logo and pictures of `examples/usb-hub/` | GPL-3.0-or-later |
| `docs/mockups/` | Ours, drawn by the `gen.py` files in it, and a screenshot of the app | GPL-3.0-or-later |
| `examples/bent-tuning/` | Ours | GPL-3.0-or-later |
| `examples/kicad-save/` | Ours, written by hand | GPL-3.0-or-later |
| `examples/led-board/` | Ours | GPL-3.0-or-later |
| `examples/pair-preview/` | Ours | GPL-3.0-or-later |
| `examples/pair-test/board.png` | Ours, a picture of the board in this folder, drawn by CopperCraft | GPL-3.0-or-later |
| `examples/pair-test/design.json` | Ours, made by `gen.py` beside it from `examples/usb-hub/gen.py` | GPL-3.0-or-later |
| `examples/pair-tuning/` | Ours | GPL-3.0-or-later |
| `examples/paired-bump/` | Ours | GPL-3.0-or-later |
| `examples/rp2040-hierarchy/` | Ours | GPL-3.0-or-later |
| `examples/rp2040-min/` | Ours | GPL-3.0-or-later |
| `examples/usb-4layer/` | Ours | GPL-3.0-or-later |
| `examples/usb-hub/` | Ours, made by `gen.py` in it | GPL-3.0-or-later |
| `examples/usb_led_board.json` | Ours | GPL-3.0-or-later |
| `images/banner.png` | Our picture of the [AFC v4 variant](https://github.com/uob-hep-cad/DUNE-Variant-AMC-FMC-Carrier-AFC) by Warsaw University of Technology, LNLS and the University of Bristol | CERN OHL v1.1 |
| `images/designed-in.svg` | Ours, drawn by `brand.py` | GPL-3.0-or-later |
| `images/flip.webp` | Our picture of [Pixhawk FMUv3](https://github.com/PX4/Hardware) by PX4 | CC BY-SA 3.0 |
| `images/kasli.webp` | Our picture of [Kasli](https://github.com/sinara-hw/Kasli) by Sinara | CERN OHL v1.2 |
| `images/panel.webp` | Our picture of [Pixhawk FMUv3](https://github.com/PX4/Hardware) by PX4 | CC BY-SA 3.0 |
| `images/route.webp` | Our picture of [LimeSDR-PCIe](https://github.com/myriadrf/LimeSDR-PCIe) by Lime Microsystems, with its pours removed | CC BY 3.0 |
| `images/stitch.webp` | unknown | unknown |
| `templates/` | Ours. The rules and panels hold limits read from the public pages each file names | GPL-3.0-or-later |
