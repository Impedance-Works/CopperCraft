# Making something faster

The same steps for anything slow. `scripts/bench/perf.py` does the measuring, the profile and the proof;
[benchmarks.md](benchmarks.md) has the public boards, how to fetch them and the release speed check.

## The command

```sh
scripts/bench/fetch.sh limesdr-pcie
CARGO_PROFILE_RELEASE_STRIP=false cargo build --release -p coppercraft -p coppercraft-cli
python3 scripts/bench/perf.py drag --new target/release/coppercraft                       # measure
python3 scripts/bench/perf.py drag --new target/release/coppercraft --profile             # where the time goes
python3 scripts/bench/perf.py drag --old before/coppercraft --new target/release/coppercraft --keep out  # compare
```

| Action | What is timed |
|---|---|
| `drag`, `click`, `pan` | Frames in the app. `--doc N --at x,y` for a sheet, `--steps` to set up (a view mode, a tool) |
| `zoom`, `hover`, `route`, `pair` | Frames too: the wheel from the whole board to `--at` and back (give `--frames 121`), and the pointer moving with nothing, a track or a pair in hand. `--at x,y` is a pad to start from, `--zoom` how close to look first |
| `open` | From starting the app to the board drawn |
| `steps` | Any `COPPERCRAFT_CLICKS` steps, one by one: `--steps "cmd:pcb.place.via;2000,1500"` |
| `via`, `repour`, `drc` | The command, on the command line |
| `script` | Your own command script: `--script steps.json` |

Boards: `--board dense` (LimeSDR-PCIe, the default), `large` (AFC v3.1) or a folder of the benchmark cache.
The build before is a release build of the commit you branched from: copy it aside before you build yours.
`CARGO_PROFILE_RELEASE_STRIP=false` keeps the function names a profile needs, and does not change speed.

## The steps

1. **Reproduce it on a public board and write the number down.** If no action fits, `steps` or `script`
   will. A slowness nobody can repeat cannot be shown fixed.
2. **Find where the time goes before changing anything.** Frame actions print the mean ms of each stage
   (command, view, ratsnest, drawing, checks). `--profile` samples the build and lists the top functions.
   To time a stage that is not listed, add `let _t = stages::time("name");` in the app
   (`apps/coppercraft/src/shell/stages.rs`). It costs nothing outside a timing run.
3. **Name the cause and prove it.** One sentence: "each drag step cuts every pour into triangles again".
   Prove it: the profile shows that function on top, or leaving the work out for a moment gives back the
   time. A guess that fits is not a proof.
4. **Choose the fix in this order.**
   1. Don't do the work.
   2. Do it once and keep it.
   3. Do it only for what changed.
   4. Do it off the drawing thread.
   5. Only then make the work itself faster.
5. **A kept result must equal one made from nothing.** Test it after every kind of edit, with undo and
   redo, a drag, Esc and a delete. Compare everything that is drawn or picked from, not just the count.
6. **Compare the two builds** with `scripts/bench/perf.py` (`--old` and `--new`), on the action and
   on whatever else runs the code you changed. Then run `scripts/bench/release_check.py`.
7. **Prove the output is the same.** `perf.py` does it in the same run: pictures for frame actions;
   violations, Gerbers and the saved project for commands. `--keep` leaves them to look at. A faster wrong
   answer is not a fix.
8. **Keep it from slipping back.** Add a test that counts the work (below). Tell the reviewer which limit
   in `scripts/bench/limits.json` can now be lowered, and by how much.

## Reading the numbers

- The Mac is nearly always busy. **Instructions and CPU time** are the main evidence; frame times are
  what the person feels, so give both. For frame actions they are the cost of the frames alone: a run of 2
  frames is taken off.
- A difference counts only when no run of one build reaches into the runs of the other, and the medians are
  more than 5% apart (instructions 2%, memory 3%). Anything else is `noise`. If it should not be, raise
  `--rounds`.
- `longest frame` is one frame: never judge from it.
- Instructions count every core. Work moved to another thread makes the frame shorter and the count no
  smaller.

## A test that counts work, not time

A timed test fails on a busy machine and passes on a fast one, so pull request checks have none. Test that
the work is not done. From the faster dragging, in `crates/coppercraft-view/src/reuse/tests.rs`:

- `a_drag_cuts_no_pour_again`: drag a part, then check that each pour's triangles are still at the same
  address, so nothing cut them again.
- `a_kept_cache_is_the_one_built_from_nothing`: after drags, drops, Esc, undo, redo, repour, a part moved
  to the other side and deletes, the kept cache equals a new one in all it draws and picks from.

The same shape fits other work: the object is still the shared one (`Shared::same`), a counter the test
reads did not move, a list of what was redone holds only what changed.

## Worked example: dragging a part on a big board

Seen: while dragging a part, a frame took 40 ms on LimeSDR-PCIe and 140 ms on AFC v3.1.

Cause: a drag step did work for the whole board. The ratsnest copied a board to compare it, picking
outlined every part again, and the board cache was built again.

Fix (do it only for what changed): compare the two boards without copying one, outline only the parts
that changed, and put only what moved into the cache.

Measured with `perf.py drag`, release builds, 5 runs each on a busy M1 Max, medians:

| | LimeSDR-PCIe | AFC v3.1 |
|---|---|---|
| frame (ms) | 40.1 -> 22.1 | 140 -> 87.6 |
| canvas stage (ms) | 27.7 -> 9.9 | 93.1 -> 39.9 |
| CPU per frame (ms) | 49.6 -> 31.4 | 148 -> 108 |
| instructions per frame (M) | 390 -> 270 | 1,048 -> 818 |

These frame times are older than the `upload`, `encode` and `gpu` stages and leave that time out, so
don't set them beside newer ones.

Guard: `a_drag_puts_only_what_moved_into_the_cache` and `what_is_kept_for_picking_is_what_one_built_from_nothing_has`.

## Report

A few lines in the pull request:

```
Action: drag, LimeSDR-PCIe, M1 Max, 5 runs each, busy machine
Before -> after: frame median 40.1 -> 22.1 ms, instructions per frame 390 -> 270 M, peak memory 701 -> 548 MB
Cause: <one sentence>. Proof: <profile line or experiment>
Fix: <which of the five>
Same result: <what perf.py said>
Guard: <the test>; limit that can be lowered: <name, from, to>
```

## Traps already met

- **A busy Mac.** Other agents build all day. Run both builds in turn (`perf.py` does), never one after the
  other on different days, and never trust one run.
- **Thread starts can cost more than the work.** A scoped thread or a parallel map over a handful of items
  runs on every frame of a drag. Look for `pthread` in the profile.
- **A test that skips still says ok.** Tests that need a board or KiCad return early when it is missing.
  Read the output (`--nocapture`) before calling a change tested.
- **A click replay is not always repeatable.** `perf.py` runs the old build against itself first and says
  so; then a difference between builds proves less, and the pictures need looking at.
- **A picture can differ in the document tab strip alone.** On a project with many sheets the strip may
  still be scrolling when the picture is taken, so `perf.py` reports a difference one build also has with
  itself. Look at the pictures (`--keep`) before believing it.
- **A drag that grabs nothing times nothing.** The app says `nothing to drag`; give `--at`.
- **Boards are drawn from buffers kept on the graphics card** (`crates/coppercraft-view/src/gpu.rs`), so what
  a board costs to show is in the `gpu` stage, not in `drawing` or `triangles`. Start the app with
  `COPPERCRAFT_PLAIN_BOARDS=1` to have egui draw them as it does where there is no graphics card: for
  comparing the two, or when a driver draws boards wrong. Both must give the same picture;
  `BOARD_PICTURES=<a folder> cargo test -p coppercraft-view gpu` saves pairs to look at, and
  `cargo test -p coppercraft-view every_graphics_driver -- --ignored` tries each driver of the computer.
  A timing run prints which of the two drew the boards, and why if it was egui; so does the frame timer's
  tooltip. `COPPERCRAFT_SCALE=0.5` shows on a 2x screen what a 1x screen shows.
- **Stripped builds** give a profile with no names, and `perf.py` runs on a Mac only: build there.
