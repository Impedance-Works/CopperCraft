# Contributing to CopperCraft

Thanks for helping. CopperCraft is built by people and AI agents together, and it is built for both to use. Read [AGENTS.md](AGENTS.md) too: its rules apply to human contributors as much as to agents.

## In short

1. Find an issue tagged `help-wanted`, or open one and wait for it to be sorted.
2. Comment "I'd like to take this". A maintainer assigns it to you and tags it `claimed`.
3. Branch from `staging`, make the change with tests, and open a pull request into `staging` that names the issue.
4. A maintainer reviews and merges it.

Fixing a typo or a broken link? Skip the first two steps.

## Bug reports and ideas

Use the [issue forms](../../issues/new/choose).

- **Try a finished board.** Work on a copy. Open it, move something and export it, then tell us what broke.
- **Ask for a feature.** Say what you are trying to do, and how you do it today.
- **Do not post private designs.** Issues here are public. Describe the problem, or make a small file that shows it.
- **Security problems** go in a private report: see [SECURITY.md](SECURITY.md).
- **Nothing to run.** Do not post commands, scripts or links to programs for other people to run, in an issue or a pull request.

## Design a board, no code needed

Pick an issue tagged `starter-project`, design your own version of that board in CopperCraft, and report every bug and annoyance you meet. More than one person can take the same board, so you do not have to claim it. The best ones go on the app's Home page with your name on them.

## What the tags mean

Every open issue has one status tag:

| Tag | Meaning | Can I take it? |
|---|---|---|
| `triage` | New. Nobody has sorted it yet. | Not yet |
| `needs-info` | We asked a question and need the answer first. | Not yet |
| `help-wanted` | We want this and nobody is on it. | Yes, claim it |
| `scheduled` | Planned for the release in its milestone. | Ask in the issue first |
| `claimed` | Someone is working on it. | No, but offer to help |
| `later` | A good idea with no release yet. | Ask in the issue first |

Other tags say what it is (`bug`, `enhancement`) and which part of the program it touches (`board`, `routing`, `schematic`, `import-export` and so on). `good first issue` marks small ones that need little knowledge of the code. The [roadmap](ROADMAP.md) shows what each release is about.

**Epics** (`epic`) are bigger goals with a list of smaller issues. Pick an epic you care about, then claim one issue from its list. To lead a whole epic, say so in it and agree on a plan with a maintainer first.

## Claiming an issue

- Claim one issue at a time, and only what you mean to start now.
- Open a draft pull request within 7 days, so others can see where it is going. If there is none, or nothing is pushed for 14 days, the issue becomes free again. Tell us if you need longer.
- If you take over someone's work, keep their commits so they keep the credit.
- We will not quietly fix an issue you have claimed. If we have to, for a release, we say so in the issue first.

**Agree on these in an issue before you write code:** new features, new dependencies, changes to a file format, changes to a default, and anything that moves a lot of code.

## Pull requests

- One issue per pull request, into `staging`. Small ones are reviewed sooner. Have at most two open at a time.
- Fill in the template: what changed and why, how you tested it, and whether a default changes. Add before and after pictures for anything on screen.
- A new board, schematic, library, footprint, 3D model, font or picture needs a row in [docs/file-origins.md](docs/file-origins.md) that says where it comes from and its licence. A check fails without it and prints the line to add.
- The checks must pass. For a new contributor, a maintainer starts them after a first look.
- A maintainer makes the final decision. If the answer is no, we say why, and what could work instead.
- The release notes thank contributors by their GitHub name.

**AI tools are welcome.** You are responsible for the result: understand the change, test it, and answer the review questions yourself. Say in the pull request that AI helped, but leave AI attribution lines out of the commits. We may close a pull request that its author cannot explain.

**We can't accept:**

- Designs that you may not share, such as a customer's board.
- Code, libraries, icons, artwork or help text copied from KiCad, Altium or another program.
- Parts, footprints or test boards that don't say where they come from and under which licence.

Be kind and assume good intent. Harassment or insults get you removed. Report them with our [contact form](https://impedance.works/contact/).

## Build it

```sh
git clone https://github.com/Impedance-Works/CopperCraft && cd CopperCraft
cargo build
cargo test --workspace
cargo run -p coppercraft -- examples/led-board/design.json
```

The [README](README.md#quick-start) lists what to install first. The app pulls SolidCraft's UI crates as a pinned git dependency; the first build takes a while.

A test that needs a program, file or folder this computer lacks says so with `coppercraft_skips::skip`, so it prints `SKIPPED` and is listed by `scripts/ci/skips.py`. Set `COPPERCRAFT_NO_SKIP=1` to make any skip fail, and `COPPERCRAFT_SKIP_LOG=<file>` to write each skip to that file.

## What a good change looks like

- **One idea per change**, with tests. Commit messages say what changed and why.
- **Everything through commands.** A new feature is a command in `coppercraft-engine` first (with title, help and a working example), then a button or menu item in the app that calls it, then a line in the agent skill guides.
- **Checks with features.** If it changes geometry or connectivity, a test proves the result (netlist, DRC, coordinates), and UI changes come with a screenshot.
- **Text formats stay diffable.** Do not introduce binary files or non-deterministic output in design files. Saving twice must give the same bytes.
- **Errors explain the fix.** See "Refuse with the fix" in AGENTS.md.
- `cargo clippy --workspace --all-targets` adds no new warnings.

## Adding a part to the starter library

Parts are generated from parameters in `crates/coppercraft-parts/src/generate.rs`, never drawn by hand. Give the manufacturer part number and datasheet link, and leave `verified` unset unless you have checked the land pattern and pinout against that datasheet. Tests check that every symbol pin has a pad and that pads do not overlap.

## Adding a command

1. Define it with `cmd!` in `crates/coppercraft-engine/src/commands.rs` or `commands/design.rs`, with an id like the command names in `apps/coppercraft/keymap/`, the same as there if it has a shortcut.
2. Parse params with `params::<T>()`; accept units through `Len` and points through `P`.
3. Return JSON with created ids; refuse with a message that names objects and the next step.
4. Add it to `BUILT` in `apps/coppercraft/src/shell/soon.rs` if the app exposes it, so its Soon badge goes away and releases show it. `COPPERCRAFT_RELEASE_VIEW=1` gives a development build the release's view, without anything marked Soon.
5. Add a test, and a line in `crates/coppercraft-mcp/skills/` if agents should know about it.

## Altium and KiCad compatibility

- Altium files must round-trip byte for byte when nothing was edited. Readers keep unknown fields; writers re-encode only edited records.
- Work out file formats from files and public write-ups. KiCad's importer is GPL and belongs to its authors: read it for understanding if you must, never copy from it.
- Never commit private design files. Use `COPPERCRAFT_CORPUS` to point the tests at a folder of your own designs.

## UI

The wording, layout and artwork are our own. Do not copy icons, logos, splash screens, menus or help text from another PCB program.

## License

CopperCraft is under the [GNU General Public License, version 3 or later](LICENSE). There is no agreement to sign. By opening a pull request you confirm that the work is yours to give, or that its licence allows it, and you release it under the same licence. You keep the copyright in your work.

A new dependency needs a licence that `deny.toml` allows. Fonts, icons and example files need their licence beside them, and a row in [docs/file-origins.md](docs/file-origins.md).
