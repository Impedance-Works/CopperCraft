//! Starter parts read from manufacturers' datasheets: a synchronous buck converter and a 2-pole
//! screw terminal. Pin tables and land patterns are from the documents named in each part; none
//! is marked verified (that needs a person).

use super::generate::{Items, Side, part, pin1_marker, typed_symbol};
use super::{Part, mms, smd};
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{self, Hole, Layer, Pad, PadShape};
use coppercraft_model::sch::PinType::{Input, OpenCollector, Output, Power};

/// TPS62160DSG (Texas Instruments): 3 to 17 V, 1 A step-down converter, 8-pin WSON 2 x 2 mm with
/// exposed pad. Pin table from SLVSAM2E (May 2017) section 6, land pattern from the DSG0008A example
/// board layout (8 pads 0.5 x 0.25, pitch 0.5, columns 1.9 apart, exposed pad 0.9 x 1.6).
pub fn tps62160() -> Part {
    let sym = typed_symbol(&[
        ("VIN", "2", Side::Top, Power),
        ("EN", "3", Side::Left, Input),
        ("FB", "5", Side::Left, Input),
        ("VOS", "6", Side::Right, Input),
        ("SW", "7", Side::Right, Output),
        ("PG", "8", Side::Right, OpenCollector),
        ("PGND", "1", Side::Bottom, Power),
        ("AGND", "4", Side::Bottom, Power),
        ("EP", "9", Side::Bottom, Power),
    ]);
    let mut it = Items::default();
    for (n, x, y) in [("1", -0.95, 0.75), ("2", -0.95, 0.25), ("3", -0.95, -0.25), ("4", -0.95, -0.75), ("5", 0.95, -0.75), ("6", 0.95, -0.25), ("7", 0.95, 0.25), ("8", 0.95, 0.75)] {
        it.add(smd(n, mms(x, y), mms(0.5, 0.25)));
    }
    it.add(smd("9", mms(0.0, 0.0), mms(0.9, 1.6)));
    // Silk clear of the pads, and a pin 1 mark beside the first pad.
    it.line((-0.5, 1.15), (0.5, 1.15));
    it.line((-0.5, -1.15), (0.5, -1.15));
    pin1_marker(&mut it, (-1.0, -1.0, 1.0, 1.0));
    let mut p = part("TPS62160DSG", "U", "TPS62160 3 to 17 V 1 A step-down converter with DCS-Control, adjustable output, WSON-8 2 x 2 mm (EP is AGND)", "TPS62160", sym, it.finish("WSON-8-1EP_2x2mm_P0.5mm_EP0.9x1.6mm", ""));
    p.mpn = "TPS62160DSG".into();
    p.manufacturer = "Texas Instruments".into();
    p.datasheet = "https://www.ti.com/lit/ds/symlink/tps62160.pdf".into();
    p.datasheet_rev = "SLVSAM2E (November 2011, revised May 2017)".into();
    p.checked_against = "TI datasheet SLVSAM2E: pin table (section 6) and the DSG0008A example board layout (pads equal to it by construction); KiCad Texas_DSG0008A_WSON-8-1EP_2x2mm_P0.5mm_EP0.9x1.6mm has the same pitch, columns and exposed pad, with 0.6 mm wide signal pads against TI's 0.5 mm".into();
    p
}

/// 2-pole screw terminal, Same Sky (formerly CUI Devices) TB002-500, 5.00 mm pitch, wire to board.
/// The datasheet's PCB layout gives pitch 5.00 and hole 1.30 mm for 1.00 mm pins; it gives no pad
/// size, so the 2.6 mm round pad (hole plus 0.65 mm ring) is ours, and the body outline is the
/// drawing's 10.00 x 7.60 with the pin row 4.10 mm from one edge.
pub fn tb002_500_02() -> Part {
    let sym = typed_symbol(&[("1", "1", Side::Left, Power), ("2", "2", Side::Left, Power)]);
    let mut it = Items::default();
    for (i, n) in ["1", "2"].iter().enumerate() {
        it.add(pcb::Kind::Pad(Pad {
            name: (*n).into(),
            at: mms(5.0 * i as f64, 0.0),
            angle: 0.0,
            layer: Layer::MultiLayer,
            shape: if i == 0 { PadShape::Rect } else { PadShape::Round },
            size: pt(mm(2.6), mm(2.6)),
            bottom: None,
            mid: None,
            mid_layers: None,
            expansion: Default::default(),
            hole: Some(Hole { diameter: mm(1.3), slot: None, plated: true }),
            net: None,
        }));
    }
    it.rect(-2.5, -4.1, 7.5, 3.5);
    let mut p = part("TB002-500-02", "J", "2-pole screw terminal, 5.00 mm pitch, through hole, wire to board (Same Sky TB002-500)", "TB002-500-02", sym, it.finish("TerminalBlock_SameSky_TB002-500-02_1x02_P5.00mm_Horizontal", ""));
    p.mpn = "TB002-500-02BE".into();
    p.manufacturer = "Same Sky (CUI Devices)".into();
    p.datasheet = "https://www.cuidevices.com/product/resource/tb002-500.pdf".into();
    p.datasheet_rev = "date 09/12/2024, page 2 of 3".into();
    p.checked_against = "Same Sky TB002-500 datasheet, PCB layout: pitch 5.00 mm, hole 1.30 mm; pad size and the side the wire enters are not in the datasheet".into();
    p.footprint_source = Some(serde_json::json!({
        "kind": "datasheet_pcb_layout", "document": p.datasheet, "revision": p.datasheet_rev,
        "dims": "pitch 5.00, hole 1.30 for 1.00 pins, body L = P x N = 10.00 by 7.60, pins 2.50 from the end and 4.10 from one long edge",
        "note": "pad size 2.6 mm is ours (hole + 0.65 mm ring); MPN follows the datasheet part number key TB002-500-<screw><poles><colour> with blue (BE) as the standard colour, confirm it is orderable",
    }));
    p
}

pub fn all() -> Vec<Part> {
    vec![tps62160(), tb002_500_02()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::pcb::Kind;

    fn pad(p: &Part, name: &str) -> Pad {
        p.footprint.items.iter().find_map(|i| if let Kind::Pad(a) = &i.kind { (a.name == name).then(|| a.clone()) } else { None }).unwrap_or_else(|| panic!("no pad {name}"))
    }
    fn mmv(v: i64) -> f64 {
        v as f64 / 1e6
    }

    #[test]
    fn tps62160_pins_and_pads_follow_the_datasheet() {
        let p = tps62160();
        let names: Vec<_> = p.symbol.pins.iter().map(|x| (x.number.as_str(), x.name.as_str())).collect();
        for want in [("1", "PGND"), ("2", "VIN"), ("3", "EN"), ("4", "AGND"), ("5", "FB"), ("6", "VOS"), ("7", "SW"), ("8", "PG"), ("9", "EP")] {
            assert!(names.contains(&want), "{want:?} in {names:?}");
        }
        assert_eq!(p.symbol.pins.len(), 9);
        assert_eq!(p.footprint.items.iter().filter(|i| matches!(i.kind, Kind::Pad(_))).count(), 9);
        // Pin 1 top left, 4 bottom left, 5 bottom right, 8 top right; columns 1.9 mm apart.
        let at = |n: &str| (mmv(pad(&p, n).at.x), mmv(pad(&p, n).at.y));
        assert_eq!((at("1"), at("4")), ((-0.95, 0.75), (-0.95, -0.75)));
        assert_eq!((at("5"), at("8"), at("9")), ((0.95, -0.75), (0.95, 0.75), (0.0, 0.0)));
        assert_eq!((mmv(pad(&p, "9").size.x), mmv(pad(&p, "9").size.y)), (0.9, 1.6));
        // The datasheet pattern is matched, and the part is reference-checked at most.
        assert_eq!(p.trust(), crate::Trust::ReferenceChecked);
        assert!(crate::datasheet::lands().iter().any(|l| l.part_id == "TPS62160DSG"));
    }

    #[test]
    fn screw_terminal_holes_are_5mm_apart_and_1_3_wide() {
        let p = tb002_500_02();
        assert_eq!(p.symbol.pins.len(), 2);
        let (a, b) = (pad(&p, "1"), pad(&p, "2"));
        assert_eq!(mmv(b.at.x - a.at.x), 5.0);
        assert_eq!((mmv(a.hole.as_ref().unwrap().diameter), mmv(b.hole.as_ref().unwrap().diameter)), (1.3, 1.3));
        assert_eq!(p.trust(), crate::Trust::ReferenceChecked);
        assert!(p.checked_against.contains("pad size"));
    }
}
