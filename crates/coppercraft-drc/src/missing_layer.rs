//! Copper on a layer the board's stack does not have. No fab file has it and it joins nothing, and no
//! other check sees it: one finding for each layer and kind of object.

use super::*;
use coppercraft_model::copper::FIRST_PLANE;

/// What one object is and where its copper is, when it is on one layer. A via goes between two, and
/// the exports refuse one that names a layer the stack does not have.
fn on_one_layer(kind: &pcb::Kind) -> Option<(&'static str, Layer, Point)> {
    Some(match kind {
        pcb::Kind::Track { layer, a, .. } => ("track", *layer, *a),
        pcb::Kind::Arc { layer, arc, .. } => ("arc", *layer, arc.start_point()),
        pcb::Kind::Fill { layer, a, .. } => ("fill", *layer, *a),
        pcb::Kind::Region { layer, polygon, kind: RegionKind::Copper | RegionKind::Teardrop } => ("region", *layer, polygon.outline.first().copied()?),
        pcb::Kind::Pad(p) => ("pad", p.layer, p.at),
        pcb::Kind::Text(t) => ("text", t.layer, t.at),
        pcb::Kind::Pour(p) => ("polygon", p.layer, p.outline.first().copied().unwrap_or(Point::ZERO)),
        pcb::Kind::Dimension(d) => ("dimension", d.layer, d.anchor()),
        pcb::Kind::Region { .. } | pcb::Kind::Via(_) => return None,
    })
}

impl Ctx<'_> {
    pub(crate) fn missing_layers(&mut self, board: &Board) {
        // A board with no stack has the two outer layers, and may not say what it is yet.
        if board.stack.copper_count() == 0 {
            return;
        }
        let mut found: Vec<(Layer, &str, Point, Vec<ItemRef>)> = vec![];
        let free = board.items.iter().map(|i| (&**i, None));
        for (item, comp) in free.chain(board.components.iter().flat_map(|c| c.footprint.items.iter().map(move |i| (i, Some(&**c))))) {
            let Some((what, layer, at)) = on_one_layer(&item.kind) else { continue };
            if !matches!(layer, Layer::Copper(_) | Layer::Plane(_)) || self.copper.pos(layer).is_some() {
                continue;
            }
            let key = match (&item.kind, comp) {
                (pcb::Kind::Pad(p), Some(c)) => ItemRef::Pad { designator: c.designator.clone(), pad: p.name.clone() },
                (_, Some(c)) => ItemRef::Part { designator: c.designator.clone(), id: item.id },
                (_, None) => ItemRef::Item(item.id),
            };
            match found.iter_mut().find(|f| (f.0, f.1) == (layer, what)) {
                Some(f) => f.3.push(key),
                None => found.push((layer, what, comp.map_or(Place::FREE, Place::of).p(at), vec![key])),
            }
        }
        for (layer, what, at, items) in found {
            let more = match items.len() - 1 {
                0 => String::new(),
                1 => format!(" and 1 more {what}"),
                n => format!(" and {n} more {what}s"),
            };
            // An Altium plane keeps its number when its layer is numbered with the other copper.
            let plane = board.stack.layers.iter().find(|l| matches!(layer, Layer::Plane(n) if l.altium == n.checked_add(FIRST_PLANE)));
            let back = plane.map_or("give the board that layer again with pcb.stackup".into(), |l| format!("make {} that plane again with pcb.stackup.layer {{\"layer\": \"{0}\", \"kind\": \"plane\"}}", l.name));
            let (is, it) = if items.len() == 1 { ("is", "it") } else { ("are", "them") };
            let message = format!("Missing layer: {}{more} {is} on {}, which the layer stack does not have, so no fab file has {it} and nothing joins {it}; {back}, or move {it} to another layer, or delete {it}", items[0], names::layer(board, layer));
            self.out.push(Violation { kind: Kind::MissingLayer, message, at, items });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(layers: &[(Layer, StackKind, Option<u8>)]) -> LayerStack {
        LayerStack { layers: layers.iter().enumerate().map(|(i, &(layer, kind, altium))| StackLayer { layer: Some(layer), name: format!("L{}", i + 1), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium }).collect() }
    }

    fn track(id: u64, layer: Layer) -> Item {
        Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Track { layer, a: pt(mm(1.0), 0), b: pt(mm(5.0), 0), width: mm(0.2) } }
    }

    fn region(id: u64, layer: Layer, kind: RegionKind) -> Item {
        let polygon = Polygon { outline: vec![pt(0, 0), pt(mm(1.0), 0), pt(0, mm(1.0))], holes: vec![] };
        Item { id: Id(id), origin: None, net: None, kind: pcb::Kind::Region { layer, polygon, kind } }
    }

    fn found(b: &Board) -> Vec<Violation> {
        check(b).into_iter().filter(|v| v.kind == Kind::MissingLayer).collect()
    }

    #[test]
    fn copper_on_a_layer_the_stack_lacks_is_one_error_for_each_layer_and_kind() {
        use StackKind::{Plane, Signal};
        let (gone, plane) = (Layer::Copper(4), Layer::Plane(1));
        let part = |id: u64, mirror: bool| Component { id: Id(id), origin: None, designator: format!("U{id}"), placement: coppercraft_model::geom::BoardPlacement { at: pt(mm(10.0), 0), rotation: 0.0, mirror }, footprint: Footprint { items: vec![track(id + 1, gone)], ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() };
        let items = vec![track(1, gone), track(2, gone), track(3, plane), region(4, plane, RegionKind::Copper), region(5, plane, RegionKind::Cutout), track(6, Layer::Copper(1)), track(7, Layer::Plane(0)), track(8, Layer::TopOverlay)];
        let mut b = Board { items: items.into_iter().map(Into::into).collect(), components: vec![part(20, false).into(), part(30, true).into()], ..Default::default() };
        assert!(found(&b).is_empty(), "no stack to hold it against");
        b.stack = stack(&[(Layer::Copper(0), Signal, Some(1)), (Layer::Plane(0), Plane, Some(39)), (Layer::Copper(2), Plane, Some(40)), (Layer::Copper(3), Signal, Some(32))]);
        let v = found(&b);
        let item = |id: u64| ItemRef::Item(Id(id));
        let in_part = |id: u64| ItemRef::Part { designator: format!("U{id}"), id: Id(id + 1) };
        assert_eq!(v.iter().map(|v| v.items.clone()).collect::<Vec<_>>(), [vec![item(1), item(2), in_part(20), in_part(30)], vec![item(3)], vec![item(4)]]);
        assert_eq!((v[0].kind.severity(), v[0].at), ("error", pt(mm(1.0), 0)));
        assert!(v[0].message.contains("and 3 more tracks are on Mid-Layer 4, which the layer stack does not have") && v[0].message.contains("that layer again with pcb.stackup, or move them"), "{}", v[0].message);
        assert!(v[1].message.contains(" is on ") && v[1].message.contains("make L3 that plane again with pcb.stackup.layer {\"layer\": \"L3\", \"kind\": \"plane\"}"), "{}", v[1].message);
        // Doing that mends it.
        coppercraft_model::copper::set_plane(&mut b, 2, true);
        assert_eq!(found(&b).len(), 1);
    }
}
