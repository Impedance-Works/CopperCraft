//! Route > Smooth Tracks, Retrace Selected and Remove Loops: tidy routing that is already on the
//! board without rerouting it.

pub(super) mod auto;
mod blocks;
pub(crate) mod join;
mod routes;
#[cfg(test)]
mod reference;
#[cfg(test)]
mod speed_tests;

use super::{Len, board_mut};
use crate::{Command, Error, Result, Sel, Session, params};
use blocks::Blocks;
use coppercraft_drc::ItemRef;
use coppercraft_drc::world::{Copper, SLACK, Shape, World, distance_within};
use coppercraft_model::geom::{Coord, Point, Rect, RectGrid, distance_to_segment};
use coppercraft_model::rules::ObjectKind;
use coppercraft_model::{Id, pcb};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub fn all() -> Vec<&'static Command> {
    vec![&GLOSS_SELECTED, &GLOSS_NET, &GLOSS_ALL, &RETRACE, &REMOVE_LOOPS]
}

#[derive(Deserialize)]
struct A {
    #[serde(default)]
    board: usize,
    net: Option<String>,
    items: Option<Vec<u64>>,
}

#[derive(Deserialize)]
struct Retrace {
    #[serde(default)]
    board: usize,
    items: Option<Vec<u64>>,
    width: Option<Value>,
}

#[derive(Clone, Copy)]
enum WidthPick {
    Min,
    Preferred,
    Max,
    Current,
    Exact(Coord),
}

fn width_pick(v: Option<&Value>) -> Result<WidthPick> {
    let Some(v) = v else { return Ok(WidthPick::Preferred) };
    if let Some(s) = v.as_str() {
        match s {
            "min" => return Ok(WidthPick::Min),
            "preferred" => return Ok(WidthPick::Preferred),
            "max" => return Ok(WidthPick::Max),
            "current" => return Ok(WidthPick::Current),
            _ => {}
        }
    }
    match serde_json::from_value::<Len>(v.clone()) {
        Ok(l) if l.0 > 0 => Ok(WidthPick::Exact(l.0)),
        _ => Err(Error::Refused(format!("width is \"min\", \"preferred\", \"max\", \"current\" or a length above zero such as \"0.3mm\", not {v}"))),
    }
}

/// The minimum, preferred and maximum width.
type Limits = (Coord, Coord, Coord);

/// What the rules say widths are, looked up once for a whole retrace.
struct Widths {
    w: World,
    pairs: Vec<coppercraft_route::Pair>,
    limits: HashMap<(pcb::NetId, pcb::Layer), Option<Limits>>,
}

fn retrace_width(b: &pcb::Board, widths: &mut Widths, item: &pcb::Item, pick: WidthPick) -> Option<Coord> {
    let (layer, kind, width) = match &item.kind {
        pcb::Kind::Track { layer, width, .. } => (*layer, ObjectKind::Track, *width),
        pcb::Kind::Arc { layer, width, .. } => (*layer, ObjectKind::Arc, *width),
        _ => return None,
    };
    match pick {
        WidthPick::Current => Some(width),
        WidthPick::Exact(x) => Some(x),
        choice => {
            let Widths { w, pairs, limits } = widths;
            if let Some(net) = item.net
                && let Some((min, preferred, max)) = *limits.entry((net, layer)).or_insert_with(|| coppercraft_route::pair_width_limits(w, pairs, b, net, layer))
            {
                return Some(match choice {
                    WidthPick::Min => min,
                    WidthPick::Max => max,
                    _ => preferred,
                });
            }
            let info = w.info(b, kind, item.net, w.layer_pos(layer), None);
            match choice {
                WidthPick::Min => w.width_range(&info).0.or_else(|| w.preferred_width(&info)),
                WidthPick::Max => w.width_range(&info).1.or_else(|| w.preferred_width(&info)),
                _ => w.preferred_width(&info),
            }
        }
    }
}

fn width_lines(kind: &pcb::Kind, width: Coord) -> Vec<((Point, Point), Coord)> {
    match kind {
        pcb::Kind::Track { a, b, .. } => vec![((*a, *b), width)],
        pcb::Kind::Arc { arc, .. } => arc.flatten(coppercraft_drc::ARC_TOLERANCE).windows(2).map(|w| ((w[0], w[1]), width)).collect(),
        _ => vec![],
    }
}

/// The widest width up to `target` that keeps the item clear of everything it was clear of
/// before, in whole micrometres when that is less than `target`, and never under its old width.
/// Pours are no matter: they are poured again round the new copper.
fn fit_width(b: &pcb::Board, item: &pcb::Item, target: Coord) -> Coord {
    let (layer, old) = match &item.kind {
        pcb::Kind::Track { layer, width, .. } | pcb::Kind::Arc { layer, width, .. } => (*layer, *width),
        _ => return target,
    };
    let was = width_lines(&item.kind, old);
    let most = width_lines(&item.kind, target);
    let all: Vec<_> = was.iter().chain(&most).copied().collect();
    // None only with no lines at all (an arc with no length): nothing to check it by, so keep it.
    let Some(room) = coppercraft_route::Room::new(b, layer, &all) else { return old };
    let gone: HashSet<Id> = HashSet::new();
    // The check lets a rounding of the clearance go, which a new width must not take up.
    let fits = |w: Coord| room.blocker(item.id, &was, &width_lines(&item.kind, w + (2.0 * SLACK).ceil() as Coord), &gone, None).is_none();
    if fits(target) {
        return target;
    }
    let (mut lo, mut hi) = (old, target);
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if fits(mid) { lo = mid; } else { hi = mid; }
    }
    (lo - lo.rem_euclid(1000)).max(old)
}

/// The pad and via payloads only tell nodes apart.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
enum Node {
    Pad(usize),
    Via(u64),
    Free(pcb::Layer, Point),
}

/// Count `n` steps of work, so that a test can hold how the work grows with a net.
#[cfg(not(test))]
const fn tick(_: usize) {}
#[cfg(test)]
use tests::tick;

/// Boxes by place, to find the few near something without going through them all.
struct Near(RectGrid);

/// The usual size of `boxes`.
fn usual(boxes: &[Rect]) -> Coord {
    let sizes = || boxes.iter().filter(|r| !r.is_empty()).map(|r| r.width().max(r.height()));
    sizes().sum::<Coord>() / sizes().count().max(1) as Coord
}

impl Near {
    /// `ask` is the usual size of what will be looked for.
    fn new(boxes: Vec<Rect>, ask: Coord) -> Near {
        Near(RectGrid::from_entries(usual(&boxes).max(ask).max(100_000), boxes.into_iter().enumerate().collect()))
    }

    /// The boxes that touch `r`, in order.
    fn touching(&self, r: Rect) -> Vec<usize> {
        let mut hits = vec![];
        self.0.any_candidate(r, |i, _| {
            hits.push(i);
            false
        });
        tick(hits.len() + 1);
        hits.sort_unstable();
        hits.dedup();
        hits
    }

    /// The boxes over `p`, in no order.
    fn over(&self, p: Point) -> impl Iterator<Item = usize> + '_ {
        tick(1);
        self.0.candidates_at(p).inspect(|_| tick(1))
    }
}

/// The board's pads, whatever their net: a track may end in any.
struct Pads<'a> {
    world: &'a World,
    /// The pads' copper on each layer, as it is shaped and turned on the board, with the pad's number.
    all: Vec<(usize, &'a Copper)>,
    near: Near,
    /// Whether each pad is on more than one layer.
    through: Vec<bool>,
}

impl<'a> Pads<'a> {
    fn of(world: &'a World) -> Pads<'a> {
        let copper: Vec<&Copper> = world.objs.iter().filter(|o| o.is_pad).collect();
        let (mut all, mut through) = (vec![], vec![]);
        for (k, pad) in copper.chunk_by(|a, b| a.info == b.info).enumerate() {
            all.extend(pad.iter().map(|o| (k, *o)));
            through.push(pad.iter().any(|o| o.layer != pad[0].layer));
        }
        let near = Near::new(all.iter().map(|p| p.1.shape.bbox).collect(), 0);
        Pads { world, all, near, through }
    }

    /// The pads with copper at `p` on copper layer position `layer`; off copper, those on several layers.
    fn over(&self, p: Point, layer: Option<usize>) -> impl Iterator<Item = usize> {
        let on = move |&(k, o): &(usize, &Copper)| layer.map_or(self.through[k], |l| o.layer == l) && o.shape.reaches(p);
        self.near.over(p).map(|i| self.all[i]).filter(on).map(|(k, _)| k)
    }

    /// The nets with two pads or more. On any other net `opens` sees nothing to lose, and a mesh or
    /// guard ring is there on purpose, so no routing of it may go.
    fn nets(&self) -> HashSet<pcb::NetId> {
        let mut first = HashMap::new();
        self.all.iter().filter_map(|&(k, o)| o.net.filter(|n| *first.entry(*n).or_insert(k) != k)).collect()
    }
}

/// One net's routing as a graph: tracks and arcs are edges between their end nodes (a pad they
/// end in, a via they end on, or the point where track ends meet).
struct Graph<'p> {
    nodes: Vec<Node>,
    /// Item id, end nodes, and for straight tracks the end points.
    edges: Vec<(u64, [usize; 2], Option<[Point; 2]>)>,
    /// Per edge, its copper.
    runs: Vec<Run>,
    /// Per edge, the others whose box touches its own, on any layer.
    close: Vec<Vec<usize>>,
    pads: &'p Pads<'p>,
    vias: Vec<Hole>,
    /// The nodes of the pads and vias that have one.
    pad_nodes: HashMap<usize, usize>,
    via_nodes: HashMap<u64, usize>,
    /// Vias that lead nowhere but to tracks: removing routing may take them along.
    loose: BTreeSet<usize>,
}

impl Graph<'_> {
    fn pad_node(&mut self, k: usize) -> usize {
        *self.pad_nodes.entry(k).or_insert_with(|| {
            self.nodes.push(Node::Pad(k));
            self.nodes.len() - 1
        })
    }
}

/// A via as copper: its node, place, radius and the copper layers it spans.
struct Hole {
    id: u64,
    /// The lowest id of the vias stacked with this one, which are one connection.
    node: u64,
    at: Point,
    radius: Coord,
    span: (u8, u8),
}

impl Hole {
    fn reaches(&self, l: pcb::Layer) -> bool {
        matches!(l, pcb::Layer::Copper(i) if i >= self.span.0 && i <= self.span.1)
    }

    /// Whether it reaches the copper layer at position `layer` of the stack.
    fn span_has(&self, layer: usize, world: &World) -> bool {
        (self.span.0..=self.span.1).any(|i| world.layer_pos(pcb::Layer::Copper(i)) == Some(layer))
    }

    fn covers(&self, p: Point) -> bool {
        ((p.x - self.at.x) as f64).hypot((p.y - self.at.y) as f64) <= self.radius as f64
    }

    fn bbox(&self) -> Rect {
        Rect::new(self.at, self.at).inflate(self.radius)
    }
}

/// The net's vias, also by place; ones that touch and share a layer get one node.
fn holes(b: &pcb::Board, net: pcb::NetId) -> (Vec<Hole>, Near) {
    let index = |l: pcb::Layer, or: u8| if let pcb::Layer::Copper(i) = l { i } else { or };
    let mut holes: Vec<Hole> = b.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| match &i.kind {
        pcb::Kind::Via(v) => {
            let (a, z) = (index(v.from, 0), index(v.to, u8::MAX));
            Some(Hole { id: i.id.0, node: i.id.0, at: v.at, radius: v.diameter / 2, span: (a.min(z), a.max(z)) })
        }
        _ => None,
    }).collect();
    let near = Near::new(holes.iter().map(Hole::bbox).collect(), 0);
    let mut parent: Vec<usize> = (0..holes.len()).collect();
    for (i, a) in holes.iter().enumerate() {
        for j in near.over(a.at) {
            let c = &holes[j];
            if c.covers(a.at) && a.span.0 <= c.span.1 && c.span.0 <= a.span.1 {
                let (x, y) = (find(&mut parent, i), find(&mut parent, j));
                parent[x] = y;
            }
        }
    }
    let mut lowest = BTreeMap::new();
    for (i, h) in holes.iter().enumerate() {
        let n = lowest.entry(find(&mut parent, i)).or_insert(h.node);
        *n = h.node.min(*n);
    }
    for (i, h) in holes.iter_mut().enumerate() {
        h.node = lowest[&find(&mut parent, i)];
    }
    (holes, near)
}

/// A track or arc as copper: its layer, centreline and width.
struct Run {
    layer: pcb::Layer,
    line: Vec<Point>,
    width: Coord,
    /// Round the copper: runs whose boxes don't touch can't touch.
    bbox: Rect,
}

impl Run {
    fn new(layer: pcb::Layer, line: Vec<Point>, width: Coord) -> Run {
        let bbox = line.iter().copied().collect::<Rect>().inflate(width / 2 + 1);
        Run { layer, line, width, bbox }
    }

    fn distance(&self, p: Point) -> f64 {
        self.line.windows(2).map(|w| distance_to_segment(p, w[0], w[1])).fold(f64::MAX, f64::min)
    }

    /// No longer than it is wide: what ends at one end of it also touches the other.
    fn is_short(&self) -> bool {
        self.line.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() <= self.width as f64
    }

    /// `p`, the end of a track `width` wide, lands on this one away from its own ends.
    fn joined_at(&self, p: Point, width: Coord) -> bool {
        let reach = (self.width + width) as f64 / 2.0;
        let end = |q: &Point| ((p.x - q.x) as f64).hypot((p.y - q.y) as f64) <= self.width.max(width) as f64 / 2.0;
        self.distance(p) <= reach && !self.line.first().is_some_and(end) && !self.line.last().is_some_and(end)
    }
}

/// Where two straight segments cross inside both.
fn crossing(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let v = |p: Point, q: Point| ((q.x - p.x) as f64, (q.y - p.y) as f64);
    let (r, q, o) = (v(a, b), v(c, d), v(a, c));
    let den = r.0 * q.1 - r.1 * q.0;
    if den == 0.0 {
        return None;
    }
    let (t, u) = ((o.0 * q.1 - o.1 * q.0) / den, (o.0 * r.1 - o.1 * r.0) / den);
    (t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0).then(|| Point { x: a.x + (r.0 * t).round() as Coord, y: a.y + (r.1 * t).round() as Coord })
}

fn near(p: Point, q: Point) -> bool {
    ((p.x - q.x) as f64).hypot((p.y - q.y) as f64) <= 1_000.0
}

fn touch(a: &Shape, b: &Shape) -> bool {
    a.bbox.intersects(&b.bbox) && distance_within(a, b, 0.5).is_some()
}

fn graph<'p>(b: &pcb::Board, net: pcb::NetId, pads: &'p Pads<'p>) -> Graph<'p> {
    let (vias, near_vias) = holes(b, net);
    let ids: BTreeSet<u64> = vias.iter().map(|v| v.node).collect();
    let nodes = ids.iter().copied().map(Node::Via).collect();
    let via_nodes = ids.into_iter().enumerate().map(|(n, v)| (v, n)).collect();
    let mut g = Graph { nodes, edges: vec![], runs: vec![], close: vec![], pads, vias: vec![], pad_nodes: HashMap::new(), via_nodes, loose: BTreeSet::new() };
    // Points up to 1 um apart are one, so the same one is in this square or one beside it.
    let mut free: HashMap<(pcb::Layer, Coord, Coord), Vec<usize>> = HashMap::new();
    let mut node = |g: &mut Graph, p: Point, l: pcb::Layer| -> usize {
        if let Some(k) = pads.over(p, pads.world.layer_pos(l)).min() {
            return g.pad_node(k);
        }
        if let Some(v) = near_vias.over(p).filter(|&v| vias[v].reaches(l) && vias[v].covers(p)).min() {
            return g.via_nodes[&vias[v].node];
        }
        let (x, y) = (p.x.div_euclid(1_001), p.y.div_euclid(1_001));
        let beside = (x - 1..=x + 1).flat_map(|x| (y - 1..=y + 1).map(move |y| (l, x, y)));
        let same = beside.filter_map(|k| free.get(&k)).flatten().copied().filter(|&n| matches!(g.nodes[n], Node::Free(_, q) if near(q, p))).min();
        same.unwrap_or_else(|| {
            g.nodes.push(Node::Free(l, p));
            free.entry((l, x, y)).or_default().push(g.nodes.len() - 1);
            g.nodes.len() - 1
        })
    };
    for i in b.items.iter().filter(|i| i.net == Some(net)) {
        let (l, a, z, straight, line, width) = match &i.kind {
            pcb::Kind::Track { layer, a, b, width } => (*layer, *a, *b, true, vec![*a, *b], *width),
            pcb::Kind::Arc { layer, arc, width } => {
                let line = (0..=72).map(|k| Point::polar(arc.centre, arc.radius, arc.start + arc.sweep * f64::from(k) / 72.0)).collect();
                (*layer, arc.start_point(), arc.end_point(), false, line, *width)
            }
            _ => continue,
        };
        g.runs.push(Run::new(l, line, width));
        let ends = [node(&mut g, a, l), node(&mut g, z, l)];
        g.edges.push((i.id.0, ends, straight.then_some([a, z])));
    }
    g.vias = vias;
    g
}

/// For each edge of `g`, the nodes of copper that touches it part-way along: a branch, pad, via
/// or crossing track.
fn part_way(world: &World, net: pcb::NetId, g: &mut Graph) -> Vec<Vec<usize>> {
    let runs = std::mem::take(&mut g.runs);
    let boxes: Vec<Rect> = runs.iter().map(|r| r.bbox).collect();
    let long = usual(&boxes);
    let near = Near::new(boxes, 0);
    g.close = runs.iter().enumerate().map(|(e, r)| {
        let mut close = near.touching(r.bbox);
        close.retain(|o| *o != e);
        close
    }).collect();
    let pads = g.pads;
    let solid: Vec<_> = world.objs.iter().filter(|o| o.net == Some(net) && o.is_pad).filter_map(|o| Some((o, pads.over(o.shape.bbox.centre(), Some(o.layer)).min()?))).collect();
    let near_solid = Near::new(solid.iter().map(|(o, _)| o.shape.bbox).collect(), long);
    let near_vias = Near::new(g.vias.iter().map(Hole::bbox).collect(), long);
    // The narrowest track that ends at each point: what reaches only a wider one there is not joined
    // to the others once that one goes.
    let mut least: HashMap<usize, Coord> = HashMap::new();
    for (r, edge) in runs.iter().zip(&g.edges) {
        for n in edge.1.into_iter().filter(|&n| matches!(g.nodes[n], Node::Free(..))) {
            least.entry(n).and_modify(|w| *w = r.width.min(*w)).or_insert(r.width);
        }
    }
    // A short piece in a run without branches, as in a rounded bump, joins the tracks at its two
    // ends: where they also touch each other is no branch.
    let mut met: HashMap<usize, usize> = HashMap::new();
    for n in g.edges.iter().flat_map(|e| e.1) {
        *met.entry(n).or_default() += 1;
    }
    let plain = |n: usize| matches!(g.nodes[n], Node::Free(..)) && met[&n] == 2;
    let short: HashSet<[usize; 2]> = runs.iter().zip(&g.edges).filter(|(r, e)| r.is_short() && e.1.into_iter().all(plain)).flat_map(|(_, &(_, [a, z], _))| [[a, z], [z, a]]).collect();
    let mut mids = vec![vec![]; runs.len()];
    for (e, run) in runs.iter().enumerate() {
        let own = g.edges[e].1;
        for &other in g.close[e].iter().filter(|&&o| runs[o].layer == run.layer) {
            let r = &runs[other];
            for (p, n) in [(r.line[0], g.edges[other].1[0]), (r.line[r.line.len() - 1], g.edges[other].1[1])] {
                // Most are nowhere near, and a box is quicker to ask than a line.
                // An end in a pad or via does not make this run touch that: it is asked for itself below.
                if run.bbox.inflate(r.width / 2 + 1).contains(p) && run.joined_at(p, r.width) && least.get(&n).is_some_and(|w| run.distance(p) <= (run.width + w) as f64 / 2.0) && !own.iter().any(|&m| short.contains(&[m, n])) {
                    mids[e].push(n);
                }
            }
        }
        for v in near_vias.touching(run.bbox).into_iter().map(|v| &g.vias[v]) {
            if v.reaches(run.layer) && run.distance(v.at) <= v.radius as f64 + run.width as f64 / 2.0 {
                mids[e].push(g.via_nodes[&v.node]);
            }
        }
        let layer = world.layer_pos(run.layer);
        for (o, k) in near_solid.touching(run.bbox).into_iter().map(|o| solid[o]) {
            if Some(o.layer) == layer && run.line.windows(2).any(|w| touch(&Shape::capsule(w[0], w[1], run.width), &o.shape)) {
                mids[e].push(g.pad_node(k));
            }
        }
    }
    // Two tracks crossing are joined where they cross.
    for (i, r) in runs.iter().enumerate() {
        for &j in g.close[i].iter().filter(|&&j| j > i && runs[j].layer == r.layer) {
            let q = &runs[j];
            let there = r.line.windows(2).filter(|a| Rect::new(a[0], a[1]).inflate(1).intersects(&q.bbox));
            let x = there.flat_map(|a| q.line.windows(2).filter_map(|c| crossing(a[0], a[1], c[0], c[1]))).next();
            if let Some(p) = x {
                g.nodes.push(Node::Free(r.layer, p));
                mids[i].push(g.nodes.len() - 1);
                mids[j].push(g.nodes.len() - 1);
            }
        }
    }
    g.runs = runs;
    mids
}

/// The net's copper that touches without a track end meeting it, which the graph does not join: the
/// pieces of its pours, fills and regions, and tracks that overlap another. Taking a track out must
/// not cut such copper off, but copper that joins two tracks does not make them a loop.
/// Things are numbered nodes first, then edges, then areas.
struct Touching {
    /// Per edge, the edges and areas it touches.
    of: Vec<Vec<usize>>,
    /// Each area with the pads and vias it touches.
    ends: BTreeSet<(usize, usize)>,
    /// How many things there are in all.
    count: usize,
}

impl Touching {
    fn new(b: &pcb::Board, world: &World, net: pcb::NetId, g: &Graph) -> Touching {
        let routing: HashSet<_> = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) | pcb::Kind::Pad(_))).map(|i| i.id).collect();
        let routed = |k: &ItemRef| matches!(k, ItemRef::Item(id) if routing.contains(id));
        let copper: Vec<_> = world.objs.iter().filter(|o| o.net == Some(net)).collect();
        let areas: Vec<_> = copper.iter().filter(|o| !o.is_pad && !routed(&o.key)).collect();
        let near = Near::new(areas.iter().map(|a| a.shape.bbox).collect(), 0);
        let (edges, first) = (g.nodes.len(), g.nodes.len() + g.edges.len());
        let shapes: Vec<(Option<usize>, Vec<Shape>)> = g.runs.iter().map(|r| (world.layer_pos(r.layer), r.line.windows(2).map(|w| Shape::capsule(w[0], w[1], r.width)).collect())).collect();
        let mut of = vec![vec![]; g.runs.len()];
        for (e, (layer, shape)) in shapes.iter().enumerate() {
            for &o in g.close[e].iter().filter(|&&o| o > e && shapes[o].0 == *layer) {
                if shape.iter().any(|a| a.bbox.intersects(&g.runs[o].bbox) && shapes[o].1.iter().any(|z| touch(a, z))) {
                    of[e].push(edges + o);
                    of[o].push(edges + e);
                }
            }
            // A capsule's box may be a little larger than the run's.
            of[e].extend(near.touching(g.runs[e].bbox.inflate(1_000)).into_iter().filter(|&k| Some(areas[k].layer) == *layer && shape.iter().any(|s| touch(s, &areas[k].shape))).map(|k| first + k));
        }
        let mut via_at: HashMap<Point, Vec<usize>> = HashMap::new();
        for v in &g.vias {
            via_at.entry(v.at).or_default().push(g.via_nodes[&v.node]);
        }
        let mut ends = BTreeSet::new();
        for o in &copper {
            let at = o.shape.bbox.centre();
            let nodes: Vec<usize> = if o.is_pad {
                g.pads.over(at, Some(o.layer)).filter_map(|k| g.pad_nodes.get(&k).copied()).collect()
            } else if routed(&o.key) {
                via_at.get(&at).cloned().unwrap_or_default()
            } else {
                continue;
            };
            if !nodes.is_empty() {
                let areas = near.touching(o.shape.bbox).into_iter().filter(|&k| areas[k].layer == o.layer && touch(&o.shape, &areas[k].shape));
                ends.extend(areas.flat_map(|k| nodes.iter().map(move |&n| (first + k, n))));
            }
        }
        Touching { of, ends, count: first + areas.len() }
    }

    /// All that touches, as links between things.
    fn links(&self, joins: &[Vec<usize>], nodes: usize) -> Vec<[usize; 2]> {
        let mut links = links(joins, nodes);
        links.extend(self.ends.iter().map(|&(a, n)| [a, n]));
        for (e, of) in self.of.iter().enumerate() {
            links.extend(of.iter().filter(|&&x| x > nodes + e).map(|&x| [nodes + e, x]));
        }
        links
    }
}

/// Each edge (numbered after the `nodes`) with every node it joins.
fn links(joins: &[Vec<usize>], nodes: usize) -> Vec<[usize; 2]> {
    joins.iter().enumerate().flat_map(|(e, j)| j.iter().map(move |&n| [nodes + e, n])).collect()
}

fn nets_of(b: &pcb::Board, net: &Option<String>) -> Result<Vec<pcb::NetId>> {
    match net {
        Some(n) => Ok(vec![b.net(n).ok_or_else(|| Error::Refused(format!("no net {n} on the board (net names are case-sensitive)")))?]),
        None => Ok(b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. })).filter_map(|i| i.net).collect::<BTreeSet<_>>().into_iter().collect()),
    }
}

fn nets_word(n: usize) -> String {
    format!("{n} net{}", if n == 1 { "" } else { "s" })
}

fn find(p: &mut [usize], mut x: usize) -> usize {
    while p[x] != x {
        p[x] = p[p[x]];
        x = p[x];
    }
    x
}

/// What each edge connects: its ends and whatever joins it part-way.
fn joins_of(g: &Graph, mids: &[Vec<usize>]) -> Vec<Vec<usize>> {
    g.edges.iter().zip(mids).map(|((_, ends, _), mids)| ends.iter().chain(mids).copied().collect::<BTreeSet<_>>().into_iter().collect()).collect()
}

/// The tracks and arcs to take out so that no two pads have two routes between them: the newest
/// routing is kept, the older goes, and so does what is left hanging of it.
fn loops(b: &pcb::Board, world: &World, pads: &Pads, net: pcb::NetId) -> Vec<u64> {
    let mut g = graph(b, net, pads);
    let mids = part_way(world, net, &mut g);
    let joins = joins_of(&g, &mids);
    let on = routes::on_routes(&g, &joins, net, &routes::quick);
    let locked: HashSet<u64> = b.locked.iter().map(|l| l.id.0).collect();
    let keep = |e: usize| locked.contains(&g.edges[e].0);
    let gone = loops_in(&g, &joins, &|e| on[e], &|e| on[e], &|_| false, &keep, &|| Touching::new(b, world, net, &g));
    g.edges.iter().zip(&gone).filter(|(_, x)| **x).map(|(e, _)| e.0).collect()
}

/// Whether pads of `net` that are connected would no longer be without the items `gone`, as DRC sees
/// it, or copper that stays, such as a stitching via, would be cut off from them: a check on the
/// answer that does not rest on how it was found.
fn opens(world: &World, net: pcb::NetId, gone: &HashSet<Id>) -> bool {
    !gone.is_empty() && world.cuts_off(net, gone)
}

/// A net's routing while tracks are taken out of it.
struct Left<'a> {
    g: &'a Graph<'a>,
    joins: &'a [Vec<usize>],
    gone: Vec<bool>,
    /// Per node, how many tracks are left there.
    degree: Vec<usize>,
    /// The tracks and what they join.
    ways: Blocks,
    /// The same with all copper that touches, worked out for the first track that could go: most
    /// nets have no loop.
    copper: Option<(Touching, Blocks)>,
    touching: &'a dyn Fn() -> Touching,
    /// Edges that may not be taken out.
    keep: &'a dyn Fn(usize) -> bool,
    /// Pieces with both ends in one pad or via, which lead nowhere: they are not in `degree`.
    jogs: BTreeSet<usize>,
    /// The older tracks at each place with a jog.
    at: HashMap<usize, Vec<usize>>,
}

impl Left<'_> {
    fn passing(&self, n: usize) -> bool {
        matches!(self.g.nodes[n], Node::Free(..)) || self.g.loose.contains(&n)
    }

    /// The nodes of track `e` that lead somewhere: pads, vias, and meeting points with other tracks.
    fn leads(&self, e: usize) -> Vec<usize> {
        self.joins[e].iter().copied().filter(|&n| !self.passing(n) || self.degree[n] > 1).collect()
    }

    /// Whether everything track `e` leads to stays joined without it.
    fn joined(&mut self, e: usize, need: &[usize]) -> bool {
        let nodes = self.g.nodes.len();
        need.len() < 2 || self.ways.joined_without(nodes + e, |n| need.binary_search(&n).is_ok())
    }

    /// Take track `e` out, unless something it touches then no longer reaches `to`, a node it leads to.
    fn take(&mut self, e: usize, to: Option<usize>) -> bool {
        if (self.keep)(e) {
            return false;
        }
        let nodes = self.g.nodes.len();
        let (touching, copper) = self.copper.get_or_insert_with(|| {
            let t = (self.touching)();
            let blocks = Blocks::new(t.count, t.links(self.joins, nodes));
            (t, blocks)
        });
        // A jog where `e` leads that touches only what leads there too is held by the pad or via there.
        let (joins, count) = (self.joins, nodes + self.gone.len());
        let held = |x: usize| self.jogs.contains(&(x - nodes)) && joins[e].contains(&joins[x - nodes][0]) && touching.of[x - nodes].iter().all(|&y| y < count && joins[y - nodes].contains(&joins[x - nodes][0]));
        let free: Vec<usize> = touching.of[e].iter().copied().filter(|&x| held(x)).collect();
        let touches = touching.of[e].iter().any(|x| !free.contains(x) && (*x >= nodes + self.gone.len() || !self.gone[x - nodes]));
        if touches && !to.is_some_and(|to| copper.joined_without(nodes + e, |x| x >= nodes && !free.contains(&x) || x == to)) {
            return false;
        }
        copper.remove(nodes + e);
        self.ways.remove(nodes + e);
        self.gone[e] = true;
        if !self.jogs.contains(&e) {
            self.joins[e].iter().for_each(|&n| self.degree[n] -= 1);
        }
        true
    }

    /// Take out the jogs that led only to tracks that went.
    fn take_jogs(&mut self) {
        let ends = |g: &Graph, e: usize| [g.runs[e].line[0], g.runs[e].line[g.runs[e].line.len() - 1]].map(|p| (g.runs[e].layer, p));
        let mut changed = true;
        while std::mem::take(&mut changed) {
            for j in self.jogs.iter().copied().filter(|&j| !self.gone[j]).collect::<Vec<_>>() {
                let n = self.joins[j][0];
                let there = |went: bool, p: (pcb::Layer, Point)| (self.at[&n].iter()).any(|&o| o != j && self.gone[o] == went && ends(self.g, o).iter().any(|q| p.0 == q.0 && near(p.1, q.1)));
                let bare = self.passing(n) && self.degree[n] == 0 && self.at[&n].iter().any(|&o| self.gone[o]);
                if (bare || ends(self.g, j).into_iter().any(|p| there(true, p) && !there(false, p))) && self.take(j, Some(n)) {
                    changed = true;
                }
            }
        }
    }
}

/// Which edges of `g` go so that it has no loop, of those that `may`; the stubs that leaves hanging
/// go too, of those that may be a `stub`, and the pieces inside a pad or via that led only to what
/// went, of the `old` tracks.
fn loops_in(g: &Graph, joins: &[Vec<usize>], may: &dyn Fn(usize) -> bool, stub: &dyn Fn(usize) -> bool, old: &dyn Fn(usize) -> bool, keep: &dyn Fn(usize) -> bool, touching: &dyn Fn() -> Touching) -> Vec<bool> {
    let nodes = g.nodes.len();
    let mut before = vec![0; nodes];
    let jogs: BTreeSet<usize> = (0..joins.len()).filter(|&e| joins[e].len() == 1 && old(e)).collect();
    let mut at: HashMap<usize, Vec<usize>> = jogs.iter().map(|&j| (joins[j][0], vec![])).collect();
    if !at.is_empty() {
        (0..joins.len()).filter(|&e| old(e)).for_each(|e| joins[e].iter().for_each(|n| if let Some(v) = at.get_mut(n) { v.push(e) }));
    }
    joins.iter().enumerate().filter(|(e, _)| !jogs.contains(e)).flat_map(|(_, j)| j).for_each(|&n| before[n] += 1);
    let ways = Blocks::new(nodes + joins.len(), links(joins, nodes));
    let mut left = Left { g, joins, gone: vec![false; joins.len()], degree: before.clone(), ways, copper: None, touching, keep, jogs, at };
    let mut order: Vec<usize> = (0..g.edges.len()).filter(|e| may(*e)).collect();
    order.sort_by_key(|&e| g.edges[e].0);
    // Oldest first: a track goes when everything it leads to stays joined without it.
    for e in order {
        let need = left.leads(e);
        if (need.len() > 1 || joins[e].len() == 1) && left.joined(e, &need) {
            left.take(e, need.first().copied());
        }
    }
    // Pads and vias are where routes legitimately end; a meeting point of tracks left with one
    // track after a removal is the hanging end of the old route, unless that track still joins
    // two other things.
    let hangs = |left: &Left, n: usize| left.passing(n) && left.degree[n] == 1 && before[n] > 1;
    let mut ends: BTreeSet<usize> = (0..nodes).filter(|&n| hangs(&left, n)).collect();
    let mut changed = true;
    while std::mem::take(&mut changed) {
        let mut from = 0;
        while let Some(&n) = ends.range(from..).next() {
            tick(1);
            from = n + 1;
            let Some(e) = left.ways.beside(n).map(|x| x - nodes).find(|e| !left.jogs.contains(e)) else { continue };
            let need = left.leads(e);
            if stub(e) && left.joined(e, &need) && left.take(e, need.first().copied()) {
                changed = true;
                joins[e].iter().for_each(|n| { ends.remove(n); });
                ends.extend(joins[e].iter().filter(|&&n| hangs(&left, n)));
            }
        }
    }
    left.take_jogs();
    left.gone
}

/// The one line that two straight tracks lie on, from end to end, when they meet or overlap; `off`
/// is how far off it, in nanometres, the ends between may be.
fn one_line(p: [Point; 2], q: [Point; 2], off: f64) -> Option<[Point; 2]> {
    let all = [p[0], p[1], q[0], q[1]];
    let ways = [(0, 1), (2, 3), (0, 2), (0, 3), (1, 2), (1, 3)];
    let (a, z) = ways.into_iter().map(|(i, j)| (all[i], all[j])).reduce(|m, w| if w.0.distance(w.1) > m.0.distance(m.1) { w } else { m })?;
    let meet = p[0].distance(p[1]) + q[0].distance(q[1]) + 1_000.0 >= a.distance(z);
    (meet && !near(a, z) && all.iter().all(|x| distance_to_segment(*x, a, z) <= off)).then_some([a, z])
}

type MayJoin<'a> = dyn Fn([u64; 2], pcb::Layer, &[Point]) -> bool + 'a;

/// How [`gloss_pass`] joins tracks.
struct Joining<'a> {
    /// Whether two tracks on a layer may become one, the given ends of theirs being inside it.
    may: &'a MayJoin<'a>,
    /// Whether a track is new: one that is not keeps its id.
    fresh: &'a dyn Fn(u64) -> bool,
    /// As for [`one_line`].
    off: f64,
    /// The zero-length tracks that go too.
    empty: &'a dyn Fn(u64) -> bool,
}

/// One pass of glossing: zero-length tracks go, and two straight tracks of one layer and width
/// that meet end to end in a straight line, or overlap on it, become one where nothing else is at
/// an end inside it. Returns the tracks that went, each with the one it is part of now.
fn gloss_pass(b: &mut pcb::Board, pads: &Pads, net: pcb::NetId, how: &Joining) -> Vec<(u64, Option<u64>)> {
    let g = graph(b, net, pads);
    let mut used: Vec<bool> = g.edges.iter().map(|(id, ends, pts)| ends[0] == ends[1] && pts.is_some_and(|[a, z]| near(a, z)) && (how.empty)(*id)).collect();
    let mut gone: Vec<(u64, Option<u64>)> = g.edges.iter().zip(&used).filter(|x| *x.1).map(|(e, _)| (e.0, None)).collect();
    let mut at = vec![vec![]; g.nodes.len()];
    for (e, edge) in g.edges.iter().enumerate().filter(|(e, _)| !used[*e]) {
        edge.1.iter().for_each(|&n| at[n].push(e));
    }
    let joined = |e: usize, o: usize| {
        let ((i, m, Some(p)), (j, n, Some(q))) = (g.edges[e], g.edges[o]) else { return None };
        if (g.runs[e].layer, g.runs[e].width) != (g.runs[o].layer, g.runs[o].width) {
            return None;
        }
        let [a, z] = one_line(p, q, how.off)?;
        // Also an end right beside the line's own: what is on it would no longer end where this does.
        let inside: Vec<(Point, usize)> = p.into_iter().zip(m).chain(q.into_iter().zip(n)).filter(|(x, _)| *x != a && *x != z).collect();
        let free = |n: usize| matches!(g.nodes[n], Node::Free(..)) && at[n].iter().all(|&k| k == e || k == o);
        let points: Vec<Point> = inside.iter().map(|x| x.0).collect();
        (inside.iter().all(|x| free(x.1)) && (how.may)([i, j], g.runs[e].layer, &points)).then_some([a, z])
    };
    let boxes = Near::new(g.runs.iter().map(|r| r.bbox).collect(), 0);
    let mut kept: HashMap<u64, [Point; 2]> = HashMap::new();
    for e in 0..g.edges.len() {
        if used[e] || g.edges[e].2.is_none() {
            continue;
        }
        let Some((o, line)) = boxes.touching(g.runs[e].bbox).into_iter().filter(|&o| o > e && !used[o]).find_map(|o| Some((o, joined(e, o)?))) else { continue };
        (used[e], used[o]) = (true, true);
        let (i, j) = (g.edges[e].0, g.edges[o].0);
        let (stays, goes) = if (how.fresh)(i) && !(how.fresh)(j) { (j, i) } else { (i, j) };
        kept.insert(stays, line);
        gone.push((goes, Some(stays)));
    }
    if gone.is_empty() {
        return gone;
    }
    let out: HashSet<u64> = gone.iter().map(|x| x.0).collect();
    b.items.retain(|i| !out.contains(&i.id.0));
    for i in &mut b.items {
        if let Some(line) = kept.get(&i.id.0) && let pcb::Kind::Track { a, b, .. } = &mut i.kind {
            [*a, *b] = *line;
        }
    }
    gone
}

fn gloss(s: &mut Session, name: &str, v: Value, scope: u8) -> Result<Value> {
    let a: A = params(name, v)?;
    let only: Option<BTreeSet<u64>> = match scope {
        0 => {
            let ids: BTreeSet<u64> = a.items.clone().map(|v| v.into_iter().collect()).unwrap_or_else(|| s.selection.iter().filter_map(|x| match x { Sel::Board { board, id } if *board == a.board => Some(*id), _ => None }).collect());
            if ids.is_empty() {
                return Err(Error::Refused("select the tracks to smooth first, or give their ids as `items`".into()));
            }
            Some(ids)
        }
        _ => None,
    };
    if scope == 1 && a.net.is_none() {
        return Err(Error::Refused("give the `net` to smooth, such as \"GND\"".into()));
    }
    let b = board_mut(s, a.board)?;
    let nets = nets_of(b, if scope == 1 { &a.net } else { &None })?;
    let world = World::new(b);
    let pads = Pads::of(&world);
    let ok = |id: u64| only.as_ref().is_none_or(|o| o.contains(&id));
    let locked: HashSet<u64> = b.locked.iter().map(|l| l.id.0).collect();
    let own: HashSet<u64> = b.own_settings.iter().map(|o| o.id.0).chain(b.tunings.iter().flat_map(|t| t.members()).map(|m| m.0)).collect();
    let how = Joining { may: &|ids, _, _| ids.into_iter().all(|id| ok(id) && !own.contains(&id) && !locked.contains(&id)), fresh: &|_| false, off: 500.0, empty: &|id| ok(id) && !locked.contains(&id) };
    let (mut merged, mut removed) = (0, vec![]);
    for net in nets {
        loop {
            let gone = gloss_pass(b, &pads, net, &how);
            if gone.is_empty() {
                break;
            }
            merged += gone.iter().filter(|x| x.1.is_some()).count();
            removed.extend(gone.into_iter().map(|x| x.0));
        }
    }
    s.selection.retain(|x| !matches!(x, Sel::Board { board, id } if *board == a.board && removed.contains(id)));
    Ok(json!({"merged": merged, "removed": removed}))
}

cmd!(GLOSS_SELECTED, "pcb.route.glossing.gloss_selected", "Smooth Selected Tracks", "Tidy the selected tracks (or `items`): tracks that continue or overlap each other in a straight line on one layer and width, with nothing else joined where they meet, become one track, and zero-length tracks go. Nothing moves, so clearances do not change. Routing, dragging and deleting do this by themselves to the tracks they change. Locked tracks stay as they are. Returns how many were `merged` and the `removed` ids.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| gloss(s, "pcb.route.glossing.gloss_selected", v, 0));

cmd!(GLOSS_NET, "pcb.route.glossing.gloss_net", "Smooth Net", "Smooth every track of `net` as Smooth Selected Tracks does: straight runs split into pieces become one track, and zero-length tracks go. Locked tracks stay as they are.", edits: true,
    example: json!({"board": 0, "net": "GND"}),
    run: |s, v| gloss(s, "pcb.route.glossing.gloss_net", v, 1));

cmd!(GLOSS_ALL, "pcb.route.glossing.gloss_all", "Smooth All Tracks", "Smooth every net on the board as Smooth Selected Tracks does: straight runs split into pieces become one track, and zero-length tracks go. Locked tracks stay as they are.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| gloss(s, "pcb.route.glossing.gloss_all", v, 2));

cmd!(RETRACE, "pcb.route.retrace_selected", "Retrace Selected", "Give the selected unlocked tracks and arcs (or `items`) the width the rules ask for now, for example after changing a net class's width or a differential pair rule. `width` is \"min\", \"preferred\" (default), \"max\" or \"current\", or a length such as \"0.3mm\"; nets in a differential pair follow the DiffPairsRouting rule. A track or arc whose chosen width would make a new clearance violation gets the largest width that fits, listed in `narrowed`; vias and locked copper are left alone. An exact length is used even outside the Width rule's minimum and maximum, which `pcb.drc` then reports. Pours are not repoured: run `pcb.pour.repour_all` after. Returns how many `changed` and how many tracks and arcs were looked at (`tracks`).", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: Retrace = params("pcb.route.retrace_selected", v)?;
        let pick = width_pick(a.width.as_ref())?;
        let ids: BTreeSet<u64> = a.items.clone().map(|v| v.into_iter().collect()).unwrap_or_else(|| s.selection.iter().filter_map(|x| match x { Sel::Board { board, id } if *board == a.board => Some(*id), _ => None }).collect());
        let b = board_mut(s, a.board)?;
        let mut widths = Widths { w: World::rules_only(b), pairs: coppercraft_model::pairs::scoped_pairs(b), limits: HashMap::new() };
        let mut plan: Vec<(usize, u64, Coord)> = vec![];
        let locked = b.locked_ids();
        let mut seen = 0;
        for (at, i) in b.items.iter().enumerate().filter(|(_, i)| ids.contains(&i.id.0)) {
            if !matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. }) {
                continue;
            }
            seen += 1;
            if locked.contains(&i.id) {
                continue;
            }
            if let Some(target) = retrace_width(b, &mut widths, i, pick) {
                plan.push((at, i.id.0, target));
            }
        }
        if seen == 0 {
            return Err(Error::Refused("select the tracks to retrace first, or give their ids as `items`".into()));
        }
        let (mut changed, mut narrowed) = (0, vec![]);
        // One after the other, so that each sees the new width of those before it.
        for (idx, id, target) in plan {
            let old = match &b.items[idx].kind {
                pcb::Kind::Track { width, .. } | pcb::Kind::Arc { width, .. } => *width,
                _ => continue,
            };
            let final_width = if target > old { fit_width(b, &b.items[idx], target) } else { target };
            if final_width != old {
                if let pcb::Kind::Track { width, .. } | pcb::Kind::Arc { width, .. } = &mut b.items[idx].kind {
                    *width = final_width;
                }
                changed += 1;
            }
            if final_width < target {
                narrowed.push(id);
            }
        }
        Ok(json!({"changed": changed, "tracks": seen, "narrowed": narrowed}))
    });
cmd!(REMOVE_LOOPS, "pcb.route.remove_loops", "Remove Loops", "Where a net's routing makes a loop (two routes between the same points, usually after rerouting a connection), keep the newest route and delete the older tracks that close the loop, with what is left hanging of them (vias stay). Only a second way between two pads of the net goes: a guard ring, mesh or stub that hangs off the net at one place, an island, and a second way to a via or pour alone stay as they are. A ring or mesh joined at two or more places between pads is such a loop and may lose tracks, so run it per `net` to leave such a net out. A track that a branch, pad or via joins part-way, and that is still needed to reach it, is kept whole, even where part of it now hangs; so is one that alone reaches a pour, a filled area or another track it touches. Locked tracks and arcs are not removed. Every net, or only `net`. Returns the `removed` ids. A net where a pad, a via or other copper that stays would be cut off keeps all its tracks and is named in `kept_nets`; so does a net that would be left leaning on an out-of-date pour or one that could fill differently once the tracks are gone. A net with fewer than two pads (a mesh, a guard ring, stitching) is left as it is, and `message` says how many were. It never repours: `stale_pours` lists the pours it leaves out of date.", edits: true,
    example: json!({"board": 0}),
    run: |s, v| {
        let a: A = params("pcb.route.remove_loops", v)?;
        let b = board_mut(s, a.board)?;
        let (mut removed, mut kept) = (vec![], vec![]);
        let world = World::new(b);
        let pads = Pads::of(&world);
        let joined = pads.nets();
        let (nets, left): (Vec<_>, Vec<_>) = nets_of(b, &a.net)?.into_iter().partition(|n| joined.contains(n));
        for net in nets {
            let gone = loops(b, &world, &pads, net);
            let ids: HashSet<Id> = gone.iter().map(|id| Id(*id)).collect();
            let board: &pcb::Board = b;
            let unsure = !ids.is_empty() && auto::leans_on_unsure_pours(board, board, &world, net, &ids, &BTreeSet::new());
            if opens(&world, net, &ids) || unsure {
                kept.push(b.net_name(net).unwrap_or_default().to_string());
            } else {
                removed.extend(gone);
            }
        }
        let drops = coppercraft_route::teardrops_gone(b, &removed.iter().map(|id| Id(*id)).collect());
        let gone: HashSet<u64> = removed.iter().copied().chain(drops.iter().map(|d| d.0)).collect();
        let was = b.clone();
        b.items.retain(|i| !gone.contains(&i.id.0));
        let stale: Vec<u64> = if removed.is_empty() { vec![] } else { coppercraft_pour::stale_since(b, &was).iter().map(|i| i.0).collect() };
        s.selection.retain(|x| !matches!(x, Sel::Board { board, id } if *board == a.board && gone.contains(id)));
        let mut out = json!({"removed": removed, "kept_nets": kept, "stale_pours": stale});
        if !left.is_empty() {
            let open = if kept.is_empty() { String::new() } else { format!(" Kept all tracks of {}, which would have lost a connection.", nets_word(kept.len())) };
            out["message"] = json!(format!("Removed {} tracks and arcs.{open} Left {} with fewer than two pads as they were, such as a mesh or a guard ring.", removed.len(), nets_word(left.len())));
        }
        Ok(out)
    });

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::pcb;
    use serde_json::json;
    use std::cell::Cell;
    use coppercraft_model::geom::Coord;

    thread_local!(pub(super) static WORK: Cell<usize> = const { Cell::new(0) });

    pub(super) fn tick(n: usize) {
        WORK.set(WORK.get() + n);
    }

    fn tracks(s: &Session) -> usize {
        s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count()
    }

    fn line(s: &mut Session, pts: serde_json::Value, net: &str) -> Vec<u64> {
        let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": pts, "width": "0.25mm", "net": net})).unwrap();
        r["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect()
    }

    fn board() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        s
    }

    #[test]
    fn gloss_joins_straight_pieces_and_leaves_corners() {
        let mut s = board();
        line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"], ["20mm", "5mm"], ["20mm", "10mm"]]), "A");
        line(&mut s, json!([["5mm", "20mm"], ["10mm", "20mm"]]), "B");
        line(&mut s, json!([["10mm", "20mm"], ["15mm", "20mm"]]), "B");
        assert_eq!(tracks(&s), 6);
        let r = s.run("pcb.route.glossing.gloss_net", json!({"net": "A"})).unwrap();
        assert_eq!(r["merged"], 2, "{r}");
        assert_eq!(tracks(&s), 4, "A is one straight track and the corner; B is untouched");
        assert!(s.run("pcb.route.glossing.gloss_net", json!({})).unwrap_err().to_string().contains("net"));
        s.run("pcb.route.glossing.gloss_all", json!({})).unwrap();
        assert_eq!(tracks(&s), 3);
        let r = s.run("pcb.route.glossing.gloss_all", json!({})).unwrap();
        assert_eq!(r["merged"], 0, "nothing left to do");
    }

    #[test]
    fn remove_loops_keeps_the_newer_route() {
        let mut s = board();
        for (at, name) in [("5mm", "TP1"), ("25mm", "TP2")] {
            s.run("pcb.place.pad", json!({"at": [at, "5mm"], "hole": "0.8mm", "name": name, "net": "N", "size": ["1.6mm", "1.6mm"]})).unwrap();
        }
        // Old route from (5,5) to (25,5) by a detour, then a new straight one: the detour goes.
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        let new = line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        // A separate net without a loop is left alone.
        line(&mut s, json!([["5mm", "30mm"], ["25mm", "30mm"]]), "M");
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        let mut gone: Vec<u64> = r["removed"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        gone.sort();
        assert_eq!(gone, old, "{r}");
        let left: Vec<u64> = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
        assert!(new.iter().all(|i| left.contains(i)));
        assert_eq!(tracks(&s), 2);
        assert_eq!(s.run("pcb.route.remove_loops", json!({})).unwrap()["removed"].as_array().unwrap().len(), 0);
    }

    fn unrouted(s: &mut Session) -> Vec<serde_json::Value> {
        let r = s.run("pcb.drc", json!({})).unwrap();
        r["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "unrouted").cloned().collect()
    }

    fn pad(s: &mut Session, name: &str, x: &str, y: &str) {
        s.run("pcb.place.pad", json!({"at": [x, y], "hole": "0.8mm", "name": name, "net": "N", "size": ["1.6mm", "1.6mm"]})).unwrap();
    }

    /// An old detour between TP1 and TP2 (left, top, right), a newer straight route, and a
    /// branch to TP3 that joins the middle of one side of the detour.
    fn detour_with_branch(branch: serde_json::Value, tp3: (&str, &str)) -> (Session, Vec<u64>) {
        let mut s = board();
        pad(&mut s, "TP1", "5mm", "5mm");
        pad(&mut s, "TP2", "25mm", "5mm");
        pad(&mut s, "TP3", tp3.0, tp3.1);
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, branch, "N");
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        (s, old)
    }

    #[test]
    fn remove_loops_keeps_what_a_branch_joins_part_way() {
        for (branch, tp3, keep) in [
            (json!([["15mm", "15mm"], ["15mm", "25mm"]]), ("15mm", "25mm"), 1),
            (json!([["5mm", "10mm"], ["1mm", "10mm"]]), ("1mm", "10mm"), 0),
            (json!([["25mm", "10mm"], ["30mm", "10mm"]]), ("30mm", "10mm"), 2),
        ] {
            let (mut s, old) = detour_with_branch(branch.clone(), tp3);
            assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
            let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
            assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new(), "{branch}: {r}");
            assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == old[keep]), "{branch}: {r}");
            assert!(!r["removed"].as_array().unwrap().is_empty(), "{branch}: the loop is still broken");
        }
    }

    #[test]
    fn remove_loops_keeps_a_track_through_a_pad_or_via() {
        for via in [false, true] {
            let mut s = board();
            pad(&mut s, "TP1", "5mm", "5mm");
            pad(&mut s, "TP2", "25mm", "5mm");
            // The old detour's top runs over a third pad, or a via with a bottom track to it.
            let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
            if via {
                pad(&mut s, "TP3", "15mm", "25mm");
                s.run("pcb.place.via", json!({"board": 0, "at": ["15mm", "15mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "N"})).unwrap();
                s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["15mm", "15mm"], ["15mm", "25mm"]], "width": "0.25mm", "net": "N"})).unwrap();
            } else {
                pad(&mut s, "TP3", "15mm", "15mm");
            }
            line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
            assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
            let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
            assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new(), "via {via}: {r}");
            assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == old[1]), "{r}");
            assert_eq!(r["removed"].as_array().unwrap().len(), 1, "via {via}: {r}");
        }
    }

    /// An old track through TP1 and TP2 that is also all that reaches TP3, by copper that no track
    /// end meets: a filled area at the track's far end or under its middle, or another track whose
    /// end overlaps the far end. The newer route between TP1 and TP2 must not cost TP3 its connection.
    #[test]
    fn remove_loops_keeps_a_track_that_only_touches_an_area_or_another_track() {
        for how in ["pour at the end", "fill under the middle", "track over the end"] {
            let mut s = board();
            pad(&mut s, "TP1", "5mm", "5mm");
            pad(&mut s, "TP2", "25mm", "5mm");
            let old = line(&mut s, json!([["5mm", "5mm"], ["35mm", "5mm"]]), "N");
            match how {
                "pour at the end" => {
                    pad(&mut s, "TP3", "42mm", "5mm");
                    s.run("pcb.pour.add", json!({"net": "N", "layer": "top", "points": [["32mm", "1mm"], ["46mm", "1mm"], ["46mm", "9mm"], ["32mm", "9mm"]], "settings": {"connect": "direct"}})).unwrap();
                }
                "fill under the middle" => {
                    pad(&mut s, "TP3", "15mm", "1.5mm");
                    s.run("pcb.place.fill", json!({"net": "N", "layer": "top", "a": ["14mm", "1mm"], "b": ["16mm", "5mm"]})).unwrap();
                }
                _ => {
                    pad(&mut s, "TP3", "42mm", "5mm");
                    line(&mut s, json!([["35.1mm", "5mm"], ["42mm", "5mm"]]), "N");
                }
            }
            line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
            assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new(), "{how}");
            let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
            assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new(), "{how}: {r}");
            assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == old[0]), "{how}: {r}");
        }
    }

    /// Copper under a loop does not keep the old route when the new one reaches that copper too.
    #[test]
    fn remove_loops_still_opens_a_loop_over_an_area() {
        let mut s = board();
        pad(&mut s, "TP1", "5mm", "5mm");
        pad(&mut s, "TP2", "25mm", "5mm");
        s.run("pcb.place.fill", json!({"net": "N", "layer": "top", "a": ["4mm", "4mm"], "b": ["6mm", "16mm"]})).unwrap();
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert_eq!(r["removed"], json!(old), "{r}");
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
    }

    #[test]
    fn remove_loops_names_the_pours_it_leaves_out_of_date() {
        let mut s = board();
        pad(&mut s, "TP1", "5mm", "5mm");
        pad(&mut s, "TP2", "25mm", "5mm");
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        let pour = s.run("pcb.pour.add", json!({"net": "N", "layer": "top", "points": [["4mm", "4mm"], ["7mm", "4mm"], ["7mm", "10mm"], ["4mm", "10mm"]], "settings": {"connect": "direct"}})).unwrap()["id"].as_u64().unwrap();
        assert!(coppercraft_pour::stale(&s.project.boards[0]).is_empty());
        s.refill_pours = true;
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert_eq!(r["removed"], json!(old), "{r}");
        assert_eq!(r["stale_pours"], json!([pour]), "{r}");
        assert!(coppercraft_pour::stale(&s.project.boards[0]).iter().any(|i| i.0 == pour));
    }

    #[test]
    fn remove_loops_tells_pads_face_to_face_apart() {
        let mut s = board();
        for (name, layer) in [("TOP", 0), ("BOT", 1)] {
            s.run("pcb.place.pad", json!({"at": ["5mm", "5mm"], "layer": layer, "name": name, "net": "GND", "size": ["1.6mm", "1.6mm"]})).unwrap();
        }
        // One route from the top pad to the bottom one: top track, via, bottom track. No loop.
        line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"]]), "GND");
        s.run("pcb.place.via", json!({"board": 0, "at": ["10mm", "5mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "GND"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["10mm", "5mm"], ["5mm", "5mm"]], "width": "0.25mm", "net": "GND"})).unwrap();
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert_eq!(r["removed"], json!([]));
        assert_eq!(tracks(&s), 2);
    }

    /// TP1 to TP2 on top, then a newer way: bottom track from TP1, a via in the middle that
    /// spans `vias`, and a top track on to TP2. Returns the old track.
    fn loop_through_vias(vias: &[(u8, u8)]) -> (Session, u64) {
        let mut s = board();
        s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
        pad(&mut s, "TP1", "5mm", "5mm");
        pad(&mut s, "TP2", "25mm", "5mm");
        let old = line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N")[0];
        s.run("pcb.place.line", json!({"board": 0, "layer": 3, "points": [["5mm", "5mm"], ["15mm", "15mm"]], "width": "0.25mm", "net": "N"})).unwrap();
        for &(from, to) in vias {
            let r = s.run("pcb.place.via", json!({"board": 0, "at": ["15mm", "15mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "N"})).unwrap();
            for i in &mut super::super::board_mut(&mut s, 0).unwrap().items {
                if i.id.0 == r["id"].as_u64().unwrap()
                    && let pcb::Kind::Via(v) = &mut i.kind
                {
                    (v.from, v.to) = (pcb::Layer::Copper(from), pcb::Layer::Copper(to));
                }
            }
        }
        line(&mut s, json!([["15mm", "15mm"], ["25mm", "5mm"]]), "N");
        (s, old)
    }

    #[test]
    fn remove_loops_knows_which_layers_a_blind_via_reaches() {
        // The via stops above the bottom track, so there is one connection and no loop.
        let (mut s, old) = loop_through_vias(&[(0, 1)]);
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == old), "{r}");
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
        // Stacked vias that together reach the bottom track do make a loop.
        for vias in [[(0, 2), (2, 3)], [(2, 3), (0, 2)]] {
            let (mut s, old) = loop_through_vias(&vias);
            let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
            assert_eq!(r["removed"], json!([old]), "{vias:?}: {r}");
        }
    }

    /// One short track from the pad of a part at 45 degrees: both its ends are in the pad's upright
    /// box, but only one is in the pad.
    #[test]
    fn remove_loops_keeps_a_short_track_beside_a_turned_pad() {
        let mut s = board();
        s.run("pcb.place.pad", json!({"at": ["10mm", "10mm"], "layer": 0, "name": "TP1", "net": "N", "size": ["2mm", "0.4mm"], "angle": 45})).unwrap();
        pad(&mut s, "TP2", "25mm", "10.6mm");
        line(&mut s, json!([["10mm", "10mm"], ["10.6mm", "9.4mm"]]), "N");
        line(&mut s, json!([["10.6mm", "9.4mm"], ["12mm", "9.4mm"], ["25mm", "10.6mm"]]), "N");
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert_eq!(r, json!({"removed": [], "kept_nets": [], "stale_pours": []}));
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
    }

    /// TP3's hole is not plated, so its sides are not joined, though the tracks at it look like part
    /// of a ring. Opening that ring would cut TP1 from TP2.
    #[test]
    fn remove_loops_leaves_a_net_it_would_open_and_names_it() {
        let mut s = board();
        pad(&mut s, "TP1", "5mm", "5mm");
        pad(&mut s, "TP2", "25mm", "5mm");
        pad(&mut s, "TP3", "15mm", "15mm");
        for i in &mut super::super::board_mut(&mut s, 0).unwrap().items {
            if let pcb::Kind::Pad(p) = &mut i.kind
                && p.name == "TP3"
                && let Some(h) = &mut p.hole
            {
                h.plated = false;
            }
        }
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, json!([["5mm", "5mm"], ["15mm", "15mm"]]), "N");
        s.run("pcb.place.line", json!({"board": 0, "layer": 1, "points": [["15mm", "15mm"], ["25mm", "5mm"]], "width": "0.25mm", "net": "N"})).unwrap();
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert_eq!(r, json!({"removed": [], "kept_nets": ["N"], "stale_pours": []}));
        assert_eq!(tracks(&s), 3);
        assert_eq!(unrouted(&mut s), Vec::<serde_json::Value>::new());
    }

    /// Copper made on purpose, on nets with no pad or one: a mesh, and a guard ring with and without
    /// vias. The connection check has nothing to compare there, so neither the command nor a new route
    /// across the copper may take any of it. A loop between pads on the same board still goes.
    #[test]
    fn remove_loops_leaves_nets_with_fewer_than_two_pads_alone() {
        let mut s = board();
        for (net, y) in [("MESH", 30), ("MESH1", 40)] {
            let at = |x: i32, up: i32| json!([format!("{}mm", 30 + 2 * x), format!("{}mm", y + 2 * up)]);
            for (k, j) in (0..4).flat_map(|k| (0..3).map(move |j| (k, j))) {
                line(&mut s, json!([at(j, k), at(j + 1, k)]), net);
                line(&mut s, json!([at(k, j), at(k, j + 1)]), net);
            }
        }
        for (net, y) in [("RING", 20), ("STITCHED", 32), ("RING1", 43)] {
            let (low, high) = (format!("{y}mm"), format!("{}mm", y + 5));
            line(&mut s, json!([["5mm", low], ["25mm", low], ["25mm", high], ["5mm", high], ["5mm", low]]), net);
        }
        // One pad each, plated through, so with copper on every layer.
        for (net, x, y) in [("MESH1", "30mm", "40mm"), ("RING1", "5mm", "43mm")] {
            s.run("pcb.place.pad", json!({"at": [x, y], "hole": "0.8mm", "name": net, "net": net, "size": ["1.6mm", "1.6mm"]})).unwrap();
        }
        for x in ["5mm", "25mm"] {
            s.run("pcb.place.via", json!({"board": 0, "at": [x, "32mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "STITCHED"})).unwrap();
        }
        let was = s.project.clone();
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert_eq!(r["removed"], json!([]), "{r}");
        assert_eq!(r["message"], "Removed 0 tracks and arcs. Left 5 nets with fewer than two pads as they were, such as a mesh or a guard ring.");
        assert_eq!(s.project, was);
        let r = s.run("pcb.route.remove_loops", json!({"net": "RING"})).unwrap();
        assert!(r["message"].as_str().unwrap().contains("Left 1 net with fewer than two pads"), "{r}");
        for (from, mid, to) in [(["32mm", "32mm"], ["33mm", "33mm"], ["34mm", "32mm"]), (["32mm", "42mm"], ["33mm", "43mm"], ["34mm", "42mm"]), (["5mm", "20mm"], ["15mm", "23mm"], ["25mm", "20mm"]), (["5mm", "43mm"], ["15mm", "46mm"], ["25mm", "43mm"])] {
            let r = s.run("pcb.route.interactive", json!({"from": from, "layer": 0, "mode": "ignore", "remove_loops": true, "to_points": [mid, to]})).unwrap();
            assert_eq!(r["replaced"], json!([]), "{r}");
            assert!(was.boards[0].items.iter().all(|i| s.project.boards[0].items.contains(i)), "{r}");
            s.undo();
        }
        pad(&mut s, "TP1", "5mm", "5mm");
        pad(&mut s, "TP2", "25mm", "5mm");
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        let mut gone: Vec<u64> = r["removed"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        gone.sort();
        assert_eq!(gone, old, "{r}");
        assert!(r["message"].as_str().unwrap().starts_with("Removed 3 tracks and arcs. Left 5 nets"), "{r}");
    }

    /// TP1, TP2 and TP3 in a row, joined by a way with a corner over the first gap and then a newer
    /// straight one through all, and copper that is no route between them. Returns the ids of the
    /// way with the corner and of the other copper.
    fn row(extra: &str) -> (Session, Vec<u64>, Vec<u64>) {
        let mut s = board();
        for (name, x) in [("TP1", "5mm"), ("TP2", "25mm"), ("TP3", "45mm")] {
            pad(&mut s, name, x, "5mm");
        }
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"], ["45mm", "5mm"]]), "N");
        let ring = |x: &str, y: &str| json!([[x, y], [x, "20mm"], ["48mm", "20mm"], ["48mm", "30mm"], ["30mm", "30mm"], ["30mm", "20mm"], [x, "20mm"]]);
        let ids = match extra {
            "ring at a pad" => line(&mut s, ring("45mm", "5mm"), "N"),
            "ring part-way along a track" => line(&mut s, ring("35mm", "5mm"), "N"),
            // Its corner is on the track itself, with one end a little past it.
            "ring with its corner on a track" => line(&mut s, json!([["35mm", "4.95mm"], ["35mm", "20mm"], ["40mm", "20mm"], ["35.1mm", "5.1mm"]]), "N"),
            "ring with its corner in a pad" => line(&mut s, json!([["45.3mm", "4.7mm"], ["45.3mm", "20mm"], ["40mm", "20mm"], ["44.6mm", "5.2mm"]]), "N"),
            "island" => (0..12).flat_map(|k| {
                let at = |a: i32, b: i32| if k % 2 == 0 { json!([format!("{}mm", 30 + 2 * a), format!("{}mm", 30 + 2 * b)]) } else { json!([format!("{}mm", 30 + 2 * b), format!("{}mm", 30 + 2 * a)]) };
                line(&mut s, json!([at(k / 2 % 3, k / 6), at(k / 2 % 3 + 1, k / 6)]), "N")
            }).collect(),
            "stub" => line(&mut s, json!([["35mm", "5mm"], ["35mm", "10mm"], ["40mm", "10mm"]]), "N"),
            _ => vec![],
        };
        (s, old, ids)
    }

    const ON_PURPOSE: [&str; 7] = ["", "ring at a pad", "ring part-way along a track", "ring with its corner on a track", "ring with its corner in a pad", "island", "stub"];

    fn ids(r: &serde_json::Value) -> Vec<u64> {
        let mut ids: Vec<u64> = r.as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect();
        ids.sort();
        ids
    }

    #[test]
    fn remove_loops_takes_only_second_routes_between_pads() {
        for extra in ON_PURPOSE {
            let (mut s, old, _) = row(extra);
            let was = s.project.clone();
            let open = unrouted(&mut s);
            let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
            assert_eq!(ids(&r["removed"]), old, "{extra}: {r}");
            assert_eq!(unrouted(&mut s), open, "{extra}");
            let once = s.project.clone();
            s.undo();
            assert!(s.project == was, "{extra}: undo");
            s.redo();
            assert_eq!(s.run("pcb.route.remove_loops", json!({})).unwrap()["removed"], json!([]), "{extra}");
            assert!(s.project == once, "{extra}: a second run");
        }
    }

    /// A new route replaces the old one between its ends, not the other copper or a loop elsewhere.
    #[test]
    fn a_new_route_takes_only_the_loop_it_closes() {
        for extra in ON_PURPOSE {
            let (mut s, old, mine) = row(extra);
            let way = [json!(["35mm", "2mm"]), json!(["45mm", "5mm"])];
            let r = s.run("pcb.route.interactive", json!({"from": ["25mm", "5mm"], "layer": 0, "width": "0.25mm", "mode": "ignore", "remove_loops": true, "to_points": way})).unwrap();
            let left: Vec<u64> = s.project.boards[0].items.iter().map(|i| i.id.0).collect();
            assert!(old.iter().chain(&mine).all(|i| left.contains(i)), "{extra}: {r}");
            assert_eq!(unrouted(&mut s).len(), 0, "{extra}");
            // Of the track between the pads only the piece to what hangs on it is left.
            let ends = |i: &pcb::Item| if let pcb::Kind::Track { a, b, .. } = i.kind { Some([a.x.min(b.x), a.x.max(b.x), a.y.max(b.y)]) } else { None };
            let piece: Vec<_> = s.project.boards[0].items.iter().filter(|i| r["replaced"].as_array().unwrap().contains(&json!(i.id.0))).filter_map(|i| ends(i)).collect();
            assert_eq!(r["replaced"].as_array().unwrap().len(), 1, "{extra}: {r}");
            let hung = matches!(extra, "ring part-way along a track" | "ring with its corner on a track" | "stub");
            assert_eq!(piece.len(), usize::from(hung), "{extra}: {piece:?}");
            assert!(piece.iter().all(|p| p[1] - p[0] <= 10_100_000 && p[2] == 5_000_000), "{extra}: {piece:?}");
        }
    }

    fn width_of(s: &Session, id: u64) -> Coord {
        s.project.boards[0].items.iter().find(|i| i.id.0 == id).and_then(|i| match i.kind {
            pcb::Kind::Track { width, .. } | pcb::Kind::Arc { width, .. } => Some(width),
            _ => None,
        }).unwrap()
    }

    fn wide_rule(s: &mut Session, net: &str, min: &str, preferred: &str, max: &str) {
        s.run("rules.set", json!({"name": format!("Wide {net}"), "kind": "Width", "scope1": format!("InNet('{net}')"), "values": {"MINLIMIT": min, "PREFEREDWIDTH": preferred, "MAXLIMIT": max}})).unwrap();
    }

    /// Two 0.254 mm tracks 0.55 mm apart with 0.3 mm pads at their ends: the first can widen to
    /// 0.5 mm before its copper is 0.15 mm from the pads of the second.
    fn adjacent_tracks(s: &mut Session) -> (u64, u64) {
        let add = |s: &mut Session, pts: serde_json::Value, net: &str| {
            s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": pts, "width": "0.254mm", "net": net})).unwrap()["ids"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap()).collect::<Vec<_>>()
        };
        let a = add(s, json!([["5mm", "10mm"], ["20mm", "10mm"]]), "A")[0];
        let b = add(s, json!([["5mm", "10.55mm"], ["20mm", "10.55mm"]]), "B")[0];
        for (name, x, y, net) in [("1", "5mm", "10mm", "A"), ("2", "20mm", "10mm", "A"), ("1", "5mm", "10.55mm", "B"), ("2", "20mm", "10.55mm", "B")] {
            s.run("pcb.place.pad", json!({"at": [x, y], "size": ["0.3mm", "0.3mm"], "name": name, "net": net})).unwrap();
        }
        (a, b)
    }

    fn clearance_faults(s: &mut Session) -> Vec<serde_json::Value> {
        let r = s.run("pcb.drc", json!({})).unwrap();
        r["violations"].as_array().unwrap().iter().filter(|v| matches!(v["kind"].as_str(), Some("clearance" | "short" | "edge_clearance" | "keep_out"))).cloned().collect()
    }

    #[test]
    fn locked_copper_is_not_smoothed_retraced_or_looped_away() {
        let mut s = board();
        let ids = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"], ["15mm", "5mm"]]), "A");
        s.run("pcb.lock", json!({"items": [json!({"in": "board", "board": 0, "id": ids[0]})]})).unwrap();
        let r = s.run("pcb.route.glossing.gloss_all", json!({})).unwrap();
        assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == ids[0]), "{r}");
        assert!(!r["removed"].as_array().unwrap().contains(&json!(ids[0])), "{r}");

        let mut s = board();
        let ids = line(&mut s, json!([["5mm", "5mm"], ["20mm", "5mm"]]), "A");
        s.run("pcb.lock", json!({"items": [json!({"in": "board", "board": 0, "id": ids[0]})]})).unwrap();
        let r = s.run("pcb.route.retrace_selected", json!({"items": ids})).unwrap();
        assert_eq!(r["changed"], 0, "{r}");
        let width = s.project.boards[0].items.iter().find_map(|i| if let pcb::Kind::Track { width, .. } = i.kind { Some(width) } else { None });
        assert_eq!(width, Some(250_000), "{r}");

        let mut s = board();
        for (at, name) in [("5mm", "TP1"), ("25mm", "TP2")] {
            s.run("pcb.place.pad", json!({"at": [at, "5mm"], "hole": "0.8mm", "name": name, "net": "N", "size": ["1.6mm", "1.6mm"]})).unwrap();
        }
        let old = line(&mut s, json!([["5mm", "5mm"], ["5mm", "15mm"], ["25mm", "15mm"], ["25mm", "5mm"]]), "N");
        line(&mut s, json!([["5mm", "5mm"], ["25mm", "5mm"]]), "N");
        s.run("pcb.lock", json!({"items": [json!({"in": "board", "board": 0, "id": old[0]})]})).unwrap();
        let r = s.run("pcb.route.remove_loops", json!({})).unwrap();
        assert!(s.project.boards[0].items.iter().any(|i| i.id.0 == old[0]), "{r}");
        assert!(!r["removed"].as_array().unwrap().contains(&json!(old[0])), "{r}");
    }

    #[test]
    fn retrace_sets_the_rule_width() {
        let mut s = board();
        let ids = line(&mut s, json!([["5mm", "5mm"], ["20mm", "5mm"]]), "A");
        assert!(s.run("pcb.route.retrace_selected", json!({})).unwrap_err().to_string().contains("select the tracks"));
        let r = s.run("pcb.route.retrace_selected", json!({"items": ids})).unwrap();
        assert_eq!(r["tracks"], 1);
        let w = width_of(&s, ids[0]);
        assert_eq!(r["changed"] == 1, w != 250_000, "{r} {w}");
    }

    #[test]
    fn retrace_width_choices_follow_the_rule() {
        let mut s = board();
        let ids = line(&mut s, json!([["5mm", "5mm"], ["20mm", "5mm"]]), "A");
        s.run("rules.set", json!({"name": "Wide A", "kind": "Width", "scope1": "InNet('A')", "values": {"MINLIMIT": "0.2mm", "PREFEREDWIDTH": "0.4mm", "MAXLIMIT": "0.6mm"}})).unwrap();
        let run = |s: &mut Session, width: &str| s.run("pcb.route.retrace_selected", json!({"items": ids.clone(), "width": width})).unwrap();
        let r = s.run("pcb.route.retrace_selected", json!({"items": ids})).unwrap();
        assert_eq!((width_of(&s, ids[0]), r["changed"].as_u64().unwrap()), (400_000, 1), "{r}");
        run(&mut s, "min");
        assert_eq!(width_of(&s, ids[0]), 200_000);
        run(&mut s, "max");
        assert_eq!(width_of(&s, ids[0]), 600_000);
        run(&mut s, "0.3mm");
        assert_eq!(width_of(&s, ids[0]), 300_000);
        let r = run(&mut s, "current");
        assert_eq!((width_of(&s, ids[0]), r["changed"].as_u64().unwrap()), (300_000, 0), "{r}");
        for bad in ["thick", "0mm", "-0.2mm"] {
            let e = s.run("pcb.route.retrace_selected", json!({"items": ids, "width": bad})).unwrap_err().to_string();
            assert!(e.contains("length above zero"), "{bad}: {e}");
        }
    }

    #[test]
    fn retrace_uses_the_pair_rule_for_a_pair_net() {
        let mut s = board();
        let plus = line(&mut s, json!([["5mm", "5mm"], ["10mm", "5mm"]]), "D+");
        line(&mut s, json!([["5mm", "10mm"], ["10mm", "10mm"]]), "D-");
        s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"TOPLAYER_MINWIDTH": "0.15mm", "TOPLAYER_PREFWIDTH": "0.2mm", "TOPLAYER_MAXWIDTH": "0.3048mm"}})).unwrap();
        let run = |s: &mut Session, width: &str| s.run("pcb.route.retrace_selected", json!({"items": plus.clone(), "width": width})).unwrap();
        run(&mut s, "preferred");
        assert_eq!(width_of(&s, plus[0]), 200_000);
        run(&mut s, "min");
        assert_eq!(width_of(&s, plus[0]), 150_000);
        run(&mut s, "max");
        assert_eq!(width_of(&s, plus[0]), 304_800);
    }

    #[test]
    fn retrace_narrows_a_track_that_would_violate_clearance() {
        let mut s = board();
        let (a, _) = adjacent_tracks(&mut s);
        wide_rule(&mut s, "A", "0.2mm", "0.6mm", "0.8mm");
        assert_eq!(s.run("pcb.drc", json!({})).unwrap()["violations"], json!([]), "clean before");
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a]})).unwrap();
        let w = width_of(&s, a);
        assert!((254_000..600_000).contains(&w), "{r} {w}");
        assert_eq!(r["narrowed"], json!([a]), "{r}");
        assert_eq!(s.run("pcb.drc", json!({})).unwrap()["violations"], json!([]), "clean after");
    }

    #[test]
    fn retrace_takes_the_largest_width_that_fits_and_undoes() {
        let mut s = board();
        let (a, b) = adjacent_tracks(&mut s);
        wide_rule(&mut s, "A", "0.2mm", "0.6mm", "0.8mm");
        assert!(clearance_faults(&mut s).is_empty(), "clean before");
        let before = s.project.clone();
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a]})).unwrap();
        assert_eq!(width_of(&s, a), 500_000, "{r}");
        assert_eq!(width_of(&s, b), 254_000, "the other net stays put, {r}");
        assert_eq!((r["tracks"].as_u64().unwrap(), r["changed"].as_u64().unwrap()), (1, 1), "{r}");
        assert_eq!(r["narrowed"], json!([a]), "{r}");
        assert!(clearance_faults(&mut s).is_empty(), "clean after");
        let after = s.project.clone();
        s.undo();
        assert!(s.project == before, "undo restores the old width");
        s.redo();
        assert!(s.project == after, "redo puts the narrowed width back");
    }

    #[test]
    fn retrace_fits_against_the_board_edge() {
        let mut s = board();
        let a = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "0.5mm"], ["20mm", "0.5mm"]], "width": "0.254mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap();
        for (name, x) in [("1", "5mm"), ("2", "20mm")] {
            s.run("pcb.place.pad", json!({"at": [x, "0.5mm"], "size": ["0.3mm", "0.3mm"], "name": name, "net": "A"})).unwrap();
        }
        wide_rule(&mut s, "A", "0.2mm", "0.6mm", "0.8mm");
        assert!(clearance_faults(&mut s).is_empty(), "clean before");
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a]})).unwrap();
        assert_eq!(width_of(&s, a), 400_000, "{r}");
        assert_eq!(r["narrowed"], json!([a]), "{r}");
        assert!(clearance_faults(&mut s).is_empty(), "clean after");
    }

    #[test]
    fn retrace_fits_against_a_keepout_line() {
        let mut s = board();
        let a = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", "10mm"], ["20mm", "10mm"]], "width": "0.254mm", "net": "A"})).unwrap()["ids"][0].as_u64().unwrap();
        for (name, x) in [("1", "5mm"), ("2", "20mm")] {
            s.run("pcb.place.pad", json!({"at": [x, "10mm"], "size": ["0.3mm", "0.3mm"], "name": name, "net": "A"})).unwrap();
        }
        s.run("pcb.place.fill", json!({"board": 0, "layer": "keepout", "a": ["5mm", "10.45mm"], "b": ["20mm", "10.55mm"]})).unwrap();
        wide_rule(&mut s, "A", "0.2mm", "0.8mm", "1mm");
        assert!(clearance_faults(&mut s).is_empty(), "clean before");
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a]})).unwrap();
        assert_eq!(width_of(&s, a), 600_000, "{r}");
        assert_eq!(r["narrowed"], json!([a]), "{r}");
        assert!(clearance_faults(&mut s).is_empty(), "clean after");
    }

    #[test]
    fn retrace_arcs_follow_the_width_and_narrow_to_the_largest_fit() {
        let mut s = board();
        let a = s.run("pcb.place.arc", json!({"board": 0, "layer": 0, "centre": ["15mm", "15mm"], "radius": "4mm", "start": 0, "end": 90, "width": "0.25mm", "net": "A"})).unwrap()["id"].as_u64().unwrap();
        wide_rule(&mut s, "A", "0.2mm", "0.4mm", "0.6mm");
        for (width, want) in [("min", 200_000), ("preferred", 400_000), ("max", 600_000), ("0.3mm", 300_000)] {
            let r = s.run("pcb.route.retrace_selected", json!({"items": [a], "width": width})).unwrap();
            assert_eq!(width_of(&s, a), want, "{width}: {r}");
            assert_eq!(r["narrowed"], json!([]), "{width}: {r}");
        }
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a], "width": "current"})).unwrap();
        assert_eq!(r["changed"], 0, "{r}");
        // Back to 0.25 mm, then a track 0.5 mm above the arc's top end limits it to 0.45 mm.
        s.run("pcb.route.retrace_selected", json!({"items": [a], "width": "0.25mm"})).unwrap();
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "19.5mm"], ["20mm", "19.5mm"]], "width": "0.25mm", "net": "B"})).unwrap();
        wide_rule(&mut s, "A", "0.2mm", "0.8mm", "1mm");
        assert!(clearance_faults(&mut s).is_empty(), "clean before");
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a]})).unwrap();
        assert_eq!(width_of(&s, a), 450_000, "{r}");
        assert_eq!(r["narrowed"], json!([a]), "{r}");
        assert!(clearance_faults(&mut s).is_empty(), "clean after");
    }

    #[test]
    fn retrace_exact_width_may_be_outside_the_rule() {
        let mut s = board();
        let id = line(&mut s, json!([["5mm", "10mm"], ["20mm", "10mm"]]), "A");
        let id = id[0];
        wide_rule(&mut s, "A", "0.2mm", "0.3mm", "0.5mm");
        let widths = |s: &mut Session| s.run("pcb.drc", json!({})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "width").count();
        let r = s.run("pcb.route.retrace_selected", json!({"items": [id], "width": "5mm"})).unwrap();
        assert_eq!(width_of(&s, id), 5_000_000, "{r}");
        assert_eq!(r["narrowed"], json!([]), "{r}");
        assert!(widths(&mut s) >= 1, "a 5 mm track breaks the 0.5 mm maximum");
        let r = s.run("pcb.route.retrace_selected", json!({"items": [id], "width": "0.05mm"})).unwrap();
        assert_eq!(width_of(&s, id), 50_000, "{r}");
        assert!(widths(&mut s) >= 1, "a 0.05 mm track breaks the 0.2 mm minimum");
    }

    #[test]
    fn retrace_uses_the_selection_and_leaves_vias_alone() {
        let mut s = board();
        let t = line(&mut s, json!([["5mm", "5mm"], ["20mm", "5mm"]]), "A")[0];
        let via = s.run("pcb.place.via", json!({"board": 0, "at": ["25mm", "10mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap()["id"].as_u64().unwrap();
        for id in [t, via] {
            s.run("edit.select.toggle_selection", json!({"item": {"in": "board", "board": 0, "id": id}})).unwrap();
        }
        wide_rule(&mut s, "A", "0.2mm", "0.4mm", "0.6mm");
        let r = s.run("pcb.route.retrace_selected", json!({})).unwrap();
        assert_eq!((r["tracks"].as_u64().unwrap(), r["changed"].as_u64().unwrap()), (1, 1), "{r}");
        assert_eq!(width_of(&s, t), 400_000, "{r}");
        let diameter = s.project.boards[0].items.iter().find(|i| i.id.0 == via).and_then(|i| match i.kind { pcb::Kind::Via(ref v) => Some(v.diameter), _ => None }).unwrap();
        assert_eq!(diameter, 600_000, "vias are left alone");
        s.run("edit.select.toggle_selection", json!({"item": {"in": "board", "board": 0, "id": t}})).unwrap();
        let before = s.project.clone();
        let e = s.run("pcb.route.retrace_selected", json!({})).unwrap_err().to_string();
        assert!(e.contains("select the tracks"), "{e}");
        assert!(s.project == before);
    }

    #[test]
    fn retrace_refuses_bad_input_and_changes_nothing() {
        let mut s = board();
        let ids = line(&mut s, json!([["5mm", "5mm"], ["20mm", "5mm"]]), "A");
        let before = s.project.clone();
        let undo = s.history().0.len();
        let bad = [
            (json!({"items": ids.clone(), "width": "thick"}), "length above zero"),
            (json!({"items": ids.clone(), "width": "0mm"}), "length above zero"),
            (json!({"items": ids.clone(), "width": "-0.2mm"}), "length above zero"),
            (json!({"items": ids.clone(), "width": 0}), "length above zero"),
            (json!({"items": ids.clone(), "width": -1000}), "length above zero"),
            (json!({"items": ids.clone(), "width": true}), "length above zero"),
            (json!({"items": ids.clone(), "width": []}), "length above zero"),
            (json!({"items": ids.clone(), "width": {}}), "length above zero"),
            (json!({"items": ids.clone(), "board": 9}), "no board 9"),
            (json!({"items": []}), "select the tracks"),
            (json!({"items": [999_999]}), "select the tracks"),
        ];
        for (params, want) in &bad {
            let e = s.run("pcb.route.retrace_selected", params.clone()).unwrap_err().to_string();
            assert!(e.contains(*want), "{params}: {e}");
            assert!(s.project == before, "{params}: changed on refusal");
            assert_eq!(s.history().0.len(), undo, "{params}: undo step added on refusal");
        }
    }

    #[test]
    fn retraced_neighbours_see_each_others_new_width() {
        let mut s = board();
        let a = line(&mut s, json!([["5mm", "10mm"], ["20mm", "10mm"]]), "A")[0];
        let b = line(&mut s, json!([["5mm", "10.6mm"], ["20mm", "10.6mm"]]), "B")[0];
        s.run("pcb.pour.add", json!({"board": 0, "layer": 0, "points": [["2mm", "5mm"], ["25mm", "5mm"], ["25mm", "15mm"], ["2mm", "15mm"]]})).unwrap();
        for net in ["A", "B"] {
            s.run("rules.set", json!({"name": format!("Wide {net}"), "kind": "Width", "scope1": format!("InNet('{net}')"), "values": {"MINLIMIT": "0.2mm", "PREFEREDWIDTH": "0.8mm", "MAXLIMIT": "1mm"}})).unwrap();
        }
        let r = s.run("pcb.route.retrace_selected", json!({"items": [a, b]})).unwrap();
        let (wa, wb) = (width_of(&s, a), width_of(&s, b));
        // The first takes the room there is, and the second is checked against that width.
        assert!(wa > 250_000, "{r} {wa}");
        // 0.6 mm between their middles, less the 0.15 mm clearance, is all the two half widths may take.
        assert!(600_000 - (wa + wb) / 2 >= 150_000, "{r} {wa} {wb}");
        assert!(wa % 1000 == 0 && wb % 1000 == 0 && wa >= 250_000 && wb >= 250_000, "{wa} {wb}");
        assert!(!r["narrowed"].as_array().unwrap().is_empty(), "{r}");
    }
}
