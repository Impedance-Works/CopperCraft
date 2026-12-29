//! Interactive Length Tuning (T,R), Interactive Diff Pair Length Tuning (T,I) and Interactive Skew
//! Tuning: click a track, move the mouse along it and meanders grow from the click towards the
//! cursor, on the side the cursor is; a second click commits them through `pcb.route.tune_length`.
//! Length tuning brings one net to the longest net under its MatchedLengths rule (else its pair
//! partner) unless a target is typed in Properties; diff pair tuning lengthens both nets of a pair
//! together on the clicked track and its partner beside it, keeping the gap; skew tuning brings the
//! shorter net of a pair up to its partner. A gauge by the cursor and in Properties shows length,
//! target and difference, green within the tolerance. Keys 1/2 lower/raise the amplitude, 3/4 the
//! gap, Space cycles the corner style, comma/full stop the miter and S toggles Single Side.

use super::Shell;
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, Tool, len};
use crate::view::{self, on_board};
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::tuning::TuningCorners;
use egui::{Align2, Color32, FontId, Stroke, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;
use std::cell::RefCell;

const OK: Color32 = Color32::from_rgb(0x3C, 0xD0, 0x60);
const SHORT: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x30);
const MEANDER: Color32 = Color32::from_rgb(0xF0, 0xF0, 0xF0);
const PATTERN_CORNERS: [TuningCorners; 4] = [TuningCorners::Rounded, TuningCorners::MiteredArcs, TuningCorners::MiteredLines, TuningCorners::Square];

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
#[derive(Clone, Debug, PartialEq)]
pub struct Tune {
    pub mode: Mode,
    pub style: coppercraft_route::Style,
    pub corners: TuningCorners,
    /// How much of each cut corner is taken off, in percent of the distance between legs.
    pub miter: f64,
    /// Keep the bumps on one side of the track; off alternates them where there is room.
    pub single_side: bool,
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

impl Default for Tune {
    fn default() -> Self {
        let form = coppercraft_route::PatternOptions::default();
        Self { mode: Mode::default(), style: Default::default(), corners: form.corners, miter: form.miter, single_side: form.single_side, start: None, target: String::new(), amplitude: String::new(), gap: String::new(), preview: RefCell::new(None) }
    }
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
        Self { mode: self.mode, style: self.style, corners: self.corners, miter: self.miter, single_side: self.single_side, target: self.target.clone(), amplitude: self.amplitude.clone(), gap: self.gap.clone(), ..Default::default() }
    }
    /// The pattern options both the preview and placement use.
    fn form(&self) -> coppercraft_route::PatternOptions {
        coppercraft_route::PatternOptions { single_side: self.single_side, corners: self.corners, miter: self.miter }
    }
    pub fn name(&self) -> &'static str {
        match self.mode {
            Mode::Single => "Interactive Length Tuning",
            Mode::Pair => "Interactive Diff Pair Length Tuning",
            Mode::Skew => "Interactive Skew Tuning",
        }
    }
    /// Keys 1/2 lower/raise the amplitude and 3/4 the gap, by a track width each (half for the
    /// gap), from the value shown (typed, else the default); Space cycles the corner style,
    /// comma/full stop lower/raise the miter and S toggles Single Side. The new value, or None
    /// for other keys.
    pub fn step(&mut self, key: &str, width: Coord) -> Option<String> {
        let key = key.to_ascii_uppercase();
        let key = key.as_str();
        match key {
            "SPACE" | "C" => {
                let i = PATTERN_CORNERS.iter().position(|c| *c == self.corners).unwrap_or(0);
                self.corners = PATTERN_CORNERS[(i + 1) % PATTERN_CORNERS.len()];
                *self.preview.borrow_mut() = None;
                return Some(format!("Corners {}", tuning_corners_title(self.corners)));
            }
            "," | "COMMA" | "." | "PERIOD" => {
                let down = matches!(key, "," | "COMMA");
                let now = self.miter.clamp(0.0, TuningCorners::MOST);
                let new = if down { (now - 10.0).max(0.0) } else { (now + 10.0).min(TuningCorners::MOST) };
                self.miter = new;
                if new > 0.0 {
                    self.corners = match self.corners {
                        TuningCorners::Rounded => TuningCorners::MiteredArcs,
                        TuningCorners::Square => TuningCorners::MiteredLines,
                        c => c,
                    };
                }
                *self.preview.borrow_mut() = None;
                return Some(format!("Miter {}%", new.round() as i64));
            }
            "S" => {
                self.single_side = !self.single_side;
                *self.preview.borrow_mut() = None;
                return Some(format!("Single Side {}", if self.single_side { "On" } else { "Off" }));
            }
            _ => {}
        }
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

/// The `pcb.route.tune_length` params for a commit, with the same pattern options preview uses.
fn tune_params(b: &Board, t: &Tune, s: &Start, at: Point, side: Option<i8>) -> serde_json::Value {
    let mut params = json!({
        "board": s.board, "net": b.net_name(s.net), "target": s.target, "item": s.track,
        "from": [s.at.x, s.at.y], "to": [at.x, at.y], "style": t.style.name(),
        "corners": tuning_corners_name(t.corners), "miter": t.miter, "single_side": t.single_side,
    });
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
    params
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
                let params = tune_params(b, &t, &s, at, side);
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
        let opts = coppercraft_route::TuneOptions { target: s.target, amplitude: opt(&t.amplitude), spacing: opt(&t.gap), style: t.style, corners: t.corners.into(), along: Some(coppercraft_route::Along { track: coppercraft_model::Id(s.track), from: s.at, to: at, side }) };
        let form = t.form();
        let path = |r: &coppercraft_route::Tuned| r.replace.first().map(|x| x.1.iter().flat_map(|p| p.chords(1000)).collect::<Vec<_>>()).unwrap_or_default();
        let v = match (&s.pair, t.mode) {
            (Some((_, other)), Mode::Pair) => match coppercraft_route::tune_pair_with(b, s.net, *other, &opts, &form) {
                Ok(r) => {
                    let (mine, theirs): (Vec<_>, Vec<_>) = r.iter().partition(|x| x.net == s.net);
                    let paths = mine.iter().chain(&theirs).map(|x| path(x)).collect();
                    Preview { paths, width, after: mine.first().map_or(s.before, |x| x.after), partner: theirs.first().map(|x| x.after), side, error: None }
                }
                Err(e) => Preview { width, after: s.before, partner: Some(coppercraft_drc::net_length(b, *other)), side, error: Some(e), ..Default::default() },
            },
            _ => {
                let tuned = if opts.amplitude.is_none() && opts.spacing.is_none() {
                    coppercraft_route::tune_fitted_with(b, s.net, &opts, &form).map(|(r, _)| r)
                } else {
                    coppercraft_route::tune_length_with(b, s.net, &opts, &form)
                };
                match tuned {
                    Ok(r) => Preview { paths: vec![path(&r)], width, after: r.after, side, ..Default::default() },
                    Err(e) => Preview { width, after: s.before, side, error: Some(e), ..Default::default() },
                }
            }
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
                rows::row(ui, "Corners", "How the bumps turn at their corners. Space cycles the corner style", |ui| {
                    let choices = PATTERN_CORNERS.map(|c| (c, tuning_corners_title(c), match c {
                        TuningCorners::Rounded => "Arcs, with smaller ones where there is little room",
                        TuningCorners::MiteredArcs => "Arcs cut back by the miter",
                        TuningCorners::MiteredLines => "45 degree lines cut back by the miter",
                        TuningCorners::Square => "Square corners",
                    }));
                    if let Some(c) = rows::segmented(ui, ui.available_width(), corners, &choices) {
                        corners = c;
                    }
                });
                t.corners = corners;
                rows::row(ui, "Miter", "How much of each cut corner is taken off, in percent. Comma and full stop change it", |ui| {
                    rows::number(ui, egui::DragValue::new(&mut t.miter).range(0.0..=TuningCorners::MOST).speed(1.0).suffix("%"));
                });
                let amp_hint = if t.style == coppercraft_route::Style::Trombone { "10 x width" } else { "4 x width" };
                tool_rows::length(ui, "Amplitude", "How far a bump stands out. Keys 1 and 2 change it", &mut t.amplitude, amp_hint, mm);
                tool_rows::length(ui, "Gap", "Space between a bump's legs. Keys 3 and 4 change it", &mut t.gap, "3 x width", mm);
                if let Some(on) = rows::toggle(ui, "Single Side", "Keep every bump on one side of the track. Off alternates them where there is room. S toggles it", t.single_side) {
                    t.single_side = on;
                }
            });
        });
        let Tool::Tune(cur) = &self.tool else { return true };
        if (cur.target.as_str(), cur.amplitude.as_str(), cur.gap.as_str(), cur.style, cur.corners, cur.miter, cur.single_side) != (t.target.as_str(), t.amplitude.as_str(), t.gap.as_str(), t.style, t.corners, t.miter, t.single_side) {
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

    /// Keys while a tuning tool runs: amplitude, gap, corners, miter and Single Side. False for other keys or tools.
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

fn tuning_corners_title(c: TuningCorners) -> &'static str {
    match c {
        TuningCorners::Rounded => "Rounded",
        TuningCorners::MiteredArcs => "Mitered arcs",
        TuningCorners::MiteredLines => "45 degrees",
        TuningCorners::Square => "Square",
    }
}

fn tuning_corners_name(c: TuningCorners) -> &'static str {
    match c {
        TuningCorners::Rounded => "rounded",
        TuningCorners::MiteredArcs => "mitered_arcs",
        TuningCorners::MiteredLines => "mitered_lines",
        TuningCorners::Square => "square",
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
        let e = target_for(&b, NetId(0), "12x", Mode::Single).unwrap_err();
        assert!(e.contains("not a length"), "{e}");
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

    fn shell_with_track() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).expect("new project has a board");
        s.units_mm = true;
        for (name, x) in [("a", "0mm"), ("b", "40mm")] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "0mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["40mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s
    }

    fn set_tune(s: &mut Shell, f: impl FnOnce(&mut Tune)) {
        assert!(s.tune_tool("pcb.route.tune_length"));
        match &mut s.tool {
            Tool::Tune(t) => f(t),
            _ => panic!("the tuning tool did not start"),
        }
    }

    fn tool_tune(s: &Shell) -> Tune {
        match &s.tool {
            Tool::Tune(t) => (**t).clone(),
            _ => panic!("the tuning tool is not active"),
        }
    }

    #[test]
    fn tuning_shortcuts_step_corners_miter_and_single_side() {
        let mut t = Tune::new(Mode::Single);
        assert_eq!((t.corners, t.miter, t.single_side), (TuningCorners::Rounded, 50.0, true));
        assert_eq!(t.step("Space", nm(0.2)).as_deref(), Some("Corners Mitered arcs"));
        assert_eq!(t.corners, TuningCorners::MiteredArcs);
        assert_eq!(t.step("Space", nm(0.2)).as_deref(), Some("Corners 45 degrees"));
        assert_eq!(t.corners, TuningCorners::MiteredLines);
        assert_eq!(t.step("C", nm(0.2)).as_deref(), Some("Corners Square"));
        assert_eq!(t.corners, TuningCorners::Square);
        assert_eq!(t.step("Space", nm(0.2)).as_deref(), Some("Corners Rounded"));
        assert_eq!(t.step("S", nm(0.2)).as_deref(), Some("Single Side Off"));
        assert!(!t.single_side);
        assert_eq!(t.step("s", nm(0.2)).as_deref(), Some("Single Side On"));
        assert!(t.single_side);
        assert_eq!(t.step(",", nm(0.2)).as_deref(), Some("Miter 40%"));
        assert_eq!(t.miter, 40.0);
        assert_eq!(t.corners, TuningCorners::MiteredArcs);
        assert_eq!(t.step(".", nm(0.2)).as_deref(), Some("Miter 50%"));
        assert_eq!(t.miter, 50.0);
        assert_eq!(t.step("2", nm(0.2)).as_deref(), Some("Amplitude 1.000 mm"));
        assert_eq!(t.amplitude, "1.000mm");
        t.step("1", nm(0.2));
        t.step("1", nm(0.2));
        assert_eq!(t.amplitude, "0.600mm");
        t.step("3", nm(0.2));
        assert_eq!(t.gap, "0.500mm");
        t.step("4", nm(0.2));
        assert_eq!(t.gap, "0.600mm");

        let mut s = shell_with_track();
        set_tune(&mut s, |_| {});
        assert!(s.press_text("Space").is_none());
        assert_eq!(tool_tune(&s).corners, TuningCorners::MiteredArcs);
        assert!(s.press_text("S").is_none());
        assert!(!tool_tune(&s).single_side);
    }

    #[test]
    fn preview_and_placement_use_the_same_pattern_options() {
        let (from, to) = (pt(nm(2.0), 0), pt(nm(38.0), 0));
        for (corners, miter, single_side, amplitude, gap) in [
            (TuningCorners::MiteredLines, 25.0, false, "1.4mm", "0.8mm"),
            (TuningCorners::MiteredArcs, 35.0, false, "1.4mm", "0.8mm"),
            (TuningCorners::Rounded, 50.0, true, "", ""),
        ] {
            let mut s = shell_with_track();
            set_tune(&mut s, |t| {
                t.style = coppercraft_route::Style::Sawtooth;
                t.corners = corners;
                t.miter = miter;
                t.single_side = single_side;
                t.target = "42mm".into();
                t.amplitude = amplitude.into();
                t.gap = gap.into();
            });
            assert!(s.tune_click(from, Click::Left, nm(0.5)));
            let t = tool_tune(&s);
            assert!(t.start.is_some(), "{corners:?}: {:?}", s.messages.last());
            let pv = s.tune_preview(&t, to).expect("the preview");
            assert!(pv.error.is_none(), "{corners:?}: {:?}", pv.error);
            assert!(!pv.paths.is_empty(), "{corners:?}");
            let start = t.start.clone().expect("the start");
            let params = tune_params(&s.session.project.boards[0], &t, &start, to, pv.side);
            assert_eq!(params["corners"], json!(tuning_corners_name(corners)), "{corners:?}");
            assert_eq!(params["miter"], json!(miter), "{corners:?}");
            assert_eq!(params["single_side"], json!(single_side), "{corners:?}");
            assert_eq!(params["style"], json!("sawtooth"), "{corners:?}");
            assert!(s.tune_click(to, Click::Left, nm(0.5)));
            let b = &s.session.project.boards[0];
            let net = b.net("A").expect("net A");
            assert_eq!(b.tunings.len(), 1, "{corners:?}: {:?}", s.messages.last());
            let got = &b.tunings[0].settings;
            assert_eq!((got.style, got.corners, got.miter, got.single_side), (coppercraft_model::tuning::TuningStyle::Sawtooth, corners, miter, single_side), "{corners:?}");
            if !amplitude.is_empty() {
                assert_eq!((got.amplitude, got.space), (len(amplitude).unwrap(), len(gap).unwrap()), "{corners:?}");
            }
            let placed = coppercraft_drc::net_length(b, net);
            assert!((placed - pv.after).abs() <= 1_000, "{corners:?}: preview {} placed {}", pv.after, placed);
        }
    }

    #[test]
    fn preview_and_placement_refuse_an_out_of_range_miter() {
        let mut s = shell_with_track();
        set_tune(&mut s, |t| {
            t.corners = TuningCorners::MiteredLines;
            t.miter = 60.0;
            t.target = "42mm".into();
            t.amplitude = "1.4mm".into();
            t.gap = "0.8mm".into();
        });
        let (from, to) = (pt(nm(2.0), 0), pt(nm(38.0), 0));
        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        let t = tool_tune(&s);
        let pv = s.tune_preview(&t, to).expect("a preview with an error");
        let e = pv.error.as_deref().unwrap_or("");
        assert!(e.contains("miter") && e.contains("0 to 50"), "{e}");
        assert!(pv.paths.is_empty(), "{:?}", pv.paths);
        let before = (*s.session.project.boards[0]).clone();
        s.messages.items.clear();
        assert!(s.tune_click(to, Click::Left, nm(0.5)));
        assert_eq!(*s.session.project.boards[0], before, "a refused placement changes nothing");
        assert!(s.messages.items.iter().any(|m| m.text.contains("miter") && m.text.contains("0 to 50")), "{:?}", s.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
    }
}
