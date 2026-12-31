# Synthetic KiCad save-demo fixture

Three hand-written KiCad 10 files for headless screenshots of the Save, Convert and export windows.
They are ours, small, and contain no customer files. The board is only an outline and a text item;
it is not meant to build.

Copy the folder outside the repo before a run: Convert defaults to a sibling `Demo-coppercraft`
folder, and Save into the KiCad files writes the KiCad files. The headless run skips autosave,
recovery and the unsaved-changes prompt, not the Save window.

Run from the repo root:

```sh
tmp=$(mktemp -d)
cp -R examples/kicad-save "$tmp/Demo"
```

## Save window

```sh
COPPERCRAFT_SHOT="$tmp/save.png" COPPERCRAFT_CLICKS="cmd:app.save" \
  cargo run -p coppercraft -- "$tmp/Demo/Demo.kicad_pro"
```

## Convert window (nothing is written until Convert is pressed)

`ArrowDown` twice picks **Make a CopperCraft project** (no choice is selected first); `Enter` is
**Continue**, which opens Convert. The screenshot exits before pressing Convert.

```sh
COPPERCRAFT_SHOT="$tmp/convert.png" \
COPPERCRAFT_CLICKS="cmd:app.save;press:ArrowDown;press:ArrowDown;press:Enter" \
  cargo run -p coppercraft -- "$tmp/Demo/Demo.kicad_pro"
```

## Escape from Convert, then Save asks again

```sh
COPPERCRAFT_SHOT="$tmp/reasked.png" \
COPPERCRAFT_CLICKS="cmd:app.save;press:ArrowDown;press:ArrowDown;press:Enter;press:Escape;cmd:app.save" \
  cargo run -p coppercraft -- "$tmp/Demo/Demo.kicad_pro"
```

## Export > KiCad Project preview destination (no confirmation, originals untouched)

`save:$tmp/out/Demo.ccprj` writes a CopperCraft copy outside `$tmp/Demo` without the Save window;
`cmd:app.export.kicad` opens the export window on its default `$tmp/out/kicad` folder and lists the
copy it would write. The screenshot exits before Export is pressed, so `$tmp/out/kicad` is not made
and the KiCad originals in `$tmp/Demo` stay as they are.

```sh
COPPERCRAFT_SHOT="$tmp/export-preview.png" \
COPPERCRAFT_CLICKS="save:$tmp/out/Demo.ccprj;cmd:app.export.kicad" \
  cargo run -p coppercraft -- "$tmp/Demo/Demo.kicad_pro"
```

Compare file hashes in `$tmp/Demo` before and after the runs to confirm nothing was written.
