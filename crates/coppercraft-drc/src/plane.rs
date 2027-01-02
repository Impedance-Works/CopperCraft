//! Split planes on internal plane layers: two splits of different nets whose outlines partly
//! overlap. A split wholly inside another is a normal island, and splits that only touch are fine.

use super::*;

/// Splits that share a drawn edge can cross by rounding: less than this is not an overlap.
const SLIVER: Coord = 10_000;

#[derive(Clone, Copy)]
struct Split<'a> {
    pos: usize,
    id: Id,
    pour: &'a Pour,
    net: Option<NetId>,
}

impl Ctx<'_> {
    /// Splits of different nets on the same internal plane layer that partly overlap. The fill
    /// gives their shared area to one net, so the drawn copper differs from both outlines.
    pub(crate) fn split_plane_overlaps(&mut self, board: &Board) {
        if !board.stack.layers.iter().any(|l| l.kind == pcb::StackKind::Plane) {
            return;
        }
        let mut splits: Vec<Split> = vec![];
        for item in &board.items {
            let pcb::Kind::Pour(p) = &item.kind else { continue };
            let Some(pos) = self.copper.pos(p.layer) else { continue };
            if coppercraft_model::copper::plane(board, self.copper.0[pos]).is_none() {
                continue;
            }
            splits.push(Split { pos, id: item.id, pour: p, net: p.net.or(item.net) });
        }
        if splits.len() < 2 {
            return;
        }
        let mut found = vec![];
        for (i, &a) in splits.iter().enumerate() {
            for &b in &splits[i + 1..] {
                if a.pos != b.pos || a.net == b.net {
                    continue;
                }
                let (pa, pb) = (Polygon::new(a.pour.outline.clone()), Polygon::new(b.pour.outline.clone()));
                if !pa.bbox().intersects(&pb.bbox()) {
                    continue;
                }
                // One wholly inside the other is a normal island; identical outlines still overlap.
                let (a_in_b, b_in_a) = (coppercraft_pour::encloses(&pb, &pa, SLIVER), coppercraft_pour::encloses(&pa, &pb, SLIVER));
                if a_in_b != b_in_a {
                    continue;
                }
                let shared = coppercraft_pour::shared_area(&pa, &pb, SLIVER);
                let Some(shape) = shared.first() else { continue };
                let at = inside(shape);
                let (first, second) = if ItemRef::Item(a.id) <= ItemRef::Item(b.id) { (a, b) } else { (b, a) };
                let label = |s: &Split| if s.pour.name.is_empty() { format!("item {}", s.id.0) } else { format!("{:?}", s.pour.name) };
                let net = |n: Option<NetId>| match n {
                    Some(n) => board.net_name(n).unwrap_or("?").to_string(),
                    None => "no net".to_string(),
                };
                let on = layer_name(board, self.copper.0[a.pos]);
                let message = format!("split planes {} ({}) and {} ({}) overlap on {on}: move one outline so the two do not cross", label(&first), net(first.net), label(&second), net(second.net));
                let items = vec![ItemRef::Item(first.id), ItemRef::Item(second.id)];
                found.push(Violation { kind: Kind::SplitPlaneOverlap, message, at, items });
            }
        }
        self.out.extend(found);
    }
}

/// The layer's own title, with its stack name when that says something else.
fn layer_name(board: &Board, layer: Layer) -> String {
    let title = names::layer(board, layer);
    match board.stack.layers.iter().find(|l| l.layer == Some(layer)).map(|l| l.name.as_str()) {
        Some(name) if !name.is_empty() && name != title => format!("{name} ({title})"),
        _ => title,
    }
}

/// A point strictly inside `p`, well off its edge.
fn inside(p: &Polygon) -> Point {
    let at = coppercraft_model::planning::label_point(&p.outline);
    if p.contains(at) {
        return at;
    }
    let rings = std::iter::once(&p.outline).chain(&p.holes).collect::<Vec<_>>();
    let mut ys: Vec<Coord> = rings.iter().flat_map(|r| r.iter().map(|q| q.y)).collect();
    ys.sort_unstable();
    ys.dedup();
    let mut best: Option<(f64, Point)> = None;
    for y in ys.windows(2).map(|w| w[0] + (w[1] - w[0]) / 2) {
        let mut xs: Vec<f64> = vec![];
        for r in &rings {
            for (i, &a) in r.iter().enumerate() {
                let b = r[(i + 1) % r.len()];
                if (a.y > y) != (b.y > y) {
                    xs.push(a.x as f64 + (y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64);
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for c in xs.chunks_exact(2) {
            let at = pt(((c[0] + c[1]) / 2.0).round() as Coord, y);
            if c[1] > c[0] && p.contains(at) && best.as_ref().is_none_or(|b| c[1] - c[0] > b.0) {
                best = Some((c[1] - c[0], at));
            }
        }
    }
    best.map_or_else(|| coppercraft_model::planning::label_point(&p.outline), |b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::pcb::{LayerStack, StackKind, StackLayer};

    fn sl(layer: Layer, kind: StackKind) -> StackLayer {
        StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }
    }

    fn four_layer() -> Board {
        Board {
            nets: vec![Net { name: "GND".into() }, Net { name: "VCC".into() }],
            stack: LayerStack { layers: vec![sl(Layer::Copper(0), StackKind::Signal), sl(Layer::Plane(0), StackKind::Plane), sl(Layer::Plane(1), StackKind::Plane), sl(Layer::Copper(3), StackKind::Signal)] },
            ..Default::default()
        }
    }

    fn pour(id: u64, net: Option<NetId>, layer: Layer, x0: f64, y0: f64, x1: f64, y1: f64) -> Item {
        let at = |x: f64, y: f64| pt(mm(x), mm(y));
        let outline = vec![at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        let p = Pour { name: format!("split {id}"), layer, outline, net, order: id as u32, remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0 };
        Item { id: Id(id), origin: None, net, kind: pcb::Kind::Pour(p) }
    }

    fn found(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::SplitPlaneOverlap).collect()
    }

    #[test]
    fn overlapping_splits_of_different_nets_are_reported_once() {
        let mut b = four_layer();
        b.items = vec![
            pour(1, Some(NetId(0)), Layer::Plane(0), 0.0, 0.0, 8.0, 8.0).into(),
            pour(2, Some(NetId(1)), Layer::Plane(0), 4.0, 4.0, 12.0, 12.0).into(),
        ];
        let v = found(&b);
        assert_eq!(v.len(), 1, "{v:?}");
        let msg = &v[0].message;
        assert!(msg.contains("GND") && msg.contains("VCC"), "{msg}");
        assert!(msg.contains("Internal Plane 1"), "{msg}");
        assert!(msg.contains("move one outline so the two do not cross"), "{msg}");
        assert_eq!(v[0].items, vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))]);
        assert!(v[0].at.x > mm(4.0) && v[0].at.x < mm(8.0) && v[0].at.y > mm(4.0) && v[0].at.y < mm(8.0), "{:?}", v[0].at);
    }

    #[test]
    fn a_split_nested_wholly_inside_another_is_not_reported() {
        let mut b = four_layer();
        b.items = vec![
            pour(1, Some(NetId(0)), Layer::Plane(0), 0.0, 0.0, 20.0, 20.0).into(),
            pour(2, Some(NetId(1)), Layer::Plane(0), 5.0, 5.0, 10.0, 10.0).into(),
        ];
        assert!(found(&b).is_empty(), "{:?}", found(&b));
    }

    #[test]
    fn splits_that_share_an_edge_or_only_touch_are_not_reported() {
        let mut b = four_layer();
        b.items = vec![
            pour(1, Some(NetId(0)), Layer::Plane(0), 0.0, 0.0, 10.0, 10.0).into(),
            pour(2, Some(NetId(1)), Layer::Plane(0), 10.0, 0.0, 20.0, 10.0).into(),
        ];
        assert!(found(&b).is_empty(), "{:?}", found(&b));
        b.items[1] = pour(2, Some(NetId(1)), Layer::Plane(0), 9.999, 0.0, 20.0, 10.0).into();
        assert!(found(&b).is_empty(), "a micron is rounding: {:?}", found(&b));
        b.items[1] = pour(2, Some(NetId(1)), Layer::Plane(0), 10.0, 10.0, 20.0, 20.0).into();
        assert!(found(&b).is_empty(), "{:?}", found(&b));
    }

    #[test]
    fn overlapping_splits_of_the_same_net_are_not_reported() {
        let mut b = four_layer();
        b.items = vec![
            pour(1, Some(NetId(0)), Layer::Plane(0), 0.0, 0.0, 8.0, 8.0).into(),
            pour(2, Some(NetId(0)), Layer::Plane(0), 4.0, 4.0, 12.0, 12.0).into(),
        ];
        assert!(found(&b).is_empty(), "{:?}", found(&b));
    }

    #[test]
    fn splits_on_other_layers_are_not_reported() {
        let mut top = four_layer();
        top.items = vec![
            pour(1, Some(NetId(0)), Layer::Copper(0), 0.0, 0.0, 8.0, 8.0).into(),
            pour(2, Some(NetId(1)), Layer::Copper(0), 4.0, 4.0, 12.0, 12.0).into(),
        ];
        assert!(found(&top).is_empty(), "{:?}", found(&top));
        let mut apart = four_layer();
        apart.items = vec![
            pour(1, Some(NetId(0)), Layer::Plane(0), 0.0, 0.0, 8.0, 8.0).into(),
            pour(2, Some(NetId(1)), Layer::Plane(1), 4.0, 4.0, 12.0, 12.0).into(),
        ];
        assert!(found(&apart).is_empty(), "{:?}", found(&apart));
        let mut plain = Board { nets: vec![Net { name: "GND".into() }, Net { name: "VCC".into() }], ..Default::default() };
        plain.items = vec![
            pour(1, Some(NetId(0)), Layer::Copper(0), 0.0, 0.0, 8.0, 8.0).into(),
            pour(2, Some(NetId(1)), Layer::Copper(0), 4.0, 4.0, 12.0, 12.0).into(),
        ];
        assert!(found(&plain).is_empty(), "{:?}", found(&plain));
    }
}
