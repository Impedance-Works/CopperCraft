# Stackup and impedance: layers, fab stackups, controlled impedance

 Say what the fab builds first: `pcb.stackup {"board": 0, "thickness": "1.6mm", "copper": "1oz", "finish": "ENIG", "mask": "green", "silk": "white"}`
 (`pcb.stackup {"board": 0}` alone shows it; the default is 1.6 mm, 1 oz, lead-free HASL, green, white).
 More copper layers: `pcb.stackup {"board": 0, "layers": ["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"]}`
 (or `"layers": 4`) rebuilds the stack top to bottom with FR-4 between (0.2 mm prepreg, Dk 4.4, outside the cores, Dk 4.6; copper layer names must differ),
 keeping the finished thickness; tracks and vias on the old bottom move to the new bottom layer (number 3 on 4 layers).
 Copper goes with its layer: an inner layer of the same name keeps what is on it wherever you list it, planes of an Altium
 import too, and a new name renames the layer in that place. An inner layer you leave out must be empty, or the change is refused.
 For a real stackup, pick a published one. `pcb.stackup.presets {}` lists portable ones that several fabs come close to
 ("Everyday 4-layer", "4-layer for USB and Ethernet"...); `{"fab": "JLCPCB", "layers": 4}` lists a fab's own, its default
 first (also `thickness`, `outer_copper`, `search`, `limit`). Each has its plies, 50 ohm width, source page and the day it
 was read; `dk_assumed` marks a Dk the fab does not publish. `pcb.stackup.preview {"board": 0, "stackup": "JLC04161H-7628"}`
 says what would change, and `pcb.stackup.apply` with the same params does it, in one undo step: copper count, weights and
 every dielectric, with layer names, planes and polygons kept, and each impedance width before and after. Tracks keep
 their width: set new widths or run `pcb.drc`. If a smaller stackup is refused, `blocked` in the preview lists the objects
 on the layers that would go; delete or move them, or keep the layers. For controlled impedance use the fab's own stackup
 and check assumed Dk values with the fab; portable ones are for a first layout. `pcb.stackup {"preset": "JLC04161H-7628"}`
 does the same as apply. Pour the inner planes with `pcb.pour.add {"layer": "GND", ...}` (its name in the stack, or 1);
 a split added, changed or removed there refills the plane at once. Tracks do not go on a plane (`pcb.place.line` refuses);
 drop pads to them with vias (`pcb.fanout {"net": "GND"}`). `examples/usb-4layer/design.json` is a complete 4-layer
 USB-C board: Sig/GND/PWR/Sig, the USB pair routed with `pcb.route.diff_pair` and tuned, ready for design.check.
 One layer at a time (Design > Layer Stack Manager): `pcb.stackup.layer {"board": 0}` lists the rows, then
 `pcb.stackup.layer {"board": 0, "layer": "Core", "thickness": "1.4mm", "dk": 4.6, "material": "FR-4"}` sets a
 dielectric (by name or row number; `dk` is for impedance and only on a dielectric or solder mask; `"kind": "core"` or `"prepreg"` sets its type), and `{"layer": 2, "thickness": "2oz", "kind": "plane"}` a
 copper layer (a weight like "1oz" is for copper only; other layers take a length and refuse it). To route on an internal plane make it a signal layer first, with `"kind": "signal"`: its polygons stay, as
 ordinary ones to repour after routing. Controlled impedance (the panel's Impedance tab): `pcb.impedance.profile {"board": 0, "name": "50R", "target": 50}`
 or `{"name": "90R USB", "target": "90R", "differential": true}` (the pair is solved at a 0.15 mm gap; `"gap": "0.2mm"`
 fixes another, `"gap_ratio": 2` makes it twice the solved width, null goes back to the default) solves the track width, and gap, on every signal layer from the stack's dielectric heights, Dk and copper:
 a field solution of the cross-section, to 1 % in impedance for the values given: microstrip on outer layers (bare copper; `"solder_mask": true` puts them under the stack's mask, 10 um of Dk 3.5 where the stack does not say, which takes 5 to 8 % off the width), stripline between two planes. The fab's own spread in height and Dk is larger, so have it confirm the width. References default to the nearest plane above
 and below (`references` names them); when none is beside the layer, `warning` says what the width rests on: make the poured layer a plane
 (`pcb.stackup.layer {"layer": "GND", "kind": "plane"}`) or pick it. `{"layer": "Bottom Layer", "top_ref": "GND", "bottom_ref": "none"}` changes them and `"off": true` drops a layer.
 `pcb.impedance {"board": 0}` lists every profile with each layer's `width`, `gap` and achieved `z` (nm and ohms), or the
 `error` that stopped it (no Dk, no reference). It follows the stack: change a dielectric and the widths change.
 `pcb.impedance.suggest {"board": 0}` reads the board's texts for targets such as "90 ohm" or "50R single ended" and lists suggested profiles with their target, kind, layers and text, without working out any widths.
 On a board from Altium a rule keeps the sizes Altium worked out, on each layer where the stack and the profile are
 still as Altium had them. The command that changes them names the rule in `warnings` and says whether to run `pcb.drc`. Profiles
 save in the .ccpcb; `pcb.impedance.delete` removes one. Thickness and Dk go into the job file (`DielectricConstant`) and the fab drawing's stackup table. The stackup also goes into the
 Gerber job file and a `readme.txt` in the Fab zip with a drill table; the readme and the fabrication drawing also name each impedance profile that copper tracks use (ohms, single ended or differential pair, layer, references, width and gap), leaving out profiles no enabled rule uses. The zip uploads as is to JLCPCB or PCBWay
 (KiCad-style names, no spaces). The default job's Assembly folder has a generic BOM and a generic pick-and-place file
 (a header block, then "Designator","Comment","Layer","Footprint","Center-X(mm)","Center-Y(mm)","Rotation","Description", every field quoted,
 layers TopLayer/BottomLayer, positions with their unit; any other `columns` list gives plain CSV). For a fab's own column names and file names, add its output
 job after saving: `project.add_template {"kind": "outjob", "name": "JLCPCB"}` (or `"PCBWay"`) writes `JLCPCB.ccoutjob`
 into the project folder; run it with `outjob.run {"board": 0, "dir": "Project Outputs", "job": "JLCPCB.ccoutjob"}`.
