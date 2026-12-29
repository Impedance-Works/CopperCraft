# Bent tuning example

A small synthetic board for looking at a placed sawtooth tuning pattern in the app and checking that editing its amplitude keeps the routing around it intact.

Run `design.json` to build the project:

- The board is 70 mm x 40 mm centred on `(0, 0)`.
- `TP1` is at `(-1000mil, 0mil)` and `TP2` at `(500mil, 500mil)`.
- The `TUNE` route runs from `TP1` to `(0, 0)` on the horizontal, then turns 45 degrees up-right to `TP2`.
- `pcb.route.tune_length` targets the route from `TP1` to `TP2` (through the horizontal track `item` 5 placed by the earlier `pcb.place.line`) with explicit `from` and `to` points across the bend. It places one editable sawtooth pattern on the whole unbranched run: single side on, mitered 45 degree corners, miter 30%, amplitude 1.2 mm, spacing 0.6 mm, target 47.7 mm.
- The pattern's straight run is the two route segments meeting at **`(0, 0)`**: from **`(-25.4mm, 0)`** (`TP1`, `-1000` mils) along the horizontal and then up-right to **`(12.7mm, 12.7mm)`** (`TP2`, `500` mils). Its `bends` list is `[[0, 0]]`, and there is room to raise or lower the amplitude while the bend stays in place.

## Checking it in the app

After building (`cargo build`), open the script:

```sh
./target/debug/coppercraft examples/bent-tuning/design.json
```

Use the board document (index 1 if opened by tab number). Then:

1. Press **T**, then **R** to start Interactive Length Tuning (Altium keymap).
2. Left-click any copper of the pattern, such as its start at **`-1000, 0` mils** (`TP1`) or its diagonal part near `TP2`.
3. The Properties panel should show Sawtooth, Mitered lines, Miter 30%, Single Side on, Amplitude 1.200 mm and Target 47.700 mm.
4. Press **2** to raise the amplitude by one track width to 1.400 mm: the preview redraws across both straight parts of the run, still single-side and mitered, while the 45 degree bend at `(0, 0)` stays in place. (Press **1** to lower it to 1.000 mm for more, shorter teeth.)
5. Press **Enter** (or left-click) to keep the edit as one undo step, or **Esc** to cancel it. Undo with Ctrl+Z.

The script is opened in memory and is not saved; no project or KiCad original is written.

For a native screenshot of the live preview at 1.400 mm, using document clicks in mils:

```sh
COPPERCRAFT_SHOT=bent-tuning.png COPPERCRAFT_DOC=1 \
  COPPERCRAFT_CLICKS="k:T;k:R;-1000,0;k:2" \
  ./target/debug/coppercraft examples/bent-tuning/design.json
```

Add `;k:Enter` after `k:2` to capture the pattern after the edit is committed instead of the live preview.
