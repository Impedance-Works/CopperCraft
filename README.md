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

Free, with no account and no licence key. Opens KiCad 8, 9 and 10 and Altium projects.

| System | Download |
|---|---|
| **Windows**, x86-64 | **[Installer (.exe)](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-windows-x64-Setup.exe)** |
| **Mac**, Apple silicon and Intel | **[App (.zip)](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-macos-universal.zip)** |
| **Linux**, x86-64 Debian and Ubuntu | **[Package (.deb)](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-linux-amd64.deb)** |
| **Linux**, x86-64 Fedora, Arch and others | **[AppImage](https://github.com/Impedance-Works/CopperCraft/releases/latest/download/CopperCraft-linux-x86_64.AppImage)** |

<details>
<summary>If it does not open, or shows a warning</summary>

The alpha is not signed with Microsoft or Apple yet.

- **Windows:** choose **More info**, then **Run anyway**.
- **Mac:** unzip it and move the app to Applications. If it is blocked, open **System Settings > Privacy & Security** and choose **Open Anyway**.
- **Linux:** both downloads need glibc 2.39 and the usual desktop libraries (X11 or Wayland, Vulkan, poppler and curl). **AppImage:** first allow it to run: `chmod +x CopperCraft-linux-x86_64.AppImage`.

Only download it from this page. The [release](../../releases/latest) has checksums.

</details>

The installed Mac, Windows and Debian/Ubuntu copies check for updates, and the `.deb` adds a signed apt source. The AppImage does not update itself, so download a new one to replace it. We count those checks to know how many copies are in use each day, by system and version. We never store your address. To count a copy once, we keep a scrambled mark until the day ends, then delete it; our host's backups can hold it for up to 30 more days.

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
| **Schematic** | Multi-sheet and hierarchical designs, buses and harnesses, electrical rule check, variants, change orders between schematic and board |
| **Board** | Walkaround and push-and-shove routing, differential pairs, length tuning, copper pours, teardrops, stackups, impedance profiles, design rule check, panels |
| **3D** | The assembled board with part 3D models, clearance checks, and STEP export |
| **Parts** | A starter library, symbol and footprint editors, footprint generators, datasheet checks, LCSC part search |
| **History** | Built-in git history, visual compare, merging object by object, and fab releases |

## Bring your projects with you

| | |
|---|---|
| **Import** | KiCad 8, 9 and 10 projects, and KiCad symbol and footprint libraries. Altium projects, schematics, boards, libraries and OutJobs |
| **Export** | A KiCad 10 project, or edits back into the KiCad 10 files it came from. An Altium project or library. Supported edits to an imported project are written over copies of its files, in another folder |
| **Fab files** | Gerber X2 with job file, Excellon drill, IPC-2581, fab notes and drawing, test point report |
| **Assembly** | BOM, pick and place, assembly drawing PDF, from reusable export sets such as JLCPCB and PCBWay, and STEP export |

Exports write where you choose, so pick a new folder to keep your originals as they were. Altium export never writes into the folders your original Altium files are in. Saving into KiCad files makes a backup first.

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

Update PCB opens **Review Changes**; click **Execute Changes** to put the footprints on the board. **Tools > Check Design for Fabrication** runs the overall check before you order. The same steps are in the app under **Help > Getting Started**, and [getting started](docs/getting-started.md) covers each step through to the fab files.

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

On a Mac, use the full path: `/Applications/Coppercraft.app/Contents/MacOS/coppercraft-cli`. On Windows, use `coppercraft-cli.exe` in the folder you installed to. For the AppImage, run it with `--cli` before the command (or link it as `coppercraft-cli`). For another tool, `mcp setup --print` shows the settings to copy. A headless MCP agent can also drive the window you have open with `coppercraft-cli mcp --attach`.

The MCP agent can run every command, and gets pictures of any sheet or board, rule checks as data, and errors that say what to fix. A failed command changes nothing, and a script stops at its first failure with earlier steps kept.

You can also work with it inside the app, in **View > Panels > Agents**. By default it asks before it changes the design and always before files or network commands, and one undo takes back the design changes it made for a request. In the panel, only you can mark a part verified. Your design data goes to your Claude Code provider when you use it. You do not need it to use CopperCraft.

## Build it yourself

You need [Rust](https://rustup.rs) 1.95 or later, and git. The first build takes a while.

- **Mac:** first run `xcode-select --install`.
- **Windows:** first install the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with "Desktop development with C++".
- **Debian and Ubuntu:** first run `sudo apt-get install build-essential ca-certificates cmake curl git libdbus-1-dev libfontconfig1-dev libudev-dev libx11-dev libxkbcommon-dev pkg-config poppler-utils`.

```sh
git clone https://github.com/Impedance-Works/CopperCraft
cd CopperCraft
cargo run --release -p coppercraft
```

## Files made for git

The project, schematic, board and library files are plain text with one object per line, so moving a part changes one line, and two people can merge their work. New projects get a `.gitignore` for outputs and a `.gitattributes` that merges them object by object; 3D models and pictures sit beside them.

| File | What it holds |
|---|---|
| `.ccprj` | Project: documents, variants, parameters, libraries and links |
| `.ccsch` | Schematic sheet |
| `.ccpcb` | Board |
| `.cclib` | Library: parts with their symbols and footprints, and 3D model links |
| `.ccoutjob` | Export set (JSON) |
| `.ccrules` | Design rules |
| `.cceco` | Change order: updates between schematic and board |

## Good to know

- Some edits to imported Altium projects are not exported yet, and the design check lists any pad, via or hole it cannot hold. [See which](https://coppercraft.app/import/?from=github#limits).
- STEP export uses simple bodies for parts.

## Show how you made it

Designed a board in CopperCraft? Place `CopperCraft-Badge-S`, `-M` or `-L` on it (gold on an ENIG finish, silver on HASL), or `CopperCraft-Mark` for a small board, and paste this into your project's README:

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
| `coppercraft-update` | Update channels, and updates for the packaged Mac, Windows and Linux apps |
| `coppercraft-skips` | Tests say when they skip, and why |
| `coppercraft-bench` | Spec-to-board benchmark for agents |

</details>

## Licence

CopperCraft is released under the [GNU General Public License](LICENSE), version 3 or later. You can use it for any work, paid work included. The boards you design with it are yours, and so are the files it writes for them. If you pass on a changed version of CopperCraft, you must share its source under the same licence. A changed version also needs [its own name and icon](TRADEMARKS.md), and [NOTICE](NOTICE) has the extra permissions.

## Credits

CopperCraft is inspired by [SolidCraft](https://github.com/tangency-labs/solidcraft), an open-source 3D CAD app in Rust, and builds on its code for the interface, the 3D view, reading STEP files and the tools that agents use. Thank you to the people who make it. The keys of the KiCad keyboard preset come from KiCad, and [NOTICE](NOTICE) lists the other third-party work. CopperCraft is a separate project. It is not affiliated with or endorsed by SolidCraft.

<details>
<summary>Boards in the pictures</summary>

- [AFC v4](https://github.com/uob-hep-cad/DUNE-Variant-AMC-FMC-Carrier-AFC) by Warsaw University of Technology and LNLS, in a variant by the University of Bristol. CERN OHL v1.1.
- [Kasli](https://github.com/sinara-hw/Kasli) by the Sinara project. CERN OHL v1.2.
- [LimeSDR-PCIe](https://github.com/myriadrf/LimeSDR-PCIe) by Lime Microsystems, in the routing clip, with copper pours removed. [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).
- [Pixhawk FMUv3](https://github.com/PX4/Hardware) by the PX4 project, in the 3D clip and the panel. [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/), and so are our pictures of it.

</details>

Altium and KiCad are trademarks of their owners, who do not endorse CopperCraft.

Made by [Impedance Works](https://impedance.works/?from=github).
