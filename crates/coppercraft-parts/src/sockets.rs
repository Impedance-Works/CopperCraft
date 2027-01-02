//! An HDMI socket and a row of flat cable connectors, each from one manufacturer's drawing. The
//! pads are the recommended layout as printed, seen from the component side with the opening at the
//! bottom, millimetres. None is marked verified.

use super::generate::{Items, part, pin1_marker};
use super::{Part, connectors, mm, mms, smd};
use coppercraft_model::pcb::{self, Hole, Layer, Pad, PadShape};
use serde_json::json;

/// Contact names of an HDMI type A socket, 1 to 19: pin table of Same Sky's HD12-19-SMT-TR
/// datasheet rev 1.01, page 3. The type fixes them, so they hold for every manufacturer.
const HDMI: [&str; 19] = [
    "D2+", "D2 SHIELD", "D2-", "D1+", "D1 SHIELD", "D1-", "D0+", "D0 SHIELD", "D0-", "CK+", "CK SHIELD", "CK-",
    "CEC", "UTILITY", "SCL", "SDA", "DDC/CEC GND", "+5V", "HPD",
];

const HDMI_DRAWING: &str = "https://www.farnell.com/datasheets/3191441.pdf";
const FFC_DRAWING: &str = "GCT drawing FFC2B28, FPC 0.5 mm pitch, side entry, dual contact, back flip";

/// The sizes of GCT's FFC2B28 its drawing marks as tooled.
const FFC: [usize; 18] = [4, 5, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32, 34, 40];

/// HDMI type A socket, right angle, Switchcraft RAHHD19TR.
fn hdmi_a() -> Part {
    let mut it = Items::default();
    // From the middle of the body to the line of the rear slots. The mouth is 4.60 in front of the
    // front legs and the legs 5.96 apart, in a body 12.14 deep.
    let (front, deep) = (4.60 + 5.96, 12.14);
    let rear = front - deep / 2.0;
    for i in 0..19 {
        it.add(smd(&(i + 1).to_string(), mms(4.5 - 0.5 * i as f64, rear + 2.06 - 1.30), mms(0.28, 2.60)));
    }
    for x in [-7.25, 7.25] {
        for (y, pad, slot) in [(rear, 3.10, 2.50), (rear - 5.96, 2.30, 1.70)] {
            let hole = Some(Hole { diameter: mm(0.90), slot: Some(mm(slot)), plated: true });
            it.add(pcb::Kind::Pad(Pad {
                name: "S1".into(), at: mms(x, y), angle: 90.0, layer: Layer::MultiLayer, shape: PadShape::RoundRect(100), size: mms(pad, 1.50),
                bottom: None, mid: None, expansion: Default::default(), hole, net: None,
            }));
        }
    }
    let (w, h) = (7.5, deep / 2.0);
    it.rect(-w, h, w, -h);
    it.add(pcb::Kind::Track { layer: Layer::BOARD_EDGE, a: mms(-w, rear - 9.55), b: mms(w, rear - 9.55), width: mm(0.1) });
    let numbers: Vec<String> = (1..=19).map(|i| i.to_string()).collect();
    let mut pins: Vec<(&str, &str)> = HDMI.into_iter().zip(numbers.iter().map(String::as_str)).collect();
    pins.push(("SHIELD", "S1"));
    let mut p = part(
        "HDMI-A-RECEPTACLE", "J", "HDMI type A receptacle, 19 contacts, right angle, surface mount with 4 shell legs, Switchcraft RAHHD19TR", "",
        connectors::hdmi(&pins), it.finish("HDMI_A_Receptacle_Switchcraft_RAHHD19TR_Horizontal", ""),
    );
    p.mpn = "RAHHD19TR".into();
    p.manufacturer = "Switchcraft".into();
    p.datasheet = HDMI_DRAWING.into();
    p.datasheet_rev = "drawing RAHHD19TR rev A, 2020-10-22, sheet 1".into();
    p.checked_against = "the Switchcraft RAHHD19TR recommended PCB layout (drawing rev A), pad positions and sizes".into();
    p.footprint_source = Some(json!({
        "kind": "datasheet_land_pattern", "document": HDMI_DRAWING, "revision": p.datasheet_rev,
        "dims": "19 pads 0.28 x 2.60 at 0.50, position 1 on the right; slots 14.50 apart, rear 3.10 x 1.50 pad over 2.50 x 0.90, its centre 2.06 in front of the contacts' rear edge, front 2.30 x 1.50 over 1.70 x 0.90, 5.96 in front of the rear ones; PCB edge 9.55 in front of the rear slots",
        "note": "The origin (middle of the body) and the pad name S1 are ours. Contact names from Same Sky HD12-19-SMT-TR rev 1.01, page 3; unverified",
    }));
    p
}

/// Flat cable connector with `n` contacts at 0.5 mm, GCT FFC2B28. The cable goes in at the front
/// and the latch is at the back, over the contacts' pads.
fn ffc(n: usize) -> Part {
    let mut it = Items::default();
    let (span, width) = (0.5 * (n as f64 - 1.0), 0.5 * n as f64 + 2.0);
    // 3.30 from the contact pads' rear edge to the mounting pads' front edge, both 0.80 long.
    let y = (3.30 - 0.80) / 2.0;
    for i in 0..n {
        it.add(smd(&(i + 1).to_string(), mms(0.5 * i as f64 - span / 2.0, y), mms(0.30, 0.80)));
    }
    for s in [-1.0, 1.0] {
        it.add(smd("M1", mms(s * (span / 2.0 + 0.95), -y), mms(0.40, 0.80)));
    }
    // The body, 2.90 deep: the layout draws its front about 0.15 in front of the mounting pads, with no dimension.
    let front = -1.65 - 0.15;
    let body = (-width / 2.0, front, width / 2.0, front + 2.90);
    it.rect(body.0, body.1, body.2, body.3);
    // The housing is 1.25 wider than the row at each end, too far for a mark beside it: it goes behind contact 1.
    pin1_marker(&mut it, (-span / 2.0, front, span / 2.0, front + 2.90));
    let mut p = part(
        &format!("FFC-{n}P-0.5"), "J", &format!("Flat cable (FFC, FPC) connector, {n} contacts, 0.5 mm pitch, side entry, contacts on both sides, GCT FFC2B28 (M1 are the mounting tabs)"), "",
        connectors::flat_cable(n), it.finish(&format!("FFC_GCT_FFC2B28-{n:02}_1x{n:02}-1MP_P0.50mm_BackFlip_Horizontal"), ""),
    );
    p.mpn = format!("FFC2B28-{n:02}-G");
    p.manufacturer = "GCT".into();
    p.datasheet_rev = "drawing FFC2B28 rev A5, 2023-06-09, sheet 1 of 2".into();
    p.checked_against = "the GCT FFC2B28 recommended PCB layout (drawing rev A5), pad positions and sizes".into();
    p.footprint_source = Some(json!({
        "kind": "datasheet_land_pattern", "document": FFC_DRAWING, "revision": p.datasheet_rev,
        "dims": "contact pads 0.30 x 0.80 at 0.50, mounting pads 0.40 x 0.80 centred 0.95 outside the end contacts, 3.30 over both rows",
        "note": "The origin and the pad name M1 are ours; unverified",
    }));
    p
}

pub(crate) fn all() -> Vec<Part> {
    std::iter::once(hdmi_a()).chain(FFC.map(ffc)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Name, left, bottom, right and top of every pad, millimetres.
    fn pads(p: &Part) -> Vec<(String, [f64; 4])> {
        p.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind {
            let r = crate::tidy::pad_rect(p);
            Some((p.name.clone(), [r.min.x, r.min.y, r.max.x, r.max.y].map(|v| v as f64 / 1e6)))
        } else { None }).collect()
    }

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 2e-6, "{a} is not {b}");
    }

    fn middle(r: &[f64; 4]) -> (f64, f64) {
        ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
    }

    #[test]
    fn the_hdmi_socket_is_as_switchcraft_dimensions_it() {
        let part = hdmi_a();
        let pads = pads(&part);
        let at = |n: &str| pads.iter().filter(|p| p.0 == n).map(|p| p.1).collect::<Vec<_>>();
        let (first, last) = (at("1")[0], at("19")[0]);
        near(middle(&first).0 - middle(&last).0, 9.00);
        near(middle(&first).0 - middle(&at("2")[0]).0, 0.50);
        near(first[3] - first[1], 2.60);
        let mut slots = at("S1");
        assert_eq!(slots.len(), 4);
        slots.sort_by(|a, b| b[1].total_cmp(&a[1]).then(a[0].total_cmp(&b[0])));
        near(slots[1][2] - slots[0][0], 14.50 + 1.50);
        near(first[3] - middle(&slots[0]).1, 2.06);
        near(middle(&slots[0]).1 - middle(&slots[2]).1, 5.96);
        near(slots[0][3] - slots[0][1], 3.10);
        near(slots[2][3] - slots[2][1], 2.30);
        let edge = part.footprint.items.iter().find_map(|i| if let pcb::Kind::Track { layer: Layer::BOARD_EDGE, a, .. } = &i.kind { Some(a.y as f64 / 1e6) } else { None }).unwrap();
        near(middle(&slots[0]).1 - edge, 9.55);
    }

    #[test]
    fn the_flat_cable_connectors_are_as_gct_dimensions_them() {
        // Contacts, overall width A and contact span B from the drawing's table.
        for (n, a, b) in [(4, 4.00, 1.50), (10, 7.00, 4.50), (24, 14.00, 11.50), (40, 22.00, 19.50)] {
            let part = ffc(n);
            let pads = pads(&part);
            let (first, last, tabs) = (pads[0].1, pads[n - 1].1, &pads[n..]);
            assert_eq!((pads[0].0.as_str(), tabs.len()), ("1", 2));
            near(middle(&last).0 - middle(&first).0, b);
            near(tabs[1].1[2] - tabs[0].1[0], b + 2.0 * 0.95 + 0.40);
            assert!(tabs[1].1[2] - tabs[0].1[0] < a, "the tabs are under the body");
            near(first[3] - tabs[0].1[1], 3.30);
        }
    }

    #[test]
    fn every_contact_has_its_pad() {
        for p in all() {
            for pin in &p.symbol.pins {
                assert!(pads(&p).iter().any(|q| q.0 == pin.number), "{} {}", p.id, pin.number);
            }
            assert!(p.verified.is_none(), "{}", p.id);
            let listed = crate::Library::default().get(&p.id).unwrap().checked_against.clone();
            assert_eq!(listed, p.checked_against, "no other check is claimed");
        }
    }
}
