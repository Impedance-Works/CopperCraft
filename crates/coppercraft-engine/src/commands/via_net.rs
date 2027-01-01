//! Which nets a new via would join: the copper it lands on, on any layer (a through via reaches
//! them all). pcb.place.via refuses when that is more than one net, and the app asks.

use coppercraft_model::geom::{Coord, Point, distance_to_segment, ring_contains};
use coppercraft_model::outline::fill_ring;
use coppercraft_model::pcb;
use coppercraft_shapes::{Copper, Corners, PadOutline, Place, Removed, pad_outline};
use std::borrow::Borrow;

/// Whether `at` is inside `ring` or nearer to one of its edges than `r`.
fn touches_ring(at: Point, ring: &[Point], r: f64) -> bool {
    ring_contains(ring, at) || touches_edge(at, ring, r)
}

/// Whether `at` is nearer to one of `ring`'s edges than `r`.
fn touches_edge(at: Point, ring: &[Point], r: f64) -> bool {
    (0..ring.len()).any(|i| distance_to_segment(at, ring[i], ring[(i + 1) % ring.len()]) < r)
}

/// The nets of the copper a through via of `diameter` at `at` touches, in board net order:
/// tracks, arcs, vias, pads (free or on a part) and fills it overlaps, and pours and regions
/// whose copper it lands in.
pub fn touching_nets(b: &pcb::Board, at: Point, diameter: Coord) -> Vec<pcb::NetId> {
    let r = diameter as f64 / 2.0;
    let flip = b.flip();
    let copper = Copper::of(b);
    let removed = Removed::of(b);
    let free = b.items.iter().map(|i| (None, i.id, i.kind.clone(), i.net));
    let parts = b.components.iter().flat_map(|c| {
        let pl = c.placement.xf();
        let comp = c.id;
        c.footprint.items.iter().map(move |i| (Some(comp), i.id, super::convert::placed(&i.kind, &pl, flip, &c.designator), i.net))
    });
    let mut nets: Vec<pcb::NetId> = free.chain(parts).filter_map(|(comp, id, k, net)| {
        let hit = match &k {
            pcb::Kind::Track { layer, a, b, width } => layer.is_copper() && distance_to_segment(at, *a, *b) < r + *width as f64 / 2.0,
            pcb::Kind::Arc { layer, arc, width } => layer.is_copper() && arc.flatten(25_400).windows(2).any(|w| distance_to_segment(at, w[0], w[1]) < r + *width as f64 / 2.0),
            pcb::Kind::Via(v) => at.distance(v.at) < r + v.diameter as f64 / 2.0,
            pcb::Kind::Pad(p) => {
                let gone = removed.pad(id, comp, &p.name);
                let hit = copper.pad(p, Place::FREE).filter(|on| copper.has_pad(p, on, gone)).any(|on| {
                    let Some(outline) = pad_outline(p.at, p.angle, on.shape, on.size, Corners::Inside(6)) else { return false };
                    match outline {
                        PadOutline::Line(a, b, width) => distance_to_segment(at, a, b) < width as f64 / 2.0 + r,
                        PadOutline::Ring(ring) => touches_ring(at, &ring, r),
                    }
                });
                return hit.then_some(p.net.or(net)).flatten();
            }
            pcb::Kind::Fill { layer, a, b, angle } => layer.is_copper() && touches_ring(at, &fill_ring(*a, *b, *angle), r),
            pcb::Kind::Region { layer, polygon, kind: pcb::RegionKind::Copper | pcb::RegionKind::Teardrop } => layer.is_copper() && (polygon.contains(at) || touches_edge(at, &polygon.outline, r) || polygon.holes.iter().any(|h| touches_edge(at, h, r))),
            pcb::Kind::Pour(p) => return (p.layer.is_copper() && p.fill.iter().any(|f| f.contains(at))).then_some(p.net).flatten(),
            _ => false,
        };
        if hit { net } else { None }
    }).collect();
    nets.sort();
    nets.dedup();
    nets
}

/// "VIN and GND", "VIN, GND and +3V3".
pub(crate) fn and_list<S: Borrow<str>>(names: &[S]) -> String {
    match names {
        [] => String::new(),
        [one] => one.borrow().to_string(),
        [rest @ .., last] => format!("{} and {}", rest.join(", "), last.borrow()),
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::Id;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{self, Layer, PadShape};
    use serde_json::json;

    fn pad_board(pad: pcb::Pad) -> pcb::Board {
        let mut b = pcb::Board::new(Id(0), "B");
        b.nets.push(pcb::Net { name: "N".into() });
        b.items.push(pcb::Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Pad(pad) }.into());
        b
    }

    fn simple_pad(shape: pcb::PadShape, size: (f64, f64), angle: f64, layer: pcb::Layer) -> pcb::Pad {
        pcb::Pad { name: "1".into(), at: pt(0, 0), angle, layer, shape, size: pt(mm(size.0), mm(size.1)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(pcb::NetId(0)) }
    }

    fn via_hits(b: &pcb::Board, x: f64, y: f64) -> bool {
        !super::touching_nets(b, pt(mm(x), mm(y)), mm(0.6)).is_empty()
    }

    fn two_nets() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, 0], ["10mm", 0]], "width": "0.25mm", "net": "VIN"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[0, "0.4mm"], ["10mm", "0.4mm"]], "width": "0.25mm", "net": "GND"})).unwrap();
        s
    }

    #[test]
    fn a_via_on_two_nets_refuses_until_given_one() {
        let mut s = two_nets();
        let via = |net: Option<&str>| {
            let mut p = json!({"board": 0, "at": ["5mm", "0.2mm"], "diameter": "0.6mm", "hole": "0.3mm"});
            if let Some(n) = net {
                p["net"] = json!(n);
            }
            p
        };
        let e = s.run("pcb.place.via", via(None)).unwrap_err().to_string();
        assert!(e.contains("the via at (5.00mm, 0.20mm) touches VIN and GND") && e.contains("pass \"net\""), "{e}");
        assert!(s.project.boards[0].items.iter().all(|i| !matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))));
        assert_eq!(s.run("pcb.place.via", via(Some("GND"))).unwrap()["net"], "GND");
        assert_eq!(s.run("pcb.place.via", via(Some(""))).unwrap()["net"], serde_json::Value::Null);
        // One net under it: taken without asking.
        let one = s.run("pcb.place.via", json!({"board": 0, "at": ["8mm", "-0.3mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        assert_eq!(one["net"], "VIN");
    }

    #[test]
    fn a_via_joins_a_turned_fill_where_its_outline_is() {
        let mut s = two_nets();
        s.run("pcb.place.fill", json!({"board": 0, "a": ["3mm", "2.9mm"], "b": ["7mm", "3.1mm"], "net": "VIN"})).unwrap();
        for i in s.project.boards[0].items.iter_mut() {
            if let pcb::Kind::Fill { angle, .. } = &mut i.kind {
                *angle = 45.0;
            }
        }
        let b = &s.project.boards[0];
        let vin = b.nets.iter().position(|n| n.name == "VIN").map(|i| pcb::NetId(i as u32)).unwrap();
        let at = |x: f64, y: f64| super::touching_nets(b, pt(mm(x), mm(y)), mm(0.6));
        assert_eq!(at(6.4, 4.4), [vin], "on the turned end");
        assert_eq!(at(6.7, 4.4), [vin], "the via's edge reaches it");
        assert!(at(6.9, 3.0).is_empty(), "where the fill lay before it turned");
    }

    #[test]
    fn a_via_whose_edge_meets_a_region_touches_its_net() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.region", json!({"board": 0, "kind": "copper", "layer": 0, "net": "VIN", "points": [[0, 0], ["10mm", 0], ["10mm", "10mm"], [0, "10mm"]]})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10.2mm", "5mm"], ["12mm", "5mm"]], "width": "0.25mm", "net": "GND"})).unwrap();
        let e = s.run("pcb.place.via", json!({"board": 0, "at": ["10.2mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap_err().to_string();
        assert!(e.contains("touches VIN and GND") && e.contains("pass \"net\""), "{e}");
    }

    #[test]
    fn a_via_does_not_join_a_keepout_region() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "5mm"], ["10mm", "5mm"]], "width": "0.25mm", "net": "VIN"})).unwrap();
        s.run("pcb.place.region", json!({"board": 0, "kind": "keepout", "layer": 1, "points": [["2mm", "2mm"], ["8mm", "2mm"], ["8mm", "8mm"], ["2mm", "8mm"]], "net": "GND"})).unwrap();
        let b = &s.project.boards[0];
        let vin = b.nets.iter().position(|n| n.name == "VIN").map(|i| pcb::NetId(i as u32)).unwrap();
        assert_eq!(super::touching_nets(b, pt(mm(5.0), mm(5.0)), mm(0.6)), [vin]);
    }

    #[test]
    fn a_via_misses_the_corner_of_a_round_pad_but_touches_a_rectangular_one() {
        let round = pad_board(simple_pad(PadShape::Round, (2.0, 2.0), 0.0, Layer::Copper(0)));
        let rect = pad_board(simple_pad(PadShape::Rect, (2.0, 2.0), 0.0, Layer::Copper(0)));
        assert!(!via_hits(&round, 0.95, 0.95), "the via is clear of the round corner");
        assert!(via_hits(&rect, 0.95, 0.95), "the via is inside the rectangular corner");
        assert!(via_hits(&round, 1.2, 0.0), "the via's edge reaches the round side");
        assert!(via_hits(&rect, 1.2, 0.0), "the via's edge reaches the rectangular side");
    }

    #[test]
    fn a_turned_rectangular_pad_is_measured_along_its_turned_sides() {
        let b = pad_board(simple_pad(PadShape::Rect, (2.0, 2.0), 45.0, Layer::Copper(0)));
        assert!(via_hits(&b, 1.35, 0.0), "inside the pad turned 45 degrees");
        assert!(!via_hits(&b, 0.95, 0.95), "outside its turned side, though inside the upright square");
    }

    #[test]
    fn a_via_without_sizes_takes_the_routing_vias_rule() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("rules.set", json!({"board": 0, "name": "RoutingVias", "values": {"WIDTH": "0.5mm", "HOLEWIDTH": "0.3mm"}})).unwrap();
        let size = |s: &Session| {
            let b = &s.project.boards[0];
            let pcb::Kind::Via(v) = &b.items.iter().rev().find(|i| matches!(i.kind, pcb::Kind::Via(_))).expect("a via").kind else { unreachable!() };
            (v.diameter, v.hole)
        };
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "5mm"]})).unwrap();
        assert_eq!(size(&s), (500_000, 300_000));
        // A net class rule wins for a via on its net.
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["10mm", "0mm"]], "width": "0.25mm", "net": "SIG"})).unwrap();
        s.run("pcb.class.set", json!({"board": 0, "name": "Power", "nets": ["SIG"]})).unwrap();
        s.run("rules.set", json!({"board": 0, "name": "PowerVia", "kind": "RoutingVias", "scope1": "InNetClass('Power')", "values": {"MINWIDTH": "0.8mm", "WIDTH": "0.8mm", "MINHOLEWIDTH": "0.4mm", "HOLEWIDTH": "0.4mm"}})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "0mm"]})).unwrap();
        assert_eq!(size(&s), (800_000, 400_000));
        // With no rule left the old defaults stay.
        for name in ["PowerVia", "RoutingVias"] {
            s.run("rules.delete", json!({"board": 0, "name": name})).unwrap();
        }
        s.run("pcb.place.via", json!({"board": 0, "at": ["5mm", "-5mm"]})).unwrap();
        assert_eq!(size(&s), (600_000, 300_000));
    }

    #[test]
    fn a_via_touches_a_pad_with_a_larger_shape_on_its_bottom() {
        let mut pad = simple_pad(PadShape::Round, (1.0, 1.0), 0.0, Layer::MultiLayer);
        pad.bottom = Some((PadShape::Round, pt(mm(2.0), mm(2.0))));
        let b = pad_board(pad);
        assert!(via_hits(&b, 1.2, 0.0), "only the smaller top side is out of reach");
        assert!(!via_hits(&b, 1.4, 0.0), "clear of the larger bottom side too");
    }
}
