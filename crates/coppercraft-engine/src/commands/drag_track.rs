//! Dragging one track, or the two halves of a differential pair: it slides square to itself, the
//! tracks at its ends stretch and shrink along their own lines, and one that is used up makes way
//! for a straight piece to the pad (or the next corner) at 45 degrees to the dragged track. A rounded
//! corner at an end goes along whole.

use coppercraft_model::{
    Id,
    geom::{Arc, Point, pt},
    pcb,
};
use serde_json::json;

use super::drag::{Port, TOUCH, cross_point, left_off, nearest_on, on_arc, on_segment, wiring};
use crate::{Error, Result, Session, commands::board_mut};

mod corner;
mod joint;
mod loose;
mod pair;
mod run;
pub(super) use joint::Whole;
pub(super) use loose::drag_loose;
pub(super) use pair::{Pairs, bumpy, crests, partner};
use run::{Cut, Run};

type Line = (Point, Point);

/// Push Obstacles sees an arc as a few straight lines at most this far off it, that much wider on
/// each side: it goes round them one by one.
pub(super) const ARC_SLACK: i64 = 5_000;

/// A dragged track as it was, and what meets it.
struct Slide<'a> {
    b: &'a pcb::Board,
    i: usize,
    layer: pcb::Layer,
    width: i64,
    ends: [Point; 2],
    /// The tracks and arcs of its layer and net, by index.
    wiring: Vec<usize>,
    lands: Vec<&'a Port>,
    met: [Met; 2],
    corners: [Option<corner::Corner>; 2],
    /// The run it stands for, when that has bumps or is the half of a pair with some: then `ends`
    /// are the ends of the run, and all of it moves.
    run: Option<&'a Run>,
}

/// What meets one end of the track.
#[derive(Default)]
struct Met {
    /// Tracks ending there too, each with its far end.
    next: Vec<(usize, Point)>,
    /// Ending on an arc, which does not stretch.
    arc: bool,
    /// Tracks the end lies on the middle of.
    trunks: Vec<Line>,
    in_port: bool,
}

/// Where one end of the track goes.
enum Side {
    /// Right here, on the line of the dragged track.
    At(Point),
    /// This place, reached going the given way (zero: any way will do), wants a piece to the line.
    From(Point, Point),
}

/// What a drag changes on the board, for one track.
#[derive(Default)]
struct Plan {
    item: usize,
    ends: [Point; 2],
    /// The end of track `.0` at `.1` goes to `.2`.
    moved: Vec<(usize, Point, Point)>,
    gone: Vec<usize>,
    add: Vec<Line>,
    /// The items of a run, which all move by `off`; after that, ends change as in `moved`.
    slid: Vec<usize>,
    off: Point,
    trim: Vec<(usize, Point, Point)>,
    /// Arcs that change, and new ones with their widths.
    bent: Vec<(usize, Arc)>,
    curves: Vec<(Arc, i64)>,
    /// The straight pieces inside split half turns, as wide as their arcs.
    straight: Vec<(Line, i64)>,
}

impl Plan {
    /// Whatever would meet at `from` meets at `to`.
    fn rejoin(&mut self, from: Point, to: Point) {
        for p in self.moved.iter_mut().map(|m| &mut m.2).chain(self.add.iter_mut().chain(self.straight.iter_mut().map(|s| &mut s.0)).flat_map(|l| [&mut l.0, &mut l.1])) {
            if *p == from { *p = to }
        }
    }
}

/// Where two lines cross, or None when they run (nearly) the same way.
fn meet(a: Point, r: Point, c: Point, q: Point) -> Option<Point> {
    let sine = r.cross(q) as f64 / (r.length() * q.length()).max(1.0);
    (sine.abs() > 0.02).then(|| cross_point(a, r, c, q)).flatten()
}

fn scaled(v: Point, by: f64) -> Point {
    pt((v.x as f64 * by).round() as i64, (v.y as f64 * by).round() as i64)
}

/// `v` without the rounding that keeps it off a true 45 degrees.
fn trued(v: Point) -> Point {
    let (x, y) = (v.x.abs(), v.y.abs());
    if x.min(y) > 4 * TOUCH && (x - y).abs() <= 2 * TOUCH { pt(v.x.signum() * x, v.y.signum() * x) } else { v }
}

impl<'a> Slide<'a> {
    fn new(b: &'a pcb::Board, all: &'a [Port], i: usize, run: Option<&'a Run>) -> Option<Slide<'a>> {
        let pcb::Kind::Track { layer, a, b: e, width } = b.items[i].kind else { return None };
        let net = b.items[i].net;
        let [a, e] = run.map_or([a, e], |r| r.ends);
        let mut s = Slide { b, i, layer, width, ends: [a, e], wiring: wiring(b, layer, net), lands: all.iter().filter(|p| p.reaches(layer, net)).collect(), met: Default::default(), corners: [None, None], run };
        if let Some(run) = run {
            let own: std::collections::HashSet<usize> = run.items.iter().copied().collect();
            s.wiring.retain(|j| !own.contains(j));
        }
        s.met = [a, e].map(|q| s.met_at(q, &[i]));
        s.corners = corner::corners(&s);
        (a != e).then_some(s)
    }

    /// What is at `q`, less the items `but`.
    fn met_at(&self, q: Point, but: &[usize]) -> Met {
        let mut m = Met { in_port: self.held(q), ..Met::default() };
        for &j in self.wiring.iter().filter(|j| !but.contains(j)) {
            match &self.b.items[j].kind {
                pcb::Kind::Track { a, b, .. } if *a == q => m.next.push((j, *b)),
                pcb::Kind::Track { a, b, .. } if *b == q => m.next.push((j, *a)),
                // Only copper is wired: a drawing line on an arc or another line's middle joins nothing.
                pcb::Kind::Track { a, b, .. } if self.layer.is_copper() && on_segment(q, (*a, *b)) => m.trunks.push((*a, *b)),
                pcb::Kind::Arc { arc, .. } if self.layer.is_copper() => m.arc |= on_arc(arc, q),
                _ => {}
            }
        }
        m
    }

    fn held(&self, q: Point) -> bool {
        self.lands.iter().any(|p| p.holds(self.layer, None, q))
    }

    /// What taking the end `near` of track `j` back to `x` would leave unjoined, farthest first.
    fn left(&self, j: usize, but: &[usize], line: Line, x: Point) -> Option<Point> {
        let skip: Vec<usize> = but.iter().copied().chain([self.i, j]).collect();
        left_off(self.b, &self.wiring, &self.lands, &skip, self.layer, line, x)
    }

    /// Where end `k` goes when the track moves by `off`; the changes to others go in `plan`.
    fn end(&self, k: usize, off: Point, plan: &mut Plan) -> Side {
        let (from, m) = (self.ends[k], &self.met[k]);
        let (line, dir) = (self.ends[0] + off, self.ends[1] - self.ends[0]);
        let foot = from + off;
        if self.run.is_some_and(|r| r.stuck[k]) {
            return Side::From(from, self.ahead(k));
        }
        if let Some(c) = &self.corners[k] {
            return Side::At(c.sharp(from, off));
        }
        if !self.layer.is_copper() {
            // Drawing never gains a piece: what met this end comes with it.
            let x = if let [(j, far)] = m.next[..] { meet(far, from - far, line, dir).filter(|&x| self.left(j, &[], (far, from), x).is_none()) } else { None };
            let to = x.unwrap_or(foot);
            plan.moved.extend(m.next.iter().map(|n| (n.0, from, to)));
            return Side::At(to);
        }
        if m.next.is_empty() && m.trunks.is_empty() && !m.arc {
            // Off the centre of a pad it may stay off centre.
            let centred = self.lands.iter().any(|p| p.at.distance(from) <= TOUCH as f64);
            if !m.in_port || !centred && self.held(foot) {
                return Side::At(foot);
            }
        }
        // On the middle of another track it slides along that, to its end at most.
        if !m.trunks.is_empty() {
            let on = m.trunks.iter().find_map(|&(p, q)| meet(p, q - p, line, dir).map(|x| (x, nearest_on(&[p, q], x), if (x - from).dot(q - p) > 0 { q - p } else { p - q })));
            return match on {
                Some((x, stop, _)) if x.distance(stop) <= TOUCH as f64 => Side::At(x),
                Some((_, stop, way)) => Side::From(stop, way),
                None => Side::From(from, Point::ZERO),
            };
        }
        // One track, held by nothing its far end is not held by too: it stretches or shrinks.
        if let [(j, far)] = m.next[..]
            && !m.arc
            && self.lands.iter().filter(|p| p.holds(self.layer, None, from)).all(|p| p.holds(self.layer, None, far))
        {
            return self.follow(k, (j, far, from), (line, dir), plan);
        }
        // Else it may slide along any of them as far as that goes.
        let tee = m.next.iter().find_map(|&(_, far)| meet(far, from - far, line, dir).filter(|&x| on_segment(x, (from, far))));
        tee.map_or(Side::From(from, if let [(_, far)] = m.next[..] { from - far } else { Point::ZERO }), Side::At)
    }

    /// Stretch or shrink the track `j` from `far` to `near` to the dragged line; past its far end
    /// it goes, and the next one along takes over.
    fn follow(&self, k: usize, (mut j, mut far, mut near): (usize, Point, Point), (line, dir): Line, plan: &mut Plan) -> Side {
        let mut used: Vec<usize> = vec![];
        let ahead = self.ahead(k);
        let mut last = Point::ZERO;
        loop {
            let way = near - far;
            let Some(x) = meet(far, way, line, dir) else { return Side::From(near, way) };
            if (x - far).dot(way) > 0 {
                if way.dot(ahead) < 0 && last != Point::ZERO {
                    // The corner that went kept this one from being sharp: leave a short one.
                    let back = (last.length().min(x.distance(far) / 2.0)) / way.length();
                    let c = x - scaled(way, back);
                    if let Some(to) = meet(c, last, line, dir).filter(|&to| (to - x).dot(ahead) > 0)
                        && self.left(j, &used, (far, near), c).is_none()
                    {
                        plan.moved.push((j, near, c));
                        plan.add.push((c, to));
                        return Side::At(to);
                    }
                }
                // Something joined to it part way keeps it that long; the dragged one meets its middle.
                let to = self.left(j, &used, (far, near), x).unwrap_or(x);
                if to != near {
                    plan.moved.push((j, near, to));
                }
                return Side::At(x);
            }
            if let Some(q) = self.left(j, &used, (far, near), far) {
                if q != near {
                    plan.moved.push((j, near, q));
                }
                return Side::From(far, Point::ZERO);
            }
            plan.gone.push(j);
            used.push(j);
            last = way;
            let but: Vec<usize> = used.iter().copied().chain([self.i]).collect();
            let m = self.met_at(far, &but);
            match m.next[..] {
                [(n, nf)] if !m.in_port && !m.arc && m.trunks.is_empty() && !self.met[1 - k].next.iter().any(|o| o.0 == n) => (j, near, far) = (n, far, nf),
                _ => return Side::From(far, Point::ZERO),
            }
        }
    }

    /// The way from end `k` into the track.
    fn ahead(&self, k: usize) -> Point {
        let dir = self.ends[1] - self.ends[0];
        if k == 0 { dir } else { Point::ZERO - dir }
    }

    /// The board after the track moves by `off`; None when it would turn inside out. The half of a
    /// pair goes `lead` straight on at each end before it turns, and only at 45 degrees.
    fn plan(&self, off: Point, lead: Option<[f64; 2]>) -> Option<Plan> {
        let mut plan = Plan { item: self.i, ..Plan::default() };
        let (line, dir) = (self.ends[0] + off, self.ends[1] - self.ends[0]);
        let sides = [self.end(0, off, &mut plan), self.end(1, off, &mut plan)];
        let mut touched: Vec<usize> = plan.moved.iter().map(|m| m.0).chain(plan.gone.iter().copied()).collect();
        let n = touched.len();
        touched.sort_unstable();
        touched.dedup();
        let along = |p: Point| (p - line).dot(dir) as f64 / dir.length();
        let [from, to] = [&sides[0], &sides[1]].map(|s| match s { Side::At(p) | Side::From(p, _) => along(*p) });
        let loose = sides.iter().filter(|s| matches!(s, Side::From(..))).count();
        let len = to - from;
        if touched.len() < n || len < (if loose > 0 { 4 * TOUCH } else { -TOUCH }) as f64 {
            return None;
        }
        for (k, side) in sides.iter().enumerate() {
            plan.ends[k] = match *side {
                Side::At(p) => p,
                Side::From(mut c, way) => {
                    let ahead = self.ahead(k);
                    let room = if let Some(lead) = lead {
                        let on = c + trued(scaled(ahead, lead[k] / ahead.length()));
                        plan.add.push((c, on));
                        c = on;
                        f64::INFINITY
                    } else {
                        len / (loose + 1) as f64
                    };
                    stub(c, way, ahead, line, room, &mut plan.add)
                }
            };
        }
        self.bend(off, &mut plan)?;
        if along(plan.ends[1]) - along(plan.ends[0]) < -TOUCH as f64 {
            return None;
        }
        if let Some(run) = self.run {
            return run.fit(off, &mut plan).then_some(plan);
        }
        self.middle(off, &mut plan);
        if len <= TOUCH as f64 {
            // Shrunk to nothing: its neighbours meet in one corner.
            let [keep, drop] = plan.ends;
            plan.gone.push(self.i);
            plan.rejoin(drop, keep);
        }
        Some(plan)
    }

    /// Whatever is joined to the middle of the track stays joined: a track that ends there is
    /// stretched, anything else gets a piece across.
    fn middle(&self, off: Point, plan: &mut Plan) {
        let [a, e] = self.ends;
        let mid = |q: Point| self.layer.is_copper() && q != a && q != e && on_segment(q, (a, e));
        let mut tees: Vec<(Point, Option<(usize, Point)>)> = self.lands.iter().filter(|p| mid(p.at)).map(|p| (p.at, None)).collect();
        for &j in self.wiring.iter().filter(|j| **j != self.i && !self.corners.iter().flatten().any(|c| c.arc == **j)) {
            match &self.b.items[j].kind {
                pcb::Kind::Track { a, b, .. } => tees.extend([(*a, *b), (*b, *a)].into_iter().filter(|t| mid(t.0)).map(|(q, far)| (q, Some((j, far))))),
                pcb::Kind::Arc { arc, .. } => tees.extend([arc.start_point(), arc.end_point()].into_iter().filter(|&q| mid(q)).map(|q| (q, None))),
                _ => {}
            }
        }
        tees.sort_by_key(|t| (t.0.x, t.0.y));
        for same in tees.chunk_by(|p, q| p.0 == q.0) {
            let q = same[0].0;
            if let [(_, Some((j, far)))] = same[..]
                && !self.held(q)
                && !plan.gone.contains(&j)
                && !plan.moved.iter().any(|m| m.0 == j)
                && let Some(x) = meet(far, q - far, a + off, e - a)
                && (x - far).dot(q - far) > 0
                && on_segment(x, (plan.ends[0], plan.ends[1]))
                && self.left(j, &[], (far, q), x).is_none()
            {
                plan.moved.push((j, q, x));
                continue;
            }
            let to = nearest_on(&plan.ends, q + off);
            if to != q {
                plan.add.push((q, to));
            }
        }
    }

    /// How far (in lengths of the track square to it) until its two neighbours meet and it is gone.
    fn apex(&self, n: Point) -> Option<f64> {
        let ([(_, p)], [(_, q)]) = (&self.met[0].next[..], &self.met[1].next[..]) else { return None };
        let [a, e] = self.ends;
        let x = meet(a, *p - a, e, *q - e)?;
        Some((x - a).dot(n) as f64 / n.dot(n) as f64)
    }
}

/// The pieces from `c`, reached going `way`, to the line through `line` that runs `ahead`: one at
/// 45 degrees to it, after a straight piece square to it when that would use up more than `room`
/// of it. Returns where they meet the line.
fn stub(c: Point, way: Point, ahead: Point, line: Point, room: f64, add: &mut Vec<Line>) -> Point {
    let n = pt(-ahead.y, ahead.x);
    let across = trued(scaled(n, (line - c).dot(n) as f64 / n.dot(n) as f64));
    let foot = c + across;
    if across.length() <= TOUCH as f64 {
        return foot;
    }
    // The compass direction nearest 45 degrees between the two.
    let turn = |v: Point| (v.cross(ahead).unsigned_abs() as f64).atan2(v.dot(ahead) as f64).to_degrees();
    let compass = [pt(1, 0), pt(1, 1), pt(0, 1), pt(-1, 1), pt(-1, 0), pt(-1, -1), pt(0, -1), pt(1, -1)];
    let best = compass.into_iter().filter(|v| v.dot(ahead) > 0 && v.dot(across) > 0).min_by(|p, q| (turn(*p) - 45.0).abs().total_cmp(&(turn(*q) - 45.0).abs()));
    let Some((v, x)) = best.and_then(|v| Some((v, cross_point(c, v, line, ahead)?))) else {
        add.push((c, foot));
        return foot;
    };
    // Doubling back on the way here: go square first, as far as half the way.
    let part = (room / foot.distance(x).max(1.0)).min(if v.dot(way) < 0 { 0.5 } else { 1.0 });
    if part >= 1.0 {
        add.push((c, x));
        return x;
    }
    let turn = c + trued(scaled(across, 1.0 - part));
    let x = cross_point(turn, v, line, ahead).unwrap_or(foot);
    add.extend([(c, turn), (turn, x)]);
    x
}

/// What a drag takes along.
#[derive(Clone, Copy)]
pub(super) enum Dragging<'a> {
    /// One track, or the two halves of a pair, which run the same way.
    Tracks(&'a [u64]),
    /// The stretch of a pair with the bumps on it.
    Whole(&'a Whole),
}

/// How the place a drag ends in is checked against the copper that stays.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Check {
    No,
    All,
    /// All but what Push Obstacles can move away.
    Fixed,
}

/// A drag that copper in the way ends this soon (1 um) has not moved: it is only the rounding that the
/// check lets go.
const STILL: f64 = 1_000.0;

/// Why a track, or a pair at its gap, does not move at all when no shape lets it.
pub(super) const NO_ROOM: &str = "there is no room to slide that way with what the track is joined to: drag the other way, or move the tracks at its ends first";

/// Why a drag went no farther.
enum Stop {
    /// There is no such shape: a corner reaches a bump, or the tracks run out.
    Room,
    /// This is in the way (None: the board edge).
    Item(Option<coppercraft_route::ItemRef>),
}

/// What tells of `it` being in the way (None: the board edge).
fn in_the_way(b: &pcb::Board, it: Option<&coppercraft_route::ItemRef>) -> String {
    let what = it.map_or_else(|| "the board edge or a keepout".into(), |r| super::pcb_route::name_of(b, r));
    format!("{what} is in the way, and any farther would be too close to it: move it first, or drag the other way")
}

/// `b` with the tracks of `cuts` in two pieces, the staying ones last with the ids `new` gives.
fn cut(b: &mut pcb::Board, cuts: &[Cut], mut new: impl FnMut() -> Id) {
    for c in cuts {
        let mut stays = pcb::Item::clone(&b.items[c.item]);
        if let (pcb::Kind::Track { a, b: e, .. }, pcb::Kind::Track { a: p, b: q, .. }) = (&mut b.items[c.item].kind, &mut stays.kind) {
            if *a == c.outer { (*a, *q) = (c.at, c.at) } else { (*e, *p) = (c.at, c.at) }
        }
        (stays.id, stays.origin) = (new(), None);
        b.items.push(stays.into());
    }
}

/// The nets of a pair and the gap the rules ask for between them.
type Own = Option<([pcb::NetId; 2], i64)>;

/// The other half for one on `net`, as [`Room::narrowed`](coppercraft_route::Room::narrowed) takes it.
fn half(own: Own, net: Option<pcb::NetId>) -> Option<(pcb::NetId, i64)> {
    own.and_then(|(nets, gap)| Some((nets.into_iter().find(|n| Some(*n) != net)?, gap)))
}

/// What is in the way of the track or the two halves `s` of a pair where `plans` puts them. `room` is
/// the copper round them, looked up when first asked for; `own` the pair whose gap is kept.
fn blocker(b: &pcb::Board, s: &[Slide], plans: &[Plan], room: &mut Option<coppercraft_route::Room>, check: Check, own: Own) -> Option<Stop> {
    let gone = plans.iter().flat_map(|p| p.slid.iter().chain(&p.gone).copied().chain(p.moved.iter().map(|m| m.0)).chain(p.bent.iter().map(|m| m.0)).chain([p.item])).map(|j| b.items[j].id).collect();
    let nets: Vec<_> = s.iter().filter_map(|s| b.items[s.i].net).chain(own.into_iter().flat_map(|o| o.0)).collect();
    // Two halves beside each other at an odd angle turn a little against what stays of them,
    // and the lines a changed arc is checked as are not quite those it had.
    let rounding = if s.len() == 2 && s[0].run.is_none() || s.iter().any(Slide::bends) { 400.0 } else { pair::SLACK };
    s.iter().zip(plans).find_map(|(s, plan)| {
        let copper = |push: bool| {
            let mut was = pair::lines(s, None, push);
            was.extend(plan.moved.iter().map(|m| m.0).chain(plan.gone.iter().copied()).filter_map(|j| pair::track(s, j)));
            (was, pair::lines(s, Some(plan), push))
        };
        let (was, now) = copper(check == Check::Fixed);
        if !room.as_ref().is_some_and(|r| r.covers(&now)) {
            *room = coppercraft_route::Room::new(b, s.layer, &[&was[..], &now].concat());
        }
        let (room, like) = (room.as_ref()?, b.items[s.i].id);
        let narrowed = |half: Option<(pcb::NetId, i64)>| {
            let (was, now) = copper(false);
            let keep = half.map_or(0.0, |(_, gap)| pair::most(gap));
            room.narrowed(like, (&was, &now), &gone, half, (keep, rounding))
        };
        let half = half(own, b.items[s.i].net).and_then(narrowed).map(Some);
        half.or_else(|| room.blocker(like, &was, &now, &gone, (check == Check::Fixed).then_some(&nets[..]))).map(Stop::Item)
    })
}

/// Drag `what` of `board` by `d`: it slides square to itself, both halves of a pair by the same
/// amount, as far as there is room. `lands` are the pads and vias of the board. One half of
/// any of `pairs` keeps its gap to the other. `deltas` reports each dragged net's length change.
pub(super) fn drag_tracks(s: &mut Session, board: usize, what: Dragging, lands: &[Port], d: Point, (check, deltas): (Check, bool), pairs: &pair::Pairs) -> Result<serde_json::Value> {
    let b = s.project.boards.get(board).ok_or_else(|| Error::Refused(format!("no board {board}")))?;
    let whole = if let Dragging::Whole(w) = what { Some(w) } else { None };
    let cuts = whole.map_or(&[][..], |w| &w.cuts);
    let mut own = None;
    let b = if cuts.is_empty() { b } else {
        let own = own.insert(b.clone());
        let mut n = u64::MAX;
        cut(own, cuts, || { n -= 1; Id(n) });
        &*own
    };
    let slides: Vec<Slide> = match what {
        Dragging::Tracks(ids) => ids.iter().filter_map(|id| Slide::new(b, lands, b.items.iter().position(|i| i.id == Id(*id))?, None)).collect(),
        Dragging::Whole(w) => w.runs.iter().filter_map(|r| Slide::new(b, lands, r.main(b)?, Some(r))).collect(),
    };
    let still = |why: String| Ok(json!({"moved": 0, "note": why}));
    let Some(first) = slides.first().filter(|_| whole.is_none() || slides.len() == 2) else { return still("the track has no length, so there is no way to slide it: delete it".into()) };
    let dir = first.ends[1] - first.ends[0];
    let n = pt(-dir.y, dir.x);
    let k = d.dot(n) as f64 / n.dot(n) as f64;
    if scaled(n, k) == Point::ZERO {
        return still("a track slides square to itself, and this drag goes along it or nowhere: give a dx, dy across the track".into());
    }
    let (mut room, mut stop) = (None, Stop::Room);
    // The push itself refuses what one track of no pair cannot move.
    let own = if check != Check::No { pair::pair_of(b, pairs, first.i).map(|p| (p.1, p.2)) } else { None };
    let check = if check == Check::Fixed && own.is_none() { Check::No } else { check };
    let mut plans = |t: f64| {
        let off = scaled(n, t);
        stop = Stop::Room;
        // With no room before a bump there is no drag, not one of a rounding.
        if off == Point::ZERO || whole.is_some() && off.length() <= (4 * TOUCH) as f64 {
            return None;
        }
        let plans: Vec<Plan> = if let [a, b] = &slides[..] { pair::plan(a, b, off).map(Vec::from) } else { slides.iter().map(|s| s.plan(off, None)).collect() }?;
        if check != Check::No && let Some(why) = blocker(b, &slides, &plans, &mut room, check, own) {
            stop = why;
            return None;
        }
        Some(plans)
    };
    let mut found = plans(k);
    let short = found.is_none();
    if short {
        // Past where a track has shrunk to nothing it would turn inside out: it stops there, right
        // where its two neighbours meet, or as near as it gets.
        let apex = slides.iter().filter_map(|s| s.apex(n)).filter(|t| t * k > 0.0 && t.abs() < k.abs()).min_by(|a, b| a.abs().total_cmp(&b.abs()));
        found = apex.and_then(&mut plans);
        if found.is_none() {
            let (mut good, mut bad) = (0.0, 1.0);
            for _ in 0..24 {
                let t = (good + bad) / 2.0;
                match plans(k * t) {
                    Some(p) => (good, found) = (t, Some(p)),
                    None => bad = t,
                }
            }
            // Just past there, what stopped it.
            plans(k * bad);
            if matches!(stop, Stop::Item(_)) && scaled(n, k * good).length() <= STILL {
                found = None;
            }
        }
    }
    let tell = short && (whole.is_some() || slides.iter().any(Slide::bends) || matches!(stop, Stop::Item(_)));
    let why = match stop {
        Stop::Item(it) => in_the_way(b, it.as_ref()),
        Stop::Room if whole.is_some() => "a corner of the pair is right at a length matching bump or has no straight track left to move along: drag the other way, or make the bump narrower".into(),
        Stop::Room => NO_ROOM.into(),
    };
    let Some(plans) = found else { return still(why) };
    let (mut gone, mut new, mut curves) = (vec![], vec![], vec![]);
    let bends = slides.iter().any(Slide::bends);
    let kinds: Vec<_> = slides.iter().map(|s| (s.b.items[s.i].net, s.layer, s.width)).collect();
    let mut affected: Vec<(pcb::NetId, String, i64)> = vec![];
    if deltas {
        for (net, _, _) in &kinds {
            let Some(net) = *net else { continue };
            if affected.iter().any(|a| a.0 == net) {
                continue;
            }
            if let Some(name) = b.net_name(net) {
                affected.push((net, name.to_string(), coppercraft_drc::net_length(b, net)));
            }
        }
    }
    drop(slides);
    let ids: Vec<Id> = cuts.iter().map(|_| s.project.new_id()).collect();
    let b = board_mut(s, board)?;
    let mut ids = ids.into_iter();
    cut(b, cuts, || ids.next().unwrap_or_default());
    let items = &mut b.items;
    let moved: usize = plans.iter().map(|p| p.slid.len().max(1)).sum();
    for (plan, kind) in plans.into_iter().zip(kinds) {
        for &j in &plan.slid {
            match &mut items[j].kind {
                pcb::Kind::Track { a, b, .. } => (*a, *b) = (*a + plan.off, *b + plan.off),
                pcb::Kind::Arc { arc, .. } => arc.centre = arc.centre + plan.off,
                _ => {}
            }
        }
        let mut set = |j: usize, was: Option<Point>, to: [Point; 2]| {
            if let pcb::Kind::Track { a, b, .. } = &mut items[j].kind {
                match was {
                    Some(q) if *a == q => *a = to[0],
                    Some(_) => *b = to[0],
                    None => (*a, *b) = (to[0], to[1]),
                }
                // A track that has shrunk to nothing joins nothing.
                if a == b {
                    gone.push(items[j].id);
                }
            }
        };
        if plan.slid.is_empty() {
            set(plan.item, None, plan.ends);
        }
        for (j, was, to) in plan.moved.into_iter().chain(plan.trim) {
            set(j, Some(was), [to, to]);
        }
        for (j, to) in plan.bent {
            if let pcb::Kind::Arc { arc, .. } = &mut items[j].kind { *arc = to }
        }
        curves.extend(plan.curves.into_iter().map(|c| (kind, c)));
        gone.extend(plan.gone.iter().map(|&j| items[j].id));
        let (net, layer, width) = kind;
        let add = plan.add.into_iter().map(|l| (l, width)).chain(plan.straight);
        new.extend(add.filter(|(l, _)| l.0 != l.1).map(|(l, width)| ((net, layer, width), l)));
    }
    items.retain(|i| !gone.contains(&i.id));
    let added = new.len() + cuts.len();
    for ((net, layer, width), (a, b)) in new {
        let id = s.project.new_id();
        board_mut(s, board)?.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Track { layer, a, b, width } }.into());
    }
    for ((net, layer, _), (arc, width)) in curves {
        let id = s.project.new_id();
        board_mut(s, board)?.items.push(pcb::Item { id, origin: None, net, kind: pcb::Kind::Arc { layer, arc, width } }.into());
    }
    let mut out = json!({"moved": moved, "tracks_added": added});
    if bends {
        out["round_corners"] = json!(true);
    }
    if tell {
        out["note"] = json!(format!("stopped short: {why}"));
    }
    if !affected.is_empty() && let Some(after) = s.project.boards.get(board) {
        let mut deltas = serde_json::Map::new();
        for (net, name, before) in affected {
            deltas.insert(name, json!(coppercraft_drc::net_length(after, net) - before));
        }
        out["length_delta"] = serde_json::Value::Object(deltas);
    }
    Ok(out)
}
