# Fab files: save, Gerbers, drill, pick and place

**Save and output.** `project.save {"path": "led.ccprj"}`, then `export.gerbers {"board": 0, "dir": "gerbers"}` or
 `outjob.run {"board": 0}` (Gerbers, drill, job file, readme and fab drawing PDF zipped; BOM, pick-and-place and assembly drawing PDF; schematic PDF; `dir` defaults to the saved project's Project Outputs folder). With more than one board or panel in the project, each output folder and zip gets the board's name added.
 In the desktop app, File > Fabrication Outputs > Gerber X2 Files opens the export preview for these Gerber X2 layers and
 drill files only, into the project's output folder; Gerber Files there runs the whole default Export Set.
 Blind and buried vias are drilled from their own files (`<board>-L1-L2.drl`, IPC-2581 layer `Drill_L1-L2`), never in
 the PTH file. They cost more and not every fab offers them: use through vias unless the design needs them.
 A via on a layer the stack does not have refuses the Gerber, drill, IPC-2581 and KiCad exports and names the via:
 delete or replace it, or give the board the layer again with `pcb.stackup`.
 A library footprint's bottom copper goes to the board's bottom, however many layers it has. A board saved before this
 may hold footprint vias or pads on an inner layer: `pcb.tools.update_from_library` shows and fixes them.
 Every mechanical layer with something on it gets its own Gerber (`Mechanical_1` for dimensions, `V_Score` for
 Mechanical 9), except the assembly drawing (13), board-edge marks (14) and courtyards (15, and 16 for bottom-side parts),
 which a fab does not build; Mechanical 16 is still written when the board has its own objects on it, such as fab notes; `export.gerbers {"mechanical": [1, 15, 16]}` plots only those (courtyards included), and an
 outjob's Gerber settings take `layers` (file suffixes to keep), `exclude` (suffixes to drop) and `mechanical`.
 A suffix no Gerber has is refused with the ones there are; one this board has nothing on gives a warning.
 An outjob's Gerber job file and fab notes list the files its Gerber and drill outputs write, and no others.
 Drill files carry the local date and time they were written. The fab readme and the fabrication drawing show
 the same drill table: one row per hole size (a slot as width x length), round or slot, plated or not (a blind or
 buried via shows its layers with the plating, like `Yes (L1-L2)`), count, and the total.
 `export.gerbers`, `export.ipc2581`, `export.kicad` and an export set's Gerber or IPC-2581 outputs are refused, writing nothing, while a
 polygon pour is out of date (something moved or was added near it since it was poured): the error names the pours, and
 `pcb.tools.polygon_pours.repour_modified {"board": 0}` (Tools > Polygon Pours > Repour Modified) fixes it and leaves the others as
 they are. Repouring every pour of an imported board can give copper that differs from Altium's.
 The fab exports and export sets warn, in `warnings`, of text and footprint objects still drawn as copper on an internal plane:
 they are copper in these files, while Altium cuts them out of the plane. A board imported before this was fixed says so and asks to be imported again.
 They first warn of any short circuits: how many places, and the first few as
 `NET_A and NET_B at U1.3 / item 17`, then say how many nets are still open and name a few. Waived shorts, net ties and shorts a ShortCircuit rule allows are not named.
 A board made from these files has the shorted nets joined: run `pcb.drc`, fix them, then make the files again.
 A board with what an Altium import could not hold (`import_loss` in pcb.drc), waived or not, is refused, writing nothing,
 unless given `export_anyway: true`; then `warnings` repeats it, as `export.kicad` does too: do not order that board from these files.
 Coordinates are relative to the board's user origin (Edit > Origin > Set, imported from Altium),
 so they line up with Altium's own Gerbers; `{"absolute": true}` (or `absolute` in an outjob) writes them from absolute zero.
 A part's X/Y in a pick and place file is the middle of its pad centres (Altium's Center-X/Y), not the footprint's origin; a part with no pads gets its origin.
 The pick and place header's date and time are local, and its revision is the fab drawing's (the Revision
 parameter, else the last commit, with + when changed since).
 Pick and place files are measured from the same user origin, so they match the Gerbers; in an outjob they follow its
 Gerber and drill outputs to absolute zero, and warn when those differ. With `export.gerbers {"absolute": true}` pass
 `"absolute": true` to `export.nc_drill`, `export.pick_and_place`, `reports.pick_place` and `reports.test_point_report` too. IPC-2581 keeps absolute
 coordinates: it is one self-contained file with its own outline, not a set that has to line up.
