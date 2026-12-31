//! Interactive differential pair routing: the two tracks follow the cursor together, each click is
//! a corner, and finishing replays the clicks through the `pcb.route.diff_pair` engine command as
//! one undo step. What it looks like is in pair_hud.rs.

use super::Shell;
use super::live_route::{CORNER_IDS, MODES};
use super::size_pick::Size;
use super::tools::{Click, Tool};
use coppercraft_engine::commands::pcb_pair::Steering;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Board, Layer};
use coppercraft_route::{InteractivePair, PairProposal, PairStart, SteerOptions};
use serde_json::{Value, json};

/// What Properties keeps for the next pairs. A typed width or gap is for one pair only: the next
/// takes its own from the layer stack again.
#[derive(Clone, Default)]
pub struct Kept {
    /// Via (diameter, hole).
    pub via: Option<(Coord, Coord)>,
    pub spacing: Option<Coord>,
    pub gather: Option<Coord>,
    pub ground: bool,
    /// Why the last click or key was refused, shown on the drawing until one works.
    pub refused: Option<String>,
}

/// A pair in progress.
pub struct LivePair {
    r: Steering,
    board: usize,
    /// The command's params but for the stops: where it started and with what.
    start: Value,
    /// Its stops were given to the engine. It stays until the board has it.
    sent: bool,
    /// What was clicked, and that with the head to the cursor.
    pub(super) placed: PairProposal,
    pub(super) prop: PairProposal,
    pub(super) cursor: Option<Point>,
    /// Choose Width or Choose Via Size is open (size_pick.rs).
    pub(super) pick: Option<super::size_pick::SizePick>,
}

impl LivePair {
    pub(super) fn pair(&self) -> &InteractivePair {
        self.r.pair()
    }

    fn refresh(&mut self) {
        self.placed = self.r.pair().placed();
        self.prop = match self.cursor {
            Some(at) => self.r.show(at),
            None => self.r.pair().proposal(),
        };
    }

    fn follow(&mut self, at: Point) {
        if self.pick.is_none() && self.cursor != Some(at) {
            self.cursor = Some(at);
            self.prop = self.r.show(at);
        }
    }

    /// Why, when the click could keep nothing.
    fn click(&mut self, at: Point) -> Option<String> {
        self.cursor = Some(at);
        let kept = self.r.click(at);
        self.refresh();
        (!kept && !self.prop.reached).then(|| "no way on from here: Backspace takes the last corner back, + and - change layer, Shift+R changes how it deals with what is in the way".into())
    }

    /// Two vias where the head is, and on along `to`.
    fn change_layer(&mut self, to: Layer) -> Result<(), String> {
        self.r.change_layer(to)?;
        self.cursor = None;
        self.refresh();
        Ok(())
    }

    fn set(&mut self, stop: &str) -> Result<(), String> {
        self.r.set(stop)?;
        self.refresh();
        Ok(())
    }

    /// Take the last click back; a setting changed since stays. False when there is none.
    fn back(&mut self) -> bool {
        let back = self.r.back();
        self.refresh();
        back
    }
}

/// `pcb.route.diff_pair`'s params for a pair started at `from` on copper layer `on` (None: that of
/// what is there). A click may fall short of the cursor, so the stops are `partial`.
fn start_params(board: usize, from: Point, on: Option<u8>, o: &SteerOptions) -> Value {
    let mut p = json!({"board": board, "from": [from.x, from.y], "mode": o.mode, "corner": o.corner, "ground_vias": o.ground_vias, "partial": true});
    let via = o.via.map(|(d, h)| super::size_pick::via_stop(d, h).replacen("via_size:", "", 1));
    for (name, v) in [("layer", on.map(Value::from)), ("via_size", via.map(Value::from)), ("via_spacing", o.via_spacing.map(Value::from)), ("gather", o.gather.map(Value::from)), ("arc_radius", o.arc_radius.map(Value::from))] {
        if let Some(v) = v {
            p[name] = v;
        }
    }
    p
}

impl Shell {
    fn pair_options(&self) -> SteerOptions {
        let k = &self.opts.pair;
        let corner = CORNER_IDS[self.opts.corner as usize % CORNER_IDS.len()].0;
        SteerOptions { mode: MODES[self.opts.route_mode as usize].0, corner, width: None, gap: None, via: k.via, via_spacing: k.spacing, gather: k.gather, arc_radius: self.opts.arc_radius, ground_vias: k.ground }
    }

    /// Say why a click or key did nothing: in Messages and on the drawing.
    fn pair_refused(&mut self, why: String) {
        self.messages.push(format!("Differential Pair Routing: {why}"));
        self.opts.pair.refused = Some(why);
    }

    /// Start a pair on the copper at `from`: on the current layer, else on the layer of what is there.
    pub(super) fn pair_begin(&mut self, from: Point) {
        self.tool = Tool::Pair;
        let Some(board) = self.board_index() else { return };
        let Some(on) = self.route_start_layer(board) else { return };
        self.notice.clear();
        let opts = self.pair_options();
        let b = &self.session.project.boards[board];
        let at = PairStart::At(from);
        let made = InteractivePair::start(b, &at, Some(Layer::Copper(on)), opts.clone()).map(|r| (r, Some(on)));
        let (r, on) = match made.or_else(|_| InteractivePair::start(b, &at, None, opts.clone()).map(|r| (r, None))) {
            Ok(r) => r,
            Err(e) => return self.pair_refused(e),
        };
        let start = start_params(board, from, on, &opts);
        let mut r = Steering::new(r);
        if self.opts.route_flip {
            r.flip();
        }
        let (placed, prop) = (r.pair().placed(), r.pair().proposal());
        self.opts.pair.refused = None;
        self.live_pair = Some(LivePair { r, board, start, sent: false, placed, prop, cursor: None, pick: None });
        self.pair_layer_shown();
    }

    /// Make the pair's layer the current one.
    fn pair_layer_shown(&mut self) {
        let on = self.live_pair.as_ref().map(|l| l.pair().layer());
        if let Some(i) = self.layers.iter().position(|l| Some(l.id) == on) {
            self.active_layer = i;
        }
    }

    /// A click with the pair tool. False when the tool is not this one.
    pub(super) fn pair_click(&mut self, raw: Point, at: Point, click: Click, tol: Coord) -> bool {
        if self.tool != Tool::Pair {
            return false;
        }
        // A click beside the open size list only closes it.
        if self.live_pair.as_mut().is_some_and(|l| l.pick.take().is_some()) {
            return true;
        }
        if self.live_pair.is_none() {
            if click != Click::Left {
                return true;
            }
            let Some((at, _, on)) = self.route_from(raw, tol) else { return true };
            self.route_layer_current(on);
            self.pair_begin(at);
            return true;
        }
        let Some(l) = self.live_pair.as_mut().filter(|l| !l.sent) else { return true };
        // The first click of a double click placed the corner already.
        if click == Click::Left {
            match l.click(at) {
                Some(why) => self.pair_refused(why),
                None => self.opts.pair.refused = None,
            }
        }
        if click == Click::Double || self.live_pair.as_ref().is_some_and(|l| l.pair().finished()) {
            self.pair_finish();
        }
        true
    }

    /// Follow the cursor (call every frame before drawing).
    pub(super) fn pair_move(&mut self, at: Point) {
        if let Some(l) = self.live_pair.as_mut().filter(|l| !l.sent) {
            l.follow(at);
        }
    }

    /// Another tool or board was picked: what was clicked is kept. A pair the board did not take
    /// comes back to where it is on screen.
    pub(super) fn pair_sync(&mut self) {
        let running = self.job_running();
        let Some(l) = self.live_pair.as_mut() else { return };
        let board = l.board;
        let here = self.tool == Tool::Pair && self.docs.get(self.active).is_some_and(|d| d.board() == Some(board));
        if !l.sent {
            if !here {
                self.pair_commit();
            } else {
                self.pair_follow_layer();
            }
        } else if !running {
            l.sent = false;
            self.tool = Tool::Pair;
            match self.docs.iter().position(|d| d.board() == Some(board)) {
                Some(i) => self.active = i,
                None => self.live_pair = None,
            }
        }
    }

    /// A layer picked anywhere, as on its tab, is a layer change for the pair.
    fn pair_follow_layer(&mut self) {
        let Some(on) = self.live_pair.as_ref().map(|l| l.pair().layer()) else { return };
        let to = self.layers[self.active_layer].id;
        if to == on || !self.layers.iter().any(|l| l.id == on) {
            return;
        }
        match to {
            Layer::Copper(n) => self.route_layer_picked(n),
            _ => self.pair_layer(to),
        }
        self.pair_layer_shown();
    }

    /// Commit what was clicked and wait for the next start.
    pub(super) fn pair_finish(&mut self) {
        self.pair_commit();
        self.tool = Tool::Pair;
    }

    /// Find the way from the last corner to the pair's pads at the other end, over any layers, and
    /// lay all of it as one command. The search runs as a job, which Esc stops.
    pub(super) fn pair_auto_finish(&mut self) {
        let Some(l) = self.live_pair.as_ref().filter(|l| !l.sent) else {
            self.pair_refused("click a pad of the pair first, then finish it".into());
            return;
        };
        let Some(b) = self.session.project.boards.get(l.board) else { return };
        let Some(end) = far_end(b, l) else {
            let why = format!("pair {} has no pads on a second part to finish on", l.pair().pair().name);
            self.pair_refused(why);
            return;
        };
        let mut p = l.start.clone();
        let mut stops = l.r.stops().to_vec();
        stops.extend([json!("auto"), json!(end)]);
        p["to_points"] = json!(stops);
        p["finish"] = json!(true);
        self.pair_send(p);
    }

    /// What was clicked, as one engine command. It lays the pair again through
    /// the same stops, so its copper is checked against the board; a pair the board does not take
    /// stays on screen, with the reason.
    pub(super) fn pair_commit(&mut self) {
        let Some(l) = self.live_pair.as_mut().filter(|l| !l.placed.is_empty()) else {
            self.live_pair = None;
            return;
        };
        let mut p = l.start.clone();
        p["to_points"] = json!(l.r.stops());
        self.pair_send(p);
    }

    /// Lay the pair under way by `p`.
    fn pair_send(&mut self, p: Value) {
        let Some(l) = &mut self.live_pair else { return };
        l.sent = true;
        self.engine_job("pcb.route.diff_pair", p, |shell, done| {
            let why = shell.messages.items.last().map(|m| m.text.clone()).unwrap_or_default();
            shell.opts.pair.refused = done.is_none().then(|| format!("not kept: {why}"));
            if done.is_some() {
                shell.live_pair = None;
            }
        });
    }

    /// Backspace: take back one corner or layer change; with none left, the start.
    pub(super) fn pair_back(&mut self) {
        if self.live_pair.as_mut().is_some_and(|l| !l.back()) {
            self.live_pair = None;
        }
        self.pair_layer_shown();
    }

    /// Two vias at the cursor, and carry on on `to`.
    pub(super) fn pair_layer(&mut self, to: Layer) {
        let Some(l) = &mut self.live_pair else { return };
        if to != l.pair().layer()
            && let Err(e) = l.change_layer(to)
        {
            self.pair_refused(format!("no layer change: {e}"));
        } else {
            self.opts.pair.refused = None;
        }
        self.pair_layer_shown();
    }

    /// Change one setting of the pair from here on ("width:0.2mm"); see `pair_stop`.
    pub(super) fn pair_set(&mut self, stop: &str) -> bool {
        match self.live_pair.as_mut().map(|l| l.set(stop)) {
            Some(Err(e)) => self.pair_refused(e),
            Some(Ok(())) => return true,
            None => {}
        }
        false
    }

    /// Carry on with a width and gap, or the vias, picked from the list. The rule's own sizes go on
    /// following the rule, so they change with the layer.
    pub(super) fn pair_size(&mut self, size: Size) {
        match size {
            Size::Pair(w, g) if self.live_pair.as_ref().is_some_and(|l| (l.pair().rules().width, l.pair().rules().gap) == (w, g)) => {
                self.pair_set("width:rule");
                self.pair_set("gap:rule");
            }
            Size::Pair(w, g) => {
                self.pair_set(&format!("width:{w}"));
                self.pair_set(&format!("gap:{g}"));
            }
            Size::Via(d, h) => {
                self.opts.pair.via = Some((d, h));
                self.pair_set(&super::size_pick::via_stop(d, h));
            }
            Size::Width(w) => {
                self.pair_set(&format!("width:{w}"));
            }
        }
    }

    /// The conflict mode, corner style or arc radius changed: the pair goes on with them.
    pub(super) fn pair_restyle(&mut self) {
        if self.live_pair.is_none() {
            return;
        }
        self.pair_set(&format!("mode:{}", MODES[self.opts.route_mode as usize].1));
        self.pair_set(&format!("corner:{}", CORNER_IDS[self.opts.corner as usize % CORNER_IDS.len()].1));
        if let Some(r) = self.opts.arc_radius {
            self.pair_set(&format!("arc_radius:{r}"));
        }
    }

    /// Space: the bend at the other end of the leg.
    pub(super) fn pair_flip(&mut self) {
        if let Some(l) = &mut self.live_pair {
            l.r.flip();
            l.refresh();
        }
    }

    /// A key while a pair is under way. False for one that means nothing to it.
    pub(super) fn pair_key(&mut self, command: &str) -> bool {
        let Some(l) = self.live_pair.as_ref().filter(|_| self.tool == Tool::Pair) else { return false };
        let last = self.layers.iter().filter_map(|l| if let Layer::Copper(n) = l.id { Some(n) } else { None }).max().unwrap_or(0);
        let to = match command {
            "view.switch_layer.next_layer" | "pcb.layer.next_signal" => l.pair().next_layer(),
            "view.switch_layer.previous_layer" | "view.switch_layer.previous_signal_layer" => l.pair().previous_layer(),
            "pcb.layer.flip" if l.pair().layer() == Layer::Copper(0) => Layer::Copper(last),
            "pcb.layer.flip" => Layer::Copper(0),
            "pcb.route.diff_pair.finish" => {
                self.pair_auto_finish();
                return true;
            }
            // Undo too takes one corner back while the pair is under way.
            "place.backspace" | "edit.undo" => {
                self.pair_back();
                return true;
            }
            _ => return false,
        };
        self.pair_layer(to);
        true
    }
}

/// The part the pair is to finish on: the one under the cursor, else the one with the pair's pads
/// farthest from where it started.
fn far_end(b: &Board, l: &LivePair) -> Option<String> {
    let pair = l.pair().pair();
    let start = l.pair().placed().starts[0];
    let ends: Vec<(&str, f64, f64)> = b
        .components
        .iter()
        .filter_map(|c| {
            coppercraft_route::pair_end(b, pair, &c.designator).ok().map(|e| {
                let at = |pad: &str| c.footprint.items.iter().find_map(|i| match &i.kind {
                    pcb::Kind::Pad(p) if pad.strip_prefix(c.designator.as_str()).and_then(|x| x.strip_prefix('.')) == Some(p.name.as_str()) => Some(c.placement.apply(p.at)),
                    _ => None,
                });
                let from = |to: Point| at(&e.pos).map_or(f64::MAX, |x| x.distance(to));
                (c.designator.as_str(), from(start), l.cursor.map_or(f64::MAX, from))
            })
        })
        .collect();
    let pointed = ends.iter().filter(|e| e.2 <= 1_500_000.0 && e.1 > 1_500_000.0).min_by(|a, b| a.2.total_cmp(&b.2));
    pointed.or_else(|| ends.iter().filter(|e| e.1 < f64::MAX).max_by(|a, b| a.1.total_cmp(&b.1))).map(|e| e.0.to_string())
}

#[cfg(test)]
mod tests;
