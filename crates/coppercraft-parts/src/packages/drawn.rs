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

/// Microchip's Packaging Specification, DS00000049BQ.
macro_rules! microchip {
    ($drawing:literal) => {
        concat!("Microchip Packaging Specification DS00000049BQ, drawing ", $drawing, ", recommended land pattern")
    };
}

/// Footprints by name, and the drawing each one's pads were typed from.
const SOURCES: &[(&str, &str)] = &[
    ("D_SOD-323", "onsemi 98ASB17533C issue L (SOD-323, case 477), recommended mounting footprint"),
    ("D_SMA", "onsemi 98AON04079D issue J (SMA, case 403D), recommended mounting footprint"),
    ("D_SMB", "onsemi 98ASB42669B issue J (SMB, case 403A), recommended mounting footprint"),
    ("D_SMC", "onsemi 98AON97675F issue B (SMC, case 403AC), recommended mounting footprint"),
    ("LED_PLCC-2_3.4x3.0mm", "Kingbright DSAL0586 V.4A, page 5, recommended soldering pattern"),
    ("SOT-223-3_TabPin2", microchip!("C04-2032A")),
    ("TO-252-3_TabPin2", "TI NDP0003B, drawing 4219870/A, land pattern example"),
    ("SOT-363_SC-70-6", "onsemi 98ASB42985B issue Z (SC-88, case 419B), recommended mounting footprint"),
    ("SOIC-8_3.9mm_P1.27mm", microchip!("C04-2057A")),
    ("SOIC-14_3.9mm_P1.27mm", microchip!("C04-2065A")),
    ("SOIC-16_3.9mm_P1.27mm", microchip!("C04-2108A")),
    ("TSSOP-8_4.4mm_P0.65mm", microchip!("C04-2086A")),
    ("TSSOP-14_4.4mm_P0.65mm", microchip!("C04-2087A")),
    ("TSSOP-16_4.4mm_P0.65mm", microchip!("C04-2068A")),
    ("TSSOP-20_4.4mm_P0.65mm", microchip!("C04-2088A")),
    ("MSOP-8_3x3mm_P0.65mm", microchip!("C04-2111A")),
    ("MSOP-10_3x3mm_P0.5mm", microchip!("C04-2021A")),
    ("SSOP-16_5.3x6.2mm_P0.65mm", "TI DB0016A, drawing 4220763/A, land pattern example"),
    ("SSOP-20_5.3x7.2mm_P0.65mm", microchip!("C04-2072A")),
    ("SSOP-24_5.3x8.2mm_P0.65mm", microchip!("C04-2132A")),
    ("SSOP-28_5.3x10.2mm_P0.65mm", microchip!("C04-2073A")),
    ("TQFP-32_7x7mm_P0.8mm", microchip!("C04-2074B")),
    ("CP_Elec_6.3x5.4", "Nichicon CAT.8100N, recommended land size"),
    ("L_SMD_6x6mm", "Bourns SRN6045 data sheet, recommended layout"),
    ("L_SMD_8x8mm", "Bourns SRN8040 data sheet, recommended layout"),
];

/// The drawing the pads of built-in footprint `name` were typed from, where they were.
pub(crate) fn source(name: &str) -> Option<&'static str> {
    // The two-way diodes have the same pads without the bar.
    let name = name.strip_suffix("_TwoWay").unwrap_or(name);
    match name {
        "SOT-23-3" => Some(sot23().source),
        "SOT-23-5" => Some(sot23_5_6(5).source),
        "SOT-23-6" => Some(sot23_5_6(6).source),
        _ if name.starts_with("JST_SH_SM") => Some("JST eSH.pdf, page 1, PC board layout of the side entry type"),
        _ => SOURCES.iter().find(|(n, _)| *n == name).map(|(_, s)| *s),
    }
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

/// SOT-23 with 3, 5 or 6 pins on pads `pad` (length along the lead, width), rows `2 * x` apart.
/// With 5 pins the middle of the right side is empty.
pub(crate) fn sot23_pads(pins: usize, x: f64, pad: (f64, f64)) -> Footprint {
    let (name, pitch) = (format!("SOT-23-{pins}_{}x{}mm", pad.0, pad.1), 0.95);
    if pins == 3 {
        return three_lead(&name, "SOT-23 (TO-236), 3 pins, 0.95 mm pitch", x, 2.0 * pitch, pad, (1.3, 2.92));
    }
    assert!(pins == 5 || pins == 6, "SOT-23 with {pins} pins is not one of these");
    let left = [(-x, pitch), (-x, 0.0), (-x, -pitch)];
    let right = [(x, -pitch), (x, 0.0), (x, pitch)];
    let mut it = Items::default();
    for (i, at) in left.into_iter().chain(right.into_iter().filter(|p| pins == 6 || p.1 != 0.0)).enumerate() {
        it.add(rect_pad(&(i + 1).to_string(), at, pad));
    }
    let (half, y) = (0.8, 1.55);
    it.line((-half, y), (half, y));
    it.line((-half, -y), (half, -y));
    pin1_marker(&mut it, (-half, -1.45, half, 1.45));
    it.finish(&name, &format!("SOT-23, {pins} pins, 0.95 mm pitch"))
}

pub(crate) fn sot23() -> Drawn {
    Drawn { footprint: sot23_pads(3, 0.975, (0.95, 0.56)), source: "onsemi 98ASB42226B issue AV (SOT-23, case 318), recommended mounting footprint" }
}

/// SOT-23 with 5 or 6 pins.
pub(crate) fn sot23_5_6(pins: usize) -> Drawn {
    let source = if pins == 5 { "TI DBV0005A, drawing 4214839/K (SOT-23-5), land pattern example" } else { "TI DBV0006A, drawing 4214840/G (SOT-23-6), land pattern example" };
    Drawn { footprint: sot23_pads(pins, 1.3, (1.1, 0.6)), source }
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
    use crate::tidy::{MASK_EXPANSION, crosses, pad_rect};
    use coppercraft_model::pcb::{Kind, Layer};

    /// Every footprint with typed pads is made by a generator, its silkscreen stays off the pads and
    /// the pads stay 0.15 mm or more apart (the finest here is MSOP-10 at 0.5 mm pitch).
    #[test]
    fn silkscreen_and_neighbours_keep_clear_of_typed_pads() {
        let parts = crate::builtin();
        let made = [crate::generate::tssop(8), crate::generate::tssop(16)];
        for (name, _) in SOURCES {
            let fp = parts.iter().map(|p| &p.footprint).chain(&made).find(|f| f.name == *name).unwrap_or_else(|| panic!("no footprint {name}"));
            let pads: Vec<_> = fp.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((&p.name, pad_rect(p))) } else { None }).collect();
            assert!(pads.len() >= 2, "{name}");
            for (i, (a, p)) in pads.iter().enumerate() {
                for (b, q) in &pads[i + 1..] {
                    let gap = (q.min.x - p.max.x).max(p.min.x - q.max.x).max(q.min.y - p.max.y).max(p.min.y - q.max.y);
                    assert!(gap >= 150_000, "{name}: pads {a} and {b} are {gap} nm apart");
                }
            }
            for i in &fp.items {
                if let Kind::Track { layer: Layer::TopOverlay, a, b, width } = &i.kind {
                    for (n, p) in &pads {
                        assert!(!crosses(p.inflate(MASK_EXPANSION + width / 2), *a, *b), "{name}: silkscreen on pad {n}");
                    }
                }
            }
        }
    }

    /// JST prints 0.6 wide pads at 1.0 pitch, 0.7 from the last pad's middle to a 1.2 x 1.8 tab, and
    /// 4.0 and 5.55 from the tabs' far edge to the near and far edges of the pads.
    #[test]
    fn jst_sh_pads_are_the_ones_jst_prints() {
        for n in 2..=6 {
            let part = crate::builtin().into_iter().find(|p| p.id == format!("JST-SH-{n}-SIDE")).unwrap();
            assert!(part.checked_against.starts_with("JST eSH.pdf"), "{}", part.checked_against);
            let pads: Vec<_> = part.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.as_str(), pad_rect(p))) } else { None }).collect();
            let (tabs, pins): (Vec<_>, Vec<_>) = pads.into_iter().partition(|p| p.0 == "M1");
            assert_eq!((pins.len(), tabs.len()), (n, 2));
            let far = tabs[1].1.min.y;
            for (_, r) in &pins {
                assert_eq!((r.width(), r.min.y - far, r.max.y - far), (600_000, 4_000_000, 5_550_000));
            }
            let middle = |i: usize| pins[i].1.centre().x;
            assert!((1..n).all(|i| middle(i) - middle(i - 1) == 1_000_000));
            let tab = tabs[1].1;
            assert_eq!((tab.width(), tab.height(), tab.min.x - middle(n - 1)), (1_200_000, 1_800_000, 700_000));
        }
    }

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
