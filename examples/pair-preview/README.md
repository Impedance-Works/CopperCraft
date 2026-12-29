# Pair preview fixture

Small synthetic fixture for #236 live differential pair GUI acceptance. `design.json` builds only
an unrouted two-layer board from commands: no `pcb.route.*`, `project.save`, export or outjob step,
so it writes no files and uses no external data.

## Geometry and rules

All lengths are integer nanometres internally; the comments give the exact mil clicks from
`1mm = 39.37007874015748mil`.

- Board outline: 30mm x 20mm, `(0,0)` to `(30mm,20mm)`.
- Four free top-layer footprint pads (`pcb.place.pad`, `crates/coppercraft-engine/src/commands/board_edit.rs:223`),
  each 1.0mm x 0.3mm rect, layer 0:
  - P1 `D+` at `(4mm, 9.75mm)` = `(157.480315, 383.858268)` mil
  - N1 `D-` at `(4mm, 10.25mm)` = `(157.480315, 403.543307)` mil
  - P2 `D+` at `(24mm, 9.75mm)` = `(944.881890, 383.858268)` mil
  - N2 `D-` at `(24mm, 10.25mm)` = `(944.881890, 403.543307)` mil
- The pair is declared explicitly with `pcb.diff_pair.set`: name `D`, positive `D+`, negative `D-`.
- `Clearance`: `GAP` and `GENERICCLEARANCE` 0.15mm, so the 0.5mm (19.685039mil) pad pitch is clear.
- `DiffPairsRouting`: gap min/preferred/max 0.3mm; top-layer width min/preferred/max
  0.15mm/0.2mm/0.25mm. `rules_with` in `crates/coppercraft-route/src/pair.rs` takes
  `TOPLAYER_PREFWIDTH` = 0.2mm and `MOSTFREQGAP` = 0.3mm. `half_pitch` in
  `crates/coppercraft-route/src/pair_shape.rs` offsets each trace by `(width + gap) / 2 + 2nm`
  = 0.25mm from the centreline, so the preview traces land on y = 9.75mm and y = 10.25mm, matching
  the pad centres. Pair centreline y = 10mm = 393.700787mil.
- One pushable obstacle on `GND`: a 0.2mm track (`pcb.place.line`,
  `crates/coppercraft-engine/src/commands.rs:1041`) through
  `(10,13) (10,11) (10.7,10.3) (19.3,10.3) (20,11) (20,13)` mm, with GND free pads G1 and G2 at
  `(10mm,13mm)` and `(20mm,13mm)`. In mils: `(393.700787,511.811024)`,
  `(393.700787,433.070866)`, `(421.259843,405.511811)`, `(759.842520,405.511811)`,
  `(787.401575,433.070866)`, `(787.401575,511.811024)`. The lower horizontal leg at y = 10.3mm
  lies across the straight pair corridor; its ends are clear on GND pads, so Push Obstacles can
  reroute it around both traces (the same U-shaped obstacle layout as
  `crates/coppercraft-route/src/pair_tests.rs` `a_pair_that_switches_from_stop_to_shove_pushes_the_obstacle_clear_of_both_traces`).
- The script stops before routing, so each of `D+` and `D-` has two unrouted pads.

## Headless keys and clicks

Use `COPPERCRAFT_DOC=1`: the script creates sheet tab 0 and PCB tab 1 (`docs/agent-workflow.md`
uses the same index for `examples/usb-4layer/design.json`). Pin `COPPERCRAFT_KEYMAP=altium`:
`apps/coppercraft/keymap/altium.toml:181` binds `Shift+R` to `pcb.route.cycle_conflict_mode`,
while `apps/coppercraft/keymap/kicad.toml:373` binds `Shift+R` to rotate selection.

Dev click syntax is from `apps/coppercraft/src/shell/dev.rs:1-33`: `cmd:<id>` runs a command,
`x,y` is a left click, `@x,y` moves the cursor only, `k:<key>` presses a key and `r` right-clicks.
All points are document mils, Y up. Tool command: `cmd:pcb.route.diff_pair` (command id
`pcb.route.diff_pair`, Altium chords `U,I` and `P,I`, menu Route > Interactive Differential Pair
Routing).

### A. Rule width/gap preview before the obstacle

```sh
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@314.960630,393.700787"
```

Left click starts on P1 (`D+`, 4mm/9.75mm); cursor moves to `(8mm,10mm)` before the obstacle.
The live readout should show Width / gap `0.2 / 0.3 mm`, with no thinning.

### B. Live preview pushing the obstacle (Shift+R)

```sh
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@866.141732,393.700787;k:Shift+R"
```

Cursor is `(22mm,10mm)` past the obstacle. Default mode is Walkaround (`MODES[0]`,
`apps/coppercraft/src/shell/live_route.rs`); one `Shift+R` cycles to Push Obstacles (`MODES[1]`),
and the preview pushes the GND track clear of both traces. `(22mm,10mm)` is not on the far pads,
so the Width / gap line stays in the readout. If the preset cannot be pinned, replace
`k:Shift+R` with `cmd:pcb.route.cycle_conflict_mode`.

To put the cursor on the far pads instead (preview lands and the readout switches to Apart at ends):

```sh
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@944.881890,383.858268;k:Shift+R"
```

### C. Fix a corner, then cancel / right click

```sh
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@866.141732,393.700787;k:Shift+R;866.141732,393.700787;r"
```

The left click fixes a corner at `(22mm,10mm)`. `r` right-clicks at the current cursor and cancels
like Altium: with a live pair it commits the fixed corner and returns to the pair tool. `k:Esc`
(`app.cancel`) is equivalent. To leave the tool too, add a second `r` or `k:Esc` (`r;r` or
`k:Esc;k:Esc`).

To cancel a preview without writing copper, leave out the fixing click:

```sh
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@314.960630,393.700787;k:Esc"
```

That calls `pair_finish` with no fixed corners, so `live_pair` clears and no copper is added.
`r` may be used instead of `k:Esc`; `r;r` leaves the tool.

### D. Finish the pair on the far pads

```sh
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@944.881890,383.858268;k:Shift+R;944.881890,383.858268"
```

The left click at `(24mm,9.75mm)` lands the pair on P2/N2 and commits it through
`pcb.route.diff_pair`. Do not append `r` in the same click string: the engine job is asynchronous,
so a right click before it settles asks to finish again.

A complete headless capture looks like:

```sh
COPPERCRAFT_SHOT=pair-preview.png COPPERCRAFT_DOC=1 COPPERCRAFT_KEYMAP=altium \
COPPERCRAFT_CLICKS="cmd:pcb.route.diff_pair;157.480315,383.858268;@866.141732,393.700787;k:Shift+R" \
./target/debug/coppercraft examples/pair-preview/design.json
```

Existing example test filters (this fixture has no source reference, so `examples_ready` does not
include it):

```sh
scripts/agents/chk test -p coppercraft-engine --test engine examples_ready
scripts/agents/chk test -p coppercraft-engine --test engine diff_pair::live_pair_preview_and_commit_keep_rule_width_and_gap_without_thinning
```
