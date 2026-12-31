# Import: start from a KiCad or Altium design, and keep up with its files

## KiCad

Starting from a KiCad design: `project.import_kicad {"path": "design.kicad_pro"}` (or its .kicad_pcb, top .kicad_sch or folder; KiCad 8, 9 or 10) loads its
schematic and board as the open project, then `project.save {"path": "design.ccprj"}` (an imported project has no path yet, so give one). From a shell: `coppercraft-cli convert design.kicad_pro out/`. Its nets are KiCad's own, by
KiCad's names: `/Power/EN` is the label EN on the sheet Power, and `Net-(R1-Pad2)` a net with no label. A sheet used twice keeps a designator for each use.
`sch.design.make_schematic_library` puts the design's parts in its own library. `warnings` names each thing that differs from the KiCad project: tell the user about them,
and run `sch.erc` and `pcb.drc` before `export.gerbers`. The rules are KiCad's: a check set to Ignore there is off here (`DRCCHECK=FALSE`), a pad's own clearance and
zone connection are rules for a pad class (`PadClearance_…`, `PadConnect_…`), and a custom rule is read whole or named in `warnings`, so check those by hand (a rules file without `(version 1)` is not used at all, as in KiCad). The smallest hole is in the `HoleSize` rule alone, not in `RoutingVias`. Nothing but `project.save_kicad` changes the KiCad files (not `project.save` or the autosave); `export.kicad` writes a new KiCad project where told.
`project.save_kicad {}` writes an imported design back into its own KiCad 10 files: ask the user first, as it writes their files; only the files that changed are written, all of them or none, after the old ones are copied to the folder in `backup`. `project.save` never touches the KiCad files. It is refused with nothing written when the KiCad files or the `.ccset` file beside them changed since they were read or cannot be read (import again, then redo the edits, or `export.kicad` to keep this design as new files), when the files are from KiCad 8 or 9 (open the project in KiCad 10, save the board and every sheet there, and import again), when the board imported from them is no longer in the project (a replacement board would overwrite the original; import again or `export.kicad`), or when a net would change. Boards added beside the imported one, and their settings, are listed in `unwritten` and leave a project with no `.ccprj` marked as unsaved. Read `written` (only the files written), `removed` (files taken away, such as an empty `.ccset`), `unwritten` (what of the edits the KiCad files do not hold), `unwritten_by_kind` (those grouped by kind, most frequent first), `taken_out` (what was deleted here and so from the board) and `settings` (what was kept in `.ccset` because KiCad has no place for it). What KiCad has no place for, such as impedance profiles, goes into the `.ccset` file beside the `.kicad_pro`, read at the next import: keep it with the project. If the `.ccprj` is not in the KiCad project's folder, give `source` (the `.kicad_pro`). A project opened from its `.ccprj` is saved too, so that it knows what the KiCad files now hold. Read `unwritten` afterwards and tell the user: those edits are only in the `.ccprj`, so run `project.save` as well (with `path` while the project has not been saved yet). A project made by `export.kicad` is KiCad 10 files, so it can be saved back into as it is.
In the app, File > Save on a project opened from KiCad files asks once for each project whether to save into those files or make a CopperCraft project; opening the KiCad files again asks again. Nothing is written before the answer. Cancel or Esc writes nothing and the next Save asks again. Save As and exports do not answer that question: Save As writes a CopperCraft project where you pick and leaves the KiCad files alone. Export > KiCad Project writes where it is told and lists the folder and files first: a new or empty folder gets a copy from the KiCad originals or the kept copies, while the KiCad files' own folder is overwritten without a backup (the button then says Overwrite and Export); File > Save to KiCad Files is the explicit save into the originals after a backup. File > Convert to CopperCraft... opens the Convert window for a project imported from KiCad or Altium that has no `.ccprj` yet (also from the offer in the Projects panel, even after it is hidden); nothing is written until Convert, which writes the new `.ccprj` and its documents in a new or empty folder, leaving the original files untouched. If the imported project's files cannot be found, Messages says so and asks to open the imported project from its folder again; nothing is written.
`project.compare_kicad {"a": "design", "b": "kicad"}` lists every object and field that differs between two KiCad projects (`same: true` when none does), with nothing written: use it to show what an export or an edit in KiCad changed.

## Altium

Starting from an Altium design: `project.import_altium {"path": "design.PrjPcb"}` (or one .SchDoc/.PcbDoc) loads it
as the open project, then `project.save {"path": "design.ccprj"}` (an imported project has no path yet, so give one). From a shell: `coppercraft-cli convert design.PrjPcb out/`. Board parts take their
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
(`min_island_mm2` in the settings of `pcb.pour.set`; 0 keeps all), and the dead copper of a No Net polygon set to remove it. The smallest island goes back to Altium when exported, for new and edited pours. Internal planes have none, so they are filled from the plane rules, keeping
every copper neck as Altium does (also on repour). `info` in the result lists notes that need no action, such as how many planes were filled.
A hidden pin joins the net in its Altium Connect To setting (`hidden_net` on the pin), else the net of its own name.
A project imported by an older version keeps the pin's own name: import it again to get the setting.

## DXF drawings

`pcb.import.dxf {"file": "drawing.dxf", "board": 0, "layer": "mechanical1"}` imports a DXF drawing onto one board layer
(a relative `file` is from the project's folder). It reads LINE, LWPOLYLINE, POLYLINE, ARC and CIRCLE and draws each
as plain lines and arcs on no net, `width` wide (default 0.25mm). `units` is mm, cm, m, in, mil or um; without it the
drawing's own `$INSUNITS` is used, else mm. `scale` multiplies it (default 1) and `origin` ([x, y], default [0, 0]) is
where the DXF origin lands. `closed` chooses what closed shapes (closed polylines, circles, or lines and arcs joined
end to end) become: "none" (the default) draws them too, "outline" makes the largest the board outline and any others
board cutouts, "cutouts" makes each a board cutout, and "keepouts" makes each a keepout region (on the layer if it is
copper, else every layer). Open ends are reported with their positions in `open_ends`. Importing another file for the
same layer replaces what the earlier import drew, and `moved` lists the shapes whose place changed (each with its
`was` and `now`). A file that cannot be read is refused with a plain message.
