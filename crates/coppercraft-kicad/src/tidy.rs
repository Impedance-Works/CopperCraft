//! What a board may hold that KiCad's design check calls broken, put right on the way out.

use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{Board, Edge, Item, Kind, Layer, Pad};
use std::collections::{HashMap, HashSet};

/// How close two ends are to be the same corner, and how short an edge is to be no edge.
const SAME: Coord = 1_000;

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= SAME && (a.y - b.y).abs() <= SAME
}

fn cell(p: Point, by: Coord) -> (Coord, Coord) {
    (p.x.div_euclid(by), p.y.div_euclid(by))
}

/// The two ends of a line or arc drawn on a courtyard layer; none for a full circle.
fn courtyard_ends(kind: &Kind) -> Option<(Layer, [Point; 2])> {
    let (layer, ends) = match kind {
        Kind::Track { layer, a, b, .. } => (*layer, [*a, *b]),
        Kind::Arc { layer, arc, .. } if !arc.is_circle() => (*layer, [arc.start_point(), arc.end_point()]),
        _ => return None,
    };
    matches!(layer, Layer::COURTYARD | Layer::BOTTOM_COURTYARD).then_some((layer, ends))
}

#[derive(Hash, PartialEq, Eq)]
enum CourtyardShape {
    Line(Layer, Point, Point, Coord),
    Circle(Layer, Point, Coord, Coord),
}

fn courtyard_shape(kind: &Kind) -> Option<CourtyardShape> {
    match kind {
        Kind::Track { layer, a, b, width } if layer.is_courtyard() => {
            let (a, b) = if (a.x, a.y) <= (b.x, b.y) { (*a, *b) } else { (*b, *a) };
            Some(CourtyardShape::Line(*layer, a, b, *width))
        }
        Kind::Arc { layer, arc, width } if layer.is_courtyard() && arc.is_circle() => Some(CourtyardShape::Circle(*layer, arc.centre, arc.radius, *width)),
        _ => None,
    }
}

/// The courtyard lines and circles beyond the first with the same geometry and stroke width on the
/// same layer. Front and back are apart, and shapes other than lines and full circles are left alone.
pub(crate) fn courtyard_duplicates(items: &[Item]) -> HashSet<usize> {
    let mut seen = HashSet::new();
    let mut out = HashSet::new();
    for (i, it) in items.iter().enumerate() {
        if let Some(shape) = courtyard_shape(&it.kind)
            && !seen.insert(shape)
        {
            out.insert(i);
        }
    }
    out
}

/// The lines and arcs (by index) on a courtyard layer that are no part of a closed loop, such as
/// a crosshair at the part's centre. KiCad calls a courtyard with any of them malformed.
pub(crate) fn open_courtyard(items: &[Item]) -> HashSet<usize> {
    let repeated = courtyard_duplicates(items);
    let mut left: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(i, _)| !repeated.contains(i))
        .filter_map(|(i, it)| courtyard_ends(&it.kind).map(|e| (i, e)))
        .collect();
    let mut open = HashSet::new();
    loop {
        // An end nothing else meets, or a line too short to be a side.
        let loose = |&(i, (layer, [a, b])): &(usize, (Layer, [Point; 2]))| {
            let met = |p: Point| left.iter().any(|&(k, (l, ends))| k != i && l == layer && ends.iter().any(|&e| near(e, p)));
            near(a, b) || !met(a) || !met(b)
        };
        let found: HashSet<usize> = left.iter().filter(|x| loose(x)).map(|x| x.0).collect();
        if found.is_empty() {
            return open;
        }
        left.retain(|x| !found.contains(&x.0));
        open.extend(found);
    }
}

/// The ends of the courtyard lines and arcs that [`open_courtyard`] keeps, each moved onto the
/// first end on the same layer within [`SAME`] of it, so KiCad sees the very same point where
/// they meet. An arc's ends come from its centre and angles and can miss the lines it was drawn
/// to by a few nanometres. Lines come first, so arcs move onto them.
pub(crate) fn courtyard_joins(items: &[Item], open: &HashSet<usize>) -> HashMap<usize, [Point; 2]> {
    let mut out = HashMap::new();
    let mut known = [Grid::new(SAME), Grid::new(SAME)];
    for arcs in [false, true] {
        for (i, it) in items.iter().enumerate() {
            if open.contains(&i) || matches!(&it.kind, Kind::Arc { .. }) != arcs {
                continue;
            }
            let Some((layer, [a, b])) = courtyard_ends(&it.kind) else { continue };
            let k = usize::from(layer == Layer::BOTTOM_COURTYARD);
            let ends = joined_ends(&mut known[k], [a, b]);
            if ends != [a, b] {
                out.insert(i, ends);
            }
        }
    }
    out
}

pub(crate) struct Joined {
    pub(crate) edge: Edge,
    pub(crate) ends: [Point; 2],
}

/// `edges` without the pieces too short to cut, their neighbours joined across the gap, and
/// duplicate pieces written once. Each piece keeps the two ends KiCad must see it join at.
pub(crate) fn joined_edges(edges: &[Edge]) -> Vec<Joined> {
    let ends = |e: &Edge| match e {
        Edge::Line { a, b } => [*a, *b],
        Edge::Arc { arc } => [arc.start_point(), arc.end_point()],
    };
    let tiny = |e: &&Edge| {
        let [a, b] = ends(e);
        near(a, b) && !matches!(e, Edge::Arc { arc } if arc.sweep.abs() > 180.0)
    };
    let gone: Vec<[Point; 2]> = edges.iter().filter(tiny).map(ends).collect();
    // Where a left-out piece's far end has moved to: the start of its run.
    let moved = |mut p: Point| {
        let mut seen = HashSet::new();
        while seen.insert((p.x, p.y)) {
            let Some(&[a, _]) = gone.iter().find(|[a, b]| *a != *b && near(*b, p)) else { break };
            if a == p {
                break;
            }
            p = a;
        }
        p
    };
    let mut kept: Vec<(Edge, [Point; 2])> = edges
        .iter()
        .filter(|e| !tiny(e))
        .map(|e| match e {
            Edge::Line { a, b } => {
                let ends = [moved(*a), moved(*b)];
                (Edge::Line { a: ends[0], b: ends[1] }, ends)
            }
            Edge::Arc { arc, .. } => {
                let ends = [moved(arc.start_point()), moved(arc.end_point())];
                (e.clone(), ends)
            }
        })
        .collect();
    // Some imported outlines walk out along an arc and immediately retrace
    // it before continuing along a straight cut. This spur encloses no area.
    // Require both adjacent lines and the same curve, not just opposing ends.
    let mut i = 0;
    while i + 3 < kept.len() {
        if let [
            (Edge::Line { b: before, .. }, _),
            (Edge::Arc { arc: out }, _),
            (Edge::Arc { arc: back }, _),
            (Edge::Line { a: after, .. }, after_ends),
        ] = &mut kept[i..i + 4]
            && !out.is_circle() && !back.is_circle()
            && out.sweep * back.sweep < 0.0
            && out.centre.distance(back.centre) <= ROUNDING as f64
            && (out.radius - back.radius).abs() <= ROUNDING
            && near(*before, out.start_point()) && near(*after, back.end_point())
            && near(*before, *after)
            && near(out.end_point(), back.start_point())
            && near(out.mid_point(), back.mid_point())
        {
            let at = *before;
            *after = at;
            after_ends[0] = at;
            kept.drain(i + 1..i + 3);
        }
        i += 1;
    }
    // Corners from the lines first: an arc's ends are worked out from its centre and angles, so
    // they move onto the corner it was drawn to, not the other way round.
    let mut corners = Grid::new(SAME);
    for (e, [a, b]) in &kept {
        if matches!(e, Edge::Line { .. }) {
            corners.join(*a, SAME);
            corners.join(*b, SAME);
        }
    }
    let mut out: Vec<Joined> = vec![];
    let mut seen = Seen::new();
    for (edge, [a, b]) in kept {
        let ends = match &edge {
            Edge::Line { .. } => joined_ends(&mut corners, [a, b]),
            Edge::Arc { arc } if arc.is_circle() => [a, b],
            Edge::Arc { .. } => joined_ends(&mut corners, [a, b]),
        };
        if !seen.has(&out, &edge, ends) {
            seen.add(out.len(), &edge, ends);
            out.push(Joined { edge, ends });
        }
    }
    out
}

fn same_edge(a: &Edge, [a0, a1]: [Point; 2], b: &Edge, [b0, b1]: [Point; 2]) -> bool {
    let ends = near(a0, b0) && near(a1, b1) || near(a0, b1) && near(a1, b0);
    match (a, b) {
        (Edge::Line { .. }, Edge::Line { .. }) => ends,
        (Edge::Arc { arc: x }, Edge::Arc { arc: y }) => match (x.is_circle(), y.is_circle()) {
            (true, true) => near(x.centre, y.centre) && (x.radius - y.radius).abs() <= SAME,
            (false, false) => {
                ends && near(x.centre, y.centre) && (x.radius - y.radius).abs() <= SAME
                    && near(x.mid_point(), y.mid_point())
            }
            _ => false,
        },
        _ => false,
    }
}

struct Seen {
    ends: HashMap<(Coord, Coord), Vec<usize>>,
    circles: HashMap<(Coord, Coord, Coord), Vec<usize>>,
}

impl Seen {
    fn new() -> Seen {
        Seen { ends: HashMap::new(), circles: HashMap::new() }
    }

    fn around(p: Point) -> impl Iterator<Item = (Coord, Coord)> {
        let (x, y) = cell(p, SAME);
        (-1..=1).flat_map(move |i| (-1..=1).map(move |j| (x + i, y + j)))
    }

    fn around_circle(centre: Point, radius: Coord) -> impl Iterator<Item = (Coord, Coord, Coord)> {
        let (x, y) = cell(centre, SAME);
        let r = radius.div_euclid(SAME);
        (-1..=1).flat_map(move |i| (-1..=1).flat_map(move |j| (-1..=1).map(move |k| (x + i, y + j, r + k))))
    }

    fn matches(out: &[Joined], i: usize, edge: &Edge, ends: [Point; 2]) -> bool {
        let o = &out[i];
        same_edge(edge, ends, &o.edge, o.ends)
    }

    fn by_ends(&self, out: &[Joined], edge: &Edge, ends: [Point; 2]) -> bool {
        ends.iter().any(|p| Self::around(*p).filter_map(|k| self.ends.get(&k)).flatten().any(|&i| Self::matches(out, i, edge, ends)))
    }

    fn by_circles(&self, out: &[Joined], edge: &Edge, centre: Point, radius: Coord, ends: [Point; 2]) -> bool {
        Self::around_circle(centre, radius).filter_map(|k| self.circles.get(&k)).flatten().any(|&i| Self::matches(out, i, edge, ends))
    }

    fn has(&self, out: &[Joined], edge: &Edge, ends: [Point; 2]) -> bool {
        match edge {
            Edge::Arc { arc } if arc.is_circle() => self.by_circles(out, edge, arc.centre, arc.radius, ends),
            Edge::Arc { .. } => self.by_ends(out, edge, ends),
            Edge::Line { .. } => self.by_ends(out, edge, ends),
        }
    }

    fn add(&mut self, i: usize, edge: &Edge, ends: [Point; 2]) {
        match edge {
            Edge::Arc { arc } if arc.is_circle() => {
                let (x, y) = cell(arc.centre, SAME);
                self.circles.entry((x, y, arc.radius.div_euclid(SAME))).or_default().push(i);
            }
            _ => {
                let (ka, kb) = (cell(ends[0], SAME), cell(ends[1], SAME));
                self.ends.entry(ka).or_default().push(i);
                if kb != ka {
                    self.ends.entry(kb).or_default().push(i);
                }
            }
        }
    }
}

fn joined_ends(corners: &mut Grid, [a, b]: [Point; 2]) -> [Point; 2] {
    if near(a, b) {
        return [a, b];
    }
    let ja = corners.join(a, SAME);
    let jb = corners.join(b, SAME);
    if ja == jb { [a, b] } else { [ja, jb] }
}

/// Whether `pad`'s paste margin takes the whole opening away, which KiCad wants said by leaving
/// the pad off the paste layer.
pub(crate) fn no_paste(pad: &Pad) -> bool {
    pad.expansion.paste.is_some_and(|m| m.saturating_mul(-2) >= pad.size.x.min(pad.size.y) && pad.size.x.min(pad.size.y) > 0)
}

/// How far a worked-out arc end may be from the point it was drawn to.
const ROUNDING: Coord = 100;

struct Grid {
    cell: Coord,
    at: HashMap<(Coord, Coord), Vec<Point>>,
}

impl Grid {
    fn new(cell: Coord) -> Grid {
        Grid { cell, at: HashMap::new() }
    }

    fn key(&self, p: Point) -> (Coord, Coord) {
        cell(p, self.cell)
    }

    fn add(&mut self, p: Point) {
        self.at.entry(self.key(p)).or_default().push(p);
    }

    /// The point already here within `by` of `p`, nearest first.
    fn find(&self, p: Point, by: Coord) -> Option<Point> {
        let close = |q: &Point| (p.x - q.x).abs() <= by && (p.y - q.y).abs() <= by;
        let (x, y) = self.key(p);
        (-1..=1)
            .flat_map(|i| (-1..=1).map(move |j| (x + i, y + j)))
            .filter_map(|c| self.at.get(&c))
            .flatten()
            .filter(|q| close(q))
            .min_by_key(|q| (q.x - p.x).abs() + (q.y - p.y).abs())
            .copied()
    }

    fn join(&mut self, p: Point, by: Coord) -> Point {
        self.find(p, by).unwrap_or_else(|| {
            self.add(p);
            p
        })
    }
}

/// The points a board's tracks, vias and pads are at, for arc ends to be moved onto: KiCad joins
/// an arc only where the ends are the very same point.
#[derive(Default)]
pub(crate) struct Corners(HashMap<(Coord, Coord), Vec<Point>>);

impl Corners {
    pub(crate) fn of(b: &Board) -> Corners {
        let mut out = Corners::default();
        for it in &b.items {
            match &it.kind {
                Kind::Track { a, b, .. } => [*a, *b].into_iter().for_each(|p| out.add(p)),
                Kind::Via(v) => out.add(v.at),
                Kind::Pad(p) => out.add(p.at),
                _ => {}
            }
        }
        for c in &b.components {
            let place = c.placement.xf();
            for it in &c.footprint.items {
                if let Kind::Pad(p) = &it.kind {
                    out.add(place.apply(p.at));
                }
            }
        }
        out
    }

    fn cell(p: Point) -> (Coord, Coord) {
        (p.x.div_euclid(ROUNDING), p.y.div_euclid(ROUNDING))
    }

    fn add(&mut self, p: Point) {
        self.0.entry(Corners::cell(p)).or_default().push(p);
    }

    /// The arc's two ends, each on a point within rounding of it where there is one. A later arc
    /// joins to these. An arc too short to tell its ends apart is left as it is.
    pub(crate) fn ends(&mut self, a: Point, b: Point) -> [Point; 2] {
        let close = |p: Point, q: Point, by: Coord| (p.x - q.x).abs() <= by && (p.y - q.y).abs() <= by;
        if close(a, b, 2 * ROUNDING) {
            return [a, b];
        }
        [a, b].map(|p| {
            let (x, y) = Corners::cell(p);
            let around = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, y + j)));
            // The nearest: the point itself where it is one already, not a neighbour's few nanometres off.
            let near = around.filter_map(|c| self.0.get(&c)).flatten().filter(|q| close(p, **q, ROUNDING));
            let found = near.min_by_key(|q| (q.x - p.x).abs() + (q.y - p.y).abs()).copied();
            found.unwrap_or_else(|| {
                self.add(p);
                p
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::layers::LayerMap;
    use crate::pcb::{BoardItems, Frame, edge_node, footprint_items};
    use crate::util::mm;
    use coppercraft_model::Id;
    use coppercraft_model::geom::{Arc, Placement, Point};
    use coppercraft_model::pcb::{Board, Edge, Expansion, Item, Kind, Layer, Pad, PadShape, RegionKind};
    use coppercraft_model::geom::Polygon;

    // Each of these is what a new file is tidied of. A save over KiCad's own files (`imported`)
    // writes what is there.

    fn at(x: i64, y: i64) -> Point {
        Point { x, y }
    }

    fn map(imported: bool) -> LayerMap {
        LayerMap { imported, ..LayerMap::new(&Board::default()) }
    }

    fn item(kind: Kind) -> Item {
        Item { id: Id::default(), net: None, origin: None, kind }
    }

    /// `kind` as a part's item.
    fn in_part(imported: bool, kind: Kind) -> String {
        in_part_items(imported, vec![kind])
    }

    fn in_part_items(imported: bool, kinds: Vec<Kind>) -> String {
        let frame = Frame::placed(Placement { at: Point::ZERO, rotation: 0.0, mirror: false });
        let items: Vec<_> = kinds.into_iter().map(item).collect();
        footprint_items(&map(imported), &frame, coppercraft_model::Id(0), None, None, &items, "s", &|_| Default::default()).0.iter().map(|n| n.to_text()).collect()
    }

    fn pad(paste: Option<i64>) -> Pad {
        let expansion = Expansion { paste, ..Default::default() };
        Pad { name: "1".into(), at: Point::ZERO, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: at(1_000_000, 1_000_000), bottom: None, mid: None, expansion, hole: None, net: None }
    }

    #[test]
    fn an_open_courtyard_moves_in_a_new_file_only() {
        let line = || Kind::Track { layer: Layer::COURTYARD, a: Point::ZERO, b: at(1_000_000, 0), width: 50_000 };
        assert!(in_part(false, line()).contains("F.Fab"));
        assert!(in_part(true, line()).contains("F.CrtYd"));
    }

    #[test]
    fn a_courtyard_arc_joins_the_lines_it_meets() {
        let arc = Arc::from_angles(at(0, 0), 2_000_000, 37.0, 111.0);
        let near = |p: Point, by: i64| at(p.x + by, p.y - by);
        let (a, b) = (near(arc.start_point(), 30), near(arc.end_point(), -20));
        let c = at(500_000, 500_000);
        let kinds = || vec![
            Kind::Arc { layer: Layer::COURTYARD, arc, width: 50_000 },
            Kind::Track { layer: Layer::COURTYARD, a: b, b: c, width: 50_000 },
            Kind::Track { layer: Layer::COURTYARD, a: c, b: a, width: 50_000 },
        ];
        let items: Vec<_> = kinds().into_iter().map(item).collect();
        let open = super::open_courtyard(&items);
        assert!(open.is_empty());
        assert_eq!(super::courtyard_joins(&items, &open).get(&0).copied(), Some([a, b]));
        let joined = in_part_items(false, kinds());
        let at = |p: Point| format!("{} {}", mm(p.x), -mm(p.y));
        for p in [a, b, c] {
            assert_eq!(joined.matches(&at(p)).count(), 2, "{} in {joined}", at(p));
        }
        // Saving over KiCad's own files writes what is there.
        let saved = in_part_items(true, kinds());
        assert_eq!(saved.matches(&at(a)).count(), 1, "{saved}");
        assert_eq!(saved.matches(&at(arc.start_point())).count(), 1, "{saved}");
    }

    #[test]
    fn courtyard_joins_keep_both_layers_apart() {
        let arc = Arc::from_angles(at(0, 0), 2_000_000, 37.0, 111.0);
        let near = |p: Point, by: i64| at(p.x + by, p.y - by);
        let top = (near(arc.start_point(), 30), near(arc.end_point(), -20));
        let bottom = (near(arc.start_point(), 10), near(arc.end_point(), -10));
        let c = at(500_000, 500_000);
        let kinds = || vec![
            Kind::Arc { layer: Layer::COURTYARD, arc, width: 50_000 },
            Kind::Track { layer: Layer::COURTYARD, a: top.1, b: c, width: 50_000 },
            Kind::Track { layer: Layer::COURTYARD, a: c, b: top.0, width: 50_000 },
            Kind::Arc { layer: Layer::BOTTOM_COURTYARD, arc, width: 50_000 },
            Kind::Track { layer: Layer::BOTTOM_COURTYARD, a: bottom.1, b: c, width: 50_000 },
            Kind::Track { layer: Layer::BOTTOM_COURTYARD, a: c, b: bottom.0, width: 50_000 },
        ];
        let items: Vec<_> = kinds().into_iter().map(item).collect();
        let open = super::open_courtyard(&items);
        assert!(open.is_empty());
        let joins = super::courtyard_joins(&items, &open);
        assert_eq!(joins.get(&0).copied(), Some([top.0, top.1]));
        assert_eq!(joins.get(&3).copied(), Some([bottom.0, bottom.1]));
    }

    #[test]
    fn short_courtyard_segments_and_near_full_arcs_keep_both_ends() {
        let almost = Arc { centre: at(0, 0), radius: 1_000_000, start: 37.0, sweep: 359.99 };
        let (sa, sb) = (at(500_000, 500_000), at(500_500, 500_250));
        let kinds = || vec![
            Kind::Arc { layer: Layer::COURTYARD, arc: almost, width: 50_000 },
            Kind::Track { layer: Layer::COURTYARD, a: sa, b: sb, width: 50_000 },
        ];
        let items: Vec<_> = kinds().into_iter().map(item).collect();
        let joins = super::courtyard_joins(&items, &std::collections::HashSet::new());
        assert!(joins.is_empty(), "{joins:?}");
        let joined = in_part_items(false, kinds());
        for p in [almost.start_point(), almost.end_point(), sa, sb] {
            let text = format!("{} {}", mm(p.x), -mm(p.y));
            assert_eq!(joined.matches(&text).count(), 1, "{text} in {joined}");
        }
    }

    fn courtyard_square(layer: Layer) -> Vec<Kind> {
        let c = [at(0, 0), at(2_000_000, 0), at(2_000_000, 2_000_000), at(0, 2_000_000)];
        (0..4).map(|i| Kind::Track { layer, a: c[i], b: c[(i + 1) % 4], width: 50_000 }).collect()
    }

    fn circle(layer: Layer, radius: i64, start: f64) -> Kind {
        Kind::Arc { layer, arc: Arc::from_angles(at(0, 0), radius, start, start + 360.0), width: 50_000 }
    }

    #[test]
    fn repeated_courtyard_lines_are_written_once_in_a_new_file_only() {
        let mut kinds = courtyard_square(Layer::COURTYARD);
        let mut reversed = courtyard_square(Layer::COURTYARD);
        for k in &mut reversed {
            if let Kind::Track { a, b, .. } = k {
                std::mem::swap(a, b);
            }
        }
        kinds.extend(reversed);
        kinds.extend(courtyard_square(Layer::BOTTOM_COURTYARD));
        let new = in_part_items(false, kinds.clone());
        assert_eq!(new.matches("(fp_line").count(), 8, "{new}");
        assert_eq!(new.matches("F.CrtYd").count(), 4, "{new}");
        assert_eq!(new.matches("B.CrtYd").count(), 4, "{new}");
        let saved = in_part_items(true, kinds);
        assert_eq!(saved.matches("(fp_line").count(), 12, "{saved}");
    }

    #[test]
    fn repeated_courtyard_circles_keep_other_layers_sizes_and_shapes() {
        let kinds = || vec![
            circle(Layer::COURTYARD, 2_000_000, 0.0),
            circle(Layer::COURTYARD, 2_000_000, 90.0),
            circle(Layer::COURTYARD, 3_000_000, 0.0),
            circle(Layer::BOTTOM_COURTYARD, 2_000_000, 0.0),
            Kind::Arc { layer: Layer::COURTYARD, arc: Arc::from_angles(at(0, 0), 2_000_000, 0.0, 90.0), width: 50_000 },
            Kind::Arc { layer: Layer::COURTYARD, arc: Arc::from_angles(at(0, 0), 2_000_000, 0.0, 90.0), width: 50_000 },
            Kind::Fill { layer: Layer::COURTYARD, a: Point::ZERO, b: at(1_000_000, 1_000_000), angle: 0.0 },
            Kind::Fill { layer: Layer::COURTYARD, a: Point::ZERO, b: at(1_000_000, 1_000_000), angle: 0.0 },
        ];
        let new = in_part_items(false, kinds());
        assert_eq!(new.matches("(fp_circle").count(), 3, "{new}");
        assert_eq!(new.matches("(fp_arc").count(), 2, "{new}");
        assert_eq!(new.matches("(fp_poly").count(), 2, "{new}");
        let saved = in_part_items(true, kinds());
        assert_eq!(saved.matches("(fp_circle").count(), 4, "{saved}");
        assert_eq!(saved.matches("(fp_arc").count(), 2, "{saved}");
        assert_eq!(saved.matches("(fp_poly").count(), 2, "{saved}");
    }

    #[test]
    fn repeated_courtyard_lines_and_circles_keep_different_stroke_widths() {
        let line = |width| Kind::Track { layer: Layer::COURTYARD, a: Point::ZERO, b: at(1_000_000, 0), width };
        let ring = |width| Kind::Arc { layer: Layer::COURTYARD, arc: Arc::from_angles(at(0, 0), 2_000_000, 0.0, 360.0), width };
        let kinds = vec![line(50_000), line(80_000), ring(50_000), ring(80_000)];
        let items: Vec<_> = kinds.iter().cloned().map(item).collect();
        let repeated = super::courtyard_duplicates(&items);
        assert!(repeated.is_empty(), "{repeated:?}");
        let new = in_part_items(false, kinds);
        assert_eq!(new.matches("(fp_line").count(), 2, "{new}");
        assert_eq!(new.matches("(fp_circle").count(), 2, "{new}");
        assert_eq!(new.matches("(width 0.05)").count(), 2, "{new}");
        assert_eq!(new.matches("(width 0.08)").count(), 2, "{new}");
    }

    #[test]
    fn a_repeated_open_courtyard_line_is_open_once() {
        let line = || Kind::Track { layer: Layer::COURTYARD, a: Point::ZERO, b: at(1_000_000, 0), width: 50_000 };
        let items: Vec<_> = [line(), line()].into_iter().map(item).collect();
        let open = super::open_courtyard(&items);
        assert!(open.contains(&0));
        assert!(!open.contains(&1));
        let new = in_part_items(false, vec![line(), line()]);
        assert_eq!(new.matches("(fp_line").count(), 1, "{new}");
        assert!(new.contains("F.Fab") && !new.contains("F.CrtYd"), "{new}");
    }

    #[test]
    fn a_pad_with_no_paste_leaves_the_layer_in_a_new_file_only() {
        let kind = || Kind::Pad(pad(Some(-600_000)));
        let new = in_part(false, kind());
        assert!(!new.contains("F.Paste") && !new.contains("solder_paste_margin"), "{new}");
        let saved = in_part(true, kind());
        assert!(saved.contains("F.Paste") && saved.contains("solder_paste_margin"), "{saved}");
    }

    #[test]
    fn a_keepout_lets_parts_over_it_in_a_new_file_only() {
        let outline = vec![at(0, 0), at(1_000_000, 0), at(0, 1_000_000)];
        let kind = || Kind::Region { layer: Layer::Copper(0), polygon: Polygon { outline: outline.clone(), holes: vec![] }, kind: RegionKind::KeepOut };
        assert!(in_part(false, kind()).contains("(footprints allowed)"));
        assert!(in_part(true, kind()).contains("(footprints not_allowed)"));
    }

    /// The items of `b` the way the two writers make them.
    fn on_board(imported: bool, b: &Board, i: usize) -> String {
        let (lm, names, removed) = (map(imported), Default::default(), |_: Id, _: Point, _: Option<&str>| Default::default());
        let writer = BoardItems::new(&lm, b, &names, &removed);
        let writer = if imported { writer } else { writer.join_arcs(b) };
        writer.nodes(&b.items[i], 0, "s").iter().map(|n| n.to_text()).collect()
    }

    #[test]
    fn a_free_pad_is_as_it_was_in_a_save() {
        let b = Board { items: vec![item(Kind::Pad(pad(None))).into()], ..Default::default() };
        assert!(on_board(false, &b, 0).contains("board_only"));
        let saved = on_board(true, &b, 0);
        assert!(saved.contains("Coppercraft:Pad") && !saved.contains("board_only") && !saved.contains("Datasheet"), "{saved}");
    }

    #[test]
    fn arc_ends_are_joined_in_a_new_file_only() {
        let arc = Kind::Arc { layer: Layer::Copper(0), arc: Arc { centre: Point::ZERO, radius: 1_000_000, start: 0.0, sweep: 90.0 }, width: 100_000 };
        let track = Kind::Track { layer: Layer::Copper(0), a: at(1_000_000, 40), b: at(2_000_000, 0), width: 100_000 };
        let b = Board { items: vec![item(arc).into(), item(track).into()], ..Default::default() };
        let joined = format!("(start {} {})", mm(1_000_000), -mm(40));
        assert!(on_board(false, &b, 0).contains(&joined));
        assert!(!on_board(true, &b, 0).contains(&joined));
    }

    #[test]
    fn retraced_outline_arc_is_removed_but_a_round_hole_stays() {
        let arc = |start, sweep| Edge::Arc { arc: Arc { centre: Point::ZERO, radius: 100_000, start, sweep } };
        let mut edges = [
            Edge::Line { a: at(200_000, 0), b: at(100_000, 0) },
            arc(0.0, 180.0),
            arc(180.0, -180.0),
            Edge::Line { a: at(100_000, 3), b: at(100_000, -50_000) },
        ];
        let fixed = super::joined_edges(&edges);
        assert_eq!(fixed.len(), 2);
        assert!(matches!(fixed[1].edge, Edge::Line { a, .. } if a == at(100_000, 0)));
        edges[2] = arc(180.0, 180.0);
        assert_eq!(super::joined_edges(&edges).len(), 4);
    }

    /// A save writes each edge by itself; only a new file leaves out what is too short to cut.
    #[test]
    fn short_edges_are_left_out_of_a_new_file_only() {
        let short = Edge::Line { a: Point::ZERO, b: at(100, 0) };
        assert!(super::joined_edges(std::slice::from_ref(&short)).is_empty());
        assert!(edge_node(&short, 50_000, "s").to_text().contains("Edge.Cuts"));
    }

    #[test]
    fn duplicate_edges_keep_their_first_order_and_collapsed_ends() {
        let a = Edge::Line { a: at(1_000, 0), b: at(1_000_000, 0) };
        let a_again = Edge::Line { a: at(1_000_000, 0), b: at(0, 0) };
        let b = Edge::Line { a: at(0, 1_000_000), b: at(1_000_000, 1_000_000) };
        let short = Edge::Line { a: at(5_000_000, 5_000_000), b: at(5_000_100, 5_000_000) };
        let collapsed = Edge::Line { a: at(6_000_000, 6_000_000), b: at(6_000_000, 6_000_000) };
        let joined = super::joined_edges(&[a.clone(), a_again, b.clone(), short, collapsed, b.clone()]);
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[0].edge, a);
        assert_eq!(joined[0].ends, [at(1_000, 0), at(1_000_000, 0)]);
        assert_eq!(joined[1].edge, b);
    }

    #[test]
    fn opposite_and_close_ended_arcs_stay_distinct_and_uncollapsed() {
        let centre = at(0, 0);
        let r = 10_000_000;
        let short = Edge::Arc { arc: Arc::from_angles(centre, r, 0.0, 30.0) };
        let rest = Edge::Arc { arc: Arc { centre, radius: r, start: 30.0, sweep: 330.0 } };
        let back = Edge::Arc { arc: Arc { centre, radius: r, start: 360.0, sweep: -330.0 } };
        let joined = super::joined_edges(&[short.clone(), rest.clone(), back]);
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[0].edge, short);
        assert_eq!(joined[1].edge, rest);

        let major = Arc { centre, radius: 1_000_000, start: 0.0, sweep: 359.99 };
        let edge = Edge::Arc { arc: major };
        let ends = [major.start_point(), major.end_point()];
        assert!(super::near(ends[0], ends[1]));
        let joined = super::joined_edges(std::slice::from_ref(&edge));
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].edge, edge);
        assert_eq!(joined[0].ends, ends);
        assert_ne!(joined[0].ends[0], joined[0].ends[1]);
    }

    #[test]
    fn circles_are_known_by_centre_and_radius() {
        let circle = |centre: Point, radius: i64| Edge::Arc { arc: Arc { centre, radius, start: 0.0, sweep: 360.0 } };
        let one = circle(at(0, 0), 1_000_000);
        let copy = circle(at(0, 0), 1_000_000);
        let wider = circle(at(0, 0), 1_002_000);
        let moved = circle(at(10_000_000, 0), 1_000_000);
        let joined = super::joined_edges(&[one.clone(), copy, wider.clone(), moved.clone()]);
        assert_eq!(joined.len(), 3);
        assert_eq!(joined[0].edge, one);
        assert_eq!(joined[1].edge, wider);
        assert_eq!(joined[2].edge, moved);
    }

    #[test]
    fn circles_ignore_start_and_never_merge_with_a_near_full_arc() {
        let centre = at(0, 0);
        let radius = 1_000_000;
        let circle = |start: f64| Edge::Arc { arc: Arc { centre, radius, start, sweep: 360.0 } };
        let almost = Edge::Arc { arc: Arc { centre, radius, start: 0.0, sweep: 359.99 } };
        let first = circle(0.0);
        let turned = circle(123.45);
        let ends = |e: &Edge| match e {
            Edge::Arc { arc } => [arc.start_point(), arc.end_point()],
            _ => unreachable!(),
        };
        assert!(super::same_edge(&first, ends(&first), &turned, ends(&turned)));
        assert!(!super::same_edge(&first, ends(&first), &almost, ends(&almost)));

        let joined = super::joined_edges(&[first.clone(), turned, almost.clone()]);
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[0].edge, first);
        assert_eq!(joined[1].edge, almost);

        let joined = super::joined_edges(&[almost.clone(), first.clone()]);
        assert_eq!(joined.len(), 2);
        assert_eq!(joined[0].edge, almost);
        assert_eq!(joined[1].edge, first);
    }
}
