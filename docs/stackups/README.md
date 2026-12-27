# Standard stackups

`stackups.json` holds 389 stackups that 11 fabs publish, and 7 portable ones that we propose. All values were read on 2026-12-24 from the fabs' own pages and PDFs. Only facts (thickness, Dk, copper) are recorded. `python3 docs/stackups/pack.py` writes the compact copy the app carries, `crates/coppercraft-engine/src/stackups.txt`: run it after every change here.

## Fabs

| Fab | Stackups | Copper layers | Board thickness, mm | Source |
|---|---|---|---|---|
| PCBWay | 298 | 4L: 112, 6L: 74, 8L: 49, 10L: 33, 12L: 12, 14L: 6, 16L: 6, 18L: 6 | 0.4 to 2.4 | <https://www.pcbway.com/multi-layer-laminated-structure.html> |
| JLCPCB | 50 | 4L: 27, 6L: 23 | 0.8 to 2 | <https://cart.jlcpcb.com/client/template/placeOrder/impedance.html> <https://jlcpcb.com/impedance> |
| AdvancedPCB (Advanced Circuits) | 7 | 4L: 3, 6L: 2, 8L: 1, 10L: 1 | 0.508 to 1.5748 | <https://www.advancedpcb.com/en-us/resources/stackups/> |
| AISLER | 6 | 4L: 4, 6L: 1, 8L: 1 | 0.8 to 1.6 | <https://community.aisler.net/t/4-layers-0-8mm-35-m-stackup/5460> <https://community.aisler.net/t/4-layers-0-8mm-70-m-stackup/5524> <https://community.aisler.net/t/4-layers-1-6mm-35-m-stackup/5457> <https://community.aisler.net/t/4-layers-1-6mm-70-m-stackup/5523> <https://community.aisler.net/t/6-layers-1-6mm-35-m-stackup/5458> <https://community.aisler.net/t/8-layers-1-6mm-35-m-stackup/5459> |
| Elecrow | 6 | 4L: 6 | 0.6 to 2 | <https://www.elecrow.com/download/Elecrow%204%20layer%20PCB%20stock.pdf> |
| Bittele (7pcb) | 5 | 2L: 1, 4L: 1, 6L: 1, 8L: 1, 10L: 1 | 1.5748 to 1.5748 | <https://www.7pcb.com/Upload_file/Multi-layer-stack-up.pdf> |
| OSH Park | 4 | 2L: 2, 4L: 1, 6L: 1 | 0.8 to 1.6 | <https://docs.oshpark.com/services/four-layer/> <https://docs.oshpark.com/services/six-layer/> <https://docs.oshpark.com/services/two-layer-hhdc/> <https://docs.oshpark.com/services/two-layer/> |
| Multi-CB | 4 | 4L: 2, 6L: 1, 8L: 1 | 1 to 1.7 | <https://www.multi-circuit-boards.eu/fileadmin/pdf/leiterplatten_lagenaufbau/Multi-CB_Definierter_Lagenaufbau_Impedanzen_en.pdf> |
| Bay Area Circuits | 4 | 4L: 2, 6L: 2 | 0.7874 to 1.5748 | <https://bayareacircuits.com/multi-layer-stackups/> |
| NextPCB | 3 | 4L: 3 | 1.6 to 1.6 | <https://www.nextpcb.com/tech-center/pcb-layer-stack-up> |
| CircuitHub | 2 | 2L: 1, 4L: 1 | 1.6 to 1.6 | <https://docs.circuithub.com/board/stackups> |

PCBWay's count is high because every copper weight and thickness is given at three inner copper ratios (70, 50 and 30 %).

## Shape

One stackup per line. Lengths are integer nanometres.

- `rows`: top to bottom. Copper has `oz` and `thickness`; prepreg and core have `thickness`, `basis` (`pressed`, `nominal` or null), `dk`, `dk_ghz`, and sometimes `tol`, `material` and `plies` (glass style, count, thickness, Dk of each). The row's `dk` is null when its plies differ.
- `status`: `default`, `standard`, `paid`, `option`, or null when the fab does not say. At JLCPCB, `paid` comes from the fee in the page's data.
- `check`: `ok` when the plies add up to the total; `incomplete` when a ply has no thickness; otherwise what is wrong.
- `superseded`: from JLCPCB's older page. Do not offer these.
- `portable`: our own builds, with `evidence` (the closest published stackups and the difference for each ply), `impedance` and `dk_assumed`.
- `track_widths`: from CopperCraft's `pcb.impedance.profile`, bare copper, 0.15 mm pair gap, planes as in `track_width_basis`. They are ours, not the fab's. 214 stackups have them; the others miss a Dk.

**null means the fab does not publish the value.** `notes` says so. Nothing is filled in here. `pack.py` fills a missing Dk with an assumed one and marks it with `~`; the app shows those in amber. It leaves out superseded stackups and ones with a ply of unknown thickness.

## Checks and gaps

- Do not add up as stated: `bayarea-6l-0.8` (31.5 mil, the page says 31.0).
- Incomplete: AdvancedPCB (glass styles without thicknesses), AISLER 2 oz (plies vary with stock), CircuitHub 2-layer (core includes copper).
- Only 7 dielectric rows in the whole file give the frequency of their Dk.
- JLCPCB: the page shows 1.6 mm only. Other thicknesses and 2 oz load through `/api`, which their robots.txt disallows, so they were not read. An older page has 0.8 to 2.0 mm with different Dk (7628: 4.6, now 4.4) and is marked `superseded`.
- Old documents: Bittele's PDF is from 2012 and Elecrow's from 2017.
- AdvancedPCB's 0.093 and 0.125 inch builds and NextPCB's 6 and 8-layer drawings (no thicknesses) are not recorded.
- No usable data: Eurocircuits (only in their configurator), Würth Elektronik (page refused, 403), ALLPCB and PCBPower (redirect), Sierra Circuits (articles only), MacroFab (script only). No Australian fab with a ply table was found.

## The five presets of version 0.1

| Preset | Against the JLCPCB page |
|---|---|
| JLC04161H-7628, JLC04161H-3313 | Every ply matches |
| JLC06161H-2116 | Every ply matches, but the page gives no Dk for 2313 prepreg: our 4.1 is assumed. JLCPCB's own 6-layer default is a 3313 build |
| JLC 2-layer 1.6mm | The page has no 2-layer table, so nothing confirms it: kept, marked "No source" |
| Generic 4-layer 1.6mm | Has no source: kept, marked "No source". "Everyday 4-layer" below replaces it |

## Portable set

Dielectrics in mm, top to bottom. Widths in mm; in brackets, the range across the matching fabs that publish a Dk. Inner widths are for L3, between its two planes: L2 and L5 on 6 layers (L4 is a signal layer, and an earlier version of this table wrongly used it as a plane). Every Dk is assumed.

| Name | Dielectrics | Fabs that match | Largest ply difference | Layer | 50 ohm | 90 ohm pair | 100 ohm pair | Impedance |
|---|---|---|---|---|---|---|---|---|
| Simple 2-layer | 1.5 | OSH Park, Bittele (7pcb) | 3.5 % | outer | 2.809 (2.852 to 2.854) | 0.610 (0.608 to 0.673) | 0.395 (0.393 to 0.437) | not suitable |
| Everyday 4-layer | 0.2 / 1.05 / 0.2 | JLCPCB, PCBWay, OSH Park, Elecrow, NextPCB, Bay Area Circuits | 7.2 % | outer | 0.354 (0.308 to 0.406) | 0.273 (0.241 to 0.312) | 0.211 (0.186 to 0.242) | rough |
| 4-layer for USB and Ethernet | 0.12 / 1.2 / 0.12 | JLCPCB, CircuitHub, NextPCB | 11.7 % | outer | 0.211 (0.206 to 0.211) | 0.192 (0.189 to 0.192) | 0.152 (0.150 to 0.152) | rough |
| 6-layer, general | 0.23 / 0.3 / 0.345 / 0.3 / 0.23 | AISLER, Multi-CB, JLCPCB | 7.1 % | outer | 0.422 (0.422 to 0.462) | 0.310 (0.310 to 0.332) | 0.239 (0.239 to 0.254) | rough |
|  |  |  |  | inner | 0.317 (0.316 to 0.338) | 0.144 (0.144 to 0.194) | 0.094 (0.094 to 0.138) |  |
| 6-layer, dense or high-speed | 0.118 / 0.46 / 0.165 / 0.46 / 0.118 | PCBWay, JLCPCB | 8.7 % | outer | 0.204 (0.201 to 0.206) | 0.185 (0.182 to 0.189) | 0.147 (0.143 to 0.150) | rough |
|  |  |  |  | inner | 0.443 (0.395 to 0.483) | 0.203 (0.146 to 0.217) | 0.139 (0.093 to 0.150) |  |
| 8-layer | 0.14 / 0.2 / 0.255 / 0.2 / 0.255 / 0.2 / 0.14 | AISLER, Multi-CB | 0 % | outer | 0.260 (0.260 to 0.260) | 0.227 (0.227 to 0.227) | 0.179 (0.179 to 0.179) | not suitable |
|  |  |  |  | inner | 0.165 (0.165 to 0.165) | 0.119 (0.119 to 0.119) | 0.082 (0.082 to 0.082) |  |
| 4-layer power, 2 oz outer | 0.185 / 0.93 / 0.185 | PCBWay | 0.3 % | outer | 0.288 (0.287 to 0.287) | 0.195 (0.194 to 0.194) | 0.142 (0.141 to 0.141) | not suitable |

Most fabs publish no tolerance for each ply, so "match" means our limit: each ply within about 12 %, not a promise from the fab.

**No portable stackup is good enough for controlled impedance.** "Rough" is fine for a first layout; then choose the fab's own stackup and recalculate. "Not suitable" means do not try.

- Everyday 4-layer: the 50 ohm width moves by about 14 % either way, mostly because OSH Park's Dk is 3.61 and PCBWay's is 4.74.
- 4-layer for USB and Ethernet: AISLER and Multi-CB make the same build with a 17 % thicker prepreg (2 x 1080).
- 8-layer: only two European fabs match, and the plies add up to 1.67 mm. PCBWay and Bittele differ by up to 35 %.
- 2 oz: only PCBWay publishes the plies, so this is **not yet proven portable**.
- Check: Multi-CB publishes 245 um for 50 ohm on its 4-layer build (0.14 mm, Dk 4.0, 35 um copper). CopperCraft gives 260 um for bare copper and 241 um under 20 um of solder mask, which Multi-CB's drawing shows. Their stripline widths (6L-01, L3: 255 and 320 um) are within 4 % of ours (246 and 317).

## Accuracy of the widths

CopperCraft solves the electric field of the cross-section (`crates/coppercraft-model/src/field.rs`, #892), with the copper's thickness, the solder mask and both tracks of a pair in it. Against other solutions the impedance is within:

- 0.4 % of Cohn's exact stripline, and 0.6 % for a pair of them;
- 0.7 % of a finite-difference solution of eight cross-sections: bare, masked, 1 and 2 oz, pairs down to a 0.03 mm gap, and stripline off the middle;
- 0.8 % of its own answer on a much finer mesh, over 816 cross-sections: 0.5 to 3 oz, 0.075 to 1.5 mm to the plane, Dk 3 to 4.8.

The window says 1 %. The formulas used before it (Hammerstad-Jensen, Wheeler and IPC-2141A) were off by up to 11 % for one bare track, 13 % for a stripline off the middle, 19 % under mask with IPC-2251's correction, and 55 to 68 % for pairs with a narrow gap, nearly always too high. Widths on this page were worked out again: 50 ohm tracks are typically 6 % narrower on outer layers and 2 % on inner ones, and 100 ohm pairs 22 % and 37 %. With 3 oz copper and more, some inner 90 and 100 ohm pairs cannot be made at a 0.15 mm gap at all; they have no width here.

Give each signal layer a ground plane on the next layer, and keep the pair of outer layers and their planes close together.

## Found in the app on the way

Fixed with the picker: names and planes kept when layers are added, `solder_mask` on stacks without mask rows, and a refusal that names every layer in the way. The default stack now names each prepreg "Prepreg" and each core "Core". Older boards keep the swapped names they were saved with.
