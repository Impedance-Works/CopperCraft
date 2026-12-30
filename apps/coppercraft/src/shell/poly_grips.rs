//! The grips of the one selected pour, region, cutout or keepout: a square on each corner moves
//! that corner, a round one on each edge slides the edge. A drag draws the new outline over the
//! board as it is, and the release is one `pcb.polygon.vertex`. Nothing here repours.

use super::pointer::Action;
use super::tools::{PICK_PX, Tool};
use super::props::spaced;
use super::{Shell, board_props, lining, prop_rows as rows};
use crate::view::{self, Xf, on_board};
use coppercraft_engine::Sel;
use coppercraft_engine::commands::polygon_vertex::{corners_of, reshaped};
use coppercraft_engine::line_up::{Corner, Guide, Hold, Rule};
use coppercraft_engine::reshape::{Change, Reshaped, outward};
use coppercraft_model::geom::{Coord, Point, Rect, pt};
use coppercraft_model::{Id, Shared, pcb};
use egui::{Align2, Color32, FontId, Shape, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

/// Starts the drag label of a held grip.
const TAG: &str = "Q:";
pub(super) const LINE: Color32 = Color32::from_rgb(0x5B, 0xB8, 0xFF);
pub(super) const RIM: Color32 = Color32::from_rgb(0x00, 0x78, 0xD4);
const WORDS: Color32 = Color32::from_rgb(0xC9, 0xCC, 0xD4);
const LEVEL: Color32 = Color32::from_rgb(0xFF, 0x8F, 0xE0);
/// An edge shorter than this on screen has no round grip, and a corner between two edges shorter
/// than the second no square one: the short pieces of an arc would be nothing but grips.
pub(super) const EDGE_PX: f64 = 36.0;
const CORNER_PX: f64 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grip {
    Corner(usize),
    Edge(usize),
}

/// A line that shows what a grip lined up with, and what that is.
type Lined = (Guide, Option<&'static str>);

/// A new corner on an edge: where it starts, whether a click that goes nowhere still adds it, and
/// whether a press on a round grip slides the edge when dragged.
#[derive(Clone, Copy, Debug)]
struct Split {
    at: Point,
    click: bool,
    slide: bool,
}

/// A grip held down.
pub(super) struct Held {
    board: usize,
    id: u64,
    grip: Grip,
    start: Point,
    /// Where the pointer was last.
    now: Point,
    /// A new corner on an edge, instead of moving the held grip.
    split: Option<Split>,
    /// What it last did, and why that cannot be.
    asked: Option<Change>,
    refused: Option<String>,
    /// The last shape that worked, and what it lined up with.
    good: Option<(Change, Reshaped, Vec<Lined>)>,
    /// Let go: it shows until the design has it (`job_poll`).
    dropped: bool,
}

#[derive(Default)]
pub(super) struct State {
    pub held: Option<Held>,
    /// The pours whose shape a drag changed, and the edit that did, until they are up to date again.
    changed: Vec<(u64, u64)>,
}

/// The polygon with grips: its board, its id, its item.
type Polygon<'a> = (usize, &'a Shared<pcb::Board>, &'a pcb::Item);

fn edge(ring: &[Point], n: usize) -> (Point, Point) {
    (ring[n], ring[(n + 1) % ring.len()])
}

pub(super) fn middle((a, b): (Point, Point)) -> Point {
    pt((a.x + b.x) / 2, (a.y + b.y) / 2)
}

/// The point of segment `(a, b)` nearest `at`, and how far it is.
pub(super) fn nearest_on_segment(at: Point, (a, b): (Point, Point)) -> (Point, f64) {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if len2 == 0 {
        return (a, at.distance(a));
    }
    let t = ((at - a).dot(ab) as f64 / len2 as f64).clamp(0.0, 1.0);
    let q = a + pt((ab.x as f64 * t).round() as Coord, (ab.y as f64 * t).round() as Coord);
    (q, q.distance(at))
}

/// How many nanometres `px` screen pixels span at the tolerance `tol` the grips are given.
pub(super) fn px_len(px: f64, tol: Coord) -> f64 {
    px / f64::from(PICK_PX) * tol as f64
}

/// The edge of `ring` nearest `at` within `tol`, and the point on it nearest `at`.
fn nearest_on_ring(ring: &[Point], at: Point, tol: Coord) -> Option<(usize, Point)> {
    (0..ring.len())
        .filter_map(|i| {
            let (q, d) = nearest_on_segment(at, edge(ring, i));
            (d <= tol as f64).then_some((d, i, q))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, i, q)| (i, q))
}

/// The corner grip of `ring` at `at`, if one shows within `tol`.
fn corner_grip(ring: &[Point], at: Point, tol: Coord) -> Option<usize> {
    grips(ring, tol).into_iter().find_map(|(g, q)| match g {
        Grip::Corner(i) if q.distance(at) <= tol as f64 => Some(i),
        _ => None,
    })
}

/// The grips of `ring` that show when a click reaches `tol`, corners last so they are on top.
fn grips(ring: &[Point], tol: Coord) -> Vec<(Grip, Point)> {
    let n = ring.len();
    let long = |i: usize, px: f64| { let (a, b) = edge(ring, i); a.distance(b) >= px_len(px, tol) };
    let edges = (0..n).filter(|i| long(*i, EDGE_PX)).map(|i| (Grip::Edge(i), middle(edge(ring, i))));
    let corners = (0..n).filter(|i| long(*i, CORNER_PX) || long((i + n - 1) % n, CORNER_PX)).map(|i| (Grip::Corner(i), ring[i]));
    edges.chain(corners).collect()
}

fn along_axis(p: Point, x: bool) -> Coord {
    if x { p.x } else { p.y }
}

/// What the line `g` runs to from `of`: the nearest of `near` with an edge or its middle on it.
fn level_with(near: &[(Rect, &'static str)], g: &Guide, of: &Rect) -> Option<&'static str> {
    let up = g.a.x == g.b.x;
    let v = along_axis(g.a, up);
    let far = |r: &Rect| (along_axis(r.min, !up) - along_axis(of.max, !up)).max(along_axis(of.min, !up) - along_axis(r.max, !up)).max(0);
    let on = |r: &Rect| [r.min, r.centre(), r.max].iter().any(|p| along_axis(*p, up) == v);
    // Of a part and its pad as near, the pad.
    near.iter().filter(|(r, _)| on(r)).min_by_key(|(r, name)| (far(r), *name != "pad")).map(|n| n.1)
}

impl Shell {
    /// The one selected polygon that shows its grips.
    fn poly_one(&self) -> Option<Polygon<'_>> {
        let [Sel::Board { board, id }] = self.session.selection[..] else { return None };
        if self.tool != Tool::Select || self.board_index() != Some(board) || self.plan_on() || self.opts.boxsel.is_some() || self.opts.carry != 0 {
            return None;
        }
        let item = self.board_item(board, id)?;
        corners_of(&item.kind)?;
        self.can_pick(view::layer_of(&item.kind)).then_some((board, self.session.project.boards.get(board)?, item))
    }

    pub(super) fn poly_shown(&self) -> Option<Sel> {
        // A whole polygon being moved shows as everything else that is.
        self.poly_one().filter(|_| self.drag_view.is_none()).map(|(board, _, i)| Sel::Board { board, id: i.id.0 })
    }

    fn poly_grip(&self, at: Point, tol: Coord) -> Option<Grip> {
        let (ring, _) = corners_of(&self.poly_one()?.2.kind)?;
        let near = grips(ring, tol).into_iter().rev().filter(|(_, q)| q.distance(at) <= tol as f64);
        near.min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at))).map(|g| g.0)
    }

    /// The grip held, while the button is down or the design is taking the new shape.
    fn poly_held(&self) -> Option<&Held> {
        self.poly.held.as_ref().filter(|h| h.dropped || self.drag.is_some())
    }

    /// A click at `at`: a command-click on the border adds a corner without a drag.
    pub(super) fn poly_click(&mut self, at: Point, tol: Coord) -> bool {
        (self.opts.ctrl || self.dev.ctrl) && self.poly_begin(at, tol) && self.poly_end(at)
    }

    /// A press at `start`: true when it took hold of a grip.
    pub(super) fn poly_begin(&mut self, start: Point, tol: Coord) -> bool {
        let Some(Sel::Board { board, id }) = self.poly_shown() else { return false };
        let Some((ring, _)) = self.poly_one().and_then(|(_, _, item)| corners_of(&item.kind)) else { return false };
        let shown = self.poly_grip(start, tol);
        let (grip, split) = if self.opts.ctrl || self.dev.ctrl {
            if let Some(i) = corner_grip(ring, start, tol) {
                (Grip::Corner(i), None)
            } else if let Some((i, at)) = nearest_on_ring(ring, start, tol) {
                let slide = shown == Some(Grip::Edge(i));
                (Grip::Edge(i), Some(Split { at, click: true, slide }))
            } else {
                let Some(grip) = shown else { return false };
                (grip, None)
            }
        } else {
            let Some(grip) = shown else { return false };
            let split = match grip {
                Grip::Edge(i) if self.opts.shift || self.dev.shift => Some(Split { at: middle(edge(ring, i)), click: false, slide: false }),
                _ => None,
            };
            (grip, split)
        };
        self.poly.held = Some(Held { board, id, grip, start, now: start, split, asked: None, refused: None, good: None, dropped: false });
        (self.drag, self.drag_view, self.opts.drag_refused, self.opts.drag_text) = (Some(start), None, None, Some(TAG.into()));
        self.clear_drag_feedback();
        true
    }

    /// Where the held grip goes with the pointer at `now`, and what that lines up with. None when
    /// it stays where it was.
    fn poly_change(&self, h: &Held, now: Point) -> Option<(Change, Vec<Lined>)> {
        let b = self.session.project.boards.get(h.board)?;
        let (ring, _) = corners_of(&self.board_item(h.board, h.id)?.kind)?;
        let by = now - h.start;
        let (n, index) = match h.grip { Grip::Corner(i) => (None, i), Grip::Edge(i) => (Some(outward(ring, i)?), i) };
        let (a, e) = edge(ring, index);
        let free = self.opts.ctrl || self.dev.ctrl;
        let grid = board_props::step();
        let sliding = h.split.is_some_and(|s| s.slide) && by != Point::ZERO;
        let Some(n) = n.filter(|_| h.split.is_none() || sliding) else {
            let from = h.split.map_or(a, |s| s.at);
            let (to, guides) = if free { (from + by, vec![]) } else { self.poly_corner(h, b, ring, index, from + by) };
            let change = if h.split.is_some() { Change::Split { edge: index, to } } else { Change::Move { corner: index, to } };
            return (to != from || h.split.is_some_and(|s| s.click)).then_some((change, guides));
        };
        let d = by.x as f64 * n.0 + by.y as f64 * n.1;
        let (dx, dy) = ((e.x - a.x).abs(), (e.y - a.y).abs());
        let level = dx == 0 || dy == 0;
        if free || !(level || (dx - dy).abs() <= 2) {
            let step = if free { 1 } else { grid.max(1) } as f64;
            let by = ((d / step).round() * step) as Coord;
            return (by != 0).then_some((Change::Slide { edge: index, by }, vec![]));
        }
        // The edge's first corner, straight out from where it was.
        let raw = a + pt((n.0 * d).round() as Coord, (n.1 * d).round() as Coord);
        let at = Rect::new(a, e);
        let mut near = (0, vec![]);
        if level {
            near = self.board_near_named(h.board, b, Rect { min: at.min + (raw - a), max: at.max + (raw - a) }, Id(h.id));
            let own = (0..ring.len()).filter(|i| *i != index && *i != (index + 1) % ring.len());
            near.1.extend(own.map(|i| (Rect::new(ring[i], ring[i]), "corner")));
        }
        let boxes: Vec<Rect> = near.1.iter().map(|x| x.0).collect();
        let rule = Rule { near: &boxes, reach: near.0, grid, on_grid: false, pitch: false };
        let (to, mut guides) = rule.corner(raw, &Corner { last: (raw != a).then_some(a), first: None, hold: Hold::Eighths });
        // The line runs past both ends of the edge.
        let held = Rect { min: at.min + (to - a), max: at.max + (to - a) };
        guides.retain(|g| (g.a.x == g.b.x) == (dx == 0));
        let guides = guides.into_iter().map(|g| {
            let all = Rect::new(g.a, g.b).union(held);
            (Guide { a: all.min, b: all.max, gap: None }, level_with(&near.1, &g, &held))
        }).collect();
        ((to - a).x as f64 * n.0 + (to - a).y as f64 * n.1 != 0.0).then_some((Change::SlideTo { edge: index, to }, guides))
    }

    /// Where a corner of `ring` (or a new one on edge `index`) goes with the pointer at `raw`: onto
    /// an object right there, level with one or square with its neighbours, at 45 degrees from one
    /// of them, else on the grid.
    fn poly_corner(&self, h: &Held, b: &pcb::Board, ring: &[Point], index: usize, raw: Point) -> (Point, Vec<Lined>) {
        let (id, n) = (Id(h.id), ring.len());
        let here = Rect::new(raw, raw);
        let (reach, mut near) = self.board_near_named(h.board, b, here, id);
        let onto = board_props::snap().object_but(b, raw, 0, &[id], &|l| self.can_pick(l));
        if let Some((at, _)) = onto.filter(|(at, _)| at.distance(raw) <= reach as f64) {
            return (at, vec![]);
        }
        let beside = [if h.split.is_some() { index } else { (index + n - 1) % n }, (index + 1) % n];
        near.extend((0..n).filter(|i| h.split.is_some() || *i != index).map(|i| (Rect::new(ring[i], ring[i]), "corner")));
        let boxes: Vec<Rect> = near.iter().map(|x| x.0).collect();
        let rule = Rule { near: &boxes, reach, grid: board_props::step(), on_grid: false, pitch: false };
        let (at, guides) = rule.corner(raw, &Corner { hold: Hold::Any, ..Corner::default() });
        if reach > 0 && guides.is_empty() {
            // How far the pointer is off the diagonal through a neighbour.
            let off = |q: Point| ((raw.x - q.x).abs() - (raw.y - q.y).abs()).abs();
            if let Some(q) = beside.map(|i| ring[i]).into_iter().filter(|q| off(*q) <= reach).min_by_key(|q| off(*q)) {
                let (to, _) = rule.corner(raw, &Corner { last: Some(q), first: None, hold: Hold::Eighths });
                return (to, vec![(Guide { a: q, b: to, gap: None }, Some("45°"))]);
            }
        }
        let of = Rect::new(at, at);
        (at, guides.into_iter().map(|g| (g, level_with(&near, &g, &of))).collect())
    }

    /// While a grip is held: the shape with the pointer at `now`. A shape that cannot be leaves the
    /// last that could. False when no grip is held.
    pub(super) fn poly_move(&mut self, now: Point) -> bool {
        if self.opts.drag_text.as_deref() != Some(TAG) {
            return false;
        }
        let Some(mut h) = self.poly.held.take() else { return true };
        h.now = now;
        let asked = self.poly_change(&h, now);
        let change = asked.as_ref().map(|a| a.0);
        if change != h.asked {
            (h.asked, h.refused) = (change, None);
            match asked.zip(self.board_item(h.board, h.id).zip(self.session.project.boards.get(h.board))) {
                None => h.good = None,
                Some(((change, guides), (item, b))) => match reshaped(b, &item.kind, change) {
                    Ok(r) => h.good = Some((change, r, guides)),
                    Err(why) => h.refused = Some(why),
                },
            }
            self.opts.drag_refused = h.refused.is_some().then_some(now - h.start);
        }
        self.poly.held = Some(h);
        true
    }

    /// Release: one undoable command for the shape that shows. False when no grip was held.
    pub(super) fn poly_end(&mut self, end: Point) -> bool {
        if !self.poly_move(end) {
            return false;
        }
        (self.drag, self.opts.drag_text, self.opts.drag_refused) = (None, None, None);
        let Some(mut h) = self.poly.held.take() else { return true };
        if let Some(why) = h.refused.take() {
            self.messages.push(format!("Move Polygon Vertices: {why}"));
        }
        let Some((change, ..)) = h.good else { return true };
        let more = match change {
            Change::Move { corner, to } => json!({"index": corner, "to": [to.x, to.y]}),
            Change::Split { edge, to } => json!({"index": edge, "split": true, "to": [to.x, to.y]}),
            Change::Slide { edge, by } => json!({"index": edge, "slide": by}),
            Change::SlideTo { edge, to } => json!({"index": edge, "slide": [to.x, to.y]}),
            Change::Delete { corner } => json!({"index": corner, "delete": true}),
        };
        let (board, id) = (h.board, h.id);
        h.dropped = true;
        self.poly.held = Some(h);
        self.poly_run(board, id, more);
        true
    }

    fn poly_run(&mut self, board: usize, id: u64, mut params: Value) {
        (params["board"], params["id"]) = (json!(board), json!(id));
        self.engine_job("pcb.polygon.vertex", params, move |s, done| {
            if done.is_some() {
                s.poly.changed.retain(|c| c.0 != id);
                s.poly.changed.push((id, s.session.edits));
            }
        });
    }

    /// Esc: the shape goes back to what it was. False when no grip was held.
    pub(super) fn poly_drop(&mut self) -> bool {
        let held = self.poly_held().is_some_and(|h| !h.dropped);
        if held {
            self.poly.held = None;
            (self.drag, self.opts.drag_text, self.opts.drag_refused) = (None, None, None);
        }
        held
    }

    /// Delete with a grip held: a corner goes, an edge only stays put. False when none was held.
    pub(super) fn poly_delete(&mut self) -> bool {
        let Some((board, id, grip)) = self.poly_held().map(|h| (h.board, h.id, h.grip)) else { return false };
        if self.poly_drop() && let Grip::Corner(i) = grip {
            self.poly_run(board, id, json!({"index": i, "delete": true}));
        }
        true
    }

    /// What the pointer at `raw` does to a grip.
    pub(super) fn poly_action(&self, raw: Option<Point>, tol: Coord) -> Option<Action> {
        let held = self.poly_held();
        let grip = match held {
            Some(h) if h.refused.is_some() => return Some(Action::Refused),
            Some(h) if h.split.is_some() => Grip::Corner(0),
            Some(h) => h.grip,
            None if self.drag.is_some() => return None,
            None => self.poly_grip(raw?, tol)?,
        };
        let (ring, _) = corners_of(&self.poly_one()?.2.kind)?;
        Some(match grip {
            Grip::Corner(_) => Action::Corner,
            Grip::Edge(i) => { let (a, b) = edge(ring, i); Action::Side(a, b) }
        })
    }

    /// The outline and grips of the selected polygon, and the change a held grip makes to it.
    pub(super) fn poly_draw(&self, p: &egui::Painter, xf: &Xf, hover: Option<Point>, tol: Coord) {
        let Some((_, _, item)) = self.poly_one().filter(|_| self.drag_view.is_none()) else { return };
        let Some((was, holes)) = corners_of(&item.kind) else { return };
        let held = self.poly_held();
        let good = held.and_then(|h| h.good.as_ref().map(|g| (h, g)));
        let ring = good.map_or(was, |(_, g)| &g.1.ring);
        if good.is_some() {
            let layer = view::layer_of(&item.kind);
            let copper = self.layers.iter().find(|l| l.id == layer).map_or(on_board(LINE), |l| l.color);
            for new in coppercraft_pour::added(was, ring) {
                view::fill_ring(p, xf, &new, copper.gamma_multiply(0.35));
            }
        }
        for r in holes.iter().map(Vec::as_slice).chain([ring]) {
            p.add(Shape::closed_line(r.iter().map(|q| xf.p(*q)).collect(), Stroke::new(3.0, on_board(LINE))));
        }
        if let Some((h, g)) = good {
            self.poly_change_draw(p, xf, was, h, g);
        }
        let hot = if held.is_none() { hover.and_then(|q| self.poly_grip(q, tol)) } else { None };
        for (grip, at) in grips(ring, tol) {
            // The held edge has the pointer's arrow on it.
            if held.is_some_and(|h| h.grip == grip && h.split.is_none() && matches!(grip, Grip::Edge(_))) {
                continue;
            }
            let (c, rim) = (xf.p(at), Stroke::new(if hot == Some(grip) { 3.0 } else { 1.5 }, on_board(RIM)));
            match grip {
                Grip::Corner(_) => { p.rect(egui::Rect::from_center_size(c, vec2(10.0, 10.0)), 0.0, Color32::WHITE, rim, StrokeKind::Middle); }
                Grip::Edge(_) => { p.circle(c, 6.0, on_board(LINE), rim); }
            }
        }
    }

    /// Where the change was, what it lines up with, and how far it went.
    fn poly_change_draw(&self, p: &egui::Painter, xf: &Xf, was: &[Point], h: &Held, (change, new, guides): &(Change, Reshaped, Vec<Lined>)) {
        let dashes = |a: Point, b: Point| crate::view::dashes(p.clip_rect(), &[xf.p(a), xf.p(b)], Stroke::new(2.0, on_board(Color32::WHITE)), 6.0, 6.0);
        let plain: Vec<Guide> = guides.iter().map(|g| g.0).collect();
        self.draw_lines_up(p, xf, &plain);
        for (g, name) in guides {
            let Some(name) = name else { continue };
            let text = if name.ends_with('°') { (*name).to_string() } else { format!("level with {name}") };
            let (a, b) = (xf.p(g.a), xf.p(g.b));
            let (at, side) = if a.x == b.x { (pos2(a.x + 12.0, a.y.min(b.y) - 12.0), Align2::LEFT_CENTER) } else { (pos2(a.x.max(b.x) + 12.0, if a.x < b.x { b.y } else { a.y } - 6.0), Align2::LEFT_BOTTOM) };
            p.text(at, side, text, FontId::proportional(13.0), on_board(LEVEL));
        }
        let signed = |c: Coord| format!("{}{}", if c < 0 { "-" } else { "+" }, spaced(c.abs(), self.units_mm));
        let (Grip::Corner(index) | Grip::Edge(index)) = h.grip;
        let text = match (change, h.grip) {
            (Change::Slide { .. } | Change::SlideTo { .. }, _) => {
                let (a, b) = edge(was, index);
                p.extend(dashes(a, b));
                let n = outward(was, index).unwrap_or_default();
                let d = new.held[0] - a;
                was_here(p, xf, (a, b), n, xf.p(new.held[0]) - xf.p(a));
                signed((d.x as f64 * n.0 + d.y as f64 * n.1).round() as Coord)
            }
            (_, Grip::Corner(_)) => {
                p.extend(dashes(was[(index + was.len() - 1) % was.len()], was[index]));
                p.extend(dashes(was[index], edge(was, index).1));
                let d = new.held[0] - was[index];
                format!("X {}, Y {}", signed(d.x), signed(d.y))
            }
            _ => {
                let (a, b) = edge(was, index);
                p.extend(dashes(a, b));
                let d = new.held[0] - h.split.map_or(middle((a, b)), |s| s.at);
                format!("X {}, Y {}", signed(d.x), signed(d.y))
            }
        };
        lining::draw_tag(p, xf.p(h.now) + vec2(26.0, 14.0), text);
    }

    /// Properties' band for pour `id` while its copper is not of the shape it has now.
    pub(super) fn poly_band(&mut self, ui: &mut Ui, board: usize, id: u64) {
        let edits = self.session.edits;
        let moving = self.poly_held().is_some_and(|h| h.id == id && h.board == board && h.good.is_some());
        let changed = moving || self.poly.changed.iter().any(|c| c.0 == id);
        // The count of what is out of date comes a moment after the edit.
        let old = moving || self.poly.changed.contains(&(id, edits)) || self.session.project.boards.get(board).is_some_and(|b| self.stale_pours.has(b, id));
        if !old {
            return;
        }
        let why = if changed { "The shape changed." } else { "The copper around it changed since it was poured." };
        rows::warning(ui, super::blocked_pours::AMBER, "Out of date", &format!("{why} The copper stays as it was until you repour."), |ui| {
            if rows::button_in(ui, "Repour", 14.0, 32.0).on_hover_text("Fill this pour again").clicked() {
                self.engine_start("pcb.pour.repour", json!({"board": board, "ids": [id]}));
            }
        });
    }
}

impl State {
    /// Forget the changed shapes that have been poured since: `old` are the pours out of date.
    pub(super) fn poured(&mut self, old: &[Id]) {
        self.changed.retain(|c| old.iter().any(|i| i.0 == c.0));
    }
}

/// "was here" beside the lower end of the edge `(a, b)`, on the side it went to, where it fits.
fn was_here(p: &egui::Painter, xf: &Xf, (a, b): (Point, Point), n: (f64, f64), by: egui::Vec2) {
    let (s, e) = (xf.p(a), xf.p(b));
    let (low, high) = if s.y > e.y || (s.y == e.y && s.x < e.x) { (s, e) } else { (e, s) };
    let words = p.layout_no_wrap("was here".into(), FontId::proportional(13.0), on_board(WORDS));
    let out = if by == egui::Vec2::ZERO { vec2(n.0 as f32, -n.1 as f32) } else { by.normalized() };
    let across = out.x.abs() > 0.5;
    let room = if across { words.size().x + 24.0 } else { words.size().y + 16.0 };
    if by.length() < room || low.distance(high) < 60.0 {
        return;
    }
    let from = low + (high - low).normalized() * if across { 40.0 } else { 16.0 };
    let at = if across {
        let x = if out.x > 0.0 { from.x + 12.0 } else { from.x - 12.0 - words.size().x };
        pos2(x, from.y - words.size().y / 2.0)
    } else {
        pos2(from.x, if out.y > 0.0 { from.y + 6.0 } else { from.y - 6.0 - words.size().y })
    };
    p.galley(at, words, on_board(WORDS));
}

#[cfg(test)]
#[path = "poly_grips_tests.rs"]
mod tests;
