//! A focused, opt-in preview of `pcb.tuning.suggest` inside the PCB tuning tool: intra-pair skew
//! sites and inter-pair or single-net runs are drawn from the report JSON, Tab cycles the viable
//! runs, Enter applies the selected suggestion, Esc dismisses the preview and the read-only report
//! never changes the board. The selected suggestion is exposed for the Enter and Fix All workers.

use super::Shell;
use super::jobs::{Job, Worker};
use super::tune_suggest_hand::{self as hand, Target};
use super::prop_rows;
use super::tools::Tool;
pub(super) use super::tune_suggest_report::{ReportMode, at_text, mm};
pub(crate) use super::tune_suggest_report::{SuggestionKind, TuneSuggestion};
use crate::view::{self, on_board};
use coppercraft_engine::Sel;
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point, mil, pt};
use coppercraft_model::pcb::{Board, NetId};
use egui::{Align2, Color32, FontId, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::cell::RefCell;
use std::time::{Duration, Instant};

const OK: Color32 = Color32::from_rgb(0x3C, 0xD0, 0x60);
const SHORT: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x30);
const MEANDER: Color32 = Color32::from_rgb(0xF0, 0xF0, 0xF0);
const GUIDE: Color32 = Color32::from_rgb(0x80, 0xC8, 0xFF);
/// How long the board must be still after an edit before it is looked at again.
const STILL: Duration = Duration::from_millis(300);

/// What `pcb.tuning.suggest` said.
type Answer = Result<Value, String>;

/// What a search brings back: the board's targets, the one it was for, and the report on it.
struct Found {
    targets: Vec<Target>,
    at: Option<String>,
    got: Answer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    edits: u64,
    generation: u64,
    replacement: u64,
    board: usize,
    board_id: u64,
    mode: ReportMode,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct PatternPreview {
    paths: Vec<(Vec<Point>, Coord)>,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PatternParams {
    style: coppercraft_route::Style,
    corners: coppercraft_route::Corners,
    amplitude: Option<Coord>,
    spacing: Option<Coord>,
}

#[derive(Clone, PartialEq)]
struct PreviewKey {
    revision: Key,
    selected: usize,
    kind: SuggestionKind,
    net: NetId,
    partner: Option<NetId>,
    track: Option<u64>,
    range: Option<(Point, Point)>,
    target: Option<Coord>,
    params: PatternParams,
}

/// What the tuning tool knows about the suggestion preview. Nothing here changes the design.
#[derive(Default)]
pub(super) struct State {
    show: bool,
    key: Option<Key>,
    /// The board as `key` names it has not been looked at yet.
    wanted: bool,
    /// Since when the board has been still; none for a look the user asked for, which starts at once.
    still_since: Option<Instant>,
    select_first: bool,
    /// The search for `key`, on its own thread and a copy of the board: nothing waits for it.
    looking: Option<Job<Found>>,
    /// A search that was told to stop and has not yet. The next waits for it, so they never pile up.
    stopping: Option<Job<Found>>,
    /// What can be asked about on the board of `key`, and what each one asked about said. An edit drops both.
    targets: Vec<Target>,
    kept: Vec<(String, Answer)>,
    /// The one on show, or being looked at.
    at: Option<String>,
    /// The one to look at next; none takes the one in hand.
    asked: Option<String>,
    /// The nets selected or under the pointer when they were last followed.
    followed: Vec<NetId>,
    /// The selected ones among them: a new selection moves on even from a pick.
    picked: Vec<NetId>,
    suggestions: Vec<TuneSuggestion>,
    viable: Vec<usize>,
    selected: Option<usize>,
    dismissed: bool,
    error: Option<String>,
    preview: RefCell<Option<(PreviewKey, PatternPreview)>>,
}

impl Shell {
    fn tune_suggest_context(&self) -> Option<(usize, ReportMode)> {
        let board = self.board_index()?;
        let Tool::Tune(t) = &self.tool else { return None };
        Some((board, ReportMode::of(t.mode)))
    }

    fn tune_suggest_key_for(&self, board: usize, mode: ReportMode) -> Option<Key> {
        let b = self.session.project.boards.get(board)?;
        Some(Key {
            edits: self.session.edits,
            generation: self.session.project_generation(),
            replacement: self.session.project_replacement(),
            board,
            board_id: b.id.0,
            mode,
        })
    }

    fn tune_suggest_current_key(&self) -> Option<Key> {
        let (board, mode) = self.tune_suggest_context()?;
        self.tune_suggest_key_for(board, mode)
    }

    /// Drop what is shown and tell a running search to stop.
    fn tune_suggest_clear(&mut self) {
        let old = std::mem::take(&mut self.tune_suggest);
        let stopping = old.looking.inspect(Job::cancel).or(old.stopping);
        self.tune_suggest = State { show: old.show, stopping, ..Default::default() };
    }

    /// Forget the old answer and look again at the board as it is: `now` when the user asked,
    /// else once it has been still for a moment.
    fn tune_suggest_reload(&mut self, select_first: bool, now: bool) {
        self.tune_suggest_clear();
        let Some(key) = self.tune_suggest_current_key() else { return };
        self.tune_suggest.key = Some(key);
        self.tune_suggest.wanted = true;
        self.tune_suggest.select_first = select_first;
        self.tune_suggest.still_since = (!now).then(Instant::now);
        if now {
            self.tune_suggest_frame();
            self.tune_suggest_wait();
        }
    }

    fn tune_suggest_sync(&mut self) {
        if !self.tune_suggest.show {
            return;
        }
        let Some(key) = self.tune_suggest_current_key() else {
            self.tune_suggest_clear();
            return;
        };
        if self.tune_suggest.key != Some(key) {
            self.tune_suggest_reload(false, false);
        }
    }

    /// Each frame: take a finished answer, and start the search that is due.
    pub(super) fn tune_suggest_frame(&mut self) {
        if self.tune_suggest.stopping.as_mut().is_some_and(|j| j.poll_done().is_some()) {
            self.tune_suggest.stopping = None;
        }
        self.tune_suggest_sync();
        if let Some(got) = self.tune_suggest.looking.as_mut().and_then(Job::poll_done) {
            self.tune_suggest.looking = None;
            match got {
                Ok(found) => {
                    if let Some(at) = &found.at {
                        self.tune_suggest.kept.push((at.clone(), found.got.clone()));
                    }
                    self.tune_suggest.targets = found.targets;
                    self.tune_suggest.at = found.at;
                    self.tune_suggest_answer(found.got);
                }
                Err(e) => self.tune_suggest_answer(Err(e)),
            }
        }
        self.tune_suggest_follow();
        self.tune_suggest_start();
    }

    fn tune_suggest_start(&mut self) {
        let Some(key) = self.tune_suggest.key.filter(|_| self.tune_suggest.wanted) else { return };
        let ctx = self.jobs.ctx().clone();
        if let Some(since) = self.tune_suggest.still_since {
            // Never in the middle of a drag.
            if self.drag.is_some() || ctx.input(|i| i.pointer.any_down()) {
                self.tune_suggest.still_since = Some(Instant::now());
                return;
            }
            let left = STILL.saturating_sub(since.elapsed());
            if !left.is_zero() {
                ctx.request_repaint_after(left);
                return;
            }
        }
        if self.job_running() || self.tune_suggest.stopping.is_some() {
            return;
        }
        let (picked, in_hand) = self.tune_suggest_in_hand();
        let centre = self.docs.get(self.active).map_or_else(Point::default, |d| pt(mil(f64::from(d.centre.x)), mil(f64::from(d.centre.y))));
        let asked = self.tune_suggest.asked.take();
        self.tune_suggest.at = asked.clone();
        self.tune_suggest.followed.clone_from(&in_hand);
        self.tune_suggest.picked = picked;
        // Worked out once for a state of the board: an edit drops them with the answers.
        let known = self.tune_suggest.targets.clone();
        let mut copy = self.session.clone();
        let work = move |worker: &Worker<Found>| {
            worker.watch(|| {
                let targets = if known.is_empty() { copy.project.boards.get(key.board).map(|b| hand::targets(b, key.mode, centre)).unwrap_or_default() } else { known };
                let at = asked.or_else(|| hand::held(&targets, &in_hand).or_else(|| targets.first()).map(|t| t.name.clone()));
                let mut params = json!({"board": key.board, "mode": key.mode.name()});
                if let Some(at) = &at {
                    params[if key.mode == ReportMode::Intra { "pair" } else { "rule" }] = json!(at);
                }
                // No matched-length rule: the report would work the limits out again only to say nothing.
                let got = if at.is_none() && key.mode == ReportMode::Inter { Ok(json!({"suggestions": []})) } else { copy.run("pcb.tuning.suggest", params).map_err(|e| e.to_string()) };
                Found { targets, at, got }
            })
        };
        self.tune_suggest.wanted = false;
        self.tune_suggest.looking = Some(Job::start("Suggest Tuning", &ctx, work));
    }

    fn tune_suggest_answer(&mut self, got: Answer) {
        let select_first = self.tune_suggest.select_first;
        self.tune_suggest_blank();
        match got {
            Ok(v) => {
                let list = v.get("suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
                let s = &mut self.tune_suggest;
                s.suggestions = list.iter().filter_map(TuneSuggestion::parse).collect();
                s.viable = s.suggestions.iter().enumerate().filter(|(_, s)| s.viable()).map(|(i, _)| i).collect();
                s.dismissed = !select_first;
                if select_first && !s.viable.is_empty() {
                    s.selected = Some(0);
                }
            }
            Err(e) => {
                self.tune_suggest.error = Some(e);
                self.tune_suggest.dismissed = !select_first;
            }
        }
    }

    /// Drop the report on show, not what is kept.
    fn tune_suggest_blank(&mut self) {
        let s = &mut self.tune_suggest;
        (s.suggestions, s.viable, s.selected, s.error) = Default::default();
        *s.preview.borrow_mut() = None;
    }

    /// The nets of what is selected on the board, and those with the net under the pointer after them.
    fn tune_suggest_in_hand(&self) -> (Vec<NetId>, Vec<NetId>) {
        let Some(board) = self.tune_suggest.key.map(|k| k.board) else { return Default::default() };
        let Some(b) = self.session.project.boards.get(board) else { return Default::default() };
        let mut nets = Vec::new();
        // A few picked things name a pair; a box over half the board does not.
        let picked: Vec<Id> = self.session.selection.iter().take(9).filter_map(|s| if let Sel::Board { board: k, id } = *s { (k == board).then_some(Id(id)) } else { None }).collect();
        if !picked.is_empty() && picked.len() < 9 {
            nets.extend(b.items.iter().filter(|i| picked.contains(&i.id)).filter_map(|i| i.net));
        }
        let selected = nets.clone();
        nets.extend(self.hover_net.as_deref().and_then(|n| b.net(n)));
        (selected, nets)
    }

    /// Show another target when what is in hand moves to one. A suggestion that is picked, or one
    /// Tab is still looking for, stays under the pointer's moves: a new selection, Esc or Tab leaves it.
    fn tune_suggest_follow(&mut self) {
        if self.tune_suggest.targets.is_empty() {
            return;
        }
        let (picked, in_hand) = self.tune_suggest_in_hand();
        if in_hand.is_empty() || in_hand == self.tune_suggest.followed {
            return;
        }
        let s = &mut self.tune_suggest;
        let held = s.selected.is_some() || (s.select_first && !s.dismissed);
        let new_pick = !picked.is_empty() && picked != s.picked;
        s.followed.clone_from(&in_hand);
        s.picked.clone_from(&picked);
        if held && !new_pick {
            return;
        }
        let to = hand::held(&s.targets, if held { &picked } else { &in_hand }).map(|t| t.name.clone());
        if let Some(to) = to.filter(|to| Some(to) != s.at.as_ref()) {
            self.tune_suggest_go(to, false);
        }
    }

    /// Show `to`: what is kept about it, else look, at once when the user asked for it with Tab.
    fn tune_suggest_go(&mut self, to: String, asked: bool) {
        self.tune_suggest.select_first = asked;
        let old = self.tune_suggest.looking.take().inspect(Job::cancel);
        self.tune_suggest.stopping = old.or_else(|| self.tune_suggest.stopping.take());
        self.tune_suggest.at = Some(to.clone());
        if let Some(got) = self.tune_suggest.kept.iter().find(|k| k.0 == to).map(|k| k.1.clone()) {
            (self.tune_suggest.wanted, self.tune_suggest.asked) = (false, None);
            self.tune_suggest_answer(got);
            return;
        }
        self.tune_suggest_blank();
        self.tune_suggest.asked = Some(to);
        self.tune_suggest.wanted = true;
        self.tune_suggest.still_since = (!asked).then(Instant::now);
    }

    /// Tests look at the answer straight away, as they do for a task that holds the window.
    fn tune_suggest_wait(&mut self) {
        #[cfg(test)]
        while self.jobs.waits() && !self.job_running() && (self.tune_suggest.wanted || self.tune_suggest.looking.is_some()) {
            std::thread::sleep(Duration::from_millis(1));
            self.tune_suggest_frame();
        }
    }

    /// The line Properties shows while a search runs, with the pair or net it is at.
    fn tune_suggest_looking(&self) -> Option<String> {
        let s = &self.tune_suggest;
        if !s.wanted && s.looking.is_none() {
            return None;
        }
        let step = s.looking.as_ref().map(|j| j.progress().step).unwrap_or_default();
        Some(match step.split_once(" for ") {
            Some((_, at)) => format!("Looking at {at}..."),
            None => "Looking for length tuning suggestions...".into(),
        })
    }

    /// Turn the opt-in suggestion preview on or off from Properties.
    pub(super) fn tune_suggest_opt_in(&mut self, on: bool) {
        if on {
            self.tune_suggest.show = true;
            self.tune_suggest_reload(true, true);
        } else {
            self.tune_suggest.show = false;
            self.tune_suggest_clear();
        }
    }

    /// Whether Tab belongs to the suggestion preview rather than pausing the tool.
    pub(super) fn tune_suggest_takes_tab(&self) -> bool {
        matches!(&self.tool, Tool::Tune(t) if t.start.is_none() && t.edit.is_none()) && self.tune_suggest.show
    }

    /// Consume Tab for the suggestion preview when it is opted in. True when it did.
    pub(super) fn tune_suggest_tab(&mut self, ctx: &egui::Context) -> bool {
        if !self.tune_suggest_takes_tab() || ctx.egui_wants_keyboard_input() {
            return false;
        }
        // `pcb_tab_events` marks a Tab that is the board's, so it moves no keyboard focus.
        if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Tab)) {
            return false;
        }
        self.tune_suggest_cycle();
        true
    }

    /// Keys the suggestion preview owns: Tab cycles viable runs, Enter applies the selected
    /// suggestion, Esc dismisses the preview.
    pub(super) fn tune_suggest_key(&mut self, key: &str) -> bool {
        let key = key.trim().to_ascii_uppercase();
        match key.as_str() {
            "TAB" => {
                if self.tune_suggest_takes_tab() {
                    self.tune_suggest_cycle();
                    true
                } else {
                    false
                }
            }
            "ENTER" => self.tune_suggest_apply_selected(),
            "ESC" | "ESCAPE" => self.tune_suggest_dismiss(),
            _ => false,
        }
    }

    /// The selected viable suggestion's full identity for `pcb.tuning.apply`: intra suggestions
    /// use their pair and skew site, while inter pair and single-net suggestions carry the report
    /// fields so the command revalidates them against fresh suggestions.
    fn tune_suggest_selected_identity(&self) -> Option<(String, Value)> {
        let (board, mode) = self.tune_suggest_context()?;
        let s = self.selected_tuning_suggestion()?;
        if mode == ReportMode::Intra {
            if s.kind != SuggestionKind::Intra {
                return None;
            }
            let (track, range, amount, position) = (s.track?, s.range?, s.amount?, s.position?);
            let pair = s.pair.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| s.net.clone());
            let params = json!({
                "board": board,
                "mode": "intra",
                "pair": pair.as_str(),
                "net_id": s.net_id.0,
                "track": track,
                "range": [[range.0.x, range.0.y], [range.1.x, range.1.y]],
                "amount": amount,
                "position": [position.x, position.y],
            });
            return Some((format!("pair {pair}"), params));
        }
        if s.kind == SuggestionKind::Intra {
            return None;
        }
        let kind = match s.kind {
            SuggestionKind::Pair => "pair",
            SuggestionKind::Net => "net",
            SuggestionKind::Intra => return None,
        };
        let pair = s.pair.as_deref();
        let label = match kind {
            "pair" => format!("pair {}", pair.unwrap_or("?")),
            _ => format!("net {}", s.net),
        };
        let suggestion = json!({
            "rule": s.rule,
            "kind": kind,
            "pair": pair,
            "net": s.net,
            "net_id": s.net_id.0,
            "partner": s.partner,
            "partner_id": s.partner_id.map(|id| id.0),
            "target": s.target,
            "amount": s.amount,
            "track": s.track,
            "layer": s.layer,
            "range": s.range.map(|(a, b)| json!([[a.x, a.y], [b.x, b.y]])),
            "room": s.room,
            "distance": s.distance,
            "reason": s.reason,
        });
        Some((label, json!({"board": board, "mode": "inter", "suggestion": suggestion})))
    }

    /// The pair the preview's Fix All works on: the selected viable intra suggestion's pair,
    /// else the first reported intra suggestion's pair.
    fn tune_suggest_current_pair(&self) -> Option<String> {
        let (_, mode) = self.tune_suggest_context()?;
        if mode != ReportMode::Intra {
            return None;
        }
        if let Tool::Tune(t) = &self.tool
            && (t.start.is_some() || t.edit.is_some())
        {
            return None;
        }
        let key = self.tune_suggest_current_key()?;
        if self.tune_suggest.key != Some(key) {
            return None;
        }
        let s = self.selected_tuning_suggestion().or_else(|| self.tune_suggest.suggestions.first().filter(|s| s.kind == SuggestionKind::Intra).cloned())?;
        (s.kind == SuggestionKind::Intra).then(|| s.pair.clone().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| s.net.clone()))
    }

    /// The MatchedLengths group rule the preview's Fix All works on in inter mode: the selected
    /// viable suggestion's rule, else the first reported inter suggestion's rule.
    fn tune_suggest_current_group(&self) -> Option<String> {
        let (_, mode) = self.tune_suggest_context()?;
        if mode != ReportMode::Inter {
            return None;
        }
        if let Tool::Tune(t) = &self.tool
            && (t.start.is_some() || t.edit.is_some())
        {
            return None;
        }
        let key = self.tune_suggest_current_key()?;
        if self.tune_suggest.key != Some(key) {
            return None;
        }
        let s = self
            .selected_tuning_suggestion()
            .or_else(|| self.tune_suggest.suggestions.iter().find(|s| s.viable() && s.kind != SuggestionKind::Intra).cloned())
            .or_else(|| self.tune_suggest.suggestions.iter().find(|s| s.kind != SuggestionKind::Intra).cloned())?;
        (s.kind != SuggestionKind::Intra).then(|| s.rule.clone().filter(|r| !r.trim().is_empty())).flatten()
    }

    fn tune_suggest_after_apply(&mut self) {
        if self.tune_suggest.show {
            self.tune_suggest_reload(false, false);
        } else {
            self.tune_suggest_clear();
        }
    }

    fn tune_suggest_apply_selected(&mut self) -> bool {
        let Some((label, params)) = self.tune_suggest_selected_identity() else { return false };
        self.engine_job("pcb.tuning.apply", params, move |shell, v| {
            let Some(v) = v else { return };
            let n = v["patterns"].as_array().map_or(0, Vec::len);
            let rule = v["rule"].as_str().map(|r| format!(" in group {r}")).unwrap_or_default();
            tune_suggest_say(shell, format!("Tuning: applied the suggestion for {label}{rule} ({n} pattern{})", if n == 1 { "" } else { "s" }));
            shell.tune_suggest_after_apply();
        });
        true
    }

    fn tune_suggest_fix_all(&mut self) -> bool {
        let Some((board, mode)) = self.tune_suggest_context() else { return false };
        if mode == ReportMode::Inter {
            let Some(group) = self.tune_suggest_current_group() else { return false };
            return self.tune_suggest_fix_all_group(board, &group);
        }
        let Some(pair) = self.tune_suggest_current_pair() else { return false };
        let params = json!({"board": board, "mode": "intra", "pair": pair.as_str(), "all": true});
        self.engine_job("pcb.tuning.apply", params, move |shell, v| {
            let Some(v) = v else { return };
            let n = v["applied"].as_array().map_or(0, Vec::len);
            tune_suggest_say(shell, format!("Tuning: fixed pair {pair} ({n} pattern{})", if n == 1 { "" } else { "s" }));
            shell.tune_suggest_after_apply();
        });
        true
    }

    /// Fix All in inter mode: `pcb.tuning.apply` applies fresh viable suggestions for the group
    /// one by one, recomputing the report after each edit, as one undo step. Any refusal rolls the
    /// whole group back through `Session::run` so a failed Fix All changes nothing.
    fn tune_suggest_fix_all_group(&mut self, board: usize, group: &str) -> bool {
        let group = group.to_string();
        let params = json!({"board": board, "mode": "inter", "group": group.as_str(), "all": true});
        self.engine_job("pcb.tuning.apply", params, move |shell, v| {
            let Some(v) = v else { return };
            let applied = v["applied"].as_array().map_or(0, Vec::len);
            let patterns = v["patterns"].as_array().map_or(0, Vec::len);
            if applied == 0 {
                tune_suggest_say(shell, format!("Tuning: group {group} already matches; nothing to apply"));
            } else {
                tune_suggest_say(
                    shell,
                    format!(
                        "Tuning: fixed group {group} ({applied} suggestion{}, {patterns} pattern{})",
                        if applied == 1 { "" } else { "s" },
                        if patterns == 1 { "" } else { "s" }
                    ),
                );
                shell.tune_suggest_after_apply();
            }
        });
        true
    }

    fn tune_suggest_cycle(&mut self) {
        self.tune_suggest_sync();
        // Asking for a suggestion does not wait for the board to have been still.
        self.tune_suggest.still_since = None;
        self.tune_suggest_frame();
        self.tune_suggest_wait();
        if !self.tune_suggest.show || self.tune_suggest.wanted || self.tune_suggest.looking.is_some() {
            return;
        }
        let len = self.tune_suggest.viable.len();
        // Past the last run of this pair or group, Tab takes the next one.
        if self.tune_suggest.selected.is_none_or(|i| i + 1 >= len) && (len == 0 || self.tune_suggest.selected.is_some()) {
            if let Some(next) = hand::after(&self.tune_suggest.targets, self.tune_suggest.at.as_deref()).map(|t| t.name.clone()) {
                self.tune_suggest.dismissed = false;
                self.tune_suggest_go(next, true);
                self.tune_suggest_frame();
                self.tune_suggest_wait();
                return;
            }
        }
        if len == 0 {
            self.tune_suggest.selected = None;
            self.tune_suggest.dismissed = false;
            *self.tune_suggest.preview.borrow_mut() = None;
            if let Some(e) = &self.tune_suggest.error {
                self.messages.push(format!("Suggestions: {e}"));
            } else if let Some(r) = self.tune_suggest.suggestions.iter().find_map(|s| s.reason.as_deref()) {
                self.messages.push(format!("No room for a tuning suggestion: {r}"));
            } else {
                self.messages.push("No length tuning suggestions on this board".into());
            }
            return;
        }
        let next = match self.tune_suggest.selected {
            None => 0,
            Some(i) => (i + 1) % len,
        };
        self.tune_suggest.selected = Some(next);
        self.tune_suggest.dismissed = false;
        *self.tune_suggest.preview.borrow_mut() = None;
        if let Some(s) = self.tune_suggest.viable.get(next).and_then(|&i| self.tune_suggest.suggestions.get(i)) {
            self.messages.push(format!("Suggestion {} of {}: {}", next + 1, len, s.brief()));
        }
    }

    /// Esc dismisses the preview before the tool itself. True when it dismissed it.
    pub(super) fn tune_suggest_dismiss(&mut self) -> bool {
        if !self.tune_suggest_takes_tab() || self.tune_suggest.dismissed {
            return false;
        }
        let asked = self.tune_suggest.select_first && (self.tune_suggest.wanted || self.tune_suggest.looking.is_some());
        if !asked && self.tune_suggest.selected.is_none() && self.tune_suggest.suggestions.is_empty() && self.tune_suggest.error.is_none() {
            return false;
        }
        self.tune_suggest.select_first = false;
        self.tune_suggest.dismissed = true;
        self.tune_suggest.selected = None;
        *self.tune_suggest.preview.borrow_mut() = None;
        true
    }

    /// The selected viable suggestion, or None when the preview is off, dismissed, stale after a
    /// project edit, or the tuning tool is not waiting for its first click. The Enter and Fix All
    /// workers read this instead of reaching into the preview state.
    pub(crate) fn selected_tuning_suggestion(&self) -> Option<TuneSuggestion> {
        if !self.tune_suggest.show || self.tune_suggest.dismissed {
            return None;
        }
        if let Tool::Tune(t) = &self.tool
            && (t.start.is_some() || t.edit.is_some())
        {
            return None;
        }
        let key = self.tune_suggest_current_key()?;
        if self.tune_suggest.key != Some(key) {
            return None;
        }
        let i = self.tune_suggest.selected?;
        let &index = self.tune_suggest.viable.get(i)?;
        let s = self.tune_suggest.suggestions.get(index)?;
        s.viable().then(|| s.clone())
    }

    /// The opt-in preview switch and report list in the tuning tool's Properties.
    pub(super) fn tune_suggest_properties(&mut self, ui: &mut egui::Ui) {
        if !matches!(self.tool, Tool::Tune(_)) {
            return;
        }
        self.tune_suggest_sync();
        let show = self.tune_suggest.show;
        let looking = self.tune_suggest_looking();
        let error = self.tune_suggest.error.clone();
        let suggestions = self.tune_suggest.suggestions.clone();
        let selected = self.tune_suggest.selected.and_then(|i| self.tune_suggest.viable.get(i).copied());
        let viable = suggestions.iter().filter(|s| s.viable()).count();
        let current_pair = self.tune_suggest_current_pair();
        let current_group = self.tune_suggest_current_group();
        let more = hand::after(&self.tune_suggest.targets, self.tune_suggest.at.as_deref()).is_some();
        let next = match (more, self.tune_suggest.key.map(|k| k.mode)) {
            (false, _) => "",
            (true, Some(ReportMode::Inter)) => " Tab: next group.",
            (true, _) => " Tab: next pair.",
        };
        let mut toggled = None;
        let mut fix_all = false;
        prop_rows::section(ui, |ui| {
            prop_rows::heading(ui, "Suggestions");
            toggled = prop_rows::toggle(ui, "Preview suggestions", "Show pcb.tuning.suggest runs and skew sites before committing. Nothing on the board changes. Tab cycles viable runs; Enter applies the selected suggestion; Esc dismisses.", show);
            if !show {
                prop_rows::note(ui, "Off until you turn it on.");
                return;
            }
            if let Some(e) = &error {
                prop_rows::note(ui, &format!("Suggestions: {e}{next}"));
                return;
            }
            if let Some(line) = &looking {
                prop_rows::note(ui, line);
                return;
            }
            if suggestions.is_empty() {
                prop_rows::note(ui, "No length tuning suggestions for this board.");
                return;
            }
            prop_rows::note(ui, &format!("{viable} viable of {}. Tab cycles viable runs; Esc dismisses.", suggestions.len()));
            if let Some(pair) = &current_pair {
                fix_all = prop_rows::button(ui, "Fix All", 13.0).on_hover_text(format!("Apply every intra-pair suggestion for pair {pair} as one undo step")).clicked();
            } else if let Some(group) = &current_group {
                fix_all = prop_rows::button(ui, "Fix All", 13.0).on_hover_text(format!("Apply every suggestion for group {group} as one undo step")).clicked();
            }
            let ink = Tokens::get().text;
            for (i, s) in suggestions.iter().enumerate() {
                let picked = selected == Some(i);
                let (tag, col) = if picked {
                    ("Selected".to_string(), OK)
                } else if s.viable() {
                    ((i + 1).to_string(), ink)
                } else {
                    ("No room".to_string(), SHORT)
                };
                prop_rows::say(ui, &tag, "", &s.row_text(), col);
                if let Some(r) = &s.reason {
                    prop_rows::note(ui, r);
                } else if let Some(r) = &s.no_room_reason {
                    prop_rows::note(ui, &format!("Nearer run: {r}"));
                }
            }
        });
        if let Some(on) = toggled {
            self.tune_suggest_opt_in(on);
        }
        if fix_all {
            self.tune_suggest_fix_all();
        }
    }

    fn tune_suggest_layer_color(&self, name: &str) -> Color32 {
        self.layers.iter().find(|l| l.name == name).map_or(GUIDE, |l| l.color)
    }

    /// Draw the selected suggestion's site and proposed pattern, before any click commits it.
    pub(super) fn tune_suggest_draw(&self, p: &egui::Painter, xf: &view::Xf, at: Point) {
        if !self.tune_suggest.show || self.tune_suggest.dismissed {
            return;
        }
        let Tool::Tune(t) = &self.tool else { return };
        if t.start.is_some() || t.edit.is_some() {
            return;
        }
        let Some(key) = self.tune_suggest_current_key() else { return };
        if self.tune_suggest.key != Some(key) {
            return;
        }
        let Some(board) = self.board_index() else { return };
        let Some(b) = self.session.project.boards.get(board) else { return };
        let selected = self.tune_suggest.selected.and_then(|vi| {
            let &index = self.tune_suggest.viable.get(vi)?;
            Some((vi, index, self.tune_suggest.suggestions.get(index)?))
        });
        for (i, s) in self.tune_suggest.suggestions.iter().enumerate() {
            if let Some(pos) = s.position {
                let picked = selected.as_ref().is_some_and(|(_, index, _)| *index == i);
                let col = if picked {
                    SHORT
                } else if s.viable() {
                    GUIDE.gamma_multiply(0.65)
                } else {
                    SHORT.gamma_multiply(0.65)
                };
                let c = xf.p(pos);
                p.circle_stroke(c, if picked { 5.0 } else { 3.0 }, Stroke::new(if picked { 1.5 } else { 1.0 }, on_board(col)));
                if picked {
                    p.line_segment([c - vec2(4.0, 0.0), c + vec2(4.0, 0.0)], Stroke::new(1.0, on_board(col)));
                    p.line_segment([c - vec2(0.0, 4.0), c + vec2(0.0, 4.0)], Stroke::new(1.0, on_board(col)));
                }
            }
        }
        let Some((vi, _, s)) = selected else {
            if self.tune_suggest.viable.is_empty()
                && let Some(s) = self.tune_suggest.suggestions.iter().find(|s| s.reason.is_some())
            {
                let anchor = s.anchor().unwrap_or(at);
                let text = format!("{}\nNo room: {}", s.title(), s.reason.as_deref().unwrap_or("no room"));
                hud(p, xf.p(anchor) + vec2(16.0, 14.0), &text, SHORT, None);
            }
            return;
        };
        if let Some((a, e)) = s.range {
            let col = s.layer.as_deref().map(|n| self.tune_suggest_layer_color(n)).unwrap_or(GUIDE);
            p.line_segment([xf.p(a), xf.p(e)], Stroke::new(3.0, on_board(col.gamma_multiply(0.8))));
            for q in [a, e] {
                p.circle_stroke(xf.p(q), 3.0, Stroke::new(1.0, on_board(col)));
            }
        }
        // As `pcb.tuning.apply` passes them, so the preview is the copper that Apply places.
        let params = PatternParams::default();
        let preview_key = PreviewKey {
            revision: key,
            selected: vi,
            kind: s.kind,
            net: s.net_id,
            partner: s.partner_id,
            track: s.track,
            range: s.range,
            target: s.target,
            params,
        };
        let fresh = {
            let cache = self.tune_suggest.preview.borrow();
            match cache.as_ref() {
                Some((k, pv)) if *k == preview_key => Some(pv.clone()),
                _ => None,
            }
        };
        let pv = match fresh {
            Some(pv) => pv,
            None => {
                let pv = pattern_preview(b, s, params);
                *self.tune_suggest.preview.borrow_mut() = Some((preview_key, pv.clone()));
                pv
            }
        };
        for (path, width) in pv.paths.iter().filter(|(x, _)| x.len() > 1) {
            p.add(egui::Shape::line(path.iter().map(|q| xf.p(*q)).collect(), Stroke::new(xf.len(*width).max(1.5), on_board(MEANDER))));
        }
        let anchor = s.anchor().unwrap_or(at);
        let mut text = s.title();
        if let Some(a) = s.amount {
            text += &format!("\nAdd {} mm", mm(a));
        }
        if let Some(l) = &s.layer {
            text += &format!("\nLayer {l}");
        }
        if let Some(pos) = s.position {
            text += &format!("\nSite {}", at_text(pos));
        }
        if let Some((a, e)) = s.range {
            text += &format!("\nRun {} to {}", at_text(a), at_text(e));
        }
        text += &format!("\n{}", capitalize(&s.run_text()));
        if let Some(r) = s.room {
            text += &format!("\nRoom {} mm", mm(r));
        }
        if let Some(r) = &s.no_room_reason {
            text += &format!("\nNearer: {r}");
        }
        let total = self.tune_suggest.viable.len().max(1);
        text += &format!("\nSuggestion {} of {total} · Tab next · Enter apply · Esc dismiss", vi + 1);
        let col = if pv.error.is_some() { SHORT } else { MEANDER };
        hud(p, xf.p(anchor) + vec2(16.0, 14.0), &text, col, pv.error.as_deref());
    }
}

fn tune_suggest_say(shell: &mut Shell, text: String) {
    match shell.messages.items.last_mut() {
        Some(m) if m.source == "Apply Tuning Suggestion" => m.text = text,
        _ => shell.messages.push(text),
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn hud(p: &egui::Painter, at_px: egui::Pos2, text: &str, col: Color32, error: Option<&str>) {
    let galley = p.layout_no_wrap(text.to_string(), FontId::monospace(12.0), col);
    let rect = egui::Rect::from_min_size(at_px, galley.size() + vec2(10.0, 6.0));
    p.rect_filled(rect, 3.0, Color32::from_black_alpha(200));
    p.rect_stroke(rect, 3.0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
    p.galley(at_px + vec2(5.0, 3.0), galley, col);
    if let Some(e) = error {
        p.text(rect.left_bottom() + vec2(0.0, 4.0), Align2::LEFT_TOP, e, FontId::proportional(11.0), on_board(SHORT));
    }
}

/// The bumps the tuning code would draw for this suggestion, using exactly the options
/// `pcb.tuning.apply` passes for intra suggestions (and the tuning tool's pattern settings for
/// the other kinds). Nothing is applied to the board.
fn pattern_preview(b: &Board, s: &TuneSuggestion, params: PatternParams) -> PatternPreview {
    let (Some(track), Some((from, to)), Some(target)) = (s.track, s.range, s.target) else {
        return PatternPreview { error: Some("this suggestion has no legal run to preview".into()), ..Default::default() };
    };
    let along = coppercraft_route::Along { track: Id(track), from, to, side: None };
    let opts = coppercraft_route::TuneOptions {
        target,
        amplitude: params.amplitude,
        spacing: params.spacing,
        style: params.style,
        corners: params.corners,
        along: Some(along),
    };
    let tuned = match s.kind {
        SuggestionKind::Pair => match s.partner_id {
            Some(other) => coppercraft_route::tune_pair(b, s.net_id, other, &opts),
            None => Err("the pair suggestion has no partner net to preview".into()),
        },
        SuggestionKind::Intra => coppercraft_route::tune_fitted(b, s.net_id, &opts).map(|(t, _)| vec![t]),
        SuggestionKind::Net => coppercraft_route::tune_length(b, s.net_id, &opts).map(|t| vec![t]),
    };
    match tuned {
        Ok(list) => {
            let mut paths = vec![];
            for tuned in list {
                for (id, path) in tuned.replace {
                    let width = b.items.iter().find(|i| i.id == id).and_then(|i| if let coppercraft_model::pcb::Kind::Track { width, .. } = i.kind { Some(width) } else { None }).unwrap_or(coppercraft_model::geom::mm(0.2));
                    let points: Vec<Point> = path.iter().flat_map(|piece| piece.chords(1000)).collect();
                    if points.len() > 1 {
                        paths.push((points, width));
                    }
                }
            }
            if paths.is_empty() {
                PatternPreview { error: Some("no bumps fit this run with the current pattern settings".into()), ..Default::default() }
            } else {
                PatternPreview { paths, ..Default::default() }
            }
        }
        Err(e) => PatternPreview { error: Some(e), ..Default::default() },
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use super::super::DocKind;
    use super::super::focus::tests::Rig;
    use super::super::keys::Keys;
    use super::super::props::tests::frame_texts;
    use coppercraft_model::geom::{mm, pt};
    use coppercraft_model::pcb::{DiffPair, Item, Kind, Layer, Net, Rule, RuleKind};
    use coppercraft_model::rules::RuleValues;
    use coppercraft_model::rules::values::MatchedLengths;
    use egui::{Event, Key as UiKey, Modifiers};
    use serde_json::{Value, json};

    fn matched(name: &str, priority: i64, scope: &str, tolerance: &str, within_pair: bool) -> Rule {
        let values = MatchedLengths { within_pair: Some(within_pair), ..Default::default() };
        let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
        r.set_scope1(scope);
        r.set_values(&RuleValues::MatchedLengths(values));
        r.set("TOLERANCE", tolerance.to_string());
        r
    }

    fn shell(ctx: &egui::Context) -> Shell {
        let mut s = Shell::new(ctx, None);
        s.set_keymap(Keys::altium().base);
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board tab");
        s
    }

    fn line(s: &mut Shell, net: u32, a: Point, e: Point, width: Coord) -> u64 {
        let id = s.session.project.new_id();
        let b = &mut s.session.project.boards[0];
        b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind: Kind::Track { layer: Layer::Copper(0), a, b: e, width } }.into());
        id.0
    }

    fn fill_inter_board(s: &mut Shell) {
        {
            let b = &mut s.session.project.boards[0];
            b.nets = vec![Net { name: "SHORT1".into() }, Net { name: "SHORT2".into() }, Net { name: "LONG".into() }];
            b.pairs.clear();
            b.items.clear();
            b.rules.retain(|r| r.kind() != RuleKind::MatchedLengths);
            b.rules.push(matched("Bus", 10, "InNet('SHORT1') or InNet('SHORT2') or InNet('LONG')", "0.05mm", false));
        }
        let width = mm(0.2);
        line(s, 0, pt(0, 0), pt(mm(30.0), 0), width);
        line(s, 1, pt(0, mm(5.0)), pt(mm(28.0), mm(5.0)), width);
        line(s, 2, pt(0, mm(10.0)), pt(mm(32.0), mm(10.0)), width);
    }

    fn inter_shell(ctx: &egui::Context) -> Shell {
        let mut s = shell(ctx);
        fill_inter_board(&mut s);
        s
    }

    fn inter_pair_shell(ctx: &egui::Context) -> Shell {
        let mut s = shell(ctx);
        {
            let b = &mut s.session.project.boards[0];
            b.nets = vec![Net { name: "A_P".into() }, Net { name: "A_N".into() }, Net { name: "B_P".into() }, Net { name: "B_N".into() }];
            b.pairs = vec![
                DiffPair { name: "A".into(), positive: "A_P".into(), negative: "A_N".into() },
                DiffPair { name: "B".into(), positive: "B_P".into(), negative: "B_N".into() },
            ];
            b.items.clear();
            b.rules.retain(|r| r.kind() != RuleKind::MatchedLengths);
            b.rules.push(matched("Bus", 10, "InNet('A_P') or InNet('A_N') or InNet('B_P') or InNet('B_N')", "0.3mm", false));
        }
        let width = mm(0.254);
        let gap = 508_000;
        line(&mut s, 0, pt(0, mm(5.0)), pt(mm(20.0), mm(5.0)), width);
        line(&mut s, 1, pt(0, mm(5.0) + gap), pt(mm(20.0) - 150_000, mm(5.0) + gap), width);
        line(&mut s, 2, pt(0, mm(14.0)), pt(mm(22.0), mm(14.0)), width);
        line(&mut s, 3, pt(0, mm(14.0) + gap), pt(mm(22.0), mm(14.0) + gap), width);
        s
    }

    fn intra_shell_with(ctx: &egui::Context, width: Coord, gap: Coord) -> Shell {
        let mut s = shell(ctx);
        {
            let b = &mut s.session.project.boards[0];
            b.nets = vec![Net { name: "D+".into() }, Net { name: "D-".into() }];
            b.pairs = vec![DiffPair { name: "D".into(), positive: "D+".into(), negative: "D-".into() }];
            b.items.clear();
            b.rules.retain(|r| r.kind() != RuleKind::MatchedLengths);
            b.rules.push(matched("Pair skew", 10, "InDifferentialPair('D')", "0.05mm", true));
        }
        let (w, gap) = (width as f64, gap as f64);
        let d = (w + gap) / 2.0 + 2.0;
        let t = (22.5_f64).to_radians().tan();
        let s2 = d / 2.0_f64.sqrt();
        let i1 = pt(mm(6.0) - (d * t).round() as i64, mm(0.0) + d.round() as i64);
        let i2 = pt(mm(10.0) - s2.round() as i64, mm(4.0) + s2.round() as i64);
        let o1 = pt(mm(6.0) + (d * t).round() as i64, -(d.round() as i64));
        let o2 = pt(mm(10.0) + s2.round() as i64, mm(4.0) - s2.round() as i64);
        line(&mut s, 0, pt(0, d.round() as i64), i1, width);
        line(&mut s, 0, i1, i2, width);
        line(&mut s, 1, pt(0, -(d.round() as i64)), o1, width);
        line(&mut s, 1, o1, o2, width);
        s
    }

    fn intra_shell(ctx: &egui::Context) -> Shell {
        intra_shell_with(ctx, mm(0.254), mm(0.254))
    }

    fn intra_width_mismatch_shell(ctx: &egui::Context) -> Shell {
        let mut s = intra_shell_with(ctx, mm(0.25), mm(0.254));
        s.session
            .run("rules.set", json!({"board": 0, "name": "D+ max", "kind": "Length", "scope1": "InNet('D+')", "values": {"MAXLIMIT": "100mm"}}))
            .unwrap();
        s.session
            .run("rules.set", json!({"board": 0, "name": "D- max", "kind": "Length", "scope1": "InNet('D-')", "values": {"MAXLIMIT": "100mm"}}))
            .unwrap();
        s.session.undo();
        let first_id = s.session.project.boards[0].items.first().map(|i| i.id.0).unwrap();
        s.session.selection = vec![coppercraft_engine::Sel::Board { board: 0, id: first_id }];
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        s
    }

    fn press(ctx: &egui::Context, s: &mut Shell, key: UiKey) {
        let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let mut raw = egui::RawInput { events: vec![ev(true), ev(false)], ..Default::default() };
        s.pcb_tab_events(ctx, &mut raw.events);
        let mut out = ctx.run_ui(raw, |ui| {
            s.handle_keys(ui.ctx());
        });
        out.textures_delta.clear();
    }

    pub(in crate::shell) fn properties_frame(ctx: &egui::Context, s: &mut Shell, events: Vec<Event>) -> Vec<(String, egui::Rect)> {
        super::super::popout::fake::pass(ctx, events, |ui| s.properties(ui)).0
    }

    pub(in crate::shell) fn click_properties(ctx: &egui::Context, s: &mut Shell, text: &str) {
        properties_frame(ctx, s, vec![]);
        let seen = properties_frame(ctx, s, vec![]);
        let at = seen.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {seen:?}")).1.center();
        for events in super::super::popout::fake::click(at) {
            properties_frame(ctx, s, events);
        }
    }

    /// Click the last control with this text, when another row has the same word.
    pub(in crate::shell) fn click_properties_last(ctx: &egui::Context, s: &mut Shell, text: &str) {
        properties_frame(ctx, s, vec![]);
        let seen = properties_frame(ctx, s, vec![]);
        let at = seen.iter().rfind(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {seen:?}")).1.center();
        for events in super::super::popout::fake::click(at) {
            properties_frame(ctx, s, events);
        }
    }

    fn rendered_control(r: &mut Rig, label: &str) -> egui::Rect {
        let shown = frame_texts(r, vec![]);
        let found: Vec<_> = shown.iter().filter(|t| t.0 == label).map(|t| t.1).collect();
        assert_eq!(found.len(), 1, "one {label} control in the rendered window: {:?}", shown.iter().map(|t| &t.0).collect::<Vec<_>>());
        let rect = found[0];
        let screen = r.ctx.content_rect();
        let free = super::super::docking::uncovered().expect("the panels leave some of the drawing uncovered");
        assert!(screen.expand(1.0).contains_rect(rect), "{label} is visible at the normal window size: {rect:?} outside {screen:?}");
        assert!(rect.center().x > free.right() && rect.center().x < screen.right(), "{label} is in the right-hand Properties panel: {rect:?}, free canvas ends at {}", free.right());
        rect
    }

    fn click_rendered_at(r: &mut Rig, at: egui::Pos2) {
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame_texts(r, vec![Event::PointerMoved(at)]);
        frame_texts(r, vec![button(true)]);
        frame_texts(r, vec![button(false)]);
    }

    fn click_rendered(r: &mut Rig, label: &str) {
        let at = rendered_control(r, label).center();
        click_rendered_at(r, at);
        for _ in 0..2 {
            frame_texts(r, vec![]);
        }
    }

    fn wait_for_job(s: &mut Shell, ctx: &egui::Context, what: &str) {
        let start = std::time::Instant::now();
        while s.job_running() {
            assert!(start.elapsed().as_secs() < 60, "{what} never finished: {:?}", s.messages.last());
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| s.jobs_frame(ui.ctx()));
            out.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn inter_group_failure_shell(ctx: &egui::Context) -> Shell {
        let mut s = inter_shell(ctx);
        s.session
            .run("rules.set", json!({"board": 0, "name": "SHORT2 max", "kind": "Length", "scope1": "InNet('SHORT2')", "values": {"MAXLIMIT": "29mm"}}))
            .unwrap();
        s.session
            .run("rules.set", json!({"board": 0, "name": "Dummy", "kind": "Length", "scope1": "InNet('LONG')", "values": {"MAXLIMIT": "50mm"}}))
            .unwrap();
        s.session.undo();
        let first_id = s.session.project.boards[0].items.first().map(|i| i.id.0).unwrap();
        s.session.selection = vec![coppercraft_engine::Sel::Board { board: 0, id: first_id }];
        s.tune_tool("pcb.route.tune_length");
        s.tune_suggest_opt_in(true);
        s
    }

    #[test]
    fn tab_cycles_viable_suggestions_escape_dismisses_and_nothing_changes_the_board() {
        let ctx = egui::Context::default();
        let mut s = inter_shell(&ctx);
        let before = s.session.project.clone();
        let edits = s.session.edits;
        s.tune_tool("pcb.route.tune_length");
        assert!(s.selected_tuning_suggestion().is_none(), "the preview is opt-in");
        assert!(s.selected_tuning_suggestion().is_none(), "the preview is opt-in");
        s.tune_suggest_opt_in(true);
        assert_eq!(s.tune_suggest.viable.len(), 2, "{:?}", s.tune_suggest.suggestions);
        let first = s.selected_tuning_suggestion().expect("opt-in selects the first viable run");
        assert!(first.viable() && first.amount.is_some() && first.layer.is_some() && first.track.is_some() && first.range.is_some());
        assert!(first.distance.is_some(), "{first:?}");

        press(&ctx, &mut s, UiKey::Tab);
        let second = s.selected_tuning_suggestion().expect("Tab selects the next viable run");
        assert_ne!(second.track, first.track);
        assert!(!s.opts.paused, "Tab cycles suggestions instead of pausing the tool");

        press(&ctx, &mut s, UiKey::Tab);
        assert_eq!(s.selected_tuning_suggestion().map(|x| x.track), Some(first.track), "Tab wraps");
        assert_eq!(s.session.project, before, "the report and preview never change the design");
        assert_eq!(s.session.edits, edits);

        press(&ctx, &mut s, UiKey::Escape);
        assert!(s.selected_tuning_suggestion().is_none(), "Escape dismisses the preview");
        assert!(matches!(&s.tool, Tool::Tune(_)), "the first Escape keeps the tuning tool");
        assert!(s.tune_suggest.show, "the opt-in switch stays on");
        press(&ctx, &mut s, UiKey::Tab);
        assert_eq!(s.selected_tuning_suggestion().map(|x| x.track), Some(first.track), "Tab reopens the preview");
        assert_eq!(s.session.project, before);
        assert_eq!(s.session.edits, edits);
    }

    #[test]
    fn a_project_edit_invalidates_the_selected_suggestion() {
        let ctx = egui::Context::default();
        let mut s = inter_shell(&ctx);
        s.tune_tool("pcb.route.tune_length");
        s.tune_suggest_opt_in(true);
        let before = s.selected_tuning_suggestion().expect("a selected suggestion");
        assert_eq!(s.tune_suggest.viable.len(), 2);
        // Keep the new board edge clear of the tracks so the report still has viable runs.
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": ["-10mm", "-10mm"], "b": ["60mm", "30mm"]})).unwrap();
        assert!(s.selected_tuning_suggestion().is_none(), "an edit drops the stale selection before anything uses it");
        press(&ctx, &mut s, UiKey::Tab);
        let fresh = s.selected_tuning_suggestion().expect("Tab reloads the report from the edited board");
        assert_eq!(fresh.track, before.track, "the suggestion is recomputed, not the stale cached one");
        assert_eq!(s.tune_suggest.key.map(|k| k.edits), Some(s.session.edits), "the cache follows the edited revision");
        assert_eq!(s.tune_suggest.viable.len(), 2);
    }

    #[test]
    fn skew_tuning_reads_the_intra_report_and_previews_the_proposed_pattern() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        let selected = s.selected_tuning_suggestion().expect("an intra skew suggestion");
        assert_eq!(selected.kind, SuggestionKind::Intra);
        let site = selected.position.expect("the skew site position");
        assert!(selected.range.is_some() && selected.amount.is_some() && selected.layer.is_some());
        let params = PatternParams::default();
        let b = &s.session.project.boards[0];
        let pv = pattern_preview(b, &selected, params);
        assert!(pv.error.is_none(), "{:?}", pv.error);
        assert!(!pv.paths.is_empty(), "the proposed pattern is drawn before a click");
        assert!(pv.paths.iter().flat_map(|(pts, _)| pts.iter()).any(|q| (*q).distance(site) > 0.0), "the preview follows the suggested run");
    }

    #[test]
    fn enter_applies_the_selected_intra_suggestion_as_one_undo_step_and_drops_the_selection() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        let selected = s.selected_tuning_suggestion().expect("an intra skew suggestion");
        assert_eq!(selected.kind, SuggestionKind::Intra);
        let before = s.session.project.clone();
        let before_len = coppercraft_drc::net_length(&before.boards[0], selected.net_id);
        let (edits, undo) = (s.session.edits, s.session.undo.len());

        press(&ctx, &mut s, UiKey::Enter);

        assert_eq!(s.session.edits, edits + 1, "Enter applies through Session::run: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), undo + 1, "applying is one undo step: {:?}", s.messages.last());
        let b = &s.session.project.boards[0];
        assert_eq!(b.tunings.len(), 1, "Enter made an editable tuning pattern: {:?}", s.messages.last());
        let after_len = coppercraft_drc::net_length(b, selected.net_id);
        let target = selected.target.expect("an intra suggestion has a target");
        assert!(after_len > before_len, "the applied pattern adds length: {after_len} vs {before_len}: {:?}", s.messages.last());
        assert!((after_len - target).abs() <= mm(0.05), "the applied pattern reaches the suggestion target: {after_len} vs {target}: {:?}", s.messages.last());
        assert!(s.selected_tuning_suggestion().is_none(), "applying invalidates the selected suggestion: {:?}", s.messages.last());
        assert!(s.messages.last().is_some_and(|m| m.contains("applied the suggestion")), "{:?}", s.messages.last());
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo restores the board");
    }

    #[test]
    fn fix_all_applies_the_current_pair_as_one_undo_step_and_drops_the_selection() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        assert_eq!(s.tune_suggest_current_pair().as_deref(), Some("D"), "Fix All works on the current intra pair");
        let before = s.session.project.clone();
        let (edits, undo) = (s.session.edits, s.session.undo.len());

        assert!(s.tune_suggest_fix_all(), "Fix All runs for the current pair");

        assert_eq!(s.session.edits, edits + 1, "Fix All applies through Session::run");
        assert_eq!(s.session.undo.len(), undo + 1, "Fix All is one undo step");
        assert!(!s.session.project.boards[0].tunings.is_empty(), "Fix All made editable tuning patterns");
        assert!(s.selected_tuning_suggestion().is_none(), "Fix All invalidates the selected suggestion");
        assert!(s.messages.last().is_some_and(|m| m.contains("fixed pair D")), "{:?}", s.messages.last());
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo restores the board");
    }

    #[test]
    fn width_mismatch_refusal_preserves_project_and_history() {
        let ctx = egui::Context::default();
        let mut s = intra_width_mismatch_shell(&ctx);
        let selected = s.selected_tuning_suggestion().expect("an intra skew suggestion");
        assert!(
            coppercraft_drc::check(&s.session.project.boards[0]).iter().any(|v| v.kind == coppercraft_drc::Kind::DiffPair && v.message.contains("mm wide")),
            "the fixture's 0.250 mm tracks mismatch the pair rule's 0.254 mm width"
        );
        let before = s.session.project.clone();
        let edits = s.session.edits;
        let undo: Vec<_> = s.session.undo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let redo: Vec<_> = s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let selection = s.session.selection.clone();
        let dirty = s.session.dirty;
        assert!(!undo.is_empty(), "the test has undo history to keep");
        assert!(!redo.is_empty(), "the test has redo history to lose");
        assert!(!selection.is_empty(), "the test has a selection to keep");

        press(&ctx, &mut s, UiKey::Enter);
        assert!(s.messages.last().is_some_and(|m| m.contains("DRC") && m.contains("nothing was changed")), "{:?}", s.messages.last());
        assert_eq!(s.session.project, before, "a width mismatch refusal leaves the board unchanged");
        assert_eq!(s.session.edits, edits, "a width mismatch refusal adds no edit");
        assert_eq!(s.session.undo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), undo, "existing undo history unchanged");
        assert_eq!(s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), redo, "existing redo history unchanged");
        assert_eq!(s.session.selection, selection, "selection unchanged");
        assert_eq!(s.session.dirty, dirty, "dirty state unchanged");
        assert_eq!(s.selected_tuning_suggestion().as_ref(), Some(&selected), "the preview selection survives the refusal");

        assert!(s.tune_suggest_fix_all(), "Fix All runs for the current pair");
        assert!(s.messages.last().is_some_and(|m| m.contains("DRC") && m.contains("nothing was changed")), "{:?}", s.messages.last());
        assert_eq!(s.session.project, before, "a width mismatch refusal leaves the board unchanged");
        assert_eq!(s.session.edits, edits, "a width mismatch refusal adds no edit");
        assert_eq!(s.session.undo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), undo, "existing undo history unchanged");
        assert_eq!(s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), redo, "existing redo history unchanged");
        assert_eq!(s.session.selection, selection, "selection unchanged");
        assert_eq!(s.session.dirty, dirty, "dirty state unchanged");
        assert_eq!(s.selected_tuning_suggestion().as_ref(), Some(&selected), "the preview selection survives the refusal");
    }

    #[test]
    fn pair_tuning_example_controls_opt_in_tab_enter_and_one_undo() {
        let ctx = egui::Context::default();
        let mut s = shell(&ctx);
        let script: Value = serde_json::from_str(include_str!("../../../../examples/pair-tuning/design.json")).unwrap();
        let mut fresh = coppercraft_engine::session();
        fresh.run_script(&script).unwrap();
        s.replace_project_session(fresh);
        s.rebuild_docs();
        s.home.active = false;
        s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the example board tab");
        assert!(s.tune_tool("pcb.route.interactive_skew_tuning"));
        assert!(s.selected_tuning_suggestion().is_none(), "the preview is opt-in");
        s.tune_suggest_opt_in(true);
        let first = s.selected_tuning_suggestion().expect("an actionable pair suggestion on the example");
        assert!(first.viable(), "{first:?}");
        assert_eq!(first.kind, SuggestionKind::Intra);
        assert_eq!(first.pair.as_deref(), Some("A"));
        let before = s.session.project.clone();
        let (edits, undo) = (s.session.edits, s.session.undo.len());

        press(&ctx, &mut s, UiKey::Tab);
        assert!(s.selected_tuning_suggestion().is_some_and(|x| x.viable()), "Tab keeps a viable pair suggestion selected");
        assert!(s.messages.last().is_some_and(|m| m.contains("Suggestion ")), "{:?}", s.messages.last());
        assert!(!s.opts.paused, "Tab cycles suggestions instead of pausing the tuning tool");
        assert_eq!(s.session.project, before);
        assert_eq!(s.session.edits, edits);

        press(&ctx, &mut s, UiKey::Enter);

        assert_eq!(s.session.edits, edits + 1, "Enter applies through Session::run: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), undo + 1, "Enter applying is one undo step: {:?}", s.messages.last());
        assert!(!s.session.project.boards[0].tunings.is_empty(), "Enter made an editable pair pattern: {:?}", s.messages.last());
        assert!(s.messages.last().is_some_and(|m| m.contains("applied the suggestion") && m.contains("pair A")), "{:?}", s.messages.last());
        assert!(s.selected_tuning_suggestion().is_none(), "applying invalidates the selected suggestion");
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo restores the example board");
    }

    #[test]
    fn preview_suggestions_switch_in_rendered_properties_controls_the_preview_by_pointer() {
        let mut r = Rig::new(DocKind::Pcb);
        fill_inter_board(&mut r.s);
        assert!(r.s.tune_tool("pcb.route.tune_length"));
        for _ in 0..3 {
            frame_texts(&mut r, vec![]);
        }
        assert_eq!(r.s.dock_tab[1].as_deref(), Some("view.panel.properties"), "the tuning tool's Properties panel is in front");
        let before = r.s.session.project.clone();
        let edits = r.s.session.edits;
        assert!(r.s.selected_tuning_suggestion().is_none(), "the preview is opt-in");
        let off = rendered_control(&mut r, "Preview suggestions");
        assert!(!r.s.tune_suggest.show, "the switch starts off");

        click_rendered_at(&mut r, off.center());
        for _ in 0..2 {
            frame_texts(&mut r, vec![]);
        }
        assert!(r.s.tune_suggest.show, "clicking the rendered switch opts in");
        let selected = r.s.selected_tuning_suggestion().expect("opting in selects the first viable suggestion");
        assert!(selected.viable(), "{selected:?}");
        assert_eq!(r.s.tune_suggest.viable.len(), 2, "{:?}", r.s.tune_suggest.suggestions);
        let on = frame_texts(&mut r, vec![]);
        assert!(on.iter().any(|t| t.0.contains("viable of")), "the report is listed under the switch: {:?}", on.iter().map(|t| &t.0).filter(|t| t.contains("Suggestions") || t.contains("viable")).collect::<Vec<_>>());
        assert_eq!(r.s.session.project, before, "opening the preview changes nothing on the board");
        assert_eq!(r.s.session.edits, edits);

        click_rendered(&mut r, "Preview suggestions");
        assert!(!r.s.tune_suggest.show, "clicking the rendered switch again opts out");
        assert!(r.s.selected_tuning_suggestion().is_none(), "opting out clears the selection");
        assert_eq!(r.s.session.project, before);
        assert_eq!(r.s.session.edits, edits);
    }

    #[test]
    fn enter_applies_the_selected_inter_pair_and_group_fix_all_runs_through_session() {
        let ctx = egui::Context::default();
        let mut s = inter_pair_shell(&ctx);
        s.tune_tool("pcb.route.tune_length");
        s.tune_suggest_opt_in(true);
        let selected = s.selected_tuning_suggestion().expect("an inter pair suggestion");
        assert_eq!(selected.kind, SuggestionKind::Pair);
        assert_eq!(selected.pair.as_deref(), Some("A"));
        assert_eq!(s.tune_suggest_current_group().as_deref(), Some("Bus"), "Fix All works on the current inter group");
        let partner = selected.partner_id.expect("a pair suggestion names its partner");
        let before = s.session.project.clone();
        let before_len = coppercraft_drc::net_length(&before.boards[0], selected.net_id);
        let before_partner = coppercraft_drc::net_length(&before.boards[0], partner);
        let (edits, undo) = (s.session.edits, s.session.undo.len());

        press(&ctx, &mut s, UiKey::Enter);

        assert_eq!(s.session.edits, edits + 1, "Enter applies through Session::run: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), undo + 1, "applying is one undo step: {:?}", s.messages.last());
        assert_eq!(s.session.project.boards[0].tunings.len(), 1, "Enter made an editable pair pattern: {:?}", s.messages.last());
        let b = &s.session.project.boards[0];
        let after_len = coppercraft_drc::net_length(b, selected.net_id);
        let after_partner = coppercraft_drc::net_length(b, partner);
        assert!(after_len > before_len && after_partner > before_partner, "both pair lanes grow: {after_len}/{after_partner} vs {before_len}/{before_partner}");
        assert!(s.selected_tuning_suggestion().is_none(), "applying invalidates the selected suggestion");
        assert!(s.messages.last().is_some_and(|m| m.contains("applied the suggestion") && m.contains("pair A")), "{:?}", s.messages.last());
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo restores the board");

        s.tune_suggest_opt_in(true);
        assert_eq!(s.tune_suggest_current_group().as_deref(), Some("Bus"));
        let before_fix = s.session.project.clone();
        let (edits, undo) = (s.session.edits, s.session.undo.len());

        assert!(s.tune_suggest_fix_all(), "Fix All runs for the current group");

        assert_eq!(s.session.edits, edits + 1, "group Fix All applies through one Session::run");
        assert_eq!(s.session.undo.len(), undo + 1, "group Fix All is one undo step");
        assert!(!s.session.project.boards[0].tunings.is_empty(), "Fix All made editable tuning patterns");
        assert!(s.messages.last().is_some_and(|m| m.contains("fixed group Bus")), "{:?}", s.messages.last());
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before_fix, "one undo restores the board");
    }

    #[test]
    fn inter_group_fix_all_failure_after_success_keeps_redo_and_selection() {
        let ctx = egui::Context::default();
        let mut s = inter_group_failure_shell(&ctx);
        assert_eq!(s.tune_suggest_current_group().as_deref(), Some("Bus"));
        let before = s.session.project.clone();
        let edits = s.session.edits;
        let redo: Vec<_> = s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let selection = s.session.selection.clone();
        let dirty = s.session.dirty;
        assert!(!redo.is_empty(), "the test has redo history to lose");

        assert!(s.tune_suggest_fix_all(), "Fix All runs for the current group");

        assert!(s.messages.last().is_some_and(|m| m.contains("nothing was changed")), "{:?}", s.messages.last());
        assert_eq!(s.session.project, before, "the earlier applied suggestion is rolled back");
        assert_eq!(s.session.edits, edits);
        assert_eq!(s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), redo, "existing redo history unchanged");
        assert_eq!(s.session.selection, selection);
        assert_eq!(s.session.dirty, dirty);
    }

    #[test]
    fn inter_group_fix_all_failure_through_properties_keeps_undo_selection_dirty_and_redo() {
        let ctx = egui::Context::default();
        let mut s = inter_group_failure_shell(&ctx);
        assert_eq!(s.tune_suggest_current_group().as_deref(), Some("Bus"));
        let selected = s.selected_tuning_suggestion().expect("the preview has a selected suggestion");
        let before = s.session.project.clone();
        let edits = s.session.edits;
        let undo: Vec<_> = s.session.undo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let redo: Vec<_> = s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let selection = s.session.selection.clone();
        let dirty = s.session.dirty;
        assert!(!selection.is_empty(), "the test has a selection to keep");
        assert!(dirty, "the test has unsaved changes to keep");
        assert!(!redo.is_empty(), "the test has redo history to lose");

        click_properties(&ctx, &mut s, "Fix All");

        assert!(s.messages.last().is_some_and(|m| m.contains("nothing was changed")), "{:?}", s.messages.last());
        assert_eq!(s.session.project, before, "the failed group Fix All leaves the board unchanged");
        assert_eq!(s.session.edits, edits, "a failed Fix All adds no edit");
        assert_eq!(
            s.session.undo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(),
            undo,
            "existing undo history unchanged, with no extra undo step"
        );
        assert_eq!(
            s.session.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(),
            redo,
            "existing redo history unchanged"
        );
        assert_eq!(s.session.selection, selection, "selection unchanged");
        assert_eq!(s.session.dirty, dirty, "dirty state unchanged");
        assert_eq!(s.selected_tuning_suggestion(), Some(selected), "the preview selection survives the failed Fix All");
    }

    #[test]
    fn report_rows_show_the_nearer_or_fallback_run_distance_and_no_room_reason() {
        let plain = TuneSuggestion::parse(&json!({
            "kind": "intra", "pair": "D", "net": "D+", "net_id": 0, "partner": "D-", "partner_id": 1,
            "position": [100, 200], "layer": "Top Layer", "amount": 1000000, "target": 2100000,
            "track": 7, "range": [[100, 200], [900, 200]], "room": 3000000, "distance": 50000, "reason": null
        })).expect("parsed");
        assert!(plain.viable());
        assert!(plain.run_text().contains("nearer run") && plain.run_text().contains("0.050"));
        let fallback = TuneSuggestion::parse(&json!({
            "kind": "net", "rule": "Bus", "net": "S", "net_id": 2, "amount": 800000, "target": 2200000,
            "layer": "Top Layer", "track": 9, "range": [[0, 0], [1000000, 0]], "room": 2000000,
            "distance": 400000, "fallback_distance": 400000, "no_room": [{"reason": "no room on track 4"}], "reason": null
        })).expect("parsed");
        assert!(fallback.fallback);
        assert!(fallback.run_text().contains("fallback run") && fallback.run_text().contains("0.400"));
        assert_eq!(fallback.no_room_reason.as_deref(), Some("no room on track 4"));
        let blocked = TuneSuggestion::parse(&json!({
            "kind": "net", "rule": "Bus", "net": "SMALL", "net_id": 3, "amount": 19000000, "target": 20000000,
            "position": null, "layer": null, "track": null, "range": null, "room": null, "distance": null,
            "reason": "no room to match SMALL: no straight track run clear of joints to tune"
        })).expect("parsed");
        assert!(!blocked.viable());
        assert!(blocked.row_text().contains("no room"));
    }
    #[test]
    fn suggestions_load_without_holding_the_window_and_turning_them_off_stops_the_search() {
        let ctx = egui::Context::default();
        let mut s = inter_shell(&ctx);
        s.tune_tool("pcb.route.tune_length");
        let before = s.session.project.clone();
        let edits = s.session.edits;
        s.jobs.wait_not_at_all();
        s.tune_suggest_opt_in(true);
        assert!(!s.job_running(), "the window takes input while the search runs");
        assert!(s.tune_suggest.looking.is_some() && s.tune_suggest.suggestions.is_empty());
        assert!(s.tune_suggest_looking().is_some(), "Properties says it is looking");
        s.tune_suggest_opt_in(false);
        assert!(s.tune_suggest.looking.is_none() && s.tune_suggest_looking().is_none());
        frames(&mut s, &ctx, "the stopped search", |s| s.tune_suggest.stopping.is_some());
        assert!(s.tune_suggest.suggestions.is_empty(), "a stopped search says nothing");
        s.tune_suggest_opt_in(true);
        frames(&mut s, &ctx, "the suggestion report", |s| s.tune_suggest.wanted || s.tune_suggest.looking.is_some());
        assert_eq!(s.tune_suggest.viable.len(), 2, "{:?}", s.tune_suggest.suggestions);
        assert_eq!(s.session.project, before);
        assert_eq!(s.session.edits, edits);
    }

    fn frames(s: &mut Shell, ctx: &egui::Context, what: &str, busy: impl Fn(&Shell) -> bool) {
        let start = std::time::Instant::now();
        while busy(s) {
            assert!(start.elapsed().as_secs() < 60, "{what} never finished: {:?}", s.messages.last());
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| s.jobs_frame(ui.ctx()));
            out.textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn turning_it_off_and_on_again_never_stacks_searches() {
        let ctx = egui::Context::default();
        let mut s = inter_shell(&ctx);
        s.tune_tool("pcb.route.tune_length");
        s.jobs.wait_not_at_all();
        s.tune_suggest_opt_in(true);
        for _ in 0..20 {
            s.tune_suggest_opt_in(false);
            s.tune_suggest_opt_in(true);
            s.tune_suggest_frame();
            let state = &s.tune_suggest;
            assert!(!(state.looking.is_some() && state.stopping.is_some()), "a second search started before the first had stopped");
        }
        frames(&mut s, &ctx, "the last search", |s| s.tune_suggest.wanted || s.tune_suggest.looking.is_some() || s.tune_suggest.stopping.is_some());
        assert_eq!(s.tune_suggest.viable.len(), 2);
    }

    #[test]
    fn only_the_pair_in_hand_is_looked_at_tab_takes_the_next_and_answers_are_kept() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        let targets: Vec<String> = s.tune_suggest.targets.iter().map(|t| t.name.clone()).collect();
        assert!(!targets.is_empty(), "the board has a pair {:?} {:?} {:?}", s.tune_suggest.error, s.tune_suggest.wanted, s.tune_suggest.looking.is_some());
        let at = s.tune_suggest.at.clone().expect("a pair is looked at");
        assert!(s.tune_suggest.suggestions.iter().all(|g| g.pair.as_deref() == Some(at.as_str())), "{:?}", s.tune_suggest.suggestions);
        let full = s.session.clone().run("pcb.tuning.suggest", json!({"board": 0, "mode": "intra"})).unwrap();
        let mine: Vec<TuneSuggestion> = full["suggestions"].as_array().unwrap().iter().filter_map(TuneSuggestion::parse).filter(|g| g.pair.as_deref() == Some(at.as_str())).collect();
        assert_eq!(s.tune_suggest.suggestions, mine, "one pair reads as it does in the full report");
        assert_eq!(s.tune_suggest.kept.len(), 1);
    }

    #[test]
    fn tab_and_the_pointer_move_between_pairs_and_an_edit_forgets_them() {
        let ctx = egui::Context::default();
        let mut s = inter_pair_shell(&ctx);
        s.session.project.boards[0].rules.retain(|r| r.kind() != RuleKind::MatchedLengths);
        for (pair, id) in [("A", 10), ("B", 11)] {
            let rule = matched(pair, id, &format!("InDifferentialPair('{pair}')"), "0.05mm", true);
            s.session.project.boards[0].rules.push(rule);
        }
        for item in &mut s.session.project.boards[0].items {
            if item.net == Some(NetId(3))
                && let coppercraft_model::pcb::Kind::Track { b, .. } = &mut item.kind
            {
                b.x -= 150_000;
            }
        }
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        let first = s.tune_suggest.at.clone().expect("a pair over its limit");
        let other = if first == "A" { "B" } else { "A" };
        while s.tune_suggest.at.as_deref() == Some(first.as_str()) {
            s.tune_suggest_cycle();
        }
        assert_eq!(s.tune_suggest.at.as_deref(), Some(other), "Tab takes the next pair over its limit");
        assert_eq!(s.tune_suggest.kept.len(), 2);
        // A picked suggestion does not go with the pointer.
        let picked = s.selected_tuning_suggestion();
        assert!(picked.is_some(), "Tab picked a suggestion");
        s.hover_net = Some(format!("{first}_N"));
        s.tune_suggest_frame();
        assert_eq!(s.tune_suggest.at.as_deref(), Some(other), "the pointer took the picked pair away");
        assert_eq!(s.selected_tuning_suggestion(), picked);
        press(&ctx, &mut s, UiKey::Escape);
        s.hover_net = None;
        s.tune_suggest_frame();
        s.hover_net = Some(format!("{first}_P"));
        s.tune_suggest_frame();
        assert_eq!(s.tune_suggest.at.as_deref(), Some(first.as_str()), "back to the pair under the pointer");
        assert!(!s.tune_suggest.wanted && s.tune_suggest.looking.is_none(), "kept, so not looked for again");
        assert!(!s.tune_suggest.suggestions.is_empty());
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": ["-10mm", "-10mm"], "b": ["60mm", "30mm"]})).unwrap();
        s.tune_suggest_frame();
        assert!(s.tune_suggest.kept.is_empty() && s.tune_suggest.suggestions.is_empty());
    }

    /// Tab is the preview's each time: it must not also move the keyboard into a field of
    /// Properties, where the next Tab would pause the tool.
    #[test]
    fn tab_pressed_again_and_again_stays_with_the_preview() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        for n in 1..=4 {
            properties_frame(&ctx, &mut s, vec![]);
            let ev = |pressed| Event::Key { key: UiKey::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
            let mut events = vec![ev(true), ev(false)];
            s.pcb_tab_events(&ctx, &mut events);
            super::super::popout::fake::pass(&ctx, events, |ui| {
                s.handle_keys(ui.ctx());
                s.properties(ui);
            });
            assert!(!s.opts.paused, "Tab {n} paused the tool");
            assert_eq!(ctx.memory(|m| m.focused()), None, "Tab {n} moved the keyboard to a field");
            assert!(s.selected_tuning_suggestion().is_some(), "Tab {n} picked nothing");
        }
    }

    #[test]
    fn an_edit_drops_the_running_search_and_the_next_waits_for_a_still_board() {
        let ctx = egui::Context::default();
        let mut s = inter_shell(&ctx);
        s.tune_tool("pcb.route.tune_length");
        s.jobs.wait_not_at_all();
        s.tune_suggest_opt_in(true);
        assert!(s.tune_suggest.looking.is_some());
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": ["-10mm", "-10mm"], "b": ["60mm", "30mm"]})).unwrap();
        let edited = std::time::Instant::now();
        s.tune_suggest_frame();
        assert!(s.tune_suggest.looking.is_none(), "the old answer is not wanted");
        assert!(s.tune_suggest.wanted && s.tune_suggest.suggestions.is_empty());
        frames(&mut s, &ctx, "the new search", |s| s.tune_suggest.wanted || s.tune_suggest.looking.is_some());
        assert!(edited.elapsed() >= STILL, "it started while the board was still changing");
        assert_eq!(s.tune_suggest.key.map(|k| k.edits), Some(s.session.edits));
        assert_eq!(s.tune_suggest.viable.len(), 2);
    }

    #[test]
    fn enter_applies_the_selected_suggestion_in_a_job_and_cancel_changes_nothing() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        assert!(s.selected_tuning_suggestion().is_some(), "the preview has a selected suggestion");
        let before = s.session.project.clone();
        let (edits, undo) = (s.session.edits, s.session.undo.len());
        s.jobs.wait_not_at_all();
        assert!(s.tune_suggest_apply_selected(), "Enter starts the apply job");
        assert!(s.job_running(), "applying runs off the window thread");
        assert_eq!(s.session.project, before, "the board waits for the job");
        s.job_cancel();
        assert!(!s.job_running());
        assert_eq!(s.session.project, before, "Cancel leaves the design unchanged");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undo));
        assert!(s.selected_tuning_suggestion().is_some(), "Cancel keeps the selected suggestion");
        assert!(s.tune_suggest_apply_selected());
        wait_for_job(&mut s, &ctx, "the applied suggestion");
        assert_eq!(s.session.edits, edits + 1, "applying is one edit: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), undo + 1, "applying is one undo step");
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo takes the suggestion back");
    }

    #[test]
    fn fix_all_runs_in_a_job_and_cancel_changes_nothing() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        assert_eq!(s.tune_suggest_current_pair().as_deref(), Some("D"));
        let before = s.session.project.clone();
        let (edits, undo) = (s.session.edits, s.session.undo.len());
        s.jobs.wait_not_at_all();
        assert!(s.tune_suggest_fix_all(), "Fix All starts a background job");
        assert!(s.job_running(), "Fix All runs off the window thread");
        assert_eq!(s.session.project, before, "the board waits for the job");
        s.job_cancel();
        assert!(!s.job_running());
        assert_eq!(s.session.project, before, "Cancel leaves the design unchanged");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undo));
        assert!(s.tune_suggest_fix_all());
        wait_for_job(&mut s, &ctx, "Fix All");
        assert_eq!(s.session.edits, edits + 1, "Fix All is one edit: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), undo + 1, "Fix All is one undo step");
        assert!(s.messages.last().is_some_and(|m| m.contains("fixed pair D")), "{:?}", s.messages.last());
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo takes Fix All back");
    }

    #[test]
    fn group_fix_all_runs_in_a_job_and_cancel_changes_nothing() {
        let ctx = egui::Context::default();
        let mut s = inter_pair_shell(&ctx);
        s.tune_tool("pcb.route.tune_length");
        s.tune_suggest_opt_in(true);
        assert_eq!(s.tune_suggest_current_group().as_deref(), Some("Bus"));
        let before = s.session.project.clone();
        let (edits, undo) = (s.session.edits, s.session.undo.len());
        s.jobs.wait_not_at_all();
        assert!(s.tune_suggest_fix_all(), "group Fix All starts a background job");
        assert!(s.job_running(), "group Fix All runs off the window thread");
        assert_eq!(s.session.project, before, "the board waits for the job");
        s.job_cancel();
        assert!(!s.job_running());
        assert_eq!(s.session.project, before, "Cancel leaves the design unchanged");
        assert_eq!((s.session.edits, s.session.undo.len()), (edits, undo));
        assert!(s.tune_suggest_fix_all());
        wait_for_job(&mut s, &ctx, "group Fix All");
        assert_eq!(s.session.edits, edits + 1, "group Fix All is one edit: {:?}", s.messages.last());
        assert_eq!(s.session.undo.len(), undo + 1, "group Fix All is one undo step");
        assert!(s.messages.last().is_some_and(|m| m.contains("fixed group Bus")), "{:?}", s.messages.last());
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo takes group Fix All back");
    }

    #[test]
    fn a_result_that_arrives_after_the_design_changed_is_dropped() {
        let ctx = egui::Context::default();
        let mut s = intra_shell(&ctx);
        s.tune_tool("pcb.route.interactive_skew_tuning");
        s.tune_suggest_opt_in(true);
        s.jobs.wait_not_at_all();
        assert!(s.tune_suggest_apply_selected());
        assert!(s.job_running());
        s.session.run("pcb.outline.rect", json!({"board": 0, "a": ["-10mm", "-10mm"], "b": ["60mm", "30mm"]})).unwrap();
        let changed = s.session.project.clone();
        let edits = s.session.edits;
        wait_for_job(&mut s, &ctx, "the stale apply");
        assert_eq!(s.session.project, changed, "the design change is kept and the stale result left out");
        assert_eq!(s.session.edits, edits);
        assert!(s.messages.last().is_some_and(|m| m.contains("run it again")), "{:?}", s.messages.last());
    }

}
