# Board setup: outline, design rules, classes, and Update PCB

## Board and rules

**Board.** `pcb.board.add {"name": ...}`, then `pcb.outline.rect {"a": [0, 0], "b": ["25mm", "15mm"], "corner_radius": "1mm"}`.
A new board starts with starter rules for common low-cost fabs (0.15 mm clearance, tracks 0.15 to 3 mm,
vias 0.6 mm with a 0.3 mm hole, holes 0.2 to 6.3 mm). `rules.list {}` shows them; `rules.reset {"preset": "altium"}`
swaps in Altium's own defaults. Once you know the fab, import its rules template:
`project.add_template {"kind": "rules", "name": "JLCPCB 2-layer", "board": 0}` (or `"PCBWay 2-layer"`). It sets the
rules to that fab's minimums at its standard price (track, space, drill, annular ring, via, board edge; each rule's
comment names the capability page and the date it was checked, and the result repeats them). Rules of the same name
are replaced, your own scoped rules are kept. design.check then reports `fab` against the rules in force: "meets the
JLCPCB 2-layer rules (...)" or a list of what fails, including silk
lines and text too thin or small to print. Change a rule by name, or add a scoped one that wins over the default:
`rules.set {"name": "Width", "values": {"MAXLIMIT": "1mm"}}` (for every layer: a width the rule had for one layer
alone, such as TOPLAYER_MAXWIDTH, is replaced too, and `warnings` names it),
`rules.set {"name": "Power", "kind": "Clearance", "scope1": "InNetClass('Power')", "scope2": "All", "values": {"GAP": "0.3mm"}}`.
Give every length a unit (`"0.3mm"`, `"12mil"`; a bare JSON number is nanometres); a rule needs a name, and `priority` is 1 or more. A new rule must be given its
limit (Clearance `GAP`, Width `MINLIMIT` or `MAXLIMIT`), and a key the kind does not have is refused with the
list of those it has. A Width rule's `MINLIMIT`, `PREFEREDWIDTH` and `MAXLIMIT` are for every layer; give
`TOPLAYER_MINWIDTH` (`_PREFWIDTH`, `_MAXWIDTH`; also `BOTTOMLAYER`, `MIDLAYER1`) after or with them for one layer.
A differential pair's track widths are checked by its DiffPairsRouting rule, not by a Width rule.
`rules.import` / `rules.export` read and write Altium `.RUL` and native `.ccrules` files. A `.RUL` line separates keys with `|` and holds one rule, so `rules.export` refuses a rule whose value has `|` or a line break: use `.ccrules` for it. DRC messages name
the rule that failed, e.g. `Clearance (Power) 0.3mm: ...`. Pours keep the same gaps: to hold a ground pour off
controlled impedance traces, run `rules.set {"name": "PourOffPairs", "kind": "Clearance", "scope1": "InPolygon", "scope2": "InAnyDifferentialPair and (IsTrack or IsArc)", "values": {"GAP": "0.5mm"}}`
(a new scoped rule wins over the board-wide one), then repour. A pour's own `settings.clearance` only widens the rules' gap.

## Classes and queries

Net classes group nets for such rules: `pcb.class.set {"board": 0, "name": "Power", "nets": ["GND", "VCC"]}`
(after Update PCB, so the nets exist; `add`, `remove` and `rename` change one; `pcb.class.delete` drops it).
Component classes group parts the same way: `pcb.component_class.set {"board": 0, "name": "Power", "components": ["U1", "C1"]}`
(same `add`, `remove`, `rename`, and rule scopes that name a renamed class follow it; with only `board` it lists them; `pcb.component_class.delete` drops one), used as
`InComponentClass('Power')` in any rule scope and by the room of that name. A renamed part stays in its classes, a
deleted one leaves them, and they go to and from Altium with the board. Members keep their order and new ones
go on the end. Altium's own classes (`All Components`, `Top Side Components`, `Bottom Side Components`,
`Inside Board Components`, `Outside Board Components`) cannot be made or renamed to; the last four come in from
an Altium file as it left them and are not updated when a part moves.
Pad classes and polygon classes come in from an Altium board and go back with it, for the scopes
`InPadClass('Hot')` and `InPolygonClass('ToEdge')` (`not InPolygonClass('ToEdge')` on a BoardOutlineClearance rule lets
those pours run to the edge). They follow a renamed part or pour, and no command makes or changes one yet. Only
the pads of parts are matched by a pad class, not free pads. `IsThruPin` is a pad with a hole; `IsThruVia` is a
via from the top copper layer to the bottom one, so not a blind or buried one.
To check a query before a rule uses it, `pcb.select.query {"board": 0, "query": "InNetClass('Power') and IsVia"}`
selects what it matches (the PCB Filter panel), including a part's designator, comment or other text (hidden texts are
not selected), and lists matching component pads as `pads`. Other graphics inside parts, such as silkscreen lines,
are not selected and are counted in `footprint_primitives`. `"select": false` leaves the selection alone and returns
every match in `items` (a part's text as `{"in": "part", "board": 0, "id": <part>, "item": <id>}`); `"add": true`
adds to the selection.

## Update PCB

**Update PCB.** `pcb.update_from_schematic {}` brings every component and net onto the board.
New parts wait beside the board with their origins on a 0.5 mm grid (`"grid": "0.25mm"` for another).
The designator of a new part that lies on another part or on pads after the update moves to a clear spot beside its own part, keeping its
size and reading direction, unless it was placed by hand; one with no clear spot stays where it is.
To see the change order first, add `"preview": true`: nothing is changed, and `changes` lists every change
(`{"id": "change_comment:R1.Value", "kind": "change_comment", "object": "R1", "from": "10k", "to": "47k"}`),
with a `problem` on one that cannot be made. To make only some of them, name the others:
`pcb.update_from_schematic {"leave_out": ["change_comment:R1.Value", "add_rule"]}` takes ids, or a `kind` for
all of that kind. What `needs` a change left out is left out too (a new part's pad nets go with the part);
`left_out` lists them all, and the next update offers them again.
A net the schematic does not have goes from the board once no pad, copper, class, pair or rule uses it
(`nets_removed`, `remove_net` in `changes`), so draw a net on the schematic before you add its copper.
The board of an imported Altium design keeps Altium's names for its nets, as long as the schematic
still gives the net that name too (another label, `SPI0.SCK` for a harness signal, other capital
letters), and unnumbered parts Altium left off its board stay off. So an update with no edits lists
only what already differed between the Altium files. A design imported by an older version has to be
imported again for that.
It refuses while a part is still `R?` or two parts have one designator, naming them: run
`sch.tools.annotation.reset_duplicate_schematic_designators {}`, then `sch.tools.annotate {}`.
