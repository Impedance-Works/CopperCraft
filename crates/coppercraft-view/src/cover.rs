//! What is seen at one point of a board: how high each layer is painted there, and the solid copper
//! that hides what is painted under it. Only for looking at all layers together.

use super::*;
use pcb::{Kind, Layer};
use pick::{BoardPickCache, Look};

/// The solid copper right at a point, and the paint order it hides things by.
pub(super) struct Cover {
    order: Vec<Layer>,
    solid: Vec<Kind>,
}

/// Whether copper of kind `k` paints over `q` itself, not just near it.
fn paints(k: &Kind, q: Point) -> bool {
    match k {
        Kind::Track { .. } | Kind::Arc { .. } | Kind::Via(_) | Kind::Pad(_) | Kind::Fill { .. } => pick::hit(k, None, q, 0),
        Kind::Region { kind, .. } => coppercraft_render::is_copper_region(*kind) && pick::hit(k, None, q, 0),
        Kind::Pour(p) => p.fill.iter().any(|f| shape::contains(&f.outline, q) && !f.holes.iter().any(|h| shape::contains(h, q))),
        _ => false,
    }
}

/// Whether `k` is painted so strongly that nothing shows through it.
fn opaque(k: &Kind, look: &Look) -> bool {
    let l = layer_of(k);
    let as_drawn = look.looks.iter().find(|x| x.layer == l);
    let (alpha, dim) = as_drawn.map_or((255, 1.0), |x| (x.color.a(), x.dim));
    // A pour is drawn as see-through as the colour set has it, and more so on a faded layer.
    let pour = !matches!(k, Kind::Pour(_)) || (dim >= 1.0 && palette().pour(true).is_none());
    alpha == 255 && opacity(k) >= 1.0 && pour && (look.shown)(l)
}

impl Cover {
    /// The cover at `q` of `b`, as `look` paints it. `pads` gives through pads the size seen.
    pub(super) fn at(b: &pcb::Board, q: Point, look: &Look, pads: &PadSide) -> Self {
        let mut layers: Vec<Layer> = look.looks.iter().map(|x| x.layer).collect();
        if layers.is_empty() {
            layers = board_layers(b, &[]).into_iter().map(|l| l.0).collect();
        }
        if !layers.contains(&Layer::MultiLayer) {
            layers.push(Layer::MultiLayer);
        }
        let order = paint_order(layers, look.active.unwrap_or(Layer::MultiLayer));
        let flip = b.flip();
        let mut solid = vec![];
        let mut take = |k: &Kind, id: Option<u64>| {
            let copper = matches!(layer_of(k), Layer::Copper(_) | Layer::Plane(_)) || matches!(k, Kind::Pad(_) | Kind::Via(_));
            // The cheap looks first.
            let painted = || match (k, id) {
                (Kind::Pour(p), Some(id)) => look.cache.poured_at(id, p, q),
                _ => paints(k, q),
            };
            if copper && (look.drawn)(k) && opaque(k, look) && painted() {
                solid.push(k.clone());
            }
        };
        let near = |n: usize| look.cache.near(n, q, 0);
        b.items.iter().enumerate().filter(|(n, _)| near(*n)).for_each(|(_, i)| take(&pads.see(&i.kind), Some(i.id.0)));
        for c in b.components.iter().filter(|c| look.cache.part_by(c, q, 0)) {
            let own = c.placement.xf().unapply(q);
            // A cheap look in the footprint's own frame, with room for its rounding.
            let close = |i: &&pcb::Item| match &i.kind {
                Kind::Fill { .. } | Kind::Region { .. } | Kind::Pour(_) => true,
                k => pick::on_copper(k, own, 10),
            };
            c.footprint.items.iter().filter(close).for_each(|i| take(&pads.see(&seen_kind(c, &i.kind, flip, false)), None));
        }
        Self { order, solid }
    }

    /// How high layer `l` is painted: the more, the later.
    pub(super) fn height(&self, l: Layer) -> usize {
        self.order.iter().position(|x| *x == l).map_or(0, |n| n + 1)
    }

    /// Whether what is on layer `l` is painted over here. The pads and vias of a layer are one
    /// copper with it, so they hide nothing on it.
    pub(super) fn hides(&self, l: Layer) -> bool {
        let height = self.height(l);
        self.solid.iter().any(|k| self.height(layer_of(k)) > height && !(matches!(k, Kind::Pad(_) | Kind::Via(_)) && pick::on_layer(k, l)))
    }
}

impl BoardPickCache {
    /// The net of the copper seen at `q`, or failing that within `tol` of it: `Some(None)` for
    /// copper on no net. The active layer's and through copper come first, then what is painted
    /// highest, and what solid copper hides is not there.
    pub fn seen_net(&self, b: &pcb::Board, q: Point, tol: Coord, look: &Look) -> Option<Option<pcb::NetId>> {
        let cover = (!look.single).then(|| Cover::at(b, q, look, &PadSide::of(b, look.active)));
        let rank = |l: Layer| {
            let hidden = cover.as_ref().is_some_and(|c| c.hides(l));
            let current = l == Layer::MultiLayer || Some(l) == look.active;
            let depth = cover.as_ref().map_or(0, |c| c.order.len() - c.height(l).min(c.order.len()));
            ((look.shown)(l) && !hidden).then(|| if current { 0 } else { 1 + depth.min(250) as u8 })
        };
        let at = |tol| self.under_drawn(b, q, tol, look.drawn).filter_map(|(l, net, ..)| Some((rank(l)?, net))).min_by_key(|x| x.0).map(|x| x.1);
        at(0).or_else(|| at(tol))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::geom::{BoardPlacement, Polygon, pt};
    use coppercraft_model::pcb::{Board, Component, Footprint, Item, NetId, Pad, PadShape, Pour, Via};
    use std::collections::HashSet;

    const MM: i64 = 1_000_000;
    const TOP: Layer = Layer::Copper(0);
    const INNER: Layer = Layer::Copper(1);
    const BOTTOM: Layer = Layer::Copper(2);

    /// A track from the origin, on a net with the number of its id.
    fn track(id: u64, layer: Layer, len: i64) -> Item {
        Item { id: Id(id), origin: None, net: Some(NetId(id as u32)), kind: Kind::Track { layer, a: pt(0, 0), b: pt(len, 0), width: MM / 4 } }
    }

    fn pour(id: u64, layer: Layer) -> Item {
        let outline = vec![pt(-9 * MM, -9 * MM), pt(9 * MM, -9 * MM), pt(9 * MM, 9 * MM), pt(-9 * MM, 9 * MM)];
        let fill = vec![Polygon { outline: outline.clone(), holes: vec![] }];
        let kind = Kind::Pour(Pour { name: "P".into(), layer, outline, net: None, order: 0, remove_islands: false, settings: Default::default(), fill: fill.into(), poured: 0 });
        Item { id: Id(id), origin: None, net: None, kind }
    }

    /// What is listed at `q`, three copper layers shown with `alpha`, and the net taken there.
    fn seen(items: &[Item], q: Point, active: Layer, alpha: u8, hidden: &HashSet<Layer>) -> (Vec<u64>, Option<u32>) {
        let b = Board { items: items.iter().cloned().map(Into::into).collect::<Vec<_>>().into(), ..Default::default() };
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, &b);
        let looks = [TOP, INNER, BOTTOM].map(|l| LayerLook::new(l, Color32::from_rgba_unmultiplied(200, 0, 0, alpha), !hidden.contains(&l)));
        let look = Look { cache: &cache, active: Some(active), shown: &|l| !hidden.contains(&l), single: false, looks: &looks, drawn: &|_| true, on: &|_| true };
        let list = pick::under(&b, q, MM / 10, &look).iter().map(|u| u.id).collect();
        (list, cache.seen_net(&b, q, MM / 10, &look).flatten().map(|n| n.0))
    }

    fn at(items: &[Item], q: Point, active: Layer) -> (Vec<u64>, Option<u32>) {
        seen(items, q, active, 255, &HashSet::new())
    }

    #[test]
    fn the_net_of_a_hidden_kind_is_not_taken() {
        let b = Board { items: vec![track(1, TOP, MM).into()].into(), ..Default::default() };
        let mut cache = BoardPickCache::default();
        cache.update(0, 0, &b);
        let look = Look { cache: &cache, active: Some(TOP), shown: &|_| true, single: false, looks: &[], drawn: &|_| false, on: &|_| true };
        assert_eq!(cache.seen_net(&b, pt(0, 0), 10_000, &look), None);
    }

    #[test]
    fn a_track_painted_over_is_not_picked_where_it_is_covered() {
        // The short inner track would come first by size.
        let items = [track(1, TOP, 8 * MM), track(2, INNER, MM)];
        assert_eq!(at(&items, pt(MM / 2, 0), BOTTOM), (vec![1], Some(1)));
        // Seen through a see-through layer, or with the top one hidden, it is there.
        assert_eq!(seen(&items, pt(MM / 2, 0), BOTTOM, 128, &HashSet::new()).0, [1, 2]);
        assert_eq!(seen(&items, pt(MM / 2, 0), BOTTOM, 255, &HashSet::from([TOP])).0, [2]);
        // Its end past a shorter one on top still is.
        let items = [track(1, TOP, MM), track(2, INNER, 8 * MM)];
        assert_eq!(at(&items, pt(MM / 2, 0), BOTTOM), (vec![1], Some(1)));
        assert_eq!(at(&items, pt(4 * MM, 0), BOTTOM), (vec![2], Some(2)));
    }

    #[test]
    fn a_solid_pour_hides_the_tracks_under_it() {
        let items = [track(2, INNER, 8 * MM), pour(3, TOP)];
        assert_eq!(at(&items, pt(MM, 0), BOTTOM), (vec![3], None));
        assert_eq!(seen(&items, pt(MM, 0), BOTTOM, 128, &HashSet::new()), (vec![2, 3], Some(2)));
    }

    /// With the bottom layer worked on, it is painted over the others.
    #[test]
    fn from_the_bottom_the_bottom_copper_is_on_top() {
        let items = [track(1, TOP, 8 * MM), track(4, BOTTOM, 8 * MM)];
        assert_eq!(at(&items, pt(MM, 0), BOTTOM), (vec![4], Some(4)));
        assert_eq!(at(&items, pt(MM, 0), TOP), (vec![1], Some(1)));
        assert_eq!(at(&items, pt(MM, 0), INNER), (vec![1], Some(1)));
    }

    #[test]
    fn right_under_the_pointer_beats_a_near_miss_on_a_higher_layer() {
        let mut items = [track(1, TOP, 8 * MM), track(2, INNER, 8 * MM)];
        if let Kind::Track { a, b, .. } = &mut items[0].kind {
            (a.y, b.y) = (MM / 5, MM / 5);
        }
        assert_eq!(at(&items, pt(MM, 0), TOP), (vec![2, 1], Some(2)));
    }

    /// A via is one copper with the layers it joins, and hides what it does not join.
    #[test]
    fn a_via_hides_only_the_layers_it_does_not_join() {
        let via = Item { id: Id(5), origin: None, net: None, kind: Kind::Via(Via { at: pt(0, 0), diameter: MM, hole: MM / 2, from: TOP, to: INNER, mask: Default::default() }) };
        let items = [via, track(1, TOP, 8 * MM), track(4, BOTTOM, 8 * MM)];
        assert_eq!(at(&items, pt(MM / 4, 0), TOP).0, [5, 1]);
    }

    /// The boxes a look is cut short by are remade with the board, and hiding is applied on top.
    #[test]
    fn what_covers_follows_a_moved_part_a_changed_hole_and_a_hidden_layer() {
        let square = |x: i64, r: i64| vec![pt(x - r, -r), pt(x + r, -r), pt(x + r, r), pt(x - r, r)];
        let holed = |x: i64| {
            let mut i = pour(3, TOP);
            if let Kind::Pour(p) = &mut i.kind {
                p.fill = vec![Polygon { outline: p.outline.clone(), holes: vec![square(x, MM)] }].into();
            }
            i
        };
        let pad = Kind::Pad(Pad { name: "1".into(), at: pt(0, 0), angle: 45.0, layer: TOP, shape: PadShape::Round, size: pt(MM, MM), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None });
        let part = |x: i64| Component { part: Default::default(), id: Id(9), origin: None, designator: "U1".into(), placement: BoardPlacement { at: pt(x, 0), rotation: 0.0, mirror: false }, footprint: Footprint { items: vec![Item { id: Id(1), origin: None, net: None, kind: pad.clone() }], ..Default::default() }, params: vec![], unique_id: String::new(), locked: false };
        let board = |hole: i64, part_at: i64| Board { items: vec![track(2, INNER, MM / 2).into(), holed(hole).into()].into(), components: vec![part(part_at).into()], ..Default::default() };
        let mut cache = BoardPickCache::default();
        // Whether the inner track's net is seen at the origin, after edit `edits`.
        let mut sees = |edits: u64, b: Board, hidden: bool| {
            cache.update(edits, 0, &b);
            let shown = |l: Layer| !(hidden && l == TOP);
            let look = Look { cache: &cache, active: Some(BOTTOM), shown: &shown, single: false, looks: &[], drawn: &|_| true, on: &|_| true };
            let listed = pick::under(&b, pt(0, 0), 0, &look).iter().any(|u| u.id == 2);
            assert_eq!(cache.seen_net(&b, pt(0, 0), 0, &look).flatten() == Some(NetId(2)), listed);
            listed
        };
        assert!(sees(1, board(0, 9 * MM), false), "in the hole");
        assert!(!sees(2, board(5 * MM, 9 * MM), false), "the hole moved away");
        assert!(sees(3, board(0, 9 * MM), false), "and back");
        assert!(!sees(4, board(0, 0), false), "the part moved over it");
        assert!(sees(4, board(0, 0), true), "with its layer hidden");
        assert!(sees(5, board(0, 9 * MM), false), "the part moved away");
    }
}
