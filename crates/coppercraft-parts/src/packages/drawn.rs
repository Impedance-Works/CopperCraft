//! Land patterns and package sizes typed from a manufacturer's package drawing, each with the
//! document it came from. Leads are on the left with pin 1 at the top, counter-clockwise.
//! All lengths here are millimetres.

use super::{pad, rect_pad, two_pads};
use crate::generate::{Items, pin1_marker};
use crate::{mm, mms, tht};
use coppercraft_model::geom::mm as nm;
use coppercraft_model::pcb::{Expansion, Footprint, PadShape};

/// A footprint and the drawing its sizes were typed from.
pub(crate) struct Drawn {
    pub footprint: Footprint,
    pub source: &'static str,
}

/// Pins 1 and 2 on the left and 3 on the right: pads `length` by `width`, rows `2 * x` apart.
fn three_lead(name: &str, description: &str, x: f64, pitch: f64, pad: (f64, f64), body: (f64, f64)) -> Footprint {
    let mut it = Items::default();
    for (n, at) in [("1", (-x, pitch / 2.0)), ("2", (-x, -pitch / 2.0)), ("3", (x, 0.0))] {
        it.add(rect_pad(n, at, pad));
    }
    let y = (body.1 / 2.0 + 0.1).max(pitch / 2.0 + pad.1 / 2.0 + 0.2);
    let half = body.0 / 2.0;
    it.line((-half, y), (half, y));
    it.line((-half, -y), (half, -y));
    pin1_marker(&mut it, (-half, -body.1 / 2.0, half, body.1 / 2.0));
    it.finish(name, description)
}

pub(crate) fn sot23() -> Drawn {
    Drawn {
        footprint: three_lead("SOT-23-3_0.95x0.56mm", "SOT-23 (TO-236), 3 pins, 0.95 mm pitch", 0.975, 1.9, (0.95, 0.56), (1.3, 2.92)),
        source: "onsemi 98ASB42226B issue AV (SOT-23, case 318), recommended mounting footprint",
    }
}

/// SOT-23 with 5 or 6 pins; with 5 the middle of the right side is empty.
pub(crate) fn sot23_5_6(pins: usize) -> Drawn {
    let source = match pins {
        5 => "TI DBV0005A, drawing 4214839/K (SOT-23-5), land pattern example",
        6 => "TI DBV0006A, drawing 4214840/G (SOT-23-6), land pattern example",
        _ => panic!("SOT-23 with {pins} pins is not one of these"),
    };
    let (x, pitch, body) = (1.3, 0.95, (1.6, 2.9));
    let left = [(-x, pitch), (-x, 0.0), (-x, -pitch)];
    let right = [(x, -pitch), (x, 0.0), (x, pitch)];
    let mut it = Items::default();
    for (i, at) in left.into_iter().chain(right.into_iter().filter(|p| pins == 6 || p.1 != 0.0)).enumerate() {
        it.add(rect_pad(&(i + 1).to_string(), at, (1.1, 0.6)));
    }
    let (half, y) = (body.0 / 2.0, body.1 / 2.0 + 0.1);
    it.line((-half, y), (half, y));
    it.line((-half, -y), (half, -y));
    pin1_marker(&mut it, (-half, -body.1 / 2.0, half, body.1 / 2.0));
    Drawn { footprint: it.finish(&format!("SOT-23-{pins}_1.1x0.6mm"), &format!("SOT-23, {pins} pins, 0.95 mm pitch")), source }
}

pub(crate) fn sot323() -> Drawn {
    Drawn {
        footprint: three_lead("SOT-323_SC-70-3", "SOT-323 (SC-70), 3 pins, 0.65 mm pitch", 0.95, 1.3, (0.9, 0.7), (1.25, 2.0)),
        source: "onsemi 98ASB42819B issue R (SC-70, case 419), soldering footprint",
    }
}

/// D2PAK with the tab joined to the middle pin (two pads named 2).
pub(crate) fn d2pak() -> Drawn {
    let mut it = Items::default();
    // The drawing leaves the middle lead out, because it is cut short; here it has a pad like the others.
    for (n, y) in [("1", 2.54), ("2", 0.0), ("3", -2.54)] {
        it.add(rect_pad(n, (-6.15, y), (4.29, 1.6)));
    }
    it.add(pad("2", (3.645, 0.0), (9.3, 11.07), PadShape::Rect, Expansion { mask: None, paste: Some(-nm(0.6)), tented: Default::default() }));
    for y in [5.5, -5.5] {
        it.line((-2.6, y), (-1.3, y));
        it.line((-2.6, y), (-2.6, y * 0.66));
    }
    pin1_marker(&mut it, (-2.6, -5.5, 6.5, 5.5));
    Drawn {
        footprint: it.finish("TO-263-3_TabPin2", "D2PAK (TO-263), 3 pins and tab (pin 2), 2.54 mm pitch"),
        source: "onsemi 98AON56370E issue F (D2PAK, case 418AJ), recommended mounting footprint; the middle lead's pad is the size of the other two",
    }
}

/// Standing up, seen from above with the front of the case at the bottom and the tab at the top.
pub(crate) fn to220() -> Drawn {
    let mut it = Items::default();
    for (i, n) in ["1", "2", "3"].iter().enumerate() {
        it.add(tht(n, mms(2.54 * i as f64, 0.0), mm(1.7), mm(1.2), i == 0));
    }
    // Case 221A: 10.53 wide, 4.83 deep, the leads at most 2.79 from the back of the tab.
    it.rect(2.54 - 5.27, -2.79, 2.54 + 5.27, 2.79);
    it.line((2.54 - 5.27, 1.4), (2.54 + 5.27, 1.4));
    Drawn {
        footprint: it.finish("TO-220-3_Vertical", "TO-220, 3 pins, 2.54 mm pitch, standing up, tab at the top"),
        source: "TI KCS0003B, drawing 4222214/B (TO-220), land pattern example; outline from onsemi case 221A",
    }
}

/// Leads formed to 2.6 mm, seen from above with the flat side at the bottom.
pub(crate) fn to92() -> Drawn {
    let mut it = Items::default();
    for (i, n) in ["1", "2", "3"].iter().enumerate() {
        it.add(tht(n, mms(2.6 * i as f64, 0.0), mm(1.4), mm(0.9), i == 0));
    }
    // Case 29: 5.2 across, the flat 1.3 in front of the leads and the round side 2.35 behind.
    let (centre, radius, flat) = ((2.6, -0.25), 2.6, -1.3);
    let start = f64::asin((flat - centre.1) / radius);
    let at = |k: u32| {
        let a = start + (std::f64::consts::PI - 2.0 * start) * f64::from(k) / 24.0;
        (centre.0 + radius * a.cos(), centre.1 + radius * a.sin())
    };
    it.line(at(24), at(0));
    for k in 0..24 {
        // The outer leads stand on the outline, so it stops short of their pads.
        let clear = |p: (f64, f64)| [0.0, 5.2].iter().all(|x: &f64| (p.0 - x).hypot(p.1) > 1.3);
        if clear(at(k)) && clear(at(k + 1)) {
            it.line(at(k), at(k + 1));
        }
    }
    Drawn {
        footprint: it.finish("TO-92-3_Formed_P2.60mm", "TO-92, 3 pins, leads formed to 2.6 mm, flat side at the bottom"),
        source: "TI LP0003A, drawing 4215214/C (TO-92), land pattern for formed leads; outline from onsemi case 29-11",
    }
}

/// MiniMELF (SOD-80) diode. Pad 1 is the cathode.
pub(crate) fn minimelf() -> Drawn {
    let mut it = two_pads(1.875, (1.25, 2.0), (3.7, 1.6));
    it.line((-2.8, 1.0), (-2.8, -1.0));
    Drawn {
        footprint: it.finish("D_MiniMELF_SOD-80", "MiniMELF (SOD-80) diode, pad 1 cathode"),
        source: "Vishay 85557 rev. 2.2 (LL4148, MiniMELF SOD-80), footprint recommendation",
    }
}

/// An axial diode lying down; pad 1 (square) is the cathode. The holes are the thickest lead plus
/// 0.25 mm, rounded up to the next 0.1 mm.
pub(crate) fn diode_axial(package: &str) -> Drawn {
    let (hole, size, pitch, body, source) = match package {
        "DO-35" => (0.8, 1.6, 7.62, (4.56, 1.91), "onsemi 98AON13443G (DO-35, case 017AG), body and lead sizes; holes worked out from the lead"),
        "DO-41" => (1.2, 2.2, 10.16, (5.2, 2.7), "onsemi 98ASB42045B (DO-41, case 59-10), body and lead sizes; holes worked out from the lead"),
        _ => panic!("no axial {package}"),
    };
    let mut it = Items::default();
    it.add(tht("1", mms(0.0, 0.0), mm(size), mm(hole), true));
    it.add(tht("2", mms(pitch, 0.0), mm(size), mm(hole), false));
    let (x, y) = ((pitch - body.0) / 2.0, body.1 / 2.0 + 0.1);
    it.rect(x, y, pitch - x, -y);
    it.line((x + 0.8, y), (x + 0.8, -y));
    Drawn { footprint: it.finish(&format!("D_{package}_P{pitch:.2}mm"), &format!("{package} axial diode, {pitch:.2} mm pitch, pad 1 cathode")), source }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::pcb::Kind;

    /// TI's land pattern examples: pads 1.1 x 0.6, rows 2.6 apart, 0.95 pitch.
    #[test]
    fn sot23_with_5_and_6_pins_has_tis_pads() {
        for (pins, want) in [(5, vec![("1", -1.3, 0.95), ("2", -1.3, 0.0), ("3", -1.3, -0.95), ("4", 1.3, -0.95), ("5", 1.3, 0.95)]), (6, vec![("1", -1.3, 0.95), ("2", -1.3, 0.0), ("3", -1.3, -0.95), ("4", 1.3, -0.95), ("5", 1.3, 0.0), ("6", 1.3, 0.95)])] {
            let d = sot23_5_6(pins);
            let got: Vec<_> = d.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at, p.size)) } else { None }).collect();
            assert_eq!(got, want.iter().map(|(n, x, y)| (n.to_string(), mms(*x, *y), mms(1.1, 0.6))).collect::<Vec<_>>());
        }
        let lib = crate::Library::default();
        for id in ["LDO-SOT23-5-OUT-GND-IN-NC-EN", "LDO-SOT23-5-GND-IN-OUT-NC-EN"] {
            let p = lib.get(id).unwrap();
            assert_eq!(p.footprint, sot23_5_6(5).footprint, "{id}");
            assert!(p.checked_against.starts_with("TI DBV0005A"), "{id}");
        }
    }
}
