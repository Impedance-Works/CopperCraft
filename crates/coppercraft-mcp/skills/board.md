# Board: rules for laying out a PCB

- **Parts and nets come from the schematic.** Bring them over with `pcb.update_from_schematic` and read its `warnings`: it removes footprints the schematic does not have. `"preview": true` lists the changes without making them, and `leave_out` leaves some out.
- **The design rules decide.** `rules.list` shows clearances, widths and via sizes.
- **Keep pads well inside the outline**, clear of the board edge.
- **No acute corners**: two tracks of one net that meet at less than 90 degrees are an acid trap a fab may over-etch. Use two 45 degree bends.
- **A footprint belongs to its library part**: read the `footprint` guide before changing one, then `pcb.tools.update_from_library` brings the board's copies up to date.
- **Check it.** `pcb.drc` must return `errors: 0`: read each violation, pour again (`pcb.pour.repour`) when a pour is out of date, and look at a `screenshot` of the board. `design.check` says whether it is ready to order; before it, `sch.component.fill_mpns {}` fills the MPNs its values and packages decide, `library.mpns` lists numbers that fit a part, and `sch.component.set_mpn` sets one.
