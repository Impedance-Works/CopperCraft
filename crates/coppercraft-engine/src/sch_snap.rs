//! Schematic snapping as Altium's schematic editor does it, shared by the app and by tests: the
//! snap grid, the electrical grid (the cursor jumps to a pin end, wire or port within range),
//! where a part's origin goes so its pin ends land on the grid, the wire corner modes, and the
//! offset of a drag whose grabbed point lands on the grid. Pure geometry: nothing here edits.

use coppercraft_model::geom::{Coord, Placement, Point, Rect, pt};
use coppercraft_model::{Id, sch};

/// What the cursor jumped to on the electrical grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hot {
    PinEnd,
    /// A wire's end or corner.
    WireEnd,
    /// A point along a wire (a T joins there).
    Wire,
    /// A port, power port, net label, junction or sheet entry.
    Object,
}

/// Moves `at` onto a guide line of the sheet when within `range` of it, each axis on its own.
pub fn guides(sheet: &sch::Sheet, at: Point, range: Coord) -> Point {
    if range <= 0 {
        return at;
    }
    let near = |v: Coord, vertical: bool| sheet.guides.iter().filter(|g| g.vertical == vertical && (g.at - v).abs() <= range).min_by_key(|g| (g.at - v).abs()).map_or(v, |g| g.at);
    pt(near(at.x, true), near(at.y, false))
}

/// The nearest grid point.
pub fn snap(p: Point, grid: Coord) -> Point {
    if grid <= 1 {
        return p;
    }
    let r = |v: Coord| (v as f64 / grid as f64).round() as Coord * grid;
    pt(r(p.x), r(p.y))
}

/// The offset that takes `held` onto the grid point nearest where a move by `by` would put it.
pub fn land(held: Point, by: Point, grid: Coord) -> Point {
    snap(held + by, grid) - held
}

/// Whether `p` is on the grid.
pub fn on_grid(p: Point, grid: Coord) -> bool {
    grid <= 1 || (p.x % grid == 0 && p.y % grid == 0)
}

/// The visible pin ends of a placed part (its own unit only).
pub fn pin_ends(c: &sch::Component) -> impl Iterator<Item = Point> + '_ {
    c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part)).map(|p| c.placement.apply(p.hot()))
}

/// Whether `at` is the wiring end of a visible pin whose body is to its right.
pub fn on_left_pin(sheet: &sch::Sheet, at: Point) -> bool {
    sheet.items.iter().any(|i| match &i.kind {
        sch::Kind::Component(c) => c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part)).any(|p| {
            let (body, hot) = (c.placement.apply(p.at), c.placement.apply(p.hot()));
            let (dx, dy) = (body.x - hot.x, body.y - hot.y);
            hot == at && dx > 0 && dx.abs() >= dy.abs()
        }),
        _ => false,
    })
}

/// The angle and justification a net label placed at `at` gets. On the wiring end of a pin
/// whose body is to the right, with no angle or justification given, it sits at 0, bottom right,
/// so its text runs away from the part; any angle or justification given is kept.
pub fn net_label_place(sheet: Option<&sch::Sheet>, at: Point, angle: Option<f64>, justify: Option<sch::Justify>) -> (f64, sch::Justify) {
    if angle.is_none() && justify.is_none() && sheet.is_some_and(|s| on_left_pin(s, at)) {
        return (0.0, sch::Justify::BottomRight);
    }
    (angle.unwrap_or(0.0), justify.unwrap_or_default())
}

/// Which end of a port sits on its place point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortHold {
    Left,
    Right,
}

impl PortHold {
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// Whether `at` is an end of a wire that runs to its right, with no wire running left from it (a
/// wire through `at` or wires on both sides do not count).
fn wire_runs_right(sheet: &sch::Sheet, at: Point) -> bool {
    let (mut right, mut left) = (false, false);
    for i in &sheet.items {
        let sch::Kind::Wire { points, .. } = &i.kind else { continue };
        for (k, _) in points.iter().enumerate().filter(|(_, p)| **p == at) {
            let near = [k.checked_sub(1).and_then(|j| points.get(j)), points.get(k + 1)];
            for q in near.into_iter().flatten() {
                right |= q.x > at.x;
                left |= q.x < at.x;
            }
        }
    }
    right && !left
}

/// The end a port at `at` is held by: `hold` when given, else the right end at a wire end or a
/// visible pin's wiring end whose wire or pin body runs to the right of `at`, else the left end.
pub fn port_hold(sheet: Option<&sch::Sheet>, at: Point, hold: Option<PortHold>) -> PortHold {
    if let Some(h) = hold {
        return h;
    }
    match sheet {
        Some(s) if on_left_pin(s, at) || wire_runs_right(s, at) => PortHold::Right,
        _ => PortHold::Left,
    }
}

/// The `at` a port placed at `at` gets: its left (usual) end there, or its far end there moved
/// back by its width.
pub fn port_place(sheet: Option<&sch::Sheet>, at: Point, width: Coord, vertical: bool, hold: Option<PortHold>) -> Point {
    if port_hold(sheet, at, hold) == PortHold::Left || width <= 0 {
        return at;
    }
    let p = sch::Port { at, width, vertical, ..Default::default() };
    let [_, far] = coppercraft_connect::port_ends(&p);
    at + (at - far)
}

/// Every electrical point of a sheet item: pin ends, wire ends and corners, port ends, the hot
/// spots of power ports, net labels, junctions and sheet entries.
pub fn item_points(i: &sch::Item) -> Vec<(Point, Hot)> {
    match &i.kind {
        sch::Kind::Component(c) => pin_ends(c).map(|p| (p, Hot::PinEnd)).collect(),
        sch::Kind::Wire { points, .. } => points.iter().map(|p| (*p, Hot::WireEnd)).collect(),
        sch::Kind::Port(p) => coppercraft_connect::port_ends(p).into_iter().map(|p| (p, Hot::Object)).collect(),
        sch::Kind::PowerPort(p) => vec![(p.at, Hot::Object)],
        sch::Kind::NetLabel(l) => vec![(l.at, Hot::Object)],
        sch::Kind::Junction { at } => vec![(*at, Hot::Object)],
        sch::Kind::SheetSymbol(ss) => ss.entries.iter().map(|e| (coppercraft_connect::entry_point(ss, e), Hot::Object)).collect(),
        _ => vec![],
    }
}

/// The electrical hot spot within `range` of `raw`, skipping the items in `skip` (what is being
/// moved). Points (pin ends, wire ends, ports) win over the side of a wire; on a wire's side the
/// point slides along the wire to the grid, as a T joins on the grid.
pub fn electrical(sheet: &sch::Sheet, raw: Point, range: Coord, grid: Coord, skip: &[Id]) -> Option<(Point, Hot)> {
    if range <= 0 {
        return None;
    }
    let items = || sheet.items.iter().filter(|i| !skip.contains(&i.id));
    let near = items().flat_map(|i| item_points(i)).filter(|(p, _)| p.distance(raw) <= range as f64).min_by(|a, b| a.0.distance(raw).total_cmp(&b.0.distance(raw)));
    if near.is_some() {
        return near;
    }
    let mut best: Option<(Point, f64)> = None;
    for i in items() {
        let sch::Kind::Wire { points, .. } = &i.kind else { continue };
        for w in points.windows(2) {
            let q = along(w[0], w[1], raw, grid);
            let d = q.distance(raw);
            if d <= range as f64 && best.is_none_or(|b| d < b.1) {
                best = Some((q, d));
            }
        }
    }
    best.map(|b| (b.0, Hot::Wire))
}

/// The point of segment a-b nearest `raw`, moved along it to the grid when the segment is
/// horizontal or vertical (and kept within the segment).
fn along(a: Point, b: Point, raw: Point, grid: Coord) -> Point {
    let g = grid.max(1);
    let r = |v: Coord| (v as f64 / g as f64).round() as Coord * g;
    if a.y == b.y {
        return pt(r(raw.x).clamp(a.x.min(b.x), a.x.max(b.x)), a.y);
    }
    if a.x == b.x {
        return pt(a.x, r(raw.y).clamp(a.y.min(b.y), a.y.max(b.y)));
    }
    let ab = b - a;
    let t = ((raw - a).dot(ab) as f64 / ab.dot(ab) as f64).clamp(0.0, 1.0);
    pt(a.x + (ab.x as f64 * t).round() as Coord, a.y + (ab.y as f64 * t).round() as Coord)
}

/// Closest point on a blanket outline within the tool's electrical snap range.
pub fn blanket_edge(sheet: &sch::Sheet, raw: Point, range: Coord) -> Option<Point> {
    if range <= 0 {
        return None;
    }
    sheet.items.iter().filter_map(|item| match &item.kind {
        sch::Kind::Blanket(blanket) => Some(&blanket.points),
        _ => None,
    }).flat_map(|points| {
        points.iter().zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| along(a, b, raw, 1))
    }).map(|at| (at, at.distance(raw)))
        .filter(|(_, distance)| *distance <= range as f64)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(at, _)| at)
}

/// Where a tool puts something for a raw cursor point: the electrical hot spot in `range` (0 is
/// off), else the nearest grid point.
pub fn point(sheet: Option<&sch::Sheet>, raw: Point, grid: Coord, range: Coord) -> (Point, Option<Hot>) {
    match sheet.and_then(|s| electrical(s, raw, range, grid, &[])) {
        Some((p, h)) => (p, Some(h)),
        None => (snap(raw, grid), None),
    }
}

/// The first visible pin end of `symbol` (unit `unit`), relative to the origin, as placed.
fn first_pin(symbol: &sch::Symbol, unit: u32, rotation: f64, mirror: bool) -> Option<Point> {
    let pl = Placement { at: Point::ZERO, rotation, mirror };
    symbol.pins.iter().find(|p| !p.hidden && (p.part == 0 || p.part == unit.max(1))).map(|p| pl.apply(p.hot()))
}

/// The box of a symbol's body and visible pins (of unit `unit`) as placed. Its texts do not count.
pub fn symbol_box(symbol: &sch::Symbol, unit: u32, pl: &Placement) -> Rect {
    let pins = symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == unit.max(1))).flat_map(|p| [p.at, p.hot()]);
    let body = symbol.shapes.iter().filter(|s| !matches!(s, sch::Shape::Text(_))).map(sch::Shape::bbox).filter(|r| !r.is_empty());
    let r: Rect = pins.chain(body.flat_map(|r| [r.min, r.max])).map(|p| pl.apply(p)).collect();
    if r.is_empty() { Rect::new(pl.at, pl.at) } else { r }
}

/// The origin that puts a part's pin ends on the grid with its body at `cursor` (a grid point):
/// a symbol drawn with its origin off the pin grid is shifted by that offset, so it is the pins,
/// not the origin, that land on the grid, as Altium holds a part by its pins. Turned or mirrored,
/// the middle of the part stays where it was, to the nearest grid step.
pub fn part_origin(symbol: &sch::Symbol, unit: u32, rotation: f64, mirror: bool, cursor: Point, grid: Coord) -> Point {
    let mid = |rotation, mirror| {
        let r = symbol_box(symbol, unit, &Placement { at: Point::ZERO, rotation, mirror });
        r.min + r.max
    };
    let d = mid(0.0, false) - mid(rotation, mirror);
    let at = cursor + pt(d.x / 2, d.y / 2);
    match first_pin(symbol, unit, rotation, mirror) {
        Some(hot) if grid > 1 => snap(at + hot, grid) - hot,
        _ => at,
    }
}

/// Wire and bus corner modes, as Shift+Space cycles them in Altium.
pub const CORNERS: [&str; 5] = ["90 Degree Start", "90 Degree End", "45 Degree Start", "45 Degree End", "Any Angle"];

/// The points after `a` of a wire to `b` in corner mode `mode` (an index into [`CORNERS`]).
pub fn corner_path(a: Point, b: Point, mode: u8) -> Vec<Point> {
    let d = b - a;
    if d.x == 0 || d.y == 0 || mode as usize >= CORNERS.len() - 1 {
        return vec![b];
    }
    let m = d.x.abs().min(d.y.abs());
    let diag = pt(m * d.x.signum(), m * d.y.signum());
    let corner = match mode {
        0 => pt(b.x, a.y),
        1 => pt(a.x, b.y),
        2 => a + diag,
        _ => b - diag,
    };
    if corner == b || corner == a { vec![b] } else { vec![corner, b] }
}

/// Whether the segment `a`-`b` runs along a wire or bus of the sheet (on its line, sharing a length).
pub fn on_wire(sheet: &sch::Sheet, a: Point, b: Point) -> bool {
    let d = b - a;
    let cross = |p: Point| d.x as i128 * (p.y - a.y) as i128 - d.y as i128 * (p.x - a.x) as i128;
    let t = |p: Point| d.x as i128 * (p.x - a.x) as i128 + d.y as i128 * (p.y - a.y) as i128;
    let len = t(b);
    len > 0
        && sheet.items.iter().any(|i| match &i.kind {
            sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => points.windows(2).any(|w| {
                let (lo, hi) = (t(w[0]).min(t(w[1])), t(w[0]).max(t(w[1])));
                cross(w[0]) == 0 && cross(w[1]) == 0 && lo.max(0) < hi.min(len)
            }),
            _ => false,
        })
}

/// The corner-mode path from `a` to `b` on a sheet, with the other corner when the chosen one
/// would run along a wire (a wire started or ended on a wire leaves it square, not doubled).
pub fn wire_path(sheet: Option<&sch::Sheet>, a: Point, b: Point, mode: u8) -> Vec<Point> {
    let path = corner_path(a, b, mode);
    let doubles = |path: &[Point]| sheet.is_some_and(|s| std::iter::once(a).chain(path.iter().copied()).collect::<Vec<_>>().windows(2).any(|w| on_wire(s, w[0], w[1])));
    if mode < 4 && path.len() == 2 && doubles(&path) {
        let other = corner_path(a, b, mode ^ 1);
        if !doubles(&other) {
            return other;
        }
    }
    path
}

/// Whether every segment of the path is horizontal or vertical.
pub fn orthogonal(points: &[Point]) -> bool {
    points.windows(2).all(|w| w[0].x == w[1].x || w[0].y == w[1].y)
}

/// The point that is held when dragging the items `ids` from `press`. With Object's Electrical
/// Hot Spot (`hot`) it is the pin end, wire end or port nearest the press (the anchor when the
/// item has none); with Center Of Object it is the nearest item's reference point (its anchor),
/// not the cursor. A drag lands this point on the grid.
pub fn grab_point(sheet: &sch::Sheet, ids: &[Id], press: Point, hot: bool) -> Point {
    let moved = sheet.items.iter().filter(|i| ids.contains(&i.id));
    let pts: Vec<Point> = if hot { moved.clone().flat_map(|i| item_points(i)).map(|p| p.0).collect() } else { vec![] };
    let anchors: Vec<Point> = moved.filter_map(|i| anchor(i)).collect();
    let best = |v: &[Point]| v.iter().copied().min_by(|a, b| a.distance(press).total_cmp(&b.distance(press)));
    best(&pts).or_else(|| best(&anchors)).unwrap_or(press)
}

/// The reference point of an item without electrical points (text, graphics, directives).
fn anchor(i: &sch::Item) -> Option<Point> {
    Some(match &i.kind {
        // A wire or blanket with no points is nowhere, not at the origin.
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => *points.first()?,
        sch::Kind::Blanket(b) => *b.points.first()?,
        sch::Kind::Shape(sh) => sh.bbox().min,
        _ => crate::commands::sch_anchor(i),
    })
}

/// The offset of a drag of `ids` pressed at `press` with the cursor now at `now`: the grabbed
/// point (see [`grab_point`]) lands on the electrical hot spot of what stays (within `range`),
/// else on the grid, and whether it landed on a hot spot. So a part that was off the grid comes
/// onto it when moved.
pub fn drag_to(sheet: &sch::Sheet, ids: &[Id], press: Point, now: Point, grid: Coord, range: Coord, hot: bool) -> (Point, bool) {
    let held = grab_point(sheet, ids, press, hot);
    let want = held + (now - press);
    electrical(sheet, want, range, grid, ids).map_or_else(|| (land(held, now - press, grid), false), |h| (h.0 - held, true))
}

/// Parts with a pin end off the grid, by designator, with the first such pin end.
pub fn off_grid_pins(sheet: &sch::Sheet, grid: Coord) -> Vec<(String, Point)> {
    sheet
        .items
        .iter()
        .filter_map(|i| match &i.kind {
            sch::Kind::Component(c) => pin_ends(c).find(|p| !on_grid(*p, grid)).map(|p| (c.designator.clone(), p)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    const G: Coord = 2_540_000;
    const MIL: Coord = 25_400;

    fn session() -> Session {
        let mut s = crate::session_with(coppercraft_model::Project::default());
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s
    }

    /// A symbol whose origin is 30 mil off its pins (as imported symbols often are).
    fn odd_symbol() -> sch::Symbol {
        let pin = |n: &str, x: Coord| sch::Pin { number: n.into(), name: n.into(), at: pt(x, 30 * MIL), length: 0, angle: 0.0, electrical: sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        sch::Symbol { pins: vec![pin("1", -130 * MIL), pin("2", 270 * MIL)], shapes: vec![], ..Default::default() }
    }

    #[test]
    fn an_empty_wire_is_not_grabbed_at_the_origin() {
        let mut s = session();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, G], [G, G]]})).unwrap();
        let sh = &mut s.project.sheets[0];
        let id = sh.items[0].id;
        let sch::Kind::Wire { points, .. } = &mut sh.items[0].kind else { panic!("a wire") };
        points.clear();
        assert_eq!(grab_point(sh, &[id], pt(G, G), false), pt(G, G));
    }

    #[test]
    fn a_placed_part_has_its_pin_ends_on_the_100_mil_grid() {
        let mut s = session();
        for (i, part) in ["RES-0603", "CAP-0603", "LED-0603"].iter().enumerate() {
            let p = s.library.get(part).cloned().expect(part);
            for rot in [0.0, 90.0, 180.0, 270.0] {
                for mirror in [false, true] {
                    let at = part_origin(&p.symbol, 1, rot, mirror, pt(G * (3 + 4 * i as Coord), G * (rot as Coord / 90 + 2)), G);
                    s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [at.x, at.y], "rotation": rot, "mirror": mirror})).unwrap();
                }
            }
        }
        assert!(off_grid_pins(&s.project.sheets[0], G).is_empty(), "pins off the 100 mil grid: {:?}", off_grid_pins(&s.project.sheets[0], G));
    }

    #[test]
    fn an_off_grid_symbol_lands_by_its_pins_not_its_origin() {
        let sym = odd_symbol();
        for rot in [0.0, 90.0, 180.0, 270.0] {
            for mirror in [false, true] {
                let at = part_origin(&sym, 1, rot, mirror, pt(10 * G, 5 * G), G);
                let pl = Placement { at, rotation: rot, mirror };
                for p in &sym.pins {
                    assert!(on_grid(pl.apply(p.hot()), G), "rotation {rot} mirror {mirror}: pin {} at {:?}", p.number, pl.apply(p.hot()));
                }
                // The middle of the part stays within a grid step of where it is unturned.
                let mid = |pl: &Placement| symbol_box(&sym, 1, pl).centre();
                let unturned = Placement { at: part_origin(&sym, 1, 0.0, false, pt(10 * G, 5 * G), G), rotation: 0.0, mirror: false };
                assert!(mid(&pl).distance(mid(&unturned)) < G as f64);
            }
        }
    }

    #[test]
    fn the_electrical_grid_snaps_to_a_pin_end_within_range() {
        let mut s = session();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [10 * G, 10 * G]})).unwrap();
        let sh = &s.project.sheets[0];
        let sch::Kind::Component(c) = &sh.items.last().unwrap().kind else { panic!() };
        let end = pin_ends(c).next().unwrap();
        // 30 mil away, inside the 40 mil range: on the pin end.
        let near = end + pt(30 * MIL, -10 * MIL);
        assert_eq!(electrical(sh, near, 40 * MIL, G, &[]), Some((end, Hot::PinEnd)));
        assert_eq!(point(Some(sh), near, G, 40 * MIL).0, end);
        // Out of range, or with the electrical grid off, the grid point.
        assert_eq!(electrical(sh, end + pt(60 * MIL, 0), 40 * MIL, G, &[]), None);
        assert_eq!(point(Some(sh), near, G, 0), (snap(near, G), None));
    }

    #[test]
    fn a_wire_started_on_a_wire_turns_off_it_rather_than_running_along_it() {
        let mut s = session();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], [10 * G, 0]]})).unwrap();
        let sh = &s.project.sheets[0];
        assert!(on_wire(sh, pt(2 * G, 0), pt(6 * G, 0)) && on_wire(sh, pt(12 * G, 0), pt(8 * G, 0)));
        assert!(!on_wire(sh, pt(10 * G, 0), pt(12 * G, 0)) && !on_wire(sh, pt(2 * G, 0), pt(2 * G, 5 * G)));
        // Horizontal first would double the wire from (3,0) to (7,0): it goes up first instead.
        assert_eq!(wire_path(Some(sh), pt(3 * G, 0), pt(7 * G, 4 * G), 0), vec![pt(3 * G, 4 * G), pt(7 * G, 4 * G)]);
        // Off the wire the corner mode holds.
        assert_eq!(wire_path(Some(sh), pt(3 * G, G), pt(7 * G, 4 * G), 0), corner_path(pt(3 * G, G), pt(7 * G, 4 * G), 0));
    }

    #[test]
    fn the_electrical_grid_finds_a_wire_side_on_the_grid() {
        let mut s = session();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], [10 * G, 0]]})).unwrap();
        let sh = &s.project.sheets[0];
        assert_eq!(electrical(sh, pt(3 * G + 20 * MIL, 25 * MIL), 40 * MIL, G, &[]), Some((pt(3 * G, 0), Hot::Wire)));
        // Its end beats its side.
        assert_eq!(electrical(sh, pt(10 * G - 30 * MIL, 0), 40 * MIL, G, &[]), Some((pt(10 * G, 0), Hot::WireEnd)));
    }

    #[test]
    fn corner_modes() {
        let (a, b) = (pt(0, 0), pt(5, 3));
        assert_eq!(corner_path(a, b, 0), vec![pt(5, 0), b]);
        assert_eq!(corner_path(a, b, 1), vec![pt(0, 3), b]);
        assert_eq!(corner_path(a, b, 2), vec![pt(3, 3), b]);
        assert_eq!(corner_path(a, b, 3), vec![pt(2, 0), b]);
        assert_eq!(corner_path(a, b, 4), vec![b]);
        assert_eq!(corner_path(a, pt(4, 4), 2), vec![pt(4, 4)]);
        assert!(orthogonal(&[a, pt(5, 0), b]));
    }

    #[test]
    fn a_drag_lands_the_grabbed_pin_on_the_grid() {
        let mut s = session();
        let id = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [10 * G + 30 * MIL, 10 * G + 10 * MIL]})).unwrap()["id"].as_u64().unwrap();
        let sh = &s.project.sheets[0];
        let ids = [Id(id)];
        let held = grab_point(sh, &ids, pt(10 * G, 10 * G), true);
        let d = drag_to(sh, &ids, pt(10 * G, 10 * G), pt(13 * G + 7 * MIL, 12 * G - 3 * MIL), G, 0, true).0;
        assert!(on_grid(held + d, G));
        s.run("edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": d.x, "dy": d.y})).unwrap();
        assert!(off_grid_pins(&s.project.sheets[0], G).is_empty());
    }

    #[test]
    fn a_body_grab_holds_the_nearest_pin_and_a_turn_keeps_it_in_place() {
        let mut s = session();
        let id = Id(s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [10 * G, 10 * G]})).unwrap()["id"].as_u64().unwrap());
        let ids = [id];
        let pins = |s: &Session| -> Vec<Point> {
            let it = s.project.sheets[0].items.iter().find(|i| i.id == id).unwrap();
            item_points(it).into_iter().map(|p| p.0).collect()
        };
        let before = pins(&s);
        // A press on the body, a little off the second pin end.
        let press = before[1] + pt(3 * MIL, 5 * MIL);
        let held = grab_point(&s.project.sheets[0], &ids, press, true);
        assert_eq!(held, before.iter().copied().min_by(|a, b| a.distance(press).total_cmp(&b.distance(press))).unwrap());
        assert_eq!(held, before[1]);
        // With Center Of Object the part's own reference point is held, not the cursor.
        let origin = match &s.project.sheets[0].items.iter().find(|i| i.id == id).unwrap().kind {
            sch::Kind::Component(c) => c.placement.at,
            _ => unreachable!(),
        };
        assert_eq!(grab_point(&s.project.sheets[0], &ids, press, false), origin);
        for _ in 0..4 {
            s.run("edit.rotate", json!({"items": [{"in": "sheet", "sheet": 0, "id": id.0}], "angle": 90, "about": [held.x, held.y]})).unwrap();
            assert!(pins(&s).contains(&held), "the grabbed pin stays where it was grabbed");
        }
        assert_eq!(pins(&s), before);
    }

    #[test]
    fn a_part_turned_or_flipped_on_the_cursor_does_not_jump_away() {
        let s = session();
        for p in s.library.parts.iter().filter(|p| !p.symbol.pins.is_empty()) {
            let middle = |rotation, mirror| {
                let at = part_origin(&p.symbol, 1, rotation, mirror, pt(5 * G, 5 * G), G);
                let r = symbol_box(&p.symbol, 1, &Placement { at, rotation, mirror });
                r.min + r.max
            };
            for (rotation, mirror) in [(90.0, false), (180.0, false), (270.0, false), (0.0, true), (90.0, true), (180.0, true), (270.0, true)] {
                // Twice the middle, and both places are rounded to the grid.
                let d = middle(rotation, mirror) - middle(0.0, false);
                assert!(d.x.abs() <= 2 * G && d.y.abs() <= 2 * G, "{} at {rotation} {mirror}: {d:?}", p.id);
            }
        }
    }

    #[test]
    fn rotating_about_the_turn_point_keeps_pins_on_the_grid() {
        let mut s = session();
        let mut ids = vec![];
        for (i, part) in ["RES-0603", "CAP-0603"].iter().enumerate() {
            let at = part_origin(&s.library.get(part).unwrap().symbol, 1, 0.0, false, pt(G * (5 + 7 * i as Coord), 5 * G), G);
            ids.push(Id(s.run("sch.place.part", json!({"sheet": 0, "part": part, "at": [at.x, at.y]})).unwrap()["id"].as_u64().unwrap()));
        }
        for one in [vec![ids[0]], ids.clone()] {
            for _ in 0..4 {
                let items: Vec<_> = one.iter().map(|i| crate::Sel::Sheet { sheet: 0, id: i.0 }).collect();
                let c = crate::commands::turn_point(&s, &items, G, false).unwrap();
                s.run("edit.rotate", json!({"items": items, "about": [c.x, c.y]})).unwrap();
                assert!(off_grid_pins(&s.project.sheets[0], G).is_empty(), "after a rotation about {c:?}");
                s.run("edit.mirror", json!({"items": items, "axis": "x", "about": [c.x, c.y]})).unwrap();
                assert!(off_grid_pins(&s.project.sheets[0], G).is_empty(), "after a mirror about {c:?}");
            }
        }
    }

    #[test]
    fn a_dragged_part_keeps_its_wires_orthogonal() {
        let mut s = session();
        let id = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [10 * G, 10 * G]})).unwrap()["id"].as_u64().unwrap();
        let sh = &s.project.sheets[0];
        let sch::Kind::Component(c) = &sh.items.iter().find(|i| i.id == Id(id)).unwrap().kind else { panic!() };
        let ends: Vec<Point> = pin_ends(c).collect();
        // A straight wire off each pin, and one with a corner.
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[ends[0].x, ends[0].y], [ends[0].x - 5 * G, ends[0].y]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[ends[1].x, ends[1].y], [ends[1].x + 3 * G, ends[1].y], [ends[1].x + 3 * G, ends[1].y - 4 * G]]})).unwrap();
        for d in [pt(2 * G, 3 * G), pt(-G, -2 * G), pt(0, G), pt(3 * G, 0)] {
            s.run("sch.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "dx": d.x, "dy": d.y})).unwrap();
            let sh = &s.project.sheets[0];
            let sch::Kind::Component(c) = &sh.items.iter().find(|i| i.id == Id(id)).unwrap().kind else { panic!() };
            let ends: Vec<Point> = pin_ends(c).collect();
            for i in &sh.items {
                if let sch::Kind::Wire { points, .. } = &i.kind {
                    assert!(orthogonal(points), "after dragging by {d:?}: {points:?}");
                    assert!(ends.contains(&points[0]), "the wire stays on its pin");
                }
            }
        }
    }

    #[test]
    fn a_dragged_wire_takes_the_wires_teed_onto_it() {
        let mut s = session();
        let bar = s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], [10 * G, 0]]})).unwrap()["id"].as_u64().unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[4 * G, 0], [4 * G, -5 * G]]})).unwrap();
        s.run("sch.drag", json!({"items": [{"in": "sheet", "sheet": 0, "id": bar}], "dx": 0, "dy": 2 * G})).unwrap();
        let tee = s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            sch::Kind::Wire { points, .. } if i.id != Id(bar) => Some(points.clone()),
            _ => None,
        });
        let tee = tee.unwrap();
        assert!(tee.contains(&pt(4 * G, 2 * G)), "the T follows the wire: {tee:?}");
        assert!(orthogonal(&tee));
    }

    #[test]
    fn net_labels_on_a_left_pin_run_away_from_the_part() {
        let mut s = session();
        let id = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [10 * G, 10 * G], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::Component(c) = &item.kind else { unreachable!() };
        let ends: Vec<Point> = c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect();
        let (left, right) = (ends[0], ends[1]);
        let label = |s: &mut Session, at: Point, extra: serde_json::Value| {
            let mut p = json!({"sheet": 0, "at": [at.x, at.y], "text": "N"});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            s.run("sch.place.net_label", p).unwrap()["id"].as_u64().unwrap()
        };
        let style = |s: &Session, id: u64| {
            let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
            let sch::Kind::NetLabel(l) = &item.kind else { unreachable!() };
            (l.angle, l.justify)
        };
        // Left pin: bottom right at 0. Right pin: as it always was.
        let l = label(&mut s, left, json!({}));
        assert_eq!(style(&s, l), (0.0, sch::Justify::BottomRight));
        let r = label(&mut s, right, json!({}));
        assert_eq!(style(&s, r), (0.0, sch::Justify::BottomLeft));
        // A turned label (or an explicit angle) keeps its angle and default justification.
        let turned = label(&mut s, left, json!({"angle": 90}));
        assert_eq!(style(&s, turned), (90.0, sch::Justify::BottomLeft));
        // An explicit justification wins, even the default one.
        let just = label(&mut s, left, json!({"justify": "bottom_left"}));
        assert_eq!(style(&s, just), (0.0, sch::Justify::BottomLeft));
        // The left end of a wire going right stays bottom left.
        let a = pt(20 * G, 20 * G);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[a.x, a.y], [a.x + 5 * G, a.y]]})).unwrap();
        let wire = label(&mut s, a, json!({}));
        assert_eq!(style(&s, wire), (0.0, sch::Justify::BottomLeft));
        // Top and bottom pins stay bottom left too.
        let rid = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [20 * G, 10 * G], "designator": "R2", "rotation": 90})).unwrap()["id"].as_u64().unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == rid).unwrap();
        let sch::Kind::Component(c) = &item.kind else { unreachable!() };
        let ends: Vec<Point> = c.symbol.pins.iter().map(|p| c.placement.apply(p.hot())).collect();
        for at in ends {
            let top_bottom = label(&mut s, at, json!({}));
            assert_eq!(style(&s, top_bottom), (0.0, sch::Justify::BottomLeft));
        }
    }

    fn port(s: &Session, id: u64) -> sch::Port {
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::Port(p) = &item.kind else { panic!("not a port") };
        p.clone()
    }

    #[test]
    fn ports_on_wires_going_right_hold_their_right_ends_and_connect() {
        let mut s = session();
        let (x0, y1, y2) = (10 * G, 10 * G, 12 * G);
        let rid = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [25 * G, y1], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        let (pin, pin_number) = {
            let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == rid).unwrap();
            let sch::Kind::Component(c) = &item.kind else { panic!("not a part") };
            let p = c.symbol.pins.iter().filter(|p| !p.hidden).min_by_key(|p| c.placement.apply(p.hot()).x).unwrap();
            (c.placement.apply(p.hot()), p.number.clone())
        };
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[x0, y1], [15 * G, y1]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[x0, y2], [15 * G, y2]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[15 * G, y1], [15 * G, y2]]})).unwrap();
        let w4 = s.run("sch.place.wire", json!({"sheet": 0, "points": [[15 * G, y1], [pin.x, pin.y]]})).unwrap()["id"].as_u64().unwrap();
        let p1 = s.run("sch.place.port", json!({"sheet": 0, "at": [x0, y1], "name": "A"})).unwrap()["id"].as_u64().unwrap();
        let p2 = s.run("sch.place.port", json!({"sheet": 0, "at": [x0, y2], "name": "LONGER_NAME"})).unwrap()["id"].as_u64().unwrap();
        let (a, b) = (port(&s, p1), port(&s, p2));
        assert_ne!(a.width, b.width, "the names fit different widths");
        let [_, ar] = coppercraft_connect::port_ends(&a);
        let [_, br] = coppercraft_connect::port_ends(&b);
        assert_eq!((ar.x, br.x), (x0, x0), "both right ends sit on their wire ends");
        let nl = coppercraft_connect::netlist(&s.project);
        let net = nl.items.get(&(0, Id(p1))).cloned().expect("port A is on a net");
        assert_eq!(nl.items.get(&(0, Id(p2))), Some(&net), "both ports reach the one net");
        assert_eq!(nl.items.get(&(0, Id(w4))), Some(&net));
        assert_eq!(nl.net_of("R1", &pin_number), Some(net.as_str()));
    }

    #[test]
    fn ports_on_a_wire_going_left_or_through_stay_on_their_left_end() {
        let mut s = session();
        let cases = [
            ("left", pt(20 * G, 10 * G), vec![pt(20 * G, 10 * G), pt(10 * G, 10 * G)]),
            ("through", pt(20 * G, 20 * G), vec![pt(19 * G, 20 * G), pt(20 * G, 20 * G), pt(21 * G, 20 * G)]),
        ];
        for (name, at, points) in cases {
            s.run("sch.place.wire", json!({"sheet": 0, "points": points.iter().map(|p| json!([p.x, p.y])).collect::<Vec<_>>()})).unwrap();
            let id = s.run("sch.place.port", json!({"sheet": 0, "at": [at.x, at.y], "name": name})).unwrap()["id"].as_u64().unwrap();
            let p = port(&s, id);
            assert_eq!(p.at, at, "{name}: left end held");
            assert_eq!(coppercraft_connect::port_ends(&p)[1], at + pt(p.width, 0), "{name}");
        }
        let c = pt(20 * G, 30 * G);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[19 * G, 30 * G], [c.x, c.y]]})).unwrap();
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[c.x, c.y], [21 * G, 30 * G]]})).unwrap();
        let id = s.run("sch.place.port", json!({"sheet": 0, "at": [c.x, c.y], "name": "BOTH"})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(port(&s, id).at, c, "wires on both sides keep the left end");
    }

    #[test]
    fn a_port_holds_the_end_asked_for_and_pins_going_right_hold_their_right_end() {
        let mut s = session();
        let right_at = pt(20 * G, 10 * G);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[right_at.x, right_at.y], [right_at.x + 5 * G, right_at.y]]})).unwrap();
        let id = s.run("sch.place.port", json!({"sheet": 0, "at": [right_at.x, right_at.y], "name": "SIG", "hold": "left"})).unwrap()["id"].as_u64().unwrap();
        assert_eq!(port(&s, id).at, right_at, "explicit left wins on a wire going right");
        let left_at = pt(20 * G, 12 * G);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[left_at.x - 5 * G, left_at.y], [left_at.x, left_at.y]]})).unwrap();
        let id = s.run("sch.place.port", json!({"sheet": 0, "at": [left_at.x, left_at.y], "name": "SIG", "hold": "right"})).unwrap()["id"].as_u64().unwrap();
        let p = port(&s, id);
        assert_eq!(p.at, left_at - pt(p.width, 0), "explicit right wins on a wire going left");
        assert_eq!(coppercraft_connect::port_ends(&p)[1], left_at);
        let top = pt(30 * G, 10 * G);
        let id = s.run("sch.place.port", json!({"sheet": 0, "at": [top.x, top.y], "name": "SIG", "vertical": true, "hold": "right"})).unwrap()["id"].as_u64().unwrap();
        let p = port(&s, id);
        assert_eq!(p.at, top - pt(0, p.width), "a vertical port holds its top end");
        assert_eq!(coppercraft_connect::port_ends(&p)[1], top);
        let rid = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [40 * G, 10 * G], "designator": "R1"})).unwrap()["id"].as_u64().unwrap();
        let pin = {
            let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == rid).unwrap();
            let sch::Kind::Component(c) = &item.kind else { panic!("not a part") };
            c.symbol.pins.iter().filter(|p| !p.hidden).map(|p| (c.placement.apply(p.at), c.placement.apply(p.hot()))).find(|(body, hot)| body.x > hot.x).map(|(_, hot)| hot).unwrap()
        };
        let id = s.run("sch.place.port", json!({"sheet": 0, "at": [pin.x, pin.y], "name": "SIG"})).unwrap()["id"].as_u64().unwrap();
        let p = port(&s, id);
        assert_eq!(coppercraft_connect::port_ends(&p)[1], pin, "a pin body going right holds the port's right end");
    }

    #[test]
    fn guides_are_added_removed_and_snapped_to() {
        let mut s = session();
        s.run("sch.guide.add", json!({"sheet": 0, "axis": "x", "at": 1000})).unwrap();
        s.run("sch.guide.add", json!({"sheet": 0, "axis": "x", "at": 1000})).unwrap();
        let r = s.run("sch.guide.add", json!({"sheet": 0, "axis": "y", "at": 5000})).unwrap();
        assert_eq!(r["guides"], json!([{"axis": "y", "at": 5000}, {"axis": "x", "at": 1000}]), "adding one twice keeps one");
        let sheet = &s.project.sheets[0];
        assert_eq!(guides(sheet, pt(1100, 9000), 200), pt(1000, 9000));
        assert_eq!(guides(sheet, pt(1100, 5100), 200), pt(1000, 5000));
        assert_eq!(guides(sheet, pt(1100, 5100), 0), pt(1100, 5100));
        let before = s.project.clone();
        let e = s.run("sch.guide.remove", json!({"sheet": 0, "axis": "y", "at": 1})).unwrap_err().to_string();
        assert!(e.contains("no y guide") && e.contains("5000"), "{e}");
        let e = s.run("sch.guide.remove", json!({"sheet": 0})).unwrap_err().to_string();
        assert!(e.contains("say which guide"), "{e}");
        let e = s.run("sch.guide.add", json!({"sheet": 0, "axis": "z", "at": 1})).unwrap_err().to_string();
        assert!(e.contains("use \"x\""), "{e}");
        assert!(s.project == before, "a refused command changes nothing");
        let r = s.run("sch.guide.remove", json!({"sheet": 0, "axis": "x", "at": 1000})).unwrap();
        assert_eq!(r["guides"], json!([{"axis": "y", "at": 5000}]));
        s.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.project.sheets[0].guides.len(), 2, "undo puts the guide back");
        assert_eq!(s.run("sch.guide.remove", json!({"sheet": 0, "all": true})).unwrap()["guides"], json!([]));
    }
}
