//! Loop removal as it was before it was made fast: every question is answered from scratch. The
//! tests hold the fast code to its answers. Nothing else uses it. It takes a pad for its upright
//! box, so it is right only where the pads are rectangles square to the board.

use super::auto::{Cut, Cuts, cut_left, hits_arc, on_arc};
use coppercraft_drc::ItemRef;
use coppercraft_drc::world::{Shape, World};
use coppercraft_model::geom::{Arc, Coord, Point, Rect, distance_to_segment};
use coppercraft_model::{Id, pcb};
use std::collections::{BTreeMap, BTreeSet};

thread_local!(
    /// Join a track to the pad, via or point where a track it touches ends, though it may not reach
    /// that itself. This opened nets.
    pub(super) static OLD_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
);

/// The pad and via payloads only tell nodes apart.
#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
enum Node {
    Pad(usize),
    Via(u64),
    Free(pcb::Layer, Point),
}

/// One net's routing as a graph: tracks and arcs are edges between their end nodes (a pad they
/// end in, a via they end on, or the point where track ends meet).
struct Graph {
    nodes: Vec<Node>,
    /// Item id, end nodes, and for straight tracks the end points.
    edges: Vec<(u64, [usize; 2], Option<[Point; 2]>)>,
    /// Per edge, its copper.
    runs: Vec<Run>,
    /// Each pad's layer (none or MultiLayer: every layer) and copper box.
    pads: Vec<(Option<pcb::Layer>, Rect)>,
    vias: Vec<Hole>,
    /// Vias that lead nowhere but to tracks: removing routing may take them along.
    loose: BTreeSet<usize>,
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

    fn covers(&self, p: Point) -> bool {
        ((p.x - self.at.x) as f64).hypot((p.y - self.at.y) as f64) <= self.radius as f64
    }
}

/// The net's vias; ones that touch and share a layer get one node.
fn holes(b: &pcb::Board, net: pcb::NetId) -> Vec<Hole> {
    let index = |l: pcb::Layer, or: u8| if let pcb::Layer::Copper(i) = l { i } else { or };
    let mut holes: Vec<Hole> = b.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| match &i.kind {
        pcb::Kind::Via(v) => {
            let (a, z) = (index(v.from, 0), index(v.to, u8::MAX));
            Some(Hole { id: i.id.0, node: i.id.0, at: v.at, radius: v.diameter / 2, span: (a.min(z), a.max(z)) })
        }
        _ => None,
    }).collect();
    let mut parent: Vec<usize> = (0..holes.len()).collect();
    for i in 0..holes.len() {
        for j in i + 1..holes.len() {
            let (a, c) = (&holes[i], &holes[j]);
            if (a.covers(c.at) || c.covers(a.at)) && a.span.0 <= c.span.1 && c.span.0 <= a.span.1 {
                let (x, y) = (find(&mut parent, i), find(&mut parent, j));
                parent[x] = y;
            }
        }
    }
    let mut lowest = std::collections::BTreeMap::new();
    for (i, h) in holes.iter().enumerate() {
        let n = lowest.entry(find(&mut parent, i)).or_insert(h.node);
        *n = h.node.min(*n);
    }
    for (i, h) in holes.iter_mut().enumerate() {
        h.node = lowest[&find(&mut parent, i)];
    }
    holes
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

/// Whether a pad on `pad` has copper on layer `l`.
fn on(pad: Option<pcb::Layer>, l: pcb::Layer) -> bool {
    pad.is_none_or(|p| p == l || p == pcb::Layer::MultiLayer)
}

fn graph(b: &pcb::Board, net: pcb::NetId) -> Graph {
    let pads: Vec<(Option<pcb::Layer>, Rect)> = super::super::selmore::pieces(b, 0).into_iter().filter_map(|(p, _)| Some((p.layer, p.pad?))).collect();
    let vias = holes(b, net);
    let nodes = vias.iter().map(|v| v.node).collect::<BTreeSet<_>>().into_iter().map(Node::Via).collect();
    let mut g = Graph { nodes, edges: vec![], runs: vec![], pads: pads.clone(), vias: vec![], loose: BTreeSet::new() };
    let node = |g: &mut Graph, p: Point, l: pcb::Layer| -> usize {
        let key = if let Some(k) = pads.iter().position(|(pl, r)| on(*pl, l) && r.contains(p)) {
            Node::Pad(k)
        } else if let Some(v) = vias.iter().find(|v| v.reaches(l) && v.covers(p)) {
            Node::Via(v.node)
        } else {
            g.nodes.iter().find(|n| matches!(n, Node::Free(nl, q) if *nl == l && near(*q, p))).copied().unwrap_or(Node::Free(l, p))
        };
        g.nodes.iter().position(|n| *n == key).unwrap_or_else(|| {
            g.nodes.push(key);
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
fn part_way(b: &pcb::Board, world: &World, net: pcb::NetId, g: &mut Graph) -> Vec<Vec<usize>> {
    let runs = std::mem::take(&mut g.runs);
    let pad_obj = |k: &ItemRef| match k {
        ItemRef::Item(id) => b.items.iter().any(|i| i.id == *id && matches!(i.kind, pcb::Kind::Pad(_))),
        _ => true,
    };
    let solid: Vec<_> = world.objs.iter().filter(|o| o.net == Some(net) && pad_obj(&o.key)).filter_map(|o| Some((o, g.pads.iter().position(|(pl, r)| pl.is_none_or(|pl| pl == pcb::Layer::MultiLayer || world.layer_pos(pl) == Some(o.layer)) && r.contains(o.shape.bbox.centre()))?))).collect();
    let mut mids = vec![vec![]; runs.len()];
    for (e, run) in runs.iter().enumerate() {
        for (other, r) in runs.iter().enumerate().filter(|(o, r)| *o != e && r.layer == run.layer && r.bbox.intersects(&run.bbox)) {
            for (p, n) in [(r.line[0], g.edges[other].1[0]), (r.line[r.line.len() - 1], g.edges[other].1[1])] {
                let least = || runs.iter().zip(&g.edges).filter(|(_, e)| e.1.contains(&n)).map(|(r, _)| r.width).min().unwrap_or(0);
                let short = || g.edges[e].1.iter().any(|&m| runs.iter().zip(&g.edges).any(|(r, e)| (e.1 == [m, n] || e.1 == [n, m]) && r.is_short()) && [m, n].iter().all(|k| matches!(g.nodes[*k], Node::Free(..)) && g.edges.iter().flat_map(|e| e.1).filter(|x| x == k).count() == 2));
                if run.joined_at(p, r.width) && !short() && (OLD_LINKS.get() || matches!(g.nodes[n], Node::Free(..)) && run.distance(p) <= (run.width + least()) as f64 / 2.0) {
                    mids[e].push(n);
                }
            }
        }
        for v in &g.vias {
            if v.reaches(run.layer) && run.bbox.intersects(&Rect::new(v.at, v.at).inflate(v.radius)) && run.distance(v.at) <= v.radius as f64 + run.width as f64 / 2.0 {
                mids[e].extend(g.nodes.iter().position(|n| *n == Node::Via(v.node)));
            }
        }
        let layer = world.layer_pos(run.layer);
        for (o, k) in &solid {
            if Some(o.layer) == layer && run.bbox.intersects(&o.shape.bbox) && run.line.windows(2).any(|w| coppercraft_drc::world::distance(&Shape::capsule(w[0], w[1], run.width), &o.shape).0 < 0.5) {
                let n = g.nodes.iter().position(|n| *n == Node::Pad(*k)).unwrap_or_else(|| {
                    g.nodes.push(Node::Pad(*k));
                    g.nodes.len() - 1
                });
                mids[e].push(n);
            }
        }
    }
    // Two tracks crossing are joined where they cross.
    for i in 0..runs.len() {
        for j in i + 1..runs.len() {
            let (r, q) = (&runs[i], &runs[j]);
            if r.layer != q.layer || !r.bbox.intersects(&q.bbox) {
                continue;
            }
            let x = r.line.windows(2).flat_map(|a| q.line.windows(2).filter_map(|c| crossing(a[0], a[1], c[0], c[1]))).next();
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
    ends: Vec<(usize, usize)>,
    /// How many nodes there are, and how many things in all.
    nodes: usize,
    count: usize,
}

impl Touching {
    fn new(b: &pcb::Board, world: &World, net: pcb::NetId, g: &Graph) -> Touching {
        let routing: BTreeSet<_> = b.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_) | pcb::Kind::Pad(_))).map(|i| i.id).collect();
        let copper: Vec<_> = world.objs.iter().filter(|o| o.net == Some(net)).collect();
        let areas: Vec<_> = copper.iter().filter(|o| !o.is_pad && !matches!(&o.key, ItemRef::Item(id) if routing.contains(id))).collect();
        let touch = |a: &Shape, b: &Shape| a.bbox.intersects(&b.bbox) && coppercraft_drc::world::distance(a, b).0 < 0.5;
        let (edges, first) = (g.nodes.len(), g.nodes.len() + g.edges.len());
        let shapes: Vec<(Option<usize>, Vec<Shape>)> = g.runs.iter().map(|r| (world.layer_pos(r.layer), r.line.windows(2).map(|w| Shape::capsule(w[0], w[1], r.width)).collect())).collect();
        let mut of = vec![vec![]; g.runs.len()];
        for (e, (layer, shape)) in shapes.iter().enumerate() {
            for (o, (other, r)) in shapes.iter().zip(&g.runs).enumerate().skip(e + 1) {
                if other.0 == *layer && r.bbox.intersects(&g.runs[e].bbox) && shape.iter().any(|a| other.1.iter().any(|z| touch(a, z))) {
                    of[e].push(edges + o);
                    of[o].push(edges + e);
                }
            }
            of[e].extend(areas.iter().enumerate().filter(|(_, a)| Some(a.layer) == *layer && shape.iter().any(|s| touch(s, &a.shape))).map(|(k, _)| first + k));
        }
        let mut ends = vec![];
        for (n, node) in g.nodes.iter().enumerate() {
            let on_node = |o: &coppercraft_drc::world::Copper| {
                let at = o.shape.bbox.centre();
                match node {
                    Node::Pad(k) => o.is_pad && on(g.pads[*k].0, world.layers[o.layer]) && g.pads[*k].1.contains(at),
                    Node::Via(v) => !o.is_pad && matches!(&o.key, ItemRef::Item(id) if routing.contains(id)) && g.vias.iter().any(|h| h.node == *v && h.at == at),
                    Node::Free(..) => false,
                }
            };
            for o in copper.iter().filter(|o| on_node(o)) {
                ends.extend(areas.iter().enumerate().filter(|(_, a)| a.layer == o.layer && touch(&o.shape, &a.shape)).map(|(k, _)| (first + k, n)));
            }
        }
        Touching { of, ends, nodes: edges, count: first + areas.len() }
    }

    /// Whether all that track `e` touches still reaches `to`, a node it leads to, without it.
    fn holds(&self, joins: &[Vec<usize>], gone: &[bool], e: usize, to: Option<usize>, jog: &dyn Fn(usize) -> bool) -> bool {
        let edges = self.nodes;
        // A jog where `e` leads that touches only what leads there too is held by the pad or via there.
        let held = |x: usize| x < edges + joins.len() && jog(x - edges) && joins[e].contains(&joins[x - edges][0]) && self.of[x - edges].iter().all(|&y| y < edges + joins.len() && joins[y - edges].contains(&joins[x - edges][0]));
        let left = |x: usize| x < edges || x >= edges + joins.len() || x - edges != e && !gone[x - edges];
        let mut parent: Vec<usize> = (0..self.count).collect();
        let mut join = |a: usize, b: usize| {
            let (a, b) = (find(&mut parent, a), find(&mut parent, b));
            parent[a] = b;
        };
        self.ends.iter().for_each(|&(area, n)| join(area, n));
        for (k, j) in joins.iter().enumerate().filter(|(k, _)| left(edges + k)) {
            j.iter().chain(self.of[k].iter().filter(|&&x| left(x))).for_each(|&x| join(edges + k, x));
        }
        self.of[e].iter().filter(|&&x| left(x) && !held(x)).all(|&x| to.is_some_and(|to| find(&mut parent, x) == find(&mut parent, to)))
    }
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

/// The tracks and arcs to take out so no net has a loop: the newest routing is kept, the
/// older copper that closes a loop goes, and so do the stubs left hanging by it.
pub(super) fn loops(b: &pcb::Board, world: &World, net: pcb::NetId) -> Vec<u64> {
    let mut g = graph(b, net);
    let mids = part_way(b, world, net, &mut g);
    let joins = joins_of(&g, &mids);
    // Worked out for the first track that could go: most nets have no loop.
    let touching = std::cell::LazyCell::new(|| Touching::new(b, world, net, &g));
    let on = on_routes(b, world, net);
    let on = |e: usize| OLD_LINKS.get() || on.contains(&g.edges[e].0);
    let gone = loops_in(&g, &joins, &on, &on, &|_| false, &|| &touching);
    g.edges.iter().zip(&gone).filter(|(_, x)| **x).map(|(e, _)| e.0).collect()
}

/// The ids of the tracks on a route between two pads, the long way: a thing is on a way from the last
/// one back to it when no single other thing cuts it off.
fn on_routes(b: &pcb::Board, world: &World, net: pcb::NetId) -> BTreeSet<u64> {
    let pads = super::Pads::of(world);
    let mut g = super::graph(b, net, &pads);
    let mids = super::part_way(world, net, &mut g);
    let joins = super::joins_of(&g, &mids);
    let on = super::routes::on_routes(&g, &joins, net, &around);
    g.edges.iter().zip(on).filter(|(_, on)| *on).map(|(e, _)| e.0).collect()
}

/// `routes::quick`, the long way.
fn around(count: usize, links: Vec<[usize; 2]>) -> Vec<bool> {
    let mut on = vec![true; count];
    for cut in links.iter().flatten().copied().filter(|v| *v != count - 1).collect::<BTreeSet<_>>() {
        let mut parent: Vec<usize> = (0..count).collect();
        for [a, b] in links.iter().filter(|l| !l.contains(&cut)) {
            let (a, b) = (find(&mut parent, *a), find(&mut parent, *b));
            parent[a] = b;
        }
        let hub = find(&mut parent, count - 1);
        (0..count).filter(|v| *v != cut).for_each(|v| on[v] &= find(&mut parent, v) == hub);
    }
    on
}

/// Which edges of `g` go so that it has no loop, of those that `may`; the stubs that leaves hanging
/// go too, of those that may be a `stub`.
fn loops_in<'t>(g: &Graph, joins: &[Vec<usize>], may: &dyn Fn(usize) -> bool, stub: &dyn Fn(usize) -> bool, old: &dyn Fn(usize) -> bool, touching: &dyn Fn() -> &'t Touching) -> Vec<bool> {
    // Pieces with both ends in one pad or via, which lead nowhere.
    let jog = |e: usize| joins[e].len() == 1 && old(e);
    let degree = |gone: &[bool], n: usize| (0..joins.len()).filter(|&e| !gone[e] && !jog(e) && joins[e].contains(&n)).count();
    let passing = |n: usize| matches!(g.nodes[n], Node::Free(..)) || g.loose.contains(&n);
    // The nodes of track `e` that lead somewhere: pads, vias, and meeting points with other tracks.
    let leads = |gone: &[bool], e: usize| -> Vec<usize> { joins[e].iter().copied().filter(|&n| !passing(n) || degree(gone, n) > 1).collect() };
    let mut order: Vec<usize> = (0..g.edges.len()).filter(|e| may(*e)).collect();
    order.sort_by_key(|&e| g.edges[e].0);
    let mut gone = vec![false; g.edges.len()];
    let joined = |gone: &[bool], e: usize, need: &[usize]| -> bool {
        if need.len() < 2 {
            return true;
        }
        let mut parent: Vec<usize> = (0..g.nodes.len()).collect();
        for (_, j) in joins.iter().enumerate().filter(|(k, _)| *k != e && !gone[*k]) {
            for &n in &j[1..] {
                let (ru, rv) = (find(&mut parent, j[0]), find(&mut parent, n));
                parent[ru] = rv;
            }
        }
        need.iter().all(|&n| find(&mut parent, n) == find(&mut parent, need[0]))
    };
    // Oldest first: a track goes when everything it leads to stays joined without it.
    for e in order {
        let need = leads(&gone, e);
        if (need.len() > 1 || joins[e].len() == 1) && joined(&gone, e, &need) && touching().holds(joins, &gone, e, need.first().copied(), &jog) {
            gone[e] = true;
        }
    }
    if !gone.contains(&true) {
        return gone;
    }
    let all = vec![false; g.edges.len()];
    let before: Vec<usize> = (0..g.nodes.len()).map(|n| degree(&all, n)).collect();
    // Pads and vias are where routes legitimately end; a meeting point of tracks left with one
    // track after a removal is the hanging end of the old route, unless that track still joins
    // two other things.
    loop {
        let mut changed = false;
        for (n, &had) in before.iter().enumerate() {
            if !passing(n) || degree(&gone, n) != 1 || had < 2 {
                continue;
            }
            if let Some(e) = (0..g.edges.len()).find(|&e| !gone[e] && !jog(e) && joins[e].contains(&n))
                && stub(e)
                && let need = leads(&gone, e)
                && joined(&gone, e, &need)
                && touching().holds(joins, &gone, e, need.first().copied(), &jog)
            {
                gone[e] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // The jogs that led only to what went.
    let ends = |e: usize| [g.runs[e].line[0], g.runs[e].line[g.runs[e].line.len() - 1]];
    let meet = |a: usize, p: Point, b: usize| g.runs[a].layer == g.runs[b].layer && ends(b).into_iter().any(|q| near(p, q));
    while let Some(j) = (0..joins.len()).find(|&j| {
        let n = joins[j][0];
        let there = |went: bool, p: Point| (0..joins.len()).any(|o| o != j && old(o) && gone[o] == went && joins[o].contains(&n) && meet(j, p, o));
        let bare = passing(n) && degree(&gone, n) == 0 && (0..joins.len()).any(|o| gone[o] && joins[o].contains(&n));
        !gone[j] && jog(j) && (bare || ends(j).into_iter().any(|p| there(true, p) && !there(false, p))) && touching().holds(joins, &gone, j, Some(n), &jog)
    }) {
        gone[j] = true;
    }
    gone
}

/// A split point this close to the line of the track it is on counts as on it.
const ON_LINE: f64 = 1_000.0;

/// The older items that go, and the tracks of which only pieces are left.
pub(super) fn plan(b: &pcb::Board, new: &[Id]) -> Option<(BTreeSet<Id>, Cuts)> {
    let fresh: BTreeSet<Id> = new.iter().copied().collect();
    let routing = |k: &pcb::Kind| matches!(k, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. });
    let net = b.items.iter().find(|i| fresh.contains(&i.id) && routing(&i.kind))?.net?;
    // Nothing older to replace, as when a net is routed for the first time.
    b.items.iter().find(|i| i.net == Some(net) && !fresh.contains(&i.id) && routing(&i.kind))?;
    // Only this net matters: its copper, and the pads its tracks may end in.
    let mut work = b.clone();
    work.items.retain(|i| i.net == Some(net) || matches!(i.kind, pcb::Kind::Pad(_)));
    let pieces = split(&mut work, net, &fresh);
    let world = World::new(&work);
    let mut g = graph(&work, net);
    let mids = part_way(&work, &world, net, &mut g);
    let joins = joins_of(&g, &mids);
    let is_new: Vec<bool> = g.edges.iter().map(|e| fresh.contains(&Id(e.0))).collect();
    if !closes(&g, &joins, &is_new) {
        return None;
    }
    let touching = Touching::new(&work, &world, net, &g);
    g.loose = loose_vias(b, net, &g, &fresh);
    let may = replaceable(&g, &joins, &is_new);
    let on = on_routes(&work, &world, net);
    let on = |e: usize| on.contains(&g.edges[e].0);
    let gone = loops_in(&g, &joins, &|e| may[e].0 || may[e].1 && on(e), &|e| may[e].0 || may[e].2 && on(e), &|e| !is_new[e], &|| &touching);
    if !gone.contains(&true) {
        return None;
    }
    // Vias that only led to what went.
    let left = |n: usize| joins.iter().zip(&gone).any(|(j, x)| !x && j.contains(&n));
    let bare: BTreeSet<u64> = g.loose.iter().filter(|&&n| !left(n) && joins.iter().any(|j| j.contains(&n))).filter_map(|&n| if let Node::Via(v) = g.nodes[n] { Some(v) } else { None }).collect();
    let mut out: BTreeSet<Id> = g.vias.iter().filter(|v| bare.contains(&v.node)).map(|v| Id(v.id)).collect();
    out.extend(g.edges.iter().zip(&gone).filter(|(e, x)| **x && !pieces.contains_key(&e.0)).map(|(e, _)| Id(e.0)));
    let (cuts, empty) = cut_left(&g.edges, &gone, &pieces);
    out.extend(empty);
    Some((out, cuts))
}

/// Split the older tracks of `net` where another track, a via or a pad of it joins them part-way,
/// so that a route that leaves one there replaces only the rest of it. Returns the track each
/// piece came from by the piece's own id.
fn split(b: &mut pcb::Board, net: pcb::NetId, fresh: &BTreeSet<Id>) -> BTreeMap<u64, (Id, Cut)> {
    let mut stops: Vec<(Option<pcb::Layer>, Point)> = super::super::selmore::pieces(b, 0).into_iter().filter_map(|(p, _)| Some((p.layer.filter(|l| *l != pcb::Layer::MultiLayer), p.pad?.centre()))).collect();
    let mut lines = vec![];
    for i in b.items.iter().filter(|i| i.net == Some(net)) {
        match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } => {
                stops.extend([(Some(*layer), *a), (Some(*layer), *b)]);
                lines.push((*layer, *a, *b));
            }
            pcb::Kind::Arc { layer, arc, .. } => stops.extend([arc.start_point(), arc.end_point()].map(|p| (Some(*layer), p))),
            pcb::Kind::Via(v) => stops.push((None, v.at)),
            _ => {}
        }
    }
    let mut from = BTreeMap::new();
    let mut id = u64::MAX;
    let mut out = Vec::with_capacity(b.items.len());
    for i in std::mem::take(&mut b.items) {
        if i.net != Some(net) || fresh.contains(&i.id) {
            out.push(i);
            continue;
        }
        if let pcb::Kind::Track { layer, a, b, .. } = i.kind {
            let crossed = lines.iter().filter(|l| l.0 == layer).filter_map(|l| crossing(a, b, l.1, l.2));
            let on = |p: &Point| !near(*p, a) && !near(*p, b) && distance_to_segment(*p, a, b) <= ON_LINE;
            let mut at: Vec<Point> = stops.iter().filter(|(l, _)| l.is_none_or(|l| l == layer)).map(|s| s.1).chain(crossed).filter(on).collect();
            at.sort_by(|p, q| a.distance(*p).total_cmp(&a.distance(*q)));
            at.dedup_by(|p, q| near(*p, *q));
            if at.is_empty() {
                out.push(i);
                continue;
            }
            let ends: Vec<Point> = std::iter::once(a).chain(at).chain([b]).collect();
            for w in ends.windows(2) {
                let mut piece = pcb::Item::clone(&i);
                piece.id = Id(id);
                from.insert(id, (i.id, Cut::Line([w[0], w[1]])));
                id -= 1;
                if let pcb::Kind::Track { a, b, .. } = &mut piece.kind {
                    (*a, *b) = (w[0], w[1]);
                }
                out.push(piece.into());
            }
            continue;
        }
        if let pcb::Kind::Arc { layer, arc, .. } = i.kind {
            let mut points: Vec<Point> = stops.iter().filter(|(l, _)| l.is_none_or(|l| l == layer)).map(|s| s.1).collect();
            points.extend(lines.iter().filter(|l| l.0 == layer).flat_map(|l| hits_arc(l.1, l.2, arc)));
            let mut at: Vec<(f64, Point)> = points.into_iter().filter_map(|p| {
                if near(p, arc.start_point()) || near(p, arc.end_point()) {
                    return None;
                }
                on_arc(arc, p).map(|u| (u, Point::polar(arc.centre, arc.radius, arc.start + arc.sweep * u)))
            }).collect();
            at.sort_by(|a, b| a.0.total_cmp(&b.0));
            at.dedup_by(|a, b| near(a.1, b.1));
            if at.is_empty() {
                out.push(i);
                continue;
            }
            let mut start_angle = arc.start;
            for u in at.iter().map(|x| x.0).chain(std::iter::once(1.0)) {
                let next_angle = if u == 1.0 { arc.end_angle() } else { arc.start + arc.sweep * u };
                let part = Arc { centre: arc.centre, radius: arc.radius, start: start_angle, sweep: next_angle - start_angle };
                let mut piece = pcb::Item::clone(&i);
                piece.id = Id(id);
                from.insert(id, (i.id, Cut::Arc(part)));
                id -= 1;
                if let pcb::Kind::Arc { arc, .. } = &mut piece.kind {
                    *arc = part;
                }
                out.push(piece.into());
                start_angle = part.end_angle();
            }
            continue;
        }
        out.push(i);
    }
    b.items = out;
    from
}

/// Whether the new route meets older routing that is all one piece in two places.
fn closes(g: &Graph, joins: &[Vec<usize>], is_new: &[bool]) -> bool {
    let mut parent: Vec<usize> = (0..g.nodes.len()).collect();
    for (j, _) in joins.iter().zip(is_new).filter(|(_, new)| !**new) {
        for &n in j {
            let (a, b) = (find(&mut parent, j[0]), find(&mut parent, n));
            parent[a] = b;
        }
    }
    let ends: BTreeSet<usize> = joins.iter().zip(is_new).filter(|(_, new)| **new).flat_map(|(j, _)| j.iter().copied()).collect();
    let roots: BTreeSet<usize> = ends.iter().map(|&n| find(&mut parent, n)).collect();
    roots.len() < ends.len()
}

/// The older vias that lead nowhere but to tracks: a pour or plane of the net may need the others.
fn loose_vias(b: &pcb::Board, net: pcb::NetId, g: &Graph, fresh: &BTreeSet<Id>) -> BTreeSet<usize> {
    let held = super::auto::holding(b, net);
    g.nodes.iter().enumerate().filter(|(_, n)| matches!(n, Node::Via(v) if g.vias.iter().filter(|h| h.node == *v).all(|h| !fresh.contains(&Id(h.id)) && !held(h.at)))).map(|n| n.0).collect()
}

/// Of the older edges on a way between places the new route passes, with no other pad or held via on
/// it: whether it is the only link between two parts of the older routing, whether it is part of a
/// run between such places with no branch, pad or held via, and that it is on such a way.
fn replaceable(g: &Graph, joins: &[Vec<usize>], is_new: &[bool]) -> Vec<(bool, bool, bool)> {
    let old: Vec<usize> = (0..joins.len()).filter(|&e| !is_new[e]).collect();
    let on_new: BTreeSet<usize> = joins.iter().zip(is_new).filter(|(_, new)| **new).flat_map(|(j, _)| j.iter().copied()).collect();
    let passes = |n: usize| !on_new.contains(&n) && (matches!(g.nodes[n], Node::Free(..)) || g.loose.contains(&n));
    let mut group: Vec<usize> = (0..g.nodes.len() + joins.len()).collect();
    for &e in &old {
        for &n in joins[e].iter().filter(|n| passes(**n)) {
            let (a, b) = (find(&mut group, g.nodes.len() + e), find(&mut group, n));
            group[a] = b;
        }
    }
    let mut ends: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for &e in &old {
        ends.entry(find(&mut group, g.nodes.len() + e)).or_default().extend(joins[e].iter().filter(|n| !passes(**n)));
    }
    let hub = g.nodes.len() + joins.len();
    let links = old.iter().flat_map(|&e| joins[e].iter().filter(|n| on_new.contains(n) || passes(**n)).map(move |&n| [g.nodes.len() + e, n])).chain(on_new.iter().map(|&n| [n, hub])).collect();
    let between = around(hub + 1, links);
    let mut may = vec![(false, false, false); joins.len()];
    for &e in old.iter().filter(|&&e| between[g.nodes.len() + e]) {
        let at = &ends[&find(&mut group, g.nodes.len() + e)];
        let direct = at.len() > 1 && at.iter().all(|n| on_new.contains(n));
        let only = {
            let mut parent: Vec<usize> = (0..g.nodes.len()).collect();
            for &o in old.iter().filter(|o| **o != e) {
                for &n in &joins[o] {
                    let (a, b) = (find(&mut parent, joins[o][0]), find(&mut parent, n));
                    parent[a] = b;
                }
            }
            joins[e].iter().any(|&n| find(&mut parent, n) != find(&mut parent, joins[e][0]))
        };
        may[e] = (only, direct, true);
    }
    may
}
