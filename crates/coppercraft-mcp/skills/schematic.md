# Schematic: rules for drawing a sheet

- **Draw so a person can read it.** Parts hang directly off the node they connect to (short stubs), real wires between neighbours and net labels only where a wire would be messy, signal flow left to right with supplies up and grounds down, no four-way junctions, and a one-line `sch.place.text` note beside any block whose job is not obvious. Leave room above and below a part for its designator and value: bring its supply and ground pins out sideways if they would run through them.
- **Stay on the 100 mil grid**: pin ends, part positions and wire corners, so wires meet pins (the `units` guide says how).
- **Name supplies by voltage** with a plus: `+5V0`, `+3V3`, `+1V1`. Keep function names (`VBUS`, `VIN`, `VBAT`, `GND`). A supply goes through a port or sheet entry whose I/O Type is `unspecified`, or joins by a power port of the same name.
- **Do not run a wire through another pin's end**: it shorts to it. Route `sch.connect` to a stub point or use power ports, and check the netlist.
- **Keep everything inside the drawing area** and clear of the title block.
- **Check it.** Run `sch.erc` after a change, read each `fix`, and look at a `screenshot` of the sheet.
