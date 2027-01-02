# Copper: ground pours, arcs, rooms, stitching, teardrops and dimensions

## Pours

**Ground pour (optional).** `pcb.pour.add {"board": 0, "net": "GND", "layer": "bottom", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"], [0, "15mm"]]}`
fills at once (thermal spokes to GND pads). Without `name` it is called the next `Polygon N` above every pour name already in use on the board, shelved pours included; a given `name` is kept as it is, also when another pour has it (`GND` on two layers). A copied, duplicated, arrayed or exploded pour takes its old name where that name is free on the board, and otherwise the next free `Polygon N`. The net must already be on the board (a pour removes islands touching no copper of
its net, so a new net would pour nothing); a fill that comes out empty has a `warning` saying why. A pour joins the finished fill of
a pour of its own net on its layer that is poured before it in the pour order, where the two fills overlap or touch. If another pour of
its net is poured after it, its fill stays empty and the warning says to move it below that pour with `pcb.pour.reorder`, then repour.
Leave out `net` for a No Net pour,
or set `"settings": {"remove_islands": false}` for a plane on a net with no copper yet. After moving copper run `pcb.pour.repour {"board": 0}` (pcb.drc never repours: it lists `stale_pours` and reports each as a violation, found by a hash of what the pour was poured from, so a check stays fast). While any pour is out of date the result also has `stale_note`, even with the UnpouredPolygon rule off: the old copper still counts as a connection, so repour and check again before trusting a clean result.
A pour also keeps the board's `BoardOutlineClearance` rule from the edge and cutouts, scoped to its polygon class (0.3 mm when the board has no such rule); a pour left out of that rule's scope runs to the edge, and `settings.edge_clearance` overrides the rule for that pour.
`unrouted` also lists vias of a net that reach none of its pads (a stitching via cut off from its plane or pour, or vias joined only to each other): join them with a track or a pour and repour, or delete them. It also lists each piece of a pour whose island removal is off that touches no copper of its own net, with its location and the pour's name: turn island removal on or connect it (on an internal plane island removal does nothing: join the piece to the net with a via or pad, or move what cuts it off).
`pcb.tools.polygon_pours.repour_modified {"board": 0}` repours only the stale pours (in the app a click on "Pours out of date: N" in the status bar refills exactly the counted pours with `pcb.pour.repour`); `shelve_selected` / `shelve_all_polygons` put pours aside
(no copper, outline and settings kept) and `restore_selected {"ids": [..]}` / `restore_all_polygons` bring them back, refilled and selected.
`pcb.pour.list {"board": 0}` gives the pours in pour order with `id`, `net`, `layer` and `state` ("poured", "out of date", "empty",
"shelved"); where pours overlap the earlier one takes the copper. A pour drawn wholly inside one of another net on its layer always goes before it, whatever
their `order`, and lists it in `inside`.
An Altium import also numbers a pour that is at least 60 % inside a larger one of another net to go just before it, as Altium fills them, so `order` can differ from the file's. A new pour goes first, or just below the pours it is drawn round or the filled pour of its own net that it joins;
`"order": 0` in `pcb.pour.add` names its place, the lowest pouring first, and the pours from there on move down.
`pcb.pour.set {"board": 0, "id": 50, "name": "GND plane"}` renames one pour. `pcb.pour.reorder {"board": 0, "ids": [51, 50]}` (every pour not shelved once, first poured first) changes who wins where pours only partly overlap (`notes` says where the order does nothing), and
`pcb.pour.smallest_first {"board": 0}` puts the small pours of each layer before the big ones round them. A pour with `blocked_by` can never
fill, because the pours of other nets listed there cover all of it: `pcb.pour.unblock {"board": 0, "id": 50}` moves it above them.
None of these repours anything, and nor does `pcb.pour.add` beyond the new pour: `stale_pours` in the answer lists the pours to repour. The
exception is an internal plane: when a pour on it is added, moved, reshaped or deleted, the pours it reaches there are refilled at once. So
finish with `pcb.pour.repour {"board": 0}` before you check or export. `pcb.pour.repour {"board": 0, "ids": [..]}` repours just those.

## Arcs, slots, frames and rooms

**Arcs, slots, frames, rooms (optional).** `pcb.place.arc.arc_edge {"start": [..], "end": [..], "layer": "top_silk"}` is a quarter arc through two points
(`"flip": true` for the other side); `pcb.place.arc.arc_any_angle {"centre", "start", "end"}` and `pcb.place.arc.full_circle {"centre", "radius"}` (arcs go on a signal layer, not an internal plane, and only copper arcs carry a `net`);
`pcb.place.keepout.arc` / `pcb.place.keepout.full_circle` make keepout bands; `pcb.place.slot {"at", "length", "width", "plated"}` is a routed slot;
`pcb.place.text_frame {"a", "b", "text"}` wraps text inside a rectangle, on any `layer` that takes text (default top_silk; `margin` 0 or more); `pcb.place.room {"a", "b", "name", "parts": ["U1", "C1"]}` makes a named placement room on one side (`side`, default top; `name` cannot be blank) that holds those parts: `pcb.drc` reports a `room` violation for each one not wholly inside it. It is stored as a RoomDefinition rule of that name (it is in `rules.list`, and goes to Altium as a room); change its parts with `rules.set {"name", "scope1": "InComponent('U1') or InComponent('C2')"}`, and set its value CONFINEMENTSTYLE to ConfineOut to keep them out instead. Without `parts` the room holds the component class of the same name: `pcb.component_class.set {"name": "Power", "components": ["U1", "C1"]}` fills it, and until that class exists the room is only drawn and `pcb.drc` gives an `unchecked_scope` warning.
`pcb.tools.convert.create_region_from_selected_primitives` / `create_board_cutout_from_selected_primitives` / `create_polygon_from_selected_primitives`
turn selected tracks and arcs forming a closed loop (or `"items": [ids]`) into a region, board cutout or filled pour; the originals stay, and the pour gets the next `Polygon N` name.

## Stitching and teardrops

**Stitching and teardrops (optional, after routing).** `pcb.via_stitch {"board": 0, "net": "GND", "grid": "2.5mm"}` ties the net's
pours on every layer together; `"area": [[x1, y1], [x2, y2]]` limits it to a rectangle (or `"pour": id` to one pour), and null or missing `diameter`/`hole`
use the net's RoutingVias rule. `pcb.via_shield` fences a net with vias, `pcb.via_stitch.remove` takes stitching vias out again.
`pcb.teardrops {"board": 0}` adds teardrops at vias and pads (`"action": "remove"` takes them away). In the app these are
Tools > Via Stitching/Shielding and Tools > Teardrops.
Teardrop options: `"objects": ["vias", "tht", "smd"]`, `"nets": [...]`, `"scope": "selected"` (selected vias, parts and
tracks), `"length"`/`"width"` as fractions of the pad width (1 = 100%); running it again replaces the teardrops in scope.
A teardrop goes by itself when its track, via, pad or part is deleted, unrouted or put on another net, if no other track uses it (when all that it joins goes on the other net, it goes along). Teardrops from Altium count too, also in a
project imported earlier; copper a person drew there stays. Moving a track does not move its teardrops: run `pcb.teardrops` again after it.
`pcb.via_shield {"board": 0, "net": "GND", "nets": ["CLK"], "pitch": "1.5mm"}` puts a row each side of the tracks
(`"distance"` sets the offset; `diameter`/`hole` set the via size). Every via and teardrop is checked before it is kept and pours are repoured (in the app they wait for you, see `stale_pours`), so DRC
stays clean; a via goes only inside the net's pour, so pour the net first.

## Dimensions

**Dimensions for the fab drawing (optional).** `pcb.place.dimension {"board": 0, "a": [0, 0], "b": ["25mm", 0], "offset": "-3mm"}`
measures a to b and draws it on Mechanical 1 (`layer` for another non-copper layer): extension lines, arrows and the value.
`direction` is horizontal, vertical or aligned (default: by how a and b line up), `unit` mm, cm, mil or in, `precision`
decimals, `format` plain, unit or brackets, plus `prefix`, `suffix` and `text`. Each one is a single dimension object
(returned `id`) that keeps its points and redraws its value when they move: `pcb.dimension.set {"board": 0, "id": 7,
"point": [1, ["30mm", 0]]}` moves one point (or `points`, `offset`, `angle`, `unit`, `precision`, `format`, `layer`...) and
returns the new `value`; edit.move and edit.rotate move it whole. `pcb.place.dimension.aligned_dimension` (`a`, `b`) and
`pcb.place.dimension.diameter_dimension` (`center`, `point`) are the Aligned and Diameter kinds; `edit.find_similar`
with `same: ["kind"]` finds every one (kind `Dimension`). `pcb.place.dimension.angular_dimension {"board": 0, "center": [0, 0],
"a": ["10mm", 0], "b": ["7mm", "7mm"], "radius": "8mm"}` measures counter-clockwise from the a leg to the b leg as an arc;
`pcb.place.dimension.radial_dimension {"board": 0, "center": [0, 0], "point": ["2mm", 0], "at": ["5mm", "3mm"]}` labels a
radius (`"diameter": true` for a diameter) on a leader to `at`; `pcb.place.dimension.leader_dimension {"board": 0, "points":
[[0, 0], ["4mm", "3mm"]], "text": "NO COPPER"}` points a note at the first point.
`pcb.place.dimension.baseline_dimension {"board": 0, "base": [0, 0], "points": [["10mm", 0], ["25mm", 0]], "offset": "-3mm"}`
measures each point from the base on its own stacked line (`step` apart); `pcb.place.dimension.datum_dimension` (same
params, `datum` for the reference; one dimension object, its `id` returned) puts them on one line with arrows; `pcb.place.dimension.ordinate_dimension {"board": 0,
"origin": [0, 0], "points": [...], "direction": "vertical"}` writes each distance at the end of a leader, no arrows;
`pcb.place.dimension.center_dimension {"board": 0, "center": [...], "radius": "1.6mm"}` crosses a hole's center;
`pcb.place.coordinate {"board": 0, "at": ["12mm", "5mm"]}` writes `12.00, 5.00 mm` beside a cross.
**Drill and stack tables.** `pcb.place.drill_table {"board": 0}` and `pcb.place.layer_stack_table {"board": 0}` put live
tables on Mechanical 1 (default right of the board; `at` is the top left corner). They are board objects, not lines: they
recount the holes and reread the stack every time the board is drawn or plotted, and the Mechanical 1 Gerber carries them.
The result's `rows` show what the table says now (header first, `Total` last); the drill counts are the drill files' counts.
`pcb.table.list {"board": 0}` gives each table's `id`, `kind`, `at` and current `rows`; `pcb.table.move {"board": 0, "id": 120,
"at": ["50mm", "30mm"]}` (or `dx`/`dy`, or a non-copper `layer`) moves one and `pcb.table.delete {"board": 0, "id": 120}` removes it.
Tables on Mechanical 1 are drawn on the fab drawing PDF too.
