# KiCad round trip

Open a KiCad project, edit it in CopperCraft, and save back into the KiCad files so that only what was edited changes. The Altium round trip works the same way; this note says what is particular to KiCad.

## Versions

A KiCad file says its version in its first lines, and each kind of file counts on its own.

| Written by | Board | Schematic | Open | Save back |
|---|---|---|---|---|
| KiCad 10 | 2026... | 2026... | yes | yes |
| KiCad 9 | 20241229 | 20250114 | yes | no |
| KiCad 8 | 20240108 | 20231120 | yes | no |
| Older | below those | below those | refused | no |
| Newer than we know | above | above | yes, with a warning | no |

- One project often mixes them, as KiCad rewrites a sheet only when that sheet is saved. The table goes by file: a project can be saved back only when every file that would change is a KiCad 10 file.
- "No" is a refusal with the fix: open the project in KiCad 10, save each sheet and the board there, and import again. A KiCad 9 file is not patched because the spelling of nets, via tenting and more differs, and we can check our files only against the KiCad we have.

## Keeping the original text

`sexpr::doc` reads a file into a tree whose nodes are byte ranges of the original text. Nothing is copied or normalised: line ends, order, spacing and nodes we do not know stay in the text. An edit replaces, adds or removes one range. Writing with no edits returns the text itself.

As for Altium, a save does not write our model out. It imports the originals again as a reference, compares each object of the design with its twin there, and edits only the fields that differ. So an approximation made at import (a trapezoid pad shown as a rectangle, say) never reaches the file: both sides have it, so there is no difference to write.

The project remembers its originals with a hash of each file (`KicadLink`, in the `.ccprj`). A file that changed since it was read is not patched; the message offers importing again or keeping the design as new files. Before files are replaced, the old ones are copied to `altium-originals/kicad-backups` in the app's data folder, which is never tidied.

## Objects and ids

KiCad gives each object a `uuid`. An imported object has a stable `Id` of ours and an `Origin`:

- `file`: the KiCad file, by its path from the project folder.
- `stream`: the object's uuid. A pad, text or line of a footprint has its own.
- `index`: 0, or which piece it is when one KiCad object became several of ours (a rectangle is four lines, a zone on three layers is three pours).

Two objects with one uuid (it happens after merges by hand) are told apart by their order in the file, and the import warns. Things with no uuid are found by name: nets, net classes, layers, custom rules, fields.

When a piece of a split object is edited, the whole KiCad object is written: four lines that still form a rectangle change its corners, and anything else replaces it with plain lines, with a warning.

| KiCad | CopperCraft |
|---|---|
| Copper layers and stackup | layer stack |
| Edge.Cuts lines, arcs, circles, rectangles | board outline and cutouts |
| Footprint with fields, attributes, 3D models | component with its footprint |
| segment, arc, via | track, arc, via |
| Zone, one per layer | pour with its stored fill; its outline has the smoothed corners, for when it is poured again |
| Text in an outline font on copper, mask or paste | the shapes KiCad stored, as areas |
| Rule area | keepout or pour cutout |
| Net classes, board constraints, `.kicad_dru` | net classes and design rules |
| Schematic sheet file | sheet; a file used twice is a repeated sheet |
| Local, hierarchical and global labels, power symbols | net labels, ports, power ports |

KiCad has more drawing layers than we have mechanical layers. The import gives each used one a free mechanical layer and lists them, and the layer keeps its KiCad name.

## Nets

A design from KiCad keeps KiCad's rules for nets and their names: the import sets the net scope `KiCad`. So board and schematic agree as they did in KiCad, and Update PCB finds nothing to change. Two things are ours:

- A wire that ends on the side of another joins it here, and in KiCad only with a junction. The import names each such place.
- A symbol whose only pin is a power input becomes a power port.

A net takes its strongest name: global label, power symbol, hidden power pin, local label, hierarchical label, sheet pin, then a pin of a part. Of equals the higher sheet's wins, then the first in the alphabet. A net of a bus takes the name it has in the strongest name of the bus, before the labels on the wires that leave the bus. The rules come from running KiCad on small sheets, and are listed and tested in `coppercraft-connect` (`kicad.rs`).

A footprint that is on no sheet (a mounting hole, a logo) stays on the board as a graphical or mechanical part, so Update PCB does not remove it and the BOM leaves it out.

A sheet file used several times is one sheet here, and each use keeps its own designators.

## What the model cannot hold

Nothing is dropped silently.

1. At import, each kind of thing we cannot hold or only approximate is in `warnings`, with how many and on which objects. What would be missing from fab files goes to `Board::not_held`, which the board check and the Gerber export repeat.
2. It stays in the KiCad file: a save leaves its text where it is. Moving a footprint moves everything in it, as its contents are relative to it.
3. An edit made here that KiCad has no place for is reported by the save as not written, by object, and stays in the `.ccprj`.
4. If the nets KiCad would see after the save are not the nets here, the save is refused.

`project.save_kicad` (command line and MCP; the app does not show it yet) saves over the originals: the save is made in a folder apart first, then the changed files are replaced, all or none. A read-only file or a link to a file elsewhere refuses it. What KiCad has no place for (impedance profiles) is kept in a `.ccset` file beside the project, by KiCad's ids; an entry that matches nothing is listed at import and kept.

## Slices

Each is finished, checked and pushed before the next. KiCad's own command line tool is the judge; tests that need it or the public boards say when they are skipped.

1. **Lossless text.** Every file of the public corpus reads and writes with identical bytes; one edited value changes one line. Damaged files are refused with the place.
2. **Board import** (`project.import_kicad`): stackup, nets, classes, footprints, copper, zones with fill, drawings, text, outline, rules. Checked by exporting the import and comparing Gerber and drill images, and pad nets, with those KiCad makes from the original.
3. **Schematic import**: hierarchy, repeated sheets, labels, buses, symbols, fields, variants. Our netlist must equal the one KiCad exports.
4. **Save into the originals** (`export.kicad` with the originals as `source`): no edit gives identical bytes; one edit changes only that object's lines; KiCad opens the result, and its netlist, Gerbers and checks differ from the original's only by that edit.

## Running the tests on public projects

The public KiCad projects are kept outside the repo. Set `COPPERCRAFT_KICAD_CORPUS` to their folder; without it those tests print `skipped`.
