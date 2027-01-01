//! A sheet with everything that joins on one and the same point, as KiCad wants it.
//!
//! KiCad joins only what is on the same point, in whole steps of 100 nm, and works out where a pin
//! is from the rounded places of the part and of the pin in it. Our netlist joins things up to
//! 2 mil apart ([`coppercraft_model::contact`]). So the ends and corners of wires, labels and
//! junctions are written where KiCad has the pin (or port, or sheet entry) they are on, and where
//! moving a wire's end would bring it near something else, a short wire joins the two instead.
//! What KiCad already reads as joined is written as it is drawn.

use crate::sch::{Page, Steps};
use coppercraft_model::contact::{CONTACT_REACH, Contacts, Meeting, Part, ROUNDING, entry_point, harness_entry_point, port_ends};
use coppercraft_model::geom::{Placement, Point, distance_to_segment, pt};
use coppercraft_model::sch::{Kind, Sheet, Side};
use coppercraft_model::{Id, sch};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The sheet to write, and the point each thing near one is written on.
pub struct Exact<'a> {
    pub sheet: Cow<'a, Sheet>,
    spots: Meeting<Point>,
}

impl Exact<'_> {
    /// Where to write something that is on `p`.
    pub fn snap(&self, p: Point) -> Point {
        self.spots.within(p, ROUNDING).min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p))).map_or(p, |s| s.0)
    }
}

/// A point that can touch another: a vertex of a line, or where something else connects.
struct Node {
    at: Point,
    /// Where KiCad has it, when that is not ours to choose.
    fixed: Option<Steps>,
    /// The item to write it back to, and which of its points it is.
    of: Option<(usize, usize)>,
    /// A net label or directive, which does not hold a wire's end in place.
    note: bool,
}

struct Line<'a> {
    points: &'a [Point],
    /// The node of its first vertex.
    first: usize,
}

#[derive(Default)]
struct Joints<'a> {
    nodes: Vec<Node>,
    lines: Vec<Line<'a>>,
    /// The node each is written on, by way of others.
    on: Vec<usize>,
    /// Nodes on the side of a line: (line, segment, node).
    sides: Vec<(usize, usize, usize)>,
    /// Pairs of nodes that join from further apart than rounding.
    apart: Vec<(usize, usize)>,
}

impl<'a> Joints<'a> {
    fn node(&mut self, at: Point, fixed: Option<Steps>, of: Option<(usize, usize)>, note: bool) -> usize {
        self.nodes.push(Node { at, fixed, of, note });
        self.on.push(self.nodes.len() - 1);
        self.nodes.len() - 1
    }

    fn find(&self, mut n: usize) -> usize {
        while self.on[n] != n {
            n = self.on[n];
        }
        n
    }

    /// Two nodes on one spot: written where the fixed one is, or else the first.
    fn meet(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        let stay = if self.nodes[a].fixed.is_some() == self.nodes[b].fixed.is_some() { a.min(b) } else if self.nodes[a].fixed.is_some() { a } else { b };
        self.on[a] = stay;
        self.on[b] = stay;
    }

    /// Node `n` joins line `line` at `q`, or on a vertex there.
    fn onto(&mut self, n: usize, line: usize, q: Point, page: &Page) {
        let l = &self.lines[line];
        let near = |p: &Point| p.distance(q);
        let vertex = (0..l.points.len()).min_by(|&a, &b| near(&l.points[a]).total_cmp(&near(&l.points[b]))).filter(|&k| near(&l.points[k]) <= ROUNDING);
        let on_spot = self.nodes[n].at.distance(q) <= ROUNDING;
        let target = if let Some(k) = vertex {
            l.first + k
        } else {
            let off = |k: usize| distance_to_segment(q, l.points[k], l.points[k + 1]);
            let seg = (0..l.points.len() - 1).min_by(|&a, &b| off(a).total_cmp(&off(b))).unwrap_or_default();
            let target = if on_spot { n } else { self.node(q, Some(page.steps(q)), None, false) };
            self.sides.push((line, seg, target));
            target
        };
        self.join(n, target);
    }

    fn join(&mut self, a: usize, b: usize) {
        if self.nodes[a].at.distance(self.nodes[b].at) <= 2.0 * ROUNDING { self.meet(a, b) } else { self.apart.push((a, b)) }
    }

    /// Everything that joins on the `lines` (wires, or buses) and `points`, by node.
    fn gather(&mut self, sheet: &Sheet, page: &Page, lines: std::ops::Range<usize>, points: &[usize]) {
        let count = self.lines.len();
        let of: Vec<(usize, &'a [Point])> = lines.map(|l| (l, self.lines[l].points)).collect();
        let at: Vec<(usize, Point, bool)> = points.iter().map(|&n| (count + n, self.nodes[n].at, self.nodes[n].note)).collect();
        let contacts = Contacts::new(sheet, of.iter().copied(), &at);
        let ends = of.iter().filter(|l| l.1.len() > 1).flat_map(|&(l, p)| [0, p.len() - 1].map(|k| (l, self.lines[l].first + k, true)));
        let all: Vec<(usize, usize, bool)> = ends.chain(points.iter().map(|&n| (count + n, n, false))).collect();
        for (me, n, end) in all {
            for (other, q) in contacts.touching(me, self.nodes[n].at, end) {
                if other < count { self.onto(n, other, q, page) } else { self.join(n, other - count) }
            }
        }
        for (l, at, other, part) in contacts.wires.corners() {
            if part != Part::Side && let Some(k) = self.lines[l].points.iter().position(|p| *p == at) {
                self.onto(self.lines[l].first + k, other, at, page);
            }
        }
        for n in 0..self.nodes.len() {
            if self.nodes[n].of.is_some_and(|o| matches!(sheet.items[o.0].kind, Kind::Junction { .. })) {
                let through: Vec<usize> = contacts.wires.through(self.nodes[n].at).collect();
                through.into_iter().for_each(|l| self.onto(n, l, self.nodes[n].at, page));
            }
        }
    }

    /// Whether the end of a wire that is node `n` can move to `to`: nothing else is written with
    /// it, and nothing the wire does not join is near its last piece.
    fn can_move(&self, n: usize, to: usize) -> bool {
        let Some((line, l)) = self.lines.iter().enumerate().find(|(_, l)| l.points.len() > 1 && (n == l.first || n + 1 == l.first + l.points.len())) else { return false };
        let own = l.first..l.first + l.points.len();
        let before = if n == l.first { n + 1 } else { n - 1 };
        let (a, b) = (self.nodes[before].at, self.nodes[n].at);
        let joined = |m: usize| own.contains(&m) || [before, to].iter().any(|&k| self.find(m) == self.find(k)) || self.sides.iter().any(|s| s.0 == line && self.find(s.2) == self.find(m));
        (0..self.nodes.len()).all(|m| m == n || self.find(m) != self.find(n) && (joined(m) || distance_to_segment(self.nodes[m].at, a, b) > CONTACT_REACH + ROUNDING))
    }

    fn steps(&self, n: usize, page: &Page) -> Steps {
        let on = &self.nodes[self.find(n)];
        on.fixed.unwrap_or_else(|| page.steps(on.at))
    }

    /// Where node `n` is written: as it is drawn, when that is the same to KiCad.
    fn place(&self, n: usize, page: &Page) -> Point {
        let (at, to) = (self.nodes[n].at, self.steps(n, page));
        if page.steps(at) == to { at } else { page.point(to) }
    }
}

/// Every point of `sheet` that joins something: lines first the wires, then the buses.
fn joints<'a>(sheet: &'a Sheet, page: &Page) -> Joints<'a> {
    let mut j = Joints::default();
    let imported = sheet.is_imported();
    let mut split = 0;
    for bus in [false, true] {
        split = j.lines.len();
        for (i, item) in sheet.items.iter().enumerate() {
            let (Kind::Wire { points, .. } | Kind::Bus { points, .. }) = &item.kind else { continue };
            if matches!(item.kind, Kind::Bus { .. }) == bus && !points.is_empty() {
                j.lines.push(Line { points, first: j.nodes.len() });
                points.iter().enumerate().for_each(|(k, p)| {
                    j.node(*p, None, Some((i, k)), false);
                });
            }
        }
    }
    let first = j.nodes.len();
    // Things that can be on a bus.
    let mut wide = vec![];
    for (i, item) in sheet.items.iter().enumerate() {
        let here = j.nodes.len();
        match &item.kind {
            Kind::Component(c) => {
                let turn = Placement { at: Point::default(), ..c.placement };
                let at = page.steps(c.placement.at);
                for p in c.symbol.pins.iter().filter(|p| (p.part == 0 || p.part == c.part) && (!p.hidden || p.power_net_on(imported).is_some())) {
                    let d = turn.apply(pt(Page::round(p.hot().x), Page::round(p.hot().y)));
                    j.node(c.placement.apply(p.hot()), Some((at.0 + d.x, at.1 - d.y)), None, false);
                }
            }
            Kind::SheetSymbol(s) => {
                // KiCad puts an entry on the edge of its symbol, which it rounds apart.
                let (at, size) = (page.steps(s.at), (Page::round(s.size.x), Page::round(s.size.y)));
                for e in &s.entries {
                    let p = entry_point(s, e);
                    let q = page.steps(p);
                    let on = match e.side {
                        Side::Left => (at.0, q.1),
                        Side::Right => (at.0 + size.0, q.1),
                        Side::Top => (q.0, at.1),
                        Side::Bottom => (q.0, at.1 + size.1),
                    };
                    j.node(p, Some(on), None, false);
                }
                wide.extend(here..j.nodes.len());
            }
            Kind::Port(p) => {
                port_ends(p).into_iter().for_each(|e| {
                    j.node(e, Some(page.steps(e)), None, false);
                });
                wide.extend(here..j.nodes.len());
            }
            Kind::PowerPort(p) => {
                j.node(p.at, Some(page.steps(p.at)), None, false);
            }
            Kind::NetLabel(l) => wide.push(j.node(l.at, None, Some((i, 0)), true)),
            Kind::ParameterSet(p) => {
                j.node(p.at, None, None, true);
            }
            Kind::HarnessConnector(c) => c.entries.iter().for_each(|e| {
                j.node(harness_entry_point(c, e), None, None, false);
            }),
            _ => {}
        }
    }
    let points: Vec<usize> = (first..j.nodes.len()).collect();
    for (i, item) in sheet.items.iter().enumerate() {
        if let Kind::Junction { at } = item.kind {
            j.node(at, None, Some((i, 0)), false);
        }
    }
    let lines = j.lines.len();
    j.gather(sheet, page, 0..split, &points);
    if split < lines {
        j.gather(sheet, page, split..lines, &wide);
    }
    j
}

pub fn exact<'a>(sheet: &'a Sheet, page: &Page) -> Exact<'a> {
    let mut j = joints(sheet, page);
    // Short wires, by the points they join.
    let mut links: Vec<(usize, usize)> = vec![];
    for (a, b) in std::mem::take(&mut j.apart) {
        if j.find(a) == j.find(b) {
            continue;
        }
        if j.can_move(a, b) {
            j.on[a] = j.find(b);
        } else if j.can_move(b, a) {
            j.on[b] = j.find(a);
        } else {
            links.push((a, b));
        }
    }
    let j = j;
    let mut short: BTreeSet<(Steps, Steps)> = links.iter().map(|&(a, b)| (j.steps(a, page), j.steps(b, page))).map(|(a, b)| (a.min(b), a.max(b))).collect();
    short.extend((0..j.nodes.len()).filter_map(|n| Some((j.nodes[n].fixed?, j.steps(n, page)))));
    short.retain(|s| s.0 != s.1);
    let place: Vec<Point> = (0..j.nodes.len()).map(|n| j.place(n, page)).collect();
    // Corners to add where something is on the side of a line but not to KiCad. A corner bends the
    // line, so everything else on that side gets one too.
    let mut corners: BTreeMap<(usize, usize), (bool, Vec<Point>)> = BTreeMap::new();
    for &(l, k, n) in &j.sides {
        let line = &j.lines[l];
        let (p, a, b) = (j.steps(n, page), page.steps(place[line.first + k]), page.steps(place[line.first + k + 1]));
        let (u, v) = (pt(b.0 - a.0, b.1 - a.1), pt(p.0 - a.0, p.1 - a.1));
        if p != a && p != b {
            let item = j.nodes[line.first].of.map_or(0, |o| o.0);
            let on = corners.entry((item, k)).or_default();
            on.0 |= u.cross(v) != 0;
            on.1.push(page.point(p));
        }
    }
    corners.retain(|_, on| on.0);
    let moved = |n: &usize| j.nodes[*n].of.is_some() && place[*n] != j.nodes[*n].at;
    let mut out = Cow::Borrowed(sheet);
    if !short.is_empty() || !corners.is_empty() || (0..place.len()).any(|n| moved(&n)) {
        let to = out.to_mut();
        for n in (0..place.len()).filter(moved) {
            let Some((i, k)) = j.nodes[n].of else { continue };
            match &mut to.items[i].kind {
                Kind::Wire { points, .. } | Kind::Bus { points, .. } => points[k] = place[n],
                Kind::NetLabel(l) => l.at = place[n],
                Kind::Junction { at } => *at = place[n],
                _ => {}
            }
        }
        for ((i, k), (_, mut add)) in corners.into_iter().rev() {
            if let Kind::Wire { points, .. } | Kind::Bus { points, .. } = &mut to.items[i].kind {
                let from = points[k];
                add.sort_by(|a, b| a.distance(from).total_cmp(&b.distance(from)));
                add.dedup();
                points.splice(k + 1..k + 1, add);
            }
        }
        for (n, (a, b)) in short.into_iter().enumerate() {
            let kind = Kind::Wire { points: vec![page.point(a), page.point(b)], style: Default::default() };
            to.items.push(sch::Item { id: Id(u64::MAX - n as u64), origin: None, style: Default::default(), kind }.into());
        }
    }
    let spots = place.iter().zip(&j.nodes).flat_map(|(p, n)| [(*p, n.at), (*p, *p)]).collect();
    Exact { sheet: out, spots }
}
