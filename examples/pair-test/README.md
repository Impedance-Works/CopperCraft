# Pair test

A test board for the differential pair and length tuning tools, not a design to make.

It is the USB hub (`../usb-hub`) with its five pairs left unrouted, widened to the right with
one awkward case in each marked area. Every pair has its width, gap and matching rules set.

![The pair test board](board.png)

| Area | Pairs | Case |
| --- | --- | --- |
| A | TURN | pads at the far end turned 90 degrees |
| B | SWAP | P and N the other way round at the far end |
| C | C0 to C3 | a BGA corner to a 0.5 mm pitch connector, side by side |
| D | VIA, VS | pads on opposite layers; a pair that starts at two vias |
| E | LONG | 64 mm with pads in the way |
| F | SER, SER_OUT | a pair with series parts in the middle |
| G | GAP | a slot in the ground plane under the pair |
| H | HALF, NARROW | half routed: at the rule's gap, and closer than it |
| M | M0 to M3 | four routed pairs to match, M2 clearly short |
| S | SK | one leg 1.2 mm longer than the other |

NARROW's tracks break its rule on purpose, so a rule check of the board reports them along with
the unrouted nets, SK's skew and the short pairs of group M.

Build it (from this folder), or change `gen.py` and run `python3 gen.py` first:

```sh
coppercraft-cli run design.json
```

`scripts/bench/pair_mouse.py` does the same mouse jobs on it and prints a table of results, to
compare before and after a change.
