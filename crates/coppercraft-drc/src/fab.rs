//! Placement and fabrication checks: copper inside keepout regions, overlapping component
//! courtyards (Altium's ComponentClearance) and parts off the board.

use super::*;
use crate::keepout::{Kept, keeps_out, kept_out, net_of};
use coppercraft_model::outline::courtyard_rings;
use coppercraft_model::rules::values::ComponentClearance;
use std::collections::hash_map::Entry;

impl Ctx<'_> {
    pub(crate) fn fab(&mut self, board: &Board) {
        self.keepouts(board);
        if !self.switched_off(&RuleKind::ComponentClearance) {
            self.courtyards(board);
        }
        self.off_board(board);
    }

    /// Courtyards that leave the board outline, partly or wholly. Parts whose footprint marks the
    /// board edge (a [`Layer::BOARD_EDGE`] line, or a "PCB Edge" note as in KiCad's connectors)
    /// are meant to overhang it and are skipped.
    fn off_board(&mut self, board: &Board) {
        let ring = outline_ring(board);
        if ring.len() < 3 {
            return;
        }
        for c in &board.components {
            let Some(yard) = courtyard(c).filter(|_| !at_edge(c)) else { continue };
            let out: Vec<Point> = yard.iter().copied().filter(|p| !on_board(&ring, *p)).collect();
            // A notch in the outline can bite into a courtyard whose corners are all on the board.
            let notch = ring.iter().find(|p| coppercraft_geom::ring_contains(&yard, **p) && !yard.iter().any(|q| q.distance(**p) < 2.0));
            let at = match (out.first(), notch) {
                (Some(p), _) => *p,
                (None, Some(p)) => *p,
                (None, None) => continue,
            };
            let what = if out.len() == yard.len() { "is outside the board outline" } else { "overhangs the board edge" };
            let message = format!("{} {what}: move it onto the board (pcb.component.place), or grow the outline", c.designator);
            self.out.push(Violation { kind: Kind::ComponentOffBoard, message, at, items: vec![ItemRef::Part { designator: c.designator.clone(), id: Id(0) }] });
        }
    }

    /// The board has rules of `kind` but all are disabled: the designer turned the check off,
    /// so its default must not run either.
    pub(crate) fn switched_off(&self, kind: &RuleKind) -> bool {
        let mut of = self.rules.iter().filter(|r| r.kind() == *kind).peekable();
        of.peek().is_some() && of.all(|r| !r.enabled())
    }

    /// Copper of any kind inside a keepout region of its layer (or of the all-layer KeepOut layer),
    /// or closer to anything else drawn on the KeepOut layer than the Clearance rule asks.
    /// Copper that only meets a region's edge is outside it: Altium pours right up to a keepout. A
    /// keepout on a net (Altium files have them) lets that net's own copper in, and one for some
    /// kinds of object only ([`Board::keepout_kinds`]) lets the others in. A pad no bigger than its
    /// hole has no copper to keep out.
    fn keepouts(&mut self, board: &Board) {
        self.keepouts_some(board, None);
    }

    /// [`Ctx::keepouts`] for only the free items `ids` when given.
    pub(crate) fn keepouts_some(&mut self, board: &Board, only: Option<&HashSet<Id>>) {
        let changed: Option<HashSet<usize>> = only.map(|ids| self.objs.iter().enumerate().filter(|(_, o)| matches!(&o.key, ItemRef::Item(id) if ids.contains(id))).map(|(i, _)| i).collect());
        if changed.as_ref().is_some_and(|s| s.is_empty()) {
            return;
        }
        if only.is_some() {
            let _ = coppercraft_model::progress::report("Checking keepouts", 0, 0);
        }
        let mut zones: Vec<Zone> = vec![];
        let mut add = |cx: &Self, item: &Item, xf: Place, comp: Option<&Component>| {
            let (layers, geos, line) = match keeps_out(item, xf, &cx.copper) {
                Some((on, Kept::Area(area))) => (on, vec![Geo::polygon(inset_area(&area))], None),
                Some((on, Kept::Line(geos))) => (on, geos, Some(cx.info(item, comp))),
                None => return,
            };
            let key = comp.map_or(ItemRef::Item(item.id), |c| ItemRef::Part { designator: c.designator.clone(), id: item.id });
            zones.push(Zone { layers, geos, line, key, part: comp.map(|c| c.designator.clone()), net: net_of(item).and_then(|n| board.net_name(n)), only: board.kept_out(comp.map(|c| c.id), item.id) });
        };
        for item in &board.items {
            add(self, item, Place::FREE, None);
        }
        for comp in &board.components {
            for item in &comp.footprint.items {
                add(self, item, Place::of(comp), Some(comp));
            }
        }
        let clearances = Clearances::of(self.rules);
        // One violation per keepout and object, at their closest pieces.
        let mut seen: HashMap<(ItemRef, ItemRef), (usize, f64)> = HashMap::new();
        let copper = if zones.is_empty() { Near(HashMap::new()) } else { self.near(|_| true) };
        for Zone { layers, geos, line, key, part, net, only } in &zones {
            let reach = if line.is_some() { clearances.reach() } else { 0 };
            let mut around: Vec<usize> = layers.iter().flat_map(|&l| geos.iter().map(move |g| (l, g.bbox.inflate(reach)))).flat_map(|(l, r)| copper.at(l, r)).collect();
            around.sort_unstable();
            around.dedup();
            if let Some(ids) = &changed {
                around.retain(|i| ids.contains(i));
            }
            for o in around.into_iter().map(|i| &self.objs[i]) {
                let info = &self.infos[o.info];
                // A footprint's own keepout does not apply to its own copper.
                let own = matches!((&o.key, part), (ItemRef::Pad { designator: d, .. } | ItemRef::Part { designator: d, .. }, Some(k)) if d == k);
                if own || !pcb::keeps_out(*only, kept_out(info)) || self.ringless.contains(&o.owner) || net.is_some() && *net == info.net.as_deref() {
                    continue;
                }
                let near = o.geo.bbox.inflate(reach);
                let pieces = geos.iter().filter(|g| near.intersects(&g.bbox));
                let Some((d, at)) = pieces.filter_map(|g| distance_within(g, &o.geo, reach as f64 + TOUCH + 1.0)).min_by(|a, b| a.0.total_cmp(&b.0)) else { continue };
                // A Clearance rule with no gap, such as one for `IsKeepOut`, lets copper cross the line.
                // Altium does not hold text to one either.
                let asked = line.as_ref().filter(|_| info.kind != ObjectKind::Text).and_then(|l| clearances.between(l, info)).filter(|(_, gap)| *gap > 0 && d + SLACK < *gap as f64);
                if line.is_some() && asked.is_none() {
                    continue;
                }
                let on = self.layer_label(o.layer);
                let message = if let (true, Some((rule, gap))) = (d > TOUCH, asked) {
                    let fix = if info.kind == ObjectKind::Polygon { "repour it (pcb.pour.repour)" } else { "move it further away" };
                    format!("{}: {} is {:.3} mm from keepout {key} on {on}: {fix}, or delete the keepout", label(rule, &mm_str(gap)), o.key, to_mm(d.round() as Coord))
                } else {
                    format!("{} is inside keepout {key} on {on}: move it out of the keepout or delete the keepout", o.key)
                };
                let v = Violation { kind: Kind::KeepOut, message, at, items: vec![key.clone(), o.key.clone()] };
                match seen.entry((key.clone(), o.key.clone())) {
                    Entry::Occupied(mut e) if d < e.get().1 => {
                        self.out[e.get().0] = v;
                        e.get_mut().1 = d;
                    }
                    Entry::Occupied(_) => {}
                    Entry::Vacant(e) => {
                        e.insert((self.out.len(), d));
                        self.out.push(v);
                    }
                }
            }
        }
    }

    pub(crate) fn layer_label(&self, p: usize) -> String {
        if p == 0 {
            "Top Layer".into()
        } else if p + 1 == self.copper.count() {
            "Bottom Layer".into()
        } else {
            format!("Mid-Layer {p}")
        }
    }

    /// Courtyards of parts on the same side must not overlap (or come closer than the
    /// ComponentClearance rule's gap, default 0). A negative gap switches the check off for the
    /// parts the rule names, as in Altium. Rules that test no bodies compare what is drawn only.
    fn courtyards(&mut self, board: &Board) {
        let rules = of_kind(self.rules, &RuleKind::ComponentClearance);
        let drawn = !rules.is_empty() && rules.iter().all(|r| ComponentClearance::read(r).bodies == Some(false));
        let yards: Vec<(usize, Geo, Info)> = board
            .components
            .iter()
            .flat_map(|c| {
                let yards = if drawn { drawn_courtyards(c) } else { courtyard_shape(c).map(|geo| (usize::from(c.placement.mirror), geo)).into_iter().collect() };
                yards.into_iter().map(|(side, geo)| (side, geo, Info::part(board, c)))
            })
            .collect();
        let boxes: Vec<Rect> = yards.iter().map(|(_, geo, _)| geo.bbox).collect();
        let mut pairs = vec![];
        mfg::near_pairs(&boxes, mfg::widest(self.rules, &RuleKind::ComponentClearance, "GAP"), |i, j| {
            #[cfg(test)]
            YARD_PAIRS.with(|n| n.set(n.get() + 1));
            pairs.push((i.min(j), i.max(j)));
        });
        pairs.sort_unstable();
        for (i, j) in pairs {
            let (side_a, a, ia) = &yards[i];
            let (side_b, b, ib) = &yards[j];
            if side_a != side_b {
                continue;
            }
            let rule = applicable(self.rules, &RuleKind::ComponentClearance, ia, Some(ib));
            let gap = rule.and_then(|r| r.length("GAP")).map_or(0, |l| l.0);
            if gap < 0 {
                continue;
            }
            if !a.bbox.inflate(gap).intersects(&b.bbox) {
                continue;
            }
            let (d, at) = distance(a, b);
            // Courtyards have 1 um of slack, so touching ones are fine at a 0 gap.
            if d + SLACK >= gap as f64 && d > 0.0 {
                continue;
            }
            let (da, db) = (ia.component.clone().unwrap_or_default(), ib.component.clone().unwrap_or_default());
            let what = if d <= 0.0 { "courtyards overlap".to_string() } else { format!("courtyards are {:.3} mm apart", to_mm(d.round() as Coord)) };
            let name = rule.map_or_else(|| format!("ComponentClearance {}", mm_str(gap)), |r| label(r, &mm_str(gap)));
            let message = format!("{name}: {da} and {db} {what}: move one of them (pcb.component.place)");
            let items = vec![ItemRef::Part { designator: da, id: Id(0) }, ItemRef::Part { designator: db, id: Id(0) }];
            self.out.push(Violation { kind: Kind::ComponentClearance, message, at, items });
        }
    }
}

/// How far `outline_ring`'s straight pieces for an arc may fall inside the true arc: the error
/// `Arc::flatten` is allowed there, so a point on the true outline can lie this far outside the
/// ring (nm).
pub(crate) const ARC_FLAT: f64 = 2_000.0;

/// The board outline as one ring of points (arcs flattened).
pub(crate) fn outline_ring(board: &Board) -> Vec<Point> {
    let mut ring: Vec<Point> = vec![];
    for e in &board.outline {
        match e {
            Edge::Line { a, .. } => ring.push(*a),
            Edge::Arc { arc } => {
                let pts = arc.flatten(ARC_FLAT as Coord);
                ring.extend(&pts[..pts.len().saturating_sub(1)]);
            }
        }
    }
    ring
}

/// Whether `p` is on the board: inside the flattened outline, or no further outside it than the
/// arcs' straight pieces fall short of the true curve.
pub(crate) fn on_board(ring: &[Point], p: Point) -> bool {
    if ring.len() < 3 {
        return false;
    }
    coppercraft_geom::ring_contains(ring, p) || ring.iter().enumerate().any(|(i, a)| coppercraft_geom::distance_to_segment(p, *a, ring[(i + 1) % ring.len()]) <= ARC_FLAT)
}

/// The footprint marks the board edge (a [`Layer::BOARD_EDGE`] line, or a "PCB Edge" note as in
/// KiCad's connectors): the part is meant to overhang it.
pub(crate) fn at_edge(c: &Component) -> bool {
    c.footprint.items.iter().any(|i| match &i.kind {
        pcb::Kind::Track { layer, .. } => *layer == Layer::BOARD_EDGE,
        pcb::Kind::Text(t) => t.text.to_ascii_lowercase().contains("pcb edge"),
        _ => false,
    })
}

/// A component's courtyard on the board: its closed courtyard loops (a loop inside another is a
/// hole in it, outer loops shrink by 1 um and holes grow by 1 um, and loops that overlap count as
/// one area), or the box round it when any courtyard line is left open.
fn courtyard_shape(c: &Component) -> Option<Geo> {
    let Some(rings) = courtyard_rings(&c.footprint, &Layer::is_courtyard, ARC_TOLERANCE) else {
        return Some(Geo::polygon(vec![courtyard(c)?]));
    };
    Some(courtyard_area(c, &rings))
}

/// Closed courtyard rings as one area in world coordinates: a ring inside another is a hole,
/// outer rings shrink by 1 um and holes grow by 1 um, and overlapping rings merge.
fn courtyard_area(c: &Component, rings: &[Vec<Point>]) -> Geo {
    let area: Vec<f64> = rings.iter().map(|r| coppercraft_geom::ring_area(r).abs()).collect();
    let holes: Vec<bool> = rings.iter().enumerate().map(|(i, r)| {
        let depth = rings.iter().enumerate().filter(|&(j, o)| j != i && area[j] > area[i] && r.iter().all(|p| coppercraft_geom::ring_contains(o, *p))).count();
        depth % 2 == 1
    }).collect();
    let offset: Vec<Vec<Point>> = rings.iter().zip(&holes).map(|(r, &hole)| inset(r, hole)).collect();
    let merged = coppercraft_pour::fill_rings(&offset);
    let world = merged.into_iter().map(|r| r.into_iter().map(|p| c.placement.apply(p)).collect()).collect();
    Geo::polygon(world)
}

/// A component's courtyard in world coordinates, shrunk by 1 um so touching courtyards do not
/// count as overlapping: the bounding box of its courtyard lines, or of its pads plus 0.25 mm
/// when it has none.
pub(crate) fn courtyard(c: &Component) -> Option<Vec<Point>> {
    let mut r = Rect::EMPTY;
    for i in &c.footprint.items {
        match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } if layer.is_courtyard() => {
                r.add(*a);
                r.add(*b);
            }
            pcb::Kind::Arc { layer, arc, .. } if layer.is_courtyard() => r = r.union(arc.bbox()),
            pcb::Kind::Region { layer, polygon, .. } if layer.is_courtyard() => polygon.outline.iter().for_each(|p| r.add(*p)),
            _ => {}
        }
    }
    if r.is_empty() {
        for i in &c.footprint.items {
            if let pcb::Kind::Pad(p) = &i.kind {
                let (hw, hh) = (p.size.x / 2, p.size.y / 2);
                for q in [pt(-hw, -hh), pt(hw, -hh), pt(hw, hh), pt(-hw, hh)] {
                    r.add(q.rotated(p.angle) + p.at);
                }
            }
        }
        if r.is_empty() {
            return None;
        }
        r = r.inflate(mm(0.25));
    }
    let r = r.inflate(-1000);
    Some([r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].into_iter().map(|p| c.placement.apply(p)).collect())
}

/// A component's courtyards as they are drawn, with the side of the board each is on, in world
/// coordinates and shrunk by 1 um.
fn drawn_courtyards(c: &Component) -> Vec<(usize, Geo)> {
    [Layer::COURTYARD, Layer::BOTTOM_COURTYARD].into_iter().enumerate().filter_map(|(side, on)| {
        let (mut edges, mut rings) = (vec![], vec![]);
        for i in &c.footprint.items {
            match &i.kind {
                pcb::Kind::Track { layer, a, b, .. } if *layer == on => edges.push(Edge::Line { a: *a, b: *b }),
                pcb::Kind::Arc { layer, arc, .. } if *layer == on => edges.push(Edge::Arc { arc: *arc }),
                pcb::Kind::Region { layer, polygon, .. } if *layer == on => {
                    if polygon.outline.len() >= 3 {
                        rings.push(polygon.outline.clone());
                    }
                    rings.extend(polygon.holes.iter().filter(|h| h.len() >= 3).cloned());
                }
                _ => {}
            }
        }
        rings.extend(coppercraft_pour::loops(&edges, ARC_TOLERANCE));
        (!rings.is_empty()).then(|| (side ^ usize::from(c.placement.mirror), courtyard_area(c, &rings)))
    }).collect()
}

/// A keepout: the copper layers it covers, the footprint it belongs to, the net it is on and the
/// kinds of object it keeps out, when not all.
struct Zone<'a> {
    layers: Vec<usize>,
    geos: Vec<Geo>,
    /// What the Clearance rules see of a line on the KeepOut layer, which copper keeps its
    /// distance from. A region has none: copper may meet its edge.
    line: Option<Info>,
    key: ItemRef,
    part: Option<String>,
    net: Option<&'a str>,
    only: Option<&'a [KeptOut]>,
}

/// A keepout region's rings with every edge moved in by the 1 um that still counts as meeting it:
/// the outline shrinks and its holes grow, so copper that only meets either edge stays outside.
fn inset_area(area: &Polygon) -> Vec<Vec<Point>> {
    let holes = area.holes.iter().map(|h| inset(h, true));
    std::iter::once(inset(&area.outline, false)).chain(holes).collect()
}

/// `ring` with every edge moved in by the 1 um that still counts as meeting it, or out when `grow`.
fn inset(ring: &[Point], grow: bool) -> Vec<Point> {
    const EDGE: f64 = 1_000.0;
    let mut ring = ring.to_vec();
    ring.dedup();
    while ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    let n = ring.len();
    let area: f64 = (0..n).map(|i| (ring[i], ring[(i + 1) % n])).map(|(a, b)| a.x as f64 * b.y as f64 - b.x as f64 * a.y as f64).sum();
    // The unit normal of the edge from `a` to `b`, pointing into the ring.
    let normal = |a: Point, b: Point| {
        let len = a.distance(b) * area.signum();
        ((a.y - b.y) as f64 / len, (b.x - a.x) as f64 / len)
    };
    (0..n).map(|i| {
        let (u, v) = (normal(ring[(i + n - 1) % n], ring[i]), normal(ring[i], ring[(i + 1) % n]));
        // Both edges move by EDGE where the corner moves by this; a needle's tip moves less.
        let k = EDGE / (1.0 + u.0 * v.0 + u.1 * v.1).max(0.25);
        let s = if grow { -1.0 } else { 1.0 };
        pt(ring[i].x + ((u.0 + v.0) * k * s).round() as i64, ring[i].y + ((u.1 + v.1) * k * s).round() as i64)
    }).collect()
}

/// A rounded rectangle board outline about `[x0, x1]` by `[y0, y1]` with corners of radius `r`,
/// counter-clockwise, in tests.
#[cfg(test)]
pub(crate) fn rounded_rect_outline(x0: Coord, y0: Coord, x1: Coord, y1: Coord, r: Coord) -> Vec<Edge> {
    let arc = |cx, cy, start| coppercraft_geom::Arc { centre: pt(cx, cy), radius: r, start, sweep: 90.0 };
    let arcs = [arc(x1 - r, y0 + r, 270.0), arc(x1 - r, y1 - r, 0.0), arc(x0 + r, y1 - r, 90.0), arc(x0 + r, y0 + r, 180.0)];
    let mut out = Vec::with_capacity(8);
    for i in 0..4 {
        let (prev, now) = (arcs[(i + 3) % 4], arcs[i]);
        out.push(Edge::Line { a: prev.end_point(), b: now.start_point() });
        out.push(Edge::Arc { arc: now });
    }
    out
}

/// The same rounded rectangle as a body's hull, its arcs flattened to `err` nm, in tests.
#[cfg(test)]
pub(crate) fn rounded_rect_hull(x0: Coord, y0: Coord, x1: Coord, y1: Coord, r: Coord, err: Coord) -> Vec<Point> {
    let mut out = vec![];
    for e in rounded_rect_outline(x0, y0, x1, y1, r) {
        match e {
            Edge::Line { a, .. } => out.push(a),
            Edge::Arc { arc } => {
                let pts = arc.flatten(err);
                out.extend(&pts[..pts.len().saturating_sub(1)]);
            }
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    static YARD_PAIRS: std::cell::Cell<usize> = std::cell::Cell::new(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(name: &str, at: Point) -> Item {
        let pad = Pad { name: name.into(), at, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None };
        Item { id: Id(1), origin: None, net: None, kind: pcb::Kind::Pad(pad) }
    }

    fn part(designator: &str, at: Point, items: Vec<Item>) -> Component {
        let footprint = Footprint { name: "X".into(), description: String::new(), items, bodies: vec![] };
        Component { part: Default::default(), id: Id(0), origin: None, designator: designator.into(), placement: coppercraft_model::geom::BoardPlacement { at, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }
    }

    fn square(c: Point, half: Coord) -> Vec<Point> {
        vec![c + pt(-half, -half), c + pt(half, -half), c + pt(half, half), c + pt(-half, half)]
    }

    fn kinds(b: &Board) -> Vec<Kind> {
        check(b).into_iter().map(|v| v.kind).collect()
    }

    #[test]
    fn copper_in_a_keepout_is_flagged() {
        let mut b = Board::default();
        let polygon = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(2.0)), holes: vec![] };
        b.items.push(Item { id: Id(5), origin: None, net: None, kind: pcb::Kind::Region { layer: Layer::KeepOut, polygon, kind: RegionKind::KeepOut } }.into());
        b.components.push(part("R1", pt(mm(1.0), 0), vec![pad("1", pt(0, 0))]).into());
        assert_eq!(kinds(&b), vec![Kind::KeepOut]);
        b.components[0].placement.at = pt(mm(5.0), 0);
        assert!(kinds(&b).is_empty());
        // Copper up to the edge is outside; a little further in is not.
        let fill = |x: Coord| pcb::Kind::Fill { layer: Layer::Copper(0), a: pt(x, 0), b: pt(mm(4.0), mm(1.0)), angle: 0.0 };
        b.components.clear();
        b.nets.push(coppercraft_model::pcb::Net { name: "GND".into() });
        b.items.push(Item { id: Id(6), origin: None, net: Some(NetId(0)), kind: fill(mm(2.0) - 1) }.into());
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        b.items[1].kind = fill(mm(1.99));
        assert_eq!(kinds(&b), vec![Kind::KeepOut]);
        // A keepout on GND lets GND in, and nothing else.
        b.items[0].net = Some(NetId(0));
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        let mut mount = pad("1", pt(mm(1.0), 0));
        let pcb::Kind::Pad(p) = &mut mount.kind else { unreachable!() };
        (p.net, p.layer) = (Some(NetId(0)), Layer::MultiLayer);
        p.hole = Some(pcb::Hole { diameter: p.size.x, slot: None, plated: false });
        b.items.push(mount.into());
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        b.items.pop();
        b.items[1].net = None;
        assert_eq!(kinds(&b), vec![Kind::NoNet, Kind::KeepOut]);
    }

    #[test]
    fn copper_in_a_keepout_hole_is_not_flagged() {
        let mut b = Board::default();
        let polygon = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(3.0)), holes: vec![square(pt(0, 0), mm(1.0))] };
        b.items.push(Item { id: Id(5), origin: None, net: None, kind: pcb::Kind::Region { layer: Layer::Copper(0), polygon, kind: RegionKind::KeepOut } }.into());
        let fill = |x: Coord| pcb::Kind::Fill { layer: Layer::Copper(0), a: pt(x, 0), b: pt(x + mm(0.5), mm(0.5)), angle: 0.0 };
        b.items.push(Item { id: Id(6), origin: None, net: Some(NetId(0)), kind: fill(0) }.into());
        b.nets.push(coppercraft_model::pcb::Net { name: "A".into() });
        assert!(kinds(&b).is_empty(), "inside the hole: {:?}", check(&b));
        b.items[1].kind = fill(mm(2.0));
        assert_eq!(kinds(&b), vec![Kind::KeepOut], "inside the keepout ring");
    }

    #[test]
    fn copper_keeps_its_clearance_from_lines_on_the_keepout_layer() {
        let mut b = Board::default();
        b.nets = ["A", "GND"].map(|n| pcb::Net { name: n.into() }).into();
        let mut r = Rule::new(RuleKind::Clearance, "Gap", 1);
        r.set("GAP", "0.2mm");
        b.rules.push(r);
        let at = |x: f64, y: f64| pt(mm(x), mm(y));
        let mut add = |id, net, kind| b.items.push(Item { id: Id(id), origin: None, net, kind }.into());
        // Its edge is at y = 0.5.
        add(1, None, pcb::Kind::Track { layer: Layer::KeepOut, a: at(-9.0, 0.0), b: at(9.0, 0.0), width: mm(1.0) });
        // Copper edges 0.1 and 0.2 mm away, on two layers, and one across the line.
        add(2, Some(NetId(0)), pcb::Kind::Track { layer: Layer::Copper(0), a: at(-8.0, 0.7), b: at(-6.0, 0.7), width: mm(0.2) });
        add(3, Some(NetId(0)), pcb::Kind::Track { layer: Layer::Copper(1), a: at(-8.0, 0.8), b: at(-6.0, 0.8), width: mm(0.2) });
        add(4, Some(NetId(0)), pcb::Kind::Track { layer: Layer::Copper(1), a: at(5.0, -2.0), b: at(5.0, 2.0), width: mm(0.2) });
        let area = |x: f64, y: f64| coppercraft_geom::Polygon::new(vec![at(x, y), at(x + 2.0, y), at(x + 2.0, y + 1.0), at(x, y + 1.0)]);
        // A pour is as near as its nearest piece.
        let pour = pcb::Pour { name: "GND".into(), layer: Layer::Copper(0), net: Some(NetId(1)), outline: area(-3.0, 0.55).outline, order: 0, remove_islands: true, settings: Default::default(), fill: vec![area(-3.0, 0.65), area(0.0, 0.55)].into(), poured: 0 };
        add(5, None, pcb::Kind::Pour(pour));
        let found = |b: &Board| check(b).into_iter().filter(|v| v.kind == Kind::KeepOut).map(|v| (v.items[1].clone(), v.message)).collect::<Vec<_>>();
        let ids = |b: &Board| {
            let mut ids: Vec<u64> = found(b).iter().map(|(i, _)| if let ItemRef::Item(id) = i { id.0 } else { 0 }).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(ids(&b), [2, 4, 5], "{:?}", found(&b));
        let said = |id: u64| found(&b).into_iter().find(|(i, _)| *i == ItemRef::Item(Id(id))).unwrap().1;
        assert!(said(2).contains("is 0.100 mm from keepout") && said(2).contains("Gap"), "{}", said(2));
        assert!(said(4).contains("is inside keepout"), "{}", said(4));
        assert!(said(5).contains("is 0.050 mm from keepout") && said(5).contains("pcb.pour.repour"), "{}", said(5));
        // The line may cross an internal plane, and copper that a rule gives no gap to it.
        let mut other = b.clone();
        let row = |layer| pcb::StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind: if matches!(layer, Layer::Plane(_)) { pcb::StackKind::Plane } else { pcb::StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        other.stack.layers = [Layer::Copper(0), Layer::Plane(0), Layer::Copper(2)].map(row).into();
        let pcb::Kind::Pour(p) = &mut other.items[4].kind else { unreachable!() };
        p.layer = Layer::Plane(0);
        assert!(!ids(&other).contains(&5), "{:?}", found(&other));
        let mut other = b.clone();
        let mut r = Rule::new(RuleKind::Clearance, "Over keepouts", 0);
        r.set_scope1("IsKeepOut");
        r.set("GAP", "0mm");
        other.rules.push(r);
        assert!(ids(&other).is_empty(), "{:?}", found(&other));
        // A keepout for vias, or on the copper's own net, lets these in.
        b.keepout_kinds = vec![KeepOutKinds { id: Id(1), kinds: vec![KeptOut::Via], owner: KeepOutOwner::Board }];
        assert!(ids(&b).is_empty());
        b.keepout_kinds.clear();
        b.items[0].net = Some(NetId(0));
        assert_eq!(ids(&b), [5]);
        // The line may belong to a part, whose own pads may touch it, and may be an arc or a fill.
        let arc = coppercraft_geom::Arc { centre: at(0.0, 0.0), radius: mm(2.0), start: 0.0, sweep: 360.0 };
        for kind in [pcb::Kind::Arc { layer: Layer::KeepOut, arc, width: mm(0.1) }, pcb::Kind::Fill { layer: Layer::KeepOut, a: at(1.8, -0.5), b: at(2.2, 0.5), angle: 0.0 }] {
            let mut b = Board::default();
            let line = Item { id: Id(9), origin: None, net: None, kind };
            b.components.push(part("J1", pt(0, 0), vec![line, pad("1", at(2.0, 0.0))]).into());
            assert!(found(&b).is_empty(), "{:?}", found(&b));
            b.components.push(part("R1", at(2.6, 0.0), vec![pad("1", pt(0, 0))]).into());
            assert_eq!(found(&b).len(), 1, "{:?}", found(&b));
        }
    }

    #[test]
    fn any_shape_on_the_keepout_layer_keeps_copper_out() {
        let at = |x: f64, y: f64| pt(mm(x), mm(y));
        let area = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(2.0)), holes: vec![square(pt(0, 0), mm(1.0))] };
        let pour = pcb::Pour { name: "K".into(), layer: Layer::KeepOut, net: None, outline: area.outline.clone(), order: 0, remove_islands: true, settings: Default::default(), fill: vec![area.clone()].into(), poured: 0 };
        let region = |kind| pcb::Kind::Region { layer: Layer::KeepOut, polygon: area.clone(), kind };
        for kind in [region(RegionKind::Copper), region(RegionKind::Cutout), pcb::Kind::Pour(pour)] {
            let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
            let mut r = Rule::new(RuleKind::Clearance, "Gap", 1);
            r.set("GAP", "0.2mm");
            b.rules.push(r);
            b.items.push(Item { id: Id(1), origin: None, net: None, kind }.into());
            // Through the shape, 0.1 mm from it, 0.3 mm from it, and in its hole.
            for (id, x) in [(2, 1.5), (3, 2.2), (4, 2.4), (5, 0.0)] {
                b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: Layer::Copper(1), a: at(x, -0.5), b: at(x, 0.5), width: mm(0.2) } }.into());
            }
            let found: Vec<ItemRef> = check(&b).into_iter().filter(|v| v.kind == Kind::KeepOut).map(|v| v.items[1].clone()).collect();
            assert_eq!(found, [2, 3].map(|i| ItemRef::Item(Id(i))), "{:?}", b.items[0].kind);
        }
    }

    #[test]
    fn a_keepout_for_some_kinds_of_object_lets_the_others_in() {
        let mut b = Board::default();
        let polygon = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(9.0)), holes: vec![] };
        let mut add = |id, kind| b.items.push(Item { id: Id(id), origin: None, net: None, kind }.into());
        add(5, pcb::Kind::Region { layer: Layer::Copper(0), polygon, kind: RegionKind::KeepOut });
        let (top, at) = (Layer::Copper(0), |x: f64| pt(mm(x), 0));
        add(1, pcb::Kind::Via(Via { at: at(-6.0), diameter: mm(0.6), hole: mm(0.3), from: top, to: Layer::Copper(1), mask: Default::default() }));
        add(2, pcb::Kind::Track { layer: top, a: at(-4.0), b: at(-3.0), width: mm(0.2) });
        add(3, pcb::Kind::Arc { layer: top, arc: coppercraft_geom::Arc { centre: at(-1.5), radius: mm(0.5), start: 0.0, sweep: 90.0 }, width: mm(0.2) });
        add(4, pcb::Kind::Fill { layer: top, a: at(0.0), b: pt(mm(1.0), mm(1.0)), angle: 0.0 });
        let (smd, mut through) = (pad("1", at(3.0)), pad("2", at(6.0)));
        let pcb::Kind::Pad(p) = &mut through.kind else { unreachable!() };
        (p.layer, p.hole) = (Layer::MultiLayer, Some(pcb::Hole { diameter: mm(0.5), slot: None, plated: true }));
        for (id, i) in [(6, smd), (7, through)] {
            add(id, i.kind);
        }
        let inside = |b: &Board| {
            let mut ids: Vec<u64> = check(b).iter().filter(|v| v.kind == Kind::KeepOut).map(|v| match v.items[1] { ItemRef::Item(id) => id.0, _ => 0 }).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(inside(&b), [1, 2, 3, 4, 6, 7]);
        for (kind, ids) in [(KeptOut::Via, &[1][..]), (KeptOut::Track, &[2, 3]), (KeptOut::Copper, &[4]), (KeptOut::SmdPad, &[6]), (KeptOut::ThroughPad, &[7])] {
            b.keepout_kinds = vec![KeepOutKinds { id: Id(5), kinds: vec![kind], owner: KeepOutOwner::Board }];
            assert_eq!(inside(&b), ids, "{kind:?}");
        }
        // What another keepout keeps out changes nothing here.
        b.keepout_kinds[0].id = Id(99);
        assert_eq!(inside(&b).len(), 6);
        // A part's keepout can have the id of a board keepout, and another part's too: each has its own.
        let polygon = coppercraft_geom::Polygon { outline: square(at(30.0), mm(2.0)), holes: vec![] };
        b.components.push(part("U1", pt(0, 0), vec![Item { id: Id(5), origin: None, net: None, kind: pcb::Kind::Region { layer: top, polygon, kind: RegionKind::KeepOut } }]).into());
        b.items.push(Item { id: Id(8), origin: None, net: None, kind: pcb::Kind::Track { layer: top, a: at(30.0), b: at(30.5), width: mm(0.2) } }.into());
        b.keepout_kinds = vec![KeepOutKinds { id: Id(5), kinds: vec![KeptOut::Via], owner: KeepOutOwner::Board }];
        assert_eq!(inside(&b), [1, 8]);
        let polygon = coppercraft_geom::Polygon { outline: square(at(50.0), mm(2.0)), holes: vec![] };
        b.components.push(part("U2", pt(0, 0), vec![Item { id: Id(5), origin: None, net: None, kind: pcb::Kind::Region { layer: top, polygon, kind: RegionKind::KeepOut } }]).into());
        b.items.push(Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Track { layer: top, a: at(50.0), b: at(50.5), width: mm(0.2) } }.into());
        for (k, id) in [20, 21].into_iter().enumerate() {
            let mut c = (*b.components[k]).clone();
            c.id = Id(id);
            b.components[k] = c.into();
        }
        let entry = |owner, kind| KeepOutKinds { id: Id(5), kinds: vec![kind], owner };
        b.keepout_kinds = vec![entry(KeepOutOwner::Component(Id(20)), KeptOut::Via), entry(KeepOutOwner::Component(Id(21)), KeptOut::Track)];
        assert_eq!(inside(&b), [1, 2, 3, 4, 6, 7, 9], "the board's keeps everything out, U1's vias and U2's tracks");
    }

    #[test]
    fn a_pad_with_no_copper_round_its_hole_may_stand_in_a_keepout() {
        let mut b = Board::default();
        let polygon = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(3.0)), holes: vec![] };
        b.items.push(Item { id: Id(5), origin: None, net: None, kind: pcb::Kind::Region { layer: Layer::KeepOut, polygon, kind: RegionKind::KeepOut } }.into());
        let mount = |hole: Coord| {
            let mut i = pad("1", pt(0, 0));
            let pcb::Kind::Pad(p) = &mut i.kind else { unreachable!() };
            p.layer = Layer::MultiLayer;
            p.hole = Some(pcb::Hole { diameter: hole, slot: None, plated: false });
            let ring = p.size.x > hole;
            (i, ring)
        };
        let in_keepout = |b: &Board| check(b).iter().any(|v| v.kind == Kind::KeepOut);
        for hole in [mm(0.3), mm(20.0)] {
            let (i, ring) = mount(hole);
            b.components = vec![part("H1", pt(0, 0), vec![i]).into()];
            assert_eq!(in_keepout(&b), ring, "hole of {hole}");
        }
    }

    #[test]
    fn a_negative_component_clearance_switches_the_check_off_for_its_parts() {
        let at = |x: f64| pt(mm(x), 0);
        let mut b = Board { components: ["U1", "U2", "U3"].iter().zip([0.0, 0.5, 1.0]).map(|(d, x)| part(d, at(x), vec![pad("1", pt(0, 0))]).into()).collect(), ..Default::default() };
        let mut r = Rule::new(RuleKind::ComponentClearance, "Pair", 1);
        r.set("GAP", "-1mm");
        r.set("SCOPE1EXPRESSION", "InComponent('U1')");
        r.set("SCOPE2EXPRESSION", "InComponent('U2')");
        b.rules.push(r);
        let pairs: Vec<String> = check(&b).iter().filter(|v| v.kind == Kind::ComponentClearance).map(|v| v.message.clone()).collect();
        assert!(!pairs.is_empty() && pairs.iter().all(|m| m.contains("U3")), "{pairs:?}");
    }

    #[test]
    fn overlapping_courtyards_are_flagged_but_touching_ones_are_not() {
        let yard = |c: Point| -> Vec<Item> {
            let s = square(c, mm(1.0));
            (0..4).map(|i| Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::COURTYARD, a: s[i], b: s[(i + 1) % 4], width: 50_000 } }).collect()
        };
        let mut b = Board { components: vec![part("U1", pt(0, 0), yard(pt(0, 0))), part("U2", pt(mm(1.5), 0), yard(pt(0, 0)))].into_iter().map(Into::into).collect(), ..Default::default() };
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance]);
        // Touching courtyards are closer than Altium's default 10 mil Component Clearance.
        b.components[1].placement.at = pt(mm(2.0), 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance]);
        b.components[1].placement.at = pt(mm(2.3), 0);
        assert!(kinds(&b).is_empty());
        // Bottom-side parts do not collide with top-side ones.
        b.components[1].placement = coppercraft_model::geom::BoardPlacement { at: pt(mm(1.0), 0), rotation: 180.0, mirror: true };
        assert!(kinds(&b).is_empty());
    }

    /// Courtyard lines through every point, closed or open at the last end.
    fn tracks(points: &[Point], close: bool) -> Vec<Item> {
        let n = if close { points.len() } else { points.len() - 1 };
        (0..n).map(|i| Item {
            id: Id(9), origin: None, net: None,
            kind: pcb::Kind::Track { layer: Layer::COURTYARD, a: points[i], b: points[(i + 1) % points.len()], width: 50_000 },
        }).collect()
    }

    fn small() -> Vec<Item> {
        tracks(&square(pt(0, 0), mm(0.5)), true)
    }

    fn with_gap(b: &mut Board, gap: &str) {
        let mut r = Rule::new(RuleKind::ComponentClearance, "Parts", 1);
        r.set("GAP", gap);
        b.rules.push(r);
    }

    #[test]
    fn courtyards_use_their_closed_loops_and_holes() {
        let mut two = tracks(&square(pt(mm(-2.0), 0), mm(1.0)), true);
        two.extend(tracks(&square(pt(mm(2.0), 0), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), two.clone()), part("U2", pt(0, 0), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "in the gap: {:?}", check(&b));
        // One loop of U2 far away and one inside U1's loop still overlaps it.
        let mut inside = b.clone();
        let mut u2 = tracks(&square(pt(mm(10.0), 0), mm(0.5)), true);
        u2.extend(tracks(&square(pt(mm(-2.0), 0), mm(0.5)), true));
        inside.components[1] = part("U2", pt(0, 0), u2).into();
        assert_eq!(kinds(&inside), vec![Kind::ComponentClearance]);
        b.components[1].placement.at = pt(mm(-0.5), 0);
        assert!(kinds(&b).is_empty(), "touching a loop: {:?}", check(&b));
        b.components[1].placement.at = pt(mm(-0.5) - 2000, 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "2 um into a loop: {:?}", check(&b));
        // A ring: a part in the hole is clear, one crossing the ring is not.
        let mut ring = tracks(&square(pt(0, 0), mm(3.0)), true);
        ring.extend(tracks(&square(pt(0, 0), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), ring), part("U2", pt(0, 0), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "in the hole: {:?}", check(&b));
        b.components[1].placement.at = pt(mm(3.0), 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "crossing the ring: {:?}", check(&b));
        // An open outline is boxed.
        let open = tracks(&[pt(mm(-2.0), mm(-2.0)), pt(mm(2.0), mm(-2.0)), pt(mm(2.0), mm(2.0))], false);
        let mut b = Board { components: vec![part("U1", pt(0, 0), open), part("U2", pt(mm(-1.5), mm(1.5)), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "open outline box: {:?}", check(&b));
    }

    #[test]
    fn courtyards_follow_rotation_and_the_bottom_side() {
        let mut two = tracks(&square(pt(mm(-2.0), 0), mm(1.0)), true);
        two.extend(tracks(&square(pt(mm(2.0), 0), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), two), part("U2", pt(mm(2.0), 0), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        b.components[0].placement.rotation = 90.0;
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "in the turned gap: {:?}", check(&b));
        b.components[1].placement.at = pt(0, mm(2.0));
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "in a turned loop: {:?}", check(&b));
        // A bottom part's courtyard is mirrored, and only meets other bottom parts.
        let mut yard = tracks(&square(pt(0, mm(-3.0)), mm(1.0)), true);
        yard.extend(tracks(&square(pt(0, mm(1.0)), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), yard), part("U2", pt(0, mm(1.0)), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        b.components[0].placement.mirror = true;
        b.components[1].placement.mirror = true;
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "in the mirrored gap: {:?}", check(&b));
        b.components[1].placement.at = pt(0, mm(0.5));
        assert!(kinds(&b).is_empty(), "touching a mirrored loop: {:?}", check(&b));
        b.components[1].placement.at = pt(0, mm(0.5) - 2000);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "2 um into a mirrored loop: {:?}", check(&b));
        b.components[1].placement.mirror = false;
        assert!(kinds(&b).is_empty(), "opposite side: {:?}", check(&b));
    }

    #[test]
    fn courtyard_loops_touch_but_do_not_overlap() {
        let square_part = |d: &str, a: Point, rotation: f64| {
            let mut c = part(d, a, tracks(&square(pt(0, 0), mm(1.0)), true));
            c.placement.rotation = rotation;
            c
        };
        let mut b = Board { components: vec![square_part("U1", pt(0, 0), 0.0), square_part("U2", pt(mm(2.0), 0), 0.0)].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "touching squares: {:?}", check(&b));
        b.components[1].placement.at = pt(mm(2.0) - 2000, 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "2 um deep: {:?}", check(&b));
        // Two squares turned 45 degrees that meet along a slanted edge are fine; a little deeper is not.
        let c = 1_414_214;
        let mut b = Board { components: vec![square_part("U1", pt(0, 0), 45.0), square_part("U2", pt(c, c), 45.0)].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "touching at a slant: {:?}", check(&b));
        b.components[1].placement.at = pt(c - 2000, c - 2000);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "2 um deep at a slant: {:?}", check(&b));
        // A part exactly filling a hole touches it and is clear.
        let mut ring = tracks(&square(pt(0, 0), mm(3.0)), true);
        ring.extend(tracks(&square(pt(0, 0), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), ring), part("U2", pt(0, 0), tracks(&square(pt(0, 0), mm(1.0)), true))].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert!(kinds(&b).is_empty(), "filling the hole: {:?}", check(&b));
        b.components[1].placement.at = pt(5000, 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "pushing out of the hole: {:?}", check(&b));
    }

    #[test]
    fn courtyard_loops_merge_and_fall_back() {
        // Leftover open lines make the whole courtyard fall back to its box.
        let mut mark = tracks(&square(pt(0, 0), mm(0.1)), true);
        let open = tracks(&[pt(mm(-2.0), mm(-2.0)), pt(mm(2.0), mm(-2.0)), pt(mm(2.0), mm(2.0)), pt(mm(-2.0), mm(2.0))], false);
        mark.extend(open);
        let mut b = Board { components: vec![part("U1", pt(0, 0), mark), part("U2", pt(mm(1.6), 0), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "open outline box: {:?}", check(&b));
        // The same outline drawn twice, reversed and from another corner, is still one outline.
        let s = square(pt(0, 0), mm(2.0));
        let mut twice = tracks(&s, true);
        let mut rev = s;
        rev.reverse();
        twice.extend(tracks(&rev, true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), twice), part("U2", pt(0, 0), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "doubled outline: {:?}", check(&b));
        // Two loops that partly overlap are one area, not a hole where they overlap.
        let mut overlap = tracks(&square(pt(mm(-0.5), 0), mm(1.0)), true);
        overlap.extend(tracks(&square(pt(mm(0.5), 0), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), overlap), part("U2", pt(0, 0), tracks(&square(pt(0, 0), mm(0.25)), true))].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0mm");
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "overlapping loops: {:?}", check(&b));
    }

    #[test]
    fn a_gap_rule_measures_plain_box_courtyards_as_before() {
        let yard = || tracks(&square(pt(0, 0), mm(1.0)), true);
        let mut b = Board { components: vec![part("U1", pt(0, 0), yard()), part("U2", pt(mm(2.0) + 195_000, 0), yard())].into_iter().map(Into::into).collect(), ..Default::default() };
        with_gap(&mut b, "0.2mm");
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::ComponentClearance]);
        assert!(v[0].message.contains("courtyards are 0.197 mm apart"), "{}", v[0].message);
        b.components[1].placement.at = pt(mm(2.0) + 197_000, 0);
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
    }

    #[test]
    fn arc_and_region_courtyards_count_when_bodies_are_checked() {
        let arc = Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Arc { layer: Layer::COURTYARD, arc: coppercraft_geom::Arc { centre: pt(0, 0), radius: mm(1.0), start: 0.0, sweep: 360.0 }, width: 50_000 } };
        let mut b = Board::default();
        b.components.push(part("U1", pt(0, 0), vec![arc.clone()]).into());
        b.components.push(part("U2", pt(mm(1.5), 0), vec![arc]).into());
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance]);
        let polygon = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(1.0)), holes: vec![] };
        let region = |d: &str, at: Point| part(d, at, vec![Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Region { layer: Layer::COURTYARD, polygon: polygon.clone(), kind: RegionKind::Copper } }]);
        let mut b = Board::default();
        b.components.push(region("U1", pt(0, 0)).into());
        b.components.push(region("U2", pt(mm(1.5), 0)).into());
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance]);
        let o = square(pt(0, 0), mm(10.0));
        b.outline = (0..4).map(|i| Edge::Line { a: o[i], b: o[(i + 1) % 4] }).collect();
        b.components.truncate(1);
        b.components[0].placement.at = pt(mm(9.5), 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentOffBoard]);
    }

    /// Rules with `CHECKBODIES=FALSE` compare what is drawn: a round courtyard is no square, and a
    /// part without one has none.
    #[test]
    fn drawn_courtyards_are_compared_as_drawn() {
        let circle = Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Arc { layer: Layer::COURTYARD, arc: coppercraft_geom::Arc { centre: pt(0, 0), radius: mm(1.0), start: 0.0, sweep: 360.0 }, width: 50_000 } };
        let mut b = Board::default();
        b.components.push(part("U1", pt(0, 0), vec![circle.clone()]).into());
        b.components.push(part("U2", pt(mm(1.5), mm(1.5)), vec![circle]).into());
        b.components.push(part("U3", pt(mm(0.9), mm(-0.9)), vec![pad("1", pt(0, 0))]).into());
        let mut r = Rule::new(RuleKind::ComponentClearance, "Drawn", 1);
        r.set("GAP", "0mm");
        r.set("CHECKBODIES", "FALSE");
        b.rules.push(r);
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        b.components[1].placement.at = pt(mm(1.4), mm(1.4));
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance]);
        b.components[1].placement.mirror = true;
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
    }

    #[test]
    fn courtyards_only_compare_nearby_parts() {
        let mut components: Vec<Component> = (0..64).map(|i| part(&format!("U{}", i + 1), pt(mm(10.0 * i as f64), 0), small())).collect();
        components.push(part("U65", pt(0, mm(10.0)), small()));
        components.push(part("U66", pt(mm(0.5), mm(10.0)), small()));
        let b = Board { components: components.into_iter().map(Into::into).collect(), ..Default::default() };
        super::YARD_PAIRS.with(|n| n.set(0));
        let v = check(&b);
        let overlaps: Vec<_> = v.into_iter().filter(|v| v.kind == Kind::ComponentClearance).collect();
        assert_eq!(overlaps.len(), 1, "{overlaps:?}");
        let checked = super::YARD_PAIRS.with(|n| n.get());
        assert!(checked > 0 && checked < 100, "checked {checked} pairs");
    }

    #[test]
    fn drawn_courtyards_merge_loops_and_keep_region_holes() {
        let drawn = || {
            let mut r = Rule::new(RuleKind::ComponentClearance, "Drawn", 1);
            r.set("GAP", "0mm");
            r.set("CHECKBODIES", "FALSE");
            r
        };
        // Two overlapping loops are one area, not a hole where they overlap.
        let mut overlap = tracks(&square(pt(mm(-0.5), 0), mm(1.0)), true);
        overlap.extend(tracks(&square(pt(mm(0.5), 0), mm(1.0)), true));
        let mut b = Board { components: vec![part("U1", pt(0, 0), overlap), part("U2", pt(0, 0), tracks(&square(pt(0, 0), mm(0.25)), true))].into_iter().map(Into::into).collect(), ..Default::default() };
        b.rules.push(drawn());
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "overlapping loops: {:?}", check(&b));
        // A region courtyard keeps its hole.
        let polygon = coppercraft_geom::Polygon { outline: square(pt(0, 0), mm(3.0)), holes: vec![square(pt(0, 0), mm(1.0))] };
        let region = |d: &str, at: Point| part(d, at, vec![Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Region { layer: Layer::COURTYARD, polygon: polygon.clone(), kind: RegionKind::Copper } }]);
        let mut b = Board { components: vec![region("U1", pt(0, 0)), part("U2", pt(0, 0), small())].into_iter().map(Into::into).collect(), ..Default::default() };
        b.rules.push(drawn());
        assert!(kinds(&b).is_empty(), "in the hole: {:?}", check(&b));
        b.components[1].placement.at = pt(mm(2.0), 0);
        assert_eq!(kinds(&b), vec![Kind::ComponentClearance], "in the ring: {:?}", check(&b));
    }

    #[test]
    fn a_courtyard_on_the_true_arc_is_not_overhanging_until_moved_out() {
        let mut b = Board { outline: rounded_rect_outline(0, 0, mm(40.0), mm(30.0), mm(3.5)), ..Default::default() };
        let centre = pt(mm(40.0) - mm(3.5), mm(30.0) - mm(3.5));
        let corner = coppercraft_geom::Point::polar(centre, mm(3.5), 46.875);
        let yard = || -> Vec<Item> {
            let s = square(pt(0, 0), mm(1.0));
            (0..4).map(|i| Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::COURTYARD, a: s[i], b: s[(i + 1) % 4], width: 50_000 } }).collect()
        };
        b.components.push(part("U1", corner - pt(999_000, 999_000), yard()).into());
        assert!(kinds(&b).is_empty(), "{:?}", check(&b));
        b.components[0].placement.at = b.components[0].placement.at + pt(0, mm(0.02));
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::ComponentOffBoard], "{v:?}");
        assert!(v[0].message.contains("U1 overhangs the board edge"), "{}", v[0].message);
    }

    #[test]
    fn parts_off_or_over_the_board_edge_are_flagged_unless_marked() {
        let yard = || -> Vec<Item> {
            let s = square(pt(0, 0), mm(1.0));
            (0..4).map(|i| Item { id: Id(9), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::COURTYARD, a: s[i], b: s[(i + 1) % 4], width: 50_000 } }).collect()
        };
        let o = square(pt(0, 0), mm(10.0));
        let outline = (0..4).map(|i| Edge::Line { a: o[i], b: o[(i + 1) % 4] }).collect();
        let mut b = Board { outline, components: vec![part("U1", pt(0, 0), yard())].into_iter().map(Into::into).collect(), ..Default::default() };
        assert!(kinds(&b).is_empty());
        // Touching the edge from inside is fine, poking 0.5 mm past it is not.
        b.components[0].placement.at = pt(mm(9.0), 0);
        assert!(kinds(&b).is_empty());
        b.components[0].placement.at = pt(mm(9.5), 0);
        let v = check(&b);
        assert_eq!(v.iter().map(|v| v.kind).collect::<Vec<_>>(), vec![Kind::ComponentOffBoard]);
        assert_eq!(v[0].kind.severity(), "warning", "Altium has no such rule, so it never blocks");
        assert!(v[0].message.contains("U1 overhangs the board edge"), "{}", v[0].message);
        b.components[0].placement.at = pt(mm(30.0), 0);
        assert!(check(&b)[0].message.contains("U1 is outside the board outline"));
        // An edge connector marks where the board edge goes and may overhang it.
        b.components[0].placement.at = pt(mm(9.5), 0);
        b.components[0].footprint.items.push(Item { id: Id(10), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::BOARD_EDGE, a: pt(mm(0.5), mm(-1.0)), b: pt(mm(0.5), mm(1.0)), width: 100_000 } });
        assert!(kinds(&b).is_empty());
    }

    #[test]
    fn silk_on_a_pad_is_flagged() {
        let silk = |y: Coord| Item { id: Id(2), origin: None, net: None, kind: pcb::Kind::Track { layer: Layer::TopOverlay, a: pt(mm(-2.0), y), b: pt(mm(2.0), y), width: mm(0.15) } };
        let mut b = Board::default();
        b.components.push(part("R1", pt(0, 0), vec![pad("1", pt(0, 0)), silk(mm(0.6))]).into());
        assert_eq!(kinds(&b), vec![Kind::SilkToSolderMask]);
        // A disabled rule of the kind turns the check off, and so does DRCCHECK=FALSE.
        let mut r = Rule::new(RuleKind::SilkToSolderMaskClearance, "Silk", 1);
        r.set_enabled(false);
        b.rules.push(r);
        assert!(kinds(&b).is_empty());
        b.rules[0].set_enabled(true);
        assert_eq!(kinds(&b), vec![Kind::SilkToSolderMask]);
        b.rules[0].set("DRCCHECK", "FALSE");
        assert!(kinds(&b).is_empty());
        b.rules.clear();
        b.components[0].footprint.items[1] = silk(mm(0.7));
        assert!(kinds(&b).is_empty());
    }
}
