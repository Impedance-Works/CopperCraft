# Wiring: sheets, placing parts, power ports, wires, net labels and ERC

## Sheet and parts

**Project and sheet.** `project.new {"name": ...}`, then `sch.sheet.add {"name": "Main"}`. `project.font {"font": "Inter"}` sets the project's font for its sheets and new board text (`"stroke"` for none).
**Place parts.** `sch.place.part {"sheet": 0, "part": "RES-0603", "at": ["1700mil", "1200mil"], "value": "1k"}`.
To put a two-pin part (resistor, capacitor, LED) into a wire that is already there, place it on the wire with both pins and give
`"inline": true`: the piece of wire between the pins is taken out, so each pin has its own net, and `wires_split` names the wire
and the ids left. Without `inline` the wire stays, the part is shorted out and `warnings` says so. Only a part that comes to
the wire is cut in: one that had both pins on it already (moved along it, or by nothing) is left, so move it off and back on.
The wire is left too when a junction, label, port, other pin or other wire joins it between the pins, when two wires meet there,
when it was drawn to the part's own pins, and when a No ERC mark is on a pin. `shorted` and `warnings` name every part left with
a wire over both pins, and one that was cut in but has its pins on one net another way (a loop, the same label on both sides).
Left without a word: a wire under a No ERC mark between the pins, anything under a compile mask, headers and connectors (their
pins point the same way) and parts with more pins.
`edit.move`, `sch.drag`, `edit.paste`, `edit.paste_special`, `edit.paste_array` and `edit.duplicate` take `inline` too.
Leave designators out; `sch.tools.annotate {}` numbers them (R1, R2, ...); it takes `order` (up_then_across, down_then_across, across_then_up, across_then_down), `start_index`, `suffix`, `sheets`, `only` (unannotated, all, or reset: back to `R?` without numbering) and `preview: true` to list the changes first. A part with parameter `DesignatorLocked` = true keeps its designator (`sch.set_param {"designator": "R1", "name": "DesignatorLocked", "value": "true"}`, or Lock designator in Properties). `sch.tools.annotation.reset_schematic_designators {}` takes every unlocked number back to `R?` and `sch.tools.annotation.reset_duplicate_schematic_designators {}` does so only for the unlocked parts that share a designator, keeping it on the locked part if one shares it (otherwise the first, top to bottom, left to right), so annotate can renumber. `sch.tools.annotation.force_annotate_all_schematics {}` is annotate with `only: all`: every unlocked part renumbered from 1. `inspect.pins {"designator": "R1"}` gives
each pin's position.

## Power ports and wires

**Power ports.** `sch.place.power_port {"sheet": 0, "at": [...], "net": "GND", "style": "power_ground", "angle": 270}`.
A power port names a net everywhere it touches a wire. Name supplies by voltage with a plus: `+5V0`, `+3V3`, `+1V1`; keep function names (`VBUS`, `VIN`, `VBAT`, `GND`).
**Connect.** `sch.connect {"from": "R1.2", "to": "D1.2"}` wires pin to pin, or pin to a point `["800mil", "1000mil"]`.
`sch.place.wire` draws a polyline; put a `sch.place.manual_junction` where a wire tees into another. With `"inline": true` a
wire drawn right through two-pin parts stops at each one's pins instead of shorting it (a wire that starts or ends on the
part's own pin is left as drawn).
A net label names the net at a wire or pin end: `sch.place.net_label {"sheet": 0, "at": [...], "text": "SDA"}`;
`angle` points it away from that end (0 reads to the right). On a pin whose body is to the right of its wiring end, a label
with no `angle` or `justify` is placed at angle 0 justified `bottom_right`, so its text runs away from the part; any `angle`
or `justify` you give wins.
Overbars (active low) work in net labels, ports, power ports, sheet entries and pin names: `~{FAULT}_OUT` bars a part, a leading
`~FAULT` the whole name, and Altium's `F\A\U\L\T\_OUT` (a backslash after each letter) or `/F/A/U/L/T_OUT` (a slash before each,
from the start of the name, two or more) a letter at a time. `/RESET`, `I/O`, `R/W` and `A/B/C` are plain names. Nets join by the
name as typed: `~{FAULT}` and `F\A\U\L\T\` are two nets, so use one spelling for a net.

## ERC

Check with `design.netlist {}`. A pin left open on purpose (USB D+/D-, SBU, an NC pin) gets
`sch.place.no_erc {"pin": "J1.A8"}` (a USB-C SBU1); then `sch.erc {}` must return `count: 0` (each
violation has a `fix`). By default an unwired Input or supply (`power`) pin is a warning: any other open pin and a net
with one pin are not reported. (Altium says nothing of an open supply pin, so an imported project does not either.) While you draw a new design, ask for all of them:
`sch.erc.set_level {"kind": "unconnected_pin", "level": "Error"}` and the same for `single_pin_net`.
- Ports and footprints in ERC: `port_no_match` (a port name used once, when ports join by name), `unconnected_object` (a port or sheet entry wired to nothing; its level is the `Unconnected` cell of the connection matrix for that type, so an unused input port warns and an output port does not), `connection_problem` (a port sharing a net with a pin or port on its own sheet of a type the matrix reports, at the level of that cell: make the ports and sheet entries that carry a supply `unspecified`, and those on IO pins `bidirectional`), `similar_objects` (the same for two ports or sheet entries of one type, such as two output ports: a marker for `connection_problem` covers it too), `power_scope` (a power port on the net of a port, while another sheet has that supply by power port alone: Altium then keeps the net to that sheet and what the port reaches, while CopperCraft still joins every power port of that name, so carry the supply by one of the two) and `invalid_pin_mapping` (a pin whose number no pad has, an error: read only from the footprint the part goes on the board with, the one chosen in the Footprint Manager or else its library part's; a part in no library is not checked). `sch.erc.set_matrix` also takes `Input Port`, `Output Port`, `Bidirectional Port`, `Unspecified Port`, the same four with `Sheet Entry`, and `Unconnected`. Each can be waived by `sch.place.no_erc` with its kind at the violation's `at`.
- ERC options (Project Options): `sch.erc.options {}` shows the connection matrix (`types` names its rows and columns: 8 pin types, 4 port types, 4 sheet entry types, Unconnected, Power Output) and, for every kind, Altium's name, the same in plain words, its default level and the level in force; `sch.erc.set_matrix {a, b, level}` changes how two pin types on one net are reported (the usual defaults, `pin_conflict`); a regulator's supply output is `power_out` (Power Output), which sources its rail and may feed `power` pins, but clashes with an `out` or another `power_out`; `sch.erc.set_level {kind, level}` sets a violation kind to No Report, Warning, Error or Fatal Error (or Default); `sch.erc.set_options {levels: {kind: level}, matrix: [{a, b, level}]}` changes several at once as one undo step; `sch.erc.reset {section?}` puts `error_reporting`, `connection_matrix` or both back to the defaults (in the app: the Error Reporting and Connection Matrix tabs of Project Options). The defaults are Altium's, but for `Power` against `Unconnected` (we warn of an unwired supply pin) and an IO pin against `Power` or `Power Output` (tying an address or mode pin to ground or a rail is normal, so it is not reported; an Output on a supply still is). An imported Altium project keeps the matrix from its .PrjPcb. A kind at No Report is not looked for (`sch.erc {"show_not_reported": true}` lists under `not_reported` what those would say, and a violation the matrix decides names its row and column in `types`): `overlapping_text`, `overlapping_objects`, `parameter_value_conflict` and `single_pin_net` are off until given a level, and the two overlap kinds are worth turning on when you place things by coordinates. `project.import_altium` reads the levels and matrix the .PrjPcb holds, and `export.altium` writes yours back into it. `sch.erc` reports Fatal Error as `fatal` and counts it as a blocking error.

## Starter parts and USB-C

Starter parts get an orderable MPN and Manufacturer from their value when placed (resistors `"5.1k"`,
capacitors `"1u"`, LEDs `"Red"`, LDOs `"3.3V"`); for anything else give `mpn` (and `manufacturer`) to
`sch.place.part`, or set it later: `sch.component.fill_mpns {}` fills the ones its value and package decide,
`library.mpns {"designator": "C1"}` lists numbers that fit, and `sch.component.set_mpn {"designators": ["C1"], "mpn": "CL10C180JB8NNNC"}` sets one (or `sch.set_param {"designator": "C1", "name": "MPN", "value": "..."}`).
USB-C receptacle (`USB-C-RECEPTACLE-16P`, all pins on its left): pins go by contact number, not signal name (`inspect.pins` lists both):
VBUS `A4B9` and `B4A9`, GND `A1B12` and `B1A12`, CC1 `A5`, CC2 `B5`, D+ `A6` and `B6`, D- `A7` and `B7`,
SBU1 `A8`, SBU2 `B8`, shell `S1`. Connect every one of the repeated pins (`sch.connect {"from": "J1.B4A9", "to": "J1.A4B9"}`).
A data net that ends on two contacts is auto-named after a number (`NetJ1_A6`), which pairs with nothing: put a
net label ending `+` and `-` on the connector side (`CON_D+`, `CON_D-`) so `pcb.route.diff_pair` finds the pair.
USB-C power input (a 5 V sink): the receptacle's CC1 and CC2 pins are real signals, so leave neither open. Hang a 5.1k
resistor from each to ground and the source will supply 5 V; ERC flags an unwired CC pin as `unconnected_pin` once that kind has a level (see above).
Place `RES-0402` twice with value `5.1k`, then (R1 on CC1, R2 on CC2, each pin 1 to a GND port):
`sch.connect {"from": "J1.A5", "to": "R1.2"}`, `sch.connect {"from": "J1.B5", "to": "R2.2"}`,
`sch.connect {"from": "R1.1", "to": ["900mil", "5400mil"]}`, `sch.connect {"from": "R2.1", "to": ["1200mil", "5400mil"]}`,
and `sch.place.power_port {"sheet": 0, "at": ["900mil", "5400mil"], "net": "GND", "style": "power_ground", "angle": 270}` at each point.
`examples/rp2040-min/design.json` does this for a USB-C, ESD, LDO and MCU board.
