# Documents and panels: PDFs, IPC-2581, STEP, panels and text values

## PDF, IPC-2581 and STEP

 PDFs for people: `export.pdf.schematic {}` (every sheet, vector, full-resolution pictures, one PDF layer per object kind; options `include_hover_notes`, `include_bookmarks`, and `variant` to cross out the parts it leaves off), `export.pdf.assembly {"board": 0}` (top and,
 if any parts are there, bottom views with courtyards, designators and pin-1 dots, then a BOM table) and
 `export.pdf.fab_drawing {"board": 0}` (outline with dimensions, drill table, stackup, notes from the rules template; `variant`, if given, must be one the project has).
 Each takes an optional `path` (file or folder, relative to the project; default `Project Outputs`). The schematic and
 assembly PDFs also take `variant`, which defaults to the active variant (`""` for the base design). Each returns
 `path` and `pages`. The title block shows the project's `Revision` parameter, else the git commit
 (`+` when there are unsaved or uncommitted changes), so commit first. The default export set puts the fab drawing
 in the Fab zip, the assembly drawing beside the BOM and the schematic in `Documentation/`; the JLCPCB and PCBWay
 export sets put the fab drawing in `Documentation/` with the schematic. In the app: File > Schematic PDF.
 IPC-2581: `export.ipc2581 {"board": 0}` writes one IPC-2581 revision C XML file (stackup, every layer's copper,
 mask, paste and legend, drills and slots, profile, packages, components, netlist, BOM with MPNs; `variant` marks
 unfitted parts `populate="false"`). Some fabs and assemblers take it in place of Gerbers + BOM + pick and place.
 Optional `path` as for the PDFs; default `Project Outputs/<project>-IPC-2581C.xml`. Export sets have it as kind
 `ipc2581`, with the mask and paste expansion of the job's Gerber output. It refuses a board with no outline or one whose outline is not a closed loop. The file has no
 V-score lines: for a V-scored panel send the `V_Score` Gerber with it (the export and export sets warn).
 STEP: `export.step {"board": 0}` writes the assembled board as one STEP file (AP214, mm, Z up, bottom face at z = 0): the
 laminate with its holes and slots plus a coloured solid per fitted component, named by designator, for
 checking fit in a mechanical CAD tool. A part with a STEP model (embedded in the project, or a KiCad stock model
for a standard chip footprint) keeps that file's own geometry and colours, written once per model and placed
for each part; other parts are built from the footprint, and `warnings` counts them. A model that can't be
copied (one the part stretches, say) is written as triangles, which makes a much bigger file: the result's
`models` is `{"original": n, "triangles": m}` and `warnings` names the parts and why. Optional `path` (a .step file or folder) and `variant`; default
 `Project Outputs/<project>-3D.step`. Export sets have it as kind `step`, in the Export group.
 One output at a time (the app's File > Fabrication Outputs, Assembly Outputs and Export buttons), each with the
 Export Set's own generator and an optional `dir` (relative to the project; default `Project Outputs`), returning
 `files`: `export.nc_drill {"board": 0}` (Excellon drill files), `export.pick_and_place {"board": 0, "units": "mm"}`
 (columns: Designator, Comment, Layer, Footprint, Center-X/Y, Rotation, Description) and `export.netlist {}`
 (works without a board). `reports.test_point_report {"board": 0}` writes `<project>-TestPoints.csv`: every pad of a
 test point part (TP1, TP2, ... or a TestPoint footprint) with net, X/Y in mm (from the board's user origin, as the
 Gerbers are; pass `"absolute": true` if the Gerbers were written that way), side (Top, Bottom, Both for
 through-hole), pad size and hole (names with commas or quotes are quoted as CSV fields), and returns `nets_without_test_point` (nets with two or more pads and no probe):
 place `TP-1.5` parts on those nets when the assembler tests boards. `preview: true` writes nothing and lists the file in `list`.
 In the app, File > Fabrication Outputs > Gerber X2 Files opens the Gerber export preview for the open board and
 writes only its Gerber X2 layers and drill files into the project's output folder; Gerber Files there runs the
 whole default Export Set.

## Schematic PDF page setup

- Schematic PDF page setup: `export.pdf.schematic {path?, paper?, orientation?, scale_mode?, scale_percent?, margin_mm?, colour_set?, include_hover_notes?}`. `paper` is `as_sheet` (default, each sheet keeps its size), `a4`, `a3`, `a2`, `a1`, `a0`, `letter`, `legal` or `tabloid`; `orientation` is `auto`, `landscape` or `portrait`; `scale_mode` is `fit` (default) or `percent` with `scale_percent`; `margin_mm` is the blank border; `colour_set` is `colour`, `gray` or `mono`. The desktop File > Page Setup keeps the same settings (saved with the preferences) for Print, Print Preview and Schematic PDF.

## Panels and board text

 Panels (many boards on one sheet for the fab and the assembler): the panel is its own board document
 (`<name>.ccpcb`, listed in the project) holding Embedded Board Arrays of a board, drawn live from it, so edit the
 single board, never the copies. `pcb.panel.new {"board": 0, "rows": 2, "cols": 3, "preset": "JLCPCB"}` makes
 `<board>-x<copies>`, here `<board>-x6` (`name` to choose) and lays it out as `pcb.panel.auto` does; `"auto": false` gives one copy and no
 outline to arrange by hand. `pcb.panel.auto {"board": <panel>, rows, cols, ...}` lays a panel out (again): one array
 of its board (`child` if it has none), the outline, rails (`rails: {width, sides: "top_bottom" | "left_right" |
 "all" | "none"}`), 3 fiducials and tooling holes centred across the rails (`fiducials: {size, mask, from_edge, from_end}` sets the dot,
 its mask opening and where its centre is, `false` leaves them out; `fiducial_advice` in the result says when the fab asks for another distance
 from the edge, as JLCPCB does for assembly: 3.85 mm), and the breakaway: `separation` "mousebite" (default:
 routed gap, tabs with rows of 0.6 mm holes, slid along each side clear of edge silkscreen), "tab" (plain tabs) or
 "vscore" (score lines on Mechanical 9, no gap; a board that is not a rectangle needs straight stretches on the scored sides, and its notches are routed out; with the JLCPCB preset `vcut_marks` also
 draws them on the outline layer with a "V-CUT" label in the rails, as JLCPCB asks; `vcut_marks: false` leaves that
 out). Running it again replaces the arrays, outline and what it made before; objects you added stay. It also takes
 the board's layer stack again: a panel must have as many copper layers as its board, so after changing the board's
 layer count run it again, or every output, `pcb.drc` and `screenshot` of the panel is refused. Every number
 not given comes from `preset` ("JLCPCB" or "PCBWay": templates/panels/*.ccpanel, each with its source page and a
 `note` where the fab's pages disagree); `warnings` lists what breaks a fab limit (JLCPCB: V-score panels 70 to 475
 mm, routed panels up to 250 mm a side). The result has `board` (the panel's index), `size_mm`, `tabs`,
 `mouse_bites`, `vscores` and `strip_text`. Label the strips with `strip_text: {top, bottom, layer: "top_silk" (default) | "bottom_silk",
 align: "left" | "centre" (default) | "right", height (default "1.5mm")}`, for example
 `{"top": "{Board}  REV {Rev}  {Date}", "bottom": "PANEL {PanelX} x {PanelY}  STEP {StepX} x {StepY}"}`. It is placed clear of the
 tooling holes, the fiducials and, when there is room, the V-score lines. The result gives each text as it was asked for (`text`) and as it
 prints (`shows`). Text too long or too tall for its strip is left off, and `warnings` says how much to shorten it or what `height` fits, so
 read `warnings`. Laying the panel out again keeps a strip's text and its text width unless you name it; `""` clears it.
 Values in board text: `{Board}` (the board's name), `{Rev}`, `{Date}`, `{Fab}`; `{PanelX}` `{PanelY}` (the panel's size), `{Columns}`
 `{Rows}` `{Copies}`, `{Strip}` (the strip width), `{Separation}`; `{GapX}` `{GapY}` between copies, `{StepX}` `{StepY}` from one copy to
 the next; `{BoardX}` `{BoardY}`, `{Layers}`, `{Thickness}` of one board; and any project parameter by its name. They work in any board
 text (`pcb.place.text`, `pcb.set_text`, `pcb.place.text_frame`), stay live (the text follows when the panel or the revision changes), and
 are filled in the same everywhere: 2D, 3D, Gerbers, PDFs and `screenshot`. Lengths read "124 mm". `{Rev}` is the project's `Revision`
 parameter, else its newest revision, else the git commit. A name there is no value for is refused with the list of known ones. On a plain
 board the panel values are those of a panel of one. KiCad and Altium exports hold the words, not the values.
 Text from an Altium design may name a project parameter Altium's way: `.rev` as the whole text, or among other words in a text with a box.
 It is filled in the same way; the saved design and Altium exports keep the name. A name with no value is made as typed, and the fab outputs' `warnings` say what to set.
 Then run every output on the panel's board: Gerbers (plus a `V_Score` Gerber), drill, IPC-2581, STEP, PnP
 with designators `R1_1`, `R1_2`..., BOM quantities times the copies, the fab drawing with the array and dashed
 V-scores. Each copy's pads keep the solder and paste mask expansion of their own board's rules; the panel's rules
 cover its rails (and the pads of a board that has no such rule). `pcb.drc` and `design.check` on the panel check every copy against its neighbours and the rails, and
 design.check's `panel` gives the copies and size. By hand: `pcb.place.embedded_board {board, child, at, rows, cols,
 spacing?, rotation?}` adds an array to a panel (rows and cols 1 to 50); with `id` (from its result) it edits that array, changing only the
 fields given. An array is one object, `{"in": "board", "board": <panel>, "id": <array>}`, for edit.select, edit.move,
 edit.rotate (90, 180 or 270 degrees; one copy by any angle) and edit.delete; the panel's outline, rails, slots and
 tabs do not follow it, so lay the panel out again with `pcb.panel.auto`, or move them too. Bottom-side (mirrored)
 copies are not built.
