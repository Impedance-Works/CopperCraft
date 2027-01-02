//! How long a net is, as Altium's length rules count it: the shortest copper from pad to pad.
//! Copper drawn twice, loops and loose ends add nothing, a via adds the height between the layers
//! it is used on, and a track that stops inside a pad counts on to the pad's centre.

use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Ends this close are drawn to meet. Imported ends are rounded, and arcs of a tuned track
/// overlap their neighbours by a few microns.
const MEET: f64 = 5_000.0;

/// The board's pads, tracks, arcs and vias grouped by net, each net's in board order.
pub(crate) struct NetItems<'a> {
    pieces: Vec<Vec<&'a Item>>,
    pads: Vec<Vec<(&'a Item, Place<'a>)>>,
}

fn bucket<T>(lists: &mut Vec<Vec<T>>, net: NetId) -> &mut Vec<T> {
    let i = net.0 as usize;
    if lists.len() <= i {
        lists.resize_with(i + 1, Vec::new);
    }
    &mut lists[i]
}

impl<'a> NetItems<'a> {
    pub(crate) fn of(board: &'a Board) -> NetItems<'a> {
        let mut out = NetItems { pieces: vec![], pads: vec![] };
        for i in &board.items {
            let item = &**i;
            match &item.kind {
                pcb::Kind::Pad(p) => {
                    if let Some(net) = p.net.or(item.net) {
                        bucket(&mut out.pads, net).push((item, Place::FREE));
                    }
                }
                pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) => {
                    if let Some(net) = item.net {
                        bucket(&mut out.pieces, net).push(item);
                    }
                }
                _ => {}
            }
        }
        for c in &board.components {
            let place = Place::of(c);
            for item in &c.footprint.items {
                let pcb::Kind::Pad(p) = &item.kind else { continue };
                if let Some(net) = p.net.or(item.net) {
                    bucket(&mut out.pads, net).push((item, place));
                }
            }
        }
        out
    }

    pub(crate) fn pieces(&self, net: NetId) -> &[&'a Item] {
        self.pieces.get(net.0 as usize).map_or(&[][..], Vec::as_slice)
    }

    fn pads(&self, net: NetId) -> &[(&'a Item, Place<'a>)] {
        self.pads.get(net.0 as usize).map_or(&[][..], Vec::as_slice)
    }
}

/// A place on one copper layer.
struct Node {
    at: Point,
    layer: usize,
    /// How far copper reaches around it.
    reach: f64,
}

/// A track or arc, from node `ends.0` to node `ends.1`.
struct Path<'a> {
    kind: &'a pcb::Kind,
    ends: (usize, usize),
    half: f64,
    len: f64,
}

impl Path<'_> {
    /// How far along the path the spot nearest `p` is, and how far `p` is from it.
    fn along(&self, p: Point) -> Option<(f64, f64)> {
        match self.kind {
            pcb::Kind::Track { a, b, .. } if self.len > 0.0 => {
                let (d, q) = (*b - *a, p - *a);
                let t = d.dot(q) as f64 / self.len;
                (0.0..=self.len).contains(&t).then(|| (t, d.cross(q) as f64 / self.len)).map(|(t, off)| (t, off.abs()))
            }
            pcb::Kind::Arc { arc, .. } => {
                let q = p - arc.centre;
                let turn = (((q.y as f64).atan2(q.x as f64).to_degrees() - arc.start) * arc.sweep.signum()).rem_euclid(360.0);
                (turn <= arc.sweep.abs()).then(|| (turn.to_radians() * arc.radius as f64, (q.length() - arc.radius as f64).abs()))
            }
            _ => None,
        }
    }

    /// The spot on the path beside `c`, square to it.
    fn beside(&self, c: Point) -> Option<Point> {
        let (t, _) = self.along(c)?;
        let from = |o: Point, d: Point, f: f64| pt(o.x + (d.x as f64 * f).round() as Coord, o.y + (d.y as f64 * f).round() as Coord);
        match self.kind {
            pcb::Kind::Track { a, b, .. } => Some(from(*a, *b - *a, t / self.len)),
            pcb::Kind::Arc { arc, .. } if c != arc.centre => Some(from(arc.centre, c - arc.centre, arc.radius as f64 / c.distance(arc.centre))),
            _ => None,
        }
    }

    /// Where this straight track crosses another between both their ends.
    fn crossing(&self, other: &Path) -> Option<Point> {
        let pcb::Kind::Track { a, b, .. } = self.kind else { return None };
        let pcb::Kind::Track { a: c, b: d, .. } = other.kind else { return None };
        let (r, s, q) = (*b - *a, *d - *c, *c - *a);
        let den = r.cross(s);
        if den == 0 {
            return None;
        }
        let (t, u) = (q.cross(s) as f64 / den as f64, q.cross(r) as f64 / den as f64);
        if !(0.0..1.0).contains(&t) || !(0.0..1.0).contains(&u) {
            return None;
        }
        let p = pt(a.x + (r.x as f64 * t).round() as Coord, a.y + (r.y as f64 * t).round() as Coord);
        let interior = |path: &Path| path.along(p).is_some_and(|(t, _)| (MEET..path.len - MEET).contains(&t));
        (interior(self) && interior(other)).then_some(p)
    }

    /// Where a straight path leaves the circle around `c`, once: its other end is inside.
    fn leaves(&self, c: Point, radius: f64) -> Option<Point> {
        let pcb::Kind::Track { a, b, .. } = self.kind else { return None };
        let (a, b) = if a.distance(c) <= radius { (*a, *b) } else { (*b, *a) };
        if a.distance(c) > radius || b.distance(c) <= radius {
            return None;
        }
        let (d, q) = (b - a, a - c);
        let (dd, dq) = (d.dot(d) as f64, d.dot(q) as f64);
        let t = (-dq + (dq * dq - dd * (q.dot(q) as f64 - radius * radius)).max(0.0).sqrt()) / dd;
        Some(pt(a.x + (d.x as f64 * t).round() as Coord, a.y + (d.y as f64 * t).round() as Coord))
    }

    /// A box around the path.
    fn bbox(&self) -> Rect {
        match self.kind {
            pcb::Kind::Track { a, b, .. } => Rect::new(*a, *b),
            pcb::Kind::Arc { arc, .. } => Rect::new(pt(arc.centre.x - arc.radius, arc.centre.y - arc.radius), pt(arc.centre.x + arc.radius, arc.centre.y + arc.radius)),
            _ => Rect::EMPTY,
        }
    }
}

/// One net's nodes and paths in a grid, to find those near a pad without trying every one.
struct Index {
    nodes: HashMap<usize, coppercraft_geom::RectGrid>,
    paths: HashMap<usize, coppercraft_geom::RectGrid>,
}

impl Index {
    const CELL: Coord = 1_000_000;

    fn new() -> Index {
        Index { nodes: HashMap::new(), paths: HashMap::new() }
    }

    fn node(&mut self, k: usize, n: &Node) {
        let bbox = Rect::new(n.at, n.at).inflate(n.reach.max(MEET).ceil() as Coord);
        self.nodes.entry(n.layer).or_insert_with(|| coppercraft_geom::RectGrid::new(Self::CELL)).insert(k, bbox);
    }

    fn path(&mut self, k: usize, layer: usize, bbox: Rect) {
        self.paths.entry(layer).or_insert_with(|| coppercraft_geom::RectGrid::new(Self::CELL)).insert(k, bbox);
    }

    fn near(grids: &HashMap<usize, coppercraft_geom::RectGrid>, layer: usize, bbox: Rect) -> Vec<usize> {
        let mut out = vec![];
        if let Some(grid) = grids.get(&layer) {
            grid.any_candidate(bbox, |k, _| {
                out.push(k);
                false
            });
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn near_nodes(&self, layer: usize, bbox: Rect) -> Vec<usize> {
        Self::near(&self.nodes, layer, bbox)
    }

    fn near_paths(&self, layer: usize, bbox: Rect) -> Vec<usize> {
        Self::near(&self.paths, layer, bbox)
    }
}

/// Every node in a grid, to join those near each other without trying every pair.
struct Near<'n> {
    nodes: &'n [Node],
    layers: HashMap<usize, coppercraft_geom::RectGrid>,
    /// Each node's place from left to right.
    rank: Vec<usize>,
}

impl<'n> Near<'n> {
    fn of(nodes: &'n [Node]) -> Near<'n> {
        let mut by_x: Vec<usize> = (0..nodes.len()).collect();
        by_x.sort_by_key(|&k| nodes[k].at.x);
        let (mut layers, mut rank) = (HashMap::new(), vec![0; nodes.len()]);
        for (place, k) in by_x.into_iter().enumerate() {
            let n = &nodes[k];
            rank[k] = place;
            layers.entry(n.layer).or_insert_with(|| coppercraft_geom::RectGrid::new(Index::CELL)).insert(k, Rect::new(n.at, n.at));
        }
        Near { nodes, layers, rank }
    }

    /// The nodes of `layer` in `area`, from left to right.
    fn within(&self, layer: usize, area: Rect) -> Vec<usize> {
        let mut out = Index::near(&self.layers, layer, area);
        out.retain(|&k| area.contains(self.nodes[k].at));
        out.sort_unstable_by_key(|&k| self.rank[k]);
        out
    }
}

/// How long a join is, and how wide the copper it runs along.
type Hop = (f64, f64);

/// A stretch of a net's way from pad to pad.
struct Step {
    /// None through the board, in a via or plated pad.
    layer: Option<usize>,
    width: f64,
    len: f64,
    /// For a layer change, the two copper positions the barrel joins.
    through: Option<(usize, usize)>,
}

#[derive(Default)]
struct Net<'a> {
    nodes: Vec<Node>,
    paths: Vec<Path<'a>>,
    /// Joins of known length: up a via or plated pad, and across a pad.
    links: Vec<(usize, usize, Hop)>,
    /// Joins of a pad to copper that only overlaps it.
    laps: Vec<(usize, usize, Hop)>,
    /// Every layer node of each pad.
    pads: Vec<Vec<usize>>,
}

impl<'a> Net<'a> {
    fn node(&mut self, at: Point, layer: usize, reach: f64) -> usize {
        self.nodes.push(Node { at, layer, reach });
        self.nodes.len() - 1
    }

    /// A node on each of `layers` at one spot, joined through the board.
    fn barrel(&mut self, at: Point, layers: impl Iterator<Item = usize>, reach: f64, heights: &[f64]) -> Vec<usize> {
        let on: Vec<usize> = layers.map(|l| self.node(at, l, reach)).collect();
        for w in on.windows(2) {
            let (a, b) = (self.nodes[w[0]].layer, self.nodes[w[1]].layer);
            self.links.push((w[0], w[1], ((heights[a] - heights[b]).abs(), 0.0)));
        }
        on
    }

    fn of(board: &Board, net: NetId, copper: &Copper, items: &NetItems<'a>) -> Net<'a> {
        let heights = heights(board, copper);
        let mut n = Net::default();
        for i in items.pieces(net).iter().copied() {
            let (layer, a, b, width, len) = match &i.kind {
                pcb::Kind::Track { layer, a, b, width } => (*layer, *a, *b, *width, a.distance(*b)),
                pcb::Kind::Arc { layer, arc, width } => (*layer, arc.start_point(), arc.end_point(), *width, arc.radius as f64 * arc.sweep.abs().to_radians()),
                pcb::Kind::Via(v) => {
                    if let Some((a, b)) = copper.via(v, Place::FREE) {
                        n.barrel(v.at, a..=b, v.diameter as f64 / 2.0, &heights);
                    }
                    continue;
                }
                _ => continue,
            };
            let Some(layer) = copper.pos(layer) else { continue };
            let half = width as f64 / 2.0;
            let ends = (n.node(a, layer, half), n.node(b, layer, half));
            n.paths.push(Path { kind: &i.kind, ends, half, len });
        }
        let mut index = Index::new();
        for (k, node) in n.nodes.iter().enumerate() {
            index.node(k, node);
        }
        for (k, p) in n.paths.iter().enumerate() {
            index.path(k, n.nodes[p.ends.0].layer, p.bbox());
        }
        for &(i, place) in items.pads(net) {
            let pcb::Kind::Pad(p) = &i.kind else { continue };
            n.pad(p, place, copper, &heights, &mut index);
        }
        n.crossings();
        n
    }

    /// A node where two straight tracks cross between their ends. Neither track's end lands there,
    /// so the paths are only joined at the crossing this adds.
    fn crossings(&mut self) {
        let mut order: Vec<usize> = (0..self.paths.len()).collect();
        order.sort_by_key(|&k| self.paths[k].bbox().min.x);
        let mut seen: HashSet<(usize, Point)> = HashSet::new();
        let mut pts = vec![];
        for (n, &i) in order.iter().enumerate() {
            let layer = self.nodes[self.paths[i].ends.0].layer;
            let right = self.paths[i].bbox().max.x;
            for &j in &order[n + 1..] {
                if self.paths[j].bbox().min.x > right {
                    break;
                }
                if self.nodes[self.paths[j].ends.0].layer != layer {
                    continue;
                }
                if let Some(at) = self.paths[i].crossing(&self.paths[j]) && seen.insert((layer, at)) {
                    pts.push((at, layer, self.paths[i].half.min(self.paths[j].half)));
                }
            }
        }
        for (at, layer, reach) in pts {
            self.nodes.push(Node { at, layer, reach });
        }
    }

    /// A pad, with everything that ends on it joined straight to its centre.
    fn pad(&mut self, p: &Pad, place: Place, copper: &Copper, heights: &[f64], index: &mut Index) {
        let (at, angle) = (place.p(p.at), place.angle(p.angle));
        let mut on: Vec<_> = copper.pad(p, place).filter(|o| o.here).map(|o| (o.at, o.size, pad_geo(at, angle, o.shape, o.size))).collect();
        on.sort_unstable_by_key(|o| o.0);
        let others = self.nodes.len();
        let plated = p.hole.as_ref().is_none_or(|h| h.plated);
        let mine: Vec<usize> = if plated { self.barrel(at, on.iter().map(|o| o.0), 0.0, heights) } else { on.iter().map(|o| self.node(at, o.0, 0.0)).collect() };
        if !mine.is_empty() {
            self.pads.push(mine.clone());
        }
        for (m, (layer, size, geo)) in mine.into_iter().zip(on) {
            let Some(geo) = geo else { continue };
            // How far a spot is from the pad's copper, when that is within `reach`.
            let off = |q: Point, reach: f64| geo.bbox.inflate(reach.ceil() as Coord).contains(q).then(|| distance(&Geo::capsule(q, q, 0), &geo).0).filter(|d| *d <= reach);
            for k in index.near_nodes(layer, geo.bbox) {
                let n = &self.nodes[k];
                if n.layer == layer && let Some(d) = off(n.at, n.reach.max(MEET)) {
                    let to = if d <= MEET { &mut self.links } else { &mut self.laps };
                    to.push((m, k, (n.at.distance(at), n.reach * 2.0)));
                }
            }
            let short = size.x.min(size.y) as f64 / 2.0;
            for k in index.near_paths(layer, geo.bbox.inflate(MEET.ceil() as Coord)) {
                let p = &self.paths[k];
                if self.nodes[p.ends.0].layer != layer {
                    continue;
                }
                // A track that crosses the pad at a slant can miss it square to its centre.
                let slant = || match p.kind {
                    pcb::Kind::Track { a, b, .. } if Rect::new(*a, *b).intersects(&geo.bbox) => Some(distance(&Geo::capsule(*a, *b, 0), &geo)).filter(|(d, _)| *d <= 0.0).map(|(_, q)| q),
                    _ => None,
                };
                let wide = p.half * 2.0;
                let across = p.beside(at).filter(|q| off(*q, MEET).is_some()).or_else(slant);
                for q in [p.leaves(at, short), across].into_iter().flatten() {
                    let e = self.node(q, layer, 0.0);
                    self.links.push((m, e, (q.distance(at), wide)));
                }
            }
        }
        for k in others..self.nodes.len() {
            index.node(k, &self.nodes[k]);
        }
    }

    /// What each node is joined to, and how far away that is. Given the `pieces` found so far,
    /// copper that only overlaps joins two of them too.
    fn joins(&self, near: &Near, pieces: Option<&[usize]>) -> Vec<Vec<(usize, Hop)>> {
        let mut out = vec![vec![]; self.nodes.len()];
        let mut join = |a: usize, b: usize, d: Hop| {
            out[a].push((b, d));
            out[b].push((a, d));
        };
        let joined = |a: usize, b: usize, d: f64, reach: f64| d <= MEET || d <= reach && pieces.is_some_and(|p| p[a] != p[b]);
        for &(a, b, d) in &self.links {
            join(a, b, d);
        }
        for &(a, b, d) in self.laps.iter().filter(|l| pieces.is_some_and(|p| p[l.0] != p[l.1])) {
            join(a, b, d);
        }
        for p in &self.paths {
            let a = &self.nodes[p.ends.0];
            // What lies on a path is no further from its box than it is wide.
            let close = p.bbox().inflate(p.half.max(MEET).ceil() as Coord);
            let mut on = vec![(0.0, p.ends.0), (p.len, p.ends.1)];
            for k in near.within(a.layer, close).into_iter().filter(|&k| k != p.ends.0 && k != p.ends.1) {
                if let Some((t, off)) = p.along(self.nodes[k].at) && joined(p.ends.0, k, off, p.half) {
                    on.push((t, k));
                }
            }
            on.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in on.windows(2) {
                join(w[0].1, w[1].1, (w[1].0 - w[0].0, p.half * 2.0));
            }
        }
        let widest = self.nodes.iter().map(|n| n.reach).fold(MEET, f64::max);
        let far = widest.ceil() as Coord;
        for (i, a) in self.nodes.iter().enumerate() {
            let right = Rect::new(pt(a.at.x, a.at.y - far), pt(a.at.x + far, a.at.y + far));
            for k in near.within(a.layer, right).into_iter().filter(|&k| k != i) {
                let d = a.at.distance(self.nodes[k].at);
                let reach = a.reach.max(self.nodes[k].reach);
                if joined(i, k, d, reach) {
                    join(i, k, (d, reach * 2.0));
                }
            }
        }
        out
    }

    /// The copper that joins every pad by the shortest way: none when it does not join them all,
    /// or there are not two of them.
    fn pad_to_pad(&self) -> Option<Vec<Step>> {
        if self.pads.len() < 2 {
            return None;
        }
        let near = Near::of(&self.nodes);
        let joins = self.joins(&near, Some(&pieces(&self.joins(&near, None))));
        let whole = pieces(&joins);
        if self.pads.iter().flatten().any(|&p| whole[p] != whole[self.pads[0][0]]) {
            return None;
        }
        // Each node of a pad counts as that pad, so a pad reached on one layer is reached.
        let mut pad_of = vec![usize::MAX; self.nodes.len()];
        for (pad, nodes) in self.pads.iter().enumerate() {
            for &k in nodes {
                pad_of[k] = pad;
            }
        }
        // Grow from a pad with the fewest layers, trying each of its layers as the start: a
        // through-hole pad is reached on the layer its copper uses, but changing layer in it adds
        // its barrel height.
        let root = (0..self.pads.len()).min_by_key(|&p| self.pads[p].len()).unwrap_or(0);
        // Kept from pad to pad, as a big net has thousands of each: only what a search set is reset.
        const UNSET: (f64, usize, f64) = (f64::INFINITY, usize::MAX, 0.0);
        let mut best = vec![UNSET; self.nodes.len()];
        let mut set = vec![];
        let mut queue = BinaryHeap::new();
        let mut shortest = f64::INFINITY;
        let mut way: Option<Vec<Step>> = None;
        for &start in &self.pads[root] {
            let mut left: HashSet<usize> = (0..self.pads.len()).filter(|&p| p != root).collect();
            let mut tree = vec![start];
            let mut steps = vec![];
            while !left.is_empty() {
                set.drain(..).for_each(|k: usize| best[k] = UNSET);
                queue.clear();
                for &t in &tree {
                    set.push(t);
                    best[t].0 = 0.0;
                    queue.push(Reverse((0, t)));
                }
                let mut found = None;
                while let Some(Reverse((d, k))) = queue.pop() {
                    if d > key(best[k].0) {
                        continue;
                    }
                    if left.remove(&pad_of[k]) {
                        found = Some(k);
                        break;
                    }
                    for &(to, (step, width)) in &joins[k] {
                        let far = best[k].0 + step;
                        if far < best[to].0 {
                            best[to] = (far, k, width);
                            set.push(to);
                            queue.push(Reverse((key(far), to)));
                        }
                    }
                }
                let mut k = found?;
                while best[k].1 != usize::MAX {
                    tree.push(k);
                    let (far, from, width) = best[k];
                    let (here, was) = (self.nodes[k].layer, self.nodes[from].layer);
                    let layer = (here == was).then_some(here);
                    let through = (here != was).then_some((was, here));
                    steps.push(Step { layer, width, len: far - best[from].0, through });
                    k = from;
                }
            }
            set.drain(..).for_each(|k: usize| best[k] = UNSET);
            let len: f64 = steps.iter().map(|s| s.len).sum();
            if len < shortest {
                shortest = len;
                way = Some(steps);
            }
        }
        way
    }

    /// What counts as the net's length: every track and arc while they do not join all its pads.
    fn way(&self) -> Vec<Step> {
        self.pad_to_pad().unwrap_or_else(|| self.paths.iter().map(|p| Step { layer: Some(self.nodes[p.ends.0].layer), width: p.half * 2.0, len: p.len, through: None }).collect())
    }
}

/// A length to order by: whole thousandths of a nanometre.
fn key(d: f64) -> u64 {
    (d * 1000.0) as u64
}

/// Which piece each node is in.
fn pieces(joins: &[Vec<(usize, Hop)>]) -> Vec<usize> {
    let mut uf = Uf::new(joins.len());
    for (a, to) in joins.iter().enumerate() {
        for &(b, _) in to {
            uf.union(a, b);
        }
    }
    (0..joins.len()).map(|k| uf.find(k)).collect()
}

/// How deep the middle of each copper layer is in the board.
fn heights(board: &Board, copper: &Copper) -> Vec<f64> {
    let mut out = vec![0.0; copper.count()];
    let mut depth = 0.0;
    for s in &board.stack.layers {
        let thick = s.thickness as f64;
        if matches!(s.kind, pcb::StackKind::Signal | pcb::StackKind::Plane) && let Some(p) = s.layer.and_then(|l| copper.pos(l)) {
            out[p] = depth + thick / 2.0;
        }
        depth += thick;
    }
    out
}

/// The length of `net` as MatchedLengths and Length rules count it: the shortest way along its
/// copper that joins all its pads, from centre to centre, with the height of each via between
/// the layers it is used on. A net whose tracks do not join all its pads yet has no such way: it
/// counts all its tracks and arcs.
pub fn net_length(board: &Board, net: NetId) -> Coord {
    length_of(board, net).round() as Coord
}

/// [`net_length`] of each of `nets`, going over the board once for all of them.
pub fn net_lengths(board: &Board, nets: impl IntoIterator<Item = NetId>) -> Vec<Coord> {
    let copper = Copper::of(board);
    let items = NetItems::of(board);
    nets.into_iter().map(|net| length_of_with(board, net, &copper, &items).round() as Coord).collect()
}

pub(crate) fn length_of(board: &Board, net: NetId) -> f64 {
    length_of_with(board, net, &Copper::of(board), &NetItems::of(board))
}

pub(crate) fn length_of_with(board: &Board, net: NetId, copper: &Copper, items: &NetItems) -> f64 {
    Net::of(board, net, copper, items).way().iter().map(|s| s.len).sum()
}

/// How long a signal takes along a net.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Delay {
    pub ps: f64,
    /// The net's copper length (nm), without the height of its vias.
    pub routed: f64,
    /// The time the routed copper takes (ps), without the vias.
    pub copper_ps: f64,
}

impl Delay {
    /// How far the signal gets in a picosecond along the net's copper, which turns time the net
    /// lacks into length.
    pub fn nm_per_ps(&self) -> f64 {
        if self.copper_ps > 0.0 { self.routed / self.copper_ps } else { 0.0 }
    }
}

/// How long a signal takes along each of `nets`, over the copper [`net_length`] counts, each
/// stretch at the speed of its layer and width, and each change of layer through a via or plated
/// hole as an estimate through the dielectrics between its layers: their height at the speed of
/// their Dk, ignoring the via's own capacitance. The error says what the stack lacks.
pub fn net_delays(board: &Board, nets: impl IntoIterator<Item = NetId>) -> Result<Vec<Delay>, String> {
    let copper = Copper::of(board);
    let items = NetItems::of(board);
    delays_with(board, nets, &copper, &items)
}

/// [`net_delays`] with a result for each net, so one that cannot be worked out leaves the others.
pub fn net_delays_each(board: &Board, nets: impl IntoIterator<Item = NetId>) -> Vec<Result<Delay, String>> {
    let copper = Copper::of(board);
    let items = NetItems::of(board);
    each_delay(board, nets, &copper, &items)
}

pub(crate) fn delays_with(board: &Board, nets: impl IntoIterator<Item = NetId>, copper: &Copper, items: &NetItems) -> Result<Vec<Delay>, String> {
    each_delay(board, nets, copper, items).into_iter().collect()
}

fn each_delay(board: &Board, nets: impl IntoIterator<Item = NetId>, copper: &Copper, items: &NetItems) -> Vec<Result<Delay, String>> {
    let heights = heights(board, copper);
    let mut speeds: HashMap<(Layer, Coord), f64> = HashMap::new();
    let mut vias: HashMap<(usize, usize), f64> = HashMap::new();
    let mut delay = |net| {
        let mut out = Delay { ps: 0.0, routed: 0.0, copper_ps: 0.0 };
        for s in Net::of(board, net, copper, items).way().iter().filter(|s| s.len > 0.0 || s.through.is_some()) {
            if let Some((a, b)) = s.through {
                let key = (a.min(b), a.max(b));
                out.ps += match vias.get(&key) {
                    Some(ps) => *ps,
                    None => {
                        let ps = via_ps(board, copper, &heights, key.0, key.1)?;
                        vias.insert(key, ps);
                        ps
                    }
                };
                continue;
            }
            let Some(layer @ Layer::Copper(_)) = s.layer.map(|l| copper.0[l]) else { continue };
            let width = s.width.round() as Coord;
            let ps_per_mm = match speeds.get(&(layer, width)) {
                Some(v) => *v,
                None => *speeds.entry((layer, width)).or_insert(coppercraft_model::impedance::ps_per_mm(&board.stack, layer, width)?),
            };
            let ps = s.len / 1e6 * ps_per_mm;
            out.ps += ps;
            out.copper_ps += ps;
            out.routed += s.len;
        }
        Ok(out)
    };
    nets.into_iter().map(&mut delay).collect()
}

/// The estimated time (ps) through the board between copper positions `a` and `b`: the height
/// between their centres at the speed of the dielectrics between them, `sqrt(Dk) / c`. The error
/// says what the stack lacks.
fn via_ps(board: &Board, copper: &Copper, heights: &[f64], a: usize, b: usize) -> Result<f64, String> {
    /// The speed of light, mm per ps.
    const C: f64 = 0.299_792_458;
    let row = |p: usize| {
        let l = copper.0[p];
        board.stack.layers.iter().position(|s| s.layer == Some(l)).ok_or_else(|| format!("the layer stack does not list {} (Layer Stack Manager, or pcb.stackup)", l.word()))
    };
    let (ra, rb) = (row(a)?, row(b)?);
    let (lo, hi) = (ra.min(rb), ra.max(rb));
    let (mut thick, mut time) = (0.0, 0.0);
    for l in &board.stack.layers[lo + 1..hi] {
        if l.kind == pcb::StackKind::Dielectric {
            let dk = l.dielectric_constant.ok_or_else(|| format!("dielectric \"{}\" has no Dk: set it with pcb.stackup.layer {{\"layer\": \"{}\", \"dk\": 4.3}}", l.name, l.name))?;
            let t = l.thickness as f64 / 1e6;
            thick += t;
            time += t * dk.sqrt();
        }
    }
    if thick <= 0.0 {
        return Err(format!("the layer stack has no dielectric between {} and {} (Layer Stack Manager, or pcb.stackup)", copper.0[a].word(), copper.0[b].word()));
    }
    let height = (heights[a] - heights[b]).abs() / 1e6;
    Ok(height * (time / thick) / C)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn slow_way_of(board: &Board, net: NetId) -> Vec<(Option<usize>, f64, f64)> {
        let copper = Copper::of(board);
        let heights = heights(board, &copper);
        let mut n = Net::default();
        for i in board.items.iter().filter(|i| i.net == Some(net)) {
            let (layer, a, b, width, len) = match &i.kind {
                pcb::Kind::Track { layer, a, b, width } => (*layer, *a, *b, *width, a.distance(*b)),
                pcb::Kind::Arc { layer, arc, width } => (*layer, arc.start_point(), arc.end_point(), *width, arc.radius as f64 * arc.sweep.abs().to_radians()),
                pcb::Kind::Via(v) => {
                    if let Some((a, b)) = copper.via(v, Place::FREE) {
                        n.barrel(v.at, a..=b, v.diameter as f64 / 2.0, &heights);
                    }
                    continue;
                }
                _ => continue,
            };
            let Some(layer) = copper.pos(layer) else { continue };
            let half = width as f64 / 2.0;
            let ends = (n.node(a, layer, half), n.node(b, layer, half));
            n.paths.push(Path { kind: &i.kind, ends, half, len });
        }
        let free = board.items.iter().map(|i| (&**i, Place::FREE));
        let placed = board.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (i, Place::of(c))));
        for (i, place) in free.chain(placed) {
            let pcb::Kind::Pad(p) = &i.kind else { continue };
            if p.net.or(i.net) == Some(net) {
                slow_pad(&mut n, p, place, &copper, &heights);
            }
        }
        n.crossings();
        steps(&n)
    }

    fn slow_pad(n: &mut Net<'_>, p: &Pad, place: Place, copper: &Copper, heights: &[f64]) {
        let (at, angle) = (place.p(p.at), place.angle(p.angle));
        let mut on: Vec<_> = copper.pad(p, place).filter(|o| o.here).map(|o| (o.at, o.size, pad_geo(at, angle, o.shape, o.size))).collect();
        on.sort_unstable_by_key(|o| o.0);
        let others = n.nodes.len();
        let mine = n.barrel(at, on.iter().map(|o| o.0), 0.0, heights);
        if !mine.is_empty() {
            n.pads.push(mine.clone());
        }
        for (m, (layer, size, geo)) in mine.into_iter().zip(on) {
            let Some(geo) = geo else { continue };
            let off = |q: Point, reach: f64| geo.bbox.inflate(reach.ceil() as Coord).contains(q).then(|| distance(&Geo::capsule(q, q, 0), &geo).0).filter(|d| *d <= reach);
            for k in 0..others {
                let node = &n.nodes[k];
                if node.layer == layer && let Some(d) = off(node.at, node.reach.max(MEET)) {
                    let to = if d <= MEET { &mut n.links } else { &mut n.laps };
                    to.push((m, k, (node.at.distance(at), node.reach * 2.0)));
                }
            }
            let short = size.x.min(size.y) as f64 / 2.0;
            for k in 0..n.paths.len() {
                let path = &n.paths[k];
                if n.nodes[path.ends.0].layer != layer {
                    continue;
                }
                let slant = || match path.kind {
                    pcb::Kind::Track { a, b, .. } if Rect::new(*a, *b).intersects(&geo.bbox) => Some(distance(&Geo::capsule(*a, *b, 0), &geo)).filter(|(d, _)| *d <= 0.0).map(|(_, q)| q),
                    _ => None,
                };
                let wide = path.half * 2.0;
                let across = path.beside(at).filter(|q| off(*q, MEET).is_some()).or_else(slant);
                for q in [path.leaves(at, short), across].into_iter().flatten() {
                    let e = n.node(q, layer, 0.0);
                    n.links.push((m, e, (q.distance(at), wide)));
                }
            }
        }
    }

    pub(crate) fn fast_way_of(board: &Board, net: NetId, copper: &Copper, items: &NetItems) -> Vec<(Option<usize>, f64, f64)> {
        steps(&Net::of(board, net, copper, items))
    }

    fn steps(n: &Net<'_>) -> Vec<(Option<usize>, f64, f64)> {
        n.way().into_iter().map(|s| (s.layer, s.width, s.len)).collect()
    }

    /// [`Net::joins`] as it reads without the grid: every node against every path and node.
    fn slow_joins(n: &Net<'_>, pieces: Option<&[usize]>) -> Vec<Vec<(usize, Hop)>> {
        let mut by_x: Vec<usize> = (0..n.nodes.len()).collect();
        by_x.sort_by_key(|&k| n.nodes[k].at.x);
        let mut out = vec![vec![]; n.nodes.len()];
        let mut join = |a: usize, b: usize, d: Hop| {
            out[a].push((b, d));
            out[b].push((a, d));
        };
        let joined = |a: usize, b: usize, d: f64, reach: f64| d <= MEET || d <= reach && pieces.is_some_and(|p| p[a] != p[b]);
        for &(a, b, d) in &n.links {
            join(a, b, d);
        }
        for &(a, b, d) in n.laps.iter().filter(|l| pieces.is_some_and(|p| p[l.0] != p[l.1])) {
            join(a, b, d);
        }
        for p in &n.paths {
            let mut on = vec![(0.0, p.ends.0), (p.len, p.ends.1)];
            for &k in by_x.iter().filter(|&&k| n.nodes[k].layer == n.nodes[p.ends.0].layer && k != p.ends.0 && k != p.ends.1) {
                if let Some((t, off)) = p.along(n.nodes[k].at) && joined(p.ends.0, k, off, p.half) {
                    on.push((t, k));
                }
            }
            on.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in on.windows(2) {
                join(w[0].1, w[1].1, (w[1].0 - w[0].0, p.half * 2.0));
            }
        }
        let widest = n.nodes.iter().map(|n| n.reach).fold(MEET, f64::max);
        for (i, a) in n.nodes.iter().enumerate() {
            for &k in by_x.iter().filter(|&&k| (a.at.x as f64..=a.at.x as f64 + widest).contains(&(n.nodes[k].at.x as f64)) && k != i && n.nodes[k].layer == a.layer) {
                let d = a.at.distance(n.nodes[k].at);
                let reach = a.reach.max(n.nodes[k].reach);
                if joined(i, k, d, reach) {
                    join(i, k, (d, reach * 2.0));
                }
            }
        }
        out
    }

    #[test]
    fn the_grid_joins_what_trying_every_pair_joins_and_in_the_same_order() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut joined = 0;
        for round in 0..300 {
            // Spots on a coarse grid, a few microns off at times, so that much meets or nearly does.
            let spread = 4 + next(40);
            let spot = |next: &mut dyn FnMut(u64) -> u64| (next(spread) as f64 * 0.5 + next(3) as f64 * 0.004, next(spread) as f64 * 0.5);
            let mut items = vec![];
            for _ in 0..next(60) + 2 {
                let (a, layer) = (spot(&mut next), next(2) as u8);
                items.push(match next(8) {
                    0 => pad(a.0, a.1, Layer::Copper(layer)),
                    1 => pcb::Kind::Via(Via { at: pt(mm(a.0), mm(a.1)), diameter: mm(0.2 + next(20) as f64 * 0.1), hole: mm(0.1), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }),
                    2 => pcb::Kind::Arc { layer: Layer::Copper(layer), arc: coppercraft_geom::Arc { centre: pt(mm(a.0), mm(a.1)), radius: mm(0.5 + next(8) as f64 * 0.5), start: next(8) as f64 * 45.0, sweep: 90.0 }, width: mm(0.2) },
                    _ => {
                        let mut t = track(layer, a, spot(&mut next));
                        if let pcb::Kind::Track { width, .. } = &mut t {
                            *width = mm(0.1 + next(10) as f64 * 0.2);
                        }
                        t
                    }
                });
            }
            let mut b = board(items);
            b.stack = two_layers();
            let (copper, items) = (Copper::of(&b), NetItems::of(&b));
            let n = Net::of(&b, N, &copper, &items);
            let near = Near::of(&n.nodes);
            let first = slow_joins(&n, None);
            assert_eq!(n.joins(&near, None), first, "round {round}");
            let parts = pieces(&first);
            let second = slow_joins(&n, Some(&parts));
            assert_eq!(n.joins(&near, Some(&parts)), second, "round {round}, overlaps too");
            joined += second.iter().map(Vec::len).sum::<usize>();
        }
        assert!(joined > 1000, "the boards join something: {joined}");
    }

    const N: NetId = NetId(0);

    fn board(items: Vec<pcb::Kind>) -> Board {
        let mut b = Board { nets: vec![pcb::Net { name: "A".into() }], ..Default::default() };
        b.items = items.into_iter().enumerate().map(|(i, kind)| Item { id: Id(i as u64 + 1), origin: None, net: Some(N), kind }.into()).collect();
        b
    }

    fn pad(x: f64, y: f64, layer: Layer) -> pcb::Kind {
        pcb::Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), mm(y)), angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: None })
    }

    fn track(layer: u8, a: (f64, f64), b: (f64, f64)) -> pcb::Kind {
        pcb::Kind::Track { layer: Layer::Copper(layer), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(0.2) }
    }

    fn length(items: Vec<pcb::Kind>) -> f64 {
        (net_length(&board(items), N) as f64 / 1e3).round() / 1e3
    }

    const TOP: Layer = Layer::Copper(0);

    #[test]
    fn copper_that_is_not_on_the_way_from_pad_to_pad_adds_nothing() {
        let ends = || vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, TOP)];
        let with = |more: Vec<pcb::Kind>| length(ends().into_iter().chain(more).collect());
        assert_eq!(with(vec![track(0, (0.0, 0.0), (10.0, 0.0))]), 10.0);
        // Drawn twice, and in pieces that overlap.
        assert_eq!(with(vec![track(0, (0.0, 0.0), (10.0, 0.0)), track(0, (0.0, 0.0), (10.0, 0.0))]), 10.0);
        assert_eq!(with(vec![track(0, (0.0, 0.0), (6.0, 0.0)), track(0, (4.0, 0.0), (10.0, 0.0))]), 10.0);
        // A loose end off the middle, and a loop beside the track.
        assert_eq!(with(vec![track(0, (0.0, 0.0), (10.0, 0.0)), track(0, (5.0, 0.0), (5.0, 3.0))]), 10.0);
        assert_eq!(with(vec![track(0, (0.0, 0.0), (10.0, 0.0)), track(0, (3.0, 0.0), (3.0, 2.0)), track(0, (3.0, 2.0), (7.0, 2.0)), track(0, (7.0, 2.0), (7.0, 0.0))]), 10.0);
        // Tracks that stop inside the pads count on to the centres.
        assert_eq!(with(vec![track(0, (0.4, 0.0), (9.7, 0.0))]), 10.0);
        // A third pad on a branch: the branch is on the way to it.
        assert_eq!(with(vec![track(0, (0.0, 0.0), (10.0, 0.0)), track(0, (5.0, 0.0), (5.0, 3.0)), pad(5.0, 3.0, TOP)]), 13.0);
    }

    /// A rectangular pad, `w` by `h`, turned by `angle`.
    fn bar(x: f64, y: f64, w: f64, h: f64, angle: f64) -> pcb::Kind {
        let pcb::Kind::Pad(p) = pad(x, y, TOP) else { unreachable!() };
        pcb::Kind::Pad(Pad { shape: PadShape::Rect, size: pt(mm(w), mm(h)), angle, ..p })
    }

    #[test]
    fn a_pad_takes_in_only_what_ends_on_its_copper() {
        // A track that comes back past a long pad, 2 mm to its side.
        let back = || vec![pad(10.0, 2.8, TOP), track(0, (0.0, 0.0), (5.0, 0.0)), track(0, (5.0, 0.0), (5.0, 2.0)), track(0, (5.0, 2.0), (0.0, 2.0)), track(0, (0.0, 2.0), (0.0, 2.8)), track(0, (0.0, 2.8), (10.0, 2.8))];
        for long in [bar(0.0, 0.0, 6.0, 0.5, 0.0), bar(0.0, 0.0, 0.5, 6.0, 90.0)] {
            assert_eq!(length(back().into_iter().chain([long]).collect()), 22.8);
        }
        // The same pad across the way back takes it in.
        assert_eq!(length(back().into_iter().chain([bar(0.0, 0.0, 6.0, 0.5, 90.0)]).collect()), 12.8);
        // Copper that overlaps the pad without ending on it still joins: past its end, or across it.
        let to = |a, b| length(vec![bar(0.0, 0.0, 0.5, 6.0, 0.0), pad(10.0, 0.0, TOP), track(0, a, b), track(0, b, (10.0, 0.0))]);
        assert_eq!(to((0.3, 0.0), (5.0, 0.0)), 10.0);
        assert_eq!(length(vec![bar(0.0, 0.0, 0.5, 6.0, 0.0), pad(10.0, 2.0, TOP), track(0, (-3.0, 2.0), (10.0, 2.0))]), 12.0);
    }

    #[test]
    fn corners_are_not_cut_and_arcs_count_their_whole_length() {
        let wide = |a: (f64, f64), b: (f64, f64)| match track(0, a, b) {
            pcb::Kind::Track { layer, a, b, .. } => pcb::Kind::Track { layer, a, b, width: mm(1.0) },
            k => k,
        };
        // A step shorter than the track is wide.
        assert_eq!(length(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.3, TOP), wide((0.0, 0.0), (5.0, 0.0)), wide((5.0, 0.0), (5.0, 0.3)), wide((5.0, 0.3), (10.0, 0.3))]), 10.3);
        let arc = pcb::Kind::Arc { layer: TOP, arc: coppercraft_geom::Arc { centre: pt(mm(5.0), 0), radius: mm(5.0), start: 0.0, sweep: 180.0 }, width: mm(0.2) };
        assert_eq!(length(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, TOP), arc]), 15.708);
    }

    /// Two copper layers of 35 um with 1.5 mm between them.
    fn two_layers() -> pcb::LayerStack {
        let sl = |layer, kind, thickness| pcb::StackLayer { layer, name: String::new(), kind, thickness, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        pcb::LayerStack { layers: vec![sl(Some(TOP), pcb::StackKind::Signal, 35_000), sl(None, pcb::StackKind::Dielectric, mm(1.5)), sl(Some(Layer::Copper(1)), pcb::StackKind::Signal, 35_000)] }
    }

    #[test]
    fn a_via_adds_the_height_between_the_layers_it_is_used_on() {
        let via = |x: f64| pcb::Kind::Via(Via { at: pt(mm(x), 0), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(1), mask: Default::default() });
        let mut b = board(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, Layer::Copper(1)), track(0, (0.0, 0.0), (4.0, 0.0)), via(4.0), track(1, (4.0, 0.0), (10.0, 0.0))]);
        b.stack = two_layers();
        // From the middle of one copper layer to the middle of the other.
        assert_eq!(net_length(&b, N), mm(11.535));
        // Passing a via without changing layer adds nothing.
        let mut b = board(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, TOP), track(0, (0.0, 0.0), (10.0, 0.0)), via(4.0)]);
        b.stack = two_layers();
        assert_eq!(net_length(&b, N), mm(10.0));
    }

    #[test]
    fn tracks_that_cross_mid_span_join_at_the_crossing() {
        assert_eq!(length(vec![pad(0.0, 0.0, TOP), pad(5.0, 5.0, TOP), track(0, (0.0, 0.0), (10.0, 0.0)), track(0, (5.0, -5.0), (5.0, 5.0))]), 10.0);
    }

    #[test]
    fn a_net_not_routed_right_through_counts_all_its_tracks() {
        assert_eq!(length(vec![track(0, (0.0, 0.0), (4.0, 0.0)), track(0, (6.0, 0.0), (10.0, 0.0))]), 8.0);
        assert_eq!(length(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, TOP), track(0, (0.0, 0.0), (4.0, 0.0)), track(0, (6.0, 0.0), (10.0, 0.0))]), 8.0);
    }

    /// Four copper layers of 35 um with 0.2, 0.3 and 0.4 mm dielectrics and the Dk given.
    fn layered(dks: [Option<f64>; 3]) -> pcb::LayerStack {
        let cu = |n| pcb::StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind: pcb::StackKind::Signal, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let diel = |i: usize, t| pcb::StackLayer { layer: None, name: format!("D{i}"), kind: pcb::StackKind::Dielectric, thickness: t, material: String::new(), dielectric_constant: dks[i], ply: None, altium: None };
        pcb::LayerStack { layers: vec![cu(0), diel(0, mm(0.2)), cu(1), diel(1, mm(0.3)), cu(2), diel(2, mm(0.4)), cu(3)] }
    }

    /// The time of a height in mm through one dielectric with Dk `dk`, in ps.
    fn ps(height_mm: f64, dk: f64) -> f64 {
        height_mm * dk.sqrt() / 0.299_792_458
    }

    fn nets(items: Vec<(NetId, pcb::Kind)>, stack: pcb::LayerStack) -> Board {
        let mut b = Board { nets: vec![pcb::Net { name: "A".into() }, pcb::Net { name: "B".into() }], stack, ..Default::default() };
        b.items = items.into_iter().enumerate().map(|(i, (net, kind))| Item { id: Id(i as u64 + 1), origin: None, net: Some(net), kind }.into()).collect();
        b
    }

    #[test]
    fn a_delay_follows_the_same_copper_and_counts_the_time_through_vias() {
        let mut stack = two_layers();
        stack.layers[1].dielectric_constant = Some(4.2);
        let of = |items| {
            let b = Board { stack: stack.clone(), ..board(items) };
            (length_of(&b, N), net_delays(&b, [N]).unwrap()[0])
        };
        let (len, plain) = of(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, TOP), track(0, (0.0, 0.0), (10.0, 0.0))]);
        assert!(len == plain.routed && plain.ps > 50.0 && plain.ps < 65.0 && (plain.copper_ps - plain.ps).abs() < 1e-9, "{plain:?}");
        // A loose end, a track drawn twice and ones that stop short of the middle of the pads.
        let (_, messy) = of(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, TOP), track(0, (0.3, 0.0), (9.7, 0.0)), track(0, (0.3, 0.0), (9.7, 0.0)), track(0, (5.0, 0.0), (5.0, 3.0))]);
        assert!((messy.ps - plain.ps).abs() < 1e-6, "{messy:?} {plain:?}");
        // Half of it on the other side: the length and the delay both have the via's height.
        let via = pcb::Kind::Via(Via { at: pt(mm(5.0), 0), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(1), mask: Default::default() });
        let (len, down) = of(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, Layer::Copper(1)), track(0, (0.0, 0.0), (5.0, 0.0)), via, track(1, (5.0, 0.0), (10.0, 0.0))]);
        // 1.535 mm between the middles of the two copper layers, at Dk 4.2.
        let via_ps = ps(1.535, 4.2);
        assert!((len - down.routed - 1_535_000.0).abs() < 1.0 && (down.ps - plain.ps - via_ps).abs() < 1e-6, "{len} {down:?} {plain:?}");
        assert!((down.copper_ps - plain.ps).abs() < 1e-6, "{down:?}");
    }

    #[test]
    fn equal_tracks_with_unequal_vias_take_different_times() {
        let mut stack = two_layers();
        stack.layers[1].dielectric_constant = Some(4.2);
        let b = nets(
            vec![
                (NetId(0), pad(0.0, 0.0, TOP)),
                (NetId(0), pad(10.0, 0.0, TOP)),
                (NetId(0), track(0, (0.0, 0.0), (10.0, 0.0))),
                (NetId(1), pad(0.0, 5.0, TOP)),
                (NetId(1), pad(10.0, 5.0, Layer::Copper(1))),
                (NetId(1), track(0, (0.0, 5.0), (5.0, 5.0))),
                (NetId(1), pcb::Kind::Via(Via { at: pt(mm(5.0), mm(5.0)), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(1), mask: Default::default() })),
                (NetId(1), track(1, (5.0, 5.0), (10.0, 5.0))),
            ],
            stack,
        );
        let d = net_delays(&b, [NetId(0), NetId(1)]).unwrap();
        assert!((net_length(&b, NetId(0)) as f64 - 10_000_000.0).abs() < 1.0 && (net_length(&b, NetId(1)) as f64 - 11_535_000.0).abs() < 1.0);
        assert!((d[1].ps - d[0].ps - ps(1.535, 4.2)).abs() < 1e-6, "{d:?}");
        assert!((d[0].routed - 10_000_000.0).abs() < 1.0 && (d[1].routed - 10_000_000.0).abs() < 1.0, "{d:?}");
    }

    #[test]
    fn a_via_counts_only_between_the_layers_it_is_used_on() {
        let stack = layered([Some(4.2), Some(4.4), Some(4.6)]);
        let via = |to| pcb::Kind::Via(Via { at: pt(mm(5.0), 0), diameter: mm(0.6), hole: mm(0.3), from: TOP, to, mask: Default::default() });
        let of = |to| {
            let mut b = board(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, Layer::Copper(1)), track(0, (0.0, 0.0), (5.0, 0.0)), via(to), track(1, (5.0, 0.0), (10.0, 0.0))]);
            b.stack = stack.clone();
            (length_of(&b, N), net_delays(&b, [N]).unwrap()[0])
        };
        let (full_len, full) = of(Layer::Copper(3));
        let (part_len, part) = of(Layer::Copper(1));
        assert!((full_len - part_len).abs() < 1e-9 && (full.ps - part.ps).abs() < 1e-9 && (full.routed - part.routed).abs() < 1e-9, "{full:?} {part:?}");
        let mut plain = board(vec![track(0, (0.0, 0.0), (5.0, 0.0)), track(1, (5.0, 0.0), (10.0, 0.0))]);
        plain.stack = stack;
        let base = net_delays(&plain, [N]).unwrap()[0];
        // Only the first dielectric: 0.2 mm with the two 17.5 um copper halves, at Dk 4.2.
        assert!((part.ps - base.ps - ps(0.235, 4.2)).abs() < 1e-6, "{part:?} {base:?}");
    }

    #[test]
    fn through_hole_pads_used_on_one_layer_add_no_barrel_height() {
        let through = |x: f64| pcb::Kind::Pad(Pad { name: "TH".into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: Some(pcb::Hole { diameter: mm(0.4), slot: None, plated: true }), net: None });
        for layer in [0, 1] {
            let mut b = board(vec![through(0.0), through(10.0), track(layer, (0.0, 0.0), (10.0, 0.0))]);
            b.stack = two_layers();
            assert_eq!(net_length(&b, N), mm(10.0), "track on layer {layer}");
        }
    }

    #[test]
    fn a_through_hole_pad_that_changes_layer_counts_its_barrel_whatever_the_pad_order() {
        let mut stack = two_layers();
        stack.layers[1].dielectric_constant = Some(4.2);
        let through = |x: f64| pcb::Kind::Pad(Pad { name: "TH".into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: Some(pcb::Hole { diameter: mm(0.4), slot: None, plated: true }), net: None });
        // 5 mm on top, 5 mm on the other side, and the middle through-hole pad's 1.535 mm barrel.
        let want = 11.535;
        for ends_through in [false, true] {
            let end = |x, layer| if ends_through { through(x) } else { pad(x, 0.0, layer) };
            for mid_first in [false, true] {
                let (a, b, mid) = (end(0.0, TOP), end(10.0, Layer::Copper(1)), through(5.0));
                let (top, bottom) = (track(0, (0.0, 0.0), (5.0, 0.0)), track(1, (5.0, 0.0), (10.0, 0.0)));
                let items = if mid_first { vec![mid, a, b, top, bottom] } else { vec![a, b, top, mid, bottom] };
                let mut b = board(items);
                b.stack = stack.clone();
                assert_eq!(net_length(&b, N), mm(want), "ends through {ends_through}, middle pad first {mid_first}");
            }
        }
    }

    #[test]
    fn a_through_hole_pad_counts_its_barrel_like_a_via() {
        let mut stack = two_layers();
        stack.layers[1].dielectric_constant = Some(4.2);
        let through = |x: f64| pcb::Kind::Pad(Pad { name: "TH".into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: Some(pcb::Hole { diameter: mm(0.4), slot: None, plated: true }), net: None });
        let via = |x: f64| pcb::Kind::Via(Via { at: pt(mm(x), 0), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(1), mask: Default::default() });
        let of = |mid| {
            let mut b = board(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, Layer::Copper(1)), track(0, (0.0, 0.0), (5.0, 0.0)), mid, track(1, (5.0, 0.0), (10.0, 0.0))]);
            b.stack = stack.clone();
            (net_length(&b, N), net_delays(&b, [N]).unwrap()[0])
        };
        let (pad_len, with_pad) = of(through(5.0));
        let (via_len, with_via) = of(via(5.0));
        let mut plain = board(vec![track(0, (0.0, 0.0), (5.0, 0.0)), track(1, (5.0, 0.0), (10.0, 0.0))]);
        plain.stack = stack.clone();
        let base = net_delays(&plain, [N]).unwrap()[0];
        assert_eq!(pad_len, mm(11.535));
        assert!(pad_len == via_len && (with_pad.ps - with_via.ps).abs() < 1e-9 && (with_pad.routed - with_via.routed).abs() < 1e-9, "{with_pad:?} {with_via:?}");
        assert!((with_pad.ps - base.ps - ps(1.535, 4.2)).abs() < 1e-6, "{with_pad:?} {base:?}");
    }

    #[test]
    fn an_unplated_through_hole_pad_does_not_count_a_barrel() {
        let mut stack = two_layers();
        stack.layers[1].dielectric_constant = Some(4.2);
        let through = pcb::Kind::Pad(Pad { name: "TH".into(), at: pt(mm(5.0), 0), angle: 0.0, layer: Layer::MultiLayer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: Some(pcb::Hole { diameter: mm(0.4), slot: None, plated: false }), net: None });
        let mut b = board(vec![pad(0.0, 0.0, TOP), pad(10.0, 0.0, Layer::Copper(1)), track(0, (0.0, 0.0), (5.0, 0.0)), through, track(1, (5.0, 0.0), (10.0, 0.0))]);
        b.stack = stack.clone();
        let mut plain = board(vec![track(0, (0.0, 0.0), (5.0, 0.0)), track(1, (5.0, 0.0), (10.0, 0.0))]);
        plain.stack = stack;
        let base = net_delays(&plain, [N]).unwrap()[0];
        let with_pad = net_delays(&b, [N]).unwrap()[0];
        assert_eq!(net_length(&b, N), mm(10.0));
        assert!((with_pad.ps - base.ps).abs() < 1e-9 && (with_pad.routed - base.routed).abs() < 1e-9, "{with_pad:?} {base:?}");
    }

    #[test]
    fn a_via_without_a_dielectric_dk_is_refused_like_a_track() {
        let stack = layered([Some(4.2), None, Some(4.6)]);
        let via = pcb::Kind::Via(Via { at: pt(mm(5.0), 0), diameter: mm(0.6), hole: mm(0.3), from: TOP, to: Layer::Copper(2), mask: Default::default() });
        let mut b = board(vec![pad(0.0, 0.0, TOP), pad(5.0, 0.0, Layer::Copper(2)), track(0, (0.0, 0.0), (5.0, 0.0)), via]);
        b.stack = stack;
        let err = net_delays(&b, [N]).unwrap_err();
        assert!(err.contains("dielectric \"D1\" has no Dk: set it with pcb.stackup.layer") && err.contains("pcb.stackup.layer"), "{err}");
    }
}
