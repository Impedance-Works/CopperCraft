# Schematic: rules for drawing a sheet

- **Draw so a person can read it.** Parts hang directly off the node they connect to (short stubs), signal flow left to right with supplies up and grounds down, no four-way junctions, and a one-line `sch.place.text` note beside any block whose job is not obvious. Leave room above and below a part for its designator and value: bring its supply and ground pins out sideways if they would run through them.
- **One sheet per block** once a design has more than one job (power input, charger, processor, each connector with its protection). Put a sheet symbol for each on a top sheet and wire their entries together there; signals leave a sheet through ports (`hierarchy`). A very small board stays on one sheet.
- **Wire it if a wire can get there.** Move or turn the parts first. A net label is for a wire that would cross the sheet or cut through other parts, and for naming a wire, never for joining parts that sit near each other.
- **Stay on the 100 mil grid**: pin ends, part positions and wire corners, so wires meet pins (the `units` guide says how).
- **Name supplies by voltage** with a plus: `+5V0`, `+3V3`, `+1V1`. Keep function names (`VBUS`, `VIN`, `VBAT`, `GND`). A supply goes through a port or sheet entry whose I/O Type is `unspecified`, or joins by a power port of the same name.
- **Do not run a wire through another pin's end**: it shorts to it. Route `sch.connect` to a stub point or use power ports, and check the netlist.
- **Keep everything inside the drawing area** and clear of the title block.
- **Check it.** Run `sch.erc` after a change, read each `fix`, and look at a `screenshot` of the sheet. After drawing, `sch.style.check {sheet?}` says whether the sheet is drawn well (supplies up, grounds down, active-low bars, landscape sheets, harnesses for grouped interface signals, supply names and the 100 mil grid) without adding ERC warnings.
