# AGENTS.md

Guidance for AI agents working in this repository, and the rules that keep CopperCraft good for AI agents that use it. CopperCraft aims to be the default PCB tool for agents: someone who does not know how to design a board should be able to describe one and get fab files. Every change here should make that easier, or at least not harder.

## Two kinds of agent

1. **Agents that develop CopperCraft** (you, editing this repo): read "Working in this repo".
2. **Agents that design boards with CopperCraft** (through `coppercraft-cli` or the MCP server): their guides live in `crates/coppercraft-mcp/skills/`. When you add or change a command, update those guides in the same change. `workflow.md` is read first and stays under 10 KB: detail goes in the guide for its task (a test checks the sizes).

## Working in this repo

All work happens on GitHub: issues, branches, pull requests and releases. Make a branch from `staging` for each task, one task to a branch, and open a pull request into `staging` when its tests pass. Name the issue it closes (`Fixes #<n>`) and say how you tested it. Two checks must pass before it merges: **All tests**, and **Clippy and limits**, whose limits only ever go down. `staging` goes into `main` for a release, with one review by someone who wrote none of it. [CONTRIBUTING.md](CONTRIBUTING.md) says what we can take from outside now.

```sh
cargo build                       # whole workspace
cargo test --workspace            # all tests
cargo clippy --workspace --all-targets
./target/debug/coppercraft-cli commands --json   # every command, with example params
./target/debug/coppercraft-cli run examples/led-board/design.json --strict   # exit 1 if its ERC, DRC or design.check steps find errors
```

- Rust 2024, `unsafe_code = "forbid"`, workspace lints. Keep code compact and match the style around it.
- Units are integer nanometres, Y up, angles in degrees counter-clockwise. Never store floats for positions.
- The desktop app takes headless screenshots for checking UI work: `COPPERCRAFT_SHOT=out.png [COPPERCRAFT_DOC=1] [COPPERCRAFT_KEYS="P,W"] [COPPERCRAFT_CLICKS="x,y;r"] ./target/debug/coppercraft <project or script>`. Look at the picture before saying a UI change works. Give such a run a temporary `HOME` (`HOME=$(mktemp -d)`): `COPPERCRAFT_HOME` does not move the app's data folder, so without it the run writes into your own, where copies of the Altium files are kept. The same goes for automated CLI runs: opening an Altium project unpacks its originals there. A `COPPERCRAFT_CLICKS` step the runner cannot read stops the run before any step, prints the fix and exits with status 2. Automated runs (any of those variables, or `COPPERCRAFT_NO_PROMPT=1`) skip autosave, crash recovery and the unsaved-changes prompt.
- Commit messages describe the change, without AI attribution lines.
- Something slow is found and fixed by the steps in [docs/performance.md](docs/performance.md), with `scripts/bench/perf.py`.
- Look for an existing function before writing one, and share code instead of copying it.
- Private design files never go into the repo. `COPPERCRAFT_CORPUS` points the tests at a folder of your own designs, and tests print only counts and pass/fail, never their contents.
- A test that cannot run because the machine lacks a program, file or folder calls `coppercraft_skips::skip(test, lacks)`; `COPPERCRAFT_NO_SKIP=1` makes any skip fail.

## The rules that make CopperCraft agent-friendly

### 1. Everything is a command
Every change to a design goes through `coppercraft_engine::Session::run(id, params)`. The GUI, the CLI, scripts and the MCP server all call the same commands. Never mutate the project from the app directly: add a command instead.

A command has:
- an id like the command names in `apps/coppercraft/keymap/` (`sch.place.wire`, `pcb.route`, `export.gerbers`), matching the keymap id when the app has a menu item for it;
- a title (the menu text) and one or two sentences of help written for someone who has never used an EDA tool;
- an example params object that actually runs (a test checks every example parses);
- `edits: true` if it changes the design, so it is undoable and snapshotted.

### 2. Inputs are forgiving, outputs are exact
- Lengths accept nanometre numbers or strings with units: `"0.25mm"`, `"10mil"`, `"2.54mm"`.
- Points are `[x, y]`; pins are `"R1.2"`; layers and nets by name.
- Sensible defaults for everything optional (designator `R?` then annotate, board 0, layer from the pad).
- Results are JSON with the ids that were created, so the next step can refer to them.

### 3. Refuse with the fix
An error must say what is wrong and what to do next, in plain words, naming the objects:
`R1.1 is on VIN and D1.1 is on GND`, `no component R3 on the board (update the PCB first)`, `the board has no outline (Design > Board Shape first)`.
A failed command changes nothing (the session restores its snapshot). Never leave a half-applied change.

### 4. Check, don't trust
Agents cannot see the board the way a person does, so give them checks:
- `pcb.drc`, `sch.erc` and `design.check` return violations as JSON with locations and object references.
- `screenshot` renders any sheet or board to PNG for vision-capable models.
- Netlists and diffs are available as data.
When you add a feature, add the check that proves it worked.

### 5. Text files, stable ids
Design files are text: one header line, then one canonical JSON line per object sorted by its stable `Id`, keys in a fixed order. Saving twice gives identical bytes; changing one object changes one line. Keep it that way: it is what makes agent edits reviewable in git and lets two people (or agents) merge their work.

### 6. Never guess hardware
A footprint or symbol drawn from memory is unverified. Parts carry their datasheet and verification status, and unverified parts are flagged in checks and the BOM. Do not mark a part verified unless it was checked against the manufacturer datasheet named in the part. [Verifying parts](docs/verifying-parts.md) says how.

### 7. The wording, layout and artwork are our own
Write our own words for menus, panels, messages and help, and draw our own icons. Never copy text, icons or artwork from another PCB program. Other programs appear as file formats we read and write, and as keyboard presets. Release builds hide unbuilt features; dev and beta builds show them with a **Soon** badge (`apps/coppercraft/src/shell/soon.rs` lists the built ones).

## Where things live

- `crates/coppercraft-engine/src/commands.rs`, `commands/design.rs`: command definitions (`cmd!` macro).
- `crates/coppercraft-model`: the design model and file formats.
- `crates/coppercraft-ui`: controls and looks that know nothing of the app: the popup every dialog is (`popup`), panel and property rows, the icons (`ui/icons.txt`), the accent.
- `crates/coppercraft-view`: how the app draws sheets and boards and finds what is under the pointer. It knows nothing of the Shell; what it takes from the user's preferences comes in through `USER_COLORS`.
- `crates/coppercraft-shapes`: where a board object lands, on which copper layers and what it covers there, plus board text and fonts. Gerbers, DRC, pours and views all start from it; do not work out a pad's or hole's shape anywhere else.
- `crates/coppercraft-parts/src/cclib.rs`: the `.cclib` single-file library format (parts with shared symbols and footprints); `<project>.cclib` beside each `.ccprj` is the project's own library.
- `crates/coppercraft-parts`: components and the parametric starter library (`generate.rs`).
- `apps/coppercraft/ui/*.txt`: menus, Tool Bar and panels as data.
- `apps/coppercraft/keymap/altium.toml`: shortcut chords to command ids.
- `crates/coppercraft-mcp/skills/*.md`: guides for agents that use CopperCraft.
- `examples/`: scripts that build complete boards; each one is also a test.
