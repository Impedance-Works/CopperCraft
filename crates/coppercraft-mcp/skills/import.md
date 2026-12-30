# Import: start from a KiCad or Altium design, and keep up with its files

## KiCad

Starting from a KiCad design: `project.import_kicad {"path": "design.kicad_pro"}` (or its .kicad_pcb, top .kicad_sch or folder; KiCad 8, 9 or 10) loads its
schematic and board as the open project, then `project.save`. From a shell: `coppercraft-cli convert design.kicad_pro out/`. Its nets are KiCad's own, by
KiCad's names: `/Power/EN` is the label EN on the sheet Power, and `Net-(R1-Pad2)` a net with no label. A sheet used twice keeps a designator for each use.
`sch.design.make_schematic_library` puts the design's parts in its own library. `warnings` names each thing that differs from the KiCad project: tell the user about them,
and run `sch.erc` and `pcb.drc` before `export.gerbers`. The rules are KiCad's: a check set to Ignore there is off here (`DRCCHECK=FALSE`), a pad's own clearance and
zone connection are rules for a pad class (`PadClearance_…`, `PadConnect_…`), and a custom rule is read whole or named in `warnings`, so check those by hand (a rules file without `(version 1)` is not used at all, as in KiCad). The smallest hole is in the `HoleSize` rule alone, not in `RoutingVias`. The KiCad files are never changed; `export.kicad` writes a new KiCad project, not the old one with your edits.
`project.compare_kicad {"a": "design", "b": "kicad"}` lists every object and field that differs between two KiCad projects (`same: true` when none does), with nothing written: use it to show what an export or an edit in KiCad changed.

## Altium

Starting from an Altium design: `project.import_altium {"path": "design.PrjPcb"}` (or one .SchDoc/.PcbDoc) loads it
as the open project, then `project.save`. From a shell: `coppercraft-cli convert design.PrjPcb out/`. Board parts take their
parameters from the schematic part with the same designator (a PcbDoc holds only the comment and description). The import fills no library: its
`warnings` names the parts missing, and after `project.save`, `library.import.altium {"files": "design.PrjPcb"}` adds them (in the app: File > Import > Altium Library...).
When the Altium files change after the import (someone goes on in Altium), `project.altium_changes {}` says so: `state` is `same`, `changed`,
`missing` (then `project.find_altium` says where they are) or `none`, `theirs` lists what changed in Altium, `here` what changed in this design, and `both` what was changed in both.
`project.reload_altium {"keep": true}` loads Altium's version and keeps the changes made here (only when `can_keep` is true: nothing in `both`). Something made here, exported to Altium and come back in its files is one object, not two, also when it was moved there. Altium gives a via, track or text no id, so when it cannot be told whether its files come from the last `export.altium`, the command asks: `from_export: true` (those objects were moved or removed there) or `false` (they are others, and both stay); a part of the same designator that is not the same part is in `both`;
`{"keep": false}` loads it and drops them, so ask the user first; with nothing changed here, `{}` is enough. One undo takes it back. Run `design.check` after it.
Files of one name in different folders are told apart by their path in the project. When it is not clear which is which, for example after a file was moved and copied, the command names them and changes nothing.
The window marks such a file Changed in the Projects panel and asks. To tell the two sides apart, CopperCraft keeps a copy of the Altium files
of the last 10 imports in its own data folder; without that copy `here` is null and the changes here cannot be kept.
A track, arc, fill or region that Altium marks as a keepout is a keepout region here, never copper, and goes back to Altium as a keepout.
One that keeps out only some kinds of object in Altium, such as pads, does so in `pcb.drc` too; pours and the router stay out of every keepout, and `warnings` counts these. A project imported by an older
CopperCraft still has them as copper: import it again.
It also names parts with a special Altium type (such as No BOM), which come in as Standard: set each one with `sch.set_property` (`type`).
Vias and pads keep the sides Altium leaves bare of solder mask, and go back the same. A solder mask rule with Tented on covers the vias that follow it; pads, and vias with a mask setting of their own, keep theirs, and the import says so. A via made here is covered (tented) on both sides.
Regions and fills that Altium leaves bare of mask, or puts paste on, come in with an area on the solder mask or paste layer beside them. It is an object of its own:
moving, turning, mirroring or copying the copper takes it along (edit.move, pcb.drag, edit.rotate, edit.mirror, edit.copy, edit.duplicate), but edit.delete and edit.align do not, so list both there. Deleting it covers the copper in Altium too; a change to its shape is not written back.
Where the solder mask or paste rule is switched off in Altium, each pad keeps the expansion Altium last worked out as its own, and `warnings` says so.
Polygon pours keep Altium's stored fill, and their neck width as the pour's `min_width`. A hatched polygon, or one that does not pour over
its own net, is named in `warnings`: its copper is right as imported, but `pcb.pour.repour` fills it solid and joins its net. A repour leaves out pieces below the smallest island the polygon has in Altium
(`min_island_mm2` in the settings of `pcb.pour.set`; 0 keeps all), and the dead copper of a No Net polygon set to remove it. Internal planes have none, so they are filled from the plane rules, keeping
every copper neck as Altium does (also on repour). `info` in the result lists notes that need no action, such as how many planes were filled.
A hidden pin joins the net in its Altium Connect To setting (`hidden_net` on the pin), else the net of its own name.
A project imported by an older version keeps the pin's own name: import it again to get the setting.
