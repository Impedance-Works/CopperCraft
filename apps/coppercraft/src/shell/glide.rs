//! After Tidy Silkscreen each text glides from where it was to its new place, and the callouts draw
//! themselves as the texts arrive. The design has changed already: this only shows it.

use super::{Shell, board_open, panels::State};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{Board, Component, Item, Kind, Text};
use coppercraft_model::Id;
use serde_json::json;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Seconds a text is on its way, and between the first one leaving and the last.
const TRAVEL: f64 = 0.55;
const WAVE: f64 = 0.35;
/// When the callouts start, and how long they take.
const DRAW_FROM: f64 = 0.6;
const DRAW: f64 = 0.45;
const ALL: f64 = DRAW_FROM + DRAW;
/// With more texts than this on the move no one of them can be followed, and drawing them would lag.
const MOST: usize = 1500;

pub(super) struct Glide {
    board: usize,
    edits: u64,
    parts: Vec<Moving>,
    /// The board without what moves, made at the first frame.
    still: Option<Board>,
    /// When it was first drawn; None before that.
    since: Option<f64>,
}

/// A part with texts on the move or callout lines to draw.
struct Moving {
    /// The part with none of its items.
    part: Component,
    /// Each text as it was and as it is, and when it leaves.
    texts: Vec<(Item, Text, Text, f64)>,
    lines: Vec<Item>,
}

fn text(i: &Item) -> Option<&Text> {
    if let Kind::Text(t) = &i.kind { Some(t) } else { None }
}

/// Slow at both ends.
fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn between(a: Point, b: Point, t: f64) -> Point {
    let on = |a: Coord, b: Coord| a + ((b - a) as f64 * t).round() as Coord;
    Point { x: on(a.x, b.x), y: on(a.y, b.y) }
}

impl Moving {
    /// The part as it looks `age` seconds in.
    fn at(&self, age: f64) -> Component {
        let mut c = self.part.clone();
        for (item, from, to, leaves) in &self.texts {
            let t = ease((age - leaves) / TRAVEL);
            let turn = (to.angle - from.angle + 180.0).rem_euclid(360.0) - 180.0;
            let size = |a: Coord, b: Coord| a + ((b - a) as f64 * t).round() as Coord;
            let now = Text { at: between(from.at, to.at, t), angle: from.angle + turn * t, height: size(from.height, to.height), stroke: size(from.stroke, to.stroke), ..to.clone() };
            c.footprint.items.push(Item { kind: Kind::Text(now), ..item.clone() });
        }
        let long = |i: &Item| if let Kind::Track { a, b, .. } = &i.kind { a.distance(*b) } else { 0.0 };
        let mut left = self.lines.iter().map(long).sum::<f64>() * ease((age - DRAW_FROM) / DRAW);
        for line in &self.lines {
            if left <= 0.0 {
                break;
            }
            let (mut line, length) = (line.clone(), long(line));
            if let Kind::Track { a, b, .. } = &mut line.kind {
                *b = between(*a, *b, (left / length.max(1.0)).min(1.0));
            }
            left -= length;
            c.footprint.items.push(line);
        }
        c
    }
}

/// `COPPERCRAFT_GLIDE=0.4` stops the texts that many seconds in, for a script to take a picture.
fn held() -> Option<f64> {
    std::env::var("COPPERCRAFT_GLIDE").ok()?.parse().ok()
}

impl Glide {
    /// What changed on board `index` between `was` and `now`, or none when there is nothing to show.
    fn new(index: usize, edits: u64, was: &Board, now: &Board) -> Option<Glide> {
        let before: HashMap<Id, &Component> = was.components.iter().map(|c| (c.id, &**c)).collect();
        let mut parts = vec![];
        for c in &now.components {
            let Some(old) = before.get(&c.id).filter(|o| o.footprint.items != c.footprint.items) else { continue };
            let items: HashMap<Id, &Item> = old.footprint.items.iter().map(|i| (i.id, i)).collect();
            let texts: Vec<_> = c.footprint.items.iter().filter_map(|i| Some((i.clone(), text(items.get(&i.id)?)?.clone(), text(i)?.clone(), 0.0))).filter(|(_, from, to, _)| from != to).collect();
            let lines: Vec<Item> = c.footprint.items.iter().filter(|i| matches!(i.kind, Kind::Track { .. }) && !items.contains_key(&i.id)).cloned().collect();
            if !texts.is_empty() || !lines.is_empty() {
                let mut part = Component::clone(c);
                part.footprint.items.clear();
                parts.push(Moving { part, texts, lines });
            }
        }
        // They leave from left to right.
        let x = |m: &Moving| m.part.placement.at.x;
        let (left, right) = (parts.iter().map(x).min()?, parts.iter().map(x).max()?);
        for m in &mut parts {
            let leaves = WAVE * (x(m) - left) as f64 / (right - left).max(1) as f64;
            m.texts.iter_mut().for_each(|t| t.3 = leaves.min(ALL - TRAVEL));
        }
        let count: usize = parts.iter().map(|m| m.texts.len()).sum();
        (1..=MOST).contains(&count).then_some(Glide { board: index, edits, parts, still: None, since: None })
    }

    /// The board without what moves.
    fn without(&self, b: &Board) -> Board {
        let mut b = b.clone();
        let gone: HashMap<Id, HashSet<Id>> = self.parts.iter().map(|m| (m.part.id, m.texts.iter().map(|t| t.0.id).chain(m.lines.iter().map(|l| l.id)).collect())).collect();
        for c in &mut b.components {
            if let Some(gone) = gone.get(&c.id) {
                c.footprint.items.retain(|i| !gone.contains(&i.id));
            }
        }
        b
    }

    /// What moves, `age` seconds in.
    fn at(&self, b: &Board, age: f64) -> Board {
        Board { stack: b.stack.clone(), components: self.parts.iter().map(|m| m.at(age).into()).collect(), ..Default::default() }
    }

    /// The board without what moves, and that where it is by now.
    fn frame(&mut self, b: &Board, now: f64, panels: &State) -> (&Board, Board) {
        // The clock starts once the first frame, which prepares the board, is done.
        let age = held().unwrap_or_else(|| if self.still.is_some() { now - *self.since.get_or_insert(now) } else { 0.0 });
        let moving = panels.board_view(&self.at(b, age)).into_owned();
        if self.still.is_none() {
            self.still = Some(self.without(&panels.board_view(b)));
        }
        (self.still.get_or_insert_default(), moving)
    }
}

/// The board as it is drawn, and what is drawn over it: the texts on the move, when there are any.
pub(super) fn view<'a>(glide: &'a mut Option<Glide>, b: &'a Board, now: f64, panels: &State) -> (Cow<'a, Board>, Option<Board>) {
    match glide {
        Some(g) => {
            let (still, moving) = g.frame(b, now, panels);
            (Cow::Borrowed(still), Some(moving))
        }
        None => (panels.board_view(b), None),
    }
}

/// The mark of the design `mark` stands for, another while texts are on the move over it.
pub(super) fn mark(mark: u64, moving: &Option<Board>) -> u64 {
    if moving.is_some() { !mark } else { mark }
}

impl Shell {
    /// Run one of the commands that tidy a board's texts, and show each go to its place.
    pub(super) fn tidy_texts(&mut self, command: &str, board: usize) {
        let was = self.session.project.boards.get(board).cloned();
        self.engine_job(command, json!({"board": board}), move |shell, done| {
            let now = shell.session.project.boards.get(board);
            // A picture taken by a script shows the end.
            let seen = cfg!(test) || held().is_some() || !crate::splash::headless();
            if let (Some(_), Some(was), Some(now)) = (done, was, now) && seen && !board_open::heavy(now) {
                shell.glide = Glide::new(board, shell.session.edits, &was, now);
            }
        });
    }

    /// Forget the texts on the move once they are there, or when the design changed under them or
    /// their board is not drawn.
    pub(super) fn glide_keep(&mut self, ctx: &egui::Context) {
        let Some(g) = &self.glide else { return };
        let board = self.board_index().filter(|b| !self.plan.is_on(*b));
        let now = ctx.input(|i| i.time);
        if self.drag_view.is_some() || g.edits != self.session.edits || Some(g.board) != board || g.since.is_some_and(|s| now - s >= ALL) {
            self.glide = None;
        } else {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{mm, pt};

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == super::super::DocKind::Pcb).unwrap();
        for n in 0..9 {
            let at = [format!("{}mm", 16.0 + 2.6 * f64::from(n % 3)), format!("{}mm", 20.0 - 1.2 * f64::from(n / 3))];
            s.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": at, "designator": format!("R{}", n + 1)})).unwrap();
        }
        s
    }

    #[test]
    fn texts_leave_from_where_they_were_and_arrive_where_the_board_has_them() {
        let mut s = shell();
        let was = s.session.project.boards[0].clone();
        s.tidy_texts("pcb.silk.tidy", 0);
        let now = s.session.project.boards[0].clone();
        let g = s.glide.take().expect("something moved");
        let items = |b: &Board| -> HashMap<(Id, Id), Kind> { b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| ((c.id, i.id), i.kind.clone()))).collect() };
        let (was, end) = (items(&was), items(&now));
        let start = items(&g.at(&now, 0.0));
        assert!(start.len() >= 9 && start.iter().all(|(k, v)| was[k] == *v), "nothing has moved or been drawn yet");
        let arrived = items(&g.at(&now, ALL));
        assert!(arrived.len() > start.len(), "with the callout");
        for (k, v) in &arrived {
            match (v, &end[k]) {
                // Turned all the way round is the same.
                (Kind::Text(a), Kind::Text(b)) => assert!(a.at == b.at && a.height == b.height && ((a.angle - b.angle).rem_euclid(360.0) + 0.01) % 360.0 < 0.02),
                (a, b) => assert!(a == b),
            }
        }
        // The two together are the whole board.
        assert_eq!(items(&g.without(&now)).len() + arrived.len(), end.len());
    }

    #[test]
    fn nothing_moves_when_nothing_changed_and_an_edit_ends_it() {
        let ctx = egui::Context::default();
        let mut s = shell();
        s.tidy_texts("pcb.silk.tidy", 0);
        s.glide_keep(&ctx);
        assert!(s.glide.is_some());
        s.session.run("edit.undo", json!({})).unwrap();
        s.glide_keep(&ctx);
        assert!(s.glide.is_none());
        s.tidy_texts("pcb.silk.tidy", 0);
        s.tidy_texts("pcb.silk.tidy", 0);
        assert!(s.glide.is_none(), "a second run has nothing to show");
        assert_eq!(between(pt(0, 0), pt(mm(1.0), 0), 0.5), pt(mm(0.5), 0));
    }

    #[test]
    fn planning_mode_which_does_not_draw_the_texts_ends_it() {
        let mut s = shell();
        s.tidy_texts("pcb.silk.tidy", 0);
        assert!(s.glide.is_some());
        s.dispatch("view.board_planning_mode");
        s.glide_keep(&egui::Context::default());
        assert!(s.glide.is_none());
    }
}
