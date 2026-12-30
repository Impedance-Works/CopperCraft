<p align="center">
  <img src="images/banner.png" alt="CopperCraft, with the AFC v4 board open in 3D" width="100%">
</p>

<h1 align="center">CopperCraft™</h1>

<p align="center">
  <b>The free PCB editor for complex boards.</b><br>
  Schematics, routing, rule checks, 3D and fab files in one app, for people and AI agents.<br>
  Written in Rust, for Windows, Mac and Linux.
</p>

<p align="center">
  <a href="https://coppercraft.app/?from=github">Website</a> ·
  <a href="https://coppercraft.app/features/?from=github">Features</a> ·
  <a href="https://coppercraft.app/boards/?from=github">Boards</a> ·
  <a href="https://coppercraft.app/why/?from=github">Why</a> ·
  <a href="ROADMAP.md">Roadmap</a> ·
  <a href="CONTRIBUTING.md">Help out</a>
</p>

## Download

Free, with no account and no licence key. Opens KiCad and Altium projects.

| System | Download |
|---|---|
| **Windows**, 64-bit | **[Installer (.exe)](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-windows-x64-Setup.exe)** |
| **Mac**, Apple silicon and Intel | **[App (.zip)](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-macos-universal.zip)** |
| **Linux**, 64-bit Debian and Ubuntu | **[Package (.deb)](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-linux-amd64.deb)** |
| **Linux**, 64-bit Fedora, Arch and others | **[AppImage](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-linux-x86_64.AppImage)** |

<details>
<summary>If it does not open, or shows a warning</summary>

The alpha is not signed with Microsoft or Apple yet.

- **Windows:** choose **More info**, then **Run anyway**.
- **Mac:** unzip it and move the app to Applications. If it is blocked, open **System Settings > Privacy & Security** and choose **Open Anyway**.
- **AppImage:** first allow it to run: `chmod +x CopperCraft-linux-x86_64.AppImage`. It needs glibc 2.39, so a system from 2024 or later.

Only download it from this page. The [release](../../releases/latest) has checksums.

</details>

Installed copies check for updates. We count those checks to know how many copies are in use each day, and keep the daily totals by system and version. Your address is not stored. So that a copy counts once, a code made from your address with a secret key is held until the day ends, then deleted. Our host can restore deleted data for up to 30 days; without the key, the code does not lead back to an address.

> [!NOTE]
> **CopperCraft is an open alpha, so expect bugs.** Work on a copy of your project, and check the fab files before you order a board.
> To hear about new versions: **Watch > Custom > Releases**.

## Built for big boards

![Kasli, top copper, drawn by CopperCraft](images/kasli.webp)

Kasli controls the electronics in quantum physics labs. It has 788 parts and 29,059 tracks on 6 layers. LimeSDR-USB, a 12-layer radio board, imports in under a second.

## See it work

| Route | Look at it in 3D |
|:---:|:---:|
| <img src="images/route.webp" alt="A track being routed around a flash chip" width="420"> | <img src="images/flip.webp" alt="A Pixhawk flight controller turning over in 3D" width="420"> |
| **Pour and stitch** | **Make a panel** |
| <img src="images/stitch.webp" alt="A chip on a ground pour, with a grid of vias around it" width="420"> | <img src="images/panel.webp" alt="Six Pixhawk boards in one panel with rails" width="420"> |

## What it does

| | |
|---|---|
| **Schematic** | Multi-sheet and hierarchical designs, buses and harnesses, electrical rule check, variants |
| **Board** | Walkaround and push-and-shove routing, differential pairs, length tuning, copper pours, impedance profiles, design rule check, panels |
| **3D** | The assembled board, and STEP export |
| **Parts** | A starter library, symbol and footprint editors, footprint generators, supplier search |
| **History** | Built-in git history, visual compare, and merging object by object |

## Bring your projects with you

| | |
|---|---|
| **Import** | KiCad 10 projects, and KiCad symbol and footprint libraries. Altium projects, schematics, boards and libraries |
| **Export** | A KiCad 10 project. An Altium project, or supported edits back into an imported one |
| **Fab files** | Gerber X2, Excellon drill, IPC-2581 |
| **Assembly** | BOM, pick and place, PDF, STEP, all from one reusable export set |

Exports go to a new folder, so your originals stay as they were.

## Quick start

[Download it](#download), then open an example from the Home page, or start a project. Press the keys one after another:

| Step | Menu | Keys |
|---|---|---|
| Start a project | File > New > Project | `F,N,P` |
| Place parts | Place > Part | `P,P` |
| Wire them | Place > Wire | `P,W` |
| Send the design to the board | Design > Update PCB Document | `D,U` |
| Draw the board shape | Design > Board Shape > Define from Rectangle | `D,S,F` |
| Route | Route > Interactive Routing | `P,T` |
| Pour copper | Place > Polygon Pour | `P,G` |
| Check | Tools > Design Rule Check | `T,D,R` |

[Getting started](docs/getting-started.md) covers each step through to the fab files.

## Scripts and AI agents

Everything that changes a design is a named command, so a script or an agent can do what you can do in the app. This USB hub was built from start to finish by a [command script](examples/usb-hub/design.json):

![The USB hub example in 3D](docs/images/board-3d.webp)

Build the smaller LED board, check it and make its fab files without opening a window:

```sh
cargo build --release
./target/release/coppercraft-cli run examples/led-board/design.json --save led/LED.ccprj
./target/release/coppercraft-cli do pcb.drc --open led/LED.ccprj
./target/release/coppercraft-cli do outjob.run '{"dir": "Project Outputs"}' --open led/LED.ccprj
```

A script is a list of commands such as `{"command": "sch.connect", "params": {"from": "R1.2", "to": "D1.2"}}`. `coppercraft-cli commands --json` lists all of them, each with an example.

To design with an agent, add the MCP server, which comes with the app, and describe the board you want. This finds Claude Code, Claude Desktop, Codex, Cursor, VS Code, Gemini CLI and opencode on your computer, shows what it will change and asks first:

```sh
coppercraft-cli mcp setup
```

On a Mac, use the full path: `/Applications/Coppercraft.app/Contents/MacOS/coppercraft-cli`. On Windows, use `coppercraft-cli.exe` in the folder you installed to. For another tool, `mcp setup --print` shows the settings to copy.

The agent can run every command, and gets pictures of any sheet or board, rule checks as data, and errors that say what to fix. A failed command changes nothing.

You can also work with it inside the app, in **View > Panels > Agents**. By default it asks before it changes anything, and one undo takes back everything it did for a request. Your design data goes to your Claude Code provider when you use it. You do not need it to use CopperCraft.

## Build it yourself

You need [Rust](https://rustup.rs) 1.95 or later, and git. The first build takes a while.

- **Mac:** first run `xcode-select --install`.
- **Windows:** first install the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++".
- **Debian and Ubuntu:** first run `sudo apt-get install build-essential cmake pkg-config libdbus-1-dev libfontconfig1-dev libudev-dev libx11-dev libxkbcommon-dev poppler-utils`.

```sh
git clone https://github.com/Impedance-Works/CopperCraft
cd CopperCraft
cargo run --release -p coppercraft
```

## Files made for git

Design files are plain text with one object per line, so moving a part changes one line, and two people can merge their work.

| File | What it holds |
|---|---|
| `.ccprj` | Project: documents, variants, parameters |
| `.ccsch` | Schematic sheet |
| `.ccpcb` | Board |
| `.cclib` | Library: parts with their symbols and footprints |
| `.ccoutjob` | Export set |
| `.ccrules` | Design rules |

## Good to know

- Some edits to imported Altium projects are not exported yet. [See which](https://coppercraft.app/import/?from=github#limits).
- STEP export uses simple bodies for parts.

## Show how you made it

Designed a board in CopperCraft? Place the `CopperCraft-Logo-S` part on it (gold with an ENIG finish), and paste this into your project's README:

<a href="https://coppercraft.app/?from=badge"><img src="images/designed-in.svg" alt="Designed in CopperCraft" height="48"></a>

```html
<a href="https://coppercraft.app/?from=badge"><img src="https://raw.githubusercontent.com/Impedance-Works/CopperCraft/main/images/designed-in.svg" alt="Designed in CopperCraft" height="48"></a>
```

## Help build it

- **Design a board.** Pick a [starter project](../../issues?q=is%3Aopen+label%3Astarter-project), and report every bug you meet. No code needed.
- **Try a finished board** of your own, and tell us what broke.
- **Tell us what you need** in an [issue](../../issues/new/choose).
- **Write some Rust.** Pick a [`help-wanted`](../../issues?q=is%3Aopen+label%3Ahelp-wanted) issue and claim it.

Read [CONTRIBUTING.md](CONTRIBUTING.md) first, and [AGENTS.md](AGENTS.md) if an agent works on the code. A way to donate is coming soon. The [roadmap](ROADMAP.md) shows what comes next.

<details>
<summary>What each crate does</summary>

| Crate | Purpose |
|---|---|
| `apps/coppercraft` | Desktop app |
| `apps/coppercraft-cli` | Command line |
| `coppercraft-ui` | Controls and looks the app's windows and panels share: popups, rows, icons |
| `coppercraft-view` | Sheets and boards drawn with egui, and what is under the pointer |
| `coppercraft-engine` | The session: every change is an undoable command |
| `coppercraft-engine-core` | What a command is written against: the session, its history and the command type |
| `coppercraft-commands-reports` | Report and query commands |
| `coppercraft-model` | Design model and native files |
| `coppercraft-geom` | Integer nanometre geometry |
| `coppercraft-connect` | Schematic connectivity and netlists |
| `coppercraft-parts` | Libraries and the starter parts |
| `coppercraft-rules` | Design rules and scope queries |
| `coppercraft-drc` | Design rule check |
| `coppercraft-route` | Interactive routing |
| `coppercraft-pour` | Copper pours |
| `coppercraft-render` | PNG and PDF drawings without a window |
| `coppercraft-3d` | 3D board view |
| `coppercraft-models` | STEP models for parts |
| `coppercraft-shapes` | Board objects as exact copper shapes, board text and fonts: what the Gerbers, DRC, pours and views share |
| `coppercraft-gerber` | Gerber X2 and Excellon drill |
| `coppercraft-outjob` | Export sets, BOM, pick-and-place |
| `coppercraft-altium` | Altium file reading and writing |
| `coppercraft-altium-import` | Altium designs into the native model |
| `coppercraft-kicad` | KiCad projects: import and export |
| `coppercraft-vcs` | Git revisions and object-level diffs |
| `coppercraft-mcp` | MCP server for agents |
| `coppercraft-agent` | The Agents panel's connection to the installed agent, and what it may do |
| `coppercraft-keymap` | Shortcut chords |
| `coppercraft-update` | Update channels, and updates for the packaged Mac and Windows apps |

</details>

## Licence

CopperCraft is released under the [GNU General Public License](LICENSE), version 3 or later. You can use it for any work, paid work included. The boards you design with it are yours, and so are the files it writes for them. If you pass on a changed version of CopperCraft, you must share its source under the same licence. A changed version also needs [its own name and logo](TRADEMARKS.md).

## Credits

CopperCraft is inspired by [SolidCraft](https://github.com/tangency-labs/solidcraft), an open-source 3D CAD app in Rust, and builds on its code for the interface, the 3D view, STEP files and the tools that agents use. Thank you to the people who make it. CopperCraft is a separate project. It is not affiliated with or endorsed by SolidCraft.

<details>
<summary>Boards in the pictures</summary>

- [AFC v4](https://github.com/uob-hep-cad/DUNE-Variant-AMC-FMC-Carrier-AFC) by Warsaw University of Technology and LNLS, in a variant by the University of Bristol. CERN OHL v1.1.
- [Kasli](https://github.com/sinara-hw/Kasli) by the Sinara project. CERN OHL v1.2.
- [LimeSDR-PCIe](https://github.com/myriadrf/LimeSDR-PCIe) by Lime Microsystems, in the routing clip, with copper pours removed. [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).
- [Pixhawk FMUv3](https://github.com/PX4/Hardware) by the PX4 project, in the 3D clip and the panel. [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/), and so are our pictures of it.

</details>

Altium and KiCad are trademarks of their owners, who do not endorse CopperCraft.

Made by [Impedance Works](https://impedance.works/?from=github).
