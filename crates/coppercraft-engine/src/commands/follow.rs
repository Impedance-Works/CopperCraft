//! What stays joined when something on a sheet moves or changes size: wires, buses and harnesses
//! on its pins and entries stretch square, marks on them go along, and a new line is drawn where
//! two things sat straight on each other.

use super::drag::{nearest_on, on_segment};
use super::{push_sch, sheet_mut, transform};
use crate::{Error, Result, Sel, Session};
use coppercraft_connect::{entry_point, harness, port_ends};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::{Id, sch};

/// Makes a line through some points: a wire, a bus or a signal harness.
type Draw = fn(Vec<Point>) -> sch::Kind;
type Leg = (Point, Point);

/// What moves, as it was before it moved. Points and lines are with the index of their sheet.
#[derive(Default)]
pub(super) struct Held {
    pub(super) items: Vec<Sel>,
    /// Its connection points.
    pub(super) ends: Vec<(usize, Point)>,
    /// The segments of its wires.
    pub(super) segs: Vec<(usize, Point, Point)>,
    /// The points of `ends` that a bus or signal harness can end on.
    pub(super) trunks: Vec<(usize, Point)>,
}

/// The points of a wire, bus or signal harness.
pub(super) fn line(kind: &sch::Kind) -> Option<&[Point]> {
    match kind {
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => Some(points),
        _ => None,
    }
}

fn line_mut(kind: &mut sch::Kind) -> Option<&mut Vec<Point>> {
    match kind {
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => Some(points),
        _ => None,
    }
}

/// A wire whose end moved by `d` stays square: when its first leg is followed by a square
/// corner that leg slides with the end, otherwise a corner goes on the first leg's line.
/// With something else joined to that leg (`busy`) it never slides, so what is joined stays joined.
/// Returns how far a slid leg moved sideways (zero when nothing slid).
fn stretch(points: &mut Vec<Point>, first: bool, d: Point, busy: impl Fn(Point, (Point, Point)) -> bool) -> Point {
    if !first {
        points.reverse();
    }
    let (e, n, e2) = (points[0], points[1], points[0] + d);
    let next = points.get(2).copied().filter(|_| !busy(e, (e, n)));
    let mut slid = Point::ZERO;
    if e.y == n.y && d.y != 0 && next.is_some_and(|q| q.x == n.x) {
        points[1].y += d.y;
        points[0] = e2;
        slid = pt(0, d.y);
    } else if e.x == n.x && d.x != 0 && next.is_some_and(|q| q.y == n.y) {
        points[1].x += d.x;
        points[0] = e2;
        slid = pt(d.x, 0);
    } else {
        let corner = if e.y == n.y { pt(e2.x, e.y) } else if e.x == n.x { pt(e.x, e2.y) } else { e2 };
        points[0] = corner;
        points.insert(0, e2);
    }
    *points = coppercraft_route::dedup(std::mem::take(points));
    if !first {
        points.reverse();
    }
    slid
}

/// A wire that was stretched: how it ran before and after, and the leg that slid sideways.
struct Stretched {
    before: Vec<Point>,
    after: Vec<Point>,
    leg: (Point, Point),
    slid: Point,
}

/// A wire to add from something that stays put to where the thing that sat on it went.
pub(super) struct Link {
    sheet: usize,
    /// Drawn as what the two things carry: a wire, a bus or a signal harness.
    kind: Draw,
    from: Point,
    to: Point,
    /// The way a pin points out from its part, to leave it that way.
    out: Point,
    /// Points the corner keeps clear of: a corner on a pin would connect to it.
    taken: Vec<Point>,
}

impl Link {
    fn points(&self) -> Vec<Point> {
        let (a, b) = (self.from, self.to);
        if a.x == b.x || a.y == b.y {
            return vec![a, b];
        }
        let (flat, upright) = (pt(b.x, a.y), pt(a.x, b.y));
        // Carry on out of the pin when the far end is ahead of it, else turn off at once.
        let along = if self.out.x.abs() >= self.out.y.abs() {
            if (b.x - a.x).signum() == -self.out.x.signum() { [upright, flat] } else { [flat, upright] }
        } else if (b.y - a.y).signum() == -self.out.y.signum() {
            [flat, upright]
        } else {
            [upright, flat]
        };
        let corner = along.into_iter().find(|c| !self.taken.contains(c)).unwrap_or(along[0]);
        vec![a, corner, b]
    }
}

fn wire(points: Vec<Point>) -> sch::Kind {
    sch::Kind::Wire { points, style: Default::default() }
}

fn bus(points: Vec<Point>) -> sch::Kind {
    sch::Kind::Bus { points, style: Default::default() }
}

fn signal_harness(points: Vec<Point>) -> sch::Kind {
    sch::Kind::SignalHarness { points, name: String::new(), width: None }
}

/// The points of a sheet symbol, harness connector or port a line can end on, with what joins
/// two of them that touch.
fn terminals(kind: &sch::Kind) -> Vec<(Point, Draw)> {
    let named = |name: &str| if name.contains('[') { bus } else { wire };
    match kind {
        sch::Kind::SheetSymbol(x) => x.entries.iter().map(|e| (entry_point(x, e), named(&e.name) as _)).collect(),
        sch::Kind::HarnessConnector(c) => c.entries.iter().map(|e| (harness::entry_point(c, e), wire as _)).chain([(harness::exit_point(c), signal_harness as _)]).collect(),
        sch::Kind::Port(p) => port_ends(p).map(|q| (q, named(&p.name) as _)).to_vec(),
        _ => vec![],
    }
}

/// The connection points of a part's pins, with the way each points out.
fn pins(c: &sch::Component) -> impl Iterator<Item = (Point, Point)> {
    c.symbol.pins.iter().filter(|p| p.part == 0 || p.part == c.part).map(|p| {
        let hot = c.placement.apply(p.hot());
        (hot, hot - c.placement.apply(p.at))
    })
}

impl Held {
    /// The whole of `items`.
    pub(super) fn of(s: &Session, items: &[Sel]) -> Held {
        let mut out = Held { items: items.to_vec(), ..Default::default() };
        for sel in items {
            let Sel::Sheet { sheet, id } = *sel else { continue };
            let Some(item) = s.project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id == Id(id))) else { continue };
            let on = |p: Point| (sheet, p);
            match &item.kind {
                sch::Kind::Component(c) => out.ends.extend(pins(c).map(|p| on(p.0))),
                sch::Kind::PowerPort(p) => out.ends.push(on(p.at)),
                sch::Kind::NetLabel(l) => out.ends.push(on(l.at)),
                sch::Kind::Junction { at } => out.ends.push(on(*at)),
                sch::Kind::Wire { points, .. } => {
                    out.ends.extend(points.first().into_iter().chain(points.last()).map(|p| on(*p)));
                    out.segs.extend(points.windows(2).map(|w| (sheet, w[0], w[1])));
                }
                k => {
                    let here = terminals(k);
                    out.ends.extend(here.iter().map(|t| on(t.0)));
                    out.trunks.extend(here.iter().map(|t| on(t.0)));
                }
            }
        }
        out
    }

    fn has(&self, sheet: usize, id: Id) -> bool {
        self.items.contains(&Sel::Sheet { sheet, id: id.0 })
    }

    /// The lines a move by `f` has to add: one from each pin, power port, port and entry that
    /// stays put and had something moving sat straight on it.
    pub(super) fn links(&self, s: &Session, f: &impl Fn(Point) -> Point) -> Vec<Link> {
        let mut links: Vec<Link> = vec![];
        for (si, sheet) in s.project.sheets.iter().enumerate() {
            let mut moved: Vec<Point> = self.ends.iter().filter(|e| e.0 == si).map(|e| e.1).collect();
            moved.extend(sheet.items.iter().filter(|i| self.has(si, i.id)).filter_map(|i| match &i.kind {
                sch::Kind::NoErc { at, .. } => Some(*at),
                sch::Kind::ParameterSet(p) => Some(p.at),
                _ => None,
            }));
            if moved.is_empty() {
                continue;
            }
            let mut fixed: Vec<(Point, Point, bool, Draw)> = vec![];
            for item in sheet.items.iter().filter(|i| !self.has(si, i.id)) {
                match &item.kind {
                    sch::Kind::Component(c) => fixed.extend(pins(c).map(|(hot, out)| (hot, out, true, wire as _))),
                    sch::Kind::PowerPort(p) => fixed.push((p.at, Point::ZERO, false, wire)),
                    k => fixed.extend(terminals(k).into_iter().map(|(q, kind)| (q, Point::ZERO, false, kind))),
                }
            }
            let taken: Vec<Point> = fixed.iter().map(|p| p.0).collect();
            for (from, out, pin, kind) in fixed {
                // A power port or port also takes a wire that passes through it; a pin only an end.
                let touched = moved.contains(&from) || !pin && self.segs.iter().any(|g| g.0 == si && on_segment(from, (g.1, g.2)));
                let to = f(from);
                if touched && to != from && !links.iter().any(|l| l.sheet == si && l.from == from) {
                    links.push(Link { sheet: si, kind, from, to, out, taken: taken.clone() });
                }
            }
        }
        links
    }

    /// After `items` went by `f` (turning by `angle`): take along the wires, buses and harnesses
    /// that end on what moved and the marks on them, and draw `links`. Gives how many lines
    /// stretched and how many marks followed.
    pub(super) fn follow(&self, s: &mut Session, links: &[Link], f: &impl Fn(Point) -> Point, angle: f64) -> Result<(usize, usize)> {
        let (mut stretched, mut followed) = (0, 0);
        let sheets: std::collections::BTreeSet<usize> = self.ends.iter().map(|e| e.0).collect();
        for si in sheets {
            let mut on = self.on_sheet(s, si);
            let (changed, staying) = self.lines(s, si, &on, f)?;
            stretched += on.whole.len() + changed.len();
            on.fixed = links.iter().filter(|l| l.sheet == si).map(|l| l.from).collect();
            followed += self.marks(s, si, &on, (&changed, &staying), f, angle)?;
        }
        for l in links {
            push_sch(s, l.sheet, (l.kind)(l.points()))?;
        }
        Ok((stretched, followed))
    }

    /// What of sheet `si` moves with the held items, before anything is edited.
    fn on_sheet(&self, s: &Session, si: usize) -> Moving {
        let here = |from: &[(usize, Point)]| from.iter().filter(|e| e.0 == si).map(|e| e.1).collect::<Vec<_>>();
        let mut on = Moving {
            ends: here(&self.ends),
            trunks: here(&self.trunks),
            // A wire teed onto the side of a moved wire follows it too (its end was on the old side).
            sides: self.segs.iter().filter(|e| e.0 == si).map(|e| (e.1, e.2)).collect(),
            ..Default::default()
        };
        let lines: Vec<_> = s.project.sheets[si].items.iter().filter(|i| !self.has(si, i.id)).filter_map(|i| Some((i.id, matches!(i.kind, sch::Kind::Wire { .. }), line(&i.kind).filter(|p| p.len() >= 2)?))).collect();
        on.joints = lines.iter().flat_map(|(_, _, p)| [p[0], p[p.len() - 1]]).collect();
        on.joints.extend(s.project.sheets[si].items.iter().filter_map(|i| if let sch::Kind::BusEntry { a, b } = i.kind { Some([a, b]) } else { None }).flatten());
        // A wire with both ends held moves as a whole. Add its original sides before
        // editing any wires so a branch attached to that wire follows it too.
        loop {
            let before = on.whole.len();
            for &(id, is_wire, points) in &lines {
                let (a, b) = (points[0], points[points.len() - 1]);
                if on.whole.contains(&id) || !on.held(a, is_wire) || !on.held(b, is_wire) {
                    continue;
                }
                if is_wire {
                    on.whole.insert(id);
                    on.sides.extend(points.windows(2).map(|w| (w[0], w[1])));
                } else if !on.joints.iter().any(|&q| q != a && q != b && points.windows(2).any(|w| on_segment(q, (w[0], w[1])))) {
                    on.whole.insert(id);
                }
            }
            if on.whole.len() == before {
                return on;
            }
        }
    }

    /// Move and stretch the lines of sheet `si`. Gives the ones that stretched and the legs of
    /// the wires that did neither.
    fn lines(&self, s: &mut Session, si: usize, on: &Moving, f: &impl Fn(Point) -> Point) -> Result<(Vec<Stretched>, Vec<Leg>)> {
        let (mut changed, mut staying) = (vec![], vec![]);
        for item in &mut sheet_mut(s, si)?.items {
            let id = item.id;
            if self.has(si, id) {
                continue;
            }
            // Decide on the shared copy first so only the lines that change are copied.
            let Some(points) = line(&item.kind).filter(|p| p.len() >= 2) else { continue };
            let is_wire = matches!(item.kind, sch::Kind::Wire { .. });
            let (first, last) = (on.held(points[0], is_wire), on.held(points[points.len() - 1], is_wire));
            let whole = on.whole.contains(&id);
            if !whole && !first && !last {
                if is_wire {
                    staying.extend(points.windows(2).map(|w| (w[0], w[1])));
                }
                continue;
            }
            let Some(points) = line_mut(&mut item.kind) else { continue };
            if whole {
                points.iter_mut().for_each(|p| *p = f(*p));
                continue;
            }
            // A bus with both ends held that something else is joined to stretches at both.
            for start in [first.then_some(true), last.then_some(false)].into_iter().flatten() {
                let n = points.len();
                let leg = if start { (points[0], points[1]) } else { (points[n - 1], points[n - 2]) };
                let before = points.clone();
                let slid = stretch(points, start, f(leg.0) - leg.0, |end, leg| on.busy(end, leg));
                if points.len() < 2 {
                    return Err(Error::Refused(format!("that would leave wire {} with no length (stop short of its other end, or go past it)", id.0)));
                }
                changed.push(Stretched { before, after: points.clone(), leg, slid });
            }
        }
        Ok((changed, staying))
    }

    /// What is pinned to a moved pin or wire goes with it (turning with it); what sits on a
    /// stretched wire stays on the wire.
    fn marks(&self, s: &mut Session, si: usize, on: &Moving, (changed, staying): (&[Stretched], &[Leg]), f: &impl Fn(Point) -> Point, angle: f64) -> Result<usize> {
        // A net label or junction also on a wire that stays belongs to that wire.
        let stays = |at: Point| staying.iter().any(|&g| on_segment(at, g));
        // What sits on a pin, power port or port that does not move stays on it.
        let marks: Vec<(Id, Point)> = s.project.sheets[si].items.iter().filter(|i| !self.has(si, i.id)).filter_map(|item| {
            let at = match &item.kind {
                sch::Kind::NetLabel(l) if !stays(l.at) => l.at,
                sch::Kind::Junction { at } if !stays(*at) => *at,
                sch::Kind::NoErc { at, .. } => *at,
                sch::Kind::ParameterSet(p) => p.at,
                _ => return None,
            };
            (!on.fixed.contains(&at)).then_some((item.id, at))
        }).collect();
        let mut followed = 0;
        for (id, at) in marks {
            let sel = Sel::Sheet { sheet: si, id: id.0 };
            if on.held(at, true) {
                transform(s, sel, f, angle)?;
                followed += 1;
            } else if let Some(w) = changed.iter().find(|w| w.before.windows(2).any(|g| on_segment(at, (g[0], g[1])))) {
                let shift = if on_segment(at, w.leg) { w.slid } else { Point::ZERO };
                let to = nearest_on(&w.after, at + shift);
                if to != at {
                    transform(s, sel, &|_| to, 0.0)?;
                    followed += 1;
                }
            }
        }
        Ok(followed)
    }
}

/// The part of a [`Held`] on one sheet, and the lines that go with it.
#[derive(Default)]
struct Moving {
    ends: Vec<Point>,
    trunks: Vec<Point>,
    sides: Vec<Leg>,
    /// Lines with both ends held, which move as they are.
    whole: std::collections::HashSet<Id>,
    /// Ends of lines and bus entries that do not move themselves.
    joints: Vec<Point>,
    /// Where a line is drawn from something that stays.
    fixed: Vec<Point>,
}

impl Moving {
    /// Whether a line's end at `q` moves. Buses and harnesses end on entries and ports only.
    fn held(&self, q: Point, is_wire: bool) -> bool {
        if is_wire { self.ends.contains(&q) || self.sides.iter().any(|g| on_segment(q, *g)) } else { self.trunks.contains(&q) }
    }

    /// Whether another line or bus entry joins `leg` away from its end `end`.
    fn busy(&self, end: Point, leg: (Point, Point)) -> bool {
        self.joints.iter().any(|&q| q != end && on_segment(q, leg))
    }
}
