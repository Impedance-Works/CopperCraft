//! Raspberry Pi Compute Module 5 (CM5) carrier footprint.
//!
//! CopperCraft millimetres, Y-UP (Y up), with the origin at the bottom-left mounting hole (0, 0).
//! The numbers come from Raspberry Pi RP-008180-DS-9 (17 Dec 2026, sections 4.1-4.2) and
//! CM5IO rev 2 RP-008099-DD-1 (6 Oct 2025), and were checked against the official CM5IO rev 2
//! KiCad footprint: all 200 pad positions, the 0.7 x 0.2 mm pad size after its 270-degree
//! rotation, and the F.Cu, F.Paste and F.Mask layers match. They are recorded here unverified;
//! the matching symbol is added separately.
//!
//! The footprint has four unnumbered 2.7 mm NPTH mounting holes at x = 0, 33 and y = 0, 48, a
//! rounded body outline from (-3.5, -3.5) to (36.5, 51.5) with corner radius 3.5 mm, and 200
//! front-side rectangular SMD pads 0.7 mm wide (X) by 0.2 mm high (Y), with paste and mask. Each
//! mounting hole has a 2.7 mm pad and drill, a 1.7 mm radial solder mask margin (its own native
//! per-pad mask expansion), and a 1.7 mm copper clearance in the official reference. CopperCraft's
//! Pad has no copper clearance field, so each hole has a native all-copper footprint keepout at
//! 3.05 mm radius (1.35 mm hole radius plus 1.7 mm clearance), represented by a 64-sided polygon
//! circumscribed about that circle (sides tangent at 3.05 mm, corners at 3.054 mm). DRC keeps
//! tracks, vias, pads of other parts and free copper out of it; a footprint's own keepout does not
//! apply to its own copper, though all 200 signal pads lie outside it. Normal copper pours clear
//! the keepout plus the board clearance rule; internal plane pours ignore keepouts in the existing
//! engine, so each internal plane layer with a plane pour requires a layer-specific pour cutout
//! around each mounting hole, followed by `pcb.pour.repour` and measurement of the repoured fill
//! geometry (at least 3.05 mm from each hole centre); `pcb.drc` `keep_out` alone is not enough.
//! Pad size equals the drill, so the NPTH hole leaves no
//! copper annulus. The rounded outline's corner arcs
//! are centred on the holes at radius 3.5 mm, so the 3.05 mm mask opening radius stays 0.375 mm
//! from the silk line edge, clear of the 0.152 mm silk-to-mask clearance. For pin `i` from 1 to
//! 200, `row = ((i - 1) % 100) / 2`, `y = 31.3 - row * 0.4`, and `x = -2.04` for odd `i` or
//! `1.04` for even `i`, plus 34 when `i > 100`. Pins 1 and 101 are marked with filled silk dots
//! above their pads, clear of the pad mask clearance. Marker positions and the native 0.15 mm
//! silk line width are CopperCraft's own; the datasheet does not dimension them.
//!
//! The courtyard follows CopperCraft's native footprint finish: outline and pads plus 0.25 mm
//! IPC-7351B nominal excess (`tidy::COURTYARD_EXCESS`), recorded in `footprint_source` because
//! the datasheet gives no separate CM5 courtyard dimension.
//!
//! Mating connectors are Amphenol 10164227-1001A1RLF (mounted height 4.94 mm, no clearance
//! below) or 10164227-1004A1RLF (mounted height 7.44 mm, 2.5 mm clearance below). Wireless
//! placement guidance: keep 10 mm antenna clearance, no metal beneath the antenna, and a ground
//! plane cutout of at least 6.5 x 11 mm (ideally 8 x 15 mm). No antenna location is guessed here;
//! follow the CM5 module variant and Raspberry Pi guidance.

use crate::SILK;
use crate::generate::Items;
use crate::mms;
use coppercraft_model::geom::{Arc, Point, Polygon, mm, pt};
use coppercraft_model::pcb::{self, Footprint, Hole, Layer, Pad, PadShape, RegionKind};
use serde_json::{Value, json};

const DATASHEET: &str = "https://pip-assets.raspberrypi.com/categories/944-raspberry-pi-compute-module-5/documents/RP-008180-DS-9-cm5-datasheet.pdf";
const CM5IO: &str = "https://pip.raspberrypi.com/categories/1098-cm5";

const HOLE_DIAMETER: f64 = 2.7;
const HOLE_MASK_MARGIN: f64 = 1.7;
const HOLE_CLEARANCE: f64 = 1.7;
const HOLE_KEEPOUT_RADIUS: f64 = 3.05;
const HOLE_KEEPOUT_SIDES: usize = 64;
const HOLE_X: [f64; 2] = [0.0, 33.0];
const HOLE_Y: [f64; 2] = [0.0, 48.0];

const OUTLINE_X: [f64; 2] = [-3.5, 36.5];
const OUTLINE_Y: [f64; 2] = [-3.5, 51.5];
const CORNER_RADIUS: f64 = 3.5;

const PAD_COUNT: usize = 200;
const PAD_WIDTH_X: f64 = 0.7;
const PAD_HEIGHT_Y: f64 = 0.2;
const PAD_COLUMNS_X: [f64; 2] = [-2.04, 1.04];
const SECOND_GROUP_OFFSET_X: f64 = 34.0;
const FIRST_ROW_Y: f64 = 31.3;
const ROW_PITCH_Y: f64 = 0.4;

const MARKER_RADIUS: f64 = 0.2;
const MARKER_OFFSET_Y: f64 = 0.6;

const COURTYARD_ALLOWANCE: f64 = 0.25;

/// Fill a round silk mark, for pin 1 and pin 101.
fn silk_dot(it: &mut Items, x: f64, y: f64, radius: f64) {
    let centre = pt(mm(x), mm(y));
    let r = mm(radius);
    let outline = (0..32).map(|k| Point::polar(centre, r, k as f64 * 360.0 / 32.0)).collect();
    it.add(pcb::Kind::Region { layer: Layer::TopOverlay, polygon: Polygon::new(outline), kind: RegionKind::Copper });
}

/// A regular polygon circumscribed about the 3.05 mm clearance circle, so its edges are tangent to
/// that radius.
fn hole_keepout_outline(x: f64, y: f64) -> Vec<Point> {
    let centre = pt(mm(x), mm(y));
    let radius = mm(HOLE_KEEPOUT_RADIUS / (std::f64::consts::PI / HOLE_KEEPOUT_SIDES as f64).cos());
    (0..HOLE_KEEPOUT_SIDES).map(|k| Point::polar(centre, radius, k as f64 * 360.0 / HOLE_KEEPOUT_SIDES as f64)).collect()
}

/// A native all-copper footprint keepout around a mounting hole.
fn hole_keepout(it: &mut Items, x: f64, y: f64) {
    it.add(pcb::Kind::Region { layer: Layer::KeepOut, polygon: Polygon::new(hole_keepout_outline(x, y)), kind: RegionKind::KeepOut });
}

/// The rounded module outline on silk: four straight sides and four 90-degree arcs.
fn rounded_outline(it: &mut Items) {
    let (x0, x1) = (OUTLINE_X[0], OUTLINE_X[1]);
    let (y0, y1) = (OUTLINE_Y[0], OUTLINE_Y[1]);
    let r = CORNER_RADIUS;
    it.line((x0 + r, y0), (x1 - r, y0));
    it.line((x1, y0 + r), (x1, y1 - r));
    it.line((x1 - r, y1), (x0 + r, y1));
    it.line((x0, y1 - r), (x0, y0 + r));
    for (cx, cy, start) in [(x1 - r, y0 + r, 270.0), (x1 - r, y1 - r, 0.0), (x0 + r, y1 - r, 90.0), (x0 + r, y0 + r, 180.0)] {
        it.add(pcb::Kind::Arc { layer: Layer::TopOverlay, arc: Arc { centre: mms(cx, cy), radius: mm(r), start, sweep: 90.0 }, width: SILK });
    }
}

fn docs_source() -> Value {
    json!({
        "cm5_datasheet": {"url": DATASHEET, "revision": "RP-008180-DS-9, 17 Dec 2026, sections 4.1-4.2"},
        "cm5io": {"url": CM5IO, "revision": "RP-008099-DD-1, 6 Oct 2025 (CM5IO rev 2)"}
    })
}

fn hole_geometry_source() -> Value {
    json!({
        "reason": "CopperCraft's Pad has no per-pad copper clearance",
        "keepout": "native all-copper (Layer::KeepOut) footprint keepout at 3.05 mm radius (1.35 mm hole radius + 1.7 mm clearance), a 64-sided polygon circumscribed about that circle (sides tangent at 3.05 mm, corners at 3.054 mm)",
        "own_copper": "a footprint's own keepout does not apply to its own copper; all 200 signal pads lie outside it",
        "pad_size": "equals the drill, so the NPTH hole leaves no copper annulus"
    })
}

fn ordinary_copper_source() -> Value {
    let repour = json!({"command": "pcb.pour.repour", "params": {"board": 0}});
    let drc = json!({"command": "pcb.drc", "params": {"board": 0}, "expect": "no keep_out violations"});
    json!({
        "represented": true,
        "unresolved": false,
        "applies_to": ["tracks", "vias", "pads of other parts", "free copper", "normal copper pours"],
        "excludes": ["same-footprint copper", "internal plane pours"],
        "checks": [repour, drc]
    })
}

fn internal_planes_source() -> Value {
    let cutout_points = json!([["-3.05mm", "-3.05mm"], ["3.05mm", "-3.05mm"], ["3.05mm", "3.05mm"], ["-3.05mm", "3.05mm"]]);
    let place = json!({"command": "pcb.place.region", "params": {"board": 0, "kind": "pour_cutout", "layer": "GND", "points": cutout_points}});
    let repour = json!({"command": "pcb.pour.repour", "params": {"board": 0}});
    let list = json!({"command": "pcb.pour.list", "params": {"board": 0}});
    let verification = json!({
        "required": true,
        "method": "measure the repoured plane fill or fabrication Gerber geometry from every mounting-hole centre",
        "minimum_mm": HOLE_KEEPOUT_RADIUS,
        "not_sufficient": ["pcb.drc keep_out alone", "pcb.pour.list poured state alone", "fill flags alone"]
    });
    json!({
        "represented": false,
        "unresolved": true,
        "supported": true,
        "requires_pour_cutout": true,
        "pour_cutout_radius_mm": HOLE_KEEPOUT_RADIUS,
        "holes": 4,
        "layers": "each internal plane layer with a plane pour",
        "layer_selection": "the plane layer's stack name (for example GND) or copper number",
        "mechanism": "a layer-specific pour cutout on the plane layer around each mounting hole; internal plane pours ignore keepouts in the existing engine",
        "commands": [place, repour, list],
        "repeat": "once per mounting hole per internal plane layer; the example surrounds the hole at (0, 0), so translate its points to the other hole centres",
        "verification": verification
    })
}

fn mounting_holes_source() -> Value {
    let geometry = hole_geometry_source();
    let ordinary = ordinary_copper_source();
    let planes = internal_planes_source();
    json!({
        "count": 4,
        "diameter_mm": HOLE_DIAMETER,
        "plated": false,
        "numbered": false,
        "x_mm": HOLE_X,
        "y_mm": HOLE_Y,
        "solder_mask_margin_mm": HOLE_MASK_MARGIN,
        "solder_mask_margin_represented": true,
        "clearance_mm": HOLE_CLEARANCE,
        "clearance_represented": true,
        "clearance_unresolved": true,
        "clearance_keepout_radius_mm": HOLE_KEEPOUT_RADIUS,
        "reference": "official CM5IO rev 2 reference pad: 2.7 mm size and drill, 1.7 mm radial solder_mask_margin and 1.7 mm clearance; the mask margin is stored as each hole pad's own native mask expansion, preserved unchanged",
        "geometry": geometry,
        "clearance_ordinary_copper": ordinary,
        "clearance_internal_planes": planes
    })
}

fn outline_source() -> Value {
    json!({
        "layer": "top_overlay",
        "x_mm": OUTLINE_X,
        "y_mm": OUTLINE_Y,
        "corner_radius_mm": CORNER_RADIUS
    })
}

fn pads_source() -> Value {
    json!({
        "count": PAD_COUNT,
        "side": "front",
        "type": "smd",
        "shape": "rect",
        "width_x_mm": PAD_WIDTH_X,
        "height_y_mm": PAD_HEIGHT_Y,
        "paste": true,
        "mask": true,
        "columns_x_mm": PAD_COLUMNS_X,
        "second_group_offset_x_mm": SECOND_GROUP_OFFSET_X,
        "first_row_y_mm": FIRST_ROW_Y,
        "row_pitch_y_mm": ROW_PITCH_Y,
        "formula": "pin i = 1..200: row = ((i - 1) % 100) / 2; y = 31.3 - row * 0.4; x = -2.04 if i is odd else 1.04, plus 34 if i > 100"
    })
}

fn markers_source() -> Value {
    json!({
        "pins": [1, 101],
        "layer": "top_overlay",
        "radius_mm": MARKER_RADIUS,
        "offset_y_mm": MARKER_OFFSET_Y,
        "note": "filled silk dots above pads 1 and 101, clear of the pad mask and silk-to-mask clearance; positions are CopperCraft's, not dimensioned by the datasheet"
    })
}

fn courtyard_source() -> Value {
    json!({
        "allowance_mm": COURTYARD_ALLOWANCE,
        "note": "outline and pads plus 0.25 mm IPC-7351B nominal courtyard excess (tidy::COURTYARD_EXCESS); no separate CM5 courtyard dimension in the datasheet"
    })
}

fn mating_connector_source() -> Value {
    let options = json!([
        {"mpn": "10164227-1001A1RLF", "mounted_height_mm": 4.94, "clearance_below_mm": 0.0},
        {"mpn": "10164227-1004A1RLF", "mounted_height_mm": 7.44, "clearance_below_mm": 2.5}
    ]);
    json!({
        "manufacturer": "Amphenol",
        "options": options,
        "note": "choose 10164227-1001A1RLF for mounted height 4.94 mm with no clearance below, or 10164227-1004A1RLF for mounted height 7.44 mm with 2.5 mm clearance below"
    })
}

fn wireless_source() -> Value {
    json!({
        "antenna_clearance_mm": 10.0,
        "no_metal_beneath_antenna": true,
        "plane_cutout_min_mm": [6.5, 11.0],
        "plane_cutout_ideal_mm": [8.0, 15.0],
        "antenna_location_guessed": false,
        "note": "keep 10 mm antenna clearance, no metal beneath the antenna, and a plane cutout minimum 6.5 x 11 mm ideally 8 x 15 mm; no antenna location is given here and none is guessed"
    })
}

fn facts_source() -> Value {
    let mounting_holes = mounting_holes_source();
    let outline = outline_source();
    let pads = pads_source();
    let markers = markers_source();
    let courtyard = courtyard_source();
    let mating_connector = mating_connector_source();
    let wireless = wireless_source();
    json!({
        "mounting_holes": mounting_holes,
        "outline": outline,
        "pads": pads,
        "pin_one_markers": markers,
        "courtyard": courtyard,
        "mating_connector": mating_connector,
        "wireless": wireless
    })
}

fn source() -> Value {
    let docs = docs_source();
    let facts = facts_source();
    json!({
        "kind": "datasheet_module_footprint",
        "document": DATASHEET,
        "revision": "RP-008180-DS-9, 17 Dec 2026, sections 4.1-4.2",
        "checked_against": "official CM5IO rev 2 KiCad footprint: all 200 pad positions, 0.7 x 0.2 mm pad size after 270-degree rotation, and F.Cu/F.Paste/F.Mask layers match",
        "docs": docs,
        "dims": "CopperCraft mm, Y-UP (Y up), origin at the bottom-left mounting hole (0, 0)",
        "facts": facts,
        "verified": false,
        "note": "unverified; use only after checking the exact module revision and connector against the Raspberry Pi documents"
    })
}

/// The CM5 carrier footprint and the record of the datasheet numbers it was made from.
pub(super) fn footprint() -> (Footprint, Value) {
    let mut it = Items::default();
    for i in 1..=PAD_COUNT {
        let row = ((i - 1) % 100) / 2;
        let x = (if i % 2 == 1 { PAD_COLUMNS_X[0] } else { PAD_COLUMNS_X[1] }) + if i > 100 { SECOND_GROUP_OFFSET_X } else { 0.0 };
        let y = FIRST_ROW_Y - row as f64 * ROW_PITCH_Y;
        it.add(pcb::Kind::Pad(Pad {
            name: i.to_string(),
            at: mms(x, y),
            angle: 0.0,
            layer: Layer::Copper(0),
            shape: PadShape::Rect,
            size: mms(PAD_WIDTH_X, PAD_HEIGHT_Y),
            bottom: None,
            mid: None,
            mid_layers: None,
            expansion: Default::default(),
            hole: None,
            net: None,
        }));
    }
    for x in HOLE_X {
        for y in HOLE_Y {
            it.add(pcb::Kind::Pad(Pad {
                name: String::new(),
                at: mms(x, y),
                angle: 0.0,
                layer: Layer::MultiLayer,
                shape: PadShape::Round,
                size: mms(HOLE_DIAMETER, HOLE_DIAMETER),
                bottom: None,
                mid: None,
                mid_layers: None,
                expansion: pcb::Expansion { mask: Some(mm(HOLE_MASK_MARGIN)), ..Default::default() },
                hole: Some(Hole { diameter: mm(HOLE_DIAMETER), slot: None, plated: false }),
                net: None,
            }));
        }
    }
    for x in HOLE_X {
        for y in HOLE_Y {
            hole_keepout(&mut it, x, y);
        }
    }
    rounded_outline(&mut it);
    for x in [PAD_COLUMNS_X[0], PAD_COLUMNS_X[0] + SECOND_GROUP_OFFSET_X] {
        silk_dot(&mut it, x, FIRST_ROW_Y + MARKER_OFFSET_Y, MARKER_RADIUS);
    }
    let fp = it.finish(
        "RaspberryPi_CM5",
        "Raspberry Pi Compute Module 5 (CM5) carrier footprint: 200 top-side rectangular SMD pads, 4 unnumbered NPTH mounting holes, rounded body outline; unverified",
    );
    (fp, source())
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::geom::{BoardPlacement, Coord, Rect, distance_to_segment};
    use coppercraft_model::pcb::Kind;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn cm5_board() -> pcb::Board {
        let (fp, _) = footprint();
        let mut b = pcb::Board::default();
        b.components.push(pcb::Component {
            part: Default::default(),
            id: Id(1),
            origin: None,
            designator: "U1".into(),
            placement: BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false },
            footprint: fp,
            params: vec![],
            unique_id: String::new(),
            locked: false,
        }.into());
        b
    }

    fn cm5_add_track(b: &mut pcb::Board, id: u64, cx: f64, cy: f64, y: f64) {
        b.items.push(pcb::Item {
            id: Id(id),
            origin: None,
            net: None,
            kind: Kind::Track { layer: Layer::Copper(0), a: pt(mm(cx - 1.0), mm(cy + y)), b: pt(mm(cx + 1.0), mm(cy + y)), width: mm(0.2) },
        }.into());
    }

    fn cm5_internal_plane_board() -> pcb::Board {
        let mut b = cm5_board();
        let sl = |layer, kind, name: &str| pcb::StackLayer {
            layer: Some(layer),
            name: name.into(),
            kind,
            thickness: 35_000,
            material: String::new(),
            dielectric_constant: None,
            ply: None,
            altium: None,
        };
        b.stack = pcb::LayerStack {
            layers: vec![
                sl(Layer::Copper(0), pcb::StackKind::Signal, "Top Layer"),
                sl(Layer::Plane(0), pcb::StackKind::Plane, "GND"),
                sl(Layer::Copper(2), pcb::StackKind::Signal, "Bottom Layer"),
            ],
        };
        b
    }

    fn pour_fill(b: &pcb::Board, id: Id) -> &[Polygon] {
        match &b.items.iter().find(|i| i.id == id).unwrap().kind {
            Kind::Pour(p) => &p.fill,
            _ => unreachable!(),
        }
    }

    fn distance_to_fill(fill: &[Polygon], p: Point) -> f64 {
        if fill.iter().any(|g| g.contains(p)) {
            return 0.0;
        }
        let mut best = f64::INFINITY;
        for g in fill {
            for ring in std::iter::once(&g.outline).chain(&g.holes) {
                for i in 0..ring.len() {
                    best = best.min(distance_to_segment(p, ring[i], ring[(i + 1) % ring.len()]));
                }
            }
        }
        best
    }

    fn mounting_hole_cutout(x: f64, y: f64) -> Polygon {
        let r = HOLE_KEEPOUT_RADIUS;
        Polygon::new(vec![mms(x - r, y - r), mms(x + r, y - r), mms(x + r, y + r), mms(x - r, y + r)])
    }

    fn all_pads(fp: &Footprint) -> Vec<&Pad> {
        fp.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    fn distance_to_arc(p: Point, arc: &Arc) -> f64 {
        let angle = ((p.y - arc.centre.y) as f64).atan2((p.x - arc.centre.x) as f64).to_degrees();
        if p != arc.centre && arc.covers(angle) {
            (p.distance(arc.centre) - arc.radius as f64).abs()
        } else {
            p.distance(arc.start_point()).min(p.distance(arc.end_point()))
        }
    }

    #[test]
    fn pads_have_the_datasheet_positions_sizes_and_all_200_ids() {
        let (fp, src) = footprint();
        assert!(!fp.name.is_empty() && fp.name.contains("CM5"), "{}", fp.name);
        let pads = all_pads(&fp);
        let holes: Vec<&Pad> = pads.iter().copied().filter(|p| p.name.is_empty()).collect();
        let named: BTreeMap<usize, &Pad> = pads
            .iter()
            .copied()
            .filter(|p| !p.name.is_empty())
            .map(|p| (p.name.parse::<usize>().expect("numbered pad"), p))
            .collect();
        assert_eq!(pads.len(), 204, "200 SMD pads plus 4 NPTH holes");
        assert_eq!(holes.len(), 4);
        assert_eq!(named.len(), PAD_COUNT);

        for i in 1..=PAD_COUNT {
            let p = named.get(&i).unwrap_or_else(|| panic!("missing pad {i}"));
            assert_eq!(p.name, i.to_string(), "pad id");
            assert_eq!(p.layer, Layer::Copper(0), "pad {i} is front-side");
            assert_eq!(p.shape, PadShape::Rect, "pad {i} is rectangular");
            assert_eq!(p.angle, 0.0, "pad {i} orientation");
            assert_eq!(p.size, mms(PAD_WIDTH_X, PAD_HEIGHT_Y), "pad {i} size");
            assert!(p.size.x > p.size.y, "pad {i} is 0.7 wide in X and 0.2 high in Y");
            assert!(p.hole.is_none() && p.bottom.is_none() && p.mid.is_none(), "pad {i} is front SMD");
            assert!(p.expansion.tented.is_none(), "pad {i} has mask and paste openings");
            assert!(p.expansion.mask.is_none() && p.expansion.paste.is_none(), "pad {i} follows the board mask and paste rules");

            let row = ((i - 1) % 100) / 2;
            let x = (if i % 2 == 1 { PAD_COLUMNS_X[0] } else { PAD_COLUMNS_X[1] }) + if i > 100 { SECOND_GROUP_OFFSET_X } else { 0.0 };
            let y = FIRST_ROW_Y - row as f64 * ROW_PITCH_Y;
            assert_eq!((p.at.x, p.at.y), (mm(x), mm(y)), "pad {i} position");
        }

        // The first and last pad of each row and group.
        assert_eq!(named[&1].at, mms(-2.04, 31.3));
        assert_eq!(named[&2].at, mms(1.04, 31.3));
        assert_eq!(named[&3].at, mms(-2.04, 30.9));
        assert_eq!(named[&100].at, mms(1.04, 11.7));
        assert_eq!(named[&101].at, mms(31.96, 31.3));
        assert_eq!(named[&102].at, mms(35.04, 31.3));
        assert_eq!(named[&199].at, mms(31.96, 11.7));
        assert_eq!(named[&200].at, mms(35.04, 11.7));

        // Row pitch 0.4, within-row spacing 3.08, after the 0.7 mm pad width and 0.2 mm height.
        assert_eq!(named[&1].at.y - named[&3].at.y, mm(0.4));
        assert_eq!(named[&2].at.x - named[&1].at.x, mm(3.08));
        assert_eq!(named[&2].at.x - named[&1].at.x - mm(PAD_WIDTH_X), mm(2.38));
        assert_eq!(named[&1].at.y - named[&3].at.y - mm(PAD_HEIGHT_Y), mm(0.2));
        assert_eq!(named[&101].at.x - named[&1].at.x, mm(SECOND_GROUP_OFFSET_X));
        assert_eq!(named[&101].at.y, named[&1].at.y);
        assert_eq!(named[&102].at.x - named[&2].at.x, mm(SECOND_GROUP_OFFSET_X));
        assert_eq!(fp.items.iter().filter(|i| matches!(&i.kind, Kind::Pad(p) if p.name.is_empty())).count(), 4);

        assert_eq!(src["verified"].as_bool(), Some(false));
    }

    #[test]
    fn pads_keep_spacing_and_holes_are_unplated_npth() {
        let (fp, _) = footprint();
        let pads = all_pads(&fp);
        let named: Vec<&Pad> = pads.iter().copied().filter(|p| !p.name.is_empty()).collect();
        for (i, a) in named.iter().enumerate() {
            let ra = crate::tidy::pad_rect(a);
            for b in named.iter().skip(i + 1) {
                let rb = crate::tidy::pad_rect(b);
                let dx = (rb.min.x - ra.max.x).max(ra.min.x - rb.max.x);
                let dy = (rb.min.y - ra.max.y).max(ra.min.y - rb.max.y);
                assert!(dx >= mm(0.1) || dy >= mm(0.1), "pads {} and {} are closer than 0.1 mm", a.name, b.name);
            }
        }

        let holes: Vec<&Pad> = pads.iter().copied().filter(|p| p.name.is_empty()).collect();
        let mut got: Vec<(Coord, Coord)> = holes.iter().map(|p| (p.at.x, p.at.y)).collect();
        got.sort_unstable();
        let mut want: Vec<(Coord, Coord)> = HOLE_X.iter().flat_map(|&x| HOLE_Y.iter().map(move |&y| (mm(x), mm(y)))).collect();
        want.sort_unstable();
        assert_eq!(got, want);
        for h in &holes {
            assert_eq!(h.name, "");
            assert_eq!(h.layer, Layer::MultiLayer);
            assert_eq!(h.shape, PadShape::Round);
            assert_eq!(h.angle, 0.0);
            assert_eq!(h.size, mms(HOLE_DIAMETER, HOLE_DIAMETER));
            assert_eq!(h.expansion.mask, Some(mm(HOLE_MASK_MARGIN)), "mounting hole radial mask margin");
            assert!(h.expansion.paste.is_none(), "NPTH mounting hole has no paste expansion");
            assert!(h.expansion.tented.is_none(), "NPTH mounting hole mask is open");
            let hole = h.hole.as_ref().expect("NPTH hole");
            assert_eq!(hole.diameter, mm(HOLE_DIAMETER));
            assert!(hole.slot.is_none());
            assert!(!hole.plated, "mounting hole is NPTH");
        }
        assert_eq!(HOLE_DIAMETER, 2.7);
        assert_eq!(HOLE_MASK_MARGIN, 1.7);
        assert_eq!(HOLE_CLEARANCE, 1.7);
    }

    #[test]
    fn hole_mask_openings_keep_clear_of_silk() {
        let (fp, _) = footprint();
        let pads = all_pads(&fp);
        let holes: Vec<&Pad> = pads.iter().copied().filter(|p| p.name.is_empty()).collect();
        let lines: Vec<(Point, Point, Coord)> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Track { layer: Layer::TopOverlay, a, b, width } => Some((*a, *b, *width)),
                _ => None,
            })
            .collect();
        let arcs: Vec<Arc> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Arc { layer: Layer::TopOverlay, arc, .. } => Some(*arc),
                _ => None,
            })
            .collect();
        let marks: Vec<&Polygon> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Region { layer: Layer::TopOverlay, polygon, .. } => Some(polygon),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(arcs.len(), 4);
        assert_eq!(marks.len(), 2);
        for h in &holes {
            let margin = h.expansion.mask.expect("native per-hole mask margin");
            let opening_radius = h.size.x / 2 + margin;
            assert_eq!(opening_radius, mm(HOLE_DIAMETER / 2.0 + HOLE_MASK_MARGIN));
            for &(a, b, width) in &lines {
                let gap = distance_to_segment(h.at, a, b) - opening_radius as f64 - width as f64 / 2.0;
                assert!(gap >= crate::tidy::SILK_TO_MASK as f64, "hole at {:?} mask is {:.3} mm from silk line", h.at, gap / 1e6);
            }
            for arc in &arcs {
                let gap = distance_to_arc(h.at, arc) - opening_radius as f64 - SILK as f64 / 2.0;
                assert!(gap >= crate::tidy::SILK_TO_MASK as f64, "hole at {:?} mask is {:.3} mm from silk arc", h.at, gap / 1e6);
            }
            for m in &marks {
                let r: Rect = m.outline.iter().copied().collect();
                let gap = h.at.distance(r.centre()) - r.width() as f64 / 2.0 - opening_radius as f64;
                assert!(gap >= crate::tidy::SILK_TO_MASK as f64, "hole at {:?} mask is {:.3} mm from silk marker", h.at, gap / 1e6);
            }
        }
    }

    #[test]
    fn rounded_outline_markers_and_courtyard_follow_the_recorded_dimensions() {
        let (fp, src) = footprint();

        let lines: Vec<(Point, Point)> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Track { layer: Layer::TopOverlay, a, b, .. } => Some((*a, *b)),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 4);
        let want_lines = [
            (mms(0.0, -3.5), mms(33.0, -3.5)),
            (mms(36.5, 0.0), mms(36.5, 48.0)),
            (mms(33.0, 51.5), mms(0.0, 51.5)),
            (mms(-3.5, 48.0), mms(-3.5, 0.0)),
        ];
        for (a, b) in want_lines {
            assert!(lines.iter().any(|&(c, d)| c == a && d == b), "missing outline line {a:?}-{b:?}");
        }

        let arcs: Vec<Arc> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Arc { layer: Layer::TopOverlay, arc, width } => {
                    assert_eq!(*width, SILK);
                    Some(*arc)
                }
                _ => None,
            })
            .collect();
        assert_eq!(arcs.len(), 4);
        let want_arcs = [(0.0, 0.0, 180.0), (33.0, 0.0, 270.0), (33.0, 48.0, 0.0), (0.0, 48.0, 90.0)];
        for a in &arcs {
            assert_eq!(a.radius, mm(CORNER_RADIUS));
            assert_eq!(a.sweep, 90.0);
            assert!(want_arcs.iter().any(|&(x, y, start)| a.centre == mms(x, y) && a.start == start), "unexpected corner arc {a:?}");
        }
        let mut bounds = Rect::EMPTY;
        for &(a, b) in &lines {
            bounds.add(a);
            bounds.add(b);
        }
        for a in &arcs {
            bounds = bounds.union(a.bbox());
        }
        assert_eq!(bounds, Rect { min: mms(-3.5, -3.5), max: mms(36.5, 51.5) });

        let marks: Vec<&Polygon> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Region { layer: Layer::TopOverlay, polygon, .. } => Some(polygon),
                _ => None,
            })
            .collect();
        assert_eq!(marks.len(), 2, "pin 1 and pin 101 silk marks");
        let want_marks = [mms(PAD_COLUMNS_X[0], FIRST_ROW_Y + MARKER_OFFSET_Y), mms(PAD_COLUMNS_X[0] + SECOND_GROUP_OFFSET_X, FIRST_ROW_Y + MARKER_OFFSET_Y)];
        let pads = all_pads(&fp);
        for m in &marks {
            let r: Rect = m.outline.iter().copied().collect();
            let c = r.centre();
            assert!(want_marks.iter().any(|w| (c.x - w.x).abs() <= 2_000 && (c.y - w.y).abs() <= 2_000), "unexpected marker centre {c:?}");
            let radius = r.width() as f64 / 2.0;
            assert!(near(radius / 1e6, MARKER_RADIUS), "marker radius {}", radius);
            assert!(m.outline.len() >= 24 && m.outline.iter().all(|q| (q.distance(c) as f64 - radius).abs() < 2_000.0), "marker is not a round dot");
            for p in &pads {
                let margin = p.expansion.mask.unwrap_or(crate::tidy::MASK_EXPANSION);
                let clear = r.inflate(margin + crate::tidy::SILK_TO_MASK);
                let pad = crate::tidy::pad_rect(p);
                assert!(!(clear.min.x < pad.max.x && pad.min.x < clear.max.x && clear.min.y < pad.max.y && pad.min.y < clear.max.y), "marker overlaps pad {}", p.name);
            }
        }

        let cy: Rect = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Track { layer: Layer::COURTYARD, a, .. } => Some(*a),
                _ => None,
            })
            .collect();
        assert_eq!(cy, Rect { min: mms(-3.750, -3.750), max: mms(36.750, 51.750) });
        assert_eq!(COURTYARD_ALLOWANCE, crate::tidy::COURTYARD_EXCESS as f64 / 1e6);

        let facts = &src["facts"];
        assert_eq!(src["kind"], "datasheet_module_footprint");
        assert!(src["document"].as_str().unwrap().contains("RP-008180-DS-9"));
        assert_eq!(src["docs"]["cm5io"]["url"], json!("https://pip.raspberrypi.com/categories/1098-cm5"));
        assert!(src["docs"]["cm5io"]["revision"].as_str().unwrap().contains("RP-008099-DD-1"));
        assert_eq!(facts["mounting_holes"]["count"], json!(4));
        assert_eq!(facts["mounting_holes"]["diameter_mm"], json!(2.7));
        assert_eq!(facts["mounting_holes"]["x_mm"], json!([0.0, 33.0]));
        assert_eq!(facts["mounting_holes"]["y_mm"], json!([0.0, 48.0]));
        assert_eq!(facts["mounting_holes"]["solder_mask_margin_mm"], json!(1.7));
        assert_eq!(facts["mounting_holes"]["solder_mask_margin_represented"], json!(true));
        assert_eq!(facts["mounting_holes"]["clearance_mm"], json!(1.7));
        assert_eq!(facts["mounting_holes"]["clearance_represented"], json!(true));
        assert_eq!(facts["mounting_holes"]["clearance_unresolved"], json!(true));
        assert_eq!(facts["mounting_holes"]["clearance_keepout_radius_mm"], json!(3.05));
        let ordinary = &facts["mounting_holes"]["clearance_ordinary_copper"];
        assert_eq!(ordinary["represented"], json!(true));
        assert_eq!(ordinary["unresolved"], json!(false));
        assert_eq!(ordinary["checks"][0]["command"], json!("pcb.pour.repour"));
        assert_eq!(ordinary["checks"][1]["command"], json!("pcb.drc"));
        let planes = &facts["mounting_holes"]["clearance_internal_planes"];
        assert_eq!(planes["represented"], json!(false));
        assert_eq!(planes["unresolved"], json!(true));
        assert_eq!(planes["supported"], json!(true));
        assert_eq!(planes["requires_pour_cutout"], json!(true));
        assert_eq!(planes["pour_cutout_radius_mm"], json!(3.05));
        assert_eq!(planes["layers"], json!("each internal plane layer with a plane pour"));
        assert_eq!(planes["commands"][0]["command"], json!("pcb.place.region"));
        assert_eq!(planes["commands"][0]["params"]["kind"], json!("pour_cutout"));
        assert_eq!(planes["commands"][0]["params"]["layer"], json!("GND"));
        assert_eq!(planes["commands"][0]["params"]["points"], json!([["-3.05mm", "-3.05mm"], ["3.05mm", "-3.05mm"], ["3.05mm", "3.05mm"], ["-3.05mm", "3.05mm"]]));
        assert_eq!(planes["commands"][1]["command"], json!("pcb.pour.repour"));
        assert_eq!(planes["commands"][2]["command"], json!("pcb.pour.list"));
        assert_eq!(planes["verification"]["required"], json!(true));
        assert_eq!(planes["verification"]["minimum_mm"], json!(3.05));
        assert!(planes["verification"]["not_sufficient"].as_array().is_some_and(|a| a.iter().any(|v| v == "pcb.drc keep_out alone")));
        let hole_text = facts["mounting_holes"].to_string();
        for needle in [
            "no per-pad copper clearance",
            "native all-copper",
            "3.05 mm",
            "preserved unchanged",
            "own keepout does not apply",
            "internal plane pours ignore keepouts",
            "each internal plane layer",
            "pour cutout",
            "pcb.place.region",
            "pcb.pour.repour",
            "pcb.drc keep_out",
            "measure the repoured plane fill",
        ] {
            assert!(hole_text.contains(needle), "mounting_holes metadata lacks {needle}");
        }
        assert_eq!(facts["outline"]["x_mm"], json!([-3.5, 36.5]));
        assert_eq!(facts["outline"]["y_mm"], json!([-3.5, 51.5]));
        assert_eq!(facts["outline"]["corner_radius_mm"], json!(3.5));
        assert_eq!(facts["pads"]["count"], json!(200));
        assert_eq!(facts["pads"]["width_x_mm"], json!(0.7));
        assert_eq!(facts["pads"]["height_y_mm"], json!(0.2));
        assert_eq!(facts["pads"]["paste"], json!(true));
        assert_eq!(facts["pads"]["mask"], json!(true));
        assert_eq!(facts["wireless"]["antenna_clearance_mm"], json!(10.0));
        assert_eq!(facts["wireless"]["plane_cutout_min_mm"], json!([6.5, 11.0]));
        assert_eq!(facts["wireless"]["plane_cutout_ideal_mm"], json!([8.0, 15.0]));
        assert_eq!(facts["wireless"]["antenna_location_guessed"], json!(false));
        let text = src.to_string();
        for needle in ["17 Dec 2026", "4.1-4.2", "6 Oct 2025", "270-degree", "10164227-1001A1RLF", "4.94", "10164227-1004A1RLF", "7.44", "2.5", "no metal beneath", "unverified"] {
            assert!(text.contains(needle), "footprint_source lacks {needle}");
        }
    }

    #[test]
    fn cm5_mounting_hole_keepouts_match_clearance_and_leave_pads_alone() {
        let (fp, _) = footprint();
        assert!((HOLE_KEEPOUT_RADIUS - (HOLE_DIAMETER / 2.0 + HOLE_CLEARANCE)).abs() < 1e-9);
        assert_eq!(HOLE_KEEPOUT_RADIUS, 3.05);
        let keeps: Vec<&Polygon> = fp
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                Kind::Region { layer: Layer::KeepOut, polygon, kind: RegionKind::KeepOut } => Some(polygon),
                _ => None,
            })
            .collect();
        assert_eq!(keeps.len(), 4, "all four mounting holes have an all-copper keepout");
        let holes: Vec<Point> = HOLE_X.iter().flat_map(|&x| HOLE_Y.iter().map(move |&y| mms(x, y))).collect();
        for p in &keeps {
            assert_eq!(p.outline.len(), HOLE_KEEPOUT_SIDES);
            let r: Rect = p.outline.iter().copied().collect();
            let c = r.centre();
            assert!(holes.contains(&c), "unexpected keepout centre {c:?}");
            for (i, &a) in p.outline.iter().enumerate() {
                let b = p.outline[(i + 1) % p.outline.len()];
                let gap = distance_to_segment(c, a, b);
                assert!(gap >= mm(HOLE_KEEPOUT_RADIUS) as f64 - 10.0, "keepout edge is {:.6} mm from the hole centre", gap / 1e6);
            }
        }
        for p in all_pads(&fp).into_iter().filter(|p| !p.name.is_empty()) {
            let pad = crate::tidy::pad_rect(p);
            for c in &holes {
                let dx = (pad.min.x - c.x).max(c.x - pad.max.x).max(0) as f64;
                let dy = (pad.min.y - c.y).max(c.y - pad.max.y).max(0) as f64;
                assert!(dx.hypot(dy) >= mm(HOLE_KEEPOUT_RADIUS) as f64, "pad {} is inside a mounting hole keepout", p.name);
            }
        }
    }

    #[test]
    fn cm5_mounting_hole_keepouts_stop_tracks_inside_and_allow_them_outside() {
        let mut inside = cm5_board();
        let mut outside = cm5_board();
        let mut id = 10;
        for &x in &HOLE_X {
            for &y in &HOLE_Y {
                // A 0.2 mm track: its near edge is 3.04 mm from the hole centre inside, 3.06 mm outside.
                cm5_add_track(&mut inside, id, x, y, HOLE_KEEPOUT_RADIUS + 0.09);
                cm5_add_track(&mut outside, id, x, y, HOLE_KEEPOUT_RADIUS + 0.11);
                id += 1;
            }
        }
        let found = |b: &pcb::Board| coppercraft_drc::check(b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::KeepOut).collect::<Vec<_>>();
        let hit = found(&inside);
        assert_eq!(hit.len(), 4, "{:?}", hit.iter().map(|v| &v.message).collect::<Vec<_>>());
        let clear = found(&outside);
        assert!(clear.is_empty(), "{:?}", clear.iter().map(|v| &v.message).collect::<Vec<_>>());
    }

    #[test]
    fn cm5_mounting_hole_keepouts_clear_copper_pour() {
        let mut b = cm5_board();
        let pour = Id(20);
        b.items.push(pcb::Item {
            id: pour,
            origin: None,
            net: None,
            kind: Kind::Pour(pcb::Pour {
                name: "GND".into(),
                layer: Layer::Copper(0),
                outline: vec![mms(-8.0, -8.0), mms(8.0, -8.0), mms(8.0, 8.0), mms(-8.0, 8.0)],
                net: None,
                order: 0,
                remove_islands: false,
                settings: Default::default(),
                fill: Default::default(),
                poured: 0,
            }),
        }.into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        let fill = match &b.items.iter().find(|i| i.id == pour).unwrap().kind {
            Kind::Pour(p) => &p.fill,
            _ => unreachable!(),
        };
        assert!(!fill.is_empty(), "pour fills around the keepout");
        assert!(fill.iter().any(|g| g.contains(mms(5.0, 0.0))), "pour fills away from the hole");
        for x in [0.0, 2.0, 3.0] {
            assert!(!fill.iter().any(|g| g.contains(mms(x, 0.0))), "pour enters the keepout at x = {x} mm");
        }
        let bad: Vec<_> = coppercraft_drc::check(&b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::KeepOut).collect();
        assert!(bad.is_empty(), "{:?}", bad.iter().map(|v| &v.message).collect::<Vec<_>>());
    }

    #[test]
    fn cm5_internal_plane_pour_cutouts_measure_mounting_hole_clearance() {
        let mut b = cm5_internal_plane_board();
        let holes: Vec<Point> = HOLE_X.iter().flat_map(|&x| HOLE_Y.iter().map(move |&y| mms(x, y))).collect();
        let pour = Id(20);
        b.items.push(pcb::Item {
            id: pour,
            origin: None,
            net: None,
            kind: Kind::Pour(pcb::Pour {
                name: "GND plane".into(),
                layer: Layer::Plane(0),
                outline: vec![mms(-8.0, -8.0), mms(41.0, -8.0), mms(41.0, 56.0), mms(-8.0, 56.0)],
                net: None,
                order: 0,
                remove_islands: false,
                settings: Default::default(),
                fill: Default::default(),
                poured: 0,
            }),
        }.into());
        coppercraft_pour::repour_all(&mut b).unwrap();
        let plane_gap = |b: &pcb::Board| {
            let fill = pour_fill(b, pour);
            holes.iter().map(|&c| distance_to_fill(fill, c)).fold(f64::INFINITY, f64::min)
        };
        let without_cutout = plane_gap(&b);
        assert!(without_cutout < mm(HOLE_KEEPOUT_RADIUS) as f64, "plane fill without a cutout is already {:.3} mm from the holes", without_cutout / 1e6);
        assert!(pour_fill(&b, pour).iter().any(|g| g.contains(mms(16.5, 24.0))), "plane fills between the holes");

        let mut id = 40;
        for &x in &HOLE_X {
            for &y in &HOLE_Y {
                b.items.push(pcb::Item {
                    id: Id(id),
                    origin: None,
                    net: None,
                    kind: Kind::Region { layer: Layer::Plane(0), polygon: mounting_hole_cutout(x, y), kind: RegionKind::Cutout },
                }.into());
                id += 1;
            }
        }
        coppercraft_pour::repour_all(&mut b).unwrap();
        let fill = pour_fill(&b, pour);
        assert!(fill.iter().any(|g| g.contains(mms(16.5, 24.0))), "plane fills between the cutouts");
        for &c in &holes {
            let gap = distance_to_fill(fill, c);
            assert!(gap >= mm(HOLE_KEEPOUT_RADIUS) as f64 - 1.0, "plane copper is {:.6} mm from hole {c:?}", gap / 1e6);
        }
    }
}
