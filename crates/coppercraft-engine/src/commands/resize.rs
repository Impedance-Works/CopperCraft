//! Dragging the edges and corners of a box on a sheet, as Altium's selection handles do. Entries
//! stay where they are on edges that hold still, and take their wires along on edges that move.
//! A port resizes by its two ends, which change its width.

use super::follow::{Held, line};
use super::turn::area;
use super::{Len, P, sheet_mut};
use crate::{Command, Error, Result, Sel, Session, params};
use coppercraft_connect::{entry_point, harness, port_ends};
use coppercraft_model::geom::{Coord, Point, Rect, distance_to_segment, pt};
use coppercraft_model::sch::{self, Kind, Shape, Side};
use coppercraft_model::Id;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_RESIZE]
}

/// The edge or corner of a box that is dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    #[default]
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl Handle {
    /// Every handle with the name `sch.resize` knows it by.
    pub const ALL: [(Handle, &'static str); 8] = [
        (Handle::TopLeft, "top_left"), (Handle::Top, "top"), (Handle::TopRight, "top_right"), (Handle::Right, "right"),
        (Handle::BottomRight, "bottom_right"), (Handle::Bottom, "bottom"), (Handle::BottomLeft, "bottom_left"), (Handle::Left, "left"),
    ];

    /// The upright and the level edge it moves.
    fn edges(self) -> (Option<Side>, Option<Side>) {
        match self {
            Handle::TopLeft => (Some(Side::Left), Some(Side::Top)),
            Handle::Top => (None, Some(Side::Top)),
            Handle::TopRight => (Some(Side::Right), Some(Side::Top)),
            Handle::Right => (Some(Side::Right), None),
            Handle::BottomRight => (Some(Side::Right), Some(Side::Bottom)),
            Handle::Bottom => (None, Some(Side::Bottom)),
            Handle::BottomLeft => (Some(Side::Left), Some(Side::Bottom)),
            Handle::Left => (Some(Side::Left), None),
        }
    }

    /// Where it sits on the box `r`.
    pub fn at(self, r: Rect) -> Point {
        let (x, y) = self.edges();
        pt(x.map_or(r.centre().x, |s| edge(r, s)), y.map_or(r.centre().y, |s| edge(r, s)))
    }

    /// Whether it moves an upright edge, and whether it moves a level one.
    pub fn axes(self) -> (bool, bool) {
        let (x, y) = self.edges();
        (x.is_some(), y.is_some())
    }
}

/// How far across or up the edge `side` of `r` is.
fn edge(r: Rect, side: Side) -> Coord {
    match side {
        Side::Left => r.min.x,
        Side::Right => r.max.x,
        Side::Bottom => r.min.y,
        Side::Top => r.max.y,
    }
}

fn edge_mut(r: &mut Rect, side: Side) -> &mut Coord {
    match side {
        Side::Left => &mut r.min.x,
        Side::Right => &mut r.max.x,
        Side::Bottom => &mut r.min.y,
        Side::Top => &mut r.max.y,
    }
}

fn upright(side: Side) -> bool {
    matches!(side, Side::Left | Side::Right)
}

/// The box of an object that is resized by its edges and corners; None for anything else.
pub fn frame(kind: &Kind) -> Option<Rect> {
    Some(match kind {
        Kind::SheetSymbol(x) => area(x.at, x.size),
        Kind::HarnessConnector(c) => area(c.at, c.size),
        Kind::Port(p) => sch::port_box(p),
        Kind::Shape(Shape::Rect { a, b, .. } | Shape::RoundRect { a, b, .. }) | Kind::TextFrame(sch::TextFrame { a, b, .. }) | Kind::Image(sch::Image { a, b, .. }) | Kind::CompileMask { a, b } => Rect::new(*a, *b),
        Kind::Shape(Shape::Ellipse { centre, radius, .. }) => Rect::new(*centre - *radius, *centre + *radius),
        Kind::Blanket(b) if b.points.len() > 1 => b.bbox(),
        _ => return None,
    })
}

/// What sits on the edges of a sheet symbol, harness connector or port: its point, edge and name.
pub fn edge_points(kind: &Kind) -> Vec<(Point, Side, &str)> {
    match kind {
        Kind::SheetSymbol(x) => x.entries.iter().map(|e| (entry_point(x, e), e.side, e.name.as_str())).collect(),
        Kind::HarnessConnector(c) => c.entries.iter().map(|e| (harness::entry_point(c, e), harness::entry_side(c), e.name.as_str())).chain([(harness::exit_point(c), c.side, "the harness")]).collect(),
        Kind::Port(p) => port_ends(p).into_iter().zip(if p.vertical { [Side::Bottom, Side::Top] } else { [Side::Left, Side::Right] }).map(|(q, side)| (q, side, p.name.as_str())).collect(),
        _ => vec![],
    }
}

/// Fit an object into `to` from its box `from`. Entries keep their place on edges that hold still.
fn fit(kind: &mut Kind, from: Rect, to: Rect) {
    let scale = |v: Coord, (a, b): (Coord, Coord), (c, d): (Coord, Coord)| if a == b { c } else { c + ((v - a) as i128 * (d - c) as i128 / (b - a) as i128) as Coord };
    let map = |p: &mut Point| *p = pt(scale(p.x, (from.min.x, from.max.x), (to.min.x, to.max.x)), scale(p.y, (from.min.y, from.max.y), (to.min.y, to.max.y)));
    let (at, size) = (pt(to.min.x, to.max.y), to.max - to.min);
    let shift = |side: Side| if upright(side) { to.max.y - from.max.y } else { from.min.x - to.min.x };
    match kind {
        Kind::SheetSymbol(x) => {
            (x.at, x.size) = (at, size);
            x.entries.iter_mut().for_each(|e| e.offset += shift(e.side));
        }
        Kind::HarnessConnector(c) => {
            let by = shift(harness::entry_side(c));
            c.entries.iter_mut().for_each(|e| e.offset += by);
            (c.at, c.size, c.exit) = (at, size, c.exit.map(|e| e + shift(c.side)));
        }
        Kind::Port(p) => {
            let mut ends = port_ends(p);
            ends.iter_mut().for_each(map);
            (p.at, p.width) = (ends[0], if p.vertical { ends[1].y - ends[0].y } else { ends[1].x - ends[0].x });
        }
        Kind::Shape(Shape::RoundRect { a, b, radius, .. }) => {
            [a, b].into_iter().for_each(map);
            *radius = pt(radius.x.min(size.x / 2), radius.y.min(size.y / 2));
        }
        Kind::Shape(Shape::Rect { a, b, .. }) | Kind::TextFrame(sch::TextFrame { a, b, .. }) | Kind::Image(sch::Image { a, b, .. }) | Kind::CompileMask { a, b } => [a, b].into_iter().for_each(map),
        Kind::Shape(Shape::Ellipse { centre, radius, .. }) => (*centre, *radius) = (to.centre(), pt(size.x / 2, size.y / 2)),
        Kind::Blanket(b) => b.points.iter_mut().chain(b.tag.as_mut().map(|t| &mut t.0)).for_each(map),
        _ => {}
    }
}

/// The room an entry keeps to the corners of its symbol, so entries on two edges never meet.
const CLEAR: Coord = 2_540_000;

/// The smallest an edge is dragged to: one grid step for what carries entries, else 10 mil.
fn smallest(kind: &Kind) -> Coord {
    if matches!(kind, Kind::SheetSymbol(_) | Kind::HarnessConnector(_)) { CLEAR } else { 254_000 }
}

/// A port resizes by its two ends only: left and right, or bottom and top when it is vertical.
fn check_port_handle(kind: &Kind, handle: Handle) -> Result<()> {
    let Kind::Port(p) = kind else { return Ok(()) };
    let ok = if p.vertical { matches!(handle, Handle::Bottom | Handle::Top) } else { matches!(handle, Handle::Left | Handle::Right) };
    if ok {
        return Ok(());
    }
    let (direction, ends) = if p.vertical { ("vertical", "bottom or top") } else { ("horizontal", "left or right") };
    Err(Error::Refused(format!("a {direction} port has two ends: use handle {ends}")))
}

/// Whether a line or port ends at `p` or a line runs through it.
fn joined(sheet: &sch::Sheet, p: Point) -> bool {
    sheet.items.iter().any(|i| match &i.kind {
        Kind::Port(q) => port_ends(q).contains(&p),
        k => line(k).is_some_and(|l| l.windows(2).any(|w| distance_to_segment(p, w[0], w[1]) < 1.0)),
    })
}

/// The nets with their pins, to see that a change left them alone.
fn nets(s: &Session) -> Vec<(String, Vec<(String, String)>)> {
    let mut out: Vec<_> = coppercraft_connect::netlist(&s.project).nets.into_iter().filter(|n| !n.pins.is_empty()).map(|n| {
        let mut pins: Vec<_> = n.pins.into_iter().map(|p| (p.designator, p.pin)).collect();
        pins.sort();
        (n.name, pins)
    }).collect();
    out.sort();
    out
}

struct Resize {
    sheet: usize,
    id: u64,
    /// What stopped an edge short of where it was sent.
    stop: Option<String>,
    lines: usize,
    added: usize,
    marks: usize,
}

impl Resize {
    fn kind<'a>(&self, s: &'a Session) -> Result<&'a Kind> {
        let sheet = s.project.sheets.get(self.sheet).ok_or_else(|| Error::Refused(format!("no sheet {}", self.sheet)))?;
        sheet.items.iter().find(|i| i.id.0 == self.id).map(|i| &i.kind).ok_or_else(|| Error::Refused(format!("no object #{} on sheet {} (inspect the sheet for ids)", self.id, self.sheet)))
    }

    fn frame(&self, s: &Session) -> Result<Rect> {
        let kind = self.kind(s)?;
        frame(kind).ok_or_else(|| Error::Refused(format!("a {} has no edges to drag: resize sheet symbols, harness connectors, ports, rectangles, ellipses, text frames, notes, images, compile masks and blankets (sch.wire.vertex moves the corners of a wire, bus or harness)", kind.title().to_lowercase())))
    }

    fn edit(&self, s: &mut Session, change: impl FnOnce(&mut Kind)) -> Result<()> {
        if let Some(i) = sheet_mut(s, self.sheet)?.items.iter_mut().find(|i| i.id == Id(self.id)) {
            change(&mut i.kind);
        }
        Ok(())
    }

    /// A harness in the middle of an edge that changes length keeps the exit where it is.
    fn pin_exit(&self, s: &mut Session, moved: Side) -> Result<()> {
        let Kind::HarnessConnector(c) = self.kind(s)? else { return Ok(()) };
        let p = harness::exit_point(c);
        if c.exit.is_none() && upright(c.side) != upright(moved) && joined(&s.project.sheets[self.sheet], p) {
            let offset = if upright(c.side) { c.at.y - p.y } else { p.x - c.at.x };
            self.edit(s, |k| if let Kind::HarnessConnector(c) = k { c.exit = Some(offset) })?;
        }
        Ok(())
    }

    /// Where the edge `side` ends up when it is sent to `want`: no nearer the opposite edge than
    /// a grid step past the outermost entry between them.
    fn limit(&mut self, s: &Session, side: Side, want: Coord) -> Result<Coord> {
        let (kind, r) = (self.kind(s)?, self.frame(s)?);
        let least = smallest(kind);
        let (now, least) = (edge(r, side), if upright(side) { least.min(r.max.x - r.min.x) } else { least.min(r.max.y - r.min.y) });
        let free = matches!(kind, Kind::HarnessConnector(c) if c.exit.is_none());
        let on = edge_points(kind).into_iter().filter(|(_, at, name)| upright(*at) != upright(side) && !(free && *name == "the harness"));
        let at = on.map(|(p, _, name)| (if upright(side) { p.x } else { p.y }, name));
        // Work outwards as if the edge were the right or top one.
        let out = if matches!(side, Side::Right | Side::Top) { 1 } else { -1 };
        let far = out * edge(r, match side { Side::Left => Side::Right, Side::Right => Side::Left, Side::Top => Side::Bottom, Side::Bottom => Side::Top });
        let (stop, name) = [(far + least, None)].into_iter().chain(at.map(|(p, name)| (out * p + CLEAR, Some(name)))).max_by_key(|p| p.0).unwrap_or((far, None));
        // An entry already nearer than that, or outside its symbol, does not push the edge out.
        let stop = stop.min(out * now);
        if out * want >= stop {
            return Ok(want);
        }
        self.stop = Some(name.map_or_else(|| "its least size".to_string(), str::to_string));
        Ok(out * stop)
    }

    /// Move the edge `side` to `want`, with what is on it.
    fn step(&mut self, s: &mut Session, side: Side, want: Coord) -> Result<()> {
        let from = self.frame(s)?;
        if want == edge(from, side) {
            return Ok(());
        }
        self.pin_exit(s, side)?;
        let to = self.limit(s, side, want)?;
        let off = to - edge(from, side);
        let by = if upright(side) { pt(off, 0) } else { pt(0, off) };
        let mut held = Held { items: vec![Sel::Sheet { sheet: self.sheet, id: self.id }], ..Default::default() };
        held.ends = edge_points(self.kind(s)?).into_iter().filter(|e| e.1 == side).map(|e| (self.sheet, e.0)).collect();
        held.trunks = held.ends.clone();
        let f = |p: Point| p + by;
        let links = held.links(s, &f);
        let on = |s: &Session, p: Point| joined(&s.project.sheets[self.sheet], p);
        let wired: Vec<(Point, String)> = edge_points(self.kind(s)?).into_iter().filter(|e| e.1 == side && on(s, e.0)).map(|e| (f(e.0), e.2.to_string())).collect();
        let mut now = from;
        *edge_mut(&mut now, side) = to;
        self.edit(s, |k| fit(k, from, now))?;
        let (lines, marks) = held.follow(s, &links, &f, 0.0)?;
        // A wire that runs on past an entry does not follow it.
        if let Some((_, name)) = wired.iter().find(|w| !on(s, w.0)) {
            return Err(Error::Refused(format!("{name} would come off the wire that runs past it: end that wire at {name} first, or drag another edge")));
        }
        (self.lines, self.added, self.marks) = (self.lines + lines, self.added + links.len(), self.marks + marks);
        Ok(())
    }

    /// Move the edges of `handle` to those of `to`, refusing a change to any net.
    fn run(&mut self, s: &mut Session, handle: Handle, to: Rect) -> Result<()> {
        check_port_handle(self.kind(s)?, handle)?;
        let before = (!edge_points(self.kind(s)?).is_empty()).then(|| nets(s));
        let (x, y) = handle.edges();
        for side in [x, y].into_iter().flatten() {
            self.step(s, side, edge(to, side))?;
        }
        let Some(before) = before else { return Ok(()) };
        let after = nets(s);
        let Some((name, pins)) = before.iter().find(|n| !after.contains(n)) else { return Ok(()) };
        let pins: Vec<String> = pins.iter().take(4).map(|(d, p)| format!("{d}.{p}")).collect();
        Err(Error::Refused(format!("at that size net {name} ({}) would lose or gain connections: a wire on the dragged edge would come off or meet another one. Stop at another size, or move that wire first", pins.join(", "))))
    }

    fn result(&self, s: &Session) -> Result<Value> {
        let r = self.frame(s)?;
        let size = r.max - r.min;
        let mut out = json!({"id": self.id, "at": [r.min.x, r.max.y], "size": [size.x, size.y], "wires_stretched": self.lines, "wires_added": self.added, "followed": self.marks});
        if let Some(stop) = &self.stop {
            out["stopped_at"] = json!(stop);
        }
        Ok(out)
    }
}

/// Give a sheet symbol, harness connector or other box a width, a height or both, moving the
/// edges of `handle`. Too small a size is refused with the smallest one.
pub(super) fn to_size(s: &mut Session, (sheet, id): (usize, u64), handle: Handle, (w, h): (Option<Coord>, Option<Coord>)) -> Result<Value> {
    let mut job = Resize { sheet, id, stop: None, lines: 0, added: 0, marks: 0 };
    check_port_handle(job.kind(s)?, handle)?;
    let port = matches!(job.kind(s)?, Kind::Port(_));
    let mut to = job.frame(s)?;
    let (x, y) = handle.edges();
    for (size, side, what) in [(w, x, "width"), (h, y, "height")] {
        let Some(size) = size else { continue };
        let Some(side) = side else {
            if port { continue; }
            return Err(Error::Refused(format!("that edge does not change the {what}: use a corner `handle`, such as bottom_right")));
        };
        if size <= 0 {
            return Err(Error::Refused(format!("the {what} must be more than zero")));
        }
        match side {
            Side::Left => to.min.x = to.max.x - size,
            Side::Right => to.max.x = to.min.x + size,
            Side::Top => to.max.y = to.min.y + size,
            Side::Bottom => to.min.y = to.max.y - size,
        }
    }
    job.run(s, handle, to)?;
    if let Some(stop) = &job.stop {
        let r = job.frame(s)?;
        let least = r.max - r.min;
        return Err(Error::Refused(format!("too small: {stop} stops that edge, and the smallest it can be is {} x {} mil (move or remove what is there first)", least.x as f64 / 25_400.0, least.y as f64 / 25_400.0)));
    }
    job.result(s)
}

cmd!(SCH_RESIZE, "sch.resize", "Resize", "Resize the box `id` on `sheet` by an edge or corner, as dragging a handle of a selected one does: a sheet symbol, harness connector, port, rectangle, rounded rectangle, ellipse, text frame, note, image, compile mask or blanket. `handle` is left, right, top, bottom, top_left, top_right, bottom_left or bottom_right (the default); a port resizes only by its two ends: left or right when it is horizontal, bottom or top when it is vertical. Give `by` [x, y], how far that edge or corner goes, or `size` [width, height]. Moving a port's end changes its width, and moving its left or bottom end changes its start so the other end stays put. Entries keep their place on edges that hold still, and a sheet symbol or harness connector stops shrinking 100 mil past its outermost entry (`stopped_at` in the result). Entries on a dragged edge go with it, their wires, buses, harnesses and labels following; a size that would change a net is refused. A corner of an image that keeps its proportions keeps them.", edits: true,
    example: json!({"sheet": 0, "id": 12, "handle": "right", "by": ["500mil", 0]}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { #[serde(default)] sheet: usize, id: u64, #[serde(default)] handle: Handle, by: Option<P>, size: Option<(Len, Len)> }
        let a: A = params("sch.resize", v)?;
        let mut job = Resize { sheet: a.sheet, id: a.id, stop: None, lines: 0, added: 0, marks: 0 };
        let r = job.frame(s)?;
        let by = match (a.by, a.size) {
            (Some(by), None) => by.pt(),
            (None, Some((w, h))) => {
                let (x, y) = a.handle.axes();
                let now = r.max - r.min;
                // An edge changes one of the two; the other may be given as it is.
                let one = |v: Coord, moves: bool, now: Coord| (moves || v != now).then_some(v);
                return to_size(s, (a.sheet, a.id), a.handle, (one(w.0, x, now.x), one(h.0, y, now.y)));
            }
            _ => return Err(Error::Refused("say how far the edge or corner goes: `by` [x, y], or the new `size` [width, height]".into())),
        };
        let mut to = r;
        let (x, y) = a.handle.edges();
        for (side, d) in [(x, by.x), (y, by.y)] {
            if let Some(side) = side {
                *edge_mut(&mut to, side) += d;
            }
        }
        if let (Kind::Image(m), Some(x), Some(y)) = (job.kind(s)?, x, y)
            && m.keep_aspect
        {
            keep_shape(&mut to, r, x, y);
        }
        job.run(s, a.handle, to)?;
        job.result(s)
    });

/// Make `to` the shape of `r` again, the corner of the edges `x` and `y` having been dragged.
fn keep_shape(to: &mut Rect, r: Rect, x: Side, y: Side) {
    let (was, now) = (r.max - r.min, to.max - to.min);
    if was.x <= 0 || was.y <= 0 {
        return;
    }
    let least = 254_000.0 / was.x.min(was.y) as f64;
    let k = (now.x as f64 / was.x as f64).max(now.y as f64 / was.y as f64).max(least.min(1.0));
    let (w, h) = ((was.x as f64 * k).round() as Coord, (was.y as f64 * k).round() as Coord);
    if x == Side::Left { to.min.x = r.max.x - w } else { to.max.x = r.min.x + w }
    if y == Side::Top { to.max.y = r.min.y + h } else { to.min.y = r.max.y - h }
}
