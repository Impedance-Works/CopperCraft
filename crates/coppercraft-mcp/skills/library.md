# Library: rules for the parts in a library

- **Search first.** `library.search` finds a part that exists; make one only when it is missing.
- **Never edit a `.cclib` by hand.** Use `part.*`, `library.*` and the import commands. `part.rename`, `part.delete`, `footprint.rename` and `footprint.delete` write the library file at once, and undo does not put it back.
- **Never guess hardware.** Pins, pads and ratings come from the manufacturer datasheet named in the part. Read the `symbol` guide before drawing a symbol and the `footprint` guide before drawing a footprint.
- **New, imported, generated and edited parts are unverified.** Do not mark one verified unless it was checked against the manufacturer datasheet named in the part. A match with another library is reference-checked, not verified.
- **After changing a part that is placed**, `library.where_used` lists where it is; `library.update_symbols` and `pcb.tools.update_from_library` bring those copies up to date.
- **Built-in silkscreen marks:** `CopperCraft-Logo-S`, `-M` and `-L` print the CopperCraft logo and "Designed in CopperCraft" on silkscreen; they have no pins or pads, are Type Standard (No BOM) and stay out of pick and place.
