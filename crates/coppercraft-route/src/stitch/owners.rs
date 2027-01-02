//! Which tracks, pads and vias a teardrop belongs to, so that it goes when they go.
//!
//! Our own teardrops say what they are, and so do the ones an import marked. A board imported from
//! Altium before imports read that mark has them as plain copper, so those are known by their shape:
//! a tail exactly as wide as the track it ends on, and sides that curve inwards from there out to a
//! pad, a via or another track. Copper a person drew is not shaped so, and in doubt it is left alone.

use super::{Anchor, CELL, Spot, spots};
use coppercraft_geom::{Arc, Coord, Point, Polygon, Rect, RectGrid, ring_area};
use coppercraft_model::Id;
use coppercraft_model::copper::{layers, position};
use coppercraft_model::pcb::{Board, Kind, Layer, NetId, RegionKind};
use std::collections::{HashMap, HashSet};

/// How far a tail may be off the track's edges or its end, in nanometres.
const TAIL_OFF: f64 = 200.0;
/// How far copper may be from touching the wide end and still count as under it.
const TOUCH: f64 = 400.0;
/// Corners in a row that turn inwards on the side of a curved teardrop, at least.
const CURVE: usize = 4;
/// The longest and widest imported teardrop, in track widths.
const LONGEST: f64 = 10.0;
const WIDEST: f64 = 16.0;

/// A track or arc.
struct Run {
    id: Id,
    line: Line,
    half: f64,
}

enum Line {
    Straight(Point, Point),
    Curved(Arc),
}

/// Where a point is along a line: how far off it, the way the line runs there, and how much of the
/// line lies before and after (negative past an end).
struct On {
    off: f64,
    way: (f64, f64),
    before: f64,
    after: f64,
}

impl Line {
    fn at(&self, p: (f64, f64)) -> Option<On> {
        match self {
            Line::Straight(a, b) => {
                let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
                let len = dx.hypot(dy);
                if len < 1.0 {
                    return None;
                }
                let way = (dx / len, dy / len);
                let q = (p.0 - a.x as f64, p.1 - a.y as f64);
                let before = q.0 * way.0 + q.1 * way.1;
                Some(On { off: (q.0 * way.1 - q.1 * way.0).abs(), way, before, after: len - before })
            }
            Line::Curved(arc) => {
                let q = (p.0 - arc.centre.x as f64, p.1 - arc.centre.y as f64);
                let (r, radius) = (q.0.hypot(q.1), arc.radius as f64);
                if r < 1.0 || radius < 1.0 {
                    return None;
                }
                // Anticlockwise from the end it starts at that way round.
                let sweep = arc.sweep.abs();
                let first = if arc.sweep >= 0.0 { arc.start } else { arc.start + arc.sweep };
                let mut turn = (q.1.atan2(q.0).to_degrees() - first).rem_euclid(360.0);
                // Nearer the first end than the last.
                if turn > sweep && 360.0 - turn < turn - sweep {
                    turn -= 360.0;
                }
                let along = |deg: f64| deg.to_radians() * radius;
                Some(On { off: (r - radius).abs(), way: (-q.1 / r, q.0 / r), before: along(turn), after: along(sweep - turn) })
            }
        }
    }
}

impl Run {
    fn touches(&self, p: Point) -> bool {
        self.line.at((p.x as f64, p.y as f64)).is_some_and(|on| on.off.hypot((-on.before).max(-on.after).max(0.0)) <= self.half + TOUCH)
    }

    /// The corners of `ring` outside this track, if the ring has a tail on it: an edge from one side
    /// of the track to the other, with all of the ring and some of the track on one side of it.
    /// `any_size` is for copper known to be a teardrop.
    fn tail(&self, ring: &[Point], any_size: bool) -> Option<Vec<Point>> {
        let width = 2.0 * self.half;
        (0..ring.len()).find_map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
            let edge = ((b.x - a.x) as f64, (b.y - a.y) as f64);
            let len = edge.0.hypot(edge.1);
            // A tail may be cut at up to 45 degrees.
            if len < width - 2.0 * TAIL_OFF || len > width * std::f64::consts::SQRT_2 + 2.0 * TAIL_OFF {
                return None;
            }
            let ends_on = |p: Point| self.line.at((p.x as f64, p.y as f64)).is_some_and(|on| (on.off - self.half).abs() <= TAIL_OFF);
            let mid = (a.x as f64 + edge.0 / 2.0, a.y as f64 + edge.1 / 2.0);
            let on = self.line.at(mid)?;
            let across = (edge.0 * on.way.1 - edge.1 * on.way.0).abs();
            let along = (edge.0 * on.way.0 + edge.1 * on.way.1).abs();
            if across < self.half || along > width + TAIL_OFF || on.before.min(on.after) < -TAIL_OFF || !ends_on(a) || !ends_on(b) {
                return None;
            }
            // Each corner as how far ahead of the tail it is, and how far to the side.
            let mut local: Vec<(f64, f64)> = ring.iter().map(|p| {
                let q = (p.x as f64 - mid.0, p.y as f64 - mid.1);
                (q.0 * on.way.0 + q.1 * on.way.1, q.1 * on.way.0 - q.0 * on.way.1)
            }).collect();
            let back = local.iter().map(|p| p.0).sum::<f64>() < 0.0;
            if back {
                local.iter_mut().for_each(|p| p.0 = -p.0);
            }
            // A track that only ends at the tail, coming from outside, is not under the teardrop.
            if (if back { on.before } else { on.after }) <= TAIL_OFF {
                return None;
            }
            let span = |f: fn(&(f64, f64)) -> f64| local.iter().map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let ((near, far), (left, right)) = (span(|p| p.0), span(|p| p.1));
            let wider = left.abs().max(right) > self.half + (width / 100.0).max(1_000.0);
            if near < -0.55 * width || !wider || !any_size && (far > LONGEST * width || right - left > WIDEST * width) {
                return None;
            }
            Some(ring.iter().zip(&local).filter(|(_, l)| l.0 > 0.1 * width && l.1.abs() > self.half).map(|(p, _)| *p).collect())
        })
    }
}

/// Whether the sides of `ring` curve inwards, as those of a teardrop do: several corners in a row
/// that each turn a little the other way from the ring as a whole.
fn curved(ring: &[Point]) -> bool {
    let mut ring: Vec<Point> = ring.to_vec();
    ring.dedup();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    let n = ring.len();
    let turns_in = ring_area(&ring).signum();
    let mut row = 0;
    n > CURVE && (0..2 * n).any(|i| {
        let (a, b) = (ring[(i + 1) % n] - ring[i % n], ring[(i + 2) % n] - ring[(i + 1) % n]);
        let turn = (a.cross(b) as f64).atan2(a.dot(b) as f64).to_degrees() * turns_in;
        row = if -40.0 < turn && turn < -0.05 { row + 1 } else { 0 };
        row >= CURVE
    })
}

/// A region that is a teardrop, or may be one by its shape.
struct Drop<'a> {
    id: Id,
    net: NetId,
    layer: usize,
    ring: &'a [Point],
    polygon: &'a Polygon,
    bounds: Rect,
    /// Said to be one, by us or by the file it came from.
    marked: bool,
}

/// What a teardrop joins: the tracks its tail is on, and what is at its wide end.
#[derive(Default)]
struct Owners {
    tracks: Vec<Id>,
    /// With what kind of pad or via it is, or none for another track.
    ends: Vec<(Id, Option<Anchor>)>,
}

impl Owners {
    fn known(&self) -> bool {
        !self.tracks.is_empty() && !self.ends.is_empty()
    }
}

/// The regions that could be teardrops, of those on a net that `on` takes and in a place `near` takes.
fn drops<'a>(board: &'a Board, copper: &[Layer], on: impl Fn(Id, NetId) -> bool, near: impl Fn(NetId, Rect) -> bool) -> Vec<Drop<'a>> {
    board.items.iter().filter_map(|i| {
        let (Kind::Region { layer, polygon, kind: kind @ (RegionKind::Teardrop | RegionKind::Copper) }, Some(net)) = (&i.kind, i.net) else { return None };
        if !on(i.id, net) {
            return None;
        }
        let (marked, ring) = (*kind == RegionKind::Teardrop, &polygon.outline);
        if ring.len() < 3 || !marked && (ring.len() <= CURVE || !polygon.holes.is_empty()) {
            return None;
        }
        let bounds = polygon.bbox();
        if !near(net, bounds) || !marked && !curved(ring) {
            return None;
        }
        Some(Drop { id: i.id, net, layer: position(copper, *layer)?, ring, polygon, bounds, marked })
    }).collect()
}

/// `all` in order, to look one up for every item of a board: quicker than a hash, most of all for
/// one deleted track and its net.
fn in_order<T: Ord>(all: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut all: Vec<T> = all.into_iter().collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn has<T: Ord>(all: &[T], one: T) -> bool {
    all.binary_search(&one).is_ok()
}

/// A track's or arc's layer, width and the box its copper is in.
fn line_of(kind: &Kind) -> Option<(Layer, Coord, Line, Rect)> {
    let (layer, width, line, bounds) = match kind {
        Kind::Track { layer, a, b, width } => (*layer, *width, Line::Straight(*a, *b), Rect::new(*a, *b)),
        Kind::Arc { layer, arc, width } => (*layer, *width, Line::Curved(*arc), arc.bbox()),
        _ => return None,
    };
    (width > 0).then(|| (layer, width, line, bounds.inflate(width / 2 + 1)))
}

/// Who each of `drops` belongs to.
fn owners(board: &Board, copper: &[Layer], spots: &[Spot], drops: &[Drop]) -> Vec<Owners> {
    let mut out: Vec<Owners> = drops.iter().map(|_| Owners::default()).collect();
    if drops.is_empty() {
        return out;
    }
    let grid = RectGrid::from_entries(CELL, drops.iter().enumerate().map(|(k, d)| (k, d.bounds.inflate(TOUCH as Coord))).collect());
    let over = |net: NetId, bounds: Rect| {
        let mut on = vec![];
        grid.any_candidate(bounds, |k, _| {
            if drops[k].net == net && !on.contains(&k) {
                on.push(k);
            }
            false
        });
        on
    };
    let nets = in_order(drops.iter().map(|d| d.net));
    let mut runs: Vec<Vec<Run>> = drops.iter().map(|_| vec![]).collect();
    for i in &board.items {
        let Some(net) = i.net.filter(|n| has(&nets, *n)) else { continue };
        let Some((layer, width, _, bounds)) = line_of(&i.kind) else { continue };
        for k in over(net, bounds) {
            if position(copper, layer) == Some(drops[k].layer) && let Some((_, _, line, _)) = line_of(&i.kind) {
                runs[k].push(Run { id: i.id, line, half: width as f64 / 2.0 });
            }
        }
    }
    let mut under: Vec<Vec<&Spot>> = drops.iter().map(|_| vec![]).collect();
    for s in spots {
        for k in over(s.net, s.bounds()) {
            if s.layers.contains(&drops[k].layer) {
                under[k].push(s);
            }
        }
    }
    for (k, d) in drops.iter().enumerate() {
        let o = &mut out[k];
        let mut wide: Vec<Point> = vec![];
        for r in &runs[k] {
            if let Some(points) = r.tail(d.ring, d.marked) {
                o.tracks.push(r.id);
                wide.extend(points);
            }
        }
        if o.tracks.is_empty() {
            continue;
        }
        let end = |s: &&&Spot| d.polygon.contains(s.at) || wide.iter().any(|p| s.reaches(*p));
        o.ends.extend(under[k].iter().filter(end).map(|s| (s.owner, Some(s.kind))));
        // Only where there is no pad or via does it join one track to another.
        if o.ends.is_empty() {
            o.ends.extend(runs[k].iter().filter(|r| !o.tracks.contains(&r.id) && wide.iter().any(|p| r.touches(*p))).map(|r| (r.id, None)));
        }
    }
    out
}

impl Spot {
    /// Whether `p` is on its copper, or near enough to touch it.
    fn reaches(&self, p: Point) -> bool {
        let d = ((p.x - self.at.x) as f64, (p.y - self.at.y) as f64);
        if self.round {
            return d.0.hypot(d.1) <= self.half.0 + TOUCH;
        }
        let (x, y) = self.local(d);
        x.abs() <= self.half.0 + TOUCH && y.abs() <= self.half.1 + TOUCH
    }
}

/// Whether `polygon` covers a selected via, pad or part pad.
fn near_selected_anchor(board: &Board, polygon: &Polygon, selected: &HashSet<Id>) -> bool {
    board.items.iter().filter(|i| selected.contains(&i.id)).any(|i| match &i.kind {
        Kind::Via(v) => polygon.contains(v.at),
        Kind::Pad(p) => polygon.contains(p.at),
        _ => false,
    }) || board.components.iter().filter(|c| selected.contains(&c.id)).any(|c| c.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if polygon.contains(c.placement.apply(p.at)))))
}

/// Whether `polygon` covers a selected via, track end, pad or part pad.
fn near_selected(board: &Board, polygon: &Polygon, selected: &HashSet<Id>) -> bool {
    board.items.iter().filter(|i| selected.contains(&i.id)).any(|i| matches!(&i.kind, Kind::Track { a, b, .. } if polygon.contains(*a) || polygon.contains(*b)))
        || near_selected_anchor(board, polygon, selected)
}

/// The teardrops in `board` that an add replaces, or a remove takes away, for `objects`, `nets`
/// and `only` (the selected vias, pads, parts and tracks). Those that came from Altium count too.
/// One between two tracks, with no pad or via, only does with `joints`: an add makes none of those,
/// so it must not take them.
pub fn teardrops_in_scope(board: &Board, objects: &[Anchor], nets: Option<&[NetId]>, only: Option<&HashSet<Id>>, joints: bool) -> Vec<Id> {
    if objects.is_empty() {
        return vec![];
    }
    let copper = layers(board);
    let drops = drops(board, &copper, |_, net| nets.is_none_or(|ns| ns.contains(&net)), |_, _| true);
    if drops.is_empty() {
        return vec![];
    }
    let owners = owners(board, &copper, &spots(board, &copper, |net| nets.is_none_or(|ns| ns.contains(&net))), &drops);
    drops.iter().zip(owners).filter(|(d, o)| {
        if !o.known() {
            return d.marked && only.is_none_or(|sel| near_selected(board, d.polygon, sel));
        }
        let picked = |id: &Id| only.is_none_or(|sel| sel.contains(id));
        // A via inside a selected pad owns the teardrop, so the pad it covers counts too.
        let covered = || only.is_some_and(|sel| near_selected_anchor(board, d.polygon, sel));
        o.ends.iter().any(|(end, kind)| kind.map_or(joints, |k| objects.contains(&k)) && (picked(end) || o.tracks.iter().any(picked) || covered()))
    }).map(|(d, _)| d.id).collect()
}

/// The teardrops in `board` that go with `gone`: those whose every track, or every pad, via or
/// track at the wide end, is in it. One that a surviving track still uses stays.
pub fn teardrops_gone(board: &Board, gone: &HashSet<Id>) -> Vec<Id> {
    teardrops_of(board, gone).into_iter().map(|(id, _)| id).collect()
}

/// [`teardrops_gone`], each with whether all that it joins is in `gone`, tracks and wide end both.
pub fn teardrops_of(board: &Board, gone: &HashSet<Id>) -> Vec<(Id, bool)> {
    let copper = layers(board);
    let gone = in_order(gone.iter().copied());
    // Where copper goes, by net: no other region can lose its track or pad.
    let mut left: HashMap<NetId, Vec<(usize, Rect)>> = HashMap::new();
    let mut leaves = |net: NetId, bounds: Rect| left.entry(net).or_default().push((0, bounds.inflate(TOUCH as Coord)));
    let mut nets: Vec<NetId> = vec![];
    for c in board.components.iter().filter(|c| has(&gone, c.id)) {
        nets.extend(c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { p.net.or(i.net) } else { None }));
    }
    for i in board.items.iter().filter(|i| has(&gone, i.id)) {
        match &i.kind {
            Kind::Pad(p) => nets.extend(p.net.or(i.net)),
            Kind::Via(_) => nets.extend(i.net),
            _ => {}
        }
        if let (Some(net), Some((.., bounds))) = (i.net, line_of(&i.kind)) {
            leaves(net, bounds);
        }
    }
    let nets = in_order(nets);
    if !nets.is_empty() {
        spots(board, &copper, |net| has(&nets, net)).iter().filter(|s| has(&gone, s.owner)).for_each(|s| leaves(s.net, s.bounds()));
    }
    if left.is_empty() {
        return vec![];
    }
    let left: HashMap<NetId, RectGrid> = left.into_iter().map(|(net, boxes)| (net, RectGrid::from_entries(CELL, boxes))).collect();
    let nets = in_order(left.keys().copied());
    let drops = drops(board, &copper, |id, net| has(&nets, net) && !has(&gone, id), |net, bounds| left[&net].any_candidate(bounds, |_, _| true));
    if drops.is_empty() {
        return vec![];
    }
    let nets = in_order(drops.iter().map(|d| d.net));
    let owners = owners(board, &copper, &spots(board, &copper, |net| has(&nets, net)), &drops);
    drops.iter().zip(owners).filter(|(_, o)| o.known()).filter_map(|(d, o)| {
        let (tracks, ends) = (o.tracks.iter().all(|t| has(&gone, *t)), o.ends.iter().all(|e| has(&gone, e.0)));
        (tracks || ends).then_some((d.id, tracks && ends))
    }).collect()
}
