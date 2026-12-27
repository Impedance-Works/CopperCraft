//! The run of a net along one straight line, with the length matching bumps on it.

use coppercraft_model::{geom::{Point, pt}, pcb};
use std::collections::HashMap;
use std::ops::Range;

use super::super::drag::{Port, TOUCH, nearest_on, on_arc, on_segment, wiring};
use super::{Line, Plan};

/// The part of a half that moves: joined tracks and arcs along one line, in order.
pub(super) struct Run {
    pub(super) items: Vec<usize>,
    pub(super) ends: [Point; 2],
    /// The straight tracks on the line, each from its end nearer `ends[0]`.
    pub(super) legs: Vec<(usize, Line)>,
    /// Where the bumps leave the line and come back to it.
    pub(super) bumps: Vec<Line>,
    /// Ends that hold on to what is there, as the net goes on along the line but does not move.
    pub(super) stuck: [bool; 2],
}

/// A track to be cut in two at `at`: the piece from there to its end `outer` stays.
pub(super) struct Cut {
    pub(super) item: usize,
    pub(super) at: Point,
    pub(super) outer: Point,
}

/// The wiring a run is looked for in.
pub(super) struct Net<'a> {
    b: &'a pcb::Board,
    wiring: Near,
    lands: Vec<&'a Port>,
    layer: pcb::Layer,
}

/// Tracks and arcs by the square millimetres they are in, so that a long run in a net of thousands
/// of pieces (or beside thousands with no net, which join any) does not look at them all each time.
struct Near {
    all: Vec<usize>,
    cells: HashMap<(i64, i64), Vec<usize>>,
    /// Those in too many squares to list.
    long: Vec<usize>,
}

const CELL: i64 = 1_000_000;

/// The squares of a box, unless they are more than `most`.
fn squares(lo: Point, hi: Point, most: i64) -> Option<impl Iterator<Item = (i64, i64)>> {
    let of = |v: i64| v.div_euclid(CELL);
    let (x, y) = (of(lo.x - 2 * TOUCH)..=of(hi.x + 2 * TOUCH), of(lo.y - 2 * TOUCH)..=of(hi.y + 2 * TOUCH));
    ((x.end() - x.start() + 1) * (y.end() - y.start() + 1) <= most).then(|| x.flat_map(move |x| y.clone().map(move |y| (x, y))))
}

fn extent(kind: &pcb::Kind) -> Option<(Point, Point)> {
    match kind {
        pcb::Kind::Track { a, b, .. } => Some((pt(a.x.min(b.x), a.y.min(b.y)), pt(a.x.max(b.x), a.y.max(b.y)))),
        pcb::Kind::Arc { arc, .. } => Some((arc.centre - pt(arc.radius, arc.radius), arc.centre + pt(arc.radius, arc.radius))),
        _ => None,
    }
}

impl Near {
    fn new(b: &pcb::Board, all: Vec<usize>) -> Near {
        let mut near = Near { all, cells: HashMap::new(), long: vec![] };
        for &j in &near.all {
            match extent(&b.items[j].kind).and_then(|(lo, hi)| squares(lo, hi, 64)) {
                Some(cells) => cells.for_each(|c| near.cells.entry(c).or_default().push(j)),
                None => near.long.push(j),
            }
        }
        near
    }

    /// All that may touch the box from `lo` to `hi`, in the order of the board.
    fn at(&self, (lo, hi): (Point, Point)) -> Vec<usize> {
        let mut found = squares(lo, hi, 4_096).map_or_else(|| self.all.clone(), |cells| cells.filter_map(|c| self.cells.get(&c)).chain([&self.long]).flatten().copied().collect());
        found.sort_unstable();
        found.dedup();
        count(found.len());
        found
    }
}

/// A track or arc of a chain, from the end that comes first.
struct Piece {
    item: usize,
    a: Point,
    b: Point,
    /// Where a pad, a via or a branch holds it.
    fixed: Vec<Point>,
}

/// Pieces joined end to end, on through pads, vias and branches when it is clear which one goes on.
pub(super) struct Chain<'a> {
    b: &'a pcb::Board,
    pieces: Vec<Piece>,
}

/// A stretch of a chain between two places on a line: one straight track along it, or a detour.
pub(super) struct Span {
    pieces: Range<usize>,
    pub(super) from: Point,
    pub(super) to: Point,
    pub(super) bump: bool,
}

fn near(p: Point, q: Point) -> bool {
    (p.x - q.x).abs() <= TOUCH && (p.y - q.y).abs() <= TOUCH
}

/// How far `p` is along `dir`, for comparing.
pub(super) fn along(p: Point, dir: Point) -> f64 {
    p.dot(dir) as f64 / dir.length()
}

impl<'a> Net<'a> {
    pub(super) fn of(b: &'a pcb::Board, lands: &'a [Port], layer: pcb::Layer, net: Option<pcb::NetId>) -> Net<'a> {
        Net { b, wiring: Near::new(b, wiring(b, layer, net)), lands: lands.iter().filter(|p| p.reaches(layer, net)).collect(), layer }
    }

    fn ends(&self, j: usize) -> Option<Line> {
        match &self.b.items[j].kind {
            pcb::Kind::Track { a, b, .. } => Some((*a, *b)),
            pcb::Kind::Arc { arc, .. } => Some((arc.start_point(), arc.end_point())),
            _ => None,
        }
    }

    /// Whether `q` lies on the track or arc `j`.
    fn on(&self, j: usize, q: Point) -> bool {
        match &self.b.items[j].kind {
            pcb::Kind::Track { a, b, .. } => on_segment(q, (*a, *b)),
            pcb::Kind::Arc { arc, .. } => on_arc(arc, q),
            _ => false,
        }
    }

    /// The piece that carries on from the end `q` of `j`, which starts at `from`: the only one
    /// there, or of several the one that goes straight on.
    fn next(&self, j: usize, from: Point, q: Point) -> Option<(usize, Point, Point)> {
        let mut found = vec![];
        for o in self.wiring.at((q, q)).into_iter().filter(|o| *o != j) {
            let (a, b) = self.ends(o)?;
            match (near(a, q), near(b, q)) {
                (true, false) => found.push((o, a, b)),
                (false, true) => found.push((o, b, a)),
                (false, false) if !self.on(o, q) => {}
                _ => return None,
            }
        }
        if found.len() > 1 {
            let (way, track) = (q - from, |j: usize| matches!(self.b.items[j].kind, pcb::Kind::Track { .. }));
            found.retain(|n| {
                let on = n.2 - n.1;
                track(j) && track(n.0) && way.dot(on) > 0 && way.cross(on).abs() as f64 <= 0.02 * way.length() * on.length()
            });
        }
        if let [one] = found[..] { Some(one) } else { None }
    }

    /// Everything joined end to end with the track `i`, and the place of `i` in it.
    pub(super) fn chain(&self, i: usize) -> Option<(Chain<'a>, usize)> {
        let line = self.ends(i)?;
        let mut pieces = vec![(i, line.0, line.1)];
        let mut seen = std::collections::HashSet::from([i]);
        let mut at = 0;
        for _ in 0..2 {
            // On from the far end, then turned round for the other one.
            while let Some(n) = pieces.last().and_then(|&(j, a, b)| self.next(j, a, b)).filter(|n| seen.insert(n.0)) {
                pieces.push(n);
            }
            pieces.reverse();
            pieces.iter_mut().for_each(|p| *p = (p.0, p.2, p.1));
            at = pieces.len() - 1 - at;
        }
        let item = |k: usize| pieces.get(k).map(|p| p.0);
        let pieces = pieces.iter().enumerate().map(|(k, &(j, a, b))| Piece { item: j, a, b, fixed: self.fixed((j, a, b), [k.checked_sub(1).and_then(item), item(k + 1)]) }).collect();
        Some((Chain { b: self.b, pieces }, at))
    }

    /// Where the piece `j` is held by anything but its neighbours `next` in the chain.
    fn fixed(&self, (j, a, b): (usize, Point, Point), next: [Option<usize>; 2]) -> Vec<Point> {
        let path = if let pcb::Kind::Arc { arc, .. } = &self.b.items[j].kind { arc.flatten(1_000) } else { vec![a, b] };
        let lands = self.lands.iter().map(|p| (p, nearest_on(&path, p.at))).filter(|(p, q)| p.holds(self.layer, None, *q)).map(|(_, q)| q);
        let others = extent(&self.b.items[j].kind).map_or_else(Vec::new, |e| self.wiring.at(e)).into_iter().filter(|o| *o != j && !next.contains(&Some(*o)));
        let joined = others.filter_map(|o| Some((o, self.ends(o)?))).flat_map(|(o, l)| {
            let theirs = [l.0, l.1].into_iter().filter(|&q| self.on(j, q));
            theirs.chain([a, b].into_iter().filter(move |&q| self.on(o, q)))
        });
        lands.chain(joined).collect()
    }
}

impl Chain<'_> {
    pub(super) fn turn(&mut self, at: &mut usize) {
        self.pieces.reverse();
        for p in &mut self.pieces {
            (p.a, p.b) = (p.b, p.a);
        }
        *at = self.pieces.len() - 1 - *at;
    }

    pub(super) fn line(&self, k: usize) -> Line {
        (self.pieces[k].a, self.pieces[k].b)
    }

    fn track(&self, k: usize) -> bool {
        matches!(self.b.items[self.pieces[k].item].kind, pcb::Kind::Track { .. })
    }

    /// The chain along the line of its track `k`: from there both ways, over every detour that
    /// comes back to the line farther on.
    pub(super) fn lay(&self, k: usize) -> Vec<Span> {
        let (a, b) = self.line(k);
        let mut out = self.grow(k, false);
        out.reverse();
        out.push(Span { pieces: k..k + 1, from: a, to: b, bump: false });
        out.extend(self.grow(k, true));
        out
    }

    fn grow(&self, k: usize, ahead: bool) -> Vec<Span> {
        let (a, b) = self.line(k);
        let dir = if ahead { b - a } else { a - b };
        // Rounding of the first track's ends tells more the farther off.
        let on = |q: Point| ((q - a).cross(dir) as f64 / dir.length()).abs() <= TOUCH as f64 * (1.0 + a.distance(q) / dir.length());
        let far = |k: usize| if ahead { self.pieces[k].b } else { self.pieces[k].a };
        let mut out: Vec<Span> = vec![];
        let (mut foot, mut last) = (far(k), k);
        let beyond = |k: usize| if ahead { Some(k + 1).filter(|k| *k < self.pieces.len()) } else { k.checked_sub(1) };
        while let Some(first) = beyond(last) {
            let Some(end) = std::iter::successors(Some(first), |k| beyond(*k)).find(|&k| on(far(k))) else { break };
            let to = far(end);
            if along(to - foot, dir) <= TOUCH as f64 {
                break;
            }
            let bump = end != first || !self.track(first);
            let start = if bump { foot } else if ahead { self.pieces[first].a } else { self.pieces[first].b };
            let (from, to_) = if ahead { (start, to) } else { (to, start) };
            out.push(Span { pieces: first.min(end)..first.max(end) + 1, from, to: to_, bump });
            (foot, last) = (to, end);
        }
        out
    }

    /// Where the chain is held on the straight tracks of `spans`, their ends included.
    pub(super) fn held<'s>(&'s self, spans: &'s [Span]) -> impl Iterator<Item = Point> + 's {
        spans.iter().filter(|s| !s.bump).flat_map(|s| &self.pieces[s.pieces.start].fixed).copied()
    }

    /// Whether anything holds the detour `s` between its feet.
    pub(super) fn tied(&self, s: &Span) -> bool {
        self.pieces[s.pieces.clone()].iter().flat_map(|p| &p.fixed).any(|q| !near(*q, s.from) && !near(*q, s.to))
    }

    pub(super) fn items<'s>(&'s self, spans: &'s [Span]) -> impl Iterator<Item = usize> + 's {
        spans.iter().flat_map(|s| &self.pieces[s.pieces.clone()]).map(|p| p.item)
    }

    /// Whether the straight tracks of `spans` are the tops of bumps: a track between two of them
    /// has a line that goes on past them all.
    pub(super) fn tops(&self, spans: &[Span]) -> bool {
        let (Some(first), Some(last)) = (spans.first(), spans.last()) else { return false };
        let (mine, dir) = (first.pieces.start..last.pieces.end, last.to - first.from);
        let level = |k: usize| {
            let (a, b) = self.line(k);
            self.track(k) && a != b && (b - a).cross(dir).abs() as f64 <= 0.02 * (b - a).length() * dir.length()
        };
        spans.iter().filter(|s| s.bump).flat_map(|s| s.pieces.clone()).filter(|&k| level(k)).any(|k| {
            let all = self.lay(k);
            let all = all[0].pieces.start..all[all.len() - 1].pieces.end;
            all.start <= mine.start && all.end >= mine.end && all != mine
        })
    }

    /// The part of `spans` between `cuts` (None: to their end), with the tracks to be cut for it.
    pub(super) fn run(&self, spans: &[Span], cuts: [Option<Point>; 2]) -> Option<(Run, Vec<Cut>)> {
        let dir = spans.last()?.to - spans.first()?.from;
        let slack = TOUCH as f64;
        let inside = |s: &&Span| cuts[0].is_none_or(|c| along(s.to - c, dir) > slack) && cuts[1].is_none_or(|c| along(c - s.from, dir) > slack);
        let kept: Vec<&Span> = spans.iter().filter(inside).collect();
        let (first, last) = (*kept.first()?, *kept.last()?);
        // What comes next may start a rounding off the end of an arc.
        let before = first.pieces.start.checked_sub(1).map_or(first.from, |k| self.pieces[k].b);
        let after = self.pieces.get(last.pieces.end).map_or(last.to, |p| p.a);
        let mut run = Run { items: kept.iter().flat_map(|s| &self.pieces[s.pieces.clone()]).map(|p| p.item).collect(), ends: [before, after], legs: vec![], bumps: vec![], stuck: cuts.map(|c| c.is_some()) };
        run.bumps = kept.iter().filter(|s| s.bump).map(|s| (s.from, s.to)).collect();
        run.legs = kept.iter().filter(|s| !s.bump).map(|s| (self.pieces[s.pieces.start].item, (s.from, s.to))).collect();
        let mut out = vec![];
        for (k, c) in cuts.into_iter().enumerate() {
            let Some(c) = c else { continue };
            let s = [first, last][k];
            let outer = [s.from, s.to][k];
            run.ends[k] = outer;
            if !s.bump && along(outer - c, dir).abs() > slack {
                let at = nearest_on(&[s.from, s.to], c);
                out.push(Cut { item: self.pieces[s.pieces.start].item, at, outer });
                run.ends[k] = at;
                let leg = if k == 0 { run.legs.first_mut() } else { run.legs.last_mut() }?;
                if k == 0 { leg.1.0 = at } else { leg.1.1 = at }
            }
        }
        Some((run, out))
    }
}

impl Run {
    pub(super) fn turn(&mut self) {
        self.items.reverse();
        self.ends.reverse();
        self.stuck.reverse();
        self.legs.reverse();
        self.bumps.reverse();
        for l in self.legs.iter_mut().map(|l| &mut l.1).chain(&mut self.bumps) {
            *l = (l.1, l.0);
        }
    }

    /// The track that stands for the run: its longest straight one, or any when it is all bumps.
    pub(super) fn main(&self, b: &pcb::Board) -> Option<usize> {
        let longest = self.legs.iter().max_by(|p, q| p.1.0.distance(p.1.1).total_cmp(&q.1.0.distance(q.1.1))).map(|l| l.0);
        longest.or_else(|| self.items.iter().copied().find(|&j| matches!(b.items[j].kind, pcb::Kind::Track { a, b, .. } if a != b)))
    }

    /// Fit the run, moved by `off`, between the ends of `plan`: only the straight tracks before the
    /// first bump and after the last one change. False when an end would run into a bump.
    pub(super) fn fit(&self, off: Point, plan: &mut Plan) -> bool {
        plan.slid = self.items.clone();
        plan.off = off;
        for k in [0, 1] {
            let way = |l: Line| if k == 0 { l } else { (l.1, l.0) };
            let to = plan.ends[k];
            let ahead = way((self.ends[0], self.ends[1]));
            let left = |q: Point| along(q + off - to, ahead.1 - ahead.0);
            let bump = if k == 0 { self.bumps.first() } else { self.bumps.last() }.map(|l| way(*l).0);
            let mut legs: Vec<_> = self.legs.iter().map(|l| (l.0, way(l.1))).collect();
            if k == 1 {
                legs.reverse();
            }
            let before = |q: Point| bump.is_none_or(|f| along(q - f, ahead.1 - ahead.0) <= TOUCH as f64);
            let mut kept = false;
            for (j, (outer, inner)) in legs.into_iter().take_while(|l| before(l.1.1)) {
                if left(inner) > TOUCH as f64 {
                    plan.trim.push((j, outer + off, to));
                    kept = true;
                    break;
                }
                plan.gone.push(j);
            }
            if kept {
                continue;
            }
            // No straight track is left there: the bump starts at the corner.
            let Some(foot) = bump else { return false };
            if left(foot) < -TOUCH as f64 {
                return false;
            }
            if left(foot) > TOUCH as f64 {
                plan.add.push((to, foot + off));
            } else {
                plan.rejoin(to, foot + off);
                plan.ends[k] = foot + off;
            }
        }
        true
    }

    /// The copper of the run as lines with their widths; with a plan, as it will be. Arcs are as
    /// Push Obstacles sees them with `push`.
    pub(super) fn lines(&self, b: &pcb::Board, plan: Option<&Plan>, push: bool) -> Vec<(Line, i64)> {
        let off = plan.map_or(Point::ZERO, |p| p.off);
        let mut out = vec![];
        for &j in self.items.iter().filter(|j| !plan.is_some_and(|p| p.gone.contains(j))) {
            match &b.items[j].kind {
                pcb::Kind::Track { a, b, width, .. } => {
                    let end = |q: Point| plan.and_then(|p| p.trim.iter().find(|t| t.0 == j && t.1 == q + off)).map_or(q + off, |t| t.2);
                    out.push(((end(*a), end(*b)), *width));
                }
                pcb::Kind::Arc { arc, width, .. } => {
                    out.extend(super::corner::chords(arc, *width, push).map(|((p, q), w)| ((p + off, q + off), w)));
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg_attr(not(test), allow(unused_variables, clippy::missing_const_for_fn))]
fn count(items: usize) {
    #[cfg(test)]
    looks::LOOKS.with(|n| n.set(n.get() + items));
}

/// How many tracks and arcs were looked at to find runs, for the test that holds it down.
#[cfg(test)]
pub(super) mod looks {
    use std::cell::Cell;
    thread_local!(pub(crate) static LOOKS: Cell<usize> = const { Cell::new(0) });
}
