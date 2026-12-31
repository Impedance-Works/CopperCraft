"""Generates examples/usb-hub/design.json: a 4-port USB 2.0 hub test board (USB2514B) for
impedance-controlled, length-matched diff pairs on a 4-layer stack."""
import json, math, sys

import os
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from hubpart import TABLE, DIMS

steps = []
def cmd(c, **p):
    steps.append({"command": c, "params": p})

def mil(v):
    return f"{round(v)}mil"

def pos(x, y):
    return [mil(x), mil(y)]

def wire(*points):
    cmd("sch.place.wire", sheet=0, points=[pos(*p) for p in points])

def rail(y, *xs):
    """One wire per gap, so every pin along a rail has a wire end on it."""
    for a, b in zip(xs, xs[1:]):
        wire((a, y), (b, y))

def power(name, x, y):
    style = {"style": "power_ground", "angle": 270} if name == "GND" else {"angle": 90}
    cmd("sch.place.power_port", sheet=0, at=pos(x, y), net=name, **style)

def gnd(x, y):
    power("GND", x, y)

def label(text, x, y, angle=0):
    extra = {"angle": angle} if angle else {}
    cmd("sch.place.net_label", sheet=0, at=pos(x, y), text=text, **extra)

def noerc(des, number):
    cmd("sch.place.no_erc", pin=f"{des}.{number}")

def note(x, y, text):
    cmd("sch.place.text", sheet=0, at=pos(x, y), text=text)

# ---------------------------------------------------------------- project and the hub part
cmd("project.new", name="USB Hub")
cmd("sch.sheet.add", name="Hub", size="A3", title="4-port USB 2.0 hub test board", rev="A")
cmd("project.save", path="usb-hub/usb-hub.ccprj", overwrite=True)
cmd("part.new", id="USB2514B", prefix="U", description="4-port USB 2.0 hub controller, QFN-36 6x6 mm, 0.5 mm pitch")
cmd("part.symbol.from_pins", part="USB2514B", table=TABLE)
cmd("part.footprint.generate", part="USB2514B", kind="qfn", dims=DIMS)
cmd("part.set", part="USB2514B", value="USB2514B", mpn="USB2514B-I/M2", manufacturer="Microchip",
    datasheet="https://ww1.microchip.com/downloads/aemDocuments/documents/OTH/ProductDocuments/DataSheets/00001692C.pdf")
cmd("part.save", part="USB2514B")

# ---------------------------------------------------------------- schematic
# The drawing reads left to right: connectors and their ESD arrays, the hub, then what hangs off
# each hub pin. Power is along the top.
UP = ("UP_D+", "UP_D-")
DN = [(f"DN{i}_D+", f"DN{i}_D-") for i in range(1, 5)]
# Connectors upstream at the top of the column, then downstream 1 to 4.
ports = [("J1", "D1", UP, 9500)] + [(f"J{i + 2}", f"D{i + 2}", DN[i], 7700 - 1800 * i) for i in range(4)]
UX, UY = 8200, 6300

# Every part, in the order the board is built from: designator -> (library part, x, y, rotation, value).
AT = {"U1": ("USB2514B", UX, UY, 0, "USB2514B")}
def at(des, p, x, y, rot=0, value=None, **extra):
    AT[des] = (p, x, y, rot, value, extra)
AT["U1"] += ({},)
for j, d, _pair, y in ports:
    at(j, "USB-C-16P", 2600, y, value="USB-C")
    at(d, "USBLC6-2SC6", 4900, y - 200, value="USBLC6-2SC6")
at("U2", "AP2112K-3.3TRG1", 9200, 10300, value="AP2112K-3.3")
at("Y1", "XTAL-3225", 13400, 7600, value="24MHz")
at("C1", "CAP-0603", 12800, 7300, 90, "18pF")
at("C2", "CAP-0603", 14000, 7300, 90, "18pF")
at("R1", "RES-0603", 13400, 8300, value="1M")
at("R2", "RES-0603", 1200, ports[0][3] + 100, value="5.1k")
at("R3", "RES-0603", 1200, ports[0][3] - 300, value="5.1k")
for k, (j, d, _pair, y) in enumerate(ports[1:]):
    at(f"R{4 + 2 * k}", "RES-0603", 1200, y + 100, 180, "56k")
    at(f"R{5 + 2 * k}", "RES-0603", 1200, y - 300, 180, "56k")
at("R12", "RES-0603", 12400, 4300, 90, "12k 1%", mpn="0603WAF1202T5E", manufacturer="UNI-ROYAL")
at("R13", "RES-0603", 10000, 7900, 90, "10k")
at("C3", "CAP-0603", 10000, 7300, 90, "100n")
at("R14", "RES-0603", 11100, 7900, 90, "47k")
at("R15", "RES-0603", 11100, 7300, 90, "100k")
at("R16", "RES-0603", 10000, 6000, 90, "10k")
at("R17", "RES-0603", 11100, 6000, 90, "10k")
at("D6", "LED-0603", 12400, 6200, 270, "green")
at("R18", "RES-0603", 12400, 5500, 90, "470")
at("D7", "LED-0603", 13600, 6200, 270, "yellow")
at("R19", "RES-0603", 13600, 5500, 90, "470")
at("D8", "LED-0603", 14100, 9200, 270, "blue")
at("R20", "RES-0603", 14100, 8600, 90, "1k")
at("C4", "CAP-0603", 8200, 10200, 90, "1u")
at("C5", "CAP-0603", 10200, 10200, 90, "1u")
for k in range(6):
    at(f"C{6 + k}", "CAP-0603", 10700 + 500 * k, 10200, 90, "100n")
at("C12", "CAP-0805", 13700, 10200, 90, "4.7u")
at("C13", "CAP-0603", 10000, 4300, 90, "1u")
at("C14", "CAP-0603", 11200, 4300, 90, "1u")
for k in range(4):
    at(f"C{15 + k}", "CAP-0805", 10400 + 600 * k, 9000, 90, "10u")
for des, (p, x, y, rot, value, extra) in AT.items():
    prm = {"sheet": 0, "part": p, "at": pos(x, y), "designator": des}
    if rot:
        prm["rotation"] = rot
    prm["value"] = value
    cmd("sch.place.part", **prm, **extra)
cmd("sch.place.part", sheet=0, part="CopperCraft-Badge-M", at=pos(11500, 1900), designator="LOGO1")

# Connectors, ESD arrays and CC resistors.
for j, d, (p, n), y in ports:
    # VBUS and the two CC resistors on the left.
    wire((2000, y + 300), (2000, y + 200))  # both VBUS contacts
    wire((2000, y + 200), (1900, y + 200))
    power("VBUS", 1900, y + 200)
    cc1, cc2 = f"{j}_CC1", f"{j}_CC2"
    wire((2000, y + 100), (1400, y + 100))
    wire((2000, y), (1900, y), (1900, y - 300), (1400, y - 300))
    label(cc1, 1420, y + 100)
    label(cc2, 1420, y - 300)
    if j == "J1":  # 5.1k to ground: this port is a device
        wire((1000, y + 100), (800, y + 100), (800, y - 300))
        wire((1000, y - 300), (800, y - 300))
        wire((800, y - 300), (800, y - 500))
        gnd(800, y - 500)
    else:  # 56k to VBUS: these ports supply power
        wire((1000, y + 100), (800, y + 100))
        wire((1000, y - 300), (800, y - 300), (800, y + 100))
        wire((800, y + 100), (800, y + 300))
        power("VBUS", 800, y + 300)
    # Both GND contacts and the shell, on one rail.
    wire((2300, y - 700), (2300, y - 800), (2600, y - 800))
    wire((2600, y - 700), (2600, y - 800))
    wire((2900, y - 700), (2900, y - 800), (2600, y - 800))
    gnd(2600, y - 800)
    noerc(j, "A8"); noerc(j, "B8")  # SBU1, SBU2
    # The pair crosses over once, to meet I/O2 (D+) and I/O1 (D-) in the hub's pin order.
    wire((3200, y + 300), (3200, y + 200))  # each data contact and its twin
    wire((3200, y + 100), (3200, y))
    wire((3200, y + 200), (3400, y + 200), (3400, y - 200), (4400, y - 200))
    wire((3200, y + 100), (3600, y + 100), (3600, y - 100), (4400, y - 100))
    label(p, 3750, y - 200)
    label(n, 3750, y - 100)
    # Flow-through: I/O1 (pins 1, 6) carries D-, I/O2 (pins 3, 4) D+.
    wire((5400, y - 100), (5600, y - 100))
    wire((5400, y - 200), (5600, y - 200))
    label(p, 5500, y - 100)
    label(n, 5500, y - 200)
    # Supplies leave sideways, so the part's name and number sit straight above and below it.
    wire((4900, y + 300), (4400, y + 300))
    power("VBUS", 4400, y + 300)
    wire((4900, y - 600), (4400, y - 600))
    gnd(4400, y - 600)

# The hub. Its left pins are the five pairs, inside the USB 90R blanket.
for k, pair in enumerate([UP] + DN):
    for i, name in enumerate(pair):
        y = UY + 1100 - 200 * k - 100 * i
        wire((UX - 800, y), (UX - 1000, y))
        label(name, UX - 1000, y, 180)
cmd("sch.place.directives.blanket", sheet=0, a=pos(UX - 2000, UY + 1900), b=pos(UX - 850, UY + 100),
    name="USB 90R", **{"class": "USB90", "differential_pairs": True, "impedance": "90R diff"})
# The six supply pins on top share one rail and one port.
for x in (-200, -100, 0, 100, 200, 300):
    wire((UX + x, UY + 1700), (UX + x, UY + 1900))
rail(UY + 1900, *[UX + x for x in (-200, -100, 0, 100, 200, 300, 500)])
power("+3V3", UX + 500, UY + 1900)
wire((UX, UY - 1500), (UX, UY - 1800))
gnd(UX, UY - 1800)
# Right pins: a short stub to the name of the circuit drawn further right.
for dy, name in ((1100, "XI"), (1000, "RESET_N"), (900, "VBUS_DET"), (700, "CFG_SEL0"), (100, "XO"), (-500, "NON_REM1"),
                 (-600, "HS_IND"), (-700, "SUSP_IND"), (-900, "CRFILT"), (-1000, "PLLFILT"), (-1100, "RBIAS")):
    wire((UX + 800, UY + dy), (UX + 1000, UY + dy))
    label(name, UX + 1000, UY + dy)
wire((UX + 800, UY + 800), (10000, UY + 800))  # TEST, to the ground of the reset capacitor
for n in ("13", "17", "19", "21", "12", "16", "18", "20"):
    noerc("U1", n)  # over-current inputs (internal pull-ups) and port power outputs: no power switches on this test board

# Regulator: VBUS to 3.3 V, with the 3V3 decoupling along its output.
rail(10400, 7900, 8200, 8500, 8700)
power("VBUS", 7900, 10400)
wire((8700, 10300), (8500, 10300), (8500, 10400))
caps = [10200] + [10700 + 500 * k for k in range(6)] + [13700]
rail(10400, 9700, 9950, *caps)
power("+3V3", 9950, 10400)
for x in [8200] + caps:
    gnd(x, 10000)
wire((9200, 9900), (9200, 9800))
gnd(9200, 9800)
noerc("U2", "4")
note(10200, 9550, "C6-C11: 100n per hub supply pin")
# 10u on VBUS beside each downstream connector.
rail(9200, 9900, 10400, 11000, 11600, 12200)
power("VBUS", 9900, 9200)
for k in range(4):
    gnd(10400 + 600 * k, 8800)
note(12600, 9000, "C15-C18: one per downstream port")
# Power LED.
power("+3V3", 14100, 9400)
wire((14100, 9000), (14100, 8800))
label("PWR_K", 14100, 8900)
gnd(14100, 8400)

# Crystal, 24 MHz with its load capacitors and a 1M across it.
wire((12600, 7600), (12800, 7600))
wire((12800, 7600), (13200, 7600))
wire((13600, 7600), (14000, 7600))
wire((14000, 7600), (14200, 7600))
label("XI", 12600, 7600, 180)
label("XO", 14200, 7600)
wire((12800, 7500), (12800, 7600))
wire((14000, 7500), (14000, 7600))
wire((12800, 7600), (12800, 8300), (13200, 8300))
wire((13600, 8300), (14000, 8300), (14000, 7600))
gnd(12800, 7100); gnd(14000, 7100)
wire((13300, 7400), (13300, 7300), (13400, 7300))
wire((13500, 7400), (13500, 7300), (13400, 7300))
gnd(13400, 7300)

# Reset: pulled up, with 100n to ground.
power("+3V3", 10000, 8100)
wire((10000, 7700), (10000, 7600))
wire((10000, 7500), (10000, 7600))
wire((10000, 7600), (10200, 7600))
label("RESET_N", 10200, 7600)
gnd(10000, 7100)
# VBUS detect: a divider.
power("VBUS", 11100, 8100)
wire((11100, 7700), (11100, 7600))
wire((11100, 7500), (11100, 7600))
wire((11100, 7600), (11300, 7600))
label("VBUS_DET", 11300, 7600)
gnd(11100, 7100)
# Straps.
for x, name in ((10000, "CFG_SEL0"), (11100, "NON_REM1")):
    wire((x, 6200), (x, 6400))
    label(name, x, 6400)
    gnd(x, 5800)
# Status LEDs.
for x, ind, k in ((12400, "HS_IND", "HS_K"), (13600, "SUSP_IND", "SUSP_K")):
    wire((x, 6400), (x, 6600))
    label(ind, x, 6600)
    wire((x, 6000), (x, 5700))
    label(k, x, 5850)
    gnd(x, 5300)
# Core regulator filters and the bias resistor.
for x, name in ((10000, "CRFILT"), (11200, "PLLFILT"), (12400, "RBIAS")):
    wire((x, 4500), (x, 4700))
    label(name, x, 4700)
    gnd(x, 4100)
note(9700, 3400, "Each name matches a hub pin. R12 sets the USB bias current.")
note(600, 500, "J1 5.1k to GND: upstream (device). J2-J5 56k to VBUS: downstream (host).")
cmd("sch.labels.tidy", sheet=0)
# Part numbers by designator (no item ids): the MPN where the library's default is not the one
# wanted, and the LCSC number for each, read from the JLC/LCSC catalogue. LCSC fills itself in
# from the MPN only at placement, so a part whose MPN changes afterwards gets it here too.
LCSC = [("C1", "CL10C180JB8NNNC", "C1647"), ("C2", "CL10C180JB8NNNC", "C1647"), ("C12", "CL21A475KAQNNNE", "C1779"),
        ("Y1", "X322524MOB4SI", "C70590"), ("R12", None, "C22790"), ("U1", None, "C220679")]
LCSC += [(f"R{k}", "0603WAF5602T5E", "C23206") for k in range(4, 12)]
LCSC += [(f"D{k}", None, "C7519") for k in range(1, 6)]
for des, mpn, lcsc in LCSC:
    if mpn:
        cmd("sch.set_param", designator=des, name="MPN", value=mpn)
    cmd("sch.set_param", designator=des, name="LCSC", value=lcsc)
cmd("sch.erc")

# ---------------------------------------------------------------- board
W, H = 66, 56
def mm(v):
    return f"{round(v, 4)}mm"
outline = [[0, 0], [mm(W), 0], [mm(W), mm(H)], [0, mm(H)]]
cmd("pcb.board.add", name="USB Hub")
cmd("pcb.stackup", board=0, layers=["Top Layer", {"name": "GND", "kind": "plane"}, {"name": "PWR", "kind": "plane"}, "Bottom Layer"],
    thickness="1.6mm", copper="1oz", inner_copper="0.5oz", finish="ENIG", mask="green", silk="white")
# A JLC-style 1.6 mm 4-layer build: 7628 prepreg (0.21 mm) under each outer layer, a 1.065 mm core between the planes.
# Rows count from 0 at the Top Layer, so the dielectrics are rows 1, 3 and 5 whatever they are called.
for old, kind, t, dk, name in [(1, "prepreg", "0.2104mm", 4.4, "Prepreg Top"), (3, "core", "1.065mm", 4.6, "Core"), (5, "prepreg", "0.2104mm", 4.4, "Prepreg Bottom")]:
    cmd("pcb.stackup.layer", board=0, layer=old, kind=kind, thickness=t, dk=dk, name=name)
cmd("pcb.outline.polygon", board=0, points=outline, corner_radius="2mm")
cmd("pcb.update_from_schematic")

BP = {}
def put(des, x, y, rot=0, bottom=False):
    BP[des] = (x, y, rot)
    p = {"board": 0, "designator": des, "at": [mm(x), mm(y)]}
    if rot:
        p["rotation"] = rot
    if bottom:
        p["bottom"] = True
    cmd("pcb.component.place", **p)

def world(des, lx, ly):
    x, y, rot = BP[des]
    r = math.radians(rot)
    return (x + lx * math.cos(r) - ly * math.sin(r), y + lx * math.sin(r) + ly * math.cos(r))

# Signal pins in the order they are routed, pad to pad.
NETS = {
    "XI": ["U1.33", "Y1.1", "C1.2", "R1.1"], "XO": ["U1.32", "Y1.3", "R1.2", "C2.2"],
    "RESET_N": ["U1.26", "R13.1", "C3.2"], "VBUS_DET": ["U1.27", "R14.1", "R15.2"],
    "CFG_SEL0": ["U1.24", "R16.2"], "NON_REM1": ["U1.22", "R17.2"], "HS_IND": ["U1.25", "D6.2"],
    "SUSP_IND": ["U1.28", "D7.2"], "CRFILT": ["U1.14", "C13.2"], "PLLFILT": ["U1.34", "C14.2"],
    "RBIAS": ["U1.35", "R12.2"],
    **{f"J{j}_CC{c}": [f"J{j}.{('A5', 'B5')[c - 1]}", f"R{2 * j + c - 1 if j > 1 else c + 1}.{1 if j > 1 else 2}"] for j in range(1, 6) for c in (1, 2)},
    "HS_K": ["D6.1", "R18.2"], "SUSP_K": ["D7.1", "R19.2"], "PWR_K": ["D8.1", "R20.2"],
}

def via_stub(net, points, layer=0, via=("0.6mm", "0.3mm")):
    """A short track from a pad through `points` to a via (diameter, hole) at the last one."""
    cmd("pcb.place.line", board=0, layer=layer, net=net, width="0.3mm", points=[[mm(x), mm(y)] for x, y in points])
    x, y = points[-1]
    cmd("pcb.place.via", board=0, at=[mm(x), mm(y)], diameter=via[0], hole=via[1], net=net)

# USB-C-16P's board edge mark is 3.185 mm in front of its origin: placing the origin that far in
# puts the mark on the outline, and the shell overhangs it by 0.49 mm as the land drawing shows.
USB_EDGE = 3.185
UX, UY = 40, 28
put("U1", UX, UY)
# Downstream ports down the left edge, each with its ESD array in line with the pair.
PORT_Y = [46, 34, 22, 10]
for i, y in enumerate(PORT_Y):
    j, d = f"J{i + 2}", f"D{i + 2}"
    put(j, USB_EDGE, y, 270)
    put(d, 15.5, y + 0.5)
    put(f"R{4 + 2 * i}", 11.5, y + 3.4, 90)       # CC1 to VBUS
    put(f"R{5 + 2 * i}", 11.5, y - 3.0, 90)       # CC2 to VBUS
    put(f"C{15 + i}", 15.5, y - 3.2, 0)           # 10u VBUS
# Upstream port on the top edge.
put("J1", 47, H - USB_EDGE, 180)
put("D1", 47, 41, 270)
put("R2", 51.6, 44.6, 90)
put("R3", 42.4, 44.6, 90)
# Regulator in the top right corner.
put("U2", 58, 40, 90)
put("C4", 58, 44.5, 0)
put("C5", 58, 35.5, 180)
put("C12", 61.5, 35.5, 90)
put("D8", 62, 46, 90)
put("R20", 62, 42.5, 90)
# Crystal and the analog pins along the top of the hub.
put("Y1", 35, 38.4)
put("C1", 31.5, 37.4, 90)
put("C2", 31.5, 40.9, 90)
put("R1", 35, 41.5)
put("C14", 37.8, 33.8, 270)
put("R12", 35.0, 33.8, 270)
# Straps, reset, VBUS sense and status LEDs to the right of the hub.
col = [("R14", 0), ("R15", 180), ("R13", 0), ("C3", 180), ("R16", 180), ("R17", 180)]
for k, (des, rot) in enumerate(col):
    put(des, 49.5, 32.8 - 2.0 * k, rot)
put("D6", 49.5, 19.8, 180); put("R18", 52.8, 19.8, 180)
put("D7", 49.5, 35.2, 180); put("R19", 52.8, 35.2, 180)
# Filter caps beside their pins; 3V3 decoupling next to the pins that have room, the rest on the bottom.
put("C13", 39.3, 22.6, 90)
put("C8", 44.8, 34.4, 180)     # pin 29
put("C9", 45.4, 28.0, 180)     # pin 23
for k, c in enumerate(["C6", "C7", "C10", "C11"]):
    put(c, 35.5 + 2.6 * k, 19.5, 90, bottom=True)
for x, y in [(24, 4), (W - 4, 4), (W - 4, H - 4), (26, H - 4)]:
    cmd("pcb.place.hole", board=0, at=[mm(x), mm(y)], diameter="3.2mm")

# Rules: clearance, and the 90R pair rule from the blanket's impedance profile.
cmd("rules.set", name="Clearance", values={"GAP": "0.15mm", "GENERICCLEARANCE": "0.15mm"})
cmd("pcb.impedance.profile", board=0, name="90R diff", differential=True, target="90R", gap="0.15mm")
cmd("pcb.impedance", board=0)
PAIRS = ["UP_D", "DN1_D", "DN2_D", "DN3_D", "DN4_D"]
for p in PAIRS:
    cmd("rules.set", name=f"{p} skew", kind="MatchedLengths", scope1=f"InDifferentialPair('{p}')", values={"TOLERANCE": "0.1mm"})

# Supply escapes the fanout command cannot make: the connectors' VBUS and GND pads, the ESD
# arrays' middle pads (boxed in by the pair), and the hub's supply pins hemmed in by the pairs.
for j in ["J1", "J2", "J3", "J4", "J5"]:
    for lx, net_ in ((-3.2, "GND"), (3.2, "GND"), (-2.4, "VBUS"), (2.4, "VBUS")):
        a = world(j, lx, 3.675)
        b = world(j, lx, 3.675 + 1.4)
        via_stub(net_, [a, b])
for d in ["D1", "D2", "D3", "D4", "D5"]:
    for lx, net_ in ((-1.1375, "GND"), (1.1375, "VBUS")):
        x, y = world(d, lx, 0)
        cmd("pcb.place.via", board=0, at=[mm(x), mm(y)], diameter="0.5mm", hole="0.2mm", net=net_)
via_stub("+3V3", [(UX - 2.815, UY), (UX - 4.6, UY)], via=("0.5mm", "0.2mm"))   # pin 5, between the pairs
via_stub("+3V3", [(UX + 0.5, UY - 2.815), (UX + 0.5, UY - 3.6), (UX + 1.2, UY - 4.3)])   # pin 15

# The pairs: connector to ESD array, through the array (flow-through), then on to the hub.
U_PADS = [("31", "30"), ("2", "1"), ("4", "3"), ("7", "6"), ("9", "8")]
# Route each side's pairs from the corner pins outward so an earlier pair never fences in a later one.
for k in (4, 3, 1, 2, 0):
    j, d = f"J{k + 1}", f"D{k + 1}"
    cmd("pcb.route.auto_route.pair", board=0, **{"from": j, "to": [f"{d}.3", f"{d}.1"]})
    p, n = U_PADS[k]
    cmd("pcb.route.auto_route.pair", board=0, **{"from": [f"{d}.4", f"{d}.6"], "to": [f"U1.{p}", f"U1.{n}"]})
# Skew: bring the shorter net of each pair up to its partner.
for p in PAIRS:
    cmd("pcb.route.tune_length", board=0, pair=p, amplitude="0.5mm")

# The two top-side decoupling caps, then every other signal: a track pad to pad.
cmd("pcb.route", board=0, **{"from": "U1.23", "to": "C9.2"})
cmd("pcb.route", board=0, **{"from": "U1.29", "to": "C8.2"})
for c in ("C8", "C9"):    # via in the 3V3 pad down to the plane
    x, y = world(c, 0.825, 0)
    cmd("pcb.place.via", board=0, at=[mm(x), mm(y)], diameter="0.5mm", hole="0.2mm", net="+3V3")
# XO in the order the parts sit: Y1.3, then R1.2 just above it, then C2. Going Y1 to C2 to R1
# sends the second track back out along the first (a 0 degree corner).
NETS["XO"] = sorted(NETS["XO"], key=lambda p: ["U1.32", "Y1.3", "R1.2", "C2.2"].index(p))
THROUGH = {"J1.B5": [["45.25mm", "46.2mm"]]}
# HS_IND leaves pin 25 between CFG_SEL0 and RESET_N, but its LED sits beyond both of their
# parts in the column, so it goes first: out under C9 and down to the bottom layer east of it.
FIRST = {"U1.25": [["43.85mm", "29.25mm"], ["46.5mm", "29.25mm"], ["47.45mm", "28.3mm"], ["47.45mm", "27.3mm"], "via:bottom"]}
for a, through in FIRST.items():
    b = next(p[p.index(a) + 1] for p in NETS.values() if a in p)
    cmd("pcb.route", board=0, **{"from": a, "to": b}, through=through)
for name, pins in NETS.items():
    for a, b in zip(pins, pins[1:]):
        if a in FIRST:
            continue
        extra = {"through": THROUGH[a]} if a in THROUGH else {}
        cmd("pcb.route", board=0, **{"from": a, "to": b}, **extra)
# Supplies drop to their planes: GND on In1, 3V3 on In2, VBUS to a pour on the bottom. The hub's
# exposed pad and C9's GND pad (hemmed in by HS_IND's via) take their via in the pad.
cmd("pcb.fanout", board=0, net="GND", pads=["U1.37", "C9.1"], via_in_pad=True)
for n, layer in (("GND", None), ("+3V3", None), ("VBUS", "bottom")):
    p = {"board": 0, "net": n}
    if layer:
        p["layer"] = layer
    cmd("pcb.fanout", **p)
for layer, n in ((1, "GND"), (2, "+3V3"), (3, "VBUS")):
    cmd("pcb.pour.add", board=0, layer=layer, net=n, points=outline)
cmd("pcb.component.place", board=0, designator="LOGO1", at=["46.5mm", "14mm"])
cmd("pcb.designators.tidy", board=0)
cmd("pcb.place.text", board=0, at=["30mm", "8mm"], text="USB HUB TEST", height="1.5mm")
cmd("pcb.place.text", board=0, at=["30mm", "5.5mm"], text="90R DIFF / 4 LAYER", height="1mm")
cmd("pcb.drc", board=0)
cmd("design.check", board=0)

if __name__ == "__main__":
    upto = sys.argv[1] if len(sys.argv) > 1 else None
    steps.append({"command": "project.save", "params": {"path": "usb-hub/usb-hub.ccprj"}})
    steps.append({"command": "project.add_template", "params": {"kind": "outjob", "name": "JLCPCB"}})
    steps.append({"command": "outjob.run", "params": {"board": 0, "dir": "Project Outputs", "job": "JLCPCB.ccoutjob"}})
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, 'design.json')
    with open(out, 'w') as f:
        f.write("[\n" + ",\n".join("  " + json.dumps(s) for s in steps) + "\n]\n")
    print(len(steps), "steps")
