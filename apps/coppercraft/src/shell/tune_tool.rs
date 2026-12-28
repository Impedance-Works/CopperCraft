//! Interactive Length Tuning (T,R), Interactive Diff Pair Length Tuning (T,I) and Interactive Skew
//! Tuning: click a track, move the mouse along it and meanders grow from the click towards the
//! cursor, on the side the cursor is; a second click commits them through `pcb.route.tune_length`.
//! Length tuning brings one net to the longest net under its MatchedLengths rule (else its pair
//! partner) unless a target is typed in Properties; diff pair tuning lengthens both nets of a pair
//! together on the clicked track and its partner beside it, keeping the gap; skew tuning brings the
//! shorter net of a pair up to its partner. A gauge by the cursor and in Properties shows length,
//! target and difference, green within the tolerance. Keys 1/2 lower/raise the amplitude, 3/4 the
//! gap, as in Altium.

use super::Shell;
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, Tool, len};
use crate::view::{self, on_board};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Board, NetId};
use egui::{Align2, Color32, FontId, Stroke, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;
use std::cell::RefCell;

const OK: Color32 = Color32::from_rgb(0x3C, 0xD0, 0x60);
const SHORT: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x30);
const MEANDER: Color32 = Color32::from_rgb(0xF0, 0xF0, 0xF0);

/// Which of the three tuning tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    /// One net to its target.
    #[default]
    Single,
    /// Both nets of a pair together, keeping the gap.
    Pair,
    /// The shorter net of a pair up to its partner.
    Skew,
}

/// The tool's state: its settings (kept while it is active) and the track being tuned.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Tune {
    pub mode: Mode,
    pub style: coppercraft_route::Style,
    pub corners: coppercraft_route::Corners,
    pub start: Option<Start>,
    /// Typed target length; empty takes it from the rules.
    pub target: String,
    /// How far a bump stands out; empty is four track widths.
    pub amplitude: String,
    /// Space between a bump's legs; empty is three track widths.
    pub gap: String,
    /// The last preview: the cursor it was made for and what it gave.
    pub(super) preview: RefCell<Option<(Point, Preview)>>,
}

/// The track clicked and what it is tuned to.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub board: usize,
    pub track: u64,
    pub net: NetId,
    pub at: Point,
    pub target: Coord,
    pub tolerance: Option<Coord>,
    /// Where the target came from ("MatchedLengths USB", "partner D-", "typed").
    pub source: String,
    pub before: Coord,
    /// The pair (name, partner net) for pair and skew tuning.
    pub pair: Option<(String, NetId)>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub(super) struct Preview {
    /// The clicked track's new path, then the partner's in pair tuning.
    paths: Vec<Vec<Point>>,
    width: Coord,
    after: Coord,
    /// The partner's length after pair tuning.
    partner: Option<Coord>,
    side: Option<i8>,
    error: Option<String>,
}

impl Tune {
    pub fn new(mode: Mode) -> Self {
        Self { mode, ..Default::default() }
    }
    /// The same settings with no track clicked (Esc or right-click mid-tune).
    pub fn dropped(&self) -> Self {
        Self { mode: self.mode, style: self.style, corners: self.corners, target: self.target.clone(), amplitude: self.amplitude.clone(), gap: self.gap.clone(), ..Default::default() }
    }
    pub fn name(&self) -> &'static str {
        match self.mode {
            Mode::Single => "Interactive Length Tuning",
            Mode::Pair => "Interactive Diff Pair Length Tuning",
            Mode::Skew => "Interactive Skew Tuning",
        }
    }
    /// Keys 1/2 lower/raise the amplitude and 3/4 the gap, by a track width each (half for the
    /// gap), from the value shown (typed, else the default). The new value, or None for other keys.
    pub fn step(&mut self, key: &str, width: Coord) -> Option<String> {
        let w = width.max(coppercraft_model::geom::mm(0.05));
        let (field, default, by, name) = match key {
            "1" | "2" => (&mut self.amplitude, self.style.default_amplitude(w as f64) as Coord, w, "Amplitude"),
            "3" | "4" => (&mut self.gap, 3 * w, w / 2, "Gap"),
            _ => return None,
        };
        let now = len(field).filter(|_| !field.trim().is_empty()).unwrap_or(default);
        let new = if matches!(key, "1" | "3") { (now - by).max(by) } else { now + by };
        *field = format!("{}mm", mm(new));
        *self.preview.borrow_mut() = None;
        Some(format!("{name} {} mm", mm(new)))
    }
}

/// What a net is tuned to.
#[derive(Debug, PartialEq)]
struct Target {
    length: Coord,
    tolerance: Option<Coord>,
    source: String,
    /// The pair (name, partner net), for pair and skew tuning.
    pair: Option<(String, NetId)>,
}

/// The length a net is tuned to: typed, else the longest under its MatchedLengths rule, else its
/// pair partner's (always the partner's for skew tuning). With its tolerance and where it came
/// from.
fn target_for(b: &Board, net: NetId, typed: &str, mode: Mode) -> Result<Target, String> {
    let name = b.net_name(net).unwrap_or("?");
    let pair = coppercraft_route::pairs(b).into_iter().find(|p| p.pos == net || p.neg == net);
    let partner = pair.as_ref().map(|p| (p.name.clone(), if p.pos == net { p.neg } else { p.pos }));
    if mode != Mode::Single && pair.is_none() {
        return Err(format!("{name} is not in a differential pair; Interactive Length Tuning (T,R) tunes a single net"));
    }
    let groups = coppercraft_drc::length_groups(b);
    let group = groups.iter().find_map(|g| Some((g, g.net(net)?)));
    let known = |g: &coppercraft_drc::LengthGroup, n: &coppercraft_drc::GroupNet| n.target.clone().map_err(|e| format!("MatchedLengths {} matches nets by delay, which is not known on this board: {e}; or type a Target in Properties (Tab)", g.rule));
    let pair_tol = pair.as_ref().and_then(|p| coppercraft_route::pair_rules(b, p, None).tolerance);
    let t = |length, tolerance, source: String| Target { length, tolerance, source, pair: partner.clone() };
    if mode == Mode::Skew
        && let Some((_, other)) = partner.clone()
    {
        // A rule in delay units says how long this net must be to take as long as its partner.
        let timed = groups.iter().filter(|g| g.by_delay && g.pair.is_some()).find_map(|g| Some((g, g.net(net)?)));
        let (length, tol) = match timed {
            Some((g, n)) => (known(g, n)?, n.tolerance),
            None => (coppercraft_drc::net_length(b, other), pair_tol),
        };
        return Ok(t(length, tol, format!("partner {}", b.net_name(other).unwrap_or("?"))));
    }
    if !typed.trim().is_empty() {
        let t = len(typed).ok_or_else(|| format!("target {typed} is not a length (type 25mm or 1000mil)"))?;
        let tol = group.and_then(|(_, n)| n.tolerance).or(pair_tol);
        return Ok(Target { length: t, tolerance: tol, source: "typed".into(), pair: partner });
    }
    if let Some((g, n)) = group {
        return Ok(t(known(g, n)?, n.tolerance, format!("MatchedLengths {}", g.rule)));
    }
    match &partner {
        Some((_, other)) if mode == Mode::Single => Ok(t(coppercraft_drc::net_length(b, *other), pair_tol, format!("partner {}", b.net_name(*other).unwrap_or("?")))),
        Some(_) => Err(format!("no MatchedLengths rule covers {name}: type a Target in Properties (Tab) for the pair to reach")),
        None => Err(format!("no MatchedLengths rule covers {name} and it has no pair partner: type a Target in Properties (Tab)")),
    }
}

/// The routed track nearest `at` within `tol` of its edge, on a layer `seen` lets through: (id, ends, width, net).
fn track_at(b: &Board, at: Point, tol: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<(u64, Point, Point, Coord, NetId)> {
    let mut best: Option<(f64, (u64, Point, Point, Coord, NetId))> = None;
    for i in &b.items {
        let (pcb::Kind::Track { layer, a, b: e, width }, Some(net)) = (&i.kind, i.net) else { continue };
        if !seen(*layer) {
            continue;
        }
        let d = view::seg_dist(at, *a, *e) - (*width / 2) as f64;
        if d <= tol as f64 && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, (i.id.0, *a, *e, *width, net)));
        }
    }
    best.map(|x| x.1)
}

fn mm(c: Coord) -> String {
    format!("{:.3}", c as f64 / 1e6)
}

impl Shell {
    /// Start a tuning tool from a menu or key. False for any other command.
    pub(super) fn tune_tool(&mut self, command: &str) -> bool {
        let mode = match command {
            "pcb.route.tune_length" | "pcb.route.length_tuning" | "pcb.tools.interactive_length_tuning" => Mode::Single,
            "pcb.route.diff_pair_length_tuning" | "pcb.route.interactive_diff_pair_length_tuning" | "pcb.tools.interactive_diff_pair_length_tuning" => Mode::Pair,
            "pcb.route.interactive_skew_tuning" | "pcb.tools.interactive_skew_tuning" => Mode::Skew,
            _ => return false,
        };
        if self.board_index().is_none() {
            return false;
        }
        // Switching between the three keeps the pattern settings.
        let mut t = match &self.tool {
            Tool::Tune(old) => Tune { mode, ..old.dropped() },
            _ => Tune::new(mode),
        };
        if mode == Mode::Skew {
            t.target.clear();
        }
        self.messages.push(format!("{}: click a track of the net to lengthen, move along it, click again to keep the bumps (Tab for settings)", t.name()));
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// A click with a tuning tool. False when the tool is not one.
    pub(super) fn tune_click(&mut self, at: Point, click: Click, tol: Coord) -> bool {
        let Tool::Tune(t) = &self.tool else { return false };
        let Some(board) = self.board_index() else { return true };
        if click != Click::Left {
            return true;
        }
        let mut t = (**t).clone();
        let b = &self.session.project.boards[board];
        match t.start.clone() {
            None => {
                let Some((track, _, _, _, net)) = track_at(b, at, tol, &|l| self.can_pick(l)) else {
                    self.messages.push(format!("{}: click a track of the net to tune", t.name()));
                    return true;
                };
                match target_for(b, net, &t.target, t.mode) {
                    Err(e) => self.messages.push(format!("{}: {e}", t.name())),
                    Ok(Target { length: target, tolerance, source, pair }) => {
                        let before = coppercraft_drc::net_length(b, net);
                        let name = b.net_name(net).unwrap_or("?").to_string();
                        if t.mode == Mode::Pair
                            && let Some((pn, other)) = &pair
                            && coppercraft_drc::net_length(b, *other) >= target
                        {
                            let o = b.net_name(*other).unwrap_or("?");
                            self.messages.push(format!("{}: {o} is already {} mm, not shorter than the {} mm target ({source}); pair tuning lengthens both nets of {pn}, so type a longer Target, or even them with Interactive Skew Tuning", t.name(), mm(coppercraft_drc::net_length(b, *other)), mm(target)));
                            return true;
                        }
                        if before >= target {
                            let fix = if t.mode == Mode::Pair { "type a longer Target" } else { "click the shorter net" };
                            self.messages.push(format!("{}: {name} is already {} mm, not shorter than its {} mm target ({source}); {fix}", t.name(), mm(before), mm(target)));
                            return true;
                        }
                        t.start = Some(Start { board, track, net, at, target, tolerance, source, before, pair });
                        *t.preview.borrow_mut() = None;
                    }
                }
            }
            Some(s) => {
                let side = self.tune_preview(&t, at).and_then(|p| p.side);
                let mut params = json!({"board": s.board, "net": b.net_name(s.net), "target": s.target, "item": s.track, "from": [s.at.x, s.at.y], "to": [at.x, at.y], "style": t.style.name(), "corners": t.corners.name()});
                match (&s.pair, t.mode) {
                    (Some((pn, _)), Mode::Pair) => params["pair"] = json!(pn),
                    (Some((_, other)), Mode::Skew) => {
                        params["match_to"] = json!(b.net_name(*other));
                        if let Some(o) = params.as_object_mut() {
                            o.remove("target");
                        }
                    }
                    _ => {}
                }
                if let Some(side) = side {
                    params["side"] = json!(if side > 0 { "left" } else { "right" });
                }
                for (k, v) in [("amplitude", &t.amplitude), ("spacing", &t.gap)] {
                    if let Some(x) = len(v).filter(|_| !v.trim().is_empty()) {
                        params[k] = json!(x);
                    }
                }
                let (name, tolerance) = (t.name(), s.tolerance);
                self.engine_job("pcb.route.tune_length", params, move |shell, r| {
                    let Some(r) = r else { return };
                    let mut said = vec![];
                    for d in r["tuned"].as_array().into_iter().flatten() {
                        let (after, target) = (d["after"].as_i64().unwrap_or(0), d["target"].as_i64().unwrap_or(0));
                        let within = tolerance.map_or(after == target, |tol| (target - after).abs() <= tol);
                        said.push(format!("{} is {} mm, {} the {} mm target", d["net"].as_str().unwrap_or("?"), mm(after), if within { "on" } else { "short of" }, mm(target)));
                    }
                    if let Some(m) = r["pair"]["mismatch"].as_i64() {
                        said.push(format!("{} differ by {} mm", r["pair"]["pair"].as_str().unwrap_or("the pair"), mm(m)));
                    }
                    shell.messages.push(format!("{name}: {}", said.join("; ")));
                });
                t.start = None;
                *t.preview.borrow_mut() = None;
            }
        }
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// The accordion for the cursor at `at` (cached per cursor point).
    fn tune_preview(&self, t: &Tune, at: Point) -> Option<Preview> {
        let s = t.start.as_ref()?;
        if let Some((p, v)) = &*t.preview.borrow()
            && *p == at
        {
            return Some(v.clone());
        }
        let b = self.session.project.boards.get(s.board)?;
        let (a, e, width) = b.items.iter().find(|i| i.id.0 == s.track).and_then(|i| if let pcb::Kind::Track { a, b, width, .. } = i.kind { Some((a, b, width)) } else { None })?;
        // The side of the track the cursor is on, once it is clearly off the centreline.
        let cross = (e.x - a.x) as f64 * (at.y - a.y) as f64 - (e.y - a.y) as f64 * (at.x - a.x) as f64;
        let off = cross / a.distance(e).max(1.0);
        let side = (off.abs() > width as f64).then_some(if off > 0.0 { 1 } else { -1 });
        let opt = |v: &str| len(v).filter(|_| !v.trim().is_empty());
        let opts = coppercraft_route::TuneOptions { target: s.target, amplitude: opt(&t.amplitude), spacing: opt(&t.gap), style: t.style, corners: t.corners, along: Some(coppercraft_route::Along { track: coppercraft_model::Id(s.track), from: s.at, to: at, side }) };
        let path = |r: &coppercraft_route::Tuned| r.replace.first().map(|x| x.1.iter().flat_map(|p| p.chords(1000)).collect::<Vec<_>>()).unwrap_or_default();
        let v = match (&s.pair, t.mode) {
            (Some((_, other)), Mode::Pair) => match coppercraft_route::tune_pair(b, s.net, *other, &opts) {
                Ok(r) => {
                    let (mine, theirs): (Vec<_>, Vec<_>) = r.iter().partition(|x| x.net == s.net);
                    let paths = mine.iter().chain(&theirs).map(|x| path(x)).collect();
                    Preview { paths, width, after: mine.first().map_or(s.before, |x| x.after), partner: theirs.first().map(|x| x.after), side, error: None }
                }
                Err(e) => Preview { width, after: s.before, partner: Some(coppercraft_drc::net_length(b, *other)), side, error: Some(e), ..Default::default() },
            },
            _ => match coppercraft_route::tune_length(b, s.net, &opts) {
                Ok(r) => Preview { paths: vec![path(&r)], width, after: r.after, side, ..Default::default() },
                Err(e) => Preview { width, after: s.before, side, error: Some(e), ..Default::default() },
            },
        };
        *t.preview.borrow_mut() = Some((at, v.clone()));
        Some(v)
    }

    /// Preview: the track under the cursor, or the growing accordion and the length gauge.
    pub(super) fn tune_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::Tune(t) = &self.tool else { return false };
        let c = xf.p(at);
        p.line_segment([c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)], Stroke::new(1.0, on_board(Color32::WHITE)));
        p.line_segment([c - vec2(0.0, 6.0), c + vec2(0.0, 6.0)], Stroke::new(1.0, on_board(Color32::WHITE)));
        let Some(board) = self.board_index() else { return true };
        let Some(b) = self.session.project.boards.get(board) else { return true };
        let Some(s) = &t.start else {
            if let Some((_, a, e, w, _)) = track_at(b, at, (6.0 / xf.zoom * view::NM_PER_MIL) as Coord, &|l| self.can_pick(l)) {
                p.line_segment([xf.p(a), xf.p(e)], Stroke::new(xf.len(w).max(2.0), on_board(Color32::from_rgba_unmultiplied(0xF0, 0xF0, 0xF0, 90))));
            }
            return true;
        };
        let Some(v) = self.tune_preview(t, at) else { return true };
        for path in v.paths.iter().filter(|x| x.len() > 1) {
            p.add(egui::Shape::line(path.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(v.width).max(1.5), on_board(MEANDER))));
        }
        p.circle_stroke(xf.p(s.at), 4.0, Stroke::new(1.5, on_board(MEANDER)));
        let diff = v.after - s.target;
        let ok = s.tolerance.map_or(diff == 0, |tol| diff.abs() <= tol);
        let col = if ok { OK } else { SHORT };
        let name = b.net_name(s.net).unwrap_or("?");
        let mut text = format!("{name}  {} / {} mm  {}{}", mm(v.after), mm(s.target), if diff >= 0 { "+" } else { "" }, mm(diff));
        if let (Some(l), Some((_, other))) = (v.partner, &s.pair) {
            text += &format!("\n{}  {} mm", b.net_name(*other).unwrap_or("?"), mm(l));
        }
        let font = FontId::monospace(12.0);
        let galley = p.layout_no_wrap(text, font, col);
        let at_px = c + vec2(16.0, 14.0);
        let rect = egui::Rect::from_min_size(at_px, galley.size() + vec2(10.0, 6.0));
        p.rect_filled(rect, 3.0, Color32::from_black_alpha(200));
        p.rect_stroke(rect, 3.0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
        p.galley(at_px + vec2(5.0, 3.0), galley, col);
        if let Some(e) = &v.error {
            p.text(rect.left_bottom() + vec2(0.0, 4.0), Align2::LEFT_TOP, e, FontId::proportional(11.0), on_board(SHORT));
        }
        true
    }

    /// Properties for a tuning tool: the gauge, the target and the pattern. False when the tool
    /// is not one.
    pub(super) fn tune_props(&mut self, ui: &mut egui::Ui) -> bool {
        let Tool::Tune(t) = &self.tool else { return false };
        let mut t = (**t).clone();
        let focus = std::mem::take(&mut self.opts.focus);
        let mm = self.units_mm;
        let name = t.name().trim_start_matches("Interactive ");
        let next = if t.start.is_some() {
            "Move along the track to grow the meanders, then click to keep them or right-click to drop them."
        } else {
            match t.mode {
                Mode::Single => "Click a track of the net to lengthen.",
                Mode::Pair => "Click a track of a routed pair: both nets grow together beside it.",
                Mode::Skew => "Click a track of the shorter net of a pair to bring it up to its partner.",
            }
        };
        tool_rows::panel(ui, name, next, |ui| {
            if let Some(s) = &t.start
                && let Some(b) = self.session.project.boards.get(s.board)
            {
                let (after, partner) = t.preview.borrow().as_ref().map_or((s.before, None), |(_, v)| (v.after, v.partner));
                let diff = after - s.target;
                let ok = s.tolerance.map_or(diff == 0, |tol| diff.abs() <= tol);
                let ink = Tokens::get().text;
                rows::section(ui, |ui| {
                    rows::say(ui, "Net", "", b.net_name(s.net).unwrap_or("?"), ink);
                    rows::say(ui, "Length", "", &super::panels::len_text(after, mm), ink);
                    if let (Some(l), Some((_, other))) = (partner, &s.pair) {
                        rows::say(ui, "Partner", "", &format!("{} {}", b.net_name(*other).unwrap_or("?"), super::panels::len_text(l, mm)), ink);
                    }
                    rows::say(ui, "Target", &format!("From {}", s.source), &super::panels::len_text(s.target, mm), ink);
                    rows::say(ui, "Difference", "How far the net is from its length to reach", &format!("{}{}", if diff >= 0 { "+" } else { "" }, super::panels::len_text(diff, mm)), if ok { OK } else { SHORT });
                    rows::say(ui, "Tolerance", "The allowed difference", &s.tolerance.map_or("None (exact)".to_string(), |x| super::panels::len_text(x, mm)), ink);
                });
            }
            if t.mode != Mode::Skew {
                rows::section(ui, |ui| {
                    rows::heading(ui, "Length");
                    tool_rows::length_focus(ui, "Target", "The length to reach", &mut t.target, "From rules", mm, focus);
                    rows::note(ui, "Leave empty to match the longest net of the same rule.");
                });
            }
            rows::section(ui, |ui| {
                rows::heading(ui, "Pattern");
                let mut style = t.style;
                rows::row(ui, "Style", "How the bumps are shaped", |ui| {
                    let choices = coppercraft_route::Style::ALL.map(|s| (s, title(s), match s {
                        coppercraft_route::Style::Accordion => "Bumps side by side",
                        coppercraft_route::Style::Trombone => "One wide U, as high as needed",
                        coppercraft_route::Style::Sawtooth => "Teeth",
                    }));
                    if let Some(s) = rows::segmented(ui, ui.available_width(), style, &choices) {
                        style = s;
                    }
                });
                t.style = style;
                let mut corners = t.corners;
                rows::row(ui, "Corners", "How the bumps turn at their corners", |ui| {
                    let choices = coppercraft_route::Corners::ALL.map(|c| (c, corners_title(c), match c {
                        coppercraft_route::Corners::Rounded => "Arcs, with smaller ones where there is little room",
                        coppercraft_route::Corners::Lines => "45 degree lines",
                        coppercraft_route::Corners::Square => "Square corners",
                    }));
                    if let Some(c) = rows::segmented(ui, ui.available_width(), corners, &choices) {
                        corners = c;
                    }
                });
                t.corners = corners;
                let amp_hint = if t.style == coppercraft_route::Style::Trombone { "10 x width" } else { "4 x width" };
                tool_rows::length(ui, "Amplitude", "How far a bump stands out. Keys 1 and 2 change it", &mut t.amplitude, amp_hint, mm);
                tool_rows::length(ui, "Gap", "Space between a bump's legs. Keys 3 and 4 change it", &mut t.gap, "3 x width", mm);
            });
        });
        let Tool::Tune(cur) = &self.tool else { return true };
        if (cur.target.as_str(), cur.amplitude.as_str(), cur.gap.as_str(), cur.style, cur.corners) != (t.target.as_str(), t.amplitude.as_str(), t.gap.as_str(), t.style, t.corners) {
            *t.preview.borrow_mut() = None;
            if cur.target != t.target {
                // A new typed target applies to the track already clicked.
                if let Some(s) = t.start.as_mut()
                    && let Some(b) = self.session.project.boards.get(s.board)
                    && let Ok(x) = target_for(b, s.net, &t.target, t.mode)
                {
                    (s.target, s.tolerance, s.source) = (x.length, x.tolerance, x.source);
                }
            }
        }
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// Keys 1-4 while a tuning tool runs: amplitude and gap. False for other keys or tools.
    pub(super) fn tune_key(&mut self, key: &str) -> bool {
        let Tool::Tune(t) = &mut self.tool else { return false };
        let width = t.start.as_ref().and_then(|s| self.session.project.boards.get(s.board)?.items.iter().find(|i| i.id.0 == s.track)).and_then(|i| if let pcb::Kind::Track { width, .. } = i.kind { Some(width) } else { None });
        let Some(said) = t.step(key, width.unwrap_or(coppercraft_model::geom::mm(0.2))) else { return false };
        let name = t.name();
        self.messages.push(format!("{name}: {said}"));
        true
    }
}

fn title(s: coppercraft_route::Style) -> &'static str {
    match s {
        coppercraft_route::Style::Accordion => "Accordion",
        coppercraft_route::Style::Trombone => "Trombone",
        coppercraft_route::Style::Sawtooth => "Sawtooth",
    }
}

fn corners_title(c: coppercraft_route::Corners) -> &'static str {
    match c {
        coppercraft_route::Corners::Rounded => "Rounded",
        coppercraft_route::Corners::Lines => "45 degrees",
        coppercraft_route::Corners::Square => "Square",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{mm as nm, pt};

    #[test]
    fn the_track_under_the_cursor_is_found_by_its_edge() {
        let mut b = Board { nets: vec![pcb::Net { name: "D+".into() }], ..Default::default() };
        b.items.push(pcb::Item { id: coppercraft_model::Id(7), origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(nm(10.0), 0), width: nm(0.2) } }.into());
        assert_eq!(track_at(&b, pt(nm(5.0), nm(0.15)), nm(0.1), &|_| true).map(|x| x.0), Some(7));
        assert!(track_at(&b, pt(nm(5.0), nm(0.5)), nm(0.1), &|_| true).is_none());
        let e = target_for(&b, NetId(0), "", Mode::Single).unwrap_err();
        assert!(e.contains("type a Target"), "{e}");
        assert_eq!(target_for(&b, NetId(0), "12mm", Mode::Single).unwrap().length, nm(12.0));
        for m in [Mode::Pair, Mode::Skew] {
            assert!(target_for(&b, NetId(0), "", m).unwrap_err().contains("not in a differential pair"));
        }
    }

    #[test]
    fn keys_1_to_4_step_the_amplitude_and_gap() {
        let mut t = Tune::new(Mode::Pair);
        assert_eq!(t.step("2", nm(0.2)).as_deref(), Some("Amplitude 1.000 mm"));
        assert_eq!(t.amplitude, "1.000mm");
        t.step("1", nm(0.2));
        t.step("1", nm(0.2));
        assert_eq!(t.amplitude, "0.600mm");
        t.step("3", nm(0.2));
        assert_eq!(t.gap, "0.500mm");
        t.step("4", nm(0.2));
        assert_eq!(t.gap, "0.600mm");
        assert_eq!(t.step("5", nm(0.2)), None);
        for _ in 0..20 {
            t.step("1", nm(0.2));
        }
        assert_eq!(t.amplitude, "0.200mm", "never below one step");
    }
}
