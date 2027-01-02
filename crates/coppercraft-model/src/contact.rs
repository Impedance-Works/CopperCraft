//! What touches what on a sheet. The netlist, the junction dots, the electrical checks and the
//! exports all ask here, so a dot is only drawn where the netlist joins.
//!
//! - A pin, label, port or wire end joins every wire it is on, and every other one of them it meets.
//! - One that is on no wire joins the nearest thing within [`CONTACT_REACH`], and only that.
//! - Two wires with a corner on the same point join there, also where one or both run straight on
//!   through it (as at two points of LimeSDR-PCIe 1.3, each one net on its board).
//! - A wire's corner on the side of another wire does not join, and neither do wires that cross.

use crate::sch::{HarnessConnector, HarnessEntry, Item, Kind, Port, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_geom::{Point, Rect, RectGrid, distance_to_segment, pt};
use std::collections::{HashMap, HashSet};

/// How far apart two things on one spot can be (0.02 mil, the rounding of Altium's coordinates).
pub const ROUNDING: f64 = 508.0;
/// How far off a wire or pin something that is on no wire still joins it (2 mil). Altium publishes
/// no figure. This one is chosen from evidence: across the public OAK and LimeSDR designs, against
/// their boards, Altium joined everything up to 1.575 mil off and left apart what was 2.9 mil off.
pub const CONTACT_REACH: f64 = 50_800.0;

const CELL: i64 = 10_160_000;

/// Where a sheet entry meets the edge of its symbol (symbol `at` is the top left, Y up).
pub fn entry_point(ss: &SheetSymbol, e: &SheetEntry) -> Point {
    on_edge(ss.at, ss.size, e.side, e.offset)
}

/// The two ends where a port connects.
pub fn port_ends(p: &Port) -> [Point; 2] {
    if p.vertical { [p.at, pt(p.at.x, p.at.y + p.width)] } else { [p.at, pt(p.at.x + p.width, p.at.y)] }
}

/// The end of each port on `sheet` a wire, bus or signal harness meets, when only one end is met, by item
/// id: `true` for its `at` end and `false` for its far end. A port with a line on neither end, or
/// on both, is left out.
pub fn port_wire_ends(sheet: &Sheet) -> HashMap<crate::Id, bool> {
    let wires: Vec<((), &[Point])> = sheet.items.iter().filter_map(|i| match &i.kind {
        Kind::Wire { points, .. } | Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => Some(((), points.as_slice())),
        _ => None,
    }).collect();
    if wires.is_empty() {
        return HashMap::new();
    }
    let lines = Lines::new(wires);
    sheet.items.iter().filter_map(|i| {
        let Kind::Port(p) = &i.kind else { return None };
        let [a, b] = port_ends(p);
        match (lines.hit(a), lines.hit(b)) {
            (true, false) => Some((i.id, true)),
            (false, true) => Some((i.id, false)),
            _ => None,
        }
    }).collect()
}

/// The side of a harness connector its entries are on: opposite its exit.
pub fn harness_entry_side(c: &HarnessConnector) -> Side {
    match c.side {
        Side::Left => Side::Right,
        Side::Right => Side::Left,
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
    }
}

/// Where an entry meets the edge of its connector (`at` is the top left, Y up).
pub fn harness_entry_point(c: &HarnessConnector, e: &HarnessEntry) -> Point {
    on_edge(c.at, c.size, harness_entry_side(c), e.offset)
}

/// Where the signal harness leaves the connector: on its exit edge, the middle unless `exit` says.
pub fn harness_exit_point(c: &HarnessConnector) -> Point {
    on_edge(c.at, c.size, c.side, c.exit.unwrap_or(match c.side { Side::Left | Side::Right => c.size.y / 2, Side::Top | Side::Bottom => c.size.x / 2 }))
}

/// The point `offset` down (or along) a side of the box with its top left at `at`.
pub fn on_edge(at: Point, size: Point, side: Side, offset: i64) -> Point {
    match side {
        Side::Left => pt(at.x, at.y - offset),
        Side::Right => pt(at.x + size.x, at.y - offset),
        Side::Top => pt(at.x + offset, at.y),
        Side::Bottom => pt(at.x + offset, at.y - size.y),
    }
}

/// Where on a sheet `item` connects, other than along a wire or bus. `imported` is the sheet's
/// [`Sheet::is_imported`].
pub fn terminals(item: &Item, imported: bool) -> Vec<Point> {
    match &item.kind {
        Kind::Component(c) => c.symbol.pins.iter().filter(|p| (p.part == 0 || p.part == c.part) && (!p.hidden || p.power_net_on(imported).is_some())).map(|p| c.placement.apply(p.hot())).collect(),
        Kind::HarnessConnector(c) => c.entries.iter().map(|e| harness_entry_point(c, e)).collect(),
        Kind::SheetSymbol(s) => s.entries.iter().map(|e| entry_point(s, e)).collect(),
        Kind::Port(p) => port_ends(p).to_vec(),
        Kind::PowerPort(p) => vec![p.at],
        Kind::NetLabel(l) => vec![l.at],
        Kind::ParameterSet(p) => vec![p.at],
        _ => vec![],
    }
}

/// Things to look up by where they are, in order of x, then y.
pub struct Meeting<T>(Vec<(Point, T)>);

impl<T: Copy> Meeting<T> {
    /// The things within `reach` of `p`, and where each is.
    pub fn within(&self, p: Point, reach: f64) -> impl Iterator<Item = (T, Point)> + '_ {
        let r = reach as i64;
        let from = move |x: i64, y: i64| self.0.partition_point(|m| (m.0.x, m.0.y) < (x, y));
        let mut i = from(p.x - r, p.y - r);
        std::iter::from_fn(move || {
            loop {
                let &(q, t) = self.0.get(i).filter(|m| m.0.x <= p.x + r)?;
                if q.y < p.y - r {
                    i = from(q.x, p.y - r);
                } else if q.y > p.y + r {
                    i = from(q.x + 1, p.y - r);
                } else {
                    i += 1;
                    if q.distance(p) <= reach {
                        return Some((t, q));
                    }
                }
            }
        })
    }

    /// The things on `p`, give or take rounding.
    pub fn at(&self, p: Point) -> impl Iterator<Item = T> + '_ {
        self.within(p, ROUNDING).map(|m| m.0)
    }
}

impl<T> FromIterator<(T, Point)> for Meeting<T> {
    /// Of several things on one point, the first stands for them all.
    fn from_iter<I: IntoIterator<Item = (T, Point)>>(points: I) -> Self {
        let mut all: Vec<(Point, T)> = points.into_iter().map(|(t, p)| (p, t)).collect();
        all.sort_by_key(|m| (m.0.x, m.0.y));
        all.dedup_by_key(|m| m.0);
        Meeting(all)
    }
}

/// What a point of a line is to that line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    End,
    Corner,
    /// A vertex the line runs straight on through.
    Straight,
    Side,
}

struct Seg<T> {
    of: T,
    a: (Point, Part),
    b: (Point, Part),
}

impl<T> Seg<T> {
    fn off(&self, p: Point) -> f64 {
        distance_to_segment(p, self.a.0, self.b.0)
    }

    /// What `p`, a point on this segment, is to the line.
    fn part(&self, p: Point) -> Part {
        [self.a, self.b].into_iter().find(|v| v.0.distance(p) <= ROUNDING).map_or(Part::Side, |v| v.1)
    }

    /// The point of the segment nearest to `p`.
    fn nearest(&self, p: Point) -> Point {
        let (a, d) = (self.a.0, self.b.0 - self.a.0);
        let length = d.dot(d) as f64;
        let t = if length == 0.0 { 0.0 } else { ((p - a).dot(d) as f64 / length).clamp(0.0, 1.0) };
        a + pt((d.x as f64 * t).round() as i64, (d.y as f64 * t).round() as i64)
    }
}

/// The wires (or buses) of a sheet in a grid, so a point is tested against the ones near it.
pub struct Lines<T> {
    segs: Vec<Seg<T>>,
    grid: RectGrid,
}

impl<T: Copy + PartialEq> Lines<T> {
    pub fn new<'a>(lines: impl IntoIterator<Item = (T, &'a [Point])>) -> Lines<T> {
        let mut segs = vec![];
        for (of, points) in lines {
            let mut from = Part::End;
            for i in 1..points.len() {
                let to = part_at(points, i);
                segs.push(Seg { of, a: (points[i - 1], from), b: (points[i], to) });
                from = to;
            }
        }
        // Grown so a point in reach of a segment lies in its box.
        let boxes = segs.iter().enumerate().map(|(i, s)| (i, Rect::new(s.a.0, s.b.0).inflate(CONTACT_REACH as i64 + 1))).collect();
        Lines { segs, grid: RectGrid::from_entries(CELL, boxes) }
    }

    fn on(&self, p: Point) -> impl Iterator<Item = &Seg<T>> + '_ {
        self.grid.candidates_at(p).map(|i| &self.segs[i]).filter(move |s| s.off(p) <= ROUNDING)
    }

    /// The lines with a segment through `p`, give or take rounding: once for each such segment.
    pub fn through(&self, p: Point) -> impl Iterator<Item = T> + '_ {
        self.on(p).map(|s| s.of)
    }

    /// Whether a line is on `p`, give or take rounding.
    pub fn hit(&self, p: Point) -> bool {
        self.through(p).next().is_some()
    }

    /// The nearest line in reach of `p` that is not `me`: how far, which, and its point there. Of
    /// two as near, the one drawn first.
    fn nearest(&self, p: Point, me: Option<T>) -> Option<(f64, T, Point)> {
        let near = self.grid.candidates_at(p).filter(|&i| Some(self.segs[i].of) != me).map(|i| (self.segs[i].off(p), i));
        let (d, i) = near.filter(|n| n.0 <= CONTACT_REACH).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))?;
        Some((d, self.segs[i].of, self.segs[i].nearest(p)))
    }

    /// How far the closest line is, when no further than `within`.
    pub fn gap(&self, p: Point, within: f64) -> Option<f64> {
        self.segs.iter().map(|s| s.off(p)).filter(|d| *d <= within).min_by(f64::total_cmp)
    }

    /// The lines other than `me` that something on `p` joins: all those it is on, or else the
    /// nearest in reach.
    pub fn joined(&self, p: Point, me: Option<T>) -> Vec<T> {
        let on: Vec<T> = self.through(p).filter(|t| Some(*t) != me).collect();
        if on.is_empty() { self.nearest(p, me).map(|n| n.1).into_iter().collect() } else { on }
    }

    /// Whether a line other than `me` is in reach of `p`.
    pub fn near(&self, p: Point, me: Option<T>) -> bool {
        self.nearest(p, me).is_some()
    }

    /// Every corner on a line: `(line, corner, other line, what the corner is to the other)`.
    /// They join, but for [`Part::Side`], where only corners that turn are listed.
    pub fn corners(&self) -> Vec<(T, Point, T, Part)> {
        let mut out = vec![];
        for (of, (at, mine)) in self.segs.iter().filter(|s| matches!(s.b.1, Part::Corner | Part::Straight)).map(|s| (s.of, s.b)) {
            let mut others: Vec<(usize, T, Part)> = self.grid.candidates_at(at).map(|i| (i, &self.segs[i])).filter(|(_, s)| s.of != of && s.off(at) <= ROUNDING).map(|(i, s)| (i, s.of, s.part(at))).filter(|o| mine == Part::Corner || o.2 != Part::Side).collect();
            others.sort_unstable_by_key(|o| o.0);
            out.extend(others.into_iter().map(|(_, other, part)| (of, at, other, part)));
        }
        out
    }
}

/// What the vertex `i` of a line is to it.
fn part_at(points: &[Point], i: usize) -> Part {
    let here = points[i];
    let (Some(before), Some(after)) = (points[..i].iter().rfind(|p| **p != here), points[i..].iter().find(|p| **p != here)) else { return Part::End };
    let (into, out) = (here - *before, *after - here);
    if into.cross(out) == 0 && into.dot(out) > 0 { Part::Straight } else { Part::Corner }
}

/// A sheet's wires and the things that connect to them.
pub struct Contacts<T> {
    pub wires: Lines<T>,
    points: Meeting<T>,
    /// Points other than net labels and directives, which hold a wire's end in place.
    firm: Meeting<()>,
    /// Buses and signal harnesses: something on one is where it was meant to be.
    held: Lines<()>,
}

impl<T: Copy + PartialEq> Contacts<T> {
    /// `wires` and `points` of `sheet`. Points are `(what, where, whether it is only a note on what
    /// it touches)`, as net labels and directives are.
    pub fn new<'a>(sheet: &Sheet, wires: impl IntoIterator<Item = (T, &'a [Point])>, points: &[(T, Point, bool)]) -> Contacts<T> {
        let held = sheet.items.iter().filter_map(|i| match &i.kind {
            Kind::Bus { points, .. } | Kind::SignalHarness { points, .. } => Some(((), points.as_slice())),
            _ => None,
        });
        Contacts {
            wires: Lines::new(wires),
            points: points.iter().map(|p| (p.0, p.1)).collect(),
            firm: points.iter().filter(|p| !p.2).map(|p| ((), p.1)).collect(),
            held: Lines::new(held),
        }
    }

    /// Everything that `me` joins at `p`, where it is a point or (`end`) the end of a wire: each
    /// thing and the point of it that touches.
    pub fn touching(&self, me: T, p: Point, end: bool) -> Vec<(T, Point)> {
        let mut out: Vec<(T, Point)> = self.wires.through(p).filter(|t| *t != me).map(|t| (t, p)).collect();
        let placed = !out.is_empty() || end && self.firm.at(p).next().is_some() || self.held.hit(p);
        out.extend(self.points.within(p, ROUNDING).filter(|t| t.0 != me));
        if !placed {
            let wire = self.wires.nearest(p, Some(me));
            let point = self.points.within(p, CONTACT_REACH).filter(|t| t.0 != me).map(|(t, q)| (q.distance(p), t, q)).filter(|n| n.0 > ROUNDING).min_by(|a, b| a.0.total_cmp(&b.0).then((a.2.x, a.2.y).cmp(&(b.2.x, b.2.y))));
            let nearest = match (wire, point) {
                (Some(w), Some(q)) if q.0 < w.0 => Some(q),
                (w, q) => w.or(q),
            };
            out.extend(nearest.map(|n| (n.1, n.2)));
        }
        out
    }
}

/// The line each net label on a bare pin gets under its name: a label whose connection
/// point is a pin end with no wire joined to it gets a line along its text, so the name reads
/// as belonging to that pin. Labels justified by their middle or top get none.
pub fn bare_pin_lines(sheet: &Sheet) -> HashMap<crate::Id, [Point; 2]> {
    let wires = Lines::new(sheet.items.iter().filter_map(|i| match &i.kind {
        Kind::Wire { points, .. } => Some(((), points.as_slice())),
        _ => None,
    }));
    let imported = sheet.is_imported();
    let mut pins = HashSet::new();
    for item in &sheet.items {
        if matches!(item.kind, Kind::Component(_)) {
            pins.extend(terminals(item, imported));
        }
    }
    sheet.items.iter().filter_map(|item| match &item.kind {
        Kind::NetLabel(l) if pins.contains(&l.at) && !wires.near(l.at, None) => l.underline().map(|line| (item.id, line)),
        _ => None,
    }).collect()
}

/// Where junction dots go on a sheet without anyone placing them: a point where three or more
/// connections meet (a wire end on the side of another wire, three wires at a corner, a wire
/// crossing the end of a pin). Drawn from the geometry, so they appear and vanish as wires are added and
/// removed. Dots someone placed by hand are separate items.
pub fn junction_points(sheet: &Sheet) -> Vec<Point> {
    let mut wires: Vec<(usize, &[Point])> = vec![];
    let mut points: Vec<(usize, Point, bool)> = vec![];
    // What can carry a dot: (where, whose, a wire's end, a wire's corner).
    let mut spots: Vec<(Point, usize, Part)> = vec![];
    let mut pins: HashMap<Point, usize> = HashMap::new();
    let imported = sheet.is_imported();
    for item in &sheet.items {
        let me = wires.len() + points.len();
        if let Kind::Wire { points: line, .. } = &item.kind {
            wires.push((me, line));
            spots.extend((0..line.len()).map(|i| (line[i], me, part_at(line, i))));
            continue;
        }
        let note = matches!(item.kind, Kind::NetLabel(_) | Kind::ParameterSet(_));
        let pin = matches!(item.kind, Kind::Component(_));
        for (k, at) in terminals(item, imported).into_iter().enumerate() {
            points.push((me + k, at, note));
            if pin {
                *pins.entry(at).or_default() += 1;
                spots.push((at, me + k, Part::Side));
            }
        }
    }
    spots.sort_by_key(|s| (s.0.x, s.0.y));
    let contacts = Contacts::new(sheet, wires, &points);
    let mut out: Vec<Point> = vec![];
    for here in spots.chunk_by(|a, b| a.0 == b.0) {
        let at = here[0].0;
        let pins_here = pins.get(&at).copied().unwrap_or(0);
        let arms = |p: Point, of: Option<usize>| -> (usize, bool, usize, bool) {
            // All arms at `p`, whether a wire ends there, the corners' arms, and whether one wire has them all.
            let (mut all, mut ends, mut corners, mut one, mut first) = (0, false, 0, true, None);
            for s in contacts.wires.on(p).filter(|s| of.is_none_or(|t| t == s.of)) {
                let vertex = [s.a, s.b].iter().any(|v| v.0.distance(p) <= ROUNDING);
                let part = s.part(p);
                all += if vertex { 1 } else { 2 };
                ends |= part == Part::End;
                corners += usize::from(matches!(part, Part::Corner | Part::Straight));
                one &= *first.get_or_insert(s.of) == s.of;
            }
            (all, ends, corners, one)
        };
        let (all, ends, corners, one) = arms(at, None);
        // Wires that only turn or pass here join corner on corner.
        let mut n = if ends || pins_here > 0 || one { all + pins_here } else { corners };
        for &(_, me, part) in here.iter().filter(|h| pins_here > 0 && h.2 == Part::Side || h.2 == Part::End) {
            if n >= 3 {
                break;
            }
            for (other, q) in contacts.touching(me, at, part == Part::End).into_iter().filter(|t| t.1.distance(at) > ROUNDING) {
                n += arms(q, Some(other)).0 + pins.get(&q).copied().unwrap_or(0);
            }
        }
        if n >= 3 && out.iter().rev().take_while(|d| at.x - d.x <= CONTACT_REACH as i64).all(|d| d.distance(at) > CONTACT_REACH) {
            out.push(at);
        }
    }
    out
}
