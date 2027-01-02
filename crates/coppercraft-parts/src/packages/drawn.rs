//! Land patterns and package sizes typed from a manufacturer's package drawing, each with the
//! document it came from. Leads are on the left with pin 1 at the top, counter-clockwise.
//! All lengths here are millimetres.

use super::rect_pad;
use crate::generate::{Items, pin1_marker};
use coppercraft_model::pcb::Footprint;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mms;
    use coppercraft_model::pcb::Kind;

    /// TI's land pattern examples: pads 1.1 x 0.6, rows 2.6 apart, 0.95 pitch.
    #[test]
    fn sot23_with_5_and_6_pins_has_tis_pads() {
        for (pins, want) in [(5, vec![("1", -1.3, 0.95), ("2", -1.3, 0.0), ("3", -1.3, -0.95), ("4", 1.3, -0.95), ("5", 1.3, 0.95)]), (6, vec![("1", -1.3, 0.95), ("2", -1.3, 0.0), ("3", -1.3, -0.95), ("4", 1.3, -0.95), ("5", 1.3, 0.0), ("6", 1.3, 0.95)])] {
            let d = sot23_5_6(pins);
            let got: Vec<_> = d.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at, p.size)) } else { None }).collect();
            assert_eq!(got, want.iter().map(|(n, x, y)| (n.to_string(), mms(*x, *y), mms(1.1, 0.6))).collect::<Vec<_>>());
        }
    }
}
