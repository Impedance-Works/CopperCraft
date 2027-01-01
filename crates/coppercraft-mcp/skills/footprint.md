# Footprint: rules for drawing a footprint

- **Never draw a footprint from memory.** Take every pad and dimension from the manufacturer datasheet named in the part (`datasheet` in `part.get`), and say which page or drawing each comes from. If the part names no datasheet, say so and ask the user for it.
- **Use an existing footprint or a generator before drawing pads.** `part.footprint.use` links one that exists (`footprint.list` finds them; `library` says which when two have the name); `part.footprint.generate` works the pads out from the package drawing's numbers and keeps them for the check.
- **Match the land pattern.** Pad positions and sizes follow the manufacturer's recommended land pattern, or the package drawing and IPC-7351B if there is none.
- **Match the symbol.** Pad numbers are the symbol's pin numbers: read `pins_without_pads` and `pads_without_pins`.
- **Mark pin 1 and give it a courtyard** (`part.courtyard.fit` sizes it from the pads and the body outline on an assembly or fabrication layer, or a 3D body, or the silk outline when that is all there is; pin 1 marks do not count and silkscreen is left alone; `part.silk.trim` cuts silk off pads and returns the length removed).
- **Look who shares it.** `part.save` gives the change to every part that names this footprint, with no question. Read `saving_changes` and `changes` from `part.footprint.users` before saving, and use `part.footprint.copy {part, edits: true}` to keep the change in a copy for one part.
- **Every edit leaves the part unverified.** Do not mark it verified unless it was checked against the manufacturer datasheet named in the part. A match with another library is not verification.
