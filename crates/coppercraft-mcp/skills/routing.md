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
given layer). No route goes on an internal plane: give its net a pour there and drop vias to it. `mode` is walkaround, shove, stop or ignore; `corner` is "45", "arc45", "90", "arc90" or "any"
(`arc_radius` sizes the arcs, default four track widths); a `"flip"` stop swaps the two legs of each later
corner so the bend sits at the other end (as Space does while routing); `"width:0.3mm"` sets the track width
from there on (to neck down into a fine pad) and `"via_size:0.6mm/0.3mm"` the diameter and hole of later vias;
`"partial": true` keeps the route up to where it got stuck (see `reached` and `blocked`). Every committed route
leaves no clearance violations, and corners that are not needed are removed (your `through` and `to_points`
corners are kept). Keepouts and board cutouts are obstacles; pours are not: a route cuts through a pour and
the pours it crosses repour around it (listed in `repoured`). In the running app nothing repours unless asked:
there the same commands leave the fills alone and list the pours to repour in `stale_pours`.

## Fanout

Fan out an IC's ground pads to a plane or the other side with `pcb.fanout {"net": "GND", "component": "U1"}`:
a short stub and a via per SMD pad on the net, straight out from the part (`layer` picks where the via leads,
`gap` the pad-to-via spacing). Pads with no room come back in `skipped` with the reason. Every via a command places
by itself (fanout, stitching, a route's layer change) keeps the HoleToHoleClearance rule from all holes and slots,
those of its own net too; a layer change on a plated hole of the net uses that hole and adds no via.

## Differential pairs and length tuning

**Differential pairs (USB D+/D-).** Route both nets together with `pcb.route.diff_pair {"from": "J1", "to": "U1"}`:
two tracks side by side at the DiffPairsRouting rule's width and gap, going around other copper as one, with
short stubs into the pads. A rule with an `IMPEDANCEPROFILE` property (a blanket's "90R diff") routes at the
width and gap that profile solves to on the layer instead, and DRC checks the pair against those: tracks at the
profile width, never closer than its gap. A Width rule naming a profile starts interactive routes (P,T) at the
width it solves to on the current layer, and switching layers mid-route takes that layer's width. Pairs are found from net names (D+/D-, USB_P/USB_N, DP/DN); name one with `pair`
("D") or `nets` (["D+", "D-"]), or give the pads, positive first (`"from": ["J1.A6", "J1.A7"]`). Route the pair
first, before other tracks crowd it; `through` points steer it. Several pairs (a hub's ports) go in one
`pcb.route.diff_pairs_all {"routes": [{"from": "J1", "to": "U1"}, {"from": "J2", "to": "U1"}]}`: each entry takes
diff_pair's params, and a pair blocked by one routed before it is moved to the front and the lot routed again
(`order` in the result). When two parts are too close for both tracks to leave their pads, the refusal says so:
move a part further away. Pairs whose nets are not named that way go in
the Differential Pairs Editor: `pcb.diff_pair.set {"board": 0, "name": "CLK", "positive": "CLK_A", "negative": "CLK_B"}`
(`{"auto": true}` adds every named pair, `{}` lists them, `pcb.diff_pair.delete {"name": "CLK"}` removes one). The pair stays on one layer, and is refused
if it would have to cross (D+ left of D- at one end, right at the other): flip or rotate a part. Fine pitch
parts (USB-C at 0.5 mm) need a smaller Clearance rule than the starter 10 mil, for example
`rules.set {"name": "Clearance", "values": {"GAP": "0.15mm"}}` and a matching DiffPairsRouting gap. Each
bend makes the outside track longer: the result gives both `lengths` and the `mismatch`. Add
`rules.set {"name": "Pair skew", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": {"TOLERANCE": "0.15mm", "CHECKNETSINDIFFPAIR": "true"}}`
and design.check blocks (`matched_lengths`, message "pair USB: ...") when a pair's two nets are further apart than
that: one such rule checks each pair on its own. Without `CHECKNETSINDIFFPAIR` a MatchedLengths rule is a group (on a net
class or a bus): every net under it must be within the tolerance of the longest. To match by time instead, give
`"DELAYTOLERANCE": "5ps"` in place of `TOLERANCE`: each track counts at the speed of its layer and width, worked out from
the layer stack (every dielectric needs a Dk, `pcb.stackup.layer`), and vias are not counted. Altium rules in delay units come in this way. A net can fall under both a skew
rule and a group rule; both are checked; `diff_pairs` in its result
lists every routed pair. It also warns (`diff_pair_geometry`, not blocking) when a pair's tracks are off the
DiffPairsRouting width, its side-by-side runs off the rule's gap (both set the impedance; runs wider than the gap,
such as tuning bumps, are uncoupled length and only warned about past the rule's `MAXUNCOUPLEDLENGTH`), or one net changes layer
through a via with no partner via beside it. A USB-C receptacle has D+ and D- twice (A6/B6, A7/B7): the command ties the extra pads
in under the connector (`join_duplicates`, default on), on the same layer where there is room, else through a via
pair on the other outer layer; `ties` in the result lists them and their length counts. To fix a mismatch, `pcb.route.tune_length {"pair": "D"}` adds accordion bumps to the
shorter net until it matches the longer one; when a group MatchedLengths rule covers several pairs (every USB
port to the same length), both nets go up to that group's longest net (or `{"net": "D+", "target": "22mm"}`, or `"match_to": "CLK"`);
`amplitude` (bump height, default 4x the width) and `spacing` (gap between bumps, default 3x the width) are
optional. It only adds length, keeps every bump inside clearance (and away from branches, pads, vias and the net's other copper) and refuses when there is not enough straight
track to fit the length; then run design.check again to see `matched: true`. A `net` with no target is brought
up to the longest net under its MatchedLengths rule (a net class works too), else to its pair partner. To place
the bumps yourself, give a track: `{"item": 42, "from": [x, y], "to": [x, y], "side": "left"}` puts them on track
42 only, starting at `from` and growing towards `to` (both default to the track's ends); then the result's
`short` says how much is still missing, so tune the next track (it refuses only when no bump fits there).
`"style"` picks the pattern: `"accordion"` (bumps side by side, the default), `"trombone"` (one wide U, as high as needed) or
`"sawtooth"` (teeth). `"corners"` is `"rounded"` (the default: arcs, smaller where there is little room, then 45 degree lines), `"45"` or `"square"`. To lengthen both nets of a pair together (an interface that must reach a longer
MatchedLengths target), give a track and the pair: `{"item": 42, "pair": "D", "target": "30mm"}` puts the bumps on
track 42 and the partner track running beside it, keeping the gap, and leaves their skew as it was; it refuses
when no partner track runs beside track 42 or the target is not longer than both nets. To even the pair
(skew tuning), give a track of the shorter net and `"match_to"` its partner. This is what the app's Route >
Interactive Length Tuning (T,R), Interactive Diff Pair Length Tuning (T,I) and Interactive Skew Tuning do with
the mouse (keys 1/2 lower/raise the amplitude, 3/4 the gap).

## Nets on tracks and vias

A track or via on the wrong net (or on none) moves with `pcb.set_net {"items": [{"in": "board", "board": 0, "id": 12}], "net": "GND"}`
(`"net": null` for no net); footprint pads take their nets from the schematic instead.
`pcb.place.via` without `net` takes the net of the copper it lands on; where it touches two or more nets it
refuses ("the via at (5.00mm, 0.20mm) touches VIN and GND; pass \"net\" ..."), so give `"net": "GND"`, or
`"net": ""` for a via on no net.
