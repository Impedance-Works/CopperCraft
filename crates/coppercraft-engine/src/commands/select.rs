//! Edit > Select and Deselect: by area (inside, outside, touching a rectangle), by a line the
//! objects touch, by physical connection and by toggling one object. As in Altium, Select adds to
//! the selection and Deselect takes from it; `replace: true` starts the selection afresh.

use super::{Len, P, edit2::extent};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_model::geom::{Coord, Point, Rect, pt, segment_distance};
use coppercraft_model::{Id, pcb, sch, sch_look};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![
        &SEL_INSIDE, &SEL_OUTSIDE, &SEL_TOUCHING_RECT, &SEL_TOUCHING_LINE, &SEL_CONNECTION, &SEL_TOGGLE,
        &DESEL_INSIDE, &DESEL_OUTSIDE, &DESEL_TOUCHING_RECT, &DESEL_TOUCHING_LINE, &DESEL_TOGGLE,
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Inside,
    Outside,
    TouchingRect,
    TouchingLine,
    Connection,
    Toggle,
    Lasso,
}

#[derive(Clone, Copy)]
enum Doc {
    Sheet(usize),
    Board(usize),
}

/// What an object covers: a box, or a path (wires, tracks) with a half width.
enum Geo {
    Boxed(Rect),
    Path(Vec<Point>, Coord),
    /// The outlines of a placed part's own pads, silk and body.
    Rings(Vec<Vec<Point>>),
    /// The outlines of every copy of an embedded board array.
    Boards(Vec<Vec<Point>>),
    /// A filled area (pour, region): touched by crossing its outline or lying wholly inside, clicked anywhere in it.
    Area(Vec<Point>),
}

impl Geo {
    fn bbox(&self) -> Rect {
        match self {
            Geo::Boxed(r) => *r,
            Geo::Path(p, w) => p.iter().copied().collect::<Rect>().inflate(*w),
            Geo::Rings(rs) | Geo::Boards(rs) => rs.iter().flatten().copied().collect(),
            Geo::Area(p) => p.iter().copied().collect(),
        }
    }

    fn inside(&self, r: Rect) -> bool {
        let b = self.bbox();
        b.min.x >= r.min.x && b.min.y >= r.min.y && b.max.x <= r.max.x && b.max.y <= r.max.y
    }

    fn touches_rect(&self, r: Rect) -> bool {
        match self {
            Geo::Boxed(b) => b.intersects(&r),
            Geo::Path(p, w) => p.windows(2).any(|s| seg_touches_rect(s[0], s[1], r, *w)) || (p.len() == 1 && r.inflate(*w).contains(p[0])),
            Geo::Rings(rs) | Geo::Boards(rs) => rs.iter().any(|g| ring_edges(g).any(|(a, b)| seg_touches_rect(a, b, r, 0)) || coppercraft_model::outline::contains(g, r.min)),
            Geo::Area(p) => ring_edges(p).any(|(a, b)| seg_touches_rect(a, b, r, 0)) || self.inside(r),
        }
    }

    fn touches_segment(&self, a: Point, b: Point) -> bool {
        match self {
            Geo::Boxed(r) => seg_touches_rect(a, b, *r, 0),
            Geo::Path(p, w) => p.windows(2).any(|s| segment_distance(s[0], s[1], a, b) <= *w as f64),
            Geo::Rings(rs) | Geo::Boards(rs) => rs.iter().any(|g| ring_edges(g).any(|(c, d)| segment_distance(c, d, a, b) == 0.0) || coppercraft_model::outline::contains(g, a)),
            Geo::Area(p) => ring_edges(p).any(|(c, d)| segment_distance(c, d, a, b) == 0.0),
        }
    }

    fn near(&self, q: Point, tol: Coord) -> bool {
        match self {
            Geo::Boxed(r) => r.inflate(tol).contains(q),
            Geo::Path(p, w) => p.windows(2).any(|s| coppercraft_model::geom::distance_to_segment(q, s[0], s[1]) <= (tol + w) as f64),
            Geo::Rings(rs) => coppercraft_model::outline::near(&coppercraft_model::outline::hull(rs), q, tol),
            Geo::Area(p) => coppercraft_model::outline::near(p, q, tol),
            // Each copy on its own: between two of them is the panel.
            Geo::Boards(rs) => rs.iter().any(|g| coppercraft_model::outline::near(g, q, tol)),
        }
    }

    /// The corners and vertices that must all lie in a lasso for the object to be wholly inside it.
    fn points(&self) -> Vec<Point> {
        match self {
            Geo::Boxed(r) => vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)],
            Geo::Path(p, w) if *w > 0 => Geo::Boxed(p.iter().copied().collect::<Rect>().inflate(*w)).points(),
            Geo::Path(p, _) | Geo::Area(p) => p.clone(),
            Geo::Rings(rs) | Geo::Boards(rs) => rs.iter().flatten().copied().collect(),
        }
    }

    fn is_path(&self) -> bool {
        matches!(self, Geo::Path(..))
    }
}

fn ring_edges(g: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    (0..g.len()).map(|i| (g[i], g[(i + 1) % g.len()]))
}

pub(super) fn seg_touches_rect(a: Point, b: Point, r: Rect, tol: Coord) -> bool {
    let r = r.inflate(tol);
    if r.contains(a) || r.contains(b) {
        return true;
    }
    let c = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)];
    (0..4).any(|i| segment_distance(a, b, c[i], c[(i + 1) % 4]) == 0.0)
}

fn sheet_geo(item: &sch::Item, value: Option<&str>) -> Geo {
    let at = |q: Point, d: Coord| Geo::Boxed(Rect::new(q, q).inflate(d));
    let path = item.kind.path().map(|points| Geo::Path(points, 0));
    match &item.kind {
        sch::Kind::Component(c) => Geo::Boxed(coppercraft_model::sch::component_box(c)),
        sch::Kind::HarnessConnector(c) => Geo::Boxed(Rect::new(c.at, c.at + pt(c.size.x, -c.size.y))),
        sch::Kind::NetLabel(l) => Geo::Boxed(l.rect()),
        sch::Kind::PowerPort(p) => Geo::Boxed(Rect::new(p.at, Point::polar(p.at, 5_080_000, p.angle)).inflate(2_540_000)),
        sch::Kind::Junction { at: q } | sch::Kind::NoErc { at: q, .. } => at(*q, 1_270_000),
        sch::Kind::Port(p) => Geo::Boxed(Rect::new(p.at - pt(0, p.height / 2), p.at + pt(p.width, p.height / 2))),
        sch::Kind::SheetSymbol(s) => Geo::Boxed(Rect::new(s.at, s.at + pt(s.size.x, -s.size.y))),
        sch::Kind::Text(t) => Geo::Boxed(sch::label_rect_font(&t.font, &t.place())),
        sch::Kind::Shape(sh) => path.unwrap_or_else(|| Geo::Boxed(sh.bbox())),
        sch::Kind::Wire { .. } | sch::Kind::Bus { .. } | sch::Kind::SignalHarness { .. } | sch::Kind::BusEntry { .. } => path.unwrap_or_else(|| Geo::Path(vec![], 0)),
        sch::Kind::TextFrame(f) => Geo::Boxed({
            let (lo, hi) = f.shown_box();
            Rect::new(lo, hi)
        }),
        sch::Kind::Image(sch::Image { a, b, .. }) | sch::Kind::CompileMask { a, b } => Geo::Boxed(Rect::new(*a, *b)),
        sch::Kind::Blanket(b) => Geo::Boxed(sch_look::blanket_box(b, value)),
        sch::Kind::ParameterSet(p) => Geo::Boxed(sch_look::parameter_set_box_with(p, value)),
    }
}

/// Every object of the document with what it covers, bottom to top: the arrays of a panel lie
/// under everything of its own.
fn geos(s: &Session, doc: Doc) -> Vec<(Sel, Geo)> {
    match doc {
        Doc::Sheet(sheet) => {
            let Some(sh) = s.project.sheets.get(sheet) else { return vec![] };
            let marks = sh.items.iter().any(|i| matches!(&i.kind, sch::Kind::ParameterSet(p) if p.is_diff_pair()) || matches!(&i.kind, sch::Kind::Blanket(b) if b.is_diff_pair()));
            let values = if marks {
                let netlist = coppercraft_connect::netlist(&s.project);
                coppercraft_connect::directives::diff_pair_values(&s.project, &netlist, sheet)
            } else {
                Default::default()
            };
            sh.items.iter().map(|i| (Sel::Sheet { sheet, id: i.id.0 }, sheet_geo(i, values.get(&i.id.0).map(String::as_str)))).collect()
        }
        Doc::Board(board) => {
            let Some(b) = s.project.boards.get(board) else { return vec![] };
            let array = |a: &pcb::EmbeddedBoard| (Sel::Board { board, id: a.id.0 }, Geo::Boards(coppercraft_model::panel::outlines(&s.project, a)));
            let mut out: Vec<(Sel, Geo)> = b.arrays.iter().map(array).filter(|(_, g)| matches!(g, Geo::Boards(rs) if !rs.is_empty())).collect();
            for c in &b.components {
                let sel = Sel::Board { board, id: c.id.0 };
                let rings = coppercraft_model::outline::component_rings(c, 0);
                if !rings.is_empty() {
                    out.push((sel, Geo::Rings(rings)));
                } else if let Some(r) = extent(s, sel) {
                    out.push((sel, Geo::Boxed(r)));
                }
            }
            for i in &b.items {
                let sel = Sel::Board { board, id: i.id.0 };
                match &i.kind {
                    pcb::Kind::Track { a, b, width, .. } => out.push((sel, Geo::Path(vec![*a, *b], width / 2))),
                    pcb::Kind::Pour(p) => out.push((sel, Geo::Area(p.outline.clone()))),
                    pcb::Kind::Region { polygon, .. } => out.push((sel, Geo::Area(polygon.outline.clone()))),
                    k @ (pcb::Kind::Pad(_) | pcb::Kind::Arc { .. } | pcb::Kind::Via(_)) => out.push((sel, Geo::Rings(coppercraft_model::outline::item_rings(k, 0).unwrap_or_default()))),
                    _ => {
                        if let Some(r) = extent(s, sel) {
                            out.push((sel, Geo::Boxed(r)));
                        }
                    }
                }
            }
            out
        }
    }
}

#[derive(Deserialize)]
struct A {
    sheet: Option<usize>,
    board: Option<usize>,
    /// Corners of the rectangle, or the two ends of the line.
    a: Option<P>,
    b: Option<P>,
    /// A point to pick the object under (toggle, connection).
    at: Option<P>,
    item: Option<Sel>,
    /// Corners of a lasso.
    points: Option<Vec<P>>,
    tolerance: Option<Len>,
    #[serde(default)]
    replace: bool,
}

fn document(s: &Session, a: &A) -> Result<Doc> {
    match (a.sheet, a.board) {
        (Some(_), Some(_)) => Err(Error::Refused("give `sheet` or `board`, not both".into())),
        (Some(i), None) if i < s.project.sheets.len() => Ok(Doc::Sheet(i)),
        (Some(i), None) => Err(Error::Refused(format!("no sheet {i}"))),
        (None, Some(i)) if i < s.project.boards.len() => Ok(Doc::Board(i)),
        (None, Some(i)) => Err(Error::Refused(format!("no board {i}"))),
        (None, None) => match a.item.or_else(|| s.selection.first().copied()) {
            Some(Sel::Sheet { sheet, .. }) => Ok(Doc::Sheet(sheet)),
            Some(Sel::Board { board, .. } | Sel::Part { board, .. }) => Ok(Doc::Board(board)),
            None if !s.project.sheets.is_empty() => Ok(Doc::Sheet(0)),
            None if !s.project.boards.is_empty() => Ok(Doc::Board(0)),
            None => Err(Error::Refused("there is no sheet or board".into())),
        },
    }
}

fn corners(id: &str, a: &A) -> Result<(Point, Point)> {
    match (a.a, a.b) {
        (Some(p), Some(q)) => Ok((p.pt(), q.pt())),
        _ => Err(Error::Refused(format!("{id}: give the two corners `a` and `b`"))),
    }
}

/// The object a toggle or connection means: `item`, else the one under `at`, else the selected one.
fn picked(s: &Session, id: &str, a: &A, doc: Doc, geos: &[(Sel, Geo)]) -> Result<Sel> {
    if let Some(sel) = a.item {
        return Ok(sel);
    }
    if let Some(q) = a.at {
        let (q, tol) = (q.pt(), a.tolerance.map_or(500_000, |t| t.0));
        // Small things before wires before directives before bodies; the topmost of equals.
        let rank = |i: usize| {
            let kind = match (doc, geos[i].0) {
                (Doc::Sheet(si), Sel::Sheet { sheet, id }) if si == sheet => s.project.sheets.get(si).and_then(|sh| sh.items.iter().find(|i| i.id.0 == id)).map(|i| &i.kind),
                _ => None,
            };
            match (doc, &geos[i].1) {
                (Doc::Sheet(_), _) if matches!(kind, Some(sch::Kind::ParameterSet(_))) => 2,
                (Doc::Sheet(_), g) if g.is_path() => 1,
                (Doc::Sheet(_), Geo::Boxed(r)) if r.width().max(r.height()) < 6_000_000 && !matches!(kind, Some(sch::Kind::Component(_) | sch::Kind::Blanket(_))) => 0,
                (Doc::Sheet(_), _) => 3,
                (_, Geo::Boards(_)) => 4,
                (_, Geo::Area(_)) => 3,
                _ => 2,
            }
        };
        return (0..geos.len()).rev().filter(|&i| geos[i].1.near(q, tol)).min_by_key(|&i| rank(i)).map(|i| geos[i].0).ok_or_else(|| Error::Refused(format!("{id}: nothing at that point")));
    }
    match s.selection.as_slice() {
        [one] => Ok(*one),
        _ => Err(Error::Refused(format!("{id}: give `item` or the point `at`, or select exactly one object"))),
    }
}

/// The object `item` names, else the one under the point `at` on `sheet` or `board` (Edit > Change,
/// Bring To Front Of): the same pick as Toggle Selection.
pub(super) fn object_at(s: &Session, id: &str, v: &Value) -> Result<Sel> {
    // `A` has more than the pick takes, so the names are checked against these first.
    #[derive(Deserialize)]
    #[serde(expecting = "an object")]
    struct Pick { #[serde(rename = "sheet")] _s: Option<Value>, #[serde(rename = "board")] _b: Option<Value>, #[serde(rename = "at")] _a: Option<Value>, #[serde(rename = "item")] _i: Option<Value>, #[serde(rename = "tolerance")] _t: Option<Value> }
    params::<Pick>(id, v.clone())?;
    let mut p = serde_json::Map::new();
    for k in ["sheet", "board", "at", "item", "tolerance"] {
        if let Some(x) = v.get(k) {
            p.insert(k.into(), x.clone());
        }
    }
    let a: A = params(id, Value::Object(p))?;
    if a.item.is_none() && a.at.is_none() {
        return Err(Error::Refused(format!("{id}: give the point `at` (and its `sheet` or `board`) or the `item`")));
    }
    let doc = document(s, &a)?;
    picked(s, id, &a, doc, &geos(s, doc))
}

/// The wires of the physical connection holding `seed`, and what sits on them.
fn connection(s: &Session, sheet: usize, seed: u64) -> Result<Vec<Sel>> {
    let sh = s.project.sheets.get(sheet).map(|x| &**x).ok_or_else(|| Error::Refused(format!("no sheet {sheet}")))?;
    let start = sh.items.iter().find(|i| i.id == Id(seed)).ok_or_else(|| Error::Refused(format!("no item {seed}")))?;
    let class = |k: &sch::Kind| match k {
        sch::Kind::Wire { .. } => Some(0),
        sch::Kind::Bus { .. } => Some(1),
        sch::Kind::SignalHarness { .. } => Some(2),
        _ => None,
    };
    let path = |k: &sch::Kind| match k {
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => points.clone(),
        _ => vec![],
    };
    let on = |pts: &[Point], q: Point| pts.windows(2).any(|w| coppercraft_model::geom::distance_to_segment(q, w[0], w[1]) <= 1.0);
    let ends = |pts: &[Point]| [pts.first().copied(), pts.last().copied()].into_iter().flatten();
    let junctions: Vec<Point> = sh.items.iter().filter_map(|i| if let sch::Kind::Junction { at } = &i.kind { Some(*at) } else { None }).collect();
    // The seed is a wire, or a part that sits on one by a point of its own.
    let point_of = |k: &sch::Kind| match k {
        sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => Some(*at),
        sch::Kind::NetLabel(l) => Some(l.at),
        sch::Kind::PowerPort(p) => Some(p.at),
        sch::Kind::BusEntry { a, .. } => Some(*a),
        _ => None,
    };
    let mut wires: Vec<usize> = vec![];
    let idx = |id: Id| sh.items.iter().position(|i| i.id == id);
    if class(&start.kind).is_some() {
        wires.extend(idx(start.id));
    } else if let Some(q) = point_of(&start.kind) {
        for (n, i) in sh.items.iter().enumerate() {
            if class(&i.kind).is_some() && on(&path(&i.kind), q) {
                wires.push(n);
            }
        }
    }
    if wires.is_empty() {
        return Err(Error::Refused("edit.select.connection: pick a wire, bus, or a junction or label on one".into()));
    }
    // Grow over wires of the same kind that join: end on end, end on the side of another, on a
    // shared corner, or at a junction.
    let mut k = 0;
    while k < wires.len() {
        let (cl, pts) = (class(&sh.items[wires[k]].kind), path(&sh.items[wires[k]].kind));
        for (n, i) in sh.items.iter().enumerate() {
            if wires.contains(&n) || class(&i.kind) != cl {
                continue;
            }
            let other = path(&i.kind);
            let touch = ends(&pts).any(|q| on(&other, q))
                || ends(&other).any(|q| on(&pts, q))
                || pts.iter().any(|p| other.iter().any(|q| p.distance(*q) <= 1.0))
                || junctions.iter().any(|&j| on(&pts, j) && on(&other, j));
            if touch {
                wires.push(n);
            }
        }
        k += 1;
    }
    let mut out: Vec<Sel> = wires.iter().map(|&n| Sel::Sheet { sheet, id: sh.items[n].id.0 }).collect();
    // Junctions, labels, power ports and bus entries on those wires belong to the connection.
    for i in &sh.items {
        if let Some(q) = point_of(&i.kind)
            && wires.iter().any(|&n| on(&path(&sh.items[n].kind), q))
        {
            out.push(Sel::Sheet { sheet, id: i.id.0 });
        }
    }
    Ok(out)
}

/// Lasso Select on a schematic sheet (edit.select.lasso_select with `sheet`).
pub(super) fn lasso(s: &mut Session, v: Value) -> Result<Value> {
    run(s, v, "edit.select.lasso_select", How::Lasso, true)
}

/// Apply the matched objects to the selection and return the command's result.
pub(super) fn apply_selection(s: &mut Session, replace: bool, toggle: bool, add: bool, hit: &[Sel]) -> Value {
    if replace {
        s.selection.clear();
    }
    let before = s.selection.len();
    if toggle {
        for sel in hit {
            let group = super::convert::group_of(s, *sel);
            if s.selection.contains(sel) {
                s.selection.retain(|x| !group.contains(x));
            } else {
                for x in group {
                    if !s.selection.contains(&x) {
                        s.selection.push(x);
                    }
                }
            }
        }
    } else if add {
        for sel in hit {
            if !s.selection.contains(sel) {
                s.selection.push(*sel);
            }
        }
    } else {
        s.selection.retain(|x| !hit.contains(x));
    }
    let matched = hit.len();
    json!({"matched": matched, "selected": s.selection.len(), "changed": s.selection.len().abs_diff(before), "items": hit})
}

fn run(s: &mut Session, v: Value, id: &str, how: How, add: bool) -> Result<Value> {
    let a: A = params(id, v)?;
    let doc = document(s, &a)?;
    let g = geos(s, doc);
    let hit: Vec<Sel> = match how {
        How::Inside | How::Outside | How::TouchingRect => {
            let (p, q) = corners(id, &a)?;
            let r = Rect::new(p, q);
            g.iter().filter(|(_, geo)| match how {
                How::Inside => geo.inside(r),
                How::Outside => !geo.touches_rect(r),
                _ => geo.touches_rect(r),
            }).map(|(sel, _)| *sel).collect()
        }
        How::TouchingLine => {
            let (p, q) = corners(id, &a)?;
            g.iter().filter(|(_, geo)| geo.touches_segment(p, q)).map(|(sel, _)| *sel).collect()
        }
        How::Toggle => vec![picked(s, id, &a, doc, &g)?],
        How::Lasso => {
            let ring: Vec<Point> = a.points.as_deref().unwrap_or_default().iter().map(|p| p.pt()).collect();
            if ring.len() < 3 {
                return Err(Error::Refused(format!("{id}: give `points`, at least three corners of the lasso")));
            }
            g.iter().filter(|(_, geo)| geo.points().iter().all(|&q| coppercraft_model::geom::ring_contains(&ring, q))).map(|(sel, _)| *sel).collect()
        }
        How::Connection => match (doc, picked(s, id, &a, doc, &g)?) {
            (Doc::Sheet(_), Sel::Sheet { sheet, id: seed }) => connection(s, sheet, seed)?,
            _ => return Err(Error::Refused(format!("{id}: connections are selected on a schematic sheet (see pcb.select_connected for copper)"))),
        },
    };
    Ok(apply_selection(s, a.replace, how == How::Toggle, add, &hit))
}

cmd!(SEL_INSIDE, "edit.select.inside_area", "Select Inside Area", "Add to the selection the objects of `sheet` (or `board`) wholly inside the rectangle with corners `a` and `b`. `replace: true` clears the selection first.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "2500mil"]}),
    run: |s, v| run(s, v, "edit.select.inside_area", How::Inside, true));
cmd!(SEL_OUTSIDE, "edit.select.outside_area", "Select Outside Area", "Add to the selection the objects of `sheet` (or `board`) wholly outside the rectangle with corners `a` and `b`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "2500mil"]}),
    run: |s, v| run(s, v, "edit.select.outside_area", How::Outside, true));
cmd!(SEL_TOUCHING_RECT, "edit.select.touching_rectangle", "Select Touching Rectangle", "Add to the selection the objects of `sheet` (or `board`) inside or crossing the rectangle with corners `a` and `b`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "2500mil"]}),
    run: |s, v| run(s, v, "edit.select.touching_rectangle", How::TouchingRect, true));
cmd!(SEL_TOUCHING_LINE, "edit.select.touching_line", "Select Touching Line", "Add to the selection the objects of `sheet` (or `board`) that the line from `a` to `b` crosses or touches.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "500mil"]}),
    run: |s, v| run(s, v, "edit.select.touching_line", How::TouchingLine, true));
cmd!(SEL_CONNECTION, "edit.select.connection", "Select Connection", "Add to the selection the whole physical connection of a wire (or bus, or harness): the wires that touch it end to end or side on, or cross at a junction, and the junctions, net labels, power ports and bus entries on them. Name the wire with `item`, or a point `at` on it, or select it first.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "at": ["1500mil", "1000mil"]}),
    run: |s, v| run(s, v, "edit.select.connection", How::Connection, true));
cmd!(SEL_TOGGLE, "edit.select.toggle_selection", "Toggle Selection", "Flip whether one object is selected: `item`, or the object under the point `at`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "at": ["1500mil", "1000mil"]}),
    run: |s, v| run(s, v, "edit.select.toggle_selection", How::Toggle, true));

cmd!(DESEL_INSIDE, "edit.deselect.inside_area", "Deselect Inside Area", "Take out of the selection the objects wholly inside the rectangle with corners `a` and `b`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "2500mil"]}),
    run: |s, v| run(s, v, "edit.deselect.inside_area", How::Inside, false));
cmd!(DESEL_OUTSIDE, "edit.deselect.outside_area", "Deselect Outside Area", "Take out of the selection the objects wholly outside the rectangle with corners `a` and `b`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "2500mil"]}),
    run: |s, v| run(s, v, "edit.deselect.outside_area", How::Outside, false));
cmd!(DESEL_TOUCHING_RECT, "edit.deselect.touching_rectangle", "Deselect Touching Rectangle", "Take out of the selection the objects inside or crossing the rectangle with corners `a` and `b`.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "2500mil"]}),
    run: |s, v| run(s, v, "edit.deselect.touching_rectangle", How::TouchingRect, false));
cmd!(DESEL_TOUCHING_LINE, "edit.deselect.touching_line", "Deselect Touching Line", "Take out of the selection the objects the line from `a` to `b` crosses or touches.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "a": ["500mil", "500mil"], "b": ["2500mil", "500mil"]}),
    run: |s, v| run(s, v, "edit.deselect.touching_line", How::TouchingLine, false));
cmd!(DESEL_TOGGLE, "edit.deselect.toggle_selection", "Deselect Toggle Selection", "Flip whether one object is selected: `item`, or the object under the point `at` (the same as edit.select.toggle_selection).", edits: false, effect: Selects,
    example: json!({"sheet": 0, "at": ["1500mil", "1000mil"]}),
    run: |s, v| run(s, v, "edit.deselect.toggle_selection", How::Toggle, false));

#[cfg(test)]
mod tests {
    use crate::{Sel, Session};
    use serde_json::json;

    fn wire(s: &mut Session, points: serde_json::Value) -> u64 {
        s.run("sch.place.wire", json!({"sheet": 0, "points": points})).unwrap()["id"].as_u64().unwrap()
    }

    #[test]
    fn connection_does_not_join_wires_that_cross_without_a_junction() {
        let mut s = crate::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let across = wire(&mut s, json!([["1000mil", "1000mil"], ["3000mil", "1000mil"]]));
        let down = wire(&mut s, json!([["2000mil", "0mil"], ["2000mil", "2000mil"]]));
        let r = s.run("edit.select.connection", json!({"sheet": 0, "at": ["1500mil", "1000mil"]})).unwrap();
        assert_eq!(s.selection, vec![Sel::Sheet { sheet: 0, id: across }], "{r}");
        assert!(!s.selection.contains(&Sel::Sheet { sheet: 0, id: down }));
        // A junction at the crossing joins them.
        s.run("sch.place.manual_junction", json!({"sheet": 0, "at": ["2000mil", "1000mil"]})).unwrap();
        let r = s.run("edit.select.connection", json!({"sheet": 0, "at": ["1500mil", "1000mil"], "replace": true})).unwrap();
        assert!(s.selection.contains(&Sel::Sheet { sheet: 0, id: across }), "{r}");
        assert!(s.selection.contains(&Sel::Sheet { sheet: 0, id: down }), "{r}");
    }
}
