# Placement: place parts on the board; outline, free pads, holes and silkscreen text

## Placing and updates

**Place.** `pcb.component.place {"board": 0, "designator": "R1", "at": ["13mm", "10mm"], "rotation": 90}`
(`"bottom": true` for the back side). Keep pads well inside the outline: DRC checks board edge clearance.
A part with no schematic symbol (a mounting hole, a test point) goes straight on the board with
`pcb.place.footprint {"board": 0, "part": "RES-0603", "at": ["10mm", "5mm"]}` (a given `designator` must not be empty); note that
`pcb.update_from_schematic` removes footprints the schematic does not have.
A part renamed or re-annotated on the schematic is not one of those: its footprint stays where it is, with
its routing, and takes the new name (`renamed`).
When a net is renamed its tracks, vias and pours follow the pads (`copper_moved`), and so do the
net classes, differential pairs and `InNet('...')` rules made on the board (`constraints_renamed`).
Read `warnings`. They name nets whose copper was left because the pads split between several nets
(use `pcb.set_net`), and placed parts that still have another footprint than the schematic's part.
They name symbol pins with no pad of that number on the board (`J1 has pins with no pad on the board`):
those are not connected, though the schematic shows a wire. This happens when the library part's pins were
renumbered after the design was drawn; the warning says whether to update the symbol or the footprint.
They also name classes, pairs and rules that DRC may not apply where you expect: ones left on the
old net after a split or a join with a net in use, ones that followed the rename but miss the old
name (other parts are on it) or MID.2 of a new channel, and rules whose pattern
(`Net Like '3V3*'`) does not match the new name. Fix them with `pcb.class.set`,
`pcb.diff_pair.set` or `rules.set`.
Change a placed part with `pcb.component.set {"designator": "R1", "new_designator": "R10", "comment": "1k",
"footprint": "RES-0805", "layer": "bottom", "rotation": 90, "x": "13mm", "y": "10mm", "locked": true}`;
only the fields you give change. A new designator is also given to the schematic part, and a new
footprint keeps the nets of pads with the same name. Give several parts the same comment, footprint,
side, rotation or lock at once with `"designators": ["R1", "R2"]`; `pcb.pour.set` takes `"ids"` the same way.
Rotation is the same number on both sides: a bottom part is flipped top to bottom in its own
frame, then turned by `rotation`, and `pcb.flip` keeps the number.

## Changing objects and finding them

Swap two equal pins of a part on the board (gate inputs, GPIOs) to untangle routing with
`pcb.swap_pins {"board": 0, "pins": ["U1.3", "U1.4"]}`, then carry board changes back to the schematic
with `sch.update_from_pcb {"board": 0}`: renamed designators, swapped footprints and swapped pins
(the symbol's pin numbers and names follow). It lists each change in `changes`, and takes
`preview` and `leave_out` as Update PCB does.
Change tracks, arcs, vias and free pads with `pcb.items.set {"items": [{"in": "board", "board": 0, "id": 40}],
"width": "0.5mm", "layer": "bottom", "diameter": "0.8mm", "hole": "0.4mm", "size": ["1mm", "1mm"], "net": "GND"}`
(`items` defaults to the selection; `"net": null` clears the net; text and dimensions have no net). Each field goes to the items it fits.
Geometry too: tracks take `start`/`end`, arcs `centre`/`radius`/`start_angle`/`end_angle`, vias `at` and
`from`/`to` copper layers, free pads `at`, `angle`, `name`, `shape`, `plated` and `layer` (pads without a hole).
Vias and free pads also take `mask` (`covered`, `open_top`, `open_bottom` or `open`) and `mask_expansion`
(a length, or null to follow the board rules). Vias also take `protection`: an IPC-4761 type (I tented,
II tented and covered, III plugged, IV plugged and covered, V filled, VI filled and covered, VII filled and
capped; `a` is one side, `b` both), or null for none.
A pad with a different bottom shape keeps it when `size` or `shape` changes; `warnings` names it.
Select schematic objects by query (the SCH Filter): `sch.select.query {"sheet": 0, "query": "IsComponent and Comment = '10k'"}`
returns `count` and `items` ({sheet, id, kind, name}) and selects them (`select: false` only counts, `add: true`
keeps the selection, no `sheet` searches every sheet). It knows ObjectKind ('Net Label'), Designator, Comment,
Value and any part parameter, Net, Name, LibRef, Footprint, and `Is<Kind>` (IsWire, IsNetLabel, IsPowerPort, IsPort).
Find objects like one you have: `edit.find_similar {"item": {...}, "same": ["kind", "net", "width"]}` returns
and selects every match (keys: kind, net, layer, width, diameter, hole, size, footprint, comment, side on a
board; kind, lib_ref, value, footprint, text, description, rotation, style, io, font, text_size on a sheet, with
`sheets: [0, 2]` to look on those sheets (list every sheet for all of them); `add: true` keeps the current selection;
`expression` is the same test as a filter query for sch.select.query or pcb.select.query), so `pcb.items.set` with no `items` then edits them all; on a sheet
pass the returned selection to `sch.set_property {items, props}` for one undo step across sheets.

## Board shape, pads and holes

A board that is not a rectangle: `pcb.outline.polygon {"board": 0, "points": [[0, 0], ["40mm", 0], ["40mm", "30mm"], [0, "30mm"]], "corner_radius": "2mm"}`.
Edit one corner afterwards (Design > Board Shape > Edit Board Shape): `pcb.outline.vertex {"board": 0}` lists the
corners, `{"index": 1, "to": ["52mm", "2mm"]}` (or `"at"`: a point near the corner) moves one, `"delete": true`
removes it, `{"index": 0, "split": true, "to": [...]}` adds a corner on edge 0; `index` or `at` is needed to edit. Moves that make edges cross are refused.
A pour, region, cutout or keepout is reshaped with `pcb.polygon.vertex {"board": 0, "id": 50}`, which lists its corners: `{"id": 50, "index": 1, "slide": "2mm"}` slides
edge 1 (corner 1 to 2) out of the shape, negative into it, and the edges beside it stretch to meet it at the same angle (`"slide": ["12mm", "5mm"]` slides it until it runs through that
point); `{"index": 1, "to": [..]}` moves a corner, `{"index": 1, "split": true, "to": [..]}` adds one on edge 1, `{"index": 1, "delete": true}` removes one. It refuses a shape that
crosses itself, and repours nothing: finish with `pcb.pour.repour` for the `stale_pours` it lists.
Board Options: `pcb.board.options {"board": 0, "origin": ["5mm", "5mm"], "grid": "0.5mm", "units": "mm"}` sets the
user origin the app measures from (Edit > Origin > Set; `"origin": null` resets it), the snap grid and the units.
Free pads (test points, wire pads): `pcb.place.pad {"board": 0, "at": [...], "size": ["1.6mm", "1.6mm"], "hole": "0.8mm", "net": "GND"}`
(no `hole`, or `hole` 0, puts an SMD pad on `layer`, top by default; a negative hole is refused, and a `hole` above zero makes a through-hole pad and must be smaller than the pad). A row, grid or circle of free pads in one step:
`pcb.place.pad_array {"board": 0, "at": ["5mm", "5mm"], "count": 4, "pitch": ["2.54mm", "0mm"], "rows": 2,
"row_pitch": ["0mm", "2.54mm"], "size": [...], "hole": "1mm", "prefix": "TP", "net": "GND"}` (or `"radius": "5mm"`
with `at` as the centre, `from`/`step` in degrees and `turn`; `pitch`, `row_pitch` and `step` must not be zero when they repeat pads, and `first` must leave room for them all); names number on from the last `TP<n>` unless `first`
is given. Free pads, with their nets, go to Altium and back with `export.altium`. Arcs: `pcb.place.arc {"board": 0, "layer": "top_silk",
"centre": [...], "radius": "2mm", "start": 0, "end": 180, "width": "0.2mm"}` (angles counter-clockwise from +x; on a copper signal layer, not an internal plane, and a `net` goes only on copper).
Selecting for edit.move and friends: `pcb.select.all {"board": 0}` (or `"layer": "bottom"`), `pcb.select.net
{"board": 0, "net": "GND"}` (also lists the component pads on it), `pcb.jump.component {"board": 0, "designator": "U1"}`
(selects it and gives where it is). Move the selection by an exact amount with `edit.move {"dx": "1mm", "dy": 0}`.
Take routing up again with `pcb.route.unroute`: `{"board": 0, "net": "GND"}`, `{"component": "U1"}` (tracks joined
to its pads), `{"item": 42}` (one connection, pad to pad through that track) or `{}` for all of it.
Mounting holes are board items, not parts: `pcb.place.hole {"board": 0, "at": ["3.5mm", "3.5mm"], "diameter": "3.2mm"}`
(non-plated, in the NPTH drill file; `"plated": true, "net": "GND"` for a grounded one).

## Silkscreen text

Silkscreen text: `pcb.place.text {"board": 0, "at": [...], "text": "REV {Rev}", "height": "1mm"}` (`{Rev}`, `{Date}` and the other values under Panels fill themselves in; `"width"` sets how wide each letter is, default the height, for condensed or stretched text; `"layer": "bottom_silk"`
is mirrored so it reads from below, and `at` is still its lower left corner as seen from the top; the stroke defaults to 15% of the height and at least 0.15 mm, which fabs print, and a `stroke` given must be above zero; any other single layer works too, such as `"mechanical1"`; `"top"`/`"bottom"` put it in copper, where it carries no net: pcb.drc checks its plotted shapes like any other copper
and pours keep clear of its box); `pcb.set_text {"board": 0, "id": .., "text": ..}` (also `height`, `width`, `layer`, `rotation`, `at`, `font`).
Text is the single-line stroke font unless you give `"font": "Inter"`, `"JetBrains Mono"` or `"Liberation Sans"` (filled TrueType; Liberation Sans has Arial's widths,
with `"bold"` / `"italic"`; its height is the whole letter cell, so capitals come out about 60% of it).
`pcb.board.options {"text_font": "Inter"}` makes a font the board's default for new text.
`pcb.board.options {"hidden_layers": ["mechanical13", "mechanical15"]}` lists the layers the board opens without, in the app and in
`screenshot` when you name no layers (`[]` shows all). An Altium board brings the list its last saved view had. Changing the list is
not an undo step, and `edit.undo` leaves it as it is.
One pad, line or text inside a placed part is `{"in": "part", "board": 0, "id": <the part's id>, "item": <its id in the footprint>}`
in a selection. A pad or line there belongs to the footprint: change it in the library, then update the PCB.
Its designator and comment move on their own (`edit.move`, `edit.rotate`), and `pcb.text.set {"items": [{"in": "part", "board": 0, "id": 12, "item": 3}],
"height": "1mm", "stroke": "0.15mm", "layer": "top_silk", "rotation": 90}` changes many of them, and free strings, in one step
(also `width`, how wide each letter is, `x`, `y`, `font`, `bold`, `italic`).
After placing and routing, `pcb.silk.tidy {"board": 0}` puts every designator and comment where it can be read: off parts, pads, holes,
other silkscreen, cutouts and the edge, and nearer its own part than any other. Text reads along its part (upwards beside a tall one), and
matching parts in a row or column get theirs on the same side. Where there is no room it is turned, then made a little smaller (never under
the fab's smallest), then goes to free space with a line to its part; parts packed close together share one box laid out as they are
(`callouts` in the result). `"designators": ["R1"]` limits it, `"callouts": false` only moves text, `"comments": false` leaves comments;
`no_room` lists what fits nowhere. Run it again after moving parts: callouts that no longer fit are made afresh, and the rest stays
(Edit > Align > Tidy Silkscreen in the app). `pcb.designators.tidy` only moves designators, each to the best clear spot beside its part.
design.check warns (`designators`) when one lies on another part or on pads.
Dragging a part, or adding one with Update PCB, also moves that part's designator, when it lands on another part or on
pads, to a clear spot beside its own part, at its size and reading direction, unless it was placed by hand (a drag also leaves
one that was on something already, such as one an imported design put there); one with no clear spot stays where
it is and `design.check` keeps reporting it. The move is part of the same undo step.
Move or turn one by hand: `pcb.text.move {"board": 0, "designator": "J1", "at": ["11.5mm", "5mm"], "rotation": 90}` (`"which": "comment"` for its value).
A place or angle set by hand stays: both leave it (listed in `by_hand`) unless `designators` names the part. `"reset": true`
(or `pcb.text.set {"items": [...], "autoposition": true}`) puts it back beside its part.
Or put them all in the same spot: `edit.align.position_component_text {"board": 0, "designator": "top", "comment": "bottom"}`
(any of the nine spots around the courtyard; `designators` limits it to some parts, and also moves the ones placed by hand). `edit.align.move_all_components_origin_to_grid
{"board": 0, "grid": "0.5mm"}` puts every part's origin on a grid; `edit.align.align_to_grid {"grid": "0.5mm"}` does the selection.

## Fills, keepouts and courtyards

Put a placed part on the bottom side (mirrored, pads on bottom copper, silk on the bottom silkscreen layer) with
`pcb.flip {"items": [{"in": "board", "board": 0, "id": 40}]}`; run it again to bring it back to the top.
`pcb.place.fill` draws a copper rectangle; `pcb.place.keepout {"board": 0, "a": .., "b": ..}` (a `net` lets that net's own copper in; leave `net` out to keep all copper off) marks an area copper must
stay out of (pours flow around it; pcb.drc reports `keep_out` for anything else inside).
A keepout keeps out every kind of object. To keep out only some, such as vias or pads, set them by its id:
`pcb.items.set {"items": [{"in": "board", "board": 0, "id": 50}], "keeps_out": ["via"]}`, from `via`, `track`,
`copper` (fills, regions and pours), `smd_pad` and `through_pad`; `{"keeps_out": {"track": false}}` changes one.
A track, arc, fill or copper region drawn on the `keepout` layer keeps copper away by the Clearance rule's distance too:
`keep_out` then gives the distance, for pours as well. Pours and the router keep that distance, and keep out only what a
shape that forbids some kinds of object forbids. (`pcb.place.drawing_line` and
`pcb.place.keepout` make keepout regions on that layer.) Planes and copper text may cross it, and so may copper with a
Clearance rule of gap 0 for `IsKeepOut`.
(In the app, a tool that takes two points, on a sheet or a board, takes two clicks or one drag. Esc or a right click
during the drag drops the shape and keeps the tool.)
A plain line on any one layer, on no net: `pcb.place.drawing_line {"board": 0, "layer": "mechanical1", "points": [..],
"width": "0.2mm"}`; the outline of a rectangle is `pcb.place.rectangle {"board": 0, "layer": "top_silk", "a": .., "b": ..,
"width": "0.2mm"}`. Both default to 0.25 mm wide and return the `ids` of their lines; on `"keepout"` no copper may cross
them. (`pcb.place.line` draws tracks, on copper layers only.)
A fill goes on any layer (`"layer": "top_paste"`, `"mechanical1"`); only copper takes a `net`. For any shape use
`pcb.place.region {"board": 0, "kind": "copper"|"pour_cutout"|"board_cutout"|"keepout", "layer": .., "points": [..]}` (any kind keeps a `net`; a copper region takes one only on a copper layer):
a pour cutout keeps pours off that area of one copper layer, a board cutout is a hole through the board (corners
inside the outline; Gerbers draw it on the edge layer and DRC keeps copper its edge clearance away). A cutout that came
with an imported board has no id: `pcb.board.cutout {"board": 0}` lists those, and with `"index": 0` one of
`"by": [dx, dy]`, `"points": [..]` or `"delete": true` moves, reshapes or deletes one. A keepout line is
`pcb.place.keepout_track {"board": 0, "points": [..], "width": "0.25mm"}`. Layer names: top, bottom, a copper number
(0 = top) or the layer's own name in the stack (`"GND"`),
top_silkscreen (or top_silk; its older name top_overlay works too), top_paste, top_solder, mechanical1..32, keepout,
multilayer (and the bottom_ ones). The app shows Top Silkscreen and Bottom Silkscreen; design files, and some results
(`"layer": "TopOverlay"`), have the older name, and rule scopes take both.
Every built-in footprint has a courtyard (pads and body plus 0.25 mm, on Mechanical 15, KiCad's CrtYd; a bottom-side part's shows on Mechanical 16, or as the layer pairs of an imported Altium board have it) and silk
that stays 0.15 mm clear of each pad's mask opening (the starter SilkToSolderMaskClearance) (LEDs keep a cathode bar beside pad 1). Place connectors a cable plugs into (USB, barrel jack, RJ45, card edge) with the
footprint's board edge mark (Mechanical 14) on the outline, or the front of the body when it has no mark. The HRO
USB-C mark, from HRO's drawing, is 3.185 mm from the origin, away from the contact pads: at y = 3.185 mm,
rotation 0 it is right for a y = 0 edge, and the shell overhangs the edge by 0.49 mm. design.check warns
(`edge_connectors`) when a connector is more than 1 mm inside.
