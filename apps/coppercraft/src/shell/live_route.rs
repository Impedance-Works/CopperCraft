//! Interactive routing on coppercraft-route: the track follows the cursor around other copper (or pushes
//! it aside), each click keeps what is shown, and finishing replays the clicks through the
//! `pcb.route.interactive` engine command as one undo step.

use super::Shell;
use super::route_draw::{draw_copper, draw_pushed, draw_stuck};
use super::tools::{Tool, len};
use crate::view::{self, on_board};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::{copper, pcb};
use coppercraft_route::{Corner, InteractiveRoute, Mode, Options, Proposal, Start};
use egui::Color32;
use serde_json::{Value, json};

/// Conflict modes, cycled with Shift+R as Altium does: (mode, command value, status bar name).
/// Push walks around what cannot move (pads, locked parts, the board edge) and pushes the rest.
pub const MODES: [(Mode, &str, &str); 5] = [(Mode::Walkaround, "walkaround", "Walkaround"), (Mode::Shove, "shove", "Push Obstacles"), (Mode::HugPush, "hug_push", "Hug And Push"), (Mode::Stop, "stop", "Stop At First Obstacle"), (Mode::Ignore, "ignore", "Ignore Obstacles")];

/// Corner styles in boardtools::CORNERS order, with their command values.
pub(super) const CORNER_IDS: [(Corner, &str); 5] = [(Corner::D45, "45"), (Corner::Arc45, "arc45"), (Corner::D90, "90"), (Corner::Arc90, "arc90"), (Corner::Any, "any")];

/// A route in progress.
pub struct Live {
    pub(super) r: InteractiveRoute,
    board: usize,
    pub(super) from: Point,
    /// The copper layer it started on.
    layer: u8,
    /// The width and via (diameter, hole) chosen before it started; None follows the rules.
    width0: Option<Coord>,
    via0: Option<(Coord, Coord)>,
    /// The net of the copper the click picked to start on.
    net0: Option<pcb::NetId>,
    /// Choose Width or Choose Via Size is open (size_pick.rs).
    pub(super) pick: Option<super::size_pick::SizePick>,
    /// It started with the corner flipped (Space before the first click).
    flip0: bool,
    /// Each kept click ([x, y]), layer change ("via:<n>"), flip or new size ("width:..."), replayed
    /// by the engine on finish.
    pub(super) stops: Vec<Value>,
    prop: Proposal,
    cursor: Option<Point>,
}

/// A stop that changes a size and adds no copper.
fn is_size(s: &Value) -> bool {
    s.as_str().is_some_and(|s| s.starts_with("width:") || s.starts_with("via_size:"))
}

impl Live {
    pub(super) fn route(&self) -> &InteractiveRoute {
        &self.r
    }

    pub(super) fn board(&self) -> usize {
        self.board
    }

    /// Nothing is kept of it yet: it is only a start.
    pub(super) fn unmoved(&self) -> bool {
        self.stops.is_empty()
    }

    /// Where the head ends.
    pub(super) fn end(&self) -> Point {
        self.prop.end
    }

    /// Carry on from the last click with a new size ("width:0.3mm", "via_size:0.6mm/0.3mm").
    pub(super) fn set_size(&mut self, stop: &str) -> Result<Option<String>, String> {
        coppercraft_engine::commands::pcb_route::size_stop(&mut self.r, stop)?;
        // Of several choices of one size at the same click only the last counts.
        let kind = stop.split_once(':').map_or("", |(k, _)| k).to_string();
        let tail = self.stops.iter().rposition(|s| !is_size(s)).map_or(0, |i| i + 1);
        if let Some(i) = (tail..self.stops.len()).find(|i| self.stops[*i].as_str().is_some_and(|s| s.split_once(':').is_some_and(|(k, _)| k == kind))) {
            self.stops.remove(i);
        }
        self.stops.push(json!(stop));
        Ok(match self.cursor {
            Some(at) => {
                let (prop, by) = self.r.preview_to(at);
                self.prop = prop;
                by
            }
            None => {
                self.prop = self.r.proposal();
                None
            }
        })
    }
}

/// How the status line about a layer that cannot be routed on ends.
const NOT_COPPER: &str = " is not copper";

/// What the status line says before the thing that is in the way.
const BLOCKED: &str = "blocked by ";

impl Shell {
    fn route_options(&self, width: Option<Coord>, via: Option<(Coord, Coord)>, net: Option<pcb::NetId>) -> Options {
        Options { via, net, mode: MODES[self.opts.route_mode as usize].0, corner: CORNER_IDS[self.opts.corner as usize % CORNER_IDS.len()].0, width, arc_radius: self.opts.arc_radius, straight_on: true, ..Default::default() }
    }

    fn live_begin(&mut self, board: usize, from: Point, layer: u8, width0: Option<Coord>, via0: Option<(Coord, Coord)>, net0: Option<pcb::NetId>) -> Option<Live> {
        let b = self.session.project.boards.get(board)?;
        match InteractiveRoute::start(b, Start::Point(from), Some(pcb::Layer::Copper(layer)), self.route_options(width0, via0, net0)) {
            Ok(mut r) => {
                if self.opts.route_flip {
                    r.flip_corner();
                }
                Some(Live { prop: r.proposal(), r, board, from, layer, width0, via0, net0, pick: None, flip0: self.opts.route_flip, stops: vec![], cursor: None })
            }
            Err(e) => {
                self.messages.push(e);
                None
            }
        }
    }

    /// The status bar's routing mode, while the route tool is active.
    pub(super) fn route_mode_name(&self) -> Option<&'static str> {
        matches!(self.tool, Tool::Route { .. } | Tool::Pair).then(|| MODES[self.opts.route_mode as usize].2)
    }

    /// Show what is in the way on the status bar, or clear that line when the way is open again.
    pub(super) fn note_blocker(&mut self, by: Option<String>) {
        match by {
            Some(by) => self.notice_progress(format!("{BLOCKED}{by}")),
            None if self.notice.starts_with(BLOCKED) => self.clear_notice(),
            None => {}
        }
    }

    /// Takes "Pick Top Layer to route: ..." off the status bar once another layer is current or the
    /// routing tool is put down.
    pub(super) fn drop_old_layer_notice(&mut self) {
        let Some(said) = self.notice.strip_suffix(NOT_COPPER) else { return };
        let current = self.layers.get(self.active_layer).is_some_and(|l| said.ends_with(&format!(": {}", l.name)));
        if !current || !matches!(self.tool, Tool::Route { .. } | Tool::Pair) {
            self.clear_notice();
        }
    }

    /// The copper layer a new track starts on: the current one. An internal plane is negative and
    /// cannot be routed on, so there it is the nearest signal layer (the upper of two as near),
    /// which becomes the current layer, and a message says so.
    /// None on a layer that is not copper: the message names one to pick.
    pub(super) fn route_start_layer(&mut self, board: usize) -> Option<u8> {
        let now = &self.layers[self.active_layer];
        let b = &self.session.project.boards[board];
        match now.id {
            pcb::Layer::Copper(n) if copper::plane(b, now.id).is_none() => return Some(n),
            pcb::Layer::Copper(_) | pcb::Layer::Plane(_) => {}
            _ => {
                let top = self.layers.iter().find(|l| l.id == pcb::Layer::Copper(0)).map_or("Top Layer", |l| l.name);
                // In the status bar too: the Log is not open as a rule.
                let line = format!("Pick {top} to route: {}{NOT_COPPER}", now.name);
                self.messages.push(format!("{} is not a copper layer: pick {top} or another copper layer to route on, or use Place > Line for a plain line", now.name));
                self.notice_progress(line);
                return None;
            }
        }
        let layers = copper::layers(b);
        let here = copper::position(&layers, now.id).unwrap_or(0);
        let near = layers.iter().enumerate().filter_map(|(i, l)| if let pcb::Layer::Copper(n) = l && copper::plane(b, *l).is_none() { Some((i.abs_diff(here), *n)) } else { None });
        let n = near.min_by_key(|(far, _)| *far).map_or(0, |(_, n)| n);
        let (from, plane) = (now.name, now.id);
        if let Some(i) = self.layers.iter().position(|l| l.id == pcb::Layer::Copper(n)) {
            self.active_layer = i;
            self.messages.push(format!("{from} is an internal plane, which cannot be routed on: routing on {}, the nearest signal layer", self.layers[i].name));
            self.plane_noted(board, plane, Some(self.layers[i].name));
        }
        Some(n)
    }

    /// A left click with the route tool at a snapped point; `copper` is the net of the pad, via
    /// or track end under it (Some(None) for copper on no net).
    pub(super) fn live_click(&mut self, at: Point, copper: Option<Option<String>>) {
        let Some(board) = self.board_index() else { return };
        self.via_sync_board(board);
        // A click beside the open size list only closes it.
        if self.live.as_mut().is_some_and(|l| l.pick.take().is_some()) {
            return;
        }
        let Some(l) = &mut self.live else {
            let Some(layer) = self.route_start_layer(board) else { return };
            let width = len(&self.opts.width).filter(|_| self.opts.width_set);
            self.clear_notice();
            let net = copper.as_ref().and_then(|c| c.as_deref()).and_then(|n| self.session.project.boards.get(board)?.net(n));
            self.live = self.live_begin(board, at, layer, width, self.opts.route_via, net);
            if let Some(l) = &self.live {
                // The width follows the Width rule (or the last width typed in).
                if !self.opts.width_set {
                    self.opts.width = format!("{}mm", (l.r.width() as f64 / 1e3).round() / 1e3);
                }
                self.tool = Tool::Route { points: vec![at], net: None, layer };
            }
            return;
        };
        let (prop, by) = l.r.preview_to(at);
        let on = l.r.layer();
        // Copper under the click on other layers only is passed by: the track is not joined to it.
        let under = copper.is_some() && !self.copper_reaches(at, on);
        self.note_blocker(by.clone());
        let Some(l) = &mut self.live else { return };
        let b = &self.session.project.boards[board];
        // Ending on copper of another net would short them: refuse, and say how.
        if let (Some(Some(there)), Some(here)) = (&copper, prop.net.and_then(|n| b.net_name(n))) && there != here {
            self.messages.push(format!("that copper is on {there} and this track is on {here}: end on {here} copper or in empty space (right click)"));
            return;
        }
        // Nothing fits even here: a click keeps nothing, so say what is in the way.
        if !prop.reached && prop.end == l.r.anchor() {
            let by = by.map_or_else(|| "no room for the track here".to_string(), |by| format!("{BLOCKED}{by}, so no track fits here"));
            self.messages.push(format!("{by}: try a narrower width (Shift+W), another layer, or start somewhere else"));
            return;
        }
        l.r.fix();
        // Space was for that piece: the next one carries straight on.
        self.opts.route_flip = l.r.flipped();
        l.stops.push(json!([prop.end.x, prop.end.y]));
        l.prop = l.r.proposal();
        if copper.is_some() && prop.reached {
            if under {
                self.messages.push("what you clicked is on another layer: change layer (* or +) to reach it".into());
            } else {
                self.live_finish();
            }
        }
    }

    /// Follow the cursor (call every frame before drawing).
    pub(super) fn live_move(&mut self, at: Point) {
        let mut moved = None;
        if let Some(l) = &mut self.live && l.pick.is_none() && l.cursor != Some(at) {
            l.cursor = Some(at);
            let (prop, by) = l.r.preview_to(at);
            l.prop = prop;
            moved = Some(by);
        }
        if let Some(by) = moved {
            self.note_blocker(by);
        }
    }

    /// Commit what was kept as one engine command and wait for the next start.
    pub(super) fn live_finish(&mut self) {
        self.plane_note = None;
        self.note_blocker(None);
        if let Some(l) = self.live.take() && l.stops.iter().any(|s| s != "flip" && !is_size(s)) {
            let mut p = json!({"board": l.board, "from": [l.from.x, l.from.y], "layer": l.layer, "to_points": l.stops, "mode": MODES[self.opts.route_mode as usize].1, "corner": CORNER_IDS[self.opts.corner as usize % CORNER_IDS.len()].1, "partial": true, "remove_loops": super::prefs::get().remove_loops, "straight_on": true});
            if l.flip0 {
                p["to_points"].as_array_mut().expect("stops").insert(0, json!("flip"));
            }
            if let Some((d, h)) = l.via0 {
                p["to_points"].as_array_mut().expect("stops").insert(0, json!(super::size_pick::via_stop(d, h)));
            }
            if let Some(w) = l.width0 {
                p["width"] = json!(w);
            }
            if let Some(r) = self.opts.arc_radius {
                p["arc_radius"] = json!(r);
            }
            self.engine_start("pcb.route.interactive", p);
        }
        self.tool = Tool::Route { points: vec![], net: None, layer: 0 };
    }

    /// `*` or Ctrl+Shift+wheel: keep the track to the cursor, drop a via and carry on on the next signal layer.
    pub(super) fn route_layer_switch(&mut self) {
        if self.pair_key("pcb.layer.next_signal") {
            return;
        }
        if let Some(pcb::Layer::Copper(n)) = self.live.as_ref().map(|l| l.r.next_layer()) {
            self.route_layer_to(|_| n);
        }
    }

    /// L while routing: as `*`, but straight to the other side (top to bottom, any inner layer to top).
    pub(super) fn route_layer_flip(&mut self) {
        let last = (self.copper_count() as u8).saturating_sub(1);
        self.route_layer_to(|now| if now == 0 { last } else { 0 });
    }

    /// Keep the track to the cursor, drop a via and carry on on copper layer `to(now)`.
    pub(super) fn route_layer_to(&mut self, to: impl Fn(u8) -> u8) {
        if let Some(pcb::Layer::Copper(now)) = self.live_pair.as_ref().map(|l| l.pair().layer()) {
            return self.pair_layer(pcb::Layer::Copper(to(now)));
        }
        let Some(l) = &mut self.live else { return };
        let (end, anchor) = (l.prop.end, l.r.anchor());
        if end != anchor {
            l.r.fix();
            l.stops.push(json!([end.x, end.y]));
        }
        let pcb::Layer::Copper(now) = l.r.layer() else { return };
        let next = to(now);
        match l.r.switch_to(pcb::Layer::Copper(next)) {
            Ok(_) => l.stops.push(json!(format!("via:{next}"))),
            Err(e) => {
                let board = l.board;
                self.messages.push(e);
                self.plane_noted(board, pcb::Layer::Copper(next), None);
                return;
            }
        }
        l.prop = l.r.proposal();
        l.cursor = None;
        if let Some(i) = self.layers.iter().position(|x| x.id == pcb::Layer::Copper(next)) {
            self.active_layer = i;
        }
    }

    /// Start the route again on copper layer `n`, from the same place.
    pub(super) fn live_restart(&mut self, n: u8) {
        let Some(old) = self.live.take() else { return };
        self.live = self.live_begin(old.board, old.from, n, old.width0, old.via0, old.net0);
        if self.live.is_some() {
            self.tool = Tool::Route { points: vec![old.from], net: None, layer: n };
            self.active_layer = self.layers.iter().position(|l| l.id == pcb::Layer::Copper(n)).unwrap_or(self.active_layer);
        }
    }

    /// Carry on from the last kept click on the board as it is now.
    pub(super) fn live_again(&mut self) {
        if let Some(l) = &mut self.live {
            l.cursor = None;
            let stops = l.stops.clone();
            self.live_replay(stops);
        }
    }

    /// Rebuild the route from its start with `stops` (Backspace, or a new mode or corner style).
    fn live_replay(&mut self, stops: Vec<Value>) {
        let Some(old) = self.live.take() else { return };
        let Some(mut l) = self.live_begin(old.board, old.from, old.layer, old.width0, old.via0, old.net0) else { return };
        if l.flip0 != old.flip0 {
            l.r.flip_corner();
            l.flip0 = old.flip0;
        }
        for s in stops {
            match s.as_str().and_then(|v| v.strip_prefix("via:")).and_then(|n| n.parse::<u8>().ok()) {
                _ if s == "flip" => l.r.flip_corner(),
                _ if is_size(&s) => {
                    let _ = coppercraft_engine::commands::pcb_route::size_stop(&mut l.r, s.as_str().unwrap_or_default());
                }
                Some(n) => {
                    if l.r.switch_to(pcb::Layer::Copper(n)).is_err() {
                        break;
                    }
                }
                None => {
                    let Some([x, y]) = s.as_array().and_then(|a| Some([a.first()?.as_i64()?, a.get(1)?.as_i64()?])) else { continue };
                    l.r.move_to(Point { x, y });
                    l.r.fix();
                }
            }
            l.stops.push(s);
        }
        // Redraw the head to where the cursor was, in the new style.
        let mut by = None;
        l.prop = match old.cursor {
            Some(at) => {
                l.cursor = Some(at);
                let (prop, b) = l.r.preview_to(at);
                by = b;
                prop
            }
            None => l.r.proposal(),
        };
        if let Some(i) = self.layers.iter().position(|x| x.id == l.r.layer()) {
            self.active_layer = i;
        }
        self.opts.route_flip = l.r.flipped();
        self.live = Some(l);
        self.note_blocker(by);
    }

    /// Backspace while routing: take back the last click (or via). A size chosen since stays.
    pub(super) fn live_back(&mut self) {
        let Some(l) = &self.live else { return };
        let mut stops = l.stops.clone();
        let Some(last) = stops.iter().rposition(|s| !is_size(s)) else {
            self.live = None;
            self.tool = Tool::Route { points: vec![], net: None, layer: 0 };
            self.note_blocker(None);
            return;
        };
        stops.remove(last);
        self.live_replay(stops);
    }

    /// Space while routing: the other leg of each corner first (the bend moves to the other end).
    /// Kept for the next track too, as in Altium.
    pub(super) fn route_flip(&mut self) {
        self.opts.route_flip = !self.opts.route_flip;
        self.pair_flip();
        let mut moved = None;
        if let Some(l) = &mut self.live {
            l.r.flip_corner();
            // Two presses between clicks cancel out.
            if l.stops.last().is_some_and(|s| s == "flip") {
                l.stops.pop();
            } else {
                l.stops.push(json!("flip"));
            }
            if let Some(at) = l.cursor {
                let (prop, by) = l.r.preview_to(at);
                l.prop = prop;
                moved = Some(by);
            }
            self.opts.route_flip = l.r.flipped();
        }
        if let Some(by) = moved {
            self.note_blocker(by);
        }
        self.messages.push(format!("Corner: {}", self.route_posture()));
    }

    /// Comma and period while routing: a smaller or larger corner arc.
    pub(super) fn route_arc(&mut self, by: f64) {
        let width = self.live.as_ref().map(|l| l.r.width()).or_else(|| self.live_pair.as_ref().map(|l| l.pair().size().0)).or_else(|| len(&self.opts.width)).unwrap_or(250_000);
        let now = self.opts.arc_radius.unwrap_or(width * 4);
        self.opts.arc_radius = Some(((now as f64 * by) as i64).max(width / 2));
        if !CORNER_IDS[self.opts.corner as usize % CORNER_IDS.len()].0.arcs() {
            self.messages.push("Arc radius applies to the arc corner styles: press Shift+Space for 45 or 90 degree with arc".into());
        }
        self.live_restyle();
        self.messages.push(format!("Corner: {}", self.route_posture()));
    }

    /// The corner style and which leg comes first, for the status bar and Properties.
    pub(super) fn route_posture(&self) -> String {
        let (corner, _) = CORNER_IDS[self.opts.corner as usize % CORNER_IDS.len()];
        let name = super::boardtools::CORNERS[self.opts.corner as usize % CORNER_IDS.len()];
        // Which of the two the head takes: Space, and carrying straight on, both decide it.
        let swapped = self.live.as_ref().map_or(self.opts.route_flip, |l| l.r.bend_swapped(l.prop.end));
        let lead = match (corner, swapped) {
            (Corner::Any, _) => return name.into(),
            (Corner::D90 | Corner::Arc90, false) => "across first",
            (Corner::D90 | Corner::Arc90, true) => "up/down first",
            (_, false) => "diagonal first",
            (_, true) => "straight first",
        };
        let arc = match (corner.arcs(), self.opts.arc_radius) {
            (true, Some(r)) => format!(", radius {}", super::panels::len_text(r, self.units_mm)),
            _ => String::new(),
        };
        format!("{name}, {lead}{arc}")
    }

    /// The corner style chosen in Properties, as Shift+Space cycles it.
    pub(super) fn set_route_corner(&mut self, corner: u8) {
        self.opts.corner = corner % super::boardtools::CORNERS.len() as u8;
        self.messages.push(format!("Corner mode: {}", self.route_posture()));
        self.live_restyle();
    }

    /// The conflict mode chosen in Properties, as Shift+R cycles it.
    pub(super) fn set_route_mode(&mut self, mode: u8) {
        self.opts.route_mode = mode % MODES.len() as u8;
        self.messages.push(format!("Routing conflict mode: {}", MODES[self.opts.route_mode as usize].2));
        if self.drag.is_some() {
            (self.drag_view, self.opts.drag_refused, self.opts.drag_feedback) = (None, None, None);
        }
        self.live_restyle();
    }

    /// Shift+R: walkaround, push obstacles, hug and push, stop at the first obstacle, ignore obstacles.
    pub(super) fn cycle_route_mode(&mut self) {
        self.set_route_mode((self.opts.route_mode + 1) % MODES.len() as u8);
    }

    /// The mode or corner style changed: route again from the start with the new options.
    pub(super) fn live_restyle(&mut self) {
        self.pair_restyle();
        if let Some(l) = &self.live {
            let stops = l.stops.clone();
            self.live_replay(stops);
        }
    }

    /// The route so far and the head to the cursor, plus what it pushes aside.
    pub(super) fn live_draw(&self, p: &egui::Painter, xf: &view::Xf) {
        let Some(l) = &self.live else { return };
        draw_copper(p, xf, self.copper_count(), &l.prop, |c| c.gamma_multiply(0.85));
        draw_pushed(p, xf, &l.prop.moved);
        // The posture beside the head, as Altium's heads-up display shows it.
        p.text(xf.p(l.prop.end) + egui::vec2(14.0, -14.0), egui::Align2::LEFT_BOTTOM, self.route_posture(), egui::FontId::proportional(11.0), on_board(Color32::from_gray(220)));
        if !l.prop.reached {
            draw_stuck(p, xf.p(l.prop.end));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DocKind, Shell, tools::{Click, Tool}};
    use coppercraft_model::geom::{BoardPlacement, Point, pt};
    use coppercraft_model::pcb;
    use serde_json::json;

    fn p(x: f64, y: f64) -> Point {
        pt((x * 1e6) as i64, (y * 1e6) as i64)
    }

    fn shell() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
        s.dispatch("pcb.route.interactive");
        assert!(matches!(s.tool, Tool::Route { .. }));
        s
    }

    fn items(s: &Shell) -> Vec<pcb::Kind> {
        s.session.project.boards[0].items.iter().map(|i| i.kind.clone()).collect()
    }

    fn run(s: &mut Shell, id: &str, v: serde_json::Value) {
        s.session.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"));
    }

    fn pad(s: &mut Shell, x: f64, y: f64, net: &str) {
        run(s, "pcb.place.pad", json!({"board": 0, "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.4mm", "0.4mm"], "shape": "round", "net": net}));
    }

    fn gnd(s: &mut Shell, a: [f64; 2], b: [f64; 2]) {
        let at = |q: [f64; 2]| [format!("{}mm", q[0]), format!("{}mm", q[1])];
        run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [at(a), at(b)], "width": "0.25mm", "net": "GND"}));
    }

    fn u3_pad4(s: &mut Shell, at: Point) {
        let gnd = s.session.project.boards[0].net("GND").expect("GND net");
        let (id, item) = (s.session.project.new_id(), s.session.project.new_id());
        let pad = pcb::Pad { name: "4".into(), at: Point::ZERO, angle: 0.0, layer: pcb::Layer::Copper(0), shape: pcb::PadShape::Round, size: pt(400_000, 400_000), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(gnd) };
        let footprint = pcb::Footprint { name: "TEST".into(), description: String::new(), items: vec![pcb::Item { id: item, origin: None, net: Some(gnd), kind: pcb::Kind::Pad(pad) }], bodies: vec![] };
        s.session.project.boards[0].components.push(pcb::Component { part: Default::default(), id, origin: None, designator: "U3".into(), placement: BoardPlacement { at, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
    }

    /// A pad at (10, 10) with its target at (11.7, 10): U3.4 and a wall between them, so the way
    /// found goes round the wall.
    fn boxed() -> Shell {
        let mut s = shell();
        pad(&mut s, 10.0, 10.0, "A");
        pad(&mut s, 11.7, 10.0, "A");
        gnd(&mut s, [11.15, 2.0], [11.15, 18.0]);
        u3_pad4(&mut s, p(10.6, 10.0));
        s
    }

    /// A 10 mm route with a wall across the middle, so the way round is twice as long.
    fn detour() -> Shell {
        let mut s = shell();
        pad(&mut s, 10.0, 10.0, "A");
        pad(&mut s, 20.0, 10.0, "A");
        gnd(&mut s, [15.0, 2.5], [15.0, 17.5]);
        s
    }

    #[test]
    fn a_way_much_longer_than_the_straight_distance_counts_as_no_way_and_names_the_blocker() {
        let mut s = boxed();
        s.live_click(p(10.0, 10.0), None);
        s.live_move(p(11.7, 10.0));
        let l = s.live.as_ref().expect("routing");
        assert!(!l.prop.reached, "the way round is no way: {:?}", l.prop.tracks);
        assert_eq!(s.notice, "blocked by Pad U3-4 (GND)");
        let way: f64 = l.prop.tracks.iter().map(|t| t.a.distance(t.b)).sum();
        assert!(way < 3_000_000.0, "the long way round is not drawn: {way}");
    }

    /// A click that stops short lays exactly the track that was shown.
    #[test]
    fn a_click_that_stops_short_lays_the_track_that_was_shown() {
        let mut s = boxed();
        s.live_click(p(10.0, 10.0), None);
        let to = p(11.7, 10.4);
        s.live_move(to);
        let shown: Vec<_> = s.live.as_ref().expect("routing").prop.tracks.iter().filter(|t| t.a != t.b).map(|t| (t.a, t.b)).collect();
        assert!(!shown.is_empty() && !s.live.as_ref().unwrap().prop.reached, "{shown:?}");
        s.live_click(to, None);
        s.live_finish();
        let gnd = s.session.project.boards[0].net("GND");
        let laid: Vec<_> = s.session.project.boards[0].items.iter().filter(|i| i.net != gnd).filter_map(|i| if let pcb::Kind::Track { a, b, .. } = &i.kind { Some((*a, *b)) } else { None }).collect();
        assert_eq!(laid, shown);
    }

    #[test]
    fn a_real_detour_of_twice_the_distance_is_still_offered() {
        let mut s = detour();
        s.live_click(p(10.0, 10.0), None);
        s.live_move(p(20.0, 10.0));
        let l = s.live.as_ref().expect("routing");
        assert!(l.prop.reached, "the way round is still offered: {:?}, {:?}", l.prop.tracks, s.notice);
        assert_eq!(s.notice, "");
        let way: f64 = l.prop.tracks.iter().map(|t| t.a.distance(t.b)).sum();
        assert!(way > 15_000_000.0, "it went round the wall: {way}");
    }

    #[test]
    fn clicking_by_hand_round_the_obstacle_still_routes() {
        let mut s = boxed();
        s.live_click(p(10.0, 10.0), None);
        for (at, copper) in [(p(10.0, 19.0), None), (p(11.7, 19.0), None), (p(11.7, 10.0), Some(Some("A".into())))] {
            s.live_move(at);
            s.live_click(at, copper);
        }
        assert!(s.live.is_none(), "the target pad finished the route: {:?}", s.messages.last());
        assert!(items(&s).iter().any(|k| matches!(k, pcb::Kind::Track { .. })), "a track was laid");
    }

    #[test]
    fn a_route_started_on_a_via_takes_its_net_not_a_nearer_neighbours() {
        let mut s = shell();
        let a = p(20.0, 20.0);
        let b = a + pt(400_000, 0);
        s.session.run("pcb.place.via", json!({"board": 0, "at": [a.x, a.y], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap();
        s.session.run("pcb.place.via", json!({"board": 0, "at": [b.x, b.y], "diameter": "0.1mm", "hole": "0.05mm", "net": "B"})).unwrap();
        // The pointer is on A's pad, nearer B's middle, which is within the snapping distance.
        let raw = a + pt(250_000, 0);
        s.tool_click(raw, Click::Left, 1_000);
        let r = s.live.as_ref().expect("a route started").route();
        assert_eq!(r.anchor(), a, "it starts at A's middle");
        assert_eq!(r.net().and_then(|n| s.session.project.boards[0].net_name(n)), Some("A"));
    }

    #[test]
    fn a_route_started_on_a_via_takes_its_net_over_a_pad_touching_it() {
        let mut s = shell();
        let a = p(20.0, 20.0);
        s.session.run("pcb.place.via", json!({"board": 0, "at": [a.x, a.y], "diameter": "0.6mm", "hole": "0.3mm", "net": "A"})).unwrap();
        s.session.run("pcb.place.pad", json!({"board": 0, "at": [a.x + 200_000, a.y], "size": ["1mm", "1mm"], "net": "B"})).unwrap();
        s.tool_click(a, Click::Left, 1_000);
        let r = s.live.as_ref().expect("a route started").route();
        assert_eq!(r.net().and_then(|n| s.session.project.boards[0].net_name(n)), Some("A"));
    }

    #[test]
    fn l_and_star_change_layer_with_a_via_while_routing() {
        let mut s = shell();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 20.0));
        // L: straight to the other side, with a via where the cursor was.
        assert!(s.tool_key("pcb.layer.flip"));
        let last = s.copper_count() as u8 - 1;
        assert_eq!(s.live.as_ref().map(|l| l.r.layer()), Some(pcb::Layer::Copper(last)));
        s.live_move(p(30.0, 30.0));
        // `*`: the next layer down, wrapping back to the top on a two-layer board.
        assert!(s.tool_key("pcb.layer.next_signal"));
        assert_eq!(s.live.as_ref().map(|l| l.r.layer()), Some(pcb::Layer::Copper((last + 1) % (last + 1))));
        s.live_move(p(40.0, 30.0));
        s.live_click(p(40.0, 30.0), None);
        s.live_finish();
        let k = items(&s);
        assert_eq!(k.iter().filter(|k| matches!(k, pcb::Kind::Via(_))).count(), 2, "{k:?}");
        assert!(k.iter().any(|k| matches!(k, pcb::Kind::Track { layer, .. } if *layer == pcb::Layer::Copper(last))), "a track on the bottom");
    }

    #[test]
    fn shift_space_cycles_the_corner_style_while_routing() {
        let mut s = shell();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 25.0));
        let before = s.opts.corner;
        assert!(s.tool_key("edit.cycle_corner_mode"));
        assert_eq!(s.opts.corner, (before + 1) % super::super::boardtools::CORNERS.len() as u8);
        // The route in hand was redrawn in the new style, still from its start.
        assert!(s.live.is_some());
    }

    /// Space while routing moves the bend of an off-diagonal track to its other end, the hint
    /// says which, and the committed track keeps the posture shown.
    #[test]
    fn space_flips_the_bend_while_routing_and_the_track_keeps_it() {
        let mut s = shell();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 25.0));
        let bends = |s: &Shell| s.live.as_ref().map(|l| l.prop.tracks.iter().skip(1).map(|t| t.a).collect::<Vec<_>>());
        assert_eq!(bends(&s), Some(vec![p(25.0, 25.0)]));
        assert!(s.route_posture().ends_with("diagonal first"), "{}", s.route_posture());
        assert!(s.tool_key("edit.rotate"));
        assert_eq!(bends(&s), Some(vec![p(25.0, 20.0)]));
        assert!(s.route_posture().ends_with("straight first"), "{}", s.route_posture());
        s.live_click(p(30.0, 25.0), None);
        s.live_finish();
        let mut ends: Vec<Point> = items(&s).into_iter().filter_map(|k| if let pcb::Kind::Track { a, b, .. } = k { Some(vec![a, b]) } else { None }).flatten().collect();
        ends.sort_by_key(|q| (q.x, q.y));
        ends.dedup();
        assert_eq!(ends, vec![p(20.0, 20.0), p(25.0, 20.0), p(30.0, 25.0)]);
    }

    #[test]
    fn shift_space_reaches_the_arc_styles_and_comma_period_size_the_arc() {
        let mut s = shell();
        s.live_click(p(20.0, 20.0), None);
        s.live_move(p(30.0, 25.0));
        assert!(s.tool_key("edit.cycle_corner_mode"));
        assert!(s.route_posture().starts_with("45 degree with arc"), "{}", s.route_posture());
        assert_eq!(s.live.as_ref().map(|l| l.prop.arcs.len()), Some(1));
        assert!(s.tool_key("pcb.route.arc_larger"));
        let big = s.opts.arc_radius.expect("a radius");
        assert!(s.tool_key("pcb.route.arc_smaller"));
        assert!(s.opts.arc_radius.expect("a radius") < big);
        s.tool_key("edit.cycle_corner_mode");
        s.tool_key("edit.cycle_corner_mode");
        assert!(s.route_posture().starts_with("90 degree with arc"), "{}", s.route_posture());
    }

    #[test]
    fn committing_a_route_glosses_clicks_in_a_straight_line_into_one_track() {
        let mut s = shell();
        s.live_click(p(20.0, 20.0), None);
        for x in [24.0, 27.0, 30.0] {
            s.live_move(p(x, 20.0));
            s.live_click(p(x, 20.0), None);
        }
        s.live_finish();
        let tracks: Vec<_> = items(&s).into_iter().filter(|k| matches!(k, pcb::Kind::Track { .. })).collect();
        assert_eq!(tracks.len(), 1, "{tracks:?}");
    }

    /// An internal plane cannot be routed on: the track starts on the signal layer nearest to it
    /// in the stack, whose tab comes forward, and a message says so (#812).
    #[test]
    fn a_route_started_on_an_internal_plane_goes_to_the_nearest_signal_layer() {
        use pcb::{Layer, LayerStack, StackKind, StackLayer};
        let sl = |layer| StackLayer { layer: Some(layer), name: format!("{layer:?}"), kind: if matches!(layer, Layer::Plane(_)) { StackKind::Plane } else { StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let copper = [Layer::Copper(0), Layer::Plane(0), Layer::Plane(1), Layer::Copper(3), Layer::Plane(2), Layer::Copper(5)];
        // Plane 3 has a signal layer on each side: the upper one, as from the top down.
        for (plane, to) in [(0, 0), (1, 3), (2, 3)] {
            let mut s = shell();
            s.session.project.boards[0].stack = LayerStack { layers: copper.map(sl).into() };
            let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
            super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, copper.len());
            s.active_layer = s.layers.iter().position(|l| l.id == Layer::Plane(plane)).unwrap();
            s.live_click(p(20.0, 20.0), None);
            assert_eq!(s.live.as_ref().map(|l| l.r.layer()), Some(Layer::Copper(to)), "from plane {plane}");
            assert_eq!(s.layers[s.active_layer].id, Layer::Copper(to), "from plane {plane}");
            let said = s.messages.last().map(|m| m.to_string()).unwrap_or_default();
            assert!(said.contains(&format!("Plane({plane}) is an internal plane")) && said.contains(&format!("routing on Copper({to})")), "{said}");
            s.live_move(p(30.0, 20.0));
            s.live_click(p(30.0, 20.0), None);
            s.live_finish();
            assert!(items(&s).iter().any(|k| matches!(k, pcb::Kind::Track { layer, .. } if *layer == Layer::Copper(to))), "from plane {plane}: {:?}", items(&s));
        }
    }

    /// A board made here numbers its planes with the rest of its copper. They cannot be routed on
    /// either, `*` steps over the planes of both kinds of board, and Properties offers none (#839).
    #[test]
    fn a_route_steps_over_internal_planes() {
        use pcb::{Layer, LayerStack, StackKind, StackLayer};
        for made_here in [true, false] {
            let row = |i: u8| {
                let plane = matches!(i, 1 | 2);
                let layer = if plane && !made_here { Layer::Plane(i - 1) } else { Layer::Copper(i) };
                StackLayer { layer: Some(layer), name: format!("L{}", i + 1), kind: if plane { StackKind::Plane } else { StackKind::Signal }, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None }
            };
            let mut s = shell();
            s.session.project.boards[0].stack = LayerStack { layers: (0..4).map(row).collect() };
            let tabs = crate::view::board_layers(&s.session.project.boards[0], &[]);
            super::super::sync_layers(&mut s.layers, &mut s.active_layer, tabs, 4);
            assert_eq!(s.route_layers().1.iter().map(|l| l.0).collect::<Vec<_>>(), [0, 3], "made here {made_here}");
            s.active_layer = 1;
            s.live_click(p(20.0, 20.0), None);
            assert_eq!(s.live.as_ref().map(|l| l.r.layer()), Some(Layer::Copper(0)), "made here {made_here}");
            for (x, to) in [(30.0, 3), (40.0, 0)] {
                s.live_move(p(x, 20.0));
                assert!(s.tool_key("pcb.layer.next_signal"));
                assert_eq!(s.live.as_ref().map(|l| l.r.layer()), Some(Layer::Copper(to)), "made here {made_here}: {:?}", s.messages.last());
            }
        }
    }

    #[test]
    fn changing_the_width_updates_what_blocks_the_route() {
        let mut s = shell();
        pad(&mut s, 10.0, 10.0, "A");
        pad(&mut s, 20.0, 10.0, "A");
        gnd(&mut s, [15.0, 10.75], [15.0, 70.0]);
        gnd(&mut s, [15.0, -50.0], [15.0, 9.25]);
        s.live_click(p(10.0, 10.0), None);
        s.live_move(p(20.0, 10.0));
        assert!(s.live.as_ref().is_some_and(|l| l.prop.reached) && s.notice.is_empty(), "{:?} {}", s.messages.last(), s.notice);
        s.opts.width = "2mm".into();
        s.route_width_typed();
        assert!(s.notice.starts_with("blocked by "), "the wider track no longer fits through the gap: {:?}", s.notice);
    }

    #[test]
    fn a_route_left_out_beside_copper_says_why() {
        let mut s = shell();
        let start = p(10.0, 10.0);
        s.session.run("pcb.place.pad", json!({"board": 0, "at": [start.x, start.y], "size": ["0.01mm", "0.01mm"], "name": "S", "net": "A", "layer": 0})).unwrap();
        let y = start.y + 50_000 + 125_000;
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[9_500_000, y], [10_500_000, y]], "width": "0.25mm"})).unwrap();
        let end = p(12.0, 10.0);
        s.live_click(start, None);
        s.live_move(end);
        s.live_click(end, None);
        s.live_finish();
        let routed = s.session.project.boards[0].items.iter().any(|i| i.net.is_some() && matches!(i.kind, pcb::Kind::Track { .. }));
        let said = s.messages.last().map(|m| m.to_string()).unwrap_or_default();
        assert!(!routed && said.starts_with("blocked by ") && said.contains("no track fits here"), "{said}");
    }
}
