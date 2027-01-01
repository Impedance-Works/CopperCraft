# Getting started: your first board

From an empty project to files a board house can make. The same steps are in the app under
**Help > Getting Started**. Letter shortcuts are pressed one after another, not together
(`P, W` means press P, then W).

1. **Start a project.** File > New > Project (`F, N, P`). Give it a name and click Create. You get
   a folder with a schematic and a board, and History can save revisions. The Sheets row picks the
   paper size and title block.
2. **Place parts.** Place > Part (`P, P`). Pick a part in the Components panel, then click on the
   sheet to drop it. Space rotates it, Esc stops placing.
3. **Wire them up.** Place > Wire (`P, W`). Click a pin, click once at each corner,
   and finish on the other pin. Right-click or Esc ends the wire.
4. **Send the design to the board.** Design > Update PCB Document (`D, U`). If the Review Changes
   window says to annotate first, click Annotate. Then click Execute Changes. The footprints land
   beside the board, joined by thin lines (the ratsnest) that show what must connect.
5. **Draw the board shape.** Open the board tab, then Design > Board Shape > Define from Rectangle
   (`D, S, F`) and click two opposite corners. This outline is the board the fab cuts out.
6. **Place the parts on the board.** Drag each part inside the outline. To turn one, select it and
   press Space (Edit > Move > Rotate Selection). Short ratsnest lines make routing easier.
7. **Route the tracks.** Route > Interactive Routing (`P, T`). Click a pad, click at
   each corner, and finish on the pad the ratsnest points to. The status bar counts what is
   still unrouted.
8. **Pour copper.** Place > Polygon Pour (`P, G`). Choose the net (usually GND) in Properties,
   click the corners around the board, then click the first one again or press Enter to close it
   and fill. When copper near it changes, the status bar says how many pours are out of date:
   click that to refill them, or use Tools > Polygon Pours > Repour All (`T, G, A`).
9. **Check the design.** Tools > Design Rule Check (`T, D, R`). Problems are listed in Messages;
   double-click one to jump to it. Fix them until it says no violations.
10. **Add the JLCPCB export set.** File > New > Export Set from Template > JLCPCB (`F, N, F, J`).
    This adds `JLCPCB.ccoutjob` to the project: Gerbers, drill, BOM and pick and place in the
    shapes JLCPCB asks for. For another fab, choose Custom... instead and give the set a name.
11. **Make the fab files.** Open the JLCPCB set (Project > Export Sets) and click Generate All.
    By default the files and a zip to upload land in `Project Outputs` beside the project.

`Ctrl+Z` undoes any step, and Edit > Undo History lists them. `Ctrl+S` saves. On a Mac, Cmd
works wherever Ctrl is shown.

## Ask an agent for help

View > Panels > Agents opens a panel that works with you on the open design, using Claude Code on
your computer (the panel says how to install and sign in to it). It can draft a part from a
datasheet, review a footprint, schematic or board, or explain a message from the checks. It asks
before it changes the design, and `Ctrl+Z` undoes a whole request at once. Parts it makes stay
unverified until you check them against the datasheet.

## The same board from the command line

Every step above is a command, so a script can build a board too. See
`examples/usb_led_board.json` and run it with:

```sh
coppercraft-cli run examples/usb_led_board.json
```
