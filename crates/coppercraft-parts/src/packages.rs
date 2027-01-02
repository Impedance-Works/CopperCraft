//! More footprint generators, IPC-7351 nominal and checked against KiCad's stock library:
//! QFN/DFN/QFP, power and small-signal diode packages, SOT-223/89/363, TO-252, MSOP/SSOP,
//! electrolytic caps, SMD power inductors, axial and radial through-hole parts, headers,
//! terminals, test points and fiducials. All lengths here are millimetres.

mod drawn;
pub(crate) use drawn::{Drawn, d2pak, diode_axial, minimelf, sot23 as sot23_drawn, sot23_5_6, sot23_pads, sot323, source, to92, to220};

use super::generate::{Items, dual_row, pin1_marker};
use super::{mm, mms, smd, tht};
use coppercraft_model::geom::mm as nm;
use coppercraft_model::pcb::{self, Expansion, Footprint, Layer, Pad, PadShape};

fn pad(name: &str, at: (f64, f64), size: (f64, f64), shape: PadShape, expansion: Expansion) -> pcb::Kind {
    pcb::Kind::Pad(Pad { name: name.into(), at: mms(at.0, at.1), angle: 0.0, layer: Layer::Copper(0), shape, size: mms(size.0, size.1), bottom: None, mid: None, expansion, hole: None, net: None })
}

fn rect_pad(name: &str, at: (f64, f64), size: (f64, f64)) -> pcb::Kind {
    smd(name, mms(at.0, at.1), mms(size.0, size.1))
}

/// An exposed pad with its paste opening pulled in so it covers about 60 % of the pad.
fn ep_pad(size: (f64, f64)) -> pcb::Kind {
    let name = "EP";
    let shrink = size.0.min(size.1) * 0.1125;
    pad(name, (0.0, 0.0), size, PadShape::Rect, Expansion { mask: None, paste: Some(-nm(shrink)), tented: Default::default() })
}

fn qfn_pad_width(pitch: f64) -> f64 {
    if (pitch - 0.65).abs() < 1e-9 { 0.35 } else { pitch / 2.0 }
}

/// The four sides of a square package: pin 1 at the top of the left side, counter-clockwise.
/// `centre` is the pad centre distance from the middle, `pad` is (length, width).
fn square_pads(it: &mut Items, n: usize, pitch: f64, centre: f64, pad: (f64, f64)) {
    let y0 = (n as f64 - 1.0) * pitch / 2.0;
    for i in 0..n {
        it.add(rect_pad(&(i + 1).to_string(), (-centre, y0 - i as f64 * pitch), pad));
    }
    for i in 0..n {
        it.add(rect_pad(&(n + i + 1).to_string(), (-y0 + i as f64 * pitch, -centre), (pad.1, pad.0)));
    }
    for i in 0..n {
        it.add(rect_pad(&(2 * n + i + 1).to_string(), (centre, -y0 + i as f64 * pitch), pad));
    }
    for i in 0..n {
        it.add(rect_pad(&(3 * n + i + 1).to_string(), (y0 - i as f64 * pitch, centre), (pad.1, pad.0)));
    }
}

/// Silk marks at the four corners of a square body, kept clear of the pads (`clear` is how far
/// along the side the pads reach).
fn corner_marks(it: &mut Items, body: f64, clear: f64) {
    let e = body / 2.0 + 0.1;
    if e - clear < 0.2 {
        return;
    }
    for (sx, sy) in [(-1.0, 1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        it.line((sx * e, sy * clear.max(e - 0.7)), (sx * e, sy * e));
        it.line((sx * clear.max(e - 0.7), sy * e), (sx * e, sy * e));
    }
}

/// Square QFN. `pins` is the total, divisible by 4. Pin 1 is at the top of the left side and
/// numbering runs counter-clockwise. The exposed pad, if any, is named `EP` and its paste
/// opening is windowed to about 60 %. Pads reach 0.375 mm past the body.
pub fn qfn(pins: usize, pitch: f64, body: f64, ep: Option<(f64, f64)>) -> Footprint {
    assert!(pins >= 8 && pins.is_multiple_of(4), "qfn pin count must be a multiple of 4");
    let len = if body >= 5.0 { 0.875 } else { 0.825 };
    let w = qfn_pad_width(pitch);
    let n = pins / 4;
    let y0 = (n as f64 - 1.0) * pitch / 2.0;
    let c = body / 2.0 + 0.375 - len / 2.0;
    let mut it = Items::default();
    square_pads(&mut it, n, pitch, c, (len, w));
    if let Some(e) = ep {
        it.add(ep_pad(e));
    }
    corner_marks(&mut it, body, y0 + w / 2.0 + 0.1);
    pin1_marker(&mut it, (-body / 2.0, -body / 2.0, body / 2.0, body / 2.0));
    let name = match ep {
        Some(e) => format!("QFN-{pins}-1EP_{body}x{body}mm_P{pitch}mm_EP{}x{}mm", e.0, e.1),
        None => format!("QFN-{pins}_{body}x{body}mm_P{pitch}mm"),
    };
    it.finish(&name, &format!("QFN, {pins} pins, {pitch} mm pitch, {body} x {body} mm body"))
}

/// Dual flat no-lead: two rows, pin 1 top left, counting down the left and up the right. The
/// exposed pad, if any, is named `EP`.
pub fn dfn(pins: usize, pitch: f64, body_w: f64, body_h: f64, ep: Option<(f64, f64)>) -> Footprint {
    assert!(pins >= 4 && pins.is_multiple_of(2), "dfn pin count must be even");
    let len = if pitch >= 0.65 { 0.65 } else { 0.825 };
    let w = qfn_pad_width(pitch);
    let c = body_w / 2.0 + 0.375 - len / 2.0;
    let per = pins / 2;
    let y0 = (per as f64 - 1.0) * pitch / 2.0;
    let mut it = Items::default();
    for i in 0..per {
        it.add(rect_pad(&(i + 1).to_string(), (-c, y0 - i as f64 * pitch), (len, w)));
    }
    for i in 0..per {
        it.add(rect_pad(&(per + i + 1).to_string(), (c, -y0 + i as f64 * pitch), (len, w)));
    }
    if let Some(e) = ep {
        it.add(ep_pad(e));
    }
    let ty = (body_h / 2.0 + 0.1).max(y0 + w / 2.0 + 0.2);
    it.line((-body_w / 2.0, ty), (body_w / 2.0, ty));
    it.line((-body_w / 2.0, -ty), (body_w / 2.0, -ty));
    pin1_marker(&mut it, (-body_w / 2.0, -body_h / 2.0, body_w / 2.0, body_h / 2.0));
    let name = match ep {
        Some(e) => format!("DFN-{pins}-1EP_{body_w}x{body_h}mm_P{pitch}mm_EP{}x{}mm", e.0, e.1),
        None => format!("DFN-{pins}_{body_w}x{body_h}mm_P{pitch}mm"),
    };
    it.finish(&name, &format!("DFN, {pins} pins, {pitch} mm pitch, {body_w} x {body_h} mm body"))
}

/// Square QFP/LQFP/TQFP with gull-wing leads (`pitch` 0.5 or 0.8; `body` is the plastic width;
/// leads span `body + 2` mm unless `lead_span` says otherwise). Pads are 1.475 mm long and
/// reach 0.4 mm past the lead tips; TQFP-32 has the ones Microchip prints. Pin 1 is at the top of the left side, counter-clockwise.
pub fn qfp(pins: usize, pitch: f64, body: f64, lead_span: Option<f64>, ep: Option<(f64, f64)>) -> Footprint {
    let w = match pitch {
        p if (p - 0.8).abs() < 1e-9 => 0.55,
        p if (p - 0.5).abs() < 1e-9 => 0.3,
        _ => panic!("qfp pitch must be 0.5 or 0.8"),
    };
    if (pins, body, lead_span) == (32, 7.0, None) && pitch > 0.6 {
        return qfp_pads(pins, pitch, body, 4.25, (1.6, 0.55), ep);
    }
    let len = 1.475;
    qfp_pads(pins, pitch, body, lead_span.unwrap_or(body + 2.0) / 2.0 + 0.4 - len / 2.0, (len, w), ep)
}

/// A QFP with the pad centre distance and pad size given outright, for land patterns read from a
/// datasheet. `pad` is (length, width); `centre` is the pad centre distance from the middle.
pub fn qfp_pads(pins: usize, pitch: f64, body: f64, centre: f64, pad: (f64, f64), ep: Option<(f64, f64)>) -> Footprint {
    assert!(pins >= 16 && pins.is_multiple_of(4), "qfp pin count must be a multiple of 4");
    let (len, w) = pad;
    let c = centre;
    let n = pins / 4;
    let y0 = (n as f64 - 1.0) * pitch / 2.0;
    let mut it = Items::default();
    square_pads(&mut it, n, pitch, c, (len, w));
    if let Some(e) = ep {
        it.add(ep_pad(e));
    }
    corner_marks(&mut it, body, y0 + w / 2.0 + 0.1);
    pin1_marker(&mut it, (-body / 2.0, -body / 2.0, body / 2.0, body / 2.0));
    let name = format!("{}QFP-{pins}_{body}x{body}mm_P{pitch}mm", if pitch < 0.6 { "L" } else { "T" });
    it.finish(&name, &format!("QFP, {pins} pins, {pitch} mm pitch, {body} x {body} mm body"))
}

// ---- two-pad SMD diodes and the like

fn two_pads(x: f64, size: (f64, f64), body: (f64, f64)) -> Items {
    let mut it = Items::default();
    it.add(rect_pad("1", (-x, 0.0), size));
    it.add(rect_pad("2", (x, 0.0), size));
    let inner = x - size.0 / 2.0 - 0.2;
    let (top, bottom) = (body.1.max(size.1) / 2.0 + 0.15, -(body.1.max(size.1) / 2.0 + 0.15));
    it.line((-inner.max(0.3), top), (inner.max(0.3), top));
    it.line((-inner.max(0.3), bottom), (inner.max(0.3), bottom));
    it
}

fn two_pad(name: &str, description: &str, x: f64, size: (f64, f64), body: (f64, f64)) -> Footprint {
    let mut it = two_pads(x, size, body);
    // Pin 1 is the cathode: a bar beside it.
    let bx = -(x + size.0 / 2.0 + 0.3);
    it.line((bx, size.1 / 2.0), (bx, -size.1 / 2.0));
    it.finish(name, description)
}

/// The diode packages whose pads a part without a cathode can use too: no bar beside pad 1.
pub(crate) fn unmarked(package: &str) -> Footprint {
    let (x, size, body) = match package {
        "SOD-123" => SOD123,
        "SOD-323" => SOD323,
        "SMA" => SMA,
        "SMB" => SMB,
        "SMC" => SMC,
        _ => panic!("no unmarked {package}"),
    };
    two_pads(x, size, body).finish(&format!("D_{package}_TwoWay"), &format!("{package}, either way round"))
}

type TwoPads = (f64, (f64, f64), (f64, f64));
const SOD123: TwoPads = (1.65, (0.9, 1.2), (2.7, 1.6));
const SOD323: TwoPads = (1.115, (0.63, 0.83), (1.7, 1.25));
const SMA: TwoPads = (2.0, (2.0, 2.0), (4.3, 2.6));
const SMB: TwoPads = (2.21, (2.159, 2.743), (4.4, 3.6));
const SMC: TwoPads = (3.25, (2.25, 3.79), (6.9, 5.9));

/// SOD-123 diode. Pad 1 is the cathode.
pub fn sod123() -> Footprint {
    two_pad("D_SOD-123", "SOD-123 diode, pad 1 cathode", SOD123.0, SOD123.1, SOD123.2)
}

/// SOD-323 diode. Pad 1 is the cathode.
pub fn sod323() -> Footprint {
    two_pad("D_SOD-323", "SOD-323 diode, pad 1 cathode", SOD323.0, SOD323.1, SOD323.2)
}

/// SMA (DO-214AC) diode. Pad 1 is the cathode.
pub fn sma() -> Footprint {
    two_pad("D_SMA", "SMA (DO-214AC) diode, pad 1 cathode", SMA.0, SMA.1, SMA.2)
}

/// SMB (DO-214AA) diode. Pad 1 is the cathode.
pub fn smb() -> Footprint {
    two_pad("D_SMB", "SMB (DO-214AA) diode, pad 1 cathode", SMB.0, SMB.1, SMB.2)
}

/// SMC (DO-214AB) diode. Pad 1 is the cathode.
pub fn smc() -> Footprint {
    two_pad("D_SMC", "SMC (DO-214AB) diode, pad 1 cathode", SMC.0, SMC.1, SMC.2)
}

/// 3.4 x 3.0 mm PLCC-2 (3528) LED. Pad 1 is the cathode (left), pad 2 the anode.
pub fn led_plcc2() -> Footprint {
    let mut it = Items::default();
    it.add(rect_pad("1", (-1.55, 0.0), (1.5, 2.2)));
    it.add(rect_pad("2", (1.55, 0.0), (1.5, 2.2)));
    it.line((-1.6, 1.8), (1.6, 1.8));
    it.line((-1.6, -1.8), (1.6, -1.8));
    it.line((-2.6, 1.3), (-2.6, -1.3));
    it.finish("LED_PLCC-2_3.4x3.0mm", "PLCC-2 LED, 3.4 x 3.0 mm, pad 1 cathode")
}

// ---- power packages

/// SOT-223-3 with the tab on the right as pad 2 (the middle pin).
pub fn sot223() -> Footprint {
    let mut it = Items::default();
    for (n, y) in [("1", 2.3), ("2", 0.0), ("3", -2.3)] {
        it.add(rect_pad(n, (-3.05, y), (1.9, 0.95)));
    }
    it.add(rect_pad("2", (3.05, 0.0), (1.9, 3.25)));
    it.line((-1.75, 3.25), (1.75, 3.25));
    it.line((-1.75, -3.25), (1.75, -3.25));
    pin1_marker(&mut it, (-1.75, -3.25, 1.75, 3.25));
    it.finish("SOT-223-3_TabPin2", "SOT-223, 3 pins and tab (pin 2), 2.3 mm pitch")
}

/// SOT-89-3: pins 1 and 3 outside, pin 2 is the middle pin plus the large tab (two pads named 2).
pub fn sot89() -> Footprint {
    let mut it = Items::default();
    it.add(rect_pad("1", (-1.95, 1.5), (1.3, 0.9)));
    it.add(rect_pad("2", (-1.8625, 0.0), (1.475, 0.9)));
    it.add(rect_pad("2", (0.4375, 0.0), (3.125, 1.733)));
    it.add(rect_pad("3", (-1.95, -1.5), (1.3, 0.9)));
    it.line((-0.5, 2.3), (2.4, 2.3));
    it.line((-0.5, -2.3), (2.4, -2.3));
    pin1_marker(&mut it, (-1.25, -2.25, 1.25, 2.25));
    it.finish("SOT-89-3", "SOT-89, 3 pins and tab (pin 2), 1.5 mm pitch")
}

/// TO-252 (DPAK), 3 leads with the tab joined to the middle pin (two pads named 2). TI prints no
/// pad for the cut off middle lead; it is here, the size of the other two, for parts that keep it.
pub fn to252() -> Footprint {
    let mut it = Items::default();
    for (n, y) in [("1", 2.285), ("2", 0.0), ("3", -2.285)] {
        it.add(rect_pad(n, (-5.065, y), (2.15, 1.3)));
    }
    it.add(pad("2", (1.6, 0.0), (5.7, 5.5), PadShape::RoundRect(25), Expansion { mask: None, paste: Some(-nm(0.6)), tented: Default::default() }));
    it.line((-4.0, 3.3), (-0.5, 3.3));
    it.line((-4.0, -3.3), (-0.5, -3.3));
    pin1_marker(&mut it, (-4.0, -3.3, 3.0, 3.3));
    it.finish("TO-252-3_TabPin2", "TO-252 (DPAK), 3 pins and tab (pin 2), 2.28 mm pitch")
}

/// SOT-363 / SC-70-6, 0.65 mm pitch.
pub fn sot363() -> Footprint {
    dual_row("SOT-363_SC-70-6", "SOT-363 (SC-70-6), 6 pins, 0.65 mm pitch", 6, 0.65, 0.92, (0.66, 0.3), (1.25, 1.8))
}

/// MSOP-8 (0.65 mm pitch) or MSOP-10 (0.5 mm pitch), 3 mm body.
pub fn msop(pins: usize) -> Footprint {
    match pins {
        8 => dual_row("MSOP-8_3x3mm_P0.65mm", "MSOP, 8 pins, 0.65 mm pitch, 3 mm body", 8, 0.65, 2.2, (1.45, 0.45), (3.0, 3.0)),
        10 => dual_row("MSOP-10_3x3mm_P0.5mm", "MSOP, 10 pins, 0.5 mm pitch, 3 mm body", 10, 0.5, 2.2, (1.4, 0.3), (3.0, 3.0)),
        _ => panic!("msop pins must be 8 or 10"),
    }
}

/// SSOP with 0.65 mm pitch and a 5.3 mm body: 16, 20, 24 or 28 pins.
pub fn ssop(pins: usize) -> Footprint {
    let (x, pad, h) = match pins {
        16 => (3.5, (1.85, 0.45), 6.2),
        20 => (3.6, (1.75, 0.45), 7.2),
        24 => (3.6, (1.75, 0.45), 8.2),
        28 => (3.6, (1.75, 0.45), 10.2),
        _ => panic!("ssop pins must be 16, 20, 24 or 28"),
    };
    dual_row(&format!("SSOP-{pins}_5.3x{h}mm_P0.65mm"), &format!("SSOP, {pins} pins, 0.65 mm pitch, 5.3 mm body"), pins, 0.65, x, pad, (5.3, h))
}

// ---- passives

/// SMD aluminium electrolytic capacitor by can size `diameter x height` (mm): 4x5.4, 5x5.4,
/// 6.3x5.4, 6.3x7.7, 8x10 or 10x10. Pad 1 is the positive terminal.
pub fn elec_cap(diameter: f64, height: f64) -> Option<Footprint> {
    let (x, size) = match (diameter, height) {
        (4.0, 5.4) => (1.8, (2.6, 1.6)),
        (5.0, 5.4) => (2.2, (3.0, 1.6)),
        (6.3, 5.4) => (2.7, (3.5, 1.6)),
        (6.3, 7.7) => (2.7, (3.5, 1.6)),
        (8.0, 10.0) => (3.25, (3.5, 2.5)),
        (10.0, 10.0) => (4.0, (4.0, 2.5)),
        _ => return None,
    };
    let mut it = Items::default();
    it.add(rect_pad("1", (-x, 0.0), size));
    it.add(rect_pad("2", (x, 0.0), size));
    let h = diameter / 2.0 + 0.1;
    let inner = x - size.0 / 2.0 - 0.2;
    it.line((-inner, h), (inner, h));
    it.line((-inner, -h), (inner, -h));
    let bx = -(x + size.0 / 2.0 + 0.3);
    it.line((bx, size.1 / 2.0), (bx, -size.1 / 2.0));
    it.line((bx - 0.3, 0.0), (bx + 0.3, 0.0));
    Some(it.finish(&format!("CP_Elec_{diameter}x{height}"), &format!("SMD electrolytic capacitor, {diameter} x {height} mm can, pad 1 positive")))
}

/// SMD power inductor, square body `4`, `6` or `8` mm. The pads are the ones Bourns
/// prints for SRN4018, SRN6045 and SRN8040; check the datasheet of the inductor you choose.
pub fn power_inductor(size: u32) -> Option<Footprint> {
    let (x, pad_size) = match size {
        4 => (1.525, (1.5, 3.6)),
        6 => (2.15, (2.0, 6.0)),
        8 => (2.8, (2.6, 8.2)),
        _ => return None,
    };
    let mut it = Items::default();
    it.add(rect_pad("1", (-x, 0.0), pad_size));
    it.add(rect_pad("2", (x, 0.0), pad_size));
    let h = f64::from(size) / 2.0 + 0.15;
    let inner = x - pad_size.0 / 2.0 - 0.2;
    it.line((-inner, h), (inner, h));
    it.line((-inner, -h), (inner, -h));
    Some(it.finish(&format!("L_SMD_{size}x{size}mm"), &format!("SMD power inductor, {size} x {size} mm")))
}

/// Axial through-hole resistor (DIN0207 style, 1.6 mm pads, 0.8 mm holes), `pitch` 7.62 or 10.16.
pub fn axial_resistor(pitch: f64) -> Footprint {
    assert!((pitch - 7.62).abs() < 1e-9 || (pitch - 10.16).abs() < 1e-9, "axial pitch must be 7.62 or 10.16");
    let mut it = Items::default();
    it.add(tht("1", mms(0.0, 0.0), mm(1.6), mm(0.8), false));
    it.add(tht("2", mms(pitch, 0.0), mm(1.6), mm(0.8), false));
    let (x0, x1) = (pitch / 2.0 - 3.15, pitch / 2.0 + 3.15);
    it.rect(x0, 1.25, x1, -1.25);
    it.finish(&format!("R_Axial_DIN0207_L6.3mm_D2.5mm_P{pitch:.2}mm_Horizontal"), "Axial resistor, 0207, horizontal")
}

/// Radial electrolytic capacitor: diameter 5, 6.3, 8 or 10 mm. Pad 1 (square) is positive.
pub fn radial_cap(diameter: f64) -> Option<Footprint> {
    let pitch = match diameter {
        d if (d - 5.0).abs() < 1e-9 => 2.0,
        d if (d - 6.3).abs() < 1e-9 => 2.5,
        d if (d - 8.0).abs() < 1e-9 => 5.0,
        d if (d - 10.0).abs() < 1e-9 => 5.0,
        _ => return None,
    };
    let mut it = Items::default();
    it.add(tht("1", mms(0.0, 0.0), mm(1.6), mm(0.8), true));
    it.add(tht("2", mms(pitch, 0.0), mm(1.6), mm(0.8), false));
    let r = diameter / 2.0 + 0.1;
    let cx = pitch / 2.0;
    // A box round the can, with a plus beside pad 1.
    it.rect(cx - r, r, cx + r, -r);
    it.line((-1.7, 0.6), (-1.7, -0.6));
    it.line((-2.0, 0.0), (-1.4, 0.0));
    Some(it.finish(&format!("CP_Radial_D{diameter}mm_P{pitch:.2}mm"), &format!("Radial electrolytic capacitor, {diameter} mm can, pad 1 positive")))
}

// ---- connectors and markers

/// Right-angle 2.54 mm pin header, one row of `pins`.
pub fn pin_header_right_angle(pins: usize) -> Footprint {
    let mut it = Items::default();
    for i in 0..pins {
        it.add(tht(&(i + 1).to_string(), mms(0.0, -2.54 * i as f64), mm(1.7), mm(1.0), i == 0));
    }
    let bottom = -2.54 * (pins as f64 - 1.0) - 1.27;
    it.rect(1.51, 1.27, 4.04, bottom);
    it.finish(&format!("PinHeader_1x{pins:02}_P2.54mm_Horizontal"), &format!("Pin header, 1x{pins}, 2.54 mm, right angle"))
}

/// Two-pin screw terminal, `pitch` 5.0 or 5.08 mm (2.6 mm pads, 1.3 mm holes).
pub fn screw_terminal_2(pitch: f64) -> Footprint {
    assert!((pitch - 5.0).abs() < 1e-9 || (pitch - 5.08).abs() < 1e-9, "screw terminal pitch must be 5.0 or 5.08");
    let mut it = Items::default();
    it.add(tht("1", mms(0.0, 0.0), mm(2.6), mm(1.3), true));
    it.add(tht("2", mms(pitch, 0.0), mm(2.6), mm(1.3), false));
    it.rect(-2.6, 3.6, pitch + 2.6, -4.6);
    it.finish(&format!("TerminalBlock_1x02_P{pitch:.2}mm_Horizontal"), "2-pin screw terminal block")
}

/// A round SMD test point pad of `diameter` mm (1.5 or 2.0 are the usual sizes).
pub fn test_point(diameter: f64) -> Footprint {
    let mut it = Items::default();
    it.add(pad("1", (0.0, 0.0), (diameter, diameter), PadShape::Round, Expansion::default()));
    it.finish(&format!("TestPoint_Pad_D{diameter}mm"), &format!("Test point, {diameter} mm round pad"))
}

/// A 1 mm round fiducial with a 2 mm solder mask opening. The pad has no name.
pub fn fiducial() -> Footprint {
    let mut it = Items::default();
    it.add(pad("", (0.0, 0.0), (1.0, 1.0), PadShape::Round, Expansion { mask: Some(nm(0.5)), paste: None, tented: Default::default() }));
    it.finish("Fiducial_1mm_Mask2mm", "Fiducial, 1 mm pad, 2 mm mask opening")
}

/// 5.0 x 5.0 mm PLCC-4 addressable LED (WS2812B, SK6812 style), pad 1 top left, counter-clockwise.
pub fn led_plcc4_5050() -> Footprint {
    let mut it = Items::default();
    for (n, x, y) in [("1", -2.45, 1.65), ("2", -2.45, -1.65), ("3", 2.45, -1.65), ("4", 2.45, 1.65)] {
        it.add(rect_pad(n, (x, y), (1.5, 0.9)));
    }
    it.line((-1.6, 2.7), (1.6, 2.7));
    it.line((-1.6, -2.7), (1.6, -2.7));
    pin1_marker(&mut it, (-2.5, -2.5, 2.5, 2.5));
    it.finish("LED_PLCC4_5.0x5.0mm_P3.2mm", "PLCC-4 LED, 5.0 x 5.0 mm, pad 1 top left, counter-clockwise")
}
