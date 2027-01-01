//! The handles of the one selected length tuning pattern: squares at its start and end slide the
//! run along its straight track, and a round handle at the top of the bumps sets the amplitude.
//! A drag draws the run it would make and the release is one `pcb.tuning.set`.

use super::pointer::Action;
use super::poly_grips::{EDGE_PX, LINE, RIM, middle, px_len};
use super::props::spaced;
use super::tools::Tool;
use super::{Shell, lining};
use crate::view::{Xf, on_board};
use coppercraft_engine::{Sel, Session};
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb;
use coppercraft_model::tuning::Tuning;
use coppercraft_route::pattern::{self, along, host_lines, point_along, run_ends};
use egui::{Shape, Stroke, StrokeKind, vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

/// Starts the drag label of a held handle.
const TAG: &str = "G:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grip {
    Start,
    End,
    Amplitude,
    /// The bumps themselves: the whole run slides along its track.
    Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    From(Point),
    To(Point),
    Amplitude(Coord),
    /// The run this far along its track.
    Slide(Coord),
}

/// The run a pattern sits on, in the middle of its lanes, and how its bumps stand.
struct Base {
    board: usize,
    id: u64,
    start: Point,
    end: Point,
    straight: bool,
    side: f64,
    amplitude: Coord,
    step: Coord,
    run_len: f64,
}

/// A handle held down.
pub(super) struct Held {
    board: usize,
    id: u64,
    grip: Grip,
    start: Point,
    /// The straight track the ends slide along, found once when an end is taken hold of.
    host: Option<Vec<(Point, Point)>>,
    /// Where the pointer was last.
    now: Point,
    /// What it last asked for.
    asked: Option<Change>,
    /// `asked` has no answer yet: it shows until it has one.
    unanswered: bool,
    /// The change being tried, on a thread of its own.
    checking: Option<(Change, Receiver<Result<(), String>>)>,
    refused: Option<String>,
    /// The last change that worked.
    good: Option<Change>,
    /// Let go: it shows until the design has it (`job_poll`).
    dropped: bool,
}

impl Held {
    /// The run to show: what the pointer asks for, or the last that could be while that cannot.
    fn shown(&self) -> Option<Change> {
        if self.unanswered { self.asked } else { self.good }
    }
}

/// How long the window waits for the answer before it goes on without it.
pub(super) struct Wait(pub Duration);

impl Default for Wait {
    fn default() -> Self {
        // Tests want the answer in hand; those of what happens meanwhile set nought.
        Wait(if cfg!(test) { Duration::from_secs(60) } else { Duration::from_millis(8) })
    }
}

/// Work tried on a copy of the design on a thread of its own, one piece at a time: the window
/// goes on, and what is asked for meanwhile is started when it is done.
pub(super) struct Latest<K, V> {
    running: Option<(K, Receiver<V>)>,
}

impl<K, V> Default for Latest<K, V> {
    fn default() -> Self {
        Latest { running: None }
    }
}

impl<K, V> Latest<K, V> {
    /// The answer, if there is one within `wait`, with what it was asked for. None in its place
    /// when the thread died.
    pub fn take(&mut self, wait: Duration) -> Option<(K, Option<V>)> {
        let got = match self.running.as_ref()?.1.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => return None,
            got => got.ok(),
        };
        self.running.take().map(|(key, _)| (key, got))
    }

    /// Start `work` for `key`, unless something is still being worked out.
    pub fn start(&mut self, key: K, work: impl FnOnce() -> Receiver<V>) {
        if self.running.is_none() {
            self.running = Some((key, work()));
        }
    }

    pub fn busy(&self) -> bool {
        self.running.is_some()
    }
}

#[derive(Default)]
pub(super) struct State {
    pub held: Option<Held>,
    pub wait: Wait,
    /// The run preview and the picked pattern's preview being worked out.
    pub preview_try: RefCell<Latest<super::tune_tool::PreviewKey, super::tune_tool::Preview>>,
    pub edit_try: RefCell<Latest<super::tune_tool::EditKey, super::tune_tool::EditPreview>>,
    /// Keeps every preview waiting until it is sent or dropped (tests).
    #[cfg(test)]
    pub hold: Option<std::sync::Arc<std::sync::Mutex<()>>>,
    /// The Properties of the selected pattern (tune_select.rs).
    pub picked: Option<super::tune_select::Picked>,
    pub styles: std::collections::HashMap<(usize, u64), super::tune_select::Styles>,
    /// Why the last change to a picked pattern was refused: board, pattern, how it stays, why.
    pub refused: Option<(usize, u64, coppercraft_model::tuning::TuningSettings, String)>,
}

fn left(a: Point, b: Point) -> (f64, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len = dx.hypot(dy);
    if len == 0.0 { (0.0, 0.0) } else { (-dy / len, dx / len) }
}

fn shifted(p: Point, n: (f64, f64), d: f64) -> Point {
    pt(p.x + (n.0 * d).round() as Coord, p.y + (n.1 * d).round() as Coord)
}

fn signed_distance(a: Point, b: Point, p: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len = dx.hypot(dy);
    if len == 0.0 { 0.0 } else { (dx * (p.y - a.y) as f64 - dy * (p.x - a.x) as f64) / len }
}

/// Which side of the base line the bumps stand on: +1 left, -1 right, left when both or neither.
fn bump_side(b: &pcb::Board, t: &Tuning, start: Point, end: Point, width: Coord) -> f64 {
    let mut ext = (0.0f64, 0.0f64);
    let mut add = |p: Point| {
        let s = signed_distance(start, end, p);
        ext.0 = ext.0.max(s);
        ext.1 = ext.1.max(-s);
    };
    for lane in &t.lanes {
        for i in b.lane_items(lane) {
            match &i.kind {
                pcb::Kind::Track { a, b, .. } => {
                    add(*a);
                    add(*b);
                }
                pcb::Kind::Arc { arc, .. } => {
                    for p in arc.flatten(100_000) {
                        add(p);
                    }
                }
                _ => {}
            }
        }
    }
    let tol = width.max(1) as f64 * 0.1;
    if ext.1 > ext.0 + tol { -1.0 } else { 1.0 }
}

fn base_of(board: usize, b: &pcb::Board, t: &Tuning) -> Option<Base> {
    let (start, end) = run_ends(t)?;
    let width = t.lanes.first()?.base.first()?.width;
    let run_len = t.lanes.first()?.base.iter().map(|s| s.a.distance(s.b)).sum();
    Some(Base {
        board,
        id: t.id.0,
        start,
        end,
        straight: t.lanes.iter().all(|l| l.base.len() == 1),
        side: bump_side(b, t, start, end, width),
        amplitude: t.settings.amplitude,
        step: t.settings.amplitude_step.max(1),
        run_len,
    })
}

impl Base {
    fn mid(&self) -> Point {
        middle((self.start, self.end))
    }

    fn amplitude_at(&self) -> Point {
        self.amplitude_point(self.amplitude)
    }

    fn amplitude_point(&self, amp: Coord) -> Point {
        shifted(self.mid(), left(self.start, self.end), self.side * amp as f64)
    }
}

fn shown_grips(base: &Base, tol: Coord) -> Vec<(Grip, Point)> {
    if base.run_len < px_len(EDGE_PX, tol) {
        return vec![];
    }
    let mut out = vec![(Grip::Start, base.start), (Grip::End, base.end)];
    if base.straight {
        out.push((Grip::Amplitude, base.amplitude_at()));
    }
    out
}

fn grip_at(base: &Base, at: Point, tol: Coord) -> Option<Grip> {
    let near = shown_grips(base, tol).into_iter().rev().filter(|(_, q)| q.distance(at) <= tol as f64);
    near.min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at))).map(|g| g.0)
}

fn tuning_params(board: usize, id: u64, change: Change) -> Value {
    match change {
        Change::From(p) => json!({"board": board, "id": id, "from": [p.x, p.y]}),
        Change::To(p) => json!({"board": board, "id": id, "to": [p.x, p.y]}),
        Change::Amplitude(a) => json!({"board": board, "id": id, "amplitude": a, "keep_run": true}),
        Change::Slide(by) => json!({"board": board, "id": id, "slide": by}),
    }
}

impl Shell {
    /// The one selected tuning pattern that shows its handles.
    pub(super) fn tune_one(&self) -> Option<(usize, &pcb::Board, &Tuning)> {
        let [Sel::Board { board, .. }, ..] = self.session.selection[..] else { return None };
        if self.tool != Tool::Select || self.board_index() != Some(board) || self.plan_on() || self.opts.boxsel.is_some() || self.opts.carry != 0 {
            return None;
        }
        let b: &pcb::Board = self.session.project.boards.get(board)?;
        let mut found = None;
        for s in &self.session.selection {
            let Sel::Board { board: k, id } = *s else { return None };
            if k != board {
                return None;
            }
            let id = b.tuning(Id(id)).map(|t| t.id).or_else(|| b.tuning_of(Id(id)).map(|t| t.id))?;
            if *found.get_or_insert(id) != id {
                return None;
            }
        }
        let t = b.tuning(found?)?;
        if !t.lanes.iter().all(|l| b.lane_on(l).is_some_and(|x| self.can_pick(x.1))) {
            return None;
        }
        Some((board, b, t))
    }

    fn tune_base(&self) -> Option<Base> {
        let (board, b, t) = self.tune_one()?;
        base_of(board, b, t)
    }

    /// The handle held, while the button is down or the design is taking the new run.
    fn tune_held(&self) -> Option<&Held> {
        self.tune.held.as_ref().filter(|h| h.dropped || self.drag.is_some())
    }

    /// A press at `start`: true when it took hold of a handle, or of a pattern's bumps.
    pub(super) fn tune_begin(&mut self, start: Point, tol: Coord) -> bool {
        let handle = self.tune_base().and_then(|base| Some((base.board, base.id, grip_at(&base, start, tol)?)));
        let Some((board, id, grip)) = handle.or_else(|| self.tune_body(start, tol)) else { return false };
        let host = match grip {
            Grip::Start | Grip::End | Grip::Body => self.session.project.boards.get(board).and_then(|b| host_lines(b, b.tuning(Id(id))?)),
            Grip::Amplitude => None,
        };
        self.tune.held = Some(Held { board, id, grip, start, host, now: start, asked: None, unanswered: false, checking: None, refused: None, good: None, dropped: false });
        (self.drag, self.drag_view, self.opts.drag_refused, self.opts.drag_text) = (Some(start), None, None, Some(TAG.into()));
        self.clear_drag_feedback();
        true
    }

    /// The pattern whose bumps a press at `start` is on, selected. It is taken only when it is
    /// all that would move: with anything else selected, that moves as usual.
    fn tune_body(&mut self, start: Point, tol: Coord) -> Option<(usize, u64, Grip)> {
        if self.tool != Tool::Select || self.plan_on() || self.opts.carry != 0 || self.opts.ctrl || self.dev.ctrl {
            return None;
        }
        let hit = self.press_hit(start, tol)?;
        let Sel::Board { board, id } = hit else { return None };
        let b = self.session.project.boards.get(board)?;
        let t = b.tuning_of(Id(id))?;
        let own = |s: &Sel| matches!(s, Sel::Board { board: k, id } if *k == board && b.tuning_of(Id(*id)).is_some_and(|o| o.id == t.id));
        let picked = self.session.selection.contains(&hit);
        if picked && !self.session.selection.iter().all(own) || !t.lanes.iter().all(|l| b.lane_on(l).is_some_and(|x| self.can_pick(x.1))) {
            return None;
        }
        let pattern = t.id.0;
        if !picked {
            let _ = self.session.run("edit.select", json!({"items": [hit]}));
        }
        Some((board, pattern, Grip::Body))
    }

    /// Where the held handle goes with the pointer at `now`. None when it stays where it was.
    fn tune_change(&self, h: &Held, now: Point) -> Option<Change> {
        if now == h.start {
            return None;
        }
        let (board, b, t) = self.tune_one()?;
        if board != h.board || t.id.0 != h.id {
            return None;
        }
        let base = base_of(board, b, t)?;
        match h.grip {
            Grip::Start | Grip::End => {
                let host = h.host.as_deref()?;
                let total: f64 = host.iter().map(|&(a, b)| a.distance(b)).sum();
                let start_c = along(host, base.start)?;
                let end_c = along(host, base.end)?;
                let want = along(host, now)?;
                let (c, was) = if h.grip == Grip::Start { (want.clamp(0.0, end_c), start_c) } else { (want.clamp(start_c, total), end_c) };
                if (c - was).abs() < 2.0 {
                    return None;
                }
                let p = point_along(host, c)?;
                Some(if h.grip == Grip::Start { Change::From(p) } else { Change::To(p) })
            }
            Grip::Amplitude if base.straight => {
                let dist = signed_distance(base.start, base.end, now).abs();
                let steps = (dist / base.step as f64).round().max(1.0);
                let amp = (steps * base.step as f64).round() as Coord;
                (amp != base.amplitude).then_some(Change::Amplitude(amp))
            }
            Grip::Amplitude => None,
            Grip::Body => {
                let host = h.host.as_deref()?;
                // Only what of the pointer's way goes along the track counts.
                let by = (along(host, now)? - along(host, h.start)?).round() as Coord;
                pattern::slid(b, t, by as f64).map(|_| Change::Slide(by))
            }
        }
    }

    /// Run `work` on a copy of the design. On a big board that takes several frames, so it has a
    /// thread of its own, and the window is asked for another frame when it is done.
    pub(super) fn tune_worker<R: Send + 'static>(&self, work: impl FnOnce(Session) -> R + Send + 'static) -> Receiver<R> {
        let (tell, answer) = channel();
        let (mut copy, ctx) = (self.session.clone(), self.jobs.ctx().clone());
        // A preview shows the pattern alone: filling the pours again would double its time.
        (copy.refill_pours, copy.watches_pours) = (false, true);
        #[cfg(test)]
        let hold = self.tune.hold.clone();
        std::thread::spawn(move || {
            #[cfg(test)]
            let _held = hold.as_ref().map(|h| h.lock());
            let _ = tell.send(work(copy));
            ctx.request_repaint();
        });
        answer
    }

    /// Try `change` on a copy of the design, and the drag goes on.
    fn tune_try(&self, board: usize, id: u64, change: Change) -> Receiver<Result<(), String>> {
        let params = tuning_params(board, id, change);
        self.tune_worker(move |mut copy| copy.run("pcb.tuning.set", params).map(|_| ()).map_err(|e| e.to_string()))
    }

    /// Take in the answer to the change being tried, waiting `wait` for it, and try what the
    /// pointer has asked for since.
    fn tune_settle(&self, h: &mut Held, wait: Duration) {
        while h.unanswered {
            let Some(asked) = h.asked else { return };
            let (tried, answer) = h.checking.take().unwrap_or_else(|| (asked, self.tune_try(h.board, h.id, asked)));
            let got = match answer.recv_timeout(wait) {
                Err(RecvTimeoutError::Timeout) => {
                    h.checking = Some((tried, answer));
                    return;
                }
                got => got.unwrap_or_else(|_| Err("the change could not be tried".into())),
            };
            h.unanswered = tried != asked;
            match got {
                Ok(()) => h.good = Some(tried),
                Err(why) if tried == asked => h.refused = Some(why),
                Err(_) => {}
            }
        }
    }

    /// The refused cursor, when what a held handle asks for cannot be.
    fn tune_feedback(&mut self, h: &Held) {
        self.opts.drag_refused = h.refused.is_some().then_some(h.now - h.start);
    }

    /// Each frame: the answer for a handle whose pointer has come to rest.
    pub(super) fn tune_poll(&mut self, ctx: &egui::Context) {
        if self.tune_held().is_none_or(|h| h.dropped || !h.unanswered) {
            return;
        }
        let Some(mut h) = self.tune.held.take() else { return };
        self.tune_settle(&mut h, Duration::ZERO);
        self.tune_feedback(&h);
        if h.unanswered {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else {
            ctx.request_repaint();
        }
        self.tune.held = Some(h);
    }

    /// While a handle is held: the run with the pointer at `now`. A change that cannot be leaves
    /// the last that could. False when no handle is held.
    pub(super) fn tune_move(&mut self, now: Point) -> bool {
        if self.opts.drag_text.as_deref() != Some(TAG) {
            return false;
        }
        let Some(mut h) = self.tune.held.take() else { return true };
        h.now = now;
        let change = self.tune_change(&h, now);
        if change != h.asked {
            (h.asked, h.refused, h.unanswered) = (change, None, change.is_some());
            if change.is_none() {
                (h.good, h.checking) = (None, None);
            }
        }
        self.tune_settle(&mut h, self.tune.wait.0);
        self.tune_feedback(&h);
        if h.unanswered {
            self.jobs.ctx().request_repaint();
        }
        self.tune.held = Some(h);
        true
    }

    /// Release: one undoable command for the run that shows. False when no handle was held.
    pub(super) fn tune_end(&mut self, end: Point) -> bool {
        if !self.tune_move(end) {
            return false;
        }
        (self.drag, self.opts.drag_text, self.opts.drag_refused) = (None, None, None);
        let Some(mut h) = self.tune.held.take() else { return true };
        // What is let go of is answered before anything is done with it.
        if h.checking.as_ref().is_some_and(|c| Some(c.0) != h.asked) {
            h.checking = None;
        }
        self.tune_settle(&mut h, Duration::from_secs(600));
        // A slide stops at the last place it could be.
        if let Some(why) = h.refused.take().filter(|_| h.grip != Grip::Body || h.good.is_none()) {
            self.messages.push(format!("Length Tuning Properties: {why}"));
            return true;
        }
        let Some(change) = h.good else { return true };
        let params = tuning_params(h.board, h.id, change);
        h.dropped = true;
        self.tune.held = Some(h);
        self.engine_start("pcb.tuning.set", params);
        true
    }

    /// Esc: the pattern goes back to what it was. False when no handle was held.
    pub(super) fn tune_drop(&mut self) -> bool {
        let held = self.tune_held().is_some_and(|h| !h.dropped);
        if held {
            self.tune.held = None;
            (self.drag, self.opts.drag_text, self.opts.drag_refused) = (None, None, None);
        }
        held
    }

    /// What the pointer at `raw` does to a handle.
    pub(super) fn tune_action(&self, raw: Option<Point>, tol: Coord) -> Option<Action> {
        let held = self.tune_held();
        let (grip, base) = match held {
            Some(h) if h.refused.is_some() => return Some(Action::Refused),
            Some(h) => (h.grip, self.tune_base()?),
            None if self.drag.is_some() => return None,
            None => {
                let base = self.tune_base()?;
                (grip_at(&base, raw?, tol)?, base)
            }
        };
        Some(match grip {
            Grip::Start | Grip::End => Action::Corner,
            Grip::Amplitude => Action::Side(base.start, base.end),
            Grip::Body => Action::Moving,
        })
    }

    /// The handles of the selected pattern, and the run a held one would make.
    pub(super) fn tune_grips_draw(&self, p: &egui::Painter, xf: &Xf, hover: Option<Point>, tol: Coord) {
        let Some(base) = self.tune_base().filter(|_| self.drag_view.is_none()) else { return };
        let held = self.tune_held();
        if let Some((h, change)) = held.and_then(|h| Some((h, h.shown()?))) {
            self.tune_change_draw(p, xf, &base, h, change);
        }
        let hot = if held.is_none() { hover.and_then(|q| grip_at(&base, q, tol)) } else { None };
        for (grip, at) in shown_grips(&base, tol) {
            if held.is_some_and(|h| h.grip == grip && grip == Grip::Amplitude) {
                continue;
            }
            let (c, rim) = (xf.p(at), Stroke::new(if hot == Some(grip) { 3.0 } else { 1.5 }, on_board(RIM)));
            match grip {
                Grip::Start | Grip::End => {
                    p.rect(egui::Rect::from_center_size(c, vec2(10.0, 10.0)), 0.0, egui::Color32::WHITE, rim, StrokeKind::Middle);
                }
                Grip::Amplitude => {
                    p.circle(c, 6.0, on_board(LINE), rim);
                }
                // No handle is shown for the bumps themselves.
                Grip::Body => {}
            }
        }
    }

    fn tune_change_draw(&self, p: &egui::Painter, xf: &Xf, base: &Base, h: &Held, change: Change) {
        let (a, b, amp) = match change {
            Change::From(start) => (start, base.end, base.amplitude),
            Change::To(end) => (base.start, end, base.amplitude),
            Change::Amplitude(amp) => (base.start, base.end, amp),
            Change::Slide(by) => {
                let run = self.tune_one().and_then(|(_, b, t)| pattern::slid(b, t, by as f64));
                let Some((a, z)) = run else { return };
                (a, z, base.amplitude)
            }
        };
        if a != b {
            let n = left(a, b);
            let top_a = shifted(a, n, base.side * amp as f64);
            let top_b = shifted(b, n, base.side * amp as f64);
            let box_shape = vec![xf.p(a), xf.p(b), xf.p(top_b), xf.p(top_a)];
            p.add(Shape::convex_polygon(box_shape, on_board(LINE).gamma_multiply(0.15), Stroke::new(3.0, on_board(LINE))));
        }
        let text = match change {
            Change::Amplitude(amp) => spaced(amp, self.units_mm),
            Change::Slide(by) => spaced(by.abs(), self.units_mm),
            _ => spaced(a.distance(b) as Coord, self.units_mm),
        };
        lining::draw_tag(p, xf.p(h.now) + vec2(26.0, 14.0), text);
    }
}

#[cfg(test)]
#[path = "tune_grips_tests.rs"]
pub(in crate::shell) mod tests;
