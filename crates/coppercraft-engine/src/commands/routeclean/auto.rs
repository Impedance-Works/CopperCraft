//! Automatically Remove Loops, as Altium's: a new route that joins two places an older route of the
//! net already joined takes the older one's place. Only what lies between places the new route
//! joins, and is redundant with it, goes; loops that were there before, such as a ground mesh, and
//! connections by way of another pad stay.

use super::blocks::Blocks;
use super::routes::{on_routes, quick};
use super::{Graph, Near, Node, Pads, Touching, find, graph, joins_of, links, loops_in, opens, part_way, usual};
use crate::commands::board_mut;
use crate::{Result, Sel, Session};
use coppercraft_drc::world::World;
use coppercraft_model::geom::{Arc, Coord, Point, Polygon, Rect, distance_to_segment};
use coppercraft_model::{Id, Shared, copper, pcb};
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// A split point this close to the line of the track it is on counts as on it.
const ON_LINE: f64 = 1_000.0;

/// A piece of a track or arc left after a cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Cut {
    Line([Point; 2]),
    Arc(Arc),
}

impl Cut {
    /// Add the next piece on to this one, if they meet end to end.
    fn extend(&mut self, next: Cut) -> bool {
        match (self, next) {
            (Cut::Line(last), Cut::Line([a, b])) if last[1] == a => {
                last[1] = b;
                true
            }
            (Cut::Arc(last), Cut::Arc(next)) if last.centre == next.centre && last.radius == next.radius && (last.end_angle() - next.start).abs() <= 1e-6 => {
                last.sweep += next.sweep;
                true
            }
            _ => false,
        }
    }
}

/// What a track or arc became: the pieces of it that are left, in order. None is all of it.
pub(super) type Cuts = BTreeMap<Id, Vec<Cut>>;

/// What a new route replaces.
pub(super) struct Plan {
    /// The older items that go, and the tracks of which only pieces are left.
    pub(super) gone: (BTreeSet<Id>, Cuts),
    /// That would cut pads of the net off from each other, or could those of another net.
    pub(super) opens: bool,
}

/// What became of the older routing.
#[derive(Default)]
pub(in crate::commands) struct Replaced {
    /// The tracks, arcs and vias removed or cut short.
    pub ids: Vec<u64>,
    /// Whether they were all kept because a net could have been left with more unrouted connections.
    pub kept: bool,
}

/// Take out of board `board` the older routing the route `new` replaces.
pub(in crate::commands) fn replaced(s: &mut Session, board: usize, new: &[Id]) -> Result<Replaced> {
    let Some(plan) = s.project.boards.get(board).and_then(|b| plan(b, new)) else { return Ok(Replaced::default()) };
    if plan.opens {
        return Ok(Replaced { kept: true, ..Default::default() });
    }
    let (gone, cuts) = plan.gone;
    let extra: usize = cuts.values().map(|p| p.len() - 1).sum();
    let mut ids: Vec<Id> = (0..extra).map(|_| s.project.new_id()).collect();
    let b = board_mut(s, board)?;
    let mut more = vec![];
    for i in &mut b.items {
        let Some(left) = cuts.get(&i.id) else { continue };
        let item = pcb::Item::clone(i);
        for (k, cut) in left.iter().enumerate() {
            let mut piece = item.clone();
            match (&mut piece.kind, cut) {
                (pcb::Kind::Track { a, b, .. }, Cut::Line([x, y])) => (*a, *b) = (*x, *y),
                (pcb::Kind::Arc { arc, .. }, Cut::Arc(part)) => *arc = *part,
                _ => {}
            }
            if k == 0 {
                *i = piece.into();
            } else if let Some(id) = ids.pop() {
                piece.id = id;
                piece.origin = None;
                more.push(piece.into());
            }
        }
    }
    b.items.extend(more);
    let drops = coppercraft_route::teardrops_gone(b, &gone.iter().copied().collect());
    b.items.retain(|i| !gone.contains(&i.id) && !drops.contains(&i.id));
    s.selection.retain(|x| !matches!(x, Sel::Board { board: k, id } if *k == board && (gone.contains(&Id(*id)) || drops.contains(&Id(*id)))));
    Ok(Replaced { ids: gone.iter().chain(cuts.keys()).map(|i| i.0).collect(), kept: false })
}

/// What the route `new` replaces, if anything.
pub(super) fn plan(b: &pcb::Board, new: &[Id]) -> Option<Plan> {
    let fresh: BTreeSet<Id> = new.iter().copied().collect();
    let locked: BTreeSet<Id> = b.locked.iter().map(|l| l.id).collect();
    let routing = |k: &pcb::Kind| matches!(k, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. });
    let net = b.items.iter().find(|i| fresh.contains(&i.id) && routing(&i.kind))?.net?;
    // Nothing older to replace, as when a net is routed for the first time.
    b.items.iter().find(|i| i.net == Some(net) && !fresh.contains(&i.id) && routing(&i.kind))?;
    // Only this net matters: its copper, and the pads its tracks may end in.
    let mut work = b.clone();
    work.items.retain(|i| i.net == Some(net) || matches!(i.kind, pcb::Kind::Pad(_)));
    let near = Near::new(work.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| line_box(&i.kind)).collect(), 0);
    only_near(&mut work, Some(net), &near);
    let pieces = split(&mut work, net, &fresh, &locked);
    // The graph is of tracks, vias and pads. Laying out a ground net's pours takes far longer, so that
    // waits until a loop is found.
    let whole = LazyCell::new(|| World::new(&work));
    let mut lines = work.clone();
    lines.items.retain(|i| !matches!(i.kind, pcb::Kind::Pour(_) | pcb::Kind::Fill { .. } | pcb::Kind::Region { .. }));
    let world = World::new(&lines);
    let pads = Pads::of(&world);
    let mut g = graph(&work, net, &pads);
    let mids = part_way(&world, net, &mut g);
    let joins = joins_of(&g, &mids);
    let is_new: Vec<bool> = g.edges.iter().map(|e| fresh.contains(&Id(e.0))).collect();
    if !closes(&g, &joins, &is_new) {
        return None;
    }
    g.loose = loose_vias(b, net, &g, &fresh);
    let mut old = replaceable(&g, &joins, &is_new, &quick);
    for (e, x) in old.iter_mut().enumerate() {
        if !is_new[e] && locked.contains(&Id(g.edges[e].0)) {
            *x = Old::default();
        }
    }
    // Only one of several ways has to be a second route between pads: a ring or mesh is no such route.
    let on = if old.iter().any(|o| o.between && !o.only) { on_routes(&g, &joins, net, &quick) } else { vec![false; joins.len()] };
    let may = |e: usize| old[e].between && (old[e].only || old[e].direct && on[e]);
    let stub = |e: usize| old[e].between && (old[e].only || on[e]);
    let keep = |e: usize| locked.contains(&Id(g.edges[e].0));
    let gone = loops_in(&g, &joins, &may, &stub, &|e| !is_new[e], &keep, &|| Touching::new(&work, &whole, net, &g));
    if !gone.contains(&true) {
        return None;
    }
    // Vias that only led to what went.
    let left: BTreeSet<usize> = joins.iter().zip(&gone).filter(|(_, x)| !**x).flat_map(|(j, _)| j.iter().copied()).collect();
    let went: BTreeSet<usize> = joins.iter().zip(&gone).filter(|(_, x)| **x).flat_map(|(j, _)| j.iter().copied()).collect();
    let bare: BTreeSet<u64> = g.loose.iter().filter(|n| went.contains(n) && !left.contains(n)).filter_map(|&n| if let Node::Via(v) = g.nodes[n] { Some(v) } else { None }).collect();
    let mut out: BTreeSet<Id> = g.vias.iter().filter(|v| bare.contains(&v.node)).map(|v| Id(v.id)).collect();
    out.extend(g.edges.iter().zip(&gone).filter(|(e, x)| **x && !pieces.contains_key(&e.0)).map(|(e, _)| Id(e.0)));
    out.retain(|id| !locked.contains(id));
    let without: HashSet<Id> = out.iter().copied().chain(g.edges.iter().zip(&gone).filter(|(_, x)| **x).map(|(e, _)| Id(e.0))).collect();
    let opens = opens(&whole, net, &without) || leans_on_unsure_pours(b, &work, &whole, net, &without, &fresh);
    let (cuts, empty) = cut_left(&g.edges, &gone, &pieces);
    out.extend(empty);
    Some(Plan { gone: (out, cuts), opens })
}

/// Whether the net could come apart without the items `gone` (as they are in `work`) because a pour
/// of it cannot be counted on: its fill is out of date, or a pour of another net can take copper
/// from it when that is filled again. So could another net, where `gone` held a pour off that can
/// take copper from one of that net. Nothing is filled here to find out.
pub(super) fn leans_on_unsure_pours(b: &pcb::Board, work: &pcb::Board, whole: &World, net: pcb::NetId, gone: &HashSet<Id>, fresh: &BTreeSet<Id>) -> bool {
    let own: HashSet<Id> = b.items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Pour(p) if p.net.or(i.net) == Some(net))).map(|i| i.id).collect();
    let these = |items: &[Shared<pcb::Item>], ids: &dyn Fn(Id) -> bool| items.iter().filter(|i| ids(i.id)).cloned().collect::<Vec<_>>();
    let rivals = coppercraft_pour::rivals(b, net, &these(&work.items, &|id| gone.contains(&id)), &these(&b.items, &|id| fresh.contains(&id)));
    if rivals.iter().any(|r| r.others_lose) {
        return true;
    }
    if own.is_empty() {
        return false;
    }
    let lost: HashSet<Id> = rivals.iter().filter(|r| r.shift).flat_map(|r| r.own.iter().copied()).collect();
    // Filled again next to the old routing, one out of date could join all that is in its outline.
    let filled = |ids: &HashSet<Id>| {
        let mut full = work.clone();
        for i in full.items.iter_mut().filter(|i| ids.contains(&i.id)) {
            if let pcb::Kind::Pour(p) = &mut i.kind {
                p.fill = vec![Polygon::new(p.outline.clone())].into();
            }
        }
        World::new(&full)
    };
    // Which are out of date takes a look at the whole board, so first whether it matters.
    let matters = if lost.is_empty() {
        whole.may_cut_off(net, gone, &own, &lost)
    } else if whole.may_cut_off(net, gone, &HashSet::new(), &lost) {
        return true;
    } else {
        filled(&lost).may_cut_off(net, gone, &own.difference(&lost).copied().collect(), &lost)
    };
    if !matters {
        return false;
    }
    // A fill flows into new tracks of its own net: those alone cut nothing.
    let mut was = b.clone();
    was.items.retain(|i| !(fresh.contains(&i.id) && i.net == Some(net) && line_box(&i.kind).is_some()));
    let asked = |id: Id| own.contains(&id) || rivals.iter().any(|r| r.others.contains(&id));
    let stale: HashSet<Id> = coppercraft_pour::stale_of(&was, &asked).into_iter().collect();
    let beside = rivals.iter().filter(|r| r.others.iter().any(|id| stale.contains(id))).flat_map(|r| r.own.iter());
    let old: HashSet<Id> = own.iter().filter(|id| stale.contains(id)).chain(beside).filter(|id| !lost.contains(id)).copied().collect();
    let blind: HashSet<Id> = lost.intersection(&stale).copied().collect();
    if blind.is_empty() {
        return !old.is_empty() && whole.may_cut_off(net, gone, &old, &lost);
    }
    filled(&blind).may_cut_off(net, gone, &old, &lost)
}

/// The box around a track or arc.
pub(super) fn line_box(k: &pcb::Kind) -> Option<Rect> {
    match k {
        pcb::Kind::Track { a, b, width, .. } => Some(Rect::new(*a, *b).inflate(*width)),
        pcb::Kind::Arc { arc, width, .. } => Some(Rect::new(arc.centre, arc.centre).inflate(arc.radius + width)),
        _ => None,
    }
}

/// Leave of the parts only copper of `net` and pads `near` the routing, and leave out the rules: most
/// of a big board is neither, and laying it all out takes longer than all the rest.
pub(super) fn only_near(b: &mut pcb::Board, net: Option<pcb::NetId>, near: &Near) {
    let own = |n: Option<pcb::NetId>| n.is_some() && n == net;
    let counts = |c: &pcb::Component, i: &pcb::Item| own(i.net) || match &i.kind {
        pcb::Kind::Pad(p) => own(p.net) || {
            // Its corners however it is turned, on any layer, and a hole wider than it.
            let sizes = [Some(p.size), p.bottom.map(|s| s.1), p.mid.map(|s| s.1)];
            let reach = sizes.into_iter().flatten().map(|s| s.x + s.y).max().unwrap_or(0) + p.hole.as_ref().map_or(0, |h| h.diameter + h.slot.unwrap_or(0));
            let at = c.placement.apply(p.at);
            !near.touching(Rect::new(at, at).inflate(reach)).is_empty()
        },
        _ => false,
    };
    for c in std::mem::take(&mut b.components) {
        let items: Vec<_> = c.footprint.items.iter().filter(|i| counts(&c, i)).cloned().collect();
        if !items.is_empty() {
            let footprint = pcb::Footprint { items, ..Default::default() };
            let part = pcb::Component { footprint, id: c.id, origin: None, designator: c.designator.clone(), placement: c.placement, params: c.params.clone(), unique_id: String::new(), locked: false, part: String::new() };
            b.components.push(part.into());
        }
    }
    b.rules.clear();
}

/// The pieces of the split tracks and arcs that stay, and the originals whose pieces all go.
pub(super) fn cut_left(edges: &[(u64, [usize; 2], Option<[Point; 2]>)], gone: &[bool], pieces: &BTreeMap<u64, (Id, Cut)>) -> (Cuts, BTreeSet<Id>) {
    let mut cuts = Cuts::new();
    let mut whole = BTreeSet::new();
    for (e, x) in edges.iter().zip(gone) {
        let Some((id, cut)) = pieces.get(&e.0) else { continue };
        let left = cuts.entry(*id).or_default();
        if *x {
            whole.insert(*id);
        } else if !left.last_mut().is_some_and(|last| last.extend(*cut)) {
            left.push(*cut);
        }
    }
    let empty = cuts.iter().filter(|c| c.1.is_empty()).map(|c| *c.0).collect();
    cuts.retain(|id, left| whole.contains(id) && !left.is_empty());
    (cuts, empty)
}

/// How far along an arc a point within a micron of it lies, from 0 at its start to 1 at its end.
pub(super) fn on_arc(arc: Arc, p: Point) -> Option<f64> {
    let (dx, dy) = ((p.x - arc.centre.x) as f64, (p.y - arc.centre.y) as f64);
    if (dx == 0.0 && dy == 0.0) || arc.sweep == 0.0 {
        return None;
    }
    if (dx.hypot(dy) - arc.radius as f64).abs() > ON_LINE {
        return None;
    }
    let angle = dy.atan2(dx).to_degrees();
    let along = if arc.sweep > 0.0 { (angle - arc.start).rem_euclid(360.0) } else { (arc.start - angle).rem_euclid(360.0) };
    let u = along / arc.sweep.abs();
    (u > 0.0 && u < 1.0).then_some(u)
}

/// Where a straight track crosses an arc inside both.
pub(super) fn hits_arc(a: Point, b: Point, arc: Arc) -> Vec<Point> {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let (fx, fy) = ((a.x - arc.centre.x) as f64, (a.y - arc.centre.y) as f64);
    let (qa, qb) = (dx * dx + dy * dy, 2.0 * (fx * dx + fy * dy));
    let qc = fx * fx + fy * fy - (arc.radius as f64) * (arc.radius as f64);
    if qa == 0.0 {
        return vec![];
    }
    let disc = qb * qb - 4.0 * qa * qc;
    if disc <= 0.0 {
        return vec![];
    }
    let root = disc.sqrt();
    [-qb - root, -qb + root].into_iter().filter_map(|k| {
        let t = k / (2.0 * qa);
        (t > 0.0 && t < 1.0).then(|| Point { x: a.x + (dx * t).round() as Coord, y: a.y + (dy * t).round() as Coord })
    }).collect()
}

/// Split the older tracks of `net` where another track, a via or a pad of it joins them part-way,
/// so that a route that leaves one there replaces only the rest of it. Returns the track each
/// piece came from by the piece's own id.
fn split(b: &mut pcb::Board, net: pcb::NetId, fresh: &BTreeSet<Id>, locked: &BTreeSet<Id>) -> BTreeMap<u64, (Id, Cut)> {
    let mut stops: Vec<(Option<pcb::Layer>, Point)> = crate::commands::selmore::pieces(b, 0).into_iter().filter_map(|(p, _)| Some((p.layer.filter(|l| *l != pcb::Layer::MultiLayer), p.pad?.centre()))).collect();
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
    let boxes: Vec<Rect> = lines.iter().map(|l| Rect::new(l.1, l.2)).collect();
    let near_stops = Near::new(stops.iter().map(|s| Rect::new(s.1, s.1)).collect(), usual(&boxes));
    let near_lines = Near::new(boxes, 0);
    let mut from = BTreeMap::new();
    let mut id = u64::MAX;
    let mut out = Vec::with_capacity(b.items.len());
    for i in std::mem::take(&mut b.items) {
        if i.net != Some(net) || fresh.contains(&i.id) || locked.contains(&i.id) {
            out.push(i);
            continue;
        }
        if let pcb::Kind::Track { layer, a, b, .. } = i.kind {
            let area = Rect::new(a, b).inflate(2 * ON_LINE as i64);
            let crossed = near_lines.touching(area).into_iter().map(|l| &lines[l]).filter(|l| l.0 == layer).filter_map(|l| super::crossing(a, b, l.1, l.2));
            let on = |p: &Point| !super::near(*p, a) && !super::near(*p, b) && distance_to_segment(*p, a, b) <= ON_LINE;
            let mut at: Vec<Point> = near_stops.touching(area).into_iter().map(|s| stops[s]).filter(|(l, _)| l.is_none_or(|l| l == layer)).map(|s| s.1).chain(crossed).filter(on).collect();
            at.sort_by(|p, q| a.distance(*p).total_cmp(&a.distance(*q)));
            at.dedup_by(|p, q| super::near(*p, *q));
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
            let mut points: Vec<Point> = near_stops.touching(arc.bbox().inflate(ON_LINE as i64 + 1)).into_iter().map(|s| stops[s]).filter(|(l, _)| l.is_none_or(|l| l == layer)).map(|s| s.1).collect();
            points.extend(near_lines.touching(arc.bbox().inflate(1)).into_iter().map(|l| &lines[l]).filter(|l| l.0 == layer).flat_map(|l| hits_arc(l.1, l.2, arc)));
            let mut at: Vec<(f64, Point)> = points.into_iter().filter_map(|p| {
                if super::near(p, arc.start_point()) || super::near(p, arc.end_point()) {
                    return None;
                }
                on_arc(arc, p).map(|u| (u, Point::polar(arc.centre, arc.radius, arc.start + arc.sweep * u)))
            }).collect();
            at.sort_by(|a, b| a.0.total_cmp(&b.0));
            at.dedup_by(|a, b| super::near(a.1, b.1));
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
    let held = holding(b, net);
    let stay: BTreeSet<u64> = g.vias.iter().filter(|h| fresh.contains(&Id(h.id)) || b.is_locked(Id(h.id)) || held(h.at, h.radius)).map(|h| h.node).collect();
    g.via_nodes.iter().filter(|(v, _)| !stay.contains(v)).map(|(_, n)| *n).collect()
}

/// Whether a via of `net` at a place, with its radius, may be there for a pour, fill, region or
/// plane of the net. A plane is on the nets of the pours on its layer; without one, its net is not known.
pub(super) fn holding(b: &pcb::Board, net: pcb::NetId) -> impl Fn(Point, Coord) -> bool + '_ {
    let layers = copper::layers(b);
    let pour = |i: &pcb::Item| if let pcb::Kind::Pour(p) = &i.kind { Some((p.layer, p.net.or(i.net)?)) } else { None };
    let poured: BTreeSet<usize> = b.items.iter().filter_map(|i| copper::position(&layers, pour(i)?.0)).collect();
    let unknown = layers.iter().enumerate().any(|(k, l)| copper::plane(b, *l).is_some() && !poured.contains(&k));
    let areas: Vec<&pcb::Kind> = b.items.iter().filter(|i| match &i.kind {
        pcb::Kind::Pour(_) => pour(i).is_some_and(|p| p.1 == net),
        pcb::Kind::Fill { .. } | pcb::Kind::Region { .. } => i.net == Some(net),
        _ => false,
    }).map(|i| &i.kind).collect();
    // Copper that only meets the ring of the via joins it too.
    let meets = |p: &Polygon, at: Point, radius: Coord| {
        let edge = |ring: &Vec<Point>| (0..ring.len()).any(|i| distance_to_segment(at, ring[i], ring[(i + 1) % ring.len()]) <= radius as f64);
        p.contains(at) || edge(&p.outline) || p.holes.iter().any(edge)
    };
    move |at, radius| unknown || areas.iter().any(|k| match k {
        pcb::Kind::Pour(p) => coppercraft_model::outline::contains(&p.outline, at),
        pcb::Kind::Fill { a, b, angle, .. } => meets(&Polygon::new(coppercraft_model::outline::fill_ring(*a, *b, *angle)), at, radius),
        pcb::Kind::Region { polygon, .. } => meets(polygon, at, radius),
        _ => false,
    })
}

/// How an older edge stands to the new route. Nothing holds for a new edge.
#[derive(Clone, Copy, Default)]
struct Old {
    /// On a way through the older routing from one place the new route passes to another, with no
    /// other pad or held via on it: those have connections of their own.
    between: bool,
    /// The only link between two parts of the older routing.
    only: bool,
    /// Part of a run with no branch, pad or held via between places the new route passes (there may
    /// be several such runs side by side).
    direct: bool,
}

/// What of the older routing the new route may replace. `around` is as for `on_routes`.
fn replaceable(g: &Graph, joins: &[Vec<usize>], is_new: &[bool], around: &dyn Fn(usize, Vec<[usize; 2]>) -> Vec<bool>) -> Vec<Old> {
    let nodes = g.nodes.len();
    let old: Vec<usize> = (0..joins.len()).filter(|&e| !is_new[e]).collect();
    let on_new: BTreeSet<usize> = joins.iter().zip(is_new).filter(|(_, new)| **new).flat_map(|(j, _)| j.iter().copied()).collect();
    let passes = |n: usize| !on_new.contains(&n) && (matches!(g.nodes[n], Node::Free(..)) || g.loose.contains(&n));
    let mut group: Vec<usize> = (0..nodes + joins.len()).collect();
    for &e in &old {
        for &n in joins[e].iter().filter(|n| passes(**n)) {
            let (a, b) = (find(&mut group, nodes + e), find(&mut group, n));
            group[a] = b;
        }
    }
    let mut ends: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for &e in &old {
        ends.entry(find(&mut group, nodes + e)).or_default().extend(joins[e].iter().filter(|n| !passes(**n)));
    }
    ends.retain(|_, at| at.len() > 1 && at.iter().all(|n| on_new.contains(n)));
    let older: Vec<Vec<usize>> = joins.iter().zip(is_new).map(|(j, new)| if *new { vec![] } else { j.clone() }).collect();
    let older = links(&older, nodes);
    // With the places the new route passes joined to one more, the ways between them come back to it.
    let hub = nodes + joins.len();
    let own = older.iter().copied().filter(|l| on_new.contains(&l[1]) || passes(l[1]));
    let between = around(hub + 1, own.chain(on_new.iter().map(|&n| [n, hub])).collect());
    // An old edge is the only link when it is where blocks of the older routing meet.
    let mut ways = Blocks::new(hub, older);
    let mut out = vec![Old::default(); joins.len()];
    for &e in &old {
        out[e] = Old { between: between[nodes + e], only: !ways.joined_without(nodes + e, |_| true), direct: ends.contains_key(&find(&mut group, nodes + e)) };
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use coppercraft_model::geom::{Arc, Point, pt};
    use coppercraft_model::pcb;
    use serde_json::{Value, json};

    /// J1_CC2 of the USB hub as it was: down from the connector's pin, across at 45 degrees and
    /// along to R2.2. `old` are its corners in micrometres.
    fn board(old: &[[i64; 2]]) -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "30mm"]})).unwrap();
        pad(&mut s, "J", [15000, 20000]);
        pad(&mut s, "R", [10000, 12000]);
        line(&mut s, 0, old);
        s
    }

    fn pad(s: &mut Session, name: &str, at: [i64; 2]) {
        s.run("pcb.place.pad", json!({"at": um(at), "layer": 0, "name": name, "net": "N", "size": ["0.6mm", "0.6mm"]})).unwrap();
    }

    fn um(p: [i64; 2]) -> Value {
        json!([p[0] * 1000, p[1] * 1000])
    }

    fn line(s: &mut Session, layer: u8, pts: &[[i64; 2]]) {
        s.run("pcb.place.line", json!({"board": 0, "layer": layer, "points": pts.iter().map(|p| um(*p)).collect::<Vec<_>>(), "width": "0.25mm", "net": "N"})).unwrap();
    }

    fn route(s: &mut Session, pts: &[[i64; 2]]) -> Value {
        s.run("pcb.route.interactive", json!({"from": um(pts[0]), "layer": 0, "width": "0.25mm", "to_points": pts[1..].iter().map(|p| um(*p)).collect::<Vec<_>>()})).unwrap()
    }

    fn arc(s: &mut Session, centre: [i64; 2], radius: i64, start: f64, sweep: f64) {
        let id = s.project.new_id();
        let net = s.project.boards[0].net("N");
        let arc = Arc { centre: pt(centre[0] * 1000, centre[1] * 1000), radius: radius * 1000, start, sweep };
        s.project.boards[0].items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Arc { layer: pcb::Layer::Copper(0), arc, width: 250_000 } }.into());
    }

    fn unrouted(s: &mut Session) -> usize {
        let r = s.run("pcb.drc", json!({})).unwrap();
        r["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "unrouted").count()
    }

    /// The length of all the tracks, in micrometres.
    fn copper(s: &Session) -> i64 {
        length(s, false)
    }

    /// The length of all the tracks and arcs, in micrometres.
    fn copper_with_arcs(s: &Session) -> i64 {
        length(s, true)
    }

    fn length(s: &Session, arcs: bool) -> i64 {
        let len = |p: Point, q: Point| p.distance(q);
        (s.project.boards[0].items.iter().filter_map(|i| match i.kind {
            pcb::Kind::Track { a, b, .. } => Some(len(a, b)),
            pcb::Kind::Arc { arc, .. } if arcs => Some(arc.radius as f64 * arc.sweep.abs().to_radians()),
            _ => None,
        }).sum::<f64>() / 1000.0).round() as i64
    }

    fn long(pts: &[[i64; 2]]) -> i64 {
        pts.windows(2).map(|w| ((w[0][0] - w[1][0]) as f64).hypot((w[0][1] - w[1][1]) as f64)).sum::<f64>().round() as i64
    }

    const HIGH: [[i64; 2]; 4] = [[15000, 20000], [15000, 14000], [13000, 12000], [10000, 12000]];
    const LOW: [[i64; 2]; 5] = [[15000, 20000], [15000, 12000], [13500, 10500], [11500, 10500], [10000, 12000]];

    #[test]
    fn a_new_route_replaces_the_old_one_it_lies_partly_on() {
        for (old, new) in [(HIGH.as_slice(), LOW.as_slice()), (LOW.as_slice(), HIGH.as_slice())] {
            for back in [false, true] {
                let mut s = board(old);
                let mut way = new.to_vec();
                if back {
                    way.reverse();
                }
                let r = route(&mut s, &way);
                assert_eq!(copper(&s), long(new), "{back}: {r}");
                assert_eq!(r["replaced"].as_array().unwrap().len(), old.len() - 1, "{r}");
                assert_eq!(unrouted(&mut s), 0);
                s.undo();
                assert_eq!(copper(&s), long(old), "one undo step brings the old route back");
            }
        }
    }

    #[test]
    fn a_route_that_leaves_and_joins_a_track_part_way_replaces_only_that_part() {
        // From the middle of a track to a pad: the pin keeps its end of that track.
        let mut s = board(&HIGH);
        let r = route(&mut s, &[[15000, 17000], [11000, 13000], [10000, 12000]]);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        assert_eq!(copper(&s), 3000 + long(&[[15000, 17000], [10000, 12000]]), "{r}");
        // From a pad onto the middle of a track.
        let mut s = board(&HIGH);
        let r = route(&mut s, &[[10000, 12000], [15000, 17000]]);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        assert_eq!(copper(&s), 3000 + long(&[[15000, 17000], [10000, 12000]]), "{r}");
        // Round the middle of one long track, which is left in two pieces.
        let mut s = board(&[[15000, 20000], [15000, 5000], [10000, 5000], [10000, 12000]]);
        let round = [[15000, 18000], [17000, 16000], [17000, 10000], [15000, 8000]];
        let r = route(&mut s, &round);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        assert_eq!(copper(&s), 2000 + 3000 + 5000 + 7000 + long(&round), "{r}");
    }

    #[test]
    fn a_new_route_cuts_a_rounded_bump_arc_at_its_top() {
        let mut s = board(&[[15000, 20000], [15000, 18000]]);
        arc(&mut s, [14000, 18000], 1000, 0.0, 180.0);
        line(&mut s, 0, &[[13000, 18000], [10000, 12000]]);
        let was = s.project.clone();
        let new = [[15000, 20000], [14000, 19000]];
        let r = route(&mut s, &new);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        let arcs: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Arc { arc, .. } = i.kind { Some(arc) } else { None }).collect();
        assert_eq!(arcs.len(), 1, "{r}");
        let arc = arcs[0];
        assert!(arc.centre.distance(pt(14_000_000, 18_000_000)) <= 1_000.0, "{r}: {arc:?}");
        assert!((arc.radius - 1_000_000).abs() <= 1_000, "{r}: {arc:?}");
        assert!(arc.start_point().distance(pt(14_000_000, 19_000_000)) <= 1_000.0, "{r}: {arc:?}");
        assert!(arc.end_point().distance(pt(13_000_000, 18_000_000)) <= 1_000.0, "{r}: {arc:?}");
        let rest = long(&[[13000, 18000], [10000, 12000]]);
        let expected = long(&new) + rest + (1000.0 * std::f64::consts::FRAC_PI_2).round() as i64;
        assert!((copper_with_arcs(&s) - expected).abs() <= 2, "{r}: {} vs {expected}", copper_with_arcs(&s));
        s.undo();
        assert!(s.project == was, "one undo step brings the old route back");
    }

    #[test]
    fn a_new_route_cuts_a_rounded_bump_arc_drawn_the_other_way_at_its_top() {
        let mut s = board(&[[15000, 20000], [15000, 18000]]);
        arc(&mut s, [14000, 18000], 1000, 180.0, -180.0);
        line(&mut s, 0, &[[13000, 18000], [10000, 12000]]);
        let was = s.project.clone();
        let new = [[15000, 20000], [14000, 19000]];
        let r = route(&mut s, &new);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        let arcs: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Arc { arc, .. } = i.kind { Some(arc) } else { None }).collect();
        assert_eq!(arcs.len(), 1, "{r}");
        let arc = arcs[0];
        assert!(arc.centre.distance(pt(14_000_000, 18_000_000)) <= 1_000.0, "{r}: {arc:?}");
        assert!((arc.radius - 1_000_000).abs() <= 1_000, "{r}: {arc:?}");
        assert!(arc.start_point().distance(pt(13_000_000, 18_000_000)) <= 1_000.0, "{r}: {arc:?}");
        assert!(arc.end_point().distance(pt(14_000_000, 19_000_000)) <= 1_000.0, "{r}: {arc:?}");
        let rest = long(&[[13000, 18000], [10000, 12000]]);
        let expected = long(&new) + rest + (1000.0 * std::f64::consts::FRAC_PI_2).round() as i64;
        assert!((copper_with_arcs(&s) - expected).abs() <= 2, "{r}: {} vs {expected}", copper_with_arcs(&s));
        s.undo();
        assert!(s.project == was, "one undo step brings the old route back");
    }

    #[test]
    fn a_new_route_to_the_corner_of_a_square_bump_leaves_no_short_piece() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        pad(&mut s, "J", [10000, 20000]);
        pad(&mut s, "R", [40000, 20000]);
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [um([10000, 20000]), um([40000, 20000])], "width": "0.2mm", "net": "N"})).unwrap();
        s.run("pcb.route.tune_length", json!({"net": "N", "target": 30_200_000, "style": "accordion", "corners": "square"})).unwrap();
        let old: Vec<u64> = s.project.boards[0].items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Track { .. })).map(|i| i.id.0).collect();
        let r_pad = pt(40_000_000, 20_000_000);
        let (last, corner) = s.project.boards[0].items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Track { a, b, .. } if *a == r_pad => Some((i.id.0, *b)),
            pcb::Kind::Track { a, b, .. } if *b == r_pad => Some((i.id.0, *a)),
            _ => None,
        }).unwrap();
        let at = [corner.x / 1000, corner.y / 1000];
        let new = [[10000, 20000], [10000, 10000], [at[0], 10000], at];
        let r = route(&mut s, &new);
        let stayed: Vec<u64> = s.project.boards[0].items.iter().filter(|i| old.contains(&i.id.0)).map(|i| i.id.0).collect();
        assert_eq!(stayed, vec![last], "{r}");
        assert_eq!(unrouted(&mut s), 0, "{r}");
        for i in &s.project.boards[0].items {
            if let pcb::Kind::Track { a, b, width, .. } = i.kind {
                assert!(a.distance(b) > width as f64, "{r}: short piece {} left", i.id.0);
            }
        }
        let rest = long(&[at, [40000, 20000]]);
        assert_eq!(copper(&s), long(&new) + rest, "{r}");
    }

    #[test]
    fn a_new_route_to_a_taller_bump_corner_leaves_no_piece_beside_it() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        pad(&mut s, "J", [10000, 20000]);
        pad(&mut s, "R", [40000, 20000]);
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [um([10000, 20000]), um([40000, 20000])], "width": "0.2mm", "net": "N"})).unwrap();
        s.run("pcb.route.tune_length", json!({"net": "N", "target": 30_300_000, "style": "accordion", "corners": "square"})).unwrap();
        let old: Vec<u64> = s.project.boards[0].items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Track { .. })).map(|i| i.id.0).collect();
        let r_pad = pt(40_000_000, 20_000_000);
        let (last, corner) = s.project.boards[0].items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Track { a, b, .. } if *a == r_pad => Some((i.id.0, *b)),
            pcb::Kind::Track { a, b, .. } if *b == r_pad => Some((i.id.0, *a)),
            _ => None,
        }).unwrap();
        let at = [corner.x / 1000, corner.y / 1000];
        let new = [[10000, 20000], [10000, 10000], [at[0], 10000], at];
        let r = route(&mut s, &new);
        let stayed: Vec<u64> = s.project.boards[0].items.iter().filter(|i| old.contains(&i.id.0)).map(|i| i.id.0).collect();
        assert_eq!(stayed, vec![last], "{r}");
        assert_eq!(unrouted(&mut s), 0, "{r}");
        for i in &s.project.boards[0].items {
            if let pcb::Kind::Track { a, b, width, .. } = i.kind {
                assert!(a.distance(b) > width as f64, "{r}: short piece {} left", i.id.0);
            }
        }
        let rest = long(&[at, [40000, 20000]]);
        assert_eq!(copper(&s), long(&new) + rest, "{r}");
    }

    #[test]
    fn a_new_route_keeps_an_arc_way_to_a_branch() {
        let mut s = board(&[[15000, 20000], [15000, 18000]]);
        arc(&mut s, [14000, 18000], 1000, 0.0, 270.0);
        line(&mut s, 0, &[[14000, 17000], [10000, 12000]]);
        pad(&mut s, "T", [6000, 18000]);
        line(&mut s, 0, &[[13000, 18000], [6000, 18000]]);
        let new = [[15000, 20000], [14000, 19000]];
        let r = route(&mut s, &new);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        let arcs: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Arc { arc, .. } = i.kind { Some(arc) } else { None }).collect();
        assert_eq!(arcs.len(), 1, "{r}");
        let arc = arcs[0];
        assert!(arc.centre.distance(pt(14_000_000, 18_000_000)) <= 1_000.0, "{r}: {arc:?}");
        assert!((arc.radius - 1_000_000).abs() <= 1_000, "{r}: {arc:?}");
        assert!(arc.start_point().distance(pt(14_000_000, 19_000_000)) <= 1_000.0, "{r}: {arc:?}");
        assert!(arc.end_point().distance(pt(14_000_000, 17_000_000)) <= 1_000.0, "{r}: {arc:?}");
        let (y, t) = (pt(13_000_000, 18_000_000), pt(6_000_000, 18_000_000));
        assert!(s.project.boards[0].items.iter().any(|i| matches!(&i.kind, pcb::Kind::Track { a, b, .. } if (*a == y && *b == t) || (*a == t && *b == y))), "{r}");
        let rest = long(&[[14000, 17000], [10000, 12000]]);
        let branch = long(&[[13000, 18000], [6000, 18000]]);
        let expected = long(&new) + rest + branch + (1000.0 * std::f64::consts::PI).round() as i64;
        assert!((copper_with_arcs(&s) - expected).abs() <= 2, "{r}: {} vs {expected}", copper_with_arcs(&s));
    }

    #[test]
    fn a_new_route_replaces_all_of_a_length_tuned_one() {
        let mut tried = 0;
        for (style, corners) in ["accordion", "sawtooth", "trombone"].iter().flat_map(|s| ["rounded", "45", "square"].map(|c| (s, c))) {
            // One U has less room to add length than many bumps.
            let step = if *style == "trombone" { 150_000 } else { 450_000 };
            for (width, target) in ["0.1mm", "0.2mm", "0.3mm"].iter().flat_map(|w| (0..7).map(move |k| (w, 30_700_000 + k * step))) {
                let case = format!("{style} {corners} {width} {target}");
                let mut s = crate::session();
                s.run("pcb.board.add", json!({"name": "B"})).unwrap();
                s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
                pad(&mut s, "J", [10000, 20000]);
                pad(&mut s, "R", [40000, 20000]);
                s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [um([10000, 20000]), um([40000, 20000])], "width": width, "net": "N"})).unwrap();
                s.run("pcb.route.tune_length", json!({"net": "N", "target": target, "style": style, "corners": corners})).unwrap_or_else(|e| panic!("{case}: {e}"));
                let r = route(&mut s, &[[10000, 20000], [15000, 35000], [35000, 35000], [40000, 20000]]);
                let left: Vec<u64> = s.project.boards[0].items.iter().filter(|i| !matches!(i.kind, pcb::Kind::Pad(_))).map(|i| i.id.0).collect();
                assert_eq!(json!(left), r["ids"], "{case}: {r}");
                assert_eq!(unrouted(&mut s), 0, "{case}");
                tried += 1;
            }
        }
        assert_eq!(tried, 189);
    }

    /// Tracks that end a little beside the middle of a pad or via, with a short piece on to it.
    #[test]
    fn a_route_replaced_takes_the_short_pieces_in_its_pads_and_vias_along() {
        for (jog, at) in [0, 50, 100, 200, 250, 300, 400].into_iter().flat_map(|j| (0..5).map(move |at| (j, at))) {
            let mut s = crate::session();
            s.run("pcb.board.add", json!({"name": "B"})).unwrap();
            s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
            pad(&mut s, "J", [5000, 10000]);
            pad(&mut s, "R", [35000, 10000]);
            // Off the middle: where the first via is reached or left, the second one, or a pad.
            let off = |k: usize| 10000 - if at == k { jog } else { 0 };
            line(&mut s, 0, &[[5000, 10000], [5000, off(0)], [15000, off(1)], [15000, 10000]]);
            line(&mut s, 1, &[[15000, 10000], [15000, off(2)], [25000, off(3)], [25000, 10000]]);
            line(&mut s, 0, &[[25000, 10000], [25000, off(4)], [35000, 10000]]);
            [[15000, 10000], [25000, 10000]].into_iter().for_each(|p| via(&mut s, p));
            let was = s.project.clone();
            let r = route(&mut s, &[[5000, 10000], [5000, 40000], [35000, 40000], [35000, 10000]]);
            let left: Vec<u64> = s.project.boards[0].items.iter().filter(|i| !matches!(i.kind, pcb::Kind::Pad(_))).map(|i| i.id.0).collect();
            assert_eq!(json!(left), r["ids"], "{jog} {at}: {r}");
            assert_eq!(unrouted(&mut s), 0, "{jog} {at}");
            s.undo();
            assert!(s.project == was, "{jog} {at}: one undo step brings all of it back");
        }
    }

    #[test]
    fn a_route_replaced_takes_a_last_bend_just_outside_the_pad_along() {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]})).unwrap();
        for (name, at) in [("A", [5000, 5000]), ("B", [15000, 5000])] {
            s.run("pcb.place.pad", json!({"at": um(at), "layer": 0, "name": name, "net": "N", "size": ["0.4mm", "0.4mm"]})).unwrap();
        }
        line(&mut s, 0, &[[5000, 5000], [6000, 7500], [10000, 10000], [14780, 5000], [15000, 5000]]);
        let old: Vec<u64> = s.project.boards[0].items.iter().filter(|i| matches!(&i.kind, pcb::Kind::Track { .. })).map(|i| i.id.0).collect();
        let r = route(&mut s, &[[5000, 5000], [5000, 13000], [15000, 13000], [15000, 5000]]);
        assert!(old.iter().all(|id| s.project.boards[0].items.iter().all(|i| i.id.0 != *id)), "{r}");
        assert_eq!(unrouted(&mut s), 0, "{r}");
    }

    #[test]
    fn a_third_route_replaces_both_that_were_left_side_by_side() {
        let mut s = board(&HIGH);
        line(&mut s, 0, &LOW);
        let new = [[15000, 20000], [15000, 17000], [10000, 12000]];
        let r = route(&mut s, &new);
        assert_eq!(copper(&s), long(&new), "{r}");
        assert_eq!(unrouted(&mut s), 0);
    }

    #[test]
    fn a_fill_or_region_keeps_only_the_vias_it_touches() {
        for kind in ["fill", "region"] {
            // Away from the vias, over both, and with its edge on their rings but not their middles.
            for (covers, a) in [(false, ["1mm", "1mm", "3mm", "3mm"]), (true, ["17mm", "11mm", "19mm", "21mm"]), (true, ["18.1mm", "11mm", "19mm", "21mm"])] {
                let mut s = board(&[[15000, 20000], [18000, 20000]]);
                line(&mut s, 1, &[[18000, 20000], [18000, 12000]]);
                line(&mut s, 0, &[[18000, 12000], [10000, 12000]]);
                for at in [[18000, 20000], [18000, 12000]] {
                    via(&mut s, at);
                }
                if kind == "fill" {
                    s.run("pcb.place.fill", json!({"net": "N", "layer": "top", "a": [a[0], a[1]], "b": [a[2], a[3]]})).unwrap();
                } else {
                    s.run("pcb.place.region", json!({"net": "N", "layer": "top", "kind": "copper", "points": [[a[0], a[1]], [a[2], a[1]], [a[2], a[3]], [a[0], a[3]]]})).unwrap();
                }
                let r = route(&mut s, &HIGH);
                let left = vias(&s);
                assert_eq!(left, if covers { 2 } else { 0 }, "{kind} covers={covers}: {r}");
                assert_eq!(unrouted(&mut s), 0, "{kind} covers={covers}: {r}");
            }
        }
    }

    #[test]
    fn a_route_replaced_takes_its_vias_along_unless_a_pour_needs_them() {
        for pour in [false, true] {
            let mut s = board(&[[15000, 20000], [18000, 20000]]);
            line(&mut s, 1, &[[18000, 20000], [18000, 12000]]);
            line(&mut s, 0, &[[18000, 12000], [10000, 12000]]);
            for at in [[18000, 20000], [18000, 12000]] {
                s.run("pcb.place.via", json!({"board": 0, "at": um(at), "diameter": "0.6mm", "hole": "0.3mm", "net": "N"})).unwrap();
            }
            if pour {
                s.run("pcb.pour.add", json!({"net": "N", "layer": "bottom", "points": [["16mm", "10mm"], ["20mm", "10mm"], ["20mm", "22mm"], ["16mm", "22mm"]]})).unwrap();
            }
            let r = route(&mut s, &HIGH);
            let vias = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Via(_))).count();
            assert_eq!(vias, if pour { 2 } else { 0 }, "{r}");
            assert!(pour || copper(&s) == long(&HIGH), "{r}");
            assert_eq!(unrouted(&mut s), 0, "{r}");
        }
    }

    fn via(s: &mut Session, at: [i64; 2]) {
        s.run("pcb.place.via", json!({"board": 0, "at": um(at), "diameter": "0.6mm", "hole": "0.3mm", "net": "N"})).unwrap();
    }

    fn vias(s: &Session) -> usize {
        s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Via(_))).count()
    }

    /// A route down to the bottom and up again, on four layers of which the second is a plane: of
    /// no net known, of another net or of this one.
    #[test]
    fn a_plane_keeps_the_vias_of_its_own_net_only() {
        for (plane, stay) in [("", 2), ("GND", 0), ("N", 2)] {
            let mut s = board(&[[15000, 20000], [18000, 20000]]);
            s.run("pcb.stackup", json!({"board": 0, "layers": ["Top Layer", {"name": "Plane", "kind": "plane"}, "Signal", "Bottom Layer"]})).unwrap();
            line(&mut s, 3, &[[18000, 20000], [18000, 12000]]);
            line(&mut s, 0, &[[18000, 12000], [10000, 12000]]);
            [[18000, 20000], [18000, 12000]].into_iter().for_each(|at| via(&mut s, at));
            if !plane.is_empty() {
                s.run("pcb.place.pad", json!({"at": ["25mm", "25mm"], "layer": 0, "name": "G", "net": "GND", "size": ["0.6mm", "0.6mm"]})).unwrap();
                s.run("pcb.pour.add", json!({"net": plane, "layer": "Plane", "points": [["1mm", "1mm"], ["29mm", "1mm"], ["29mm", "29mm"], ["1mm", "29mm"]]})).unwrap();
            }
            let was = s.project.clone();
            let r = route(&mut s, &HIGH);
            assert_eq!(vias(&s), stay, "{plane}: {r}");
            assert_eq!(copper(&s) == long(&HIGH), stay == 0, "{plane}: {r}");
            assert_eq!(unrouted(&mut s), 0, "{plane}: {r}");
            s.undo();
            assert!(s.project == was, "{plane}: one undo step brings all of it back");
        }
    }

    #[test]
    fn a_route_to_a_via_a_pour_needs_replaces_the_old_one_there() {
        let mut s = board(&HIGH);
        let old = [[15000, 20000], [20000, 20000], [20000, 24000]];
        line(&mut s, 0, &old);
        via(&mut s, [20000, 24000]);
        s.run("pcb.pour.add", json!({"net": "N", "layer": "bottom", "points": [["16mm", "22mm"], ["24mm", "22mm"], ["24mm", "28mm"], ["16mm", "28mm"]]})).unwrap();
        let new = [[15000, 20000], [15000, 24000], [20000, 24000]];
        let r = route(&mut s, &new);
        assert_eq!((copper(&s), vias(&s)), (long(&HIGH) + long(&new), 1), "{r}");
    }

    #[test]
    fn nothing_goes_but_what_is_between_the_places_the_new_route_joins() {
        let mut s = board(&HIGH);
        // More of the net beyond both pads: a stub, a loop between two more pads, and a ring.
        pad(&mut s, "T", [20000, 25000]);
        line(&mut s, 0, &[[15000, 20000], [15000, 25000], [20000, 25000]]);
        line(&mut s, 0, &[[15000, 20000], [20000, 20000], [20000, 25000]]);
        line(&mut s, 0, &[[10000, 12000], [6000, 12000], [6000, 8000], [3000, 8000], [3000, 12000], [6000, 12000]]);
        line(&mut s, 0, &[[10000, 12000], [10000, 6000]]);
        let rest = copper(&s) - long(&HIGH);
        let r = route(&mut s, &LOW);
        assert_eq!(copper(&s) - long(&LOW), rest, "{r}");
        // One that ends in the open, or on routing it was not joined to, replaces nothing.
        let all = copper(&s);
        let open = [[15000, 20000], [12000, 23000]];
        let r = route(&mut s, &open);
        assert!((copper(&s) - all - long(&open)).abs() <= 1, "{r}");
        assert_eq!(r["replaced"], json!([]));
    }

    #[test]
    fn what_was_there_on_purpose_stays() {
        // A branch to another pad keeps the part of the old route it needs.
        let mut s = board(&HIGH);
        pad(&mut s, "T", [20000, 12000]);
        line(&mut s, 0, &[[15000, 14000], [18000, 14000], [20000, 12000]]);
        let r = route(&mut s, &[[15000, 20000], [10000, 15000], [10000, 12000]]);
        assert_eq!(unrouted(&mut s), 0, "{r}");
        // A ring through pads is a loop already: a chord across it takes nothing away.
        let ring = [[15000, 20000], [15000, 12000], [10000, 12000], [10000, 20000], [15000, 20000]];
        let mut s = board(&ring);
        pad(&mut s, "A", [15000, 12000]);
        pad(&mut s, "C", [10000, 20000]);
        let chord = [[15000, 20000], [12000, 17000], [12000, 14000], [10000, 12000]];
        let r = route(&mut s, &chord);
        assert_eq!(copper(&s) - long(&chord), long(&ring), "{r}");
        // Turned off, both routes stay.
        let (from, to): (_, Vec<_>) = (um(LOW[0]), LOW[1..].iter().map(|p| um(*p)).collect());
        let mut s = board(&HIGH);
        let r = s.run("pcb.route.interactive", json!({"from": from, "layer": 0, "width": "0.25mm", "to_points": to, "remove_loops": false})).unwrap();
        assert_eq!(copper(&s), long(&HIGH) + long(&LOW), "{r}");
        assert_eq!(r["replaced"], json!([]));
    }

    /// The old way goes by way of another pad: those are two connections, not the one routed now.
    #[test]
    fn a_way_through_another_pad_stays() {
        let mut s = board(&HIGH);
        pad(&mut s, "T", [15000, 14000]);
        let new = [[15000, 20000], [10000, 15000], [10000, 12000]];
        let r = route(&mut s, &new);
        assert_eq!((copper(&s), &r["replaced"]), (long(&HIGH) + long(&new), &json!([])));
        // Drawn over that pad, the route replaces both.
        let mut s = board(&HIGH);
        pad(&mut s, "T", [15000, 14000]);
        let new = [[15000, 20000], [12000, 17000], [15000, 14000], [15000, 12000], [13500, 10500], [11500, 10500], [10000, 12000]];
        let r = route(&mut s, &new);
        assert_eq!((copper(&s), unrouted(&mut s)), (long(&new), 0), "{r}");
    }

    /// A branch half way needs only one side of the old route.
    #[test]
    fn a_branch_keeps_one_way_to_it() {
        let mut s = board(&HIGH);
        pad(&mut s, "T", [20000, 14000]);
        let branch = [[15000, 14000], [20000, 14000]];
        line(&mut s, 0, &branch);
        let new = [[15000, 20000], [10000, 15000], [10000, 12000]];
        let r = route(&mut s, &new);
        assert_eq!((copper(&s), unrouted(&mut s)), (long(&HIGH[1..]) + long(&branch) + long(&new), 0), "{r}");
        s.undo();
        assert_eq!(copper(&s), long(&HIGH) + long(&branch));
    }
}
