"""Generates examples/pair-test/design.json: a test board for the diff pair tools, not a design to make.

The USB hub (../usb-hub) with its five pairs left unrouted, widened to the right with one awkward
case per marked area. Run `python3 gen.py` after changing this file or the hub's script."""
import json, math, os, runpy, sys

HERE = os.path.dirname(os.path.abspath(__file__))
hub = runpy.run_path(os.path.join(HERE, "..", "usb-hub", "gen.py"))
W, H = 140, hub["H"]
# The hub without what would fail or be wrong on an unfinished board.
DROP = {"pcb.route.tune_length", "pcb.drc", "design.check"}
steps = [s for s in hub["steps"] if s["command"] not in DROP]

extra = []
def cmd(c, **p):
    extra.append({"command": c, "params": p})

def mm(v):
    return f"{round(v, 6)}mm"

def pt(x, y):
    return [mm(x), mm(y)]

# 100 ohm on the outer layers of the hub's stack, as pcb.impedance.profile solves it.
WIDTH, GAP = 0.2179, 0.15
# The board's own rule for a pair in no class: 10 mil tracks, 10 mil apart.
PLAIN = (0.254, 0.254)
PAIRS = {}  # name -> net class or None

def pair(name, cls="PAIR100"):
    PAIRS[name] = cls

def pad(x, y, net, w=0.5, h=0.5, shape="round", **more):
    if net:
        more["net"] = net
    cmd("pcb.place.pad", board=0, at=pt(x, y), size=pt(w, h), shape=shape, name="1", **more)

def ends(name, p, n, **kw):
    """The two pads of one end of a pair: P at `p`, N at `n`."""
    pad(*p, f"{name}_P", **kw)
    pad(*n, f"{name}_N", **kw)

def title(x, y, text):
    cmd("pcb.place.text", board=0, at=pt(x, y), text=text, height="1mm")

def offset(points, d):
    """The polyline `d` to the left of `points`, corners mitred."""
    normals = []
    for (ax, ay), (bx, by) in zip(points, points[1:]):
        length = math.hypot(bx - ax, by - ay)
        normals.append((-(by - ay) / length, (bx - ax) / length))
    out = []
    for i, (x, y) in enumerate(points):
        a, b = normals[max(i - 1, 0)], normals[min(i, len(normals) - 1)]
        k = d / (1 + a[0] * b[0] + a[1] * b[1])
        out.append((x + (a[0] + b[0]) * k, y + (a[1] + b[1]) * k))
    return out

def track(net, points, width):
    cmd("pcb.place.line", board=0, layer=0, net=net, width=mm(width), points=[pt(*p) for p in points])

def copper(name, x0, y, x1=None, width=WIDTH, gap=GAP, middle=(), longer=None, to_x=None):
    """Tracks from the pads at x0 (0.8 mm apart, P on top): to the pads at x1, or to an open end at `to_x`."""
    d = (width + gap) / 2
    for leg, side in (("P", 1), ("N", -1)):
        centre = [(x0 + 0.6, y), *middle, (to_x if x1 is None else x1 - 0.6, y)]
        run = offset(centre, side * d)
        if longer == leg:  # a bump on one leg only: this is the skew
            (ax, ay), lift = run[0], side * 1.5
            run[1:1] = [(ax + 5, ay), (ax + 5 + 1.5, ay + lift), (ax + 5 + 3.5, ay + lift), (ax + 5 + 5, ay)]
        head = [(x0, y + side * 0.4), (x0 + 0.6 - (0.4 - d), y + side * 0.4)]
        tail = [] if x1 is None else [(x1 - 0.6 + (0.4 - d), y + side * 0.4), (x1, y + side * 0.4)]
        track(f"{name}_{leg}", head + run + tail, width)

def straight(name, x0, x1, y, cls="PAIR100", **kw):
    """A pair with pads at both ends, side by side top and bottom."""
    pair(name, cls)
    for x in (x0, x1):
        ends(name, (x, y + 0.4), (x, y - 0.4), **kw)

# A: pads facing each other, turned 90 degrees.
title(72, 53.5, "A TURNED 90")
pair("TURN")
ends("TURN", (72, 51.4), (72, 50.6))
ends("TURN", (86, 46), (86.8, 46))
# B: P and N the other way round at the far end.
title(72, 46.5, "B P/N SWAPPED")
pair("SWAP")
ends("SWAP", (72, 44.8), (72, 44))
ends("SWAP", (86, 40), (86, 40.8))
# C: a BGA corner to a 0.5 mm pitch connector, four pairs side by side.
title(72, 30, "C BGA TO 0.5 MM")
BALLS = {(5, 5): "C0_P", (5, 4): "C0_N", (5, 2): "C1_P", (5, 1): "C1_N", (4, 0): "C2_P", (3, 0): "C2_N", (4, 5): "C3_P", (3, 5): "C3_N"}
for i in range(6):
    for j in range(6):
        pad(72 + 0.8 * i, 24 + 0.8 * j, BALLS.get((i, j)), 0.4, 0.4)
for k, name in enumerate(["C2", "C1", "C0", "C3"]):
    pair(name)
    # N below P, as the balls come out, except C3 which leaves the other side of the BGA.
    legs = [f"{name}_N", f"{name}_P"] if name != "C3" else [f"{name}_P", f"{name}_N"]
    for slot, net in enumerate([*legs, None]):
        pad(92, 22 + 1.5 * k + 0.5 * slot, net, 1.4, 0.3, "rect")
# D: a pair that has to change layer, and one that starts at two vias.
title(72, 18, "D CHANGE LAYER")
pair("VIA")
ends("VIA", (72, 16.4), (72, 15.6))
ends("VIA", (94, 16.4), (94, 15.6), layer="bottom")
pair("VS")
for leg, y in (("P", 12.4), ("N", 11.6)):
    cmd("pcb.place.via", board=0, at=pt(72, y), net=f"VS_{leg}", diameter="0.5mm", hole="0.2mm")
ends("VS", (94, 12.4), (94, 11.6))
# E: a long one with things in the way.
title(72, 7, "E LONG, OBSTACLES")
straight("LONG", 72, 136, 5)
for x, y in [(84, 5.6), (98, 4.2), (99.5, 6.4), (116, 5)]:
    pad(x, y, None, 1.5, 1.5, "rect")
# F: series parts in the middle of a pair (pads only).
title(106, 53, "F SERIES PARTS")
for name, x0, x1 in (("SER", 106, 116), ("SER_OUT", 117.6, 134)):
    straight(name, x0, x1, 50, w=0.6, h=0.5, shape="rect")
# G: a gap in the ground plane under one pair.
title(106, 45, "G GROUND GAP")
straight("GAP", 106, 136, 42)
cmd("pcb.place.region", board=0, kind="pour_cutout", layer=1, points=[pt(119, 39.5), pt(123, 39.5), pt(123, 44.5), pt(119, 44.5)])
# H: half routed, at the rule's gap and closer than it (rule 10/10 mil).
title(106, 38.5, "H HALF ROUTED, RULE GAP")
straight("HALF", 106, 136, 36, None)
copper("HALF", 106, 36, width=PLAIN[0], gap=PLAIN[1], to_x=120)
title(106, 33.8, "H HALF ROUTED, 6 MIL GAP")
straight("NARROW", 106, 136, 31.5, None)
copper("NARROW", 106, 31.5, width=0.2032, gap=0.1524, to_x=120)
# M: four routed pairs to match as a group (M2 clearly short), and one with a large skew.
title(106, 28.8, "M MATCH 4, M2 SHORT")
for name, y, rise in (("M0", 26, 1.7), ("M1", 22, 1.5), ("M2", 18.5, 0), ("M3", 14.5, 1.9)):
    straight(name, 106, 136, y)
    middle = [(112, y), (112 + rise, y + rise), (122, y + rise), (122 + rise, y)] if rise else []
    copper(name, 106, y, 136, middle=middle)
title(106, 11.8, "S SKEW")
straight("SK", 106, 136, 9.5)
copper("SK", 106, 9.5, 136, longer="N")

for name, cls in PAIRS.items():
    cmd("pcb.diff_pair.set", board=0, name=name, positive=f"{name}_P", negative=f"{name}_N")
def nets(names):
    return [f"{n}_{leg}" for n in names for leg in "PN"]
cmd("pcb.class.set", board=0, name="PAIR100", nets=nets(n for n, c in PAIRS.items() if c))
cmd("pcb.class.set", board=0, name="MATCH", nets=nets(["M0", "M1", "M2", "M3"]))
cmd("pcb.impedance.profile", board=0, name="100R diff", differential=True, target="100R", gap=mm(GAP))
for rule, kind in (("PAIR100 width", "Width"), ("PAIR100 diff pair", "DiffPairsRouting")):
    cmd("rules.set", name=rule, kind=kind, scope1="InNetClass('PAIR100')", values={"IMPEDANCEPROFILE": "100R diff"})
cmd("rules.set", name="Match group", kind="MatchedLengths", scope1="InNetClass('MATCH')",
    values={"TOLERANCE": "0.5mm", "CHECKNETSINDIFFPAIR": "false"})
for name in PAIRS:
    cmd("rules.set", name=f"{name} skew", kind="MatchedLengths", scope1=f"InDifferentialPair('{name}')", values={"TOLERANCE": "0.1mm", "CHECKNETSINDIFFPAIR": "true"})
# The hub's own pairs, to be routed by hand.
for p in hub["PAIRS"]:
    for sign in "+-":
        cmd("pcb.route.unroute", board=0, net=p + sign)

# Wider board, and everything above in before the planes are poured.
outline = [[0, 0], [mm(W), 0], [mm(W), mm(H)], [0, mm(H)]]
for s in steps:
    if s["command"] in ("pcb.outline.polygon", "pcb.pour.add"):
        s["params"] = {**s["params"], "points": outline}
    if s["command"] == "project.new":
        s["params"] = {"name": "Pair Test"}
    if s["command"] == "pcb.board.add":
        s["params"] = {**s["params"], "name": "Pair Test"}
    if s["command"] == "pcb.place.text" and s["params"].get("text") == "USB HUB TEST":
        s["params"] = {**s["params"], "text": "PAIR TEST"}
    if s["command"] == "project.save":
        s["params"] = {**s["params"], "path": "pair-test/pair-test.ccprj"}
at = next(i for i, s in enumerate(steps) if s["command"] == "pcb.pour.add")
steps[at:at] = extra
steps.append({"command": "project.save", "params": {"path": "pair-test/pair-test.ccprj"}})

if __name__ == "__main__":
    # `gen.py all <out.json>` writes there instead, as the check of the generators asks.
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, "design.json")
    with open(out, "w") as f:
        f.write("[\n" + ",\n".join("  " + json.dumps(s) for s in steps) + "\n]\n")
    print(len(steps), "steps")
