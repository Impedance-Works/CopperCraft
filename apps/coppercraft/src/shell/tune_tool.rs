//! Interactive Length Tuning (T,R), Interactive Diff Pair Length Tuning (T,I) and Interactive Skew
//! Tuning: click a track, move the mouse along it and meanders grow from the click towards the
//! cursor, on the side the cursor is; a second click commits them through `pcb.route.tune_length`.
//! Length tuning brings one net to the longest net under its MatchedLengths rule (else its pair
//! partner) unless Properties chooses Manual, From net or From rules; diff pair tuning lengthens both nets of a pair
//! together on the clicked track and its partner beside it, keeping the gap; skew tuning brings the
//! shorter net of a pair up to its partner. A gauge by the cursor and in Properties shows length,
//! target and difference, green within the tolerance. Keys 1/2 lower/raise the miter, 3/4 the
//! gap, Space cycles the corner style, comma/full stop the amplitude and S toggles Single Side.
//! Clicking a placed pattern picks it up: the same keys change its miter and space, comma/full
//! stop its amplitude, Space its corners (S toggles Single Side), Properties chooses
//! Auto or Manual size and its target length, and its preview shows the live length; click or Enter
//! keeps it as one `pcb.tuning.set` undo step while Esc drops the change. Properties also offers
//! Delete Pattern and Convert to Tracks.

use super::Shell;
use coppercraft_engine::Session;
use super::prop_rows as rows;
use super::tool_rows;
use super::tools::{Click, Tool, len};
use crate::view::{self, on_board};
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::pcb::{self, Board, NetId};
use coppercraft_model::tuning::{TargetFrom, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use egui::{Align2, Color32, FontId, Stroke, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;
use std::cell::RefCell;
use std::time::Duration;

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
    /// Typed target length, used when the source is Manual.
    pub target: String,
    /// Where the target comes from; None takes the default for the net.
    pub target_from: Option<TargetFrom>,
    /// The net whose routed length is the target when the source is From net.
    pub match_to: String,
    /// How far a bump stands out; empty is four track widths (a trombone has no limit).
    pub amplitude: String,
    /// Space between a bump's legs; empty is three track widths.
    pub gap: String,
    /// A placed pattern picked up to change its shape in place.
    pub edit: Option<Edit>,
    /// Why the last click was refused, shown on the drawing until one works.
    pub refused: Option<String>,
    /// The last preview: what it was made for and what it gave.
    pub(super) preview: RefCell<Option<(PreviewKey, Preview)>>,
}

/// What a run preview was made for: the start, the cursor, the board revision and the pattern controls.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PreviewKey {
    start: (usize, u64, Point),
    at: Point,
    revision: (u64, u64),
    mode: Mode,
    style: coppercraft_route::Style,
    corners: TuningCorners,
    miter: f64,
    single_side: bool,
    target: String,
    target_from: Option<TargetFrom>,
    match_to: String,
    amplitude: String,
    gap: String,
}

impl PreviewKey {
    /// Made for the same run, only with the cursor elsewhere: it may stand in until the one for
    /// this cursor is ready. Anything else is stale, and neither drawn nor used.
    fn same_run(&self, o: &Self) -> bool {
        Self { at: o.at, ..self.clone() } == *o
    }
}

/// The picked pattern's preview being worked out: its board, id, settings and revision.
pub(super) type EditKey = (usize, u64, TuningSettings, (u64, u64));

/// What the design says when the thread of a preview stops.
const NO_ANSWER: &str = "the preview could not be worked out";

/// Which side of the clicked track the cursor is on, once it is clearly off the centreline, and
/// the track's width. None when the track is gone.
fn side_of(b: &Board, s: &Start, at: Point) -> Option<(Option<i8>, Coord)> {
    let (a, e, width) = b.items.iter().find(|i| i.id.0 == s.track).and_then(|i| if let pcb::Kind::Track { a, b, width, .. } = i.kind { Some((a, b, width)) } else { None })?;
    let cross = (e.x - a.x) as f64 * (at.y - a.y) as f64 - (e.y - a.y) as f64 * (at.x - a.x) as f64;
    let off = cross / a.distance(e).max(1.0);
    Some(((off.abs() > width as f64).then_some(if off > 0.0 { 1 } else { -1 }), width))
}

/// What committing `params` would do, tried on `copy`.
fn try_run(mut copy: Session, s: &Start, mode: Mode, params: serde_json::Value, side: Option<i8>, width: Coord) -> Preview {
    let failed = |error: String, partner| Preview { width, after: s.before, partner, side, error: Some(error), ..Default::default() };
    let Some(b) = copy.project.boards.get(s.board) else { return failed(NO_ANSWER.into(), None) };
    // A rule target already met (within rounding, or already longer) is left alone when
    // committed; do the same here.
    let current = coppercraft_drc::net_length(b, s.net);
    let partner = s.pair.as_ref().filter(|_| mode == Mode::Pair).map(|(_, other)| coppercraft_drc::net_length(b, *other));
    if s.from == TargetFrom::Rules && rule_no_bumps(partner.map_or(current, |other| current.max(other)), s.target) {
        return Preview { width, after: current, partner, side, ..Default::default() };
    }
    match copy.run("pcb.route.tune_length", params) {
        Ok(r) => match copy.project.boards.get(s.board) {
            Some(after) => preview_result(after, mode, s, &r, width, side),
            None => failed(NO_ANSWER.into(), partner),
        },
        Err(e) => failed(e.to_string(), partner),
    }
}

impl Default for Tune {
    fn default() -> Self {
        let form = coppercraft_route::PatternOptions::default();
        Self { mode: Mode::default(), style: Default::default(), corners: form.corners, miter: form.miter, single_side: form.single_side, start: None, target: String::new(), target_from: None, match_to: String::new(), amplitude: String::new(), gap: String::new(), edit: None, refused: None, preview: RefCell::new(None) }
    }
}

/// A placed pattern picked up by the tuning tool. Its keys change `settings`; the board changes
/// only when the change is confirmed, as one `pcb.tuning.set` undo step.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Edit {
    pub board: usize,
    pub id: u64,
    pub settings: TuningSettings,
    pub(super) target_changed: bool,
    /// The net whose routed length is the target when the source is From net.
    pub match_to: Option<String>,
    pub(super) preview: RefCell<Option<EditPreview>>,
    /// The run to draw it on, when a style it had gives it back its shape.
    pub(super) run: Option<(Point, Point)>,
}

impl Edit {
    pub(super) fn new(board: usize, id: u64, settings: TuningSettings) -> Self {
        Self { board, id, settings, target_changed: false, match_to: None, preview: RefCell::default(), run: None }
    }

    fn set_size(&mut self, size: TuningSize) {
        self.settings.size = size;
    }

    fn set_amplitude(&mut self, amplitude: Coord) {
        self.settings.amplitude = amplitude;
        self.settings.size = TuningSize::Manual;
    }

    fn set_space(&mut self, space: Coord) {
        self.settings.space = space;
        self.settings.size = TuningSize::Manual;
    }

    #[cfg(test)]
    fn set_target(&mut self, target: Coord) {
        self.settings.target = Some(target);
        self.settings.target_from = TargetFrom::Manual;
        self.settings.clip = true;
        self.target_changed = true;
    }
}

/// What a picked pattern's Properties can do to it besides changing its settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PatternAction {
    Delete,
    Convert,
}

impl PatternAction {
    fn command(self) -> &'static str {
        match self {
            Self::Delete => "pcb.tuning.delete",
            Self::Convert => "pcb.tuning.convert",
        }
    }
}

/// What `pcb.tuning.set` would draw for the picked pattern with its settings as they stand now.
#[derive(Clone, Debug, PartialEq, Default)]
pub(super) struct EditPreview {
    /// Only the pattern as it stands: the answer is not in yet.
    pending: bool,
    settings: TuningSettings,
    revision: (u64, u64),
    paths: Vec<(Vec<Point>, Coord)>,
    /// The longest net of the pattern, and its length: what the target is for.
    net: String,
    length: Coord,
    /// The other net of a pair, and its length.
    partner: Option<(String, Coord)>,
    /// The copper of the pattern alone.
    pattern: Coord,
    target: Option<Coord>,
    tolerance: Coord,
    difference: Option<Coord>,
    amplitude: Coord,
    space: Coord,
    message: Option<String>,
    error: Option<String>,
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
    /// Whether the target is typed, from a rule or another net.
    pub from: TargetFrom,
    /// The net matched when the target is another net's routed length.
    pub match_to: Option<String>,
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
        Self { mode: self.mode, style: self.style, corners: self.corners, miter: self.miter, single_side: self.single_side, target: self.target.clone(), target_from: self.target_from, match_to: self.match_to.clone(), amplitude: self.amplitude.clone(), gap: self.gap.clone(), ..Default::default() }
    }
    pub fn name(&self) -> &'static str {
        if self.edit.is_some() {
            return "Length Tuning Pattern";
        }
        match self.mode {
            Mode::Single => "Interactive Length Tuning",
            Mode::Pair => "Interactive Diff Pair Length Tuning",
            Mode::Skew => "Interactive Skew Tuning",
        }
    }
    /// The same keys apply to new and picked patterns. Keys 1/2 change the miter,
    /// 3/4 change spacing, and comma/period change amplitude by one track width.
    /// Space cycles corners and S toggles Single Side.
    pub fn step(&mut self, key: &str, width: Coord) -> Option<String> {
        let key = key.to_ascii_uppercase();
        let key = key.as_str();
        if let Some(e) = &mut self.edit {
            let said = step_edit(e, key, width)?;
            *self.preview.borrow_mut() = None;
            return Some(said);
        }
        match key {
            "SPACE" | "C" => {
                let i = PATTERN_CORNERS.iter().position(|c| *c == self.corners).unwrap_or(0);
                self.corners = PATTERN_CORNERS[(i + 1) % PATTERN_CORNERS.len()];
                *self.preview.borrow_mut() = None;
                return Some(format!("Corners {}", tuning_corners_title(self.corners)));
            }
            "1" | "2" => {
                let down = key == "1";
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
            "," | "COMMA" | "." | "PERIOD" => (&mut self.amplitude, self.style.default_amplitude(w as f64) as Coord, w, "Amplitude"),
            "3" | "4" => (&mut self.gap, 3 * w, w / 2, "Gap"),
            _ => return None,
        };
        let now = len(field).unwrap_or(default);
        let new = if matches!(key, "," | "COMMA" | "3") { (now - by).max(by) } else { now + by };
        *field = format!("{}mm", mm(new));
        *self.preview.borrow_mut() = None;
        Some(format!("{name} {} mm", mm(new)))
    }
}

fn style_of(s: TuningStyle) -> coppercraft_route::Style {
    match s {
        TuningStyle::Accordion => coppercraft_route::Style::Accordion,
        TuningStyle::Trombone => coppercraft_route::Style::Trombone,
        TuningStyle::Sawtooth => coppercraft_route::Style::Sawtooth,
    }
}

fn step_edit(e: &mut Edit, key: &str, width: Coord) -> Option<String> {
    let key = key.to_ascii_uppercase();
    let key = key.as_str();
    let w = width.max(coppercraft_model::geom::mm(0.05));
    // Sized to the target, a key steps from the size on show, not from one stored earlier.
    if matches!(key, "," | "COMMA" | "." | "PERIOD" | "3" | "4")
        && e.settings.size == TuningSize::Auto
        && let Some(v) = e.preview.borrow().as_ref().filter(|v| v.settings.style == e.settings.style)
    {
        if v.amplitude > 0 {
            e.settings.amplitude = v.amplitude;
        }
        if v.space > 0 {
            e.settings.space = v.space;
        }
    }
    let said = match key {
        "," | "COMMA" | "." | "PERIOD" => {
            let now = if e.settings.amplitude > 0 { e.settings.amplitude } else { style_of(e.settings.style).default_amplitude(w as f64) as Coord };
            let new = if matches!(key, "," | "COMMA") { (now - w).max(w) } else { now + w };
            e.settings.amplitude = new;
            e.settings.size = TuningSize::Manual;
            format!("Amplitude {} mm", mm(new))
        }
        "3" | "4" => {
            let by = w / 2;
            let now = if e.settings.space > 0 { e.settings.space } else { 3 * w };
            let new = if key == "3" { (now - by).max(by) } else { now + by };
            e.settings.space = new;
            e.settings.size = TuningSize::Manual;
            format!("Space {} mm", mm(new))
        }
        "1" | "2" => {
            let down = key == "1";
            let now = e.settings.miter.clamp(0.0, TuningCorners::MOST);
            let new = if down { (now - 10.0).max(0.0) } else { (now + 10.0).min(TuningCorners::MOST) };
            e.settings.miter = new;
            if new > 0.0 {
                e.settings.corners = match e.settings.corners {
                    TuningCorners::Rounded => TuningCorners::MiteredArcs,
                    TuningCorners::Square => TuningCorners::MiteredLines,
                    c => c,
                };
            }
            format!("Miter {}%", new.round() as i64)
        }
        "SPACE" | "C" => {
            let i = PATTERN_CORNERS.iter().position(|c| *c == e.settings.corners).unwrap_or(0);
            e.settings.corners = PATTERN_CORNERS[(i + 1) % PATTERN_CORNERS.len()];
            format!("Corners {}", tuning_corners_title(e.settings.corners))
        }
        "S" => {
            e.settings.single_side = !e.settings.single_side;
            format!("Single Side {}", if e.settings.single_side { "On" } else { "Off" })
        }
        _ => return None,
    };
    Some(said)
}

fn tuning_style_name(s: TuningStyle) -> &'static str {
    match s {
        TuningStyle::Accordion => "accordion",
        TuningStyle::Trombone => "trombone",
        TuningStyle::Sawtooth => "sawtooth",
    }
}

/// The command params for a picked pattern's setting: no `from` or `to`, so its run and bends stay.
fn edit_params(e: &Edit) -> serde_json::Value {
    let s = &e.settings;
    let mut p = json!({
        "board": e.board,
        "id": e.id,
        "style": tuning_style_name(s.style),
        "corners": tuning_corners_name(s.corners),
        "miter": s.miter,
        "single_side": s.single_side,
        "size": match s.size {
            TuningSize::Auto => "auto",
            TuningSize::Manual => "manual",
        },
    });
    if s.size == TuningSize::Manual {
        p["amplitude"] = json!(s.amplitude);
        p["space"] = json!(s.space);
    }
    if let Some((from, to)) = e.run {
        p["from"] = json!([from.x, from.y]);
        p["to"] = json!([to.x, to.y]);
    }
    if e.target_changed && !e.waits_for_net() {
        match s.target_from {
            TargetFrom::Manual => {
                if let Some(target) = s.target {
                    p["target"] = json!(target);
                }
                p["target_from"] = json!("manual");
            }
            TargetFrom::Rules => p["target_from"] = json!("rules"),
            TargetFrom::Net => {
                p["target_from"] = json!("net");
                if let Some(m) = &e.match_to {
                    p["match_to"] = json!(m);
                }
            }
        }
    }
    p
}

fn tuning_paths(b: &Board, t: &Tuning) -> Vec<(Vec<Point>, Coord)> {
    let mut out = vec![];
    for lane in &t.lanes {
        for i in b.lane_items(lane) {
            match &i.kind {
                pcb::Kind::Track { a, b: e, width, .. } => out.push((vec![*a, *e], *width)),
                pcb::Kind::Arc { arc, width, .. } => out.push((arc.flatten(1000), *width)),
                _ => {}
            }
        }
    }
    out
}

fn pattern_length(b: &Board, t: &Tuning) -> Coord {
    t.lanes.iter().map(|l| coppercraft_route::pattern::lane_length(b, l).round() as Coord).max().unwrap_or(0)
}

/// The name and length of the longest net of pattern `t`, and of a pair's other.
fn net_lengths(b: &Board, t: &Tuning) -> (String, Coord, Option<(String, Coord)>) {
    let mut nets: Vec<_> = t.lanes.iter().filter_map(|l| b.lane_on(l)?.0).map(|n| (n, coppercraft_drc::net_length(b, n))).collect();
    nets.sort_by_key(|n| std::cmp::Reverse(n.1));
    let named = |&(n, l): &(NetId, Coord)| (b.net_name(n).unwrap_or("?").to_string(), l);
    let (name, length) = nets.first().map_or_else(|| ("?".to_string(), 0), named);
    (name, length, nets.get(1).map(named))
}
fn readout(name: &str, now: Coord, target: Option<Coord>, partner: Option<(&str, Coord)>, units_mm: bool) -> String {
    let mut text = format!("{name}  {}", length(now, units_mm));
    if let Some(t) = target {
        let diff = difference(now, t);
        text += &format!(" / {}  {}{}", length(t, units_mm), if diff >= 0 { "+" } else { "" }, length(diff, units_mm));
    }
    if let Some((other, l)) = partner {
        text += &format!("\n{other}  {}", length(l, units_mm));
    }
    text
}

/// The rows of a net's length, and of a pair's other net. On a pair the length says whose it is.
fn length_rows(ui: &mut egui::Ui, name: &str, now: Coord, partner: Option<(&str, Coord)>, units_mm: bool) {
    let ink = Tokens::get().text;
    let own = match partner {
        Some(_) => format!("{name} {}", length(now, units_mm)),
        None => length(now, units_mm),
    };
    rows::say(ui, "Length", "The whole net", &own, ink);
    if let Some((other, l)) = partner {
        rows::say(ui, "Partner", "", &format!("{other} {}", length(l, units_mm)), ink);
        rows::say(ui, "Skew", "How far apart the pair's two nets are in length", &length((now - l).abs(), units_mm), ink);
    }
}

/// `text` with a capital first letter, as the panel says it.
fn sentence(text: &str) -> String {
    let mut all = text.chars();
    all.next().map_or_else(String::new, |c| c.to_uppercase().chain(all).collect())
}

/// How far a net is from its length to reach.
fn difference_row(ui: &mut egui::Ui, diff: Coord, ok: bool, units_mm: bool) {
    rows::say(ui, "Difference", "How far the net is from its length to reach", &format!("{}{}", if diff >= 0 { "+" } else { "" }, length(diff, units_mm)), if ok { OK } else { SHORT });
}

/// What a net is tuned to.
#[derive(Debug, PartialEq)]
pub(super) struct Target {
    pub(super) length: Coord,
    pub(super) tolerance: Option<Coord>,
    pub(super) source: String,
    /// The pair (name, partner net), for pair and skew tuning.
    pub(super) pair: Option<(String, NetId)>,
    pub(super) from: TargetFrom,
    /// The net matched when the target is another net's routed length.
    pub(super) match_to: Option<String>,
}

/// The length a net is tuned to: typed, else the longest under its MatchedLengths rule, else its
/// pair partner's (always the partner's for skew tuning). With its tolerance and where it came
/// from.
fn target_for(b: &Board, net: NetId, typed: &str, mode: Mode) -> Result<Target, String> {
    super::tune_target::resolve_target(b, net, mode, None, typed, "")
}

/// A track: its id, ends, width and net.
type TrackHit = (u64, Point, Point, Coord, NetId);

/// The routed track nearest `at` within `tol` of its edge, on a layer `seen` lets through.
fn track_at(b: &Board, at: Point, tol: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<TrackHit> {
    let mut best: Option<(f64, TrackHit)> = None;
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

/// The placed tuning pattern nearest `at` within `tol`, on a layer `seen` lets through.
fn tuning_at(b: &Board, at: Point, tol: Coord, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<u64> {
    let mut best: Option<(f64, u64)> = None;
    for t in &b.tunings {
        for lane in &t.lanes {
            for i in b.lane_items(lane) {
                let (layer, d) = match &i.kind {
                    pcb::Kind::Track { layer, a, b: e, width } => (*layer, view::seg_dist(at, *a, *e) - (*width / 2) as f64),
                    pcb::Kind::Arc { layer, arc, width } => {
                        let reach = *width as f64 / 2.0;
                        if at.distance(arc.centre) > arc.radius as f64 + reach + tol as f64 {
                            continue;
                        }
                        let d = arc.flatten(25_400).windows(2).map(|w| view::seg_dist(at, w[0], w[1])).fold(f64::INFINITY, f64::min) - reach;
                        (*layer, d)
                    }
                    _ => continue,
                };
                if !seen(layer) {
                    continue;
                }
                if d <= tol as f64 && best.as_ref().is_none_or(|(bd, id)| d < *bd || (d == *bd && t.id.0 < *id)) {
                    best = Some((d, t.id.0));
                }
            }
        }
    }
    best.map(|x| x.1)
}

fn mm(c: Coord) -> String {
    format!("{:.3}", c as f64 / 1e6)
}

fn length(c: Coord, units_mm: bool) -> String {
    super::panels::len_text(c, units_mm)
}

fn difference(after: Coord, target: Coord) -> Coord {
    after.saturating_sub(target)
}

fn within_target(after: Coord, target: Coord, tolerance: Option<Coord>) -> bool {
    tolerance.map_or(after == target, |tol| after.abs_diff(target) <= tol.max(0) as u64)
}

/// A net at or past a rule target needs no bumps: below it within rounding, or already longer
/// than requested. Mirrors the engine's `needs_length` for `TargetFrom::Rules`.
fn rule_no_bumps(len: Coord, target: Coord) -> bool {
    len >= target || target.abs_diff(len) <= coppercraft_route::pattern::NEAR as u64
}

/// What the commit command made for a preview: each lane's copper and the lengths it reached.
fn preview_result(b: &Board, mode: Mode, s: &Start, r: &serde_json::Value, width: Coord, side: Option<i8>) -> Preview {
    let mut ids: Vec<u64> = vec![];
    for d in r["tuned"].as_array().into_iter().flatten() {
        for id in d["patterns"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_u64) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    let mut paths = vec![];
    for id in ids {
        let Some(t) = b.tuning(Id(id)) else { continue };
        for lane in &t.lanes {
            let path: Vec<Point> = lane.members.iter().flat_map(|m| b.items.iter().find(|i| i.id == *m)).flat_map(|i| match &i.kind {
                pcb::Kind::Track { a, b, .. } => vec![*a, *b],
                pcb::Kind::Arc { arc, .. } => arc.flatten(1000),
                _ => vec![],
            }).collect();
            if path.len() > 1 {
                paths.push(path);
            }
        }
    }
    let tuned = r["tuned"].as_array();
    let clicked = b.net_name(s.net);
    let after = tuned.and_then(|a| a.iter().find(|d| clicked.is_none() || d["net"].as_str() == clicked).or_else(|| a.first())).and_then(|d| d["after"].as_i64()).unwrap_or(s.before);
    let partner = match (&s.pair, mode) {
        (Some((_, other)), Mode::Pair) => {
            let name = b.net_name(*other);
            tuned.and_then(|a| a.iter().find(|d| name.is_some() && d["net"].as_str() == name).or_else(|| a.iter().find(|d| clicked.is_none() || d["net"].as_str() != clicked))).and_then(|d| d["after"].as_i64()).or_else(|| Some(coppercraft_drc::net_length(b, *other)))
        }
        _ => None,
    };
    Preview { paths, width, after, partner, side, error: None }
}

/// What `pcb.tuning.set` would draw with `params`, tried on `copy`; `v` is the pattern as it stands.
fn try_edit(mut copy: Session, board: usize, id: u64, params: serde_json::Value, mut v: EditPreview) -> EditPreview {
    match copy.run("pcb.tuning.set", params) {
        Ok(r) => {
            let p = &r["pattern"];
            v.length = p["length"].as_i64().unwrap_or(v.length);
            v.target = p["target"].as_i64().or(v.target);
            v.tolerance = p["tolerance"].as_i64().unwrap_or(v.tolerance);
            v.difference = p["difference"].as_i64();
            v.amplitude = p["amplitude"].as_i64().unwrap_or(v.amplitude);
            v.space = p["space"].as_i64().unwrap_or(v.space);
            v.message = r["message"].as_str().map(str::to_string);
            v.paths = Vec::new();
            if let Some(b) = copy.project.boards.get(board)
                && let Some(t) = b.tuning(Id(id))
            {
                (v.net, v.length, v.partner) = net_lengths(b, t);
                v.pattern = pattern_length(b, t);
                v.paths = tuning_paths(b, t);
            }
        }
        Err(err) => v.error = Some(err.to_string()),
    }
    v
}

/// The `pcb.route.tune_length` params for a commit, with the same pattern options preview uses.
fn tune_params(b: &Board, t: &Tune, s: &Start, at: Point, side: Option<i8>) -> serde_json::Value {
    let mut params = json!({
        "board": s.board, "net": b.net_name(s.net), "target": s.target, "item": s.track,
        "from": [s.at.x, s.at.y], "to": [at.x, at.y], "style": t.style.name(),
        "corners": tuning_corners_name(t.corners), "miter": t.miter, "single_side": t.single_side,
    });
    let matched = s.match_to.clone().or_else(|| {
        if s.from != TargetFrom::Net || t.mode == Mode::Pair { return None; }
        s.pair.as_ref().map(|(_, other)| b.net_name(*other).unwrap_or("?").to_string())
    });
    match (s.from, &matched) {
        (TargetFrom::Manual, _) => params["target_from"] = json!("manual"),
        (TargetFrom::Rules, _) => params["target_from"] = json!("rules"),
        (TargetFrom::Net, Some(m)) => {
            params["target_from"] = json!("net");
            params["match_to"] = json!(m);
            if let Some(o) = params.as_object_mut() {
                o.remove("target");
            }
        }
        (TargetFrom::Net, None) => {}
    }
    if let (Some((pn, _)), Mode::Pair) = (&s.pair, t.mode) {
        params["pair"] = json!(pn);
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
        self.messages.push(format!("{}: click a track of the net to lengthen, move along it, click again to keep the bumps, or click a placed pattern to edit it (Tab for settings)", t.name()));
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// Delete or convert a picked pattern through its command, closing editing only on success.
    pub(super) fn tune_pattern_action(&mut self, action: PatternAction, board: usize, id: u64) {
        self.engine_job(action.command(), json!({"board": board, "id": id}), move |shell, r| {
            if r.is_none() {
                return;
            }
            if let Tool::Tune(t) = &mut shell.tool
                && t.edit.as_ref().is_some_and(|e| e.board == board && e.id == id)
            {
                t.edit = None;
                *t.preview.borrow_mut() = None;
            }
        });
    }

    /// Keep the picked pattern's changes as one `pcb.tuning.set` undo step.
    fn tune_confirm_edit(&mut self) -> bool {
        let Tool::Tune(t) = &mut self.tool else { return false };
        if t.edit.as_ref().is_some_and(Edit::waits_for_net) {
            self.messages.push("Length Tuning Pattern: choose the Target net in Properties (Tab) first".into());
            return true;
        }
        let Some(e) = t.edit.take() else { return false };
        *t.preview.borrow_mut() = None;
        self.tune_keep_edit(&e);
        true
    }

    /// One `pcb.tuning.set` with the settings of `e`; Messages says how long the pattern is now.
    pub(super) fn tune_keep_edit(&mut self, e: &Edit) {
        let params = edit_params(e);
        let id = e.id;
        let board = e.board;
        self.tune.refused = None;
        let picked = self.tune_one().is_some_and(|(k, _, t)| k == board && t.id.0 == id);
        if let Some(m) = super::tune_target::Matched::of(e) {
            self.tune.matched = Some(m);
        }
        self.engine_job("pcb.tuning.set", params, move |shell, r| {
            let Some(v) = r else {
                // The panel says why; what only a script could change is left to Messages.
                let why = shell.messages.last().map(|w| sentence(w.split(" (set ").next().unwrap_or(w)));
                let stays = shell.session.project.boards.get(board).and_then(|b| b.tuning(Id(id))).map(|t| t.settings.clone());
                let revision = (shell.session.edits, shell.session.project_generation());
                shell.tune.refused = why.zip(stays).map(|(why, stays)| super::tune_select::Refused { board, id, stays, why, revision });
                return;
            };
            shell.tune_styled(board, id);
            if picked {
                shell.tune_reselect(board, id);
            }
            let p = &v["pattern"];
            let (len, target, diff) = (p["length"].as_i64().unwrap_or(0), p["target"].as_i64(), p["difference"].as_i64());
            let said = match (target, diff) {
                (Some(t), Some(d)) => format!("pattern {id}: its net is {} mm, {}{} the {} mm target", mm(len), if d >= 0 { "+" } else { "" }, mm(d), mm(t)),
                _ => format!("pattern {id}: its net is {} mm long", mm(len)),
            };
            shell.messages.push(format!("Length Tuning Pattern: {said}"));
        });
    }

    /// What `pcb.tuning.set` would draw for a picked pattern with its current settings. It is
    /// worked out on a thread of its own: until it is ready this gives the last one made for the
    /// pattern as the board stands, or the pattern as it stands.
    fn edit_preview(&self, e: &Edit) -> EditPreview {
        let revision = (self.session.edits, self.session.project_generation());
        let keep = |(board, id, settings, made): EditKey, got: Option<EditPreview>| {
            if (board, id, made) == (e.board, e.id, revision) {
                let v = got.unwrap_or_else(|| EditPreview { settings, revision, error: Some(NO_ANSWER.into()), ..Default::default() });
                *e.preview.borrow_mut() = Some(v);
            }
        };
        let mut slot = self.tune.edit_try.borrow_mut();
        if let Some((key, got)) = slot.take(Duration::ZERO) {
            keep(key, got);
        }
        let last = e.preview.borrow().clone().filter(|v| v.revision == revision);
        if let Some(v) = &last
            && !v.pending
            && v.settings == e.settings
        {
            return v.clone();
        }
        if slot.busy() && last.is_some() {
            return last.unwrap_or_default();
        }
        let mut v = EditPreview { settings: e.settings.clone(), revision, amplitude: e.settings.amplitude, space: e.settings.space, ..Default::default() };
        let b = self.session.project.boards.get(e.board);
        if let Some(b) = b
            && let Some(t) = b.tuning(Id(e.id))
        {
            (v.net, v.length, v.partner) = net_lengths(b, t);
            v.pattern = pattern_length(b, t);
            v.target = t.settings.target;
            v.tolerance = t.settings.tolerance;
            v.difference = v.target.map(|x| difference(v.length, x));
            // As it stands on the board: nothing to try out.
            if !matches!(self.tool, Tool::Tune(_)) && !e.target_changed && e.settings == t.settings {
                *e.preview.borrow_mut() = Some(v.clone());
                return v;
            }
            v.paths = tuning_paths(b, t);
        }
        let (board, id, params, base) = (e.board, e.id, edit_params(e), v.clone());
        slot.start((board, id, e.settings.clone(), revision), || self.tune_worker(move |copy| try_edit(copy, board, id, params, base)));
        if let Some((key, got)) = slot.take(self.tune.wait.0) {
            keep(key, got);
        }
        let stored = e.preview.borrow().clone().filter(|p| p.revision == revision);
        stored.unwrap_or_else(|| {
            let v = EditPreview { pending: true, ..v };
            *e.preview.borrow_mut() = Some(v.clone());
            v
        })
    }

    /// A click with a tuning tool. False when the tool is not one.
    pub(super) fn tune_click(&mut self, at: Point, click: Click, tol: Coord) -> bool {
        if matches!(&self.tool, Tool::Tune(t) if t.edit.is_some()) {
            if click == Click::Left {
                self.tune_confirm_edit();
            }
            return true;
        }
        let Tool::Tune(t) = &self.tool else { return false };
        let Some(board) = self.board_index() else { return true };
        if click != Click::Left {
            return true;
        }
        let units_mm = self.units_mm;
        let mut t = (**t).clone();
        t.refused = None;
        let b = &self.session.project.boards[board];
        match t.start.clone() {
            None => {
                if let Some(id) = tuning_at(b, at, tol, &|l| self.can_pick(l))
                    && let Some(pattern) = b.tuning(Id(id))
                {
                    let settings = pattern.settings.clone();
                    t.edit = Some(Edit::new(board, id, settings));
                    *t.preview.borrow_mut() = None;
                    self.messages.push(format!("{}: pattern {id} picked; 1/2 miter, 3/4 space, comma and full stop amplitude, Space corners, S single side; click or Enter to keep it, Esc to cancel", t.name()));
                    self.tool = Tool::Tune(Box::new(t));
                    return true;
                }
                let Some((track, _, _, _, net)) = track_at(b, at, tol, &|l| self.can_pick(l)) else {
                    return self.tune_refused(t, "click a track of the net to tune".into());
                };
                match super::tune_target::resolve_target(b, net, t.mode, super::tune_target::choice_for_tune(&t), &t.target, &t.match_to) {
                    Err(e) => return self.tune_refused(t, e),
                    Ok(Target { length: target, tolerance, source, pair, from, match_to }) => {
                        let before = coppercraft_drc::net_length(b, net);
                        let name = b.net_name(net).unwrap_or("?").to_string();
                        if t.mode == Mode::Pair
                            && let Some((pn, other)) = &pair
                            && coppercraft_drc::net_length(b, *other) >= target
                        {
                            let o = b.net_name(*other).unwrap_or("?");
                            let why = format!("{o} is already {}, not shorter than the {} target ({source}); pair tuning lengthens both nets of {pn}, so type a longer Target, or even them with Interactive Skew Tuning", length(coppercraft_drc::net_length(b, *other), units_mm), length(target, units_mm));
                            return self.tune_refused(t, why);
                        }
                        if before >= target {
                            let fix = if t.mode == Mode::Pair { "type a longer Target" } else { "click the shorter net" };
                            let why = format!("{name} is already {}, not shorter than its {} target ({source}); {fix}", length(before, units_mm), length(target, units_mm));
                            return self.tune_refused(t, why);
                        }
                        t.start = Some(Start { board, track, net, at, target, tolerance, source, from, match_to, before, pair });
                        *t.preview.borrow_mut() = None;
                    }
                }
            }
            Some(s) => {
                // From the clicked point itself: no preview is waited for.
                let side = side_of(b, &s, at).and_then(|x| x.0);
                let params = tune_params(b, &t, &s, at, side);
                let (name, tolerance) = (t.name(), s.tolerance);
                let (target, source) = (s.target, s.source.clone());
                let mut actuals = vec![(b.net_name(s.net).unwrap_or("?").to_string(), coppercraft_drc::net_length(b, s.net))];
                if t.mode == Mode::Pair
                    && let Some((_, other)) = &s.pair
                {
                    actuals.push((b.net_name(*other).unwrap_or("?").to_string(), coppercraft_drc::net_length(b, *other)));
                }
                // The tool first: a quick job answers at once, and may set why it was refused.
                t.start = None;
                *t.preview.borrow_mut() = None;
                self.tool = Tool::Tune(Box::new(t));
                self.engine_job("pcb.route.tune_length", params, move |shell, r| {
                    let Some(r) = r else {
                        // The engine's reason is the last message; show it where the click was.
                        let why = shell.messages.items.last().map(|m| m.text.clone());
                        if let Tool::Tune(t) = &mut shell.tool {
                            t.refused = why;
                        }
                        return;
                    };
                    let mut said = vec![];
                    let mut tuned = false;
                    for d in r["tuned"].as_array().into_iter().flatten() {
                        tuned = true;
                        let (after, target) = (d["after"].as_i64().unwrap_or(0), d["target"].as_i64().unwrap_or(0));
                        let on = within_target(after, target, tolerance);
                        said.push(format!("{} is {}, {} the {} target", d["net"].as_str().unwrap_or("?"), length(after, units_mm), if on { "on" } else { "short of" }, length(target, units_mm)));
                    }
                    if !tuned {
                        let target_text = length(target, units_mm);
                        let mut parts = vec![];
                        for (net, actual) in &actuals {
                            let actual_text = length(*actual, units_mm);
                            parts.push(if *actual > target {
                                format!("{net} is {actual_text}, already longer than the {target_text} target ({source})")
                            } else if *actual == target {
                                format!("{net} is {actual_text}, on the {target_text} target ({source})")
                            } else if target.abs_diff(*actual) <= coppercraft_route::pattern::NEAR as u64 {
                                format!("{net} is {actual_text}, at the {target_text} target within rounding ({source})")
                            } else {
                                format!("{net} is {actual_text}, short of the {target_text} target ({source})")
                            });
                        }
                        said.push(format!("{}; no bumps needed", parts.join("; ")));
                    }
                    if let Some(m) = r["pair"]["mismatch"].as_i64() {
                        said.push(format!("{} differ by {}", r["pair"]["pair"].as_str().unwrap_or("the pair"), length(m, units_mm)));
                    }
                    shell.messages.push(format!("{name}: {}", said.join("; ")));
                });
                return true;
            }
        }
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// A tuning click that did nothing: why, in the log and on the drawing.
    fn tune_refused(&mut self, mut t: Tune, why: String) -> bool {
        self.messages.push(format!("{}: {why}", t.name()));
        t.refused = Some(why);
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// The accordion for the cursor at `at` (cached per cursor point, board revision and
    /// pattern controls). It runs the commit command on a copy on a miss only, so idle frames
    /// clone nothing and it still draws and refuses exactly what the click will.
    fn tune_preview(&self, t: &Tune, at: Point) -> Option<Preview> {
        let s = t.start.as_ref()?;
        let key = PreviewKey {
            start: (s.board, s.track, s.at),
            at,
            revision: (self.session.edits, self.session.project_generation()),
            mode: t.mode,
            style: t.style,
            corners: t.corners,
            miter: t.miter,
            single_side: t.single_side,
            target: t.target.clone(),
            target_from: t.target_from,
            match_to: t.match_to.clone(),
            amplitude: t.amplitude.clone(),
            gap: t.gap.clone(),
        };
        let keep = |made: PreviewKey, got: Option<Preview>| {
            if made.same_run(&key) {
                let v = got.unwrap_or_else(|| Preview { after: s.before, error: Some(NO_ANSWER.into()), ..Default::default() });
                *t.preview.borrow_mut() = Some((made, v));
            }
        };
        let mut slot = self.tune.preview_try.borrow_mut();
        if let Some((made, got)) = slot.take(Duration::ZERO) {
            keep(made, got);
        }
        let ready = t.preview.borrow().as_ref().is_some_and(|(k, _)| *k == key);
        if !ready && !slot.busy() {
            let b = self.session.project.boards.get(s.board)?;
            let (side, width) = side_of(b, s, at)?;
            let (params, start, mode) = (tune_params(b, t, s, at, side), s.clone(), t.mode);
            slot.start(key.clone(), || self.tune_worker(move |copy| try_run(copy, &start, mode, params, side, width)));
            if let Some((made, got)) = slot.take(self.tune.wait.0) {
                keep(made, got);
            }
        }
        t.preview.borrow().as_ref().filter(|(k, _)| k.same_run(&key)).map(|(_, v)| v.clone())
    }

    /// The lengths written at the cursor while a placed pattern is edited.
    fn edit_readout(&self, v: &EditPreview) -> String {
        readout(&v.net, v.length, v.target, v.partner.as_ref().map(|(n, l)| (n.as_str(), *l)), self.units_mm)
    }

    /// The same for pattern `id` as it stands, as a test reads it.
    #[cfg(test)]
    pub(super) fn edit_text(&self, id: u64) -> String {
        let Some(t) = self.session.project.boards[0].tuning(Id(id)) else { return String::new() };
        self.edit_readout(&self.edit_preview(&Edit::new(0, id, t.settings.clone())))
    }

    /// Preview: the track under the cursor, or the growing accordion and the length gauge.
    pub(super) fn tune_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) -> bool {
        let Tool::Tune(t) = &self.tool else { return false };
        let c = xf.p(at);
        p.line_segment([c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)], Stroke::new(1.0, on_board(Color32::WHITE)));
        p.line_segment([c - vec2(0.0, 6.0), c + vec2(0.0, 6.0)], Stroke::new(1.0, on_board(Color32::WHITE)));
        let Some(board) = self.board_index() else { return true };
        let Some(b) = self.session.project.boards.get(board) else { return true };
        if let Some(why) = &t.refused {
            let area = super::docking::bar_area(p.clip_rect());
            super::pair_hud::refusal(p, area.bottom() - 16.0, why);
        }
        if let Some(e) = &t.edit {
            let v = self.edit_preview(e);
            for (path, width) in &v.paths {
                if path.len() > 1 {
                    p.add(egui::Shape::line(path.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(*width).max(1.5), on_board(MEANDER))));
                }
            }
            let diff = v.difference.unwrap_or(0);
            let ok = v.target.is_none() || diff.abs() <= v.tolerance.max(1_000);
            let col = if ok && v.error.is_none() { OK } else { SHORT };
            let text = self.edit_readout(&v);
            let font = FontId::monospace(12.0);
            let galley = p.layout_no_wrap(text, font, col);
            let at_px = c + vec2(16.0, 14.0);
            let rect = egui::Rect::from_min_size(at_px, galley.size() + vec2(10.0, 6.0));
            p.rect_filled(rect, 3.0, Color32::from_black_alpha(200));
            p.rect_stroke(rect, 3.0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
            p.galley(at_px + vec2(5.0, 3.0), galley, col);
            if let Some(err) = &v.error {
                p.text(rect.left_bottom() + vec2(0.0, 4.0), Align2::LEFT_TOP, err, FontId::proportional(11.0), on_board(SHORT));
            }
            return true;
        }
        let Some(s) = &t.start else {
            if let Some((_, a, e, w, _)) = track_at(b, at, (6.0 / xf.zoom * view::NM_PER_MIL) as Coord, &|l| self.can_pick(l)) {
                p.line_segment([xf.p(a), xf.p(e)], Stroke::new(xf.len(w).max(2.0), on_board(Color32::from_rgba_unmultiplied(0xF0, 0xF0, 0xF0, 90))));
            }
            return true;
        };
        p.circle_stroke(xf.p(s.at), 4.0, Stroke::new(1.5, on_board(MEANDER)));
        let Some(v) = self.tune_preview(t, at) else { return true };
        for path in v.paths.iter().filter(|x| x.len() > 1) {
            p.add(egui::Shape::line(path.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(v.width).max(1.5), on_board(MEANDER))));
        }
        let ok = within_target(v.after, s.target, s.tolerance);
        let col = if ok { OK } else { SHORT };
        let partner = v.partner.zip(s.pair.as_ref()).map(|(l, (_, other))| (b.net_name(*other).unwrap_or("?"), l));
        let text = readout(b.net_name(s.net).unwrap_or("?"), v.after, Some(s.target), partner, self.units_mm);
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
        if t.edit.is_some() {
            let title = t.name();
            let action = t.edit.as_mut().and_then(|e| self.tune_edit_props(ui, title, "Keys: 1/2 miter, 3/4 space, comma and full stop amplitude, Space corners, S Single Side. Size Auto fits the target; editing amplitude or space selects Manual. Click the board or press Enter to keep the changes; Esc cancels.", e));
            let target = t.edit.as_ref().map(|e| (e.board, e.id));
            self.tool = Tool::Tune(Box::new(t));
            if let (Some(action), Some((board, id))) = (action, target) {
                self.tune_pattern_action(action, board, id);
            }
            return true;
        }
        let focus = std::mem::take(&mut self.opts.focus);
        let mm = self.units_mm;
        let name = t.name().trim_start_matches("Interactive ");
        let next = if t.start.is_some() {
            "Move along the track to grow the meanders, then click to keep them or right-click to drop them."
        } else {
            match t.mode {
                Mode::Single => "Click a track of the net to lengthen, or a placed pattern to edit it.",
                Mode::Pair => "Click a track of a routed pair: both nets grow together beside it.",
                Mode::Skew => "Click a track of the shorter net of a pair to bring it up to its partner.",
            }
        };
        tool_rows::panel(ui, name, next, |ui| {
            if let Some(s) = &t.start
                && let Some(b) = self.session.project.boards.get(s.board)
            {
                let (after, partner) = t.preview.borrow().as_ref().map_or((s.before, None), |(_, v)| (v.after, v.partner));
                let diff = difference(after, s.target);
                let ok = within_target(after, s.target, s.tolerance);
                let ink = Tokens::get().text;
                rows::section(ui, |ui| {
                    rows::say(ui, "Net", "", b.net_name(s.net).unwrap_or("?"), ink);
                    let partner = partner.zip(s.pair.as_ref()).map(|(l, (_, other))| (b.net_name(*other).unwrap_or("?"), l));
                    length_rows(ui, b.net_name(s.net).unwrap_or("?"), after, partner, mm);
                    rows::say(ui, "Target", &format!("From {}", s.source), &super::panels::len_text(s.target, mm), ink);
                    difference_row(ui, diff, ok, mm);
                    rows::say(ui, "Tolerance", "The allowed difference", &s.tolerance.map_or("None (exact)".to_string(), |x| super::panels::len_text(x, mm)), ink);
                });
            }
            if t.mode != Mode::Skew {
                rows::section(ui, |ui| {
                    rows::heading(ui, "Length");
                    let board = self.board_index().and_then(|i| self.session.project.boards.get(i)).map(|b| &**b);
                    super::tune_target::placing_controls(ui, &mut t, board, focus, mm);
                });
            }
            rows::section(ui, |ui| {
                rows::heading(ui, "Pattern");
                let mut style = t.style;
                rows::row(ui, "Style", "How the bumps are shaped", |ui| {
                    let choices = coppercraft_route::Style::ALL.map(|s| (s, title(s), match s {
                        coppercraft_route::Style::Accordion => "Bumps side by side",
                        coppercraft_route::Style::Trombone => "The track folded back and forth along its line",
                        coppercraft_route::Style::Sawtooth => "Teeth",
                    }));
                    if let Some(s) = rows::segmented(ui, ui.available_width(), style, &choices) {
                        style = s;
                    }
                });
                // A trombone is centred on its track; the others keep to one side unless told not to.
                let folds = |s| s == coppercraft_route::Style::Trombone;
                if folds(style) != folds(t.style) {
                    t.single_side = !folds(style);
                }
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
                rows::row(ui, "Miter", "How much of each cut corner is taken off, in percent. Keys 1 and 2 change it", |ui| {
                    rows::number(ui, egui::DragValue::new(&mut t.miter).range(0.0..=TuningCorners::MOST).speed(1.0).suffix("%"));
                });
                let amp_hint = if t.style == coppercraft_route::Style::Trombone { "as needed" } else { "4 x width" };
                tool_rows::length(ui, "Amplitude", "How far a bump stands out. Comma and full stop change it", &mut t.amplitude, amp_hint, mm);
                tool_rows::length(ui, "Gap", "Space between a bump's legs. Keys 3 and 4 change it", &mut t.gap, "3 x width", mm);
                if let Some(on) = rows::toggle(ui, "Single Side", "Keep every bump on one side of the track. Off alternates them where there is room. S toggles it", t.single_side) {
                    t.single_side = on;
                }
            });
        });
        let Tool::Tune(cur) = &self.tool else { return true };
        if (cur.target.as_str(), cur.target_from, cur.match_to.as_str(), cur.amplitude.as_str(), cur.gap.as_str(), cur.style, cur.corners, cur.miter, cur.single_side) != (t.target.as_str(), t.target_from, t.match_to.as_str(), t.amplitude.as_str(), t.gap.as_str(), t.style, t.corners, t.miter, t.single_side) {
            *t.preview.borrow_mut() = None;
            if cur.target != t.target || cur.target_from != t.target_from || cur.match_to != t.match_to {
                // A new target or source applies to the track already clicked.
                let chosen = super::tune_target::choice_for_tune(&t);
                let (typed, matched, mode) = (t.target.clone(), t.match_to.clone(), t.mode);
                let start = t.start.as_ref().map(|s| (s.board, s.net));
                if let Some((board, net)) = start && let Some(b) = self.session.project.boards.get(board) {
                    match super::tune_target::resolve_target(b, net, mode, chosen, &typed, &matched) {
                        Ok(x) => {
                            if let Some(s) = t.start.as_mut() {
                                (s.target, s.tolerance, s.source, s.from, s.match_to) = (x.length, x.tolerance, x.source, x.from, x.match_to);
                            }
                            t.refused = None;
                        }
                        Err(e) => {
                            t.start = None;
                            t.refused = Some(e);
                        }
                    }
                }
            }
        }
        self.tool = Tool::Tune(Box::new(t));
        true
    }

    /// Properties for a picked pattern: its live length and gauge, then its shape settings.
    pub(super) fn tune_edit_props(&mut self, ui: &mut egui::Ui, title: &str, help: &str, e: &mut Edit) -> Option<PatternAction> {
        let v = self.edit_preview(e);
        let mut action = None;
        let names: Vec<String> = self.session.project.boards.get(e.board).and_then(|b| {
            b.tuning(Id(e.id)).map(|p| {
                p.lanes.iter().filter_map(|l| {
                    let (net, _) = b.lane_on(l)?;
                    b.net_name(net?)
                }).map(str::to_string).collect::<Vec<_>>()
            })
        }).unwrap_or_default();
        let units_mm = self.units_mm;
        // Why the last change was refused, until the pattern is something else.
        let revision = (self.session.edits, self.session.project_generation());
        let refused = self.tune.refused.as_ref().filter(|r| (r.board, r.id) == (e.board, e.id) && r.revision == revision).filter(|r| {
            self.session.project.boards.get(e.board).and_then(|b| b.tuning(Id(e.id))).is_some_and(|t| t.settings == r.stays)
        }).map(|r| r.why.clone());
        tool_rows::panel(ui, title, help, |ui| {
            rows::section(ui, |ui| {
                let ink = Tokens::get().text;
                if !names.is_empty() {
                    rows::say(ui, "Net", "", &names.join(", "), ink);
                }
                length_rows(ui, &v.net, v.length, v.partner.as_ref().map(|(n, l)| (n.as_str(), *l)), units_mm);
                rows::say(ui, "In Pattern", "The bumps alone", &length(v.pattern, units_mm), ink);
                let target_now = if e.target_changed && e.settings.target_from == TargetFrom::Manual { e.settings.target } else { v.target.or(e.settings.target) };
                let allow_source = !matches!(&self.tool, Tool::Tune(t) if t.mode == Mode::Skew);
                let board = self.session.project.boards.get(e.board).map(|b| &**b);
                super::tune_target::edit_controls(ui, e, target_now, board, allow_source, units_mm);
                if let Some(target) = v.target {
                    let diff = v.difference.unwrap_or(v.length - target);
                    let ok = diff.abs() <= v.tolerance.max(1_000);
                    difference_row(ui, diff, ok, units_mm);
                    rows::say(ui, "Tolerance", "The allowed difference", &super::panels::len_text(v.tolerance, units_mm), ink);
                }
                if let Some(note) = &v.message {
                    rows::note(ui, note);
                }
                if let Some(err) = v.error.as_ref().or(refused.as_ref()) {
                    ui.add(egui::Label::new(egui::RichText::new(err).color(SHORT).small()).wrap());
                }
            });
            rows::section(ui, |ui| {
                rows::heading(ui, "Pattern");
                let mut style = e.settings.style;
                rows::row(ui, "Style", "How the bumps are shaped", |ui| {
                    let choices = [
                        (TuningStyle::Accordion, "Accordion", "Bumps side by side"),
                        (TuningStyle::Trombone, "Trombone", "The track folded back and forth along its line"),
                        (TuningStyle::Sawtooth, "Sawtooth", "Teeth"),
                    ];
                    if let Some(s) = rows::segmented(ui, ui.available_width(), style, &choices) {
                        style = s;
                    }
                });
                if style != e.settings.style {
                    self.tune_restyle(e, style);
                }
                let mut corners = e.settings.corners;
                rows::row(ui, "Corners", "How the bumps turn at their corners", |ui| {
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
                e.settings.corners = corners;
                rows::row(ui, "Miter", "How much of each cut corner is taken off, in percent", |ui| {
                    let mut miter = e.settings.miter;
                    if ui.add(egui::Slider::new(&mut miter, 0.0..=TuningCorners::MOST).suffix("%")).changed() {
                        e.settings.miter = miter;
                        if miter > 0.0 {
                            e.settings.corners = match e.settings.corners {
                                TuningCorners::Rounded => TuningCorners::MiteredArcs,
                                TuningCorners::Square => TuningCorners::MiteredLines,
                                c => c,
                            };
                        }
                    }
                });
                let mut size = e.settings.size;
                rows::row(ui, "Size", "Auto works out the amplitude and space to reach the target; Manual keeps the ones given", |ui| {
                    let choices = [
                        (TuningSize::Auto, "Auto", "Work out the amplitude and space to reach the target"),
                        (TuningSize::Manual, "Manual", "Keep the amplitude and space as given"),
                    ];
                    if let Some(s) = rows::segmented(ui, ui.available_width(), size, &choices) {
                        size = s;
                    }
                });
                if size != e.settings.size {
                    if e.settings.size == TuningSize::Auto && size == TuningSize::Manual {
                        // Not from a preview of another style still on show.
                        if v.amplitude > 0 && v.settings.style == e.settings.style {
                            e.settings.amplitude = v.amplitude;
                        }
                        if v.space > 0 && v.settings.style == e.settings.style {
                            e.settings.space = v.space;
                        }
                    }
                    e.set_size(size);
                }
                let amp_hint = if e.settings.style == TuningStyle::Trombone { "as needed" } else { "4 x width" };
                let amp_now = if e.settings.size == TuningSize::Auto { v.amplitude } else { e.settings.amplitude };
                let mut amp = format!("{}mm", mm(amp_now));
                if tool_rows::length(ui, "Amplitude", "How far a bump stands out. Comma and full stop change it; editing it selects Manual", &mut amp, amp_hint, units_mm)
                    && let Some(x) = len(&amp)
                {
                    e.set_amplitude(x);
                }
                let space_now = if e.settings.size == TuningSize::Auto { v.space } else { e.settings.space };
                let mut space = format!("{}mm", mm(space_now));
                if tool_rows::length(ui, "Space", "Space between a bump's legs. Keys 3 and 4 change it; editing it selects Manual", &mut space, "3 x width", units_mm)
                    && let Some(x) = len(&space)
                {
                    e.set_space(x);
                }
                if let Some(on) = rows::toggle(ui, "Single Side", "Keep every bump on one side of the run. Off puts them on both sides where there is room. S toggles it", e.settings.single_side)
                {
                    e.settings.single_side = on;
                }
            });
            rows::section(ui, |ui| {
                rows::heading(ui, "Actions");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    if rows::button(ui, "Delete Pattern", 14.0).on_hover_text("Remove the bumps and put the original straight copper back").clicked() {
                        action = Some(PatternAction::Delete);
                    }
                    if rows::button(ui, "Convert to Tracks", 14.0).on_hover_text("Keep the copper as free tracks and arcs, no longer a pattern").clicked() {
                        action = Some(PatternAction::Convert);
                    }
                });
            });
        });
        action
    }

    /// Keys while a tuning tool runs: amplitude, gap, corners, miter and Single Side, and on a
    /// picked pattern the same. False for other keys or tools.
    pub(super) fn tune_key(&mut self, key: &str) -> bool {
        let key = key.to_ascii_uppercase();
        if matches!(&self.tool, Tool::Tune(t) if t.edit.is_some()) && matches!(key.as_str(), "ENTER" | "RETURN") {
            return self.tune_confirm_edit();
        }
        let Tool::Tune(t) = &mut self.tool else { return false };
        let width = if let Some(e) = &t.edit {
            self.session.project.boards.get(e.board).and_then(|b| b.tuning(Id(e.id))).and_then(|p| p.lanes.first()).and_then(|l| l.base.first().map(|s| s.width))
        } else {
            t.start.as_ref().and_then(|s| self.session.project.boards.get(s.board)?.items.iter().find(|i| i.id.0 == s.track)).and_then(|i| if let pcb::Kind::Track { width, .. } = i.kind { Some(width) } else { None })
        };
        let Some(said) = t.step(&key, width.unwrap_or(coppercraft_model::geom::mm(0.2))) else { return false };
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
    use super::super::DocKind;
    use super::super::popout::fake;
    use super::super::tune_suggest::tests::{click_properties, properties_frame};
    use super::*;
    use coppercraft_model::geom::{mm as nm, pt};
    use coppercraft_model::tuning::{Lane, Straight};

    #[test]
    fn rounded_trombone_properties_reach_engine_preview_and_survive_edits() {
        let ctx = egui::Context::default();
        let mut s = Shell::new(&ctx, None);
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board tab");
        let id = s.session.project.new_id();
        {
            let b = &mut s.session.project.boards[0];
            b.nets = vec![pcb::Net { name: "D+".into() }];
            let corners = [pt(nm(-10.0), nm(-10.0)), pt(nm(30.0), nm(-10.0)), pt(nm(30.0), nm(10.0)), pt(nm(-10.0), nm(10.0))];
            b.outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
            b.items.push(pcb::Item { id, origin: None, net: Some(NetId(0)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(0, 0), b: pt(nm(20.0), 0), width: nm(0.2) } }.into());
        }
        assert!(s.tune_tool("pcb.route.tune_length"));
        if let Tool::Tune(t) = &mut s.tool {
            t.target = "22mm".into();
            t.amplitude = "2mm".into();
        }
        click_properties(&ctx, &mut s, "Trombone");
        click_properties(&ctx, &mut s, "Square");
        click_properties(&ctx, &mut s, "Rounded");
        properties_frame(&ctx, &mut s, vec![]);
        let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
        assert_eq!((t.style, t.corners), (coppercraft_route::Style::Trombone, coppercraft_model::tuning::TuningCorners::Rounded), "the Properties selection survives redraw");

        let from = pt(nm(4.0), 0);
        let to = pt(nm(16.0), 0);
        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        let rounded = {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let pv = s.tune_preview(t, to).expect("a rounded trombone preview");
            assert!(pv.error.is_none(), "{:?}", pv.error);
            assert!(!pv.paths.is_empty(), "the preview draws the rounded trombone");
            pv
        };
        click_properties(&ctx, &mut s, "Square");
        {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            assert_eq!(t.corners, coppercraft_model::tuning::TuningCorners::Square, "editing corners in Properties updates the tool");
            assert!(t.preview.borrow().is_none(), "editing corners drops the stale preview");
        }
        let square = {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let pv = s.tune_preview(t, to).expect("a square trombone preview");
            assert!(pv.error.is_none(), "{:?}", pv.error);
            pv
        };
        assert_ne!(square.paths, rounded.paths, "the corner choice changes the redrawn preview");
        click_properties(&ctx, &mut s, "Rounded");
        {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            assert_eq!(t.corners, coppercraft_model::tuning::TuningCorners::Rounded, "the rounded choice is edited back in");
            assert!(t.preview.borrow().is_none(), "switching corners back drops the square preview");
        }

        assert!(s.tune_click(to, Click::Left, nm(0.5)));
        let b = &s.session.project.boards[0];
        let tuning = b.tunings.last().expect("the second click commits the rounded trombone");
        assert_eq!(tuning.settings.style, TuningStyle::Trombone, "the Trombone selection reaches the engine params");
        assert_eq!(tuning.settings.corners, TuningCorners::Rounded, "the Rounded selection reaches the engine params");
        let radii: Vec<Coord> = tuning.members().filter_map(|id| b.items.iter().find(|i| i.id == id)).filter_map(|i| if let pcb::Kind::Arc { arc, .. } = &i.kind { Some(arc.radius) } else { None }).collect();
        assert!(!radii.is_empty(), "rounded corners are drawn as arcs: {:?}", s.messages.last());
        assert!(radii.iter().all(|&r| r > 0), "the rounded corners keep a positive radius: {radii:?}");
        assert!(s.tune_tool("pcb.route.diff_pair_length_tuning"));
        let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
        assert_eq!((t.style, t.corners), (coppercraft_route::Style::Trombone, coppercraft_model::tuning::TuningCorners::Rounded), "switching tuning tools keeps the pattern properties");
        let dropped = t.dropped();
        assert_eq!((dropped.style, dropped.corners), (coppercraft_route::Style::Trombone, coppercraft_model::tuning::TuningCorners::Rounded), "dropping the run keeps the pattern properties");
    }

    #[test]
    fn a_size_key_on_a_fitted_pattern_steps_from_the_size_on_show() {
        let settings = TuningSettings { size: TuningSize::Auto, amplitude: nm(0.6), space: nm(0.9), ..Default::default() };
        let mut e = Edit::new(0, 1, settings.clone());
        *e.preview.borrow_mut() = Some(EditPreview { settings, amplitude: nm(0.4), space: nm(0.3), ..Default::default() });
        step_edit(&mut e, ".", nm(0.2)).unwrap();
        assert_eq!((e.settings.size, e.settings.amplitude, e.settings.space), (TuningSize::Manual, nm(0.6), nm(0.3)));
    }

    fn shell_board() -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).expect("new project has a board");
        s.units_mm = true;
        s
    }

    fn shell_with_pattern() -> (Shell, u64) {
        let mut s = shell_board();
        for (name, x) in [("a", "0mm"), ("b", "20mm")] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "0mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["20mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        let r = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0.4mm"})).unwrap();
        let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
        (s, id)
    }

    fn shell_with_pair_pattern() -> (Shell, u64) {
        let mut s = shell_board();
        let at = |x: f64, y: f64| (0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y);
        let mut first = 0;
        for (net, y) in [("D+", 0.0), ("D-", -0.4)] {
            for (name, x) in [("a", 0.0), ("b", 20.0)] {
                let (px, py) = at(x, y);
                s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [format!("{px}mm"), format!("{py}mm")], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": net})).unwrap();
            }
            let (ax, ay) = at(0.0, y);
            let (bx, by) = at(20.0, y);
            s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[format!("{ax}mm"), format!("{ay}mm")], [format!("{bx}mm"), format!("{by}mm")]], "width": "0.2mm", "net": net})).unwrap();
            if first == 0 {
                first = s.session.project.boards[0].items.last().unwrap().id.0;
            }
        }
        s.session.run("pcb.design.diff_pair.add", json!({"board": 0, "name": "D", "pos": "D+", "neg": "D-"})).ok();
        let r = s.session.run("pcb.route.tune_length", json!({"board": 0, "item": first, "pair": "D", "target": "24mm"})).unwrap();
        let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
        (s, id)
    }

    fn press_key(s: &mut Shell, ctx: &egui::Context, key: egui::Key) {
        let event = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let input = egui::RawInput { events: vec![event(true), event(false)], ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| s.handle_keys(ui.ctx()));
        out.textures_delta.clear();
    }

    #[test]
    fn a_pair_pattern_says_its_skew_as_a_number() {
        let ctx = egui::Context::default();
        let (mut s, id) = shell_with_pair_pattern();
        let member = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].members[1];
        s.session.run("edit.select", serde_json::json!({"items": [coppercraft_engine::Sel::Board { board: 0, id: member.0 }]})).unwrap();
        let seen = super::super::tune_suggest::tests::properties_frame(&ctx, &mut s, vec![]);
        let b = &s.session.project.boards[0];
        let apart = coppercraft_drc::net_length(b, NetId(0)).abs_diff(coppercraft_drc::net_length(b, NetId(1))) as Coord;
        let at = seen.iter().position(|t| t.0 == "Skew").unwrap_or_else(|| panic!("a Skew row: {seen:?}"));
        assert_eq!(seen[at + 1].0, length(apart, s.units_mm), "{seen:?}");
    }

    fn shell_with_bent_pattern() -> (Shell, u64) {
        let mut s = shell_board();
        for (name, x, y) in [("a", 0.0, 0.0), ("b", 10.0, 10.0)] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["10mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        let a = s.session.project.boards[0].items.last().unwrap().id;
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "0mm"], ["10mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        let b = s.session.project.boards[0].items.last().unwrap().id;
        let id = s.session.project.new_id();
        let settings = TuningSettings {
            amplitude: nm(1.0),
            space: nm(0.4),
            target: Some(nm(22.0)),
            target_from: TargetFrom::Manual,
            size: TuningSize::Auto,
            corners: TuningCorners::Square,
            single_side: false,
            ..Default::default()
        };
        let base = vec![Straight { a: pt(0, 0), b: pt(nm(10.0), 0), width: nm(0.2) }, Straight { a: pt(nm(10.0), 0), b: pt(nm(10.0), nm(10.0)), width: nm(0.2) }];
        s.session.project.boards[0].tunings.push(Tuning { id, origin: None, settings, lanes: vec![Lane { base, members: vec![a, b] }] });
        (s, id.0)
    }

    fn all_messages(s: &Shell) -> String {
        s.messages.items.iter().map(|m| m.text.as_str()).collect::<Vec<_>>().join("; ")
    }

    fn wait_for_job(s: &mut Shell, ctx: &egui::Context, what: &str) {
        let start = std::time::Instant::now();
        while s.job_running() {
            assert!(start.elapsed().as_secs() < 60, "{what} never finished: {}", all_messages(s));
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| s.jobs_frame(ui.ctx()));
            out.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn pattern_point(s: &Shell, id: u64) -> Point {
        let b = &s.session.project.boards[0];
        let t = b.tuning(Id(id)).unwrap();
        b.lane_items(&t.lanes[0]).find_map(|i| match &i.kind {
            pcb::Kind::Track { a, b, .. } if a != b => Some(pt((a.x + b.x) / 2, (a.y + b.y) / 2)),
            pcb::Kind::Track { a, .. } => Some(*a),
            pcb::Kind::Arc { arc, .. } => Some(arc.start_point()),
            _ => None,
        }).expect("pattern copper")
    }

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
        let e = target_for(&b, NetId(0), "-1mm", Mode::Single).unwrap_err();
        assert!(e.contains("negative"), "{e}");
        for m in [Mode::Pair, Mode::Skew] {
            assert!(target_for(&b, NetId(0), "", m).unwrap_err().contains("not in a differential pair"));
        }
    }

    #[test]
    fn skew_tuning_commits_the_delay_matched_target() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).expect("the new project has a board");
        {
            let b = &mut s.session.project.boards[0];
            b.items.clear();
            b.nets = vec![pcb::Net { name: "D+".into() }, pcb::Net { name: "D-".into() }];
            let copper = |n, kind| pcb::StackLayer { layer: Some(pcb::Layer::Copper(n)), name: format!("L{n}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
            let core = || pcb::StackLayer { layer: None, name: "Core".into(), kind: pcb::StackKind::Dielectric, thickness: 200_000, material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None };
            b.stack = pcb::LayerStack { layers: vec![copper(0, pcb::StackKind::Signal), core(), copper(1, pcb::StackKind::Signal), core(), copper(2, pcb::StackKind::Plane), core(), copper(3, pcb::StackKind::Signal)] };
            let mut rule = pcb::Rule::new(pcb::RuleKind::MatchedLengths, "M", 1);
            rule.set_scope1("All");
            for (k, v) in [("TOLERANCE", "1mil"), ("USEDELAYUNITS", "TRUE"), ("DELAYTOLERANCE", "1"), ("CHECKNETSINDIFFPAIR", "TRUE")] {
                rule.set(k, v);
            }
            b.rules.push(rule);
            for (id, net, layer, a, e) in [
                (1, 0, 1, pt(0, nm(5.0)), pt(nm(10.0), nm(5.0))),
                (2, 1, 0, pt(0, 0), pt(nm(10.0), 0)),
            ] {
                b.items.push(pcb::Item { id: coppercraft_model::Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(layer), a, b: e, width: nm(0.2) } }.into());
            }
        }
        let b = &s.session.project.boards[0];
        let (before, partner) = (coppercraft_drc::net_length(b, NetId(1)), coppercraft_drc::net_length(b, NetId(0)));
        let expected = target_for(b, NetId(1), "", Mode::Skew).unwrap().length;
        assert!(before < expected && expected != partner, "before {before}, target {expected}, partner {partner}");
        s.tool = Tool::Tune(Box::new(Tune { amplitude: "0.2mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Skew) }));
        let tol = nm(0.5);
        assert!(s.tune_click(pt(nm(1.0), 0), Click::Left, tol));
        assert!(s.tune_click(pt(nm(9.0), 0), Click::Left, tol));
        let after = coppercraft_drc::net_length(&s.session.project.boards[0], NetId(1));
        assert!((after - expected).abs() <= nm(0.03), "after {after}, target {expected}: {:?}", s.messages.last());
    }

    #[test]
    fn punctuation_and_number_keys_step_amplitude_and_gap() {
        let mut t = Tune::new(Mode::Pair);
        assert_eq!(t.step(".", nm(0.2)).as_deref(), Some("Amplitude 1.000 mm"));
        assert_eq!(t.amplitude, "1.000mm");
        t.step(",", nm(0.2));
        t.step(",", nm(0.2));
        assert_eq!(t.amplitude, "0.600mm");
        t.step("3", nm(0.2));
        assert_eq!(t.gap, "0.500mm");
        t.step("4", nm(0.2));
        assert_eq!(t.gap, "0.600mm");
        assert_eq!(t.step("5", nm(0.2)), None);
        for _ in 0..20 {
            t.step(",", nm(0.2));
        }
        assert_eq!(t.amplitude, "0.200mm", "never below one step");
    }

    fn shell_with_track() -> Shell {
        let mut s = shell_board();
        for (name, x) in [("a", "0mm"), ("b", "40mm")] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [x, "0mm"], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["40mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s
    }

    #[test]
    fn a_refused_tuning_click_says_why_on_the_drawing_until_one_works() {
        let mut s = shell_with_track();
        let ctx = egui::Context::default();
        s.dispatch("pcb.route.tune_length");
        set_tune(&mut s, |t| t.target = "1mm".into());
        let tol = 100_000;
        s.tune_click(pt(20_000_000, 0), Click::Left, tol);
        let why = tool_tune(&s).refused.expect("why is on the drawing");
        assert!(why.contains("already"), "{why}");
        assert!(all_messages(&s).contains(&why), "and in the log");
        set_tune(&mut s, |t| {
            t.target = "45mm".into();
            t.miter = 1000.0;
        });
        s.tune_click(pt(20_000_000, 0), Click::Left, tol);
        assert_eq!(tool_tune(&s).refused, None, "a click that works takes it away");
        // What the engine refuses at the second click is shown the same way.
        s.tune_click(pt(25_000_000, 3_000_000), Click::Left, tol);
        wait_for_job(&mut s, &ctx, "the refusal");
        let why = tool_tune(&s).refused.expect("why is on the drawing");
        assert!(why.contains("miter"), "{why}");
    }

    fn shell_with_bent_track() -> Shell {
        let mut s = shell_board();
        for (name, x, y) in [("a", 0.0, 0.0), ("b", 20.0, 10.0)] {
            s.session.run("pcb.place.pad", json!({"board": 0, "name": name, "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": "A"})).unwrap();
        }
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["0mm", "0mm"], ["10mm", "0mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "0mm"], ["20mm", "10mm"]], "width": "0.2mm", "net": "A"})).unwrap();
        s
    }

    fn committed_paths(b: &Board, id: u64) -> Vec<Vec<Point>> {
        let t = b.tuning(Id(id)).expect("the pattern");
        t.lanes.iter().map(|lane| {
            lane.members.iter().flat_map(|m| b.items.iter().find(|i| i.id == *m)).flat_map(|i| match &i.kind {
                pcb::Kind::Track { a, b, .. } => vec![*a, *b],
                pcb::Kind::Arc { arc, .. } => arc.flatten(1000),
                _ => vec![],
            }).collect()
        }).collect()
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
        assert_eq!(t.step("1", nm(0.2)).as_deref(), Some("Miter 40%"));
        assert_eq!(t.miter, 40.0);
        assert_eq!(t.corners, TuningCorners::MiteredArcs);
        assert_eq!(t.step("2", nm(0.2)).as_deref(), Some("Miter 50%"));
        assert_eq!(t.miter, 50.0);
        assert_eq!(t.step(".", nm(0.2)).as_deref(), Some("Amplitude 1.000 mm"));
        assert_eq!(t.amplitude, "1.000mm");
        t.step(",", nm(0.2));
        t.step(",", nm(0.2));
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
    fn preview_equals_committed_copper_across_a_bend_cancels_and_undoes() {
        let mut s = shell_with_bent_track();
        set_tune(&mut s, |t| {
            t.style = coppercraft_route::Style::Sawtooth;
            t.corners = TuningCorners::MiteredLines;
            t.miter = 30.0;
            t.single_side = true;
            t.target = "28mm".into();
            t.amplitude = "1.2mm".into();
            t.gap = "0.6mm".into();
        });
        let (from, to) = (pt(nm(2.0), 0), pt(nm(18.0), nm(8.0)));
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        assert!(tool_tune(&s).start.is_some(), "{:?}", s.messages.last());
        assert!(s.tune_preview(&tool_tune(&s), to).is_some());
        assert_eq!(*s.session.project.boards[0], before, "preview changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before, "cancel changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert!(tool_tune(&s).start.is_none(), "cancel drops the run");

        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        let t = tool_tune(&s);
        let pv = s.tune_preview(&t, to).expect("the preview across the bend");
        assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
        assert!(!pv.paths.is_empty(), "the preview draws the run");
        assert_eq!(*s.session.project.boards[0], before, "preview changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert!(s.tune_click(to, Click::Left, nm(0.5)));
        let b = &s.session.project.boards[0];
        assert_eq!(b.tunings.len(), 1, "{}", all_messages(&s));
        let id = b.tunings[0].id.0;
        assert_eq!(b.tuning(Id(id)).unwrap().lanes[0].base.len(), 2, "the pattern spans the bend");
        assert_eq!(pv.paths, committed_paths(b, id), "preview copper equals committed copper");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one undo step");
        s.dispatch("edit.undo");
        assert_eq!(*s.session.project.boards[0], before, "undo removes the pattern");
    }

    #[test]
    fn a_board_edit_or_undo_while_tuning_refreshes_the_bend_preview_cache() {
        let mut s = shell_with_bent_track();
        set_tune(&mut s, |t| {
            t.style = coppercraft_route::Style::Sawtooth;
            t.corners = TuningCorners::MiteredLines;
            t.miter = 30.0;
            t.single_side = true;
            t.target = "28mm".into();
            t.amplitude = "1.2mm".into();
            t.gap = "0.6mm".into();
        });
        let (from, to) = (pt(nm(2.0), 0), pt(nm(18.0), nm(8.0)));
        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        let track = tool_tune(&s).start.clone().expect("the run start").track;
        let first = s.tune_preview(&tool_tune(&s), to).expect("the preview");
        assert!(first.error.is_none(), "{:?}: {}", first.error, all_messages(&s));
        let before = (*s.session.project.boards[0]).clone();
        assert!(s.tune_preview(&tool_tune(&s), to).is_some());
        assert_eq!(*s.session.project.boards[0], before, "a cached preview changes nothing");
        let other = s.session.project.boards[0].items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Track { .. } if i.id.0 != track => Some(i.id.0),
            _ => None,
        }).expect("the other track of the bend");
        s.session.run("pcb.items.set", json!({"items": [
            {"in": "board", "board": 0, "id": track},
            {"in": "board", "board": 0, "id": other},
        ], "width": "0.3mm"})).unwrap();
        let second = s.tune_preview(&tool_tune(&s), to).expect("the preview after the board edit");
        assert!(second.error.is_none(), "{:?}: {}", second.error, all_messages(&s));
        assert_ne!(second, first, "the preview follows the board, not its cache");
        assert_eq!(second.width, nm(0.3), "the preview uses the edited track");
        s.dispatch("edit.undo");
        let undone = s.tune_preview(&tool_tune(&s), to).expect("the preview after undo");
        assert_eq!(undone, first, "undo refreshes the cached preview");
    }

    #[test]
    fn changing_a_control_or_cancelling_clears_the_bend_preview() {
        let mut s = shell_with_bent_track();
        set_tune(&mut s, |t| {
            t.style = coppercraft_route::Style::Sawtooth;
            t.corners = TuningCorners::MiteredLines;
            t.miter = 30.0;
            t.single_side = true;
            t.target = "28mm".into();
            t.amplitude = "1.2mm".into();
            t.gap = "0.6mm".into();
        });
        let (from, to) = (pt(nm(2.0), 0), pt(nm(18.0), nm(8.0)));
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        let first = s.tune_preview(&tool_tune(&s), to).expect("the preview");
        assert!(first.error.is_none(), "{:?}: {}", first.error, all_messages(&s));
        assert!(s.press_text(".").is_none(), "the key goes to the tuning tool");
        let second = s.tune_preview(&tool_tune(&s), to).expect("the preview after changing the amplitude");
        assert!(second.error.is_none(), "{:?}: {}", second.error, all_messages(&s));
        assert_ne!(second.paths, first.paths, "the preview follows the controls, not its cache");
        assert_eq!(*s.session.project.boards[0], before, "previewing changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before, "cancel changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        let t = tool_tune(&s);
        assert!(t.start.is_none(), "cancel drops the run");
        assert!(t.preview.borrow().is_none(), "cancel drops the cached preview");
    }

    #[test]
    fn moving_the_start_on_the_same_track_invalidates_the_preview_cache() {
        let mut s = shell_with_track();
        set_tune(&mut s, |t| {
            t.style = coppercraft_route::Style::Sawtooth;
            t.corners = TuningCorners::MiteredLines;
            t.miter = 30.0;
            t.target = "42mm".into();
            t.amplitude = "1.4mm".into();
            t.gap = "0.8mm".into();
        });
        let (from, moved, to) = (pt(nm(2.0), 0), pt(nm(6.0), 0), pt(nm(38.0), 0));
        assert!(s.tune_click(from, Click::Left, nm(0.5)));
        let first = {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            s.tune_preview(t, to).expect("the preview")
        };
        assert!(first.error.is_none(), "{:?}: {}", first.error, all_messages(&s));
        assert!(!first.paths.is_empty(), "the preview draws the run");
        let track = tool_tune(&s).start.clone().expect("the run start").track;
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("the tuning tool is active") };
            let start = t.start.as_mut().expect("the run start");
            assert_eq!(start.track, track, "the start moves on the same track");
            start.at = moved;
            assert!(t.preview.borrow().is_some(), "the old preview is still cached");
        }
        let second = {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            s.tune_preview(t, to).expect("the preview after moving the start")
        };
        assert!(second.error.is_none(), "{:?}: {}", second.error, all_messages(&s));
        assert_ne!(second.paths, first.paths, "the start position invalidates the cached preview");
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

    #[test]
    fn pattern_keys_step_size_miter_corners_and_single_side() {
        let settings = TuningSettings { amplitude: nm(1.0), space: nm(0.5), corners: TuningCorners::MiteredLines, miter: 30.0, style: TuningStyle::Sawtooth, size: TuningSize::Manual, target_from: TargetFrom::Manual, ..Default::default() };
        let mut t = Tune::new(Mode::Single);
        t.edit = Some(Edit { board: 0, id: 7, settings, target_changed: false, match_to: None, preview: RefCell::default(), run: None });
        assert_eq!(t.step(".", nm(0.2)).as_deref(), Some("Amplitude 1.200 mm"));
        assert_eq!(t.step("3", nm(0.2)).as_deref(), Some("Space 0.400 mm"));
        assert_eq!(t.step("2", nm(0.2)).as_deref(), Some("Miter 40%"));
        assert_eq!(t.step("1", nm(0.2)).as_deref(), Some("Miter 30%"));
        assert_eq!(t.step("Space", nm(0.2)).as_deref(), Some("Corners Square"));
        assert_eq!(t.step("Space", nm(0.2)).as_deref(), Some("Corners Rounded"));
        assert_eq!(t.step("Space", nm(0.2)).as_deref(), Some("Corners Mitered arcs"));
        assert_eq!(t.step("s", nm(0.2)).as_deref(), Some("Single Side Off"));
        let e = t.edit.as_ref().unwrap();
        assert_eq!((e.settings.amplitude, e.settings.space, e.settings.miter, e.settings.corners), (nm(1.2), nm(0.4), 30.0, TuningCorners::MiteredArcs));
        assert!(!e.settings.single_side && e.settings.style == TuningStyle::Sawtooth);
        let p = edit_params(e);
        assert!(p.get("from").is_none() && p.get("to").is_none(), "the run and bends stay: {p}");
    }

    #[test]
    fn picking_a_placed_pattern_previews_and_confirms_one_undo_step() {
        let (mut s, id) = shell_with_pattern();
        let b = &s.session.project.boards[0];
        let original = b.tuning(Id(id)).unwrap().settings.clone();
        let base = b.tuning(Id(id)).unwrap().lanes[0].base.clone();
        let at = pattern_point(&s, id);
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("pattern picked");
            assert_eq!((e.board, e.id), (0, id));
            assert_eq!(e.settings, original);
        }
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "picking changes nothing");
        assert!(s.press_text(".").is_none(), "key goes to the tuning tool");
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().unwrap();
            assert_eq!(e.settings.amplitude, original.amplitude + nm(0.2));
            assert_eq!(e.settings.size, TuningSize::Manual);
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}", pv.error);
            assert!(!pv.paths.is_empty(), "preview shows the drawn pattern");
            assert!(pv.length >= original.target.unwrap_or(0) - 1000, "live length {}", pv.length);
        }
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "preview changes nothing");
        assert!(s.press_text("Enter").is_none());
        assert_eq!(s.session.edits, edits + 1, "one undoable edit");
        assert_eq!(s.session.undo.len(), undos + 1, "one undo step");
        let b = &s.session.project.boards[0];
        assert_eq!(b.tuning(Id(id)).unwrap().settings.amplitude, original.amplitude + nm(0.2));
        assert_eq!(b.tuning(Id(id)).unwrap().lanes[0].base, base, "the run stays put");
        s.dispatch("edit.undo");
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings, original);
    }

    #[test]
    fn edit_size_and_target_controls_preview_cancel_and_confirm_as_one_undo() {
        let (mut s, id) = shell_with_pattern();
        let ctx = s.jobs.ctx().clone();
        let before = (*s.session.project.boards[0]).clone();
        let original = before.tuning(Id(id)).unwrap().settings.clone();
        let base = before.tuning(Id(id)).unwrap().lanes[0].base.clone();
        let at = pattern_point(&s, id);
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("tuning tool") };
            t.edit.as_mut().expect("pattern picked").set_size(TuningSize::Auto);
        }
        let first = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("pattern picked");
            assert_eq!(edit_params(e)["size"], json!("auto"));
            assert!(edit_params(e).get("amplitude").is_none() && edit_params(e).get("space").is_none());
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
            assert_eq!(pv.target, Some(nm(26.0)));
            assert!((pv.length - nm(26.0)).abs() <= 1_000, "auto reaches the target: {}", pv.length);
            assert!(!pv.paths.is_empty(), "preview shows the fitted pattern");
            pv
        };
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("tuning tool") };
            t.edit.as_mut().expect("pattern picked").set_target(nm(24.0));
        }
        let second = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("pattern picked");
            let p = edit_params(e);
            assert_eq!((p["size"].as_str(), p["target"].as_i64(), p.get("amplitude").is_some()), (Some("auto"), Some(nm(24.0)), false));
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
            assert_eq!(pv.target, Some(nm(24.0)), "the target control sets the target");
            assert!((pv.length - nm(24.0)).abs() <= 1_000, "preview reaches the typed target: {}", pv.length);
            assert_ne!(pv.paths, first.paths, "the target changes the preview");
            pv
        };
        assert_eq!(*s.session.project.boards[0], before, "preview changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));

        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before, "Esc changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert!(tool_tune(&s).edit.is_none(), "Esc cancels the picked pattern");

        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("tuning tool") };
            let e = t.edit.as_mut().expect("pattern picked again");
            e.set_size(TuningSize::Auto);
            e.set_target(nm(24.0));
        }
        let preview = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("pattern picked again");
            let pv = s.edit_preview(e);
            assert_eq!(pv.paths, second.paths, "the preview is fresh after cancel");
            pv
        };
        s.jobs.wait_not_at_all();
        assert!(s.press_text("Enter").is_none());
        assert!(s.job_running(), "Enter confirms through an engine job");
        wait_for_job(&mut s, &ctx, "the pattern size and target edit");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one async undo step: {}", all_messages(&s));
        let b = &s.session.project.boards[0];
        let t = b.tuning(Id(id)).unwrap();
        assert_eq!((t.settings.size, t.settings.target), (TuningSize::Auto, Some(nm(24.0))));
        assert_eq!(t.lanes[0].base, base, "the run stays put");
        let net = b.net("A").expect("net A");
        assert!((coppercraft_drc::net_length(b, net) - nm(24.0)).abs() <= 1_000, "committed target accuracy");
        assert_eq!(preview.paths, tuning_paths(b, t), "preview copper equals committed copper");
        s.dispatch("edit.undo");
        assert_eq!(*s.session.project.boards[0], before, "undo restores the pattern: {}", all_messages(&s));
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings, original);
    }

    #[test]
    fn manual_size_adjustments_select_manual_and_auto_can_be_chosen_again() {
        let (mut s, id) = shell_with_bent_pattern();
        let before = (*s.session.project.boards[0]).clone();
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            assert_eq!(t.edit.as_ref().unwrap().settings.size, TuningSize::Auto);
        }
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("tuning tool") };
            let e = t.edit.as_mut().unwrap();
            e.set_size(TuningSize::Manual);
            let p = edit_params(e);
            assert_eq!((p["size"].as_str(), p.get("amplitude").is_some(), p.get("space").is_some()), (Some("manual"), true, true));
            e.set_size(TuningSize::Auto);
            let p = edit_params(e);
            assert_eq!((p["size"].as_str(), p.get("amplitude").is_some(), p.get("space").is_some()), (Some("auto"), false, false));
        }
        for (key, field) in [(".", "amplitude"), ("3", "space")] {
            {
                let Tool::Tune(t) = &mut s.tool else { panic!("tuning tool") };
                t.edit.as_mut().unwrap().set_size(TuningSize::Auto);
            }
            assert!(s.press_text(key).is_none(), "the key goes to the tuning tool");
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().unwrap();
            assert_eq!(e.settings.size, TuningSize::Manual, "{key} selects Manual");
            if field == "amplitude" {
                assert!(e.settings.amplitude > 0);
            } else {
                assert!(e.settings.space > 0);
            }
        }
        assert_eq!(*s.session.project.boards[0], before, "changing controls changes nothing yet");
        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before, "Esc changes nothing");
        assert!(tool_tune(&s).edit.is_none(), "Esc drops the picked pattern");
    }

    #[test]
    fn editing_a_pair_pattern_keeps_both_lanes_and_confirms_as_one_undo() {
        let (mut s, id) = shell_with_pair_pattern();
        let ctx = s.jobs.ctx().clone();
        let before = (*s.session.project.boards[0]).clone();
        let original = before.tuning(Id(id)).unwrap().settings.clone();
        let lanes = before.tuning(Id(id)).unwrap().lanes.clone();
        assert_eq!(lanes.len(), 2, "the fixture is a two-lane pair pattern");
        let at = pattern_point(&s, id);
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("tuning tool") };
            let e = t.edit.as_mut().expect("pair pattern picked");
            assert_eq!(e.settings.size, TuningSize::Auto);
            e.set_target(nm(26.0));
        }
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("pair pattern picked");
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
            assert_eq!(pv.target, Some(nm(26.0)));
            assert!((pv.length - nm(26.0)).abs() <= 1_000, "pair target accuracy: {}", pv.length);
        }
        assert_eq!(*s.session.project.boards[0], before, "preview changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        s.jobs.wait_not_at_all();
        assert!(s.press_text("Enter").is_none());
        wait_for_job(&mut s, &ctx, "the pair pattern edit");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one async undo step: {}", all_messages(&s));
        let b = &s.session.project.boards[0];
        let t = b.tuning(Id(id)).unwrap();
        assert_eq!(t.lanes.len(), 2, "both lanes are kept");
        assert_eq!(t.lanes[0].base, lanes[0].base);
        assert_eq!(t.lanes[1].base, lanes[1].base);
        assert_eq!(t.settings.target, Some(nm(26.0)));
        for name in ["D+", "D-"] {
            let net = b.net(name).expect("pair net");
            assert!((coppercraft_drc::net_length(b, net) - nm(26.0)).abs() <= 1_000, "{name} reaches the target");
        }
        s.dispatch("edit.undo");
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings, original);
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().lanes, lanes);
    }

    #[test]
    fn escape_cancels_a_picked_pattern_without_changing_it() {
        let (mut s, id) = shell_with_pattern();
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(s.press_text(".").is_none());
        assert!(s.press_text("Space").is_none());
        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before);
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        let Tool::Tune(t) = &s.tool else { panic!("tuning tool stays") };
        assert!(t.edit.is_none(), "edit dropped");
    }

    #[test]
    fn a_board_edit_or_undo_while_editing_refreshes_the_pattern_preview() {
        let (mut s, id) = shell_with_pattern();
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        let first = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("pattern picked");
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}", pv.error);
            assert_eq!(pv.target, Some(nm(26.0)));
            pv
        };
        let edits = s.session.edits;
        s.session.run("pcb.tuning.set", json!({"board": 0, "id": id, "target": "24mm"})).unwrap();
        assert_eq!(s.session.edits, edits + 1);
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("edit stays while the board changes");
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}", pv.error);
            assert_eq!(pv.target, Some(nm(24.0)), "the preview follows the board, not its cache");
            assert_ne!(pv.length, first.length);
        }
        s.dispatch("edit.undo");
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("undo does not drop the picked pattern");
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}", pv.error);
            assert_eq!(pv.target, first.target);
            assert_eq!(pv.length, first.length, "undo refreshes the cached preview");
            assert_eq!(pv.paths, first.paths);
        }
    }

    #[test]
    fn picked_pattern_keys_work_as_real_key_events_and_confirm_runs_as_one_job() {
        let (mut s, id) = shell_with_pattern();
        let ctx = s.jobs.ctx().clone();
        let at = pattern_point(&s, id);
        let original = s.session.project.boards[0].tuning(Id(id)).unwrap().settings.clone();
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        press_key(&mut s, &ctx, egui::Key::Space);
        let changed = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("still picked");
            assert_ne!(e.settings.corners, original.corners);
            e.settings.corners
        };
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        press_key(&mut s, &ctx, egui::Key::Escape);
        assert_eq!(*s.session.project.boards[0], before, "Esc leaves the board alone");
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool stays") };
            assert!(t.edit.is_none(), "Esc cancels the picked pattern");
        }
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        press_key(&mut s, &ctx, egui::Key::Space);
        s.jobs.wait_not_at_all();
        press_key(&mut s, &ctx, egui::Key::Enter);
        assert!(s.job_running(), "Enter confirms through an engine job");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "the board waits for the job");
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings, original);
        wait_for_job(&mut s, &ctx, "the pattern edit");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one async undo step: {}", all_messages(&s));
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings.corners, changed, "the edited corners: {}", all_messages(&s));
        assert!(s.messages.last().is_some_and(|m| m.starts_with("Length Tuning Pattern:")), "no confirmation message: {}", all_messages(&s));
        s.dispatch("edit.undo");
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings, original);
    }

    #[test]
    fn editing_a_bent_pattern_keeps_its_bend_path() {
        let (mut s, id) = shell_with_bent_pattern();
        let ctx = s.jobs.ctx().clone();
        let before_settings = s.session.project.boards[0].tuning(Id(id)).unwrap().settings.clone();
        let before_base = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].base.clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(s.press_text("Space").is_none());
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().unwrap();
            assert_eq!(e.settings.corners, TuningCorners::Rounded);
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
        }
        s.jobs.wait_not_at_all();
        assert!(s.press_text("Enter").is_none());
        assert!(s.job_running(), "Enter confirms through an engine job");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "the board waits for the job");
        wait_for_job(&mut s, &ctx, "the bent pattern edit");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one async undo step: {}", all_messages(&s));
        let b = &s.session.project.boards[0];
        let t = b.tuning(Id(id)).unwrap();
        assert_eq!(t.lanes[0].base, before_base, "the bend path is kept: {}", all_messages(&s));
        assert_eq!(t.lanes[0].base.len(), 2);
        assert_eq!(t.settings.corners, TuningCorners::Rounded, "the edited corners: {}", all_messages(&s));
        let bends = s.session.run("pcb.tuning.list", json!({})).unwrap()["patterns"][0]["bends"].clone();
        assert_eq!(bends, json!([[nm(10.0), 0]]), "the bends after editing: {}", all_messages(&s));
        s.dispatch("edit.undo");
        assert_eq!(s.session.project.boards[0].tuning(Id(id)).unwrap().settings, before_settings, "undo restores the bent pattern: {}", all_messages(&s));
    }

    #[test]
    fn bent_pattern_edit_preview_matches_commit_and_cancels() {
        let (mut s, id) = shell_with_bent_pattern();
        let ctx = s.jobs.ctx().clone();
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(s.press_text("Space").is_none());
        let preview_before_cancel = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("bent pattern picked");
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
            assert!(!pv.paths.is_empty(), "the preview draws the bent pattern");
            pv
        };
        assert_eq!(*s.session.project.boards[0], before, "preview changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before, "cancel changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool stays") };
            assert!(t.edit.is_none(), "cancel drops the bent edit");
        }

        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(s.press_text("Space").is_none());
        let preview = {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("bent pattern picked again");
            let pv = s.edit_preview(e);
            assert_eq!(pv.paths, preview_before_cancel.paths, "the preview is fresh after cancel");
            pv
        };
        s.jobs.wait_not_at_all();
        assert!(s.press_text("Enter").is_none());
        assert!(s.job_running(), "Enter confirms through an engine job");
        wait_for_job(&mut s, &ctx, "the bent pattern edit");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one async undo step: {}", all_messages(&s));
        let b = &s.session.project.boards[0];
        let t = b.tuning(Id(id)).unwrap();
        assert_eq!(preview.paths, tuning_paths(b, t), "edit preview copper equals committed copper");
        s.dispatch("edit.undo");
        assert_eq!(*s.session.project.boards[0], before, "undo restores the bent pattern: {}", all_messages(&s));
    }

    fn tune_panel_frame(s: &mut Shell, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        fake::pass(ctx, events, |ui| {
            s.tune_props(ui);
        })
        .0
    }

    fn click_tune_panel(s: &mut Shell, ctx: &egui::Context, label: &str) {
        let shown = tune_panel_frame(s, ctx, vec![]);
        let at = shown.iter().rfind(|t| t.0 == label).unwrap_or_else(|| panic!("{label} is not in {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        for events in fake::click(at) {
            tune_panel_frame(s, ctx, events);
        }
    }

    #[test]
    fn delete_pattern_button_restores_straight_copper_closes_edit_and_undoes() {
        let (mut s, id) = shell_with_pattern();
        let ctx = s.jobs.ctx().clone();
        let at = pattern_point(&s, id);
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(tool_tune(&s).edit.is_some());
        s.jobs.wait_not_at_all();
        click_tune_panel(&mut s, &ctx, "Delete Pattern");
        assert!(s.job_running(), "Delete Pattern runs through an engine job");
        assert!(tool_tune(&s).edit.is_some(), "edit stays while the command runs");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "the board waits for the job");
        wait_for_job(&mut s, &ctx, "delete pattern");
        assert!(tool_tune(&s).edit.is_none(), "edit closes once Delete Pattern succeeds: {}", all_messages(&s));
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one undo step: {}", all_messages(&s));
        let b = &s.session.project.boards[0];
        assert!(b.tunings.is_empty());
        let tracks: Vec<_> = b.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Track { a, b, .. } => Some(a.distance(*b).round() as i64),
            _ => None,
        }).collect();
        assert_eq!(tracks, vec![20 * nm(1.0)], "the original straight track takes the bumps' place");
        s.dispatch("edit.undo");
        assert_eq!(*s.session.project.boards[0], before, "undo brings the pattern back");
    }

    #[test]
    fn convert_to_tracks_button_keeps_the_copper_closes_edit_and_undoes() {
        let (mut s, id) = shell_with_pattern();
        let ctx = s.jobs.ctx().clone();
        let at = pattern_point(&s, id);
        let before = (*s.session.project.boards[0]).clone();
        let items = s.session.project.boards[0].items.clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(tool_tune(&s).edit.is_some());
        s.jobs.wait_not_at_all();
        click_tune_panel(&mut s, &ctx, "Convert to Tracks");
        assert!(s.job_running(), "Convert to Tracks runs through an engine job");
        assert!(tool_tune(&s).edit.is_some(), "edit stays while the command runs");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "the board waits for the job");
        wait_for_job(&mut s, &ctx, "convert to tracks");
        assert!(tool_tune(&s).edit.is_none(), "edit closes once Convert to Tracks succeeds: {}", all_messages(&s));
        assert_eq!((s.session.edits, s.session.undo.len()), (edits + 1, undos + 1), "one undo step: {}", all_messages(&s));
        let b = &s.session.project.boards[0];
        assert!(b.tunings.is_empty());
        assert_eq!(b.items, items, "the copper is unchanged");
        s.dispatch("edit.undo");
        assert_eq!(*s.session.project.boards[0], before, "undo brings the pattern back");
    }

    #[test]
    fn a_refused_pattern_action_keeps_editing_its_error_and_undo() {
        let (mut s, id) = shell_with_pattern();
        let ctx = s.jobs.ctx().clone();
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        assert!(tool_tune(&s).edit.is_some());
        s.session.run("pcb.tuning.delete", json!({"board": 0, "id": id})).unwrap();
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        s.messages.items.clear();
        s.jobs.wait_not_at_all();
        click_tune_panel(&mut s, &ctx, "Delete Pattern");
        assert!(s.job_running());
        wait_for_job(&mut s, &ctx, "refused Delete Pattern");
        assert!(tool_tune(&s).edit.is_some(), "a refused action leaves edit open");
        assert_eq!(*s.session.project.boards[0], before, "a refused action changes nothing");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos), "a refused action adds no undo step");
        assert!(s.messages.items.iter().any(|m| m.source == "Delete Pattern" && m.text.contains("not a length tuning pattern")), "the refusal stays in Messages: {}", all_messages(&s));
    }

    #[test]
    fn an_imported_pattern_can_be_picked_and_cancelled() {
        let (mut s, id) = shell_with_bent_pattern();
        s.session.project.boards[0].tunings.iter_mut().find(|t| t.id == Id(id)).unwrap().origin = Some(coppercraft_model::Origin { file: "B.PcbDoc".into(), stream: "SmartUnions".into(), index: 0 });
        let before = (*s.session.project.boards[0]).clone();
        let (edits, undos) = (s.session.edits, s.session.undo.len());
        let at = pattern_point(&s, id);
        s.tool = Tool::Tune(Box::new(Tune::new(Mode::Single)));
        assert!(s.tune_click(at, Click::Left, nm(0.5)));
        {
            let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
            let e = t.edit.as_ref().expect("imported pattern picked");
            assert_eq!((e.board, e.id), (0, id));
            let pv = s.edit_preview(e);
            assert!(pv.error.is_none(), "{:?}: {}", pv.error, all_messages(&s));
        }
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undos));
        assert_eq!(s.press_text("Esc").as_deref(), Some("app.cancel"));
        s.dispatch("app.cancel");
        assert_eq!(*s.session.project.boards[0], before);
        let Tool::Tune(t) = &s.tool else { panic!("tuning tool stays") };
        assert!(t.edit.is_none(), "edit dropped");
    }

    const GROUP_TARGET: i64 = 12_000_001;

    fn group_shell() -> (Shell, NetId) {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        for (name, y, length) in [("LONG", 2_000_000, GROUP_TARGET), ("D+", 5_000_000, GROUP_TARGET - 1)] {
            for x in [5_000_000, 5_000_000 + length] {
                s.session.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.1mm"], "shape": "rect", "name": name, "net": name})).unwrap();
            }
            s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[5_000_000, y], [5_000_000 + length, y]], "width": "0.254mm", "net": name})).unwrap();
        }
        let names: Vec<String> = s.session.project.boards[0].nets.iter().map(|net| format!("InNet('{}')", net.name)).collect();
        s.session.run("rules.set", json!({"name": "Group", "kind": "MatchedLengths", "scope1": names.join(" or "), "values": {"TOLERANCE": "0.01mm"}})).unwrap();
        let dplus = s.session.project.boards[0].net("D+").unwrap();
        (s, dplus)
    }

    fn pair_shell() -> (Shell, NetId, NetId) {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).expect("the new project has a board");
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
        for (name, y, length) in [("LONG", 2_000_000, GROUP_TARGET), ("D+", 5_000_000, GROUP_TARGET - 1), ("D-", 6_000_000, GROUP_TARGET - 1)] {
            for x in [5_000_000, 5_000_000 + length] {
                s.session.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.1mm"], "shape": "rect", "name": name, "net": name})).unwrap();
            }
            s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[5_000_000, y], [5_000_000 + length, y]], "width": "0.254mm", "net": name})).unwrap();
        }
        s.session.run("pcb.diff_pair.set", json!({"board": 0, "name": "D", "positive": "D+", "negative": "D-"})).unwrap();
        let names: Vec<String> = s.session.project.boards[0].nets.iter().map(|net| format!("InNet('{}')", net.name)).collect();
        s.session.run("rules.set", json!({"name": "Group", "kind": "MatchedLengths", "scope1": names.join(" or "), "values": {"TOLERANCE": "0.01mm"}})).unwrap();
        let pos = s.session.project.boards[0].net("D+").unwrap();
        let neg = s.session.project.boards[0].net("D-").unwrap();
        (s, pos, neg)
    }

    #[test]
    fn skew_tuning_commits_the_delay_matched_target_from_the_rules() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.active = s.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).expect("the new project has a board");
        s.units_mm = true;
        {
            let b = &mut s.session.project.boards[0];
            b.items.clear();
            b.nets = vec![pcb::Net { name: "D+".into() }, pcb::Net { name: "D-".into() }];
            let copper = |n, kind| pcb::StackLayer { layer: Some(pcb::Layer::Copper(n)), name: format!("L{n}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
            let core = || pcb::StackLayer { layer: None, name: "Core".into(), kind: pcb::StackKind::Dielectric, thickness: 200_000, material: String::new(), dielectric_constant: Some(4.2), ply: None, altium: None };
            b.stack = pcb::LayerStack { layers: vec![copper(0, pcb::StackKind::Signal), core(), copper(1, pcb::StackKind::Signal), core(), copper(2, pcb::StackKind::Plane), core(), copper(3, pcb::StackKind::Signal)] };
            let mut rule = pcb::Rule::new(pcb::RuleKind::MatchedLengths, "Skew", 1);
            rule.set_scope1("InAnyDifferentialPair");
            for (k, v) in [("TOLERANCE", "1mil"), ("USEDELAYUNITS", "TRUE"), ("DELAYTOLERANCE", "1"), ("CHECKNETSINDIFFPAIR", "TRUE")] {
                rule.set(k, v);
            }
            b.rules.push(rule);
            for (id, net, layer, a, e) in [
                (1, 0, 1, pt(0, nm(5.0)), pt(nm(10.0), nm(5.0))),
                (2, 1, 0, pt(0, 0), pt(nm(10.0), 0)),
            ] {
                b.items.push(pcb::Item { id: coppercraft_model::Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: pcb::Layer::Copper(layer), a, b: e, width: nm(0.2) } }.into());
            }
        }
        let b = &s.session.project.boards[0];
        let (before, partner) = (coppercraft_drc::net_length(b, NetId(1)), coppercraft_drc::net_length(b, NetId(0)));
        let expected = target_for(b, NetId(1), "", Mode::Skew).unwrap();
        assert_eq!(expected.from, TargetFrom::Rules);
        assert!(before < expected.length && expected.length != partner, "before {before}, target {}, partner {partner}", expected.length);
        s.tool = Tool::Tune(Box::new(Tune { amplitude: "0.2mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Skew) }));
        let tol = nm(0.5);
        assert!(s.tune_click(pt(nm(1.0), 0), Click::Left, tol));
        assert!(s.tune_click(pt(nm(9.0), 0), Click::Left, tol));
        let b = &s.session.project.boards[0];
        let pattern = b.tunings.last().expect("the click makes a tuning pattern");
        assert_eq!(pattern.settings.target, Some(expected.length));
        assert_eq!(pattern.settings.target_from, TargetFrom::Rules);
        let after = coppercraft_drc::net_length(b, NetId(1));
        assert!((after - expected.length).abs() <= 1000, "after {after}, target {}, partner {partner}", expected.length);
        let last = s.messages.last().cloned().unwrap_or_default();
        assert!(last.contains(&format!("the {} target", length(expected.length, true))), "{last}");
    }

    #[test]
    fn a_typed_target_stays_manual_and_reaches_a_length_within_rounding() {
        let (mut s, dplus) = group_shell();
        let target = format!("{GROUP_TARGET}nm");
        let typed = target_for(&s.session.project.boards[0], dplus, &target, Mode::Single).unwrap();
        assert_eq!((typed.length, typed.from), (GROUP_TARGET, TargetFrom::Manual));
        s.tool = Tool::Tune(Box::new(Tune { target, amplitude: "0.6mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Single) }));
        let tol = nm(0.5);
        assert!(s.tune_click(pt(6_000_000, 5_000_000), Click::Left, tol));
        let at = pt(11_000_000, 5_000_000);
        let preview_after = {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let preview = s.tune_preview(t, at).expect("the typed target has a preview");
            assert!(!preview.paths.is_empty(), "{preview:?}");
            assert!(preview.error.is_none(), "{preview:?}");
            assert!(preview.after > GROUP_TARGET - 1 && (preview.after - GROUP_TARGET).abs() <= 1000, "{} for {GROUP_TARGET}", preview.after);
            preview.after
        };
        assert!(s.tune_click(at, Click::Left, tol));
        let b = &s.session.project.boards[0];
        let pattern = b.tunings.last().expect("the typed target makes a tuning pattern");
        assert_eq!(pattern.settings.target, Some(GROUP_TARGET));
        assert_eq!(pattern.settings.target_from, TargetFrom::Manual);
        let len = coppercraft_drc::net_length(b, dplus);
        assert_eq!(len, preview_after, "the preview matches the committed length");
        assert!(len > GROUP_TARGET - 1 && (len - GROUP_TARGET).abs() <= 1000, "{len} for {GROUP_TARGET}");
    }

    #[test]
    fn a_rule_target_within_rounding_previews_and_commits_without_bumps() {
        let (mut s, dplus) = group_shell();
        s.units_mm = true;
        s.session.reset_history();
        let edits = s.session.edits;
        let before = coppercraft_drc::net_length(&s.session.project.boards[0], dplus);
        s.tool = Tool::Tune(Box::new(Tune { amplitude: "0.6mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Single) }));
        let tol = nm(0.5);
        assert!(s.tune_click(pt(6_000_000, 5_000_000), Click::Left, tol));
        let at = pt(11_000_000, 5_000_000);
        {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let preview = s.tune_preview(t, at).expect("the rule target has a preview");
            assert!(preview.paths.is_empty(), "{preview:?}");
            assert_eq!(preview.after, before);
            assert!(preview.error.is_none(), "{preview:?}");
        }
        assert!(s.tune_click(at, Click::Left, tol));
        let b = &s.session.project.boards[0];
        assert_eq!(coppercraft_drc::net_length(b, dplus), before);
        assert!(b.tunings.is_empty(), "a rule target within rounding leaves the board alone");
        let last = s.messages.last().cloned().unwrap_or_default();
        assert!(!last.trim_end().ends_with(':'), "the success message is not empty: {last}");
        assert!(last.contains("within rounding"), "{last}");
        assert!(last.contains("no bumps needed"), "{last}");
        assert!(last.contains(&length(before, true)), "{last}");
        assert!(last.contains(&length(GROUP_TARGET, true)), "{last}");
        assert!(!s.session.dirty);
        assert_eq!(s.session.edits, edits);
        assert!(s.session.history().0.is_empty());
        let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
        assert!(t.start.is_none(), "the no-op does not leave the start marker behind");
        assert!(t.preview.borrow().is_none(), "the no-op does not leave a stale preview");
    }

    #[test]
    fn an_overshot_rule_target_is_reported_as_longer_in_the_current_units() {
        let (mut s, dplus) = group_shell();
        s.units_mm = false;
        s.session.reset_history();
        let edits = s.session.edits;
        let before = coppercraft_drc::net_length(&s.session.project.boards[0], dplus);
        let target = GROUP_TARGET - 5_000_000;
        s.tool = Tool::Tune(Box::new(Tune { amplitude: "0.6mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Single) }));
        let tol = nm(0.5);
        assert!(s.tune_click(pt(6_000_000, 5_000_000), Click::Left, tol));
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("the tuning tool is active") };
            let start = t.start.as_mut().expect("the click started tuning");
            start.target = target;
            *t.preview.borrow_mut() = None;
        }
        let at = pt(11_000_000, 5_000_000);
        {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let preview = s.tune_preview(t, at).expect("the overshot rule target has a preview");
            assert!(preview.paths.is_empty(), "{preview:?}");
            assert_eq!(preview.after, before);
            assert!(preview.error.is_none(), "{preview:?}");
        }
        assert!(s.tune_click(at, Click::Left, tol));
        let b = &s.session.project.boards[0];
        assert_eq!(coppercraft_drc::net_length(b, dplus), before);
        assert!(b.tunings.is_empty());
        let last = s.messages.last().cloned().unwrap_or_default();
        assert!(last.contains("longer than"), "{last}");
        assert!(!last.contains("within rounding"), "{last}");
        assert!(last.contains("no bumps needed"), "{last}");
        assert!(last.contains(&length(before, false)), "{last}");
        assert!(last.contains(&length(target, false)), "{last}");
        assert!(last.contains("mil") && !last.contains(" mm"), "{last}");
        assert!(!s.session.dirty);
        assert_eq!(s.session.edits, edits);
        assert!(s.session.history().0.is_empty());
        let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
        assert!(t.start.is_none() && t.preview.borrow().is_none());
    }

    #[test]
    fn a_paired_rule_target_within_rounding_previews_and_commits_without_bumps() {
        let (mut s, pos, neg) = pair_shell();
        s.units_mm = true;
        s.session.reset_history();
        let edits = s.session.edits;
        let before_pos = coppercraft_drc::net_length(&s.session.project.boards[0], pos);
        let before_neg = coppercraft_drc::net_length(&s.session.project.boards[0], neg);
        s.tool = Tool::Tune(Box::new(Tune { amplitude: "0.6mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Pair) }));
        let tol = nm(0.5);
        assert!(s.tune_click(pt(6_000_000, 5_000_000), Click::Left, tol));
        let at = pt(11_000_000, 5_000_000);
        {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let preview = s.tune_preview(t, at).expect("the paired rule target has a preview");
            assert!(preview.paths.is_empty(), "{preview:?}");
            assert_eq!(preview.after, before_pos);
            assert_eq!(preview.partner, Some(before_neg));
            assert!(preview.error.is_none(), "{preview:?}");
        }
        assert!(s.tune_click(at, Click::Left, tol));
        let b = &s.session.project.boards[0];
        assert_eq!(coppercraft_drc::net_length(b, pos), before_pos);
        assert_eq!(coppercraft_drc::net_length(b, neg), before_neg);
        assert!(b.tunings.is_empty());
        let last = s.messages.last().cloned().unwrap_or_default();
        assert!(last.contains("within rounding"), "{last}");
        assert!(last.contains("no bumps needed"), "{last}");
        assert!(last.contains("D+") && last.contains("D-"), "{last}");
        assert!(last.contains(&length(GROUP_TARGET, true)), "{last}");
        assert!(!s.session.dirty);
        assert_eq!(s.session.edits, edits);
        assert!(s.session.history().0.is_empty());
        let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
        assert!(t.start.is_none() && t.preview.borrow().is_none());

        let target = GROUP_TARGET - 5_000_000;
        s.tool = Tool::Tune(Box::new(Tune { amplitude: "0.6mm".into(), gap: "0.15mm".into(), ..Tune::new(Mode::Pair) }));
        assert!(s.tune_click(pt(6_000_000, 5_000_000), Click::Left, tol));
        {
            let Tool::Tune(t) = &mut s.tool else { panic!("the tuning tool is active") };
            let start = t.start.as_mut().expect("the click started tuning");
            start.target = target;
            *t.preview.borrow_mut() = None;
        }
        {
            let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
            let preview = s.tune_preview(t, at).expect("the overshot pair target has a preview");
            assert!(preview.paths.is_empty(), "{preview:?}");
            assert_eq!(preview.after, before_pos);
            assert_eq!(preview.partner, Some(before_neg));
            assert!(preview.error.is_none(), "{preview:?}");
        }
        assert!(s.tune_click(at, Click::Left, tol));
        let b = &s.session.project.boards[0];
        assert_eq!(coppercraft_drc::net_length(b, pos), before_pos);
        assert_eq!(coppercraft_drc::net_length(b, neg), before_neg);
        assert!(b.tunings.is_empty());
        let last = s.messages.last().cloned().unwrap_or_default();
        assert!(last.contains("longer than"), "{last}");
        assert!(!last.contains("within rounding"), "{last}");
        assert!(last.contains("no bumps needed"), "{last}");
        assert!(last.contains(&length(before_pos, true)), "{last}");
        assert!(last.contains(&length(target, true)), "{last}");
        assert!(!s.session.dirty);
        assert_eq!(s.session.edits, edits);
        assert!(s.session.history().0.is_empty());
        let Tool::Tune(t) = &s.tool else { panic!("the tuning tool is active") };
        assert!(t.start.is_none() && t.preview.borrow().is_none());
    }
}

#[cfg(test)]
#[path = "tune_preview_tests.rs"]
mod preview_tests;
