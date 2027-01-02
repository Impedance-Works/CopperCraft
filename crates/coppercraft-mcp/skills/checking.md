# Checking: DRC, design.check, ERC waivers and every ERC violation

## DRC

**Check.** (`pcb.drc.report {"board": 0}` writes the same result as an HTML report, `Project Outputs/<project>-DRC.html`: a per-rule summary, then each violation with objects and location.) `pcb.drc {"board": 0}` must return `errors: 0` (each violation has a `severity`). `count` and `errors` are true totals, but only the first 500 violations are listed (shared between the kinds): when `capped` is true the list is not complete, so pass `"limit": 0` for all, or read `kinds` for the count of each. `rules` lists the enabled rules the check ran and `rules_checked` is how many there are: rules switched off, rules with `DRCCHECK` FALSE or via templates, and kinds DRC does not read are left out. `pcb.drc.report` returns the same `rules_checked` and per-rule `rules` counts. The report and the PCB Rules and Violations panel use the same number; the panel lists every rule on the board (switched off ones and kinds DRC does not check too) and says how many are checked. `pcb.board.options {"max_violations": 1000}` changes the limit for a board. `"areas": true` gives each listed violation that has one an `area`: closed outlines of the place at fault as `[[[x, y], ...], ...]` in nanometres. A violation that is right as it is can be accepted: `pcb.drc.waive {"board": 0, "violation": <one from violations, unchanged>, "reason": "..."}` moves it to `waived`, for as long as its objects and measured value stay the same (`lapsed_waivers` lists those that no longer match). Pass several together in `violations` (or as a list in `violation`) with one `reason`: they are waived in one undo step, and if one cannot be waived, nothing changes and the error says which. `pcb.drc.unwaive` takes one or a list back, also in one undo step. Ask the user before waiving: fixing the board comes first. Besides clearance and widths it reports
 `component_clearance` (courtyards of two parts on the same side overlap, compared as their closed loops so a part can sit in the gap between two loops or in a hole, with overlapping loops one area, or as a box when any courtyard line is open; or the 3D bodies the 3D view shows, STEP
 models where a part has one, touch: also a through-hole part's leads under the board against a bottom part;
 ComponentClearance rule, default gap 0, vertical gap 0; a negative gap turns it off. On an imported Altium board whose
 rule has `COLLISIONCHECKMODE` 3, two parts that each have a 3D body or an `AltiumHeight` parameter are judged by those
 alone, and by the leads under a through-hole part with no body, not by their courtyards. A part with no body and
 height 0, such as a fiducial, or with its body placed away from it, cannot be judged there: one `unchecked_part`
 warning lists those that come too close to another part, so look at them yourself. A part with a height but no body is
 a box round its footprint there, as high as its height, so a part wider than its footprint can touch a neighbour unseen:
 `judged_by_box` in the result has their `count` and the first 20 `parts`; `part.body.add` gives a part a body),
 `silk_to_solder_mask` (silkscreen, text included, on a mask opening; SilkToSolderMaskClearance rule, whose
 `CLEARANCETOEXPOSEDCOPPER` TRUE, as on most Altium boards, measures to the pad copper showing through the opening instead), `keep_out`,
 `split_plane_overlap` (two splits of different nets on one internal plane layer partly overlap, so only one net's copper is made
 where they cross: move one outline so the two do not cross; a split wholly inside another is a normal island and is not reported,
 and splits that only touch are fine),
 `silk_to_silk` (silk of two parts, or free text, too close; SilkToSilkClearance), `mask_sliver` (a mask web between
 openings thinner than MinimumSolderMaskSliver, starter 0.05 mm), `hole_to_hole` (drills closer than
 HoleToHoleClearance edge to edge), `net_antenna` (a track end that reaches nothing on its net: route it on or
 `edit.delete` the stub), `no_net` (a warning, not an error: copper drawn on the board, not by a part, that is on no net, one for each
 connected piece with its `items`: `pcb.set_net` puts them on a net and `edit.delete` removes them, each named
 as `{"in": "board", "board": 0, "id": 40}` for `{"item": 40}`; text, pads, dimensions and pours on
 no net are not reported; design.check lists it under the non-blocking `copper_on_no_net`), `unrouted` also lists each piece of a pour whose island removal is off that touches no copper of its own net, with its location and the pour's name: turn island removal on or connect it (on an internal plane join it with a via or pad of its net, or move what cuts it off), `height` (a part's tallest 3D body outside its Height rule), `unpoured_polygon`
 (a pour never poured, out of date or shelved: `pcb.pour.repour`; a polygon whose outline encloses nothing is not reported, `pcb.pour.list` has it as `empty`), `pour_blocked` (a warning: a pour that can never fill, as pours of other nets above it cover all of it: `pcb.pour.unblock`, then repour), `net_length` (a routed net's length, the shortest way from pad to pad with via heights, outside its Length rule's MINLIMIT or MAXLIMIT), `via_size` (a via outside its RoutingVias rule's sizes; a rule from Altium that allows via templates instead, `USEVIATEMPLATES` TRUE, is not checked and not among `rules`), `via_under_smd` (a via inside an SMD pad, only under a ViasUnderSMD rule with ALLOWED false; the scope picks the pad, not the via), `via_count` (a net with more vias than its MaximumViaCount LIMIT), `smd_to_corner` (a track turning too soon after an SMD pad; SMDToCorner DISTANCE), `smd_neck_down` (a track wider than SMDNeckDown PERCENT of its pad), `polygon_connect` (a pad or via on a pour's net joined to it by fewer thermal spokes than the pour's relief asks, default 4 of 10 mil; a track, arc, via or region of the net that leaves the pad and reaches the pour or other copper of the net counts as an entry, as wide as it is; move the copper that blocks a spoke, add a track to the pad, connect it solid, or relax the rule's Conductors; a hole on an internal plane is held to its PlaneConnect rule and reported when less than half its spokes are left), `room` (a part its RoomDefinition rule's scope names that is not wholly inside the room, is on the other side of the board from it, or overlaps a room that keeps its parts outside: move the part with `pcb.component.place` or change the room), `unchecked_scope` (a warning, not an error: a rule whose scope names a component class the board does not have, such as a room placed without `parts`, so it checks no part: make the class with `pcb.component_class.set`, or give the rule another scope with `rules.set`), `permitted_layer` (a part on a side its PermittedLayers rule bans), `parallel_segment` (tracks on different nets side by side closer than a ParallelSegment rule allows), `unconnected_pin` (only under an UnConnectedPin rule: a pad
 on a net that no track, via or pour reaches), `routing_layer` (a track on a layer its RoutingLayers rule turns off),
 `diff_pair` (a differential pair's track off the DiffPairsRouting width for its layer, its two nets closer than
 the minimum gap, or a net running apart from its partner for longer than the maximum uncoupled length, not counting
 the unavoidable fan-in from a pad to where the two sides first run together, on the pad's layer (the track may pass through other pads of its net; nothing is left out of one that gets there through a via or never does; at most the distance to the partner pad, and never more than 5 mm): route it with `pcb.route.diff_pair`;
 a pair rule with DRCCHECK FALSE, as an Altium board whose batch check leaves pair rules out has, reports
 nothing and still keeps the Width rule off its tracks; once a board has any pair of its own (`pcb.diff_pair.set`), nets only named like
 a pair are judged by the Width rule: `pcb.diff_pair.set {"auto": true}` adds them), `matched_length` (a net shorter than the longest under its MatchedLengths rule by
 more than the tolerance, measured as `net_length` is; for a rule with DELAYTOLERANCE, a net whose signal arrives too long before the slowest one's,
 over its copper and the estimated time through its vias, which ignores a via's own capacitance. A stack without a Dk gives an `unchecked_scope` warning instead),
 `missing_layer` (tracks, polygons, regions, text or one-sided pads on a copper layer the stack does not have, one for each layer
 and kind of object: no fab file has them; the message says how to give the board that layer again),
 `import_loss` (pads or vias of the Altium file that CopperCraft cannot hold, such as a square hole or a size for each
 layer: the import's own words, kept with the board until it is imported again, also when those pads are gone. Make its fab files in
 Altium, or tell the user and waive it with `pcb.drc.waive` once those pads are known to be right), and
 `component_off_board` (a warning, not an error: a courtyard or 3D body outside or overhanging the outline; edge connectors
 whose footprint marks the board edge with a Mechanical 14 line, like the starter USB-C, are not reported;
 design.check lists the rest under the non-blocking `courtyards_on_board`). pcb.drc does not report acute corners;
 design.check warns (`acute_angles`, not blocking) where two tracks of one net meet at less than 90 degrees, an acid
 trap a fab may over-etch: reroute the corner as two 45-degree bends.
 `edge_clearance` (BoardOutlineClearance) is copper too near the board edge or a cutout, and also copper that is
 off the board altogether, wholly outside the outline or inside a cutout (`... is off the board`): move it onto the
 board or delete it. An outline or cutout with a gap in it has no inside, so nothing is judged against it.
 `unchecked_scope` is also given for an enabled rule whose scope uses something CopperCraft cannot evaluate (an
 Altium function or property it does not have such as `IsBGA` or `InRoom`, a pad, polygon or differential pair class on a board that has none of that
 kind, or a scope that does not parse): that part counts as false, so the rule may match nothing, or with `not` everything. Rewrite the scope with
 nets, net classes, parts, layers or object kinds (`rules.set {"name": "...", "scope1": "InNet('GND')"}`).
 For a MatchedLengths rule that leaves its nets unchecked, `design.check` names it under `unchecked_lengths`
 with the reason and fix, and the length tuning commands (`pcb.route.tune_length`, `pcb.tuning.suggest`, `pcb.tuning.apply`,
 `pcb.tuning.set`, `pcb.tuning.match_target`, `pcb.tools.equalize_net_lengths`) add `unchecked_lengths` notes naming
 the rule that could not be checked: a scope CopperCraft cannot evaluate does not say which nets it holds, so the note
 says the rule could not be checked rather than guessing whether the net in hand is in it.
 SolderMaskExpansion and PasteMaskExpansion rules are applied pad by pad, in `export.gerbers` and in `mask_sliver`:
 a pad's own expansion first, else the best priority rule whose scope matches the pad
 (`rules.set {"name": "U1Mask", "kind": "SolderMaskExpansion", "scope1": "InComponent('U1')", "values": {"EXPANSION": "0.02mm"}}`),
 else the default (mask 0.05 mm, paste 0), which `export.kicad` writes too, and a new Altium board gets as the rule SolderMaskDefault.
 `export.gerbers` also clears silk off exposed copper the way a fab would and says in `warnings` how much was over pads and how much over vias;
 `reports.silkscreen_cut {"board": 0}` lists each place with what drew it. `pcb.drc` can pass such a board: its rule may be off or measure to the copper. Look at `screenshot {"doc": "board:0"}` and
 `screenshot {"doc": "sheet:0"}`. `screenshot {"doc": "board:0", "view3d": "iso"}` draws the board in 3D (mask, finish,
 silk and a body per component sized by package; `"top"`, `"front"`, `"30,45"` for yaw and pitch in degrees, and
 `"flip iso"` for the underside): check that parts are on the side you meant and nothing tall sits where it should not.
 In the app, 3 (View > 3D Layout Mode) shows the same, 2 goes back, 0 looks straight down and V,B flips the board.

## design.check

 To fill in missing MPNs first, `sch.component.fill_mpns {"preview": true}` shows what its value and package decide, with the `ratings` of each MPN (check the voltage of a capacitor that states none), and `sch.component.fill_mpns {}` fills them in one undo step; `library.mpns` lists numbers that fit a part and `sch.component.set_mpn` sets one by designator.
 Fix and re-run until clean. Before ordering run `design.check {"board": 0}`:
 `"variant": "Lite"` checks another variant than the active one. `ready: true` means outline, ERC, DRC, routing, annotation, one designator per part, schematic sync, placement, keepouts and current pours (no export refused for a stale one) all pass; a missing MPN warns (`mpn`, non-blocking) and the BOM still writes;
 each failing check carries a `fix`, its `count`, and its first 50 problems; when there are more, `more` says how many, and `"limit": 0` lists them all. Each also has `title` (what is wrong, naming the parts) and `advice` (what to do, in plain words). Schematic sync covers the value (or the Comment standing in for it), order numbers and DNP: after `sch.set_param` on a
 part that is on the board, run `pcb.update_from_schematic` again. A net with the same pins but another name on the board
 is only a warning (`net_names`); rules and net classes go by name, so update the board before relying on them.
 `unchecked_lengths` names each MatchedLengths rule CopperCraft could not check, with the reason and what to do
 next (a scope it cannot evaluate, such as an Altium `InxSignalClass`, or a delay rule whose stack has no Dk):
 the rule may hold nets that `matched_lengths` does not list. It is a warning, not blocking; rewrite the scope
 with `rules.set` or set the dielectric Dk (`pcb.stackup.layer`), then run design.check again.
 Read `import_age` even when `ready` is true, as it is only a warning: an older CopperCraft imported this board, or a board on
 the panel, from Altium and may have read its copper or solder mask wrongly. Import the project again before making fab files.
 Changes made here since must then be made again, so tell the user first. The fab exports, `vcs.release` and export sets go ahead.
 Some Altium pads and vias cannot be held yet (inner layers of different sizes, copper off the hole's centre, square holes, vias of
 different diameters), and files made here would build them wrong. So `export.gerbers`, `export.nc_drill`, `export.ipc2581`, `export.kicad`,
 `vcs.release` and an export set with Gerber, drill or IPC-2581 outputs write nothing on such a board or a panel of it: the error names the pads.
 Make those files in Altium from the original project. `"export_anyway": true` writes them as they are, so pass it only when a person has
 agreed to those pads being wrong. A script that exported such a board before now fails until it does one or the other. Drawings, the
 BOM, pick and place, netlists and STEP go ahead.
 `no_3d_model` lists the parts that have no 3D model. It is for information, not a problem: the board can be ordered as it is.
 Their shape in the 3D view and in STEP files is made up from the footprint's name and outline (a plain grey block when the
 name does not say what the part is), so give a part its model before a case is designed round it.
 `examples/usb_led_board.json` is a complete USB-C, LDO, LED and button board
 built this way (pours, holes, text, design.check, outjob.run).

For drawing style (not an electrical check, and not part of ERC or design.check), run `sch.style.check {sheet?}` after drawing: it lists findings with `fix` and `counts` for supply and ground direction, active-low names, portrait sheets, interface signals that need a harness, supply names, off-grid pins and wires, sheets outside the hierarchy and backwards ports.

## Electrical rule waivers

- Use `sch.place.no_erc {pin: "J1.A8"}` to mark a pin as open on purpose: with no `violation` the marker suppresses everything at that spot. Add `violation: "pin_conflict"` or another electrical kind reported by `sch.erc` to waive only that kind, or a list of kinds. Change a placed marker with `sch.set_property {sheet, id, name: "violation", value: "no_load"}` (`""` for everything). A marker at `{sheet, at}` on a blanket edge applies the same rule inside the blanket. Rule-specific waivers are stored in the native project and omitted from Altium and KiCad exports.
- Every `sch.erc` violation has `kind`, `title` (the kind in words), `message`, `fix`, `at` (nanometres), `items` and `objects`. Besides pins and nets it checks, each at the object's own place:
  - labels and wires: `floating_net_label`, `floating_power_object` (on no wire or pin end), `unconnected_wire` (a wire end on nothing; a wire with a net label, power port or port is a named stub and is fine);
  - buses: `bus_range_syntax` (`D[0.7]`; write `D[0..7]`), `bus_illegal_range` (negative index, or more than 4096 nets), `bus_ordering` (`A[0..7]` and `A[7..0]` on one sheet), `bus_index_out_of_range` (label `D9` on a wire entering bus `D[0..7]`), `bus_wire_mismatch` (an error: a wire ending on a bus with no bus entry, or a wire named like a bus), `bus_mixed_labels` (`D[A..C]` beside `D[0..7]`), `bus_short` (an error: a port or sheet entry joins two nets of one bus; see Buses), `bus_type_mismatch` (a bus that is an output at its sheet entry and an input at the port below, or the like; unspecified is never a mismatch);
  - nets: `net_short` (two names on one net), `net_name_spelling` (one name with different capital letters: `clk` and `CLK` are one net; spell it one way, or rename one if they are two nets), `corner_on_wire` (a wire corner on the side of another net's wire, which do not join), `duplicate_nets` (two separate nets with one name), `pin_on_two_nets` (one pin number wired differently on two units), `no_driving_source` (an input that reaches only passive parts), `no_load` (an output nothing receives), `hidden_net_added` and `hidden_pin_joined` (what hidden pins connect by name; on a sheet made in CopperCraft a hidden pin named only digits, like `1`, makes no net by its name and is reported as `unconnected_pin` unless marked no-connect), `diff_pair_unconnected_pin` (one net of a pair reaches a part and the other does not) and `diff_pair_wrong_pin` (the other is on the part, but not on the pin of the pair);
  - directives: `floating_directive` (tip on no net, no bus with a range name and no blanket edge; or a blanket with settings that covers no net), `net_parameter_no_name`, `net_parameter_no_value`, `parameter_type_conflict` (an error: two directives give one parameter of a net two types), `parameter_value_conflict` (two directives give one net two values), `diff_pair_missing_positive` / `diff_pair_missing_negative` (errors: one side only makes no pair), `diff_pair_polarity_inverted` (positive net on a pin named like `D-`), `diff_pair_multiple` (error);
  - hierarchy: `missing_child_sheet` (error), `ambiguous_sheet_path` (the symbol's file name fits several sheets; write the file with its folder, as `B/Top.SchDoc`), `sheet_name_clash`, `sheet_symbol_duplicate_entry`, `circular_sheets` (fatal: a sheet that contains itself), `port_not_linked` (a port on a child sheet with no sheet entry above; not for off-sheet connectors or when the net scope makes ports global), `multiple_top_level` (name the design's top with `sch.set_top_sheet`), `duplicate_project_files`, `duplicate_ports`;
  - harnesses: `harness_missing_type`, `harness_unknown_type`, `harness_conflicting_definition` (all three fatal), `harness_type_syntax`, `harness_on_wire` and `harness_on_bus` (a harness meets a wire or bus, or a port or sheet entry whose other side is on a harness has a wire or bus on this side), `bus_on_harness` (a bus, or a name such as `D[0..7]`, on a harness), `harness_invalid_connection` (a line ends on a connector's box away from its entries, or a wire is on its exit), a harness between ports and sheet entries that reaches no connector (also `harness_missing_type`), `harness_unconnected_entry` (wire or label every entry, or waive it). A bus on an entry such as `D[0..7]` joins the bus on the same entry at the other end bit by bit; when the ranges differ or one end is a wire they stay apart, and a `netlist` violation says so at the entry;
  - symbols: `component_duplicate_pins`, `extra_mode_pin` and `missing_mode_pin` (a part imported from Altium whose Alternate display mode has other pins than Normal; the netlist has those of the mode shown), `pin_visibility_mismatch`, `hidden_pin_mismatch`, `off_grid` (a part, port or power port on neither a 10 mil nor a 0.1 mm grid), and `duplicate_sub_parts` (error: one unit of a multi-unit part placed twice).
- To waive one of these, place the marker at the violation's own `at` with its kind: `sch.place.no_erc {"sheet": 0, "at": [x, y], "violation": "floating_net_label"}`. `violation` can be a list. A marker with no `violation` waives every kind at its spot. `violation: "connections"` waives all the pin and wiring kinds at that point. A marker on a wire or bus away from a pin end covers the whole wire or bus, and on a wire also what is reported about its net, such as `net_short`. `sch.erc {"show_suppressed": true}` adds a `suppressed` array with what the markers waive; those are not in `violations` or the counts.
