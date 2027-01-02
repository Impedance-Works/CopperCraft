# Routing: route pads, change layer, fanout, differential pairs, length tuning

## Route

**Route.** `pcb.route {"from": "J1.1", "to": "R1.1"}` routes pad to pad on one layer with 45 degree corners,
going around other copper at the clearance rules, through any `through` points. `width` defaults to the Width
rule's preferred width (give `"width": "0.4mm"` for power). `"mode": "shove"` pushes other nets' tracks and vias
aside instead (pads and the board edge never move; the result lists them in `moved`). If it cannot get there it
refuses, naming what is in the way: add a `through` point, try another `layer`, or shove. A `through` entry
may be `"via"` (or `"via:bottom"`) to change layer on the way, and when the `to` pad is on the other side the
route drops a via next to it by itself. Routing a connection again replaces the old way:
the tracks and vias only it used go, and `replaced` lists them. Branches, connections by way of another pad,
rings, meshes, stubs and vias in a pour or plane of the net stay. A net that would lose a connection keeps all
its routing and is named in `kept_nets`; so does one that could because a pour of it is out of date (repour, then
route again), or because a pour of another net over it can take its copper at the next repour, and one whose old way
holds a pour off that could then take copper from a pour of a third net. `"remove_loops": false` keeps both ways.
To change layer, use `pcb.route.interactive {"from": "J1.1", "to_points": [["12mm", "8mm"], "via", "R1.1"]}`:
it goes to each point or pad in turn, and `"via"` drops a via and carries on on the next signal layer down (`"via:top"` for a
given layer). No route goes on an internal plane: give its net a pour there and drop vias to it. `mode` is walkaround, shove, hug_push, stop or ignore; `corner` is "45", "arc45", "90", "arc90" or "any"
(`arc_radius` sizes the arcs, default four track widths); a `"flip"` stop swaps the two legs of each later
corner so the bend sits at the other end (as Space does while routing). With `"straight_on": true`, as the app
routes by hand, each leg after the first carries straight on from the one before where it can (through a via
too), else turns as little as it can, and a flip is for the next corner only; `"width:0.3mm"` sets the track width
from there on (to neck down into a fine pad) and `"via_size:0.6mm/0.3mm"` the diameter and hole of later vias;
`"partial": true` keeps the route up to where it got stuck (see `reached` and `blocked`). Every committed route
leaves no clearance violations, and corners that are not needed are removed (your `through` and `to_points`
corners are kept). Keepouts and board cutouts are obstacles; pours are not: a route cuts through a pour and
the pours it crosses repour around it (listed in `repoured`). In the running app nothing repours unless asked:
there the same commands leave the fills alone and list the pours to repour in `stale_pours`.

## Fanout

Fan out an IC's ground pads to a plane or the other side with `pcb.fanout {"net": "GND", "component": "U1"}`:
a short stub and a via per SMD pad on the net, straight out from the part (`layer` picks where the via leads,
`gap` the pad-to-via spacing, `width` the track width; `pads` picks pads, and `via_in_pad` puts the via in the pad with no stub). Pads with no room come back in `skipped` with the reason. Every via a command places
by itself (fanout, stitching, a route's layer change) keeps the HoleToHoleClearance rule from all holes and slots,
those of its own net too; a layer change on a plated hole of the net uses that hole and adds no via.

## Differential pairs and length tuning

**Differential pairs (USB D+/D-).** To have a pair routed for you on one layer, `pcb.route.auto_route.pair {"from": "J1", "to": "U1"}`:
two tracks side by side at the DiffPairsRouting rule's width and gap, going around other copper as one, with
short stubs into the pads. A rule with an `IMPEDANCEPROFILE` property (a blanket's "90R diff") routes at the
width and gap that profile solves to on the layer instead, and DRC checks the pair against those: tracks at the
profile width, never closer than its gap. A Width rule naming a profile starts interactive routes (P,T) at the
width it solves to on the current layer, and switching layers mid-route takes that layer's width. Pairs are found from net names (D+/D-, USB_P/USB_N, DP/DN); name one with `pair`
("D") or `nets` (["D+", "D-"]), or give the pads, positive first (`"from": ["J1.A6", "J1.A7"]`). Route the pair
first, before other tracks crowd it; `through` points steer it. Several pairs (a hub's ports) go in one
`pcb.route.diff_pairs_all {"routes": [{"from": "J1", "to": "U1"}, {"from": "J2", "to": "U1"}]}`: each entry takes
`pcb.route.auto_route.pair`'s params, and a pair blocked by one routed before it is moved to the front and the lot routed again
(`order` in the result). When two parts are too close for both tracks to leave their pads, the refusal says so:
move a part further away. Pairs whose nets are not named that way go in
the Differential Pairs Editor: `pcb.diff_pair.set {"board": 0, "name": "CLK", "positive": "CLK_A", "negative": "CLK_B"}`
(`{"auto": true}` adds every named pair, `{}` lists them, `pcb.diff_pair.delete {"name": "CLK"}` removes one). The automatic pair stays on one layer, and is refused
if it would have to cross (D+ left of D- at one end, right at the other): flip or rotate a part, or steer it with `pcb.route.diff_pair` and a via. Fine pitch
parts (USB-C at 0.5 mm) need a smaller DiffPairsRouting gap than the starter 10 mil (and a Clearance rule no wider), for example
`rules.set {"name": "Clearance", "values": {"GAP": "0.15mm"}}` and a matching DiffPairsRouting gap. Each
bend makes the outside track longer: the result gives both `lengths` and the `mismatch`. Add
`rules.set {"name": "Pair skew", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": {"TOLERANCE": "0.15mm", "CHECKNETSINDIFFPAIR": "true"}}`
and design.check blocks (`matched_lengths`, message "pair USB: ...") when a pair's two nets are further apart than
that: one such rule checks each pair on its own. Without `CHECKNETSINDIFFPAIR` a MatchedLengths rule is a group (on a net
class or a bus): every net under it must be within the tolerance of the longest. To match by time instead, give
`"DELAYTOLERANCE": "5ps"` in place of `TOLERANCE`: each track counts at the speed of its layer and width, worked out from
the layer stack (every dielectric needs a Dk, `pcb.stackup.layer`), and each via or plated through hole used to change layer adds
an estimate of the time through the board between those layers from the dielectrics' Dk; it ignores the via's own capacitance,
so treat the via time as an estimate. Altium rules in delay units come in this way. A net can fall under both a skew
rule and a group rule; both are checked; `diff_pairs` in its result
lists every routed pair. It also warns (`diff_pair_geometry`, not blocking) when a pair's tracks are off the
DiffPairsRouting width, its side-by-side runs off the rule's gap (both set the impedance; runs wider than the gap,
such as tuning bumps, are uncoupled length and only warned about past the rule's `MAXUNCOUPLEDLENGTH`), or one net changes layer
through a via with no partner via beside it. A USB-C receptacle has D+ and D- twice (A6/B6, A7/B7): the command ties the extra pads
in under the connector (`join_duplicates`, default on), on the same layer where there is room, else through a via
pair on the other outer layer; `ties` in the result lists them and their length counts.

Steer both tracks of a pair corner by corner with
`pcb.route.diff_pair {"from": "J1", "to_points": [["12mm", "8mm"], "via:bottom", ["20mm", "8mm"], "via:top", "U1"]}`:
a point is a corner of the line half way between the two, `"via"` drops two vias together (`"via:bottom"` names the
layer) and the width and gap of the new layer hold from there, a pad or part finishes it, `"flip"` puts the bend at
the other end and `"back"` takes the last corner or layer change back. With `straight_on` true, as the app routes
by hand, each leg after the first carries straight on from the one before where it can, and a flip is for the next
corner only; without it the legs are planned alike and a flip holds until the next. The vias go where the pair is on its way to
the point before them. Settings hold from the stop they stand at: `"width:0.2mm"`, `"gap:0.15mm"` (`"width:rule"`
goes back), `"via_size:0.45mm/0.2mm"`, `"via_spacing:0.6mm"`, `"gather:1mm"` (how far from the pads the two come together),
`"arc_radius:1mm"`, `"mode:hug_push"` (also walkaround, shove, stop, and ignore, which goes straight over other copper and names it in `blocked`),
`"corner:arc45"`, `"ground_vias:on"`. `warnings` names the sizes you asked for that a rule does not allow. Check `impedance` against `target`,
`mismatch` against `tolerance` and `apart` against `apart_limit` in the result (the unavoidable fan-in from pads to
where the pair couples does not count as apart). To stop half way, end on a point: the
result's `ends` say where the two tracks are, and `"from": [x, y]` at one of them carries on later, also after
saving. A stop that cannot be reached is refused with what is in the way (`"partial": true` keeps what fits): put a
point before it, add a via, or use another mode. When a corner turns out to be a dead end the pair goes on from
up to three corners before it, so that corner is missing from the result. Before the pair stays on the board it is checked there with all it pushed: a
clearance, a short or an open end refuses it, names the objects and changes nothing. A pair whose sides are swapped at
the far end changes sides at a pair of vias.
To have the pair find its own way over the whole board, with vias where it needs them, put `"auto"` before the pad or
part to finish on: `{"from": "J1", "to_points": ["auto", "U1"], "pair": "D"}`. Points, vias and settings before
`"auto"` steer the first part yourself. `found` lists the stops it took: to change the way, send them again as
`to_points` with `"partial": true` and one of them moved. Where the preferred width does not fit it goes on as thin as the rule allows (`"width:0.1mm"` in `found`), and where the usual vias do not fit it takes the smallest the rules allow (`"via_size:0.45mm/0.2mm"`). `thin` lists each stretch it laid thinner than the layer's usual width on its own, with `layer`, `width`, `length`, `from` and `to`. When there is no way it is refused and says where it got
stuck; put a point or a via past that place, or allow smaller sizes there. Lengths are not matched by it: look at `mismatch`.
Without `to_points` but with `to`, `pcb.route.diff_pair` routes part to part by itself, as `pcb.route.auto_route.pair` does.

To fix a mismatch, `pcb.route.tune_length {"pair": "D"}` adds accordion bumps to the
shorter net until it matches the longer one; when a group MatchedLengths rule covers several pairs (every USB
port to the same length), both nets go up to that group's longest net (or `{"net": "D+", "target": "22mm"}`, or `"match_to": "CLK"`);
`amplitude` (bump height, default 4x the width; a trombone has no limit) and `spacing` (gap between bumps, default 3x the width) are
optional. It only adds length, keeps every bump inside clearance (and away from branches, pads, vias and the net's other copper) and refuses when there is not enough straight
track to fit the length; then run design.check again to see `matched: true`. A `net` with no target is brought
up to the longest net under its MatchedLengths rule (a net class works too), else to its pair partner; `target_from` chooses where the target comes from: `"manual"` needs a `target` length (it wins even when a rule covers the net), `"net"` needs `match_to` (that net's routed length; with a pair, a net of another pair), and `"rules"` takes the longest net of the MatchedLengths rule covering it; a `target` given with `"rules"` leaves a net already on it alone, and with no rule covering the net it refuses rather than falling back. A pair tuned to a target, whether manual, another net or the rules, grows both its nets together and keeps their gap. When a MatchedLengths rule could not be checked (its scope cannot be evaluated, or a delay rule lacks a Dk), `unchecked_lengths` in the result of the tuning commands names it with the reason and what to do next; a scope CopperCraft cannot evaluate does not say which nets it holds, so the note says the rule could not be checked rather than guessing whether the net in hand is in it. To place
the bumps yourself, give a track: `{"item": 42, "from": [x, y], "to": [x, y], "side": "left"}` puts them on track
42 only, starting at `from` and growing towards `to` (both default to the track's ends); then the result's
`short` says how much is still missing, so tune the next track (it refuses only when no bump fits there).
Give `from` and `to` on different tracks of one unbranched run — for example either side of a 45 degree
bend — and the bumps go across the run as one editable pattern (`bends` in the list names the corners).
The run goes from `from` to `to`, so `side` is left or right of that direction. The run must stay on the
net's one layer and width and meet only at clean joints: an ambiguous point or branch, a layer change, or a
pad or via at a joint is refused, with nothing changed. This one-pattern run works with one `net` (not `pair`, which with `item` tunes only that track and its partner beside it), and `item` must be a track of the run.
`"style"` picks the pattern: `"accordion"` (bumps side by side, the default), `"trombone"` (the track folded back and forth along its line) or
`"sawtooth"` (teeth). `"corners"` is `"rounded"` (the default: arcs, smaller where there is little room, then 45 degree lines), `"45"` or `"mitered_lines"` (45 degree lines), `"mitered_arcs"` or `"square"`; `miter` (0 to 50 percent of the distance between legs, default 50) sizes mitered corners, and `single_side` (default true) false alternates accordion and sawtooth bumps when there is room. A trombone folds the track back on itself along the route, long runs `spacing` apart joined by U-turns: an odd number of runs (3, 5, 7...), as many as the target needs, centred on the track (`single_side` defaults to false on a new trombone; true folds to one side, as does having room on one side only), round the bends of the run too, and `amplitude` is how far the outer runs may stand out. It adds at least twice its shortest run, so a smaller amount is refused: use an accordion or sawtooth for that. A pair folds together at its gap. New patterns store both options, and a `miter` outside 0 to 50 is refused. To lengthen both nets of a pair together (an interface that must reach a longer
MatchedLengths target), give a track and the pair: `{"item": 42, "pair": "D", "target": "30mm"}` puts the bumps on
track 42 and the partner track running beside it, keeping the gap, and leaves their skew as it was; it refuses
when no partner track runs beside track 42 or the target is not longer than both nets. To even the pair
(skew tuning), give a track of the shorter net and `"match_to"` its partner. This is what the app's Route >
Interactive Length Tuning (T,R), Interactive Diff Pair Length Tuning (T,I) and Interactive Skew Tuning do with
the mouse (keys 1/2 change the miter, 3/4 the space, comma and full stop the amplitude, Space cycles corners and S toggles Single Side).
The bumps are one object, a length tuning pattern (`patterns` in the result has the ids). In the app a
click on any track or arc of a pattern selects the whole pattern (both lanes of a pair), and `edit.select`
of one member selects them all; clicking an ordinary track still selects just that track.
`pcb.tuning.list {"board": 0}` lists them with their settings, `items`, `length`, `target`, `difference`, `short`, `on_target`, `from`, `to`, `bends`, `bounds` and `layer`.
`pcb.tuning.suggest` only reads the board and reports where tuning should go; `mode` is
`"inter"` (the default: inter-pair and single-net growth for resolved MatchedLengths group rules) or
`"intra"` (within-pair skew on the board's authoritative differential pairs). In inter mode only nets
outside their rule's length or delay tolerance are listed, and a net is a pair only with its partner in the
same group. Each suggestion names the `rule`, `pair` and `net`/`partner` names and ids, `current`, `target`,
`amount`, and the `track`, `layer`, `range`, `room` and `distance` of the best legal straight run from one
read-only selector, or a `reason` instead (no room, unresolved target, a pair blocked by its own limit
with `shorter_net`/`shorter_net_id` naming the net to tune alone, or a single net whose pair partner is outside
the group, whose reason names the pair with no run because
one member alone could break the pair's skew and gap and symmetric growth cannot safely be proved). Give
`group` or `rule` to report one group rule. In intra mode each suggestion is for a pair over its own MatchedLengths limit,
reports the lane to lengthen with `net`/`net_id` and `partner`, the deterministic skew site `position`, its `layer`, `target`, `amount`,
`track`, `range`, `room` and `distance` after it, or a `reason` when the run has no room; give `pair` to report one pair, otherwise every authoritative pair is reported. An
unresolved rule, unknown pair or pair with no non-cancelling site refuses with the fix. Nothing is tuned or
changed.
`pcb.tuning.apply {"board": 0, "mode": "intra", "pair": "D"}` applies a within-pair (intra) skew suggestion as an
editable tuning pattern, in one undo step. Pass the exact suggestion identity (`net_id`, `track`, `range`, `amount`
and `position`, all five in `suggestion`, or the whole suggestion from pcb.tuning.suggest as it came) to apply one
suggestion; a partial or unknown identity is refused. It is checked against fresh suggestions on the board as it is
now, so a stale track or a changed board is refused instead of tuning the wrong copper. Without an identity the
first suggestion is applied. `"all": true` (Fix All) recomputes the site and target after each edit until the pair
meets its own MatchedLengths limit, requiring positive progress and refusing unresolved rules or no room. Each edit
reuses `pcb.route.tune_length` on the exact track, from/to range, net and target, must reach the target without
overshooting its tolerance, keeps clearance and refuses any edit that adds a new DRC error; a refused step changes
nothing, and Fix All is one undo step. `applied` lists what was made and `patterns` holds the new pattern ids.
`pcb.tuning.apply {"board": 0, "mode": "inter", "suggestion": <suggestion>}` applies a pair or single-net inter
suggestion from pcb.tuning.suggest as it came (or the same suggestion fields flat) as an editable pattern, in one
undo step. It is revalidated against fresh inter suggestions for the same rule: kind, pair, nets, track, target,
range and amount must still match, so a stale suggestion, changed board or changed rule is refused with the fix
and changes nothing; a split pair, a pair over its own limit or no room is refused too. It reuses
`pcb.route.tune_length` on the fresh track and range, growing both lanes of a pair equally while keeping skew and
gap and reaching the target without a new DRC error. In inter mode `"all": true` with `"group": "Bus"` (or
`"rule": "Bus"`) is Fix All for one MatchedLengths group: fresh viable suggestions are applied one by one,
recomputing the report after every edit, up to 64 edits (exactly 64 is allowed when the group then matches). A
blocking suggestion reason, a malformed suggestion report, a failed step or needing more edits refuses the whole Fix All with nothing changed;
on success it is one undo step and the result has `all`, `rule`/`group`, `applied` and `patterns`. The result
names `rule` (also `group`), `kind`, `pair`, `net`, `before`, `after`, `target` and `patterns`; a refused step
changes nothing. Cancelling a running suggestion report, apply or Fix All stops it at the next report and leaves the board as it was.
To change a pattern already placed, use `pcb.tuning.set` (the app's tuning tool does this when you click a
placed pattern: keys 1/2 change its miter and 3/4 its space, comma and full stop its amplitude, Space its
corners and S toggles Single Side; click or Enter keeps the change as one undo step, Esc cancels it).
In the app Properties, both while placing and for a placed pattern, `Target from` chooses Manual (type a
length), From net (pick a net whose routed length is the target; in pair tuning a net of another pair) or
From rules (shown from the covering MatchedLengths rule); a new pattern defaults to From rules when a rule
covers the net, else to its pair partner for a single net, and typing a length switches to Manual. Skew
tuning keeps the partner as its target.
`pcb.route.tune_length` creates patterns; `pcb.tuning.set {"id": 40, "amplitude": "0.8mm", "space": "0.3mm", "corners": "45"}`
edits one in place by its `id` or any track it owns. It keeps the pattern's run, bends and target unless you
change them; without `from`/`to` it redraws the same run, and with them it moves or resizes it along its
straight track, round the bends it already goes round; what they leave out becomes plain track. It also takes `style` (`"accordion"`, `"trombone"` or
`"sawtooth"`), `corners` (`"rounded"`, `"mitered_arcs"`, `"45"` or `"mitered_lines"` for 45 degree lines, `"square"`), `miter` (0 to
50 percent of the distance between legs, the cut of mitered corners), `target`, `match_to` or
`target_from` (`"manual"`, `"net"` or `"rules"`), `tolerance`, `single_side` (true puts bumps on one side only; false alternates their
sides for `"accordion"` and `"sawtooth"` when there is room, and folds a `"trombone"` to both sides; another `style` keeps the setting), `side`
(`"left"` or `"right"`), `clip`, `from`/`to`, `amplitude_step` and `space_step`.
`match_to` takes the other net's length once: give it again
when that net changes; only a target from the rules is read again. With `clip` false the bumps fill the run and `message` says how far
from the target that is; giving a target ends them there again. A new pattern has `size` `"auto"` unless you give `amplitude` or `spacing` when creating it: with `"auto"`, leave `amplitude` and `space` out and they are worked out to reach the target (starting from amplitudes of 4x the width and spaces of 3x the width; a trombone takes as many runs as it needs, with a closer space only if that is what reaches the target),
again at each `pcb.tuning.set`. Giving `amplitude` or `space` to `pcb.tuning.set` makes the pattern `"manual"`: both values stay (the one given and the other as it was) and later target changes keep them, changing only the number of bumps. `"size": "auto"` works them out again and must not be given with `amplitude` or `space` (leave them out); `"size": "manual"` without either keeps the current size. To change the height alone, add `"keep_run": true`: the ends and the side of the bumps stay, and the length is what fits there. With an `item`, new bumps get the ordinary size and may be `short`: `pcb.tuning.match_target` then fits them.
Another `"style"` without `amplitude` or `space` works out sizes that suit it, keeping the side and the net length (using free straight track beside the run if needed); with no room it is refused and the old bumps stay. `"slide": "2mm"` moves the whole run along its track (negative: back), keeping length, side and shape; moving all of a pattern's tracks and nothing else with `edit.move` or `pcb.drag` slides it the same way (a single track of it still moves or drags as any track). A pattern with `clip` false keeps its length when slid. Bumps that would leave a pair's two nets further apart in length than its MatchedLengths tolerance are refused (rounded corners lay both the same).

Rerouting the rest of the net never changes a pattern: `difference` in the list shows how far off it is, and
`pcb.tuning.match_target {"id": 40}` fits it again. A target from the rules is read again first; the length of a net given in `match_to` is not (give it again with `pcb.tuning.set`). A pattern of `size` `"auto"` gets the size that reaches the target; a `"manual"` one keeps its amplitude and space, and gets more or fewer bumps. A change with no room is refused and changes nothing, and so is one that leaves the net short because it
has a shorter way round beside the bumps. `pcb.tuning.delete {"id": 40}` puts the straight track
back (one for each straight part of a run that goes round a bend); `pcb.tuning.convert {"id": 40}` leaves plain tracks. Do not move, cut, delete or reroute one of its tracks on its
own: the copper stays as you left it, but the pattern becomes plain tracks (`tuning_patterns` in that result says so).
Patterns of an Altium or KiCad board come in with it (`manual`) and work the same: round a bend (`bends` in the
list has the corners), each straight part gets bumps, and `from`/`to` may be on any part: what is outside them becomes plain track. One that came in short of its target keeps its length until you change its `target`,
`amplitude` or `space` (`short` says what is missing). One that no longer fits its copper is plain tracks (`warnings` of the import says so). Once
changed here, a pattern goes back into the Altium file as a pattern when it can be written exactly, otherwise as plain tracks with the same copper; `export.kicad` always writes plain tracks.

## Nets on tracks and vias

A track or via on the wrong net (or on none) moves with `pcb.set_net {"items": [{"in": "board", "board": 0, "id": 12}], "net": "GND"}`
(`"net": null` for no net); footprint pads take their nets from the schematic instead. A teardrop goes along when all that it joins is in `items`; when only its track, via or pad is, it is removed.
`pcb.place.via` without `net` takes the net of the copper it lands on; `diameter` and `hole` default to the preferred size of that net's RoutingVias rule (the board's rule, or 0.6 mm and 0.3 mm without one), and both must be above zero with the hole smaller than the diameter. Where it touches two or more nets it
refuses ("the via at (5.00mm, 0.20mm) touches VIN and GND; pass \"net\" ..."), so give `"net": "GND"`, or
`"net": ""` for a via on no net.
