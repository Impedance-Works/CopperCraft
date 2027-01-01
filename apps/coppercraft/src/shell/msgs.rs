//! What the app has to say: the messages, which of them the Messages panel (msgs_panel.rs) shows
//! and in what order, and the Log panel.

use super::Shell;
use coppercraft_model::geom::Point;
use super::panel_parts::CONTROL;
use super::panel_rows::{NOTE, TEXT};
use egui::{Align2, Color32, FontId, Sense, Stroke, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sev {
    Error,
    Warning,
    Info,
}

/// Where a message came from. DRC and ERC rows have their own filter chips.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    General,
    Drc,
    Erc,
    Output,
    /// A warning from an import or export: something did not come across as it was.
    Transfer,
}

/// The panel a message belongs to. Messages holds what is wrong with the design (ERC and DRC
/// violations, as Altium's does, and what an import or export could not carry across); everything else the app says, from command results and
/// placements to exports, file and agent activity, goes to the Log panel. This is the one place
/// that decides.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dest {
    Messages,
    Log,
}

pub fn route(kind: Kind) -> Dest {
    match kind {
        Kind::Drc | Kind::Erc | Kind::Transfer => Dest::Messages,
        Kind::General | Kind::Output => Dest::Log,
    }
}

#[derive(Clone, Debug)]
pub struct Msg {
    pub no: u32,
    pub sev: Sev,
    pub kind: Kind,
    /// The rule class of a DRC or ERC row, such as "Clearance Constraint".
    pub rule: String,
    pub doc: String,
    pub source: String,
    pub text: String,
    /// The fix hint or longer explanation, shown in the tooltip and the detail strip.
    pub detail: String,
    /// Seconds since the epoch.
    pub secs: u64,
    /// Board index and place to show.
    pub at: Option<(usize, Point)>,
    /// Sheet index and place to show on the schematic (ERC rows).
    pub sch: Option<(coppercraft_model::Id, Point)>,
    /// The ERC kind a No ERC marker at `sch` would waive and what the marker would sit on,
    /// when the row is at a pin or an edge.
    pub waive: Option<(String, String)>,
    /// The violation behind a pcb.drc row, as pcb.drc.waive takes it.
    pub violation: Option<serde_json::Value>,
    /// An ERC row a No ERC marker waives: hidden unless the Suppressed chip is on, drawn grey.
    pub suppressed: bool,
}

impl Msg {
    pub fn dest(&self) -> Dest {
        route(self.kind)
    }

    /// The Class column: Error, Warning or Info.
    pub fn level(&self) -> &'static str {
        match self.sev {
            Sev::Error => "Error",
            Sev::Warning => "Warning",
            Sev::Info => "Info",
        }
    }

    /// The Source column: the rule a check found broken, such as "Clearance", else what said it.
    pub fn from(&self) -> String {
        match self.rule.as_str() {
            "" => self.source.clone(),
            rule => rule.trim_end_matches(" Constraint").into(),
        }
    }

    /// Whether filter chip `chip` (see [`CHIPS`]) stands for it.
    pub fn in_chip(&self, chip: usize) -> bool {
        match chip {
            0 => self.sev == Sev::Error,
            1 => self.sev == Sev::Warning,
            2 => self.sev == Sev::Info,
            // Only the violations count; the summary rows that say what ran are Info.
            3 => self.kind == Kind::Drc && self.sev != Sev::Info,
            4 => self.kind == Kind::Erc && self.sev != Sev::Info,
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct Msgs {
    pub items: Vec<Msg>,
    next: u32,
    /// The command running now and the active document, filled in for plain pushes.
    pub source: String,
    pub doc: String,
}

/// An error or a warning by its wording; everything else is information.
pub fn classify(text: &str) -> Sev {
    let t = text.to_lowercase();
    if t.starts_with("error") || t.contains("could not") || t.contains("cannot") || t.contains("failed") || t.contains("no such") {
        Sev::Error
    } else if t.contains("warning") {
        Sev::Warning
    } else {
        Sev::Info
    }
}

impl Msgs {
    /// A plain message: classified by its wording, and attached to
    /// the running command and active document. A line that starts with spaces continues the
    /// one before it.
    pub fn push(&mut self, text: String) {
        let cont = text.starts_with(' ');
        let text = text.trim().to_string();
        let sev = classify(&text);
        let (kind, source, doc) = match self.items.last().filter(|_| cont) {
            Some(p) => (p.kind, p.source.clone(), p.doc.clone()),
            None => (Kind::General, self.source.clone(), self.doc.clone()),
        };
        self.add(Msg { no: 0, sev, kind, rule: String::new(), doc, source, text, detail: String::new(), secs: 0, at: None, sch: None, waive: None, violation: None, suppressed: false });
    }

    pub fn extend(&mut self, lines: impl IntoIterator<Item = String>) {
        for l in lines {
            self.push(l);
        }
    }

    /// A message with everything stated: class, rule, place.
    pub fn add(&mut self, mut m: Msg) {
        self.next += 1;
        m.no = self.next;
        m.secs = now();
        if m.doc.is_empty() {
            m.doc = self.doc.clone();
        }
        if m.source.is_empty() {
            m.source = self.source.clone();
        }
        self.items.push(m);
    }

    /// A message of `sev` and `kind` from the running command.
    pub fn note(&mut self, sev: Sev, kind: Kind, rule: &str, text: String) -> &mut Msg {
        let text = if rule.is_empty() { text } else { drop_rule_prefix(text) };
        self.add(Msg { no: 0, sev, kind, rule: rule.into(), doc: String::new(), source: String::new(), text, detail: String::new(), secs: 0, at: None, sch: None, waive: None, violation: None, suppressed: false });
        self.items.last_mut().unwrap()
    }

    /// A check ran again: drop what `source` said before, of document `doc` only when one is given.
    pub fn check_again(&mut self, source: &str, doc: Option<&str>) {
        self.items.retain(|m| m.source != source || doc.is_some_and(|d| m.doc != d));
    }

    /// Changes whenever a message comes or goes, for what is worked out from the list. A message is
    /// only filled in by what made it, before the next frame.
    pub fn version(&self) -> (u32, usize) {
        (self.next, self.items.len())
    }

    /// Clear one panel's messages and leave the other's.
    pub fn clear(&mut self, dest: Dest) {
        self.items.retain(|m| m.dest() != dest);
    }

    /// Set the document of every message from index `from` on (a check names its own document).
    pub fn set_doc_from(&mut self, from: usize, doc: &str) {
        for m in self.items.iter_mut().skip(from) {
            m.doc = doc.to_string();
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// How many messages are design messages (the Messages panel's rows).
    pub fn design_len(&self) -> usize {
        self.items.iter().filter(|m| m.dest() == Dest::Messages).count()
    }

    /// The text of the newest message.
    pub fn last(&self) -> Option<&String> {
        self.items.last().map(|m| &m.text)
    }

    /// Drop the messages of one filter chip (see `CHIPS`).
    pub fn clear_chip(&mut self, chip: usize) {
        self.items.retain(|m| m.dest() != Dest::Messages || !m.in_chip(chip));
    }
}

pub(super) fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Seconds east of UTC, from the system time zone once.
pub fn utc_offset() -> i64 {
    static OFF: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| offset_for(&jiff::tz::TimeZone::system(), jiff::Timestamp::now()))
}

fn offset_for(zone: &jiff::tz::TimeZone, ts: jiff::Timestamp) -> i64 {
    i64::from(zone.to_offset(ts).seconds())
}

/// "14:05:09" for a time of day `secs` (since the epoch) at `offset` seconds east of UTC.
pub fn clock(secs: u64, offset: i64) -> String {
    let t = (secs as i64 + offset).rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", t / 3600, t % 3600 / 60, t % 60)
}

pub(super) fn date(secs: u64, offset: i64) -> String {
    coppercraft_outjob::date_from_epoch_days((secs as i64 + offset).div_euclid(86_400))
}

/// When a check ran: "Checked today at 7:53".
pub(super) fn checked_at(secs: u64) -> String {
    let off = utc_offset();
    let time = clock(secs, off);
    let day = date(secs, off);
    let day = if day == date(now(), off) { "today".to_string() } else { day };
    format!("Checked {day} at {}", time[..5].strip_prefix('0').unwrap_or(&time[..5]))
}

/// The filter chips, in order.
pub const CHIPS: [&str; 5] = ["Errors", "Warnings", "Info", "DRC", "ERC"];

/// The columns, in order.
pub(super) const COLS: [&str; 7] = ["Class", "Document", "Source", "Message", "Time", "Date", "No."];

/// What the user has set on the table: chips, text filter, sort, widths, selection.
pub struct View {
    pub on: [bool; 5],
    pub filter: String,
    /// Column and ascending.
    pub sort: (usize, bool),
    /// The message has what the others leave, so its own is 0.
    pub widths: [f32; COLS.len()],
    pub sel: Option<u32>,
    /// The row to scroll to when the panel is next drawn: a failure must not land out of sight.
    pub reveal: Option<u32>,
    /// Show the ERC rows that No ERC markers waive, greyed.
    pub show_suppressed: bool,
}

impl Default for View {
    fn default() -> Self {
        View { on: [true, true, false, true, true], filter: String::new(), sort: (6, true), widths: [80.0, 130.0, 130.0, 0.0, 60.0, 76.0, 40.0], sel: None, reveal: None, show_suppressed: false }
    }
}

impl View {
    /// Whether the search text matches `m` in any column.
    pub(super) fn matches_filter(&self, m: &Msg) -> bool {
        let f = self.filter.trim().to_lowercase();
        f.is_empty() || [m.level(), &m.doc, &m.source, &m.rule, &m.text, &m.detail].iter().any(|s| s.to_lowercase().contains(&f))
    }

    /// Whether `m` shows: its severity chip is on, and so is its DRC or ERC one, and it
    /// contains the filter text in any column.
    pub fn shows(&self, m: &Msg) -> bool {
        let sev = self.on[match m.sev { Sev::Error => 0, Sev::Warning => 1, Sev::Info => 2 }];
        let kind = match m.kind {
            Kind::General => true,
            Kind::Drc => self.on[3],
            Kind::Erc => self.on[4],
            Kind::Output | Kind::Transfer => true,
        };
        m.dest() == Dest::Messages && sev && kind && (!m.suppressed || self.show_suppressed) && self.matches_filter(m)
    }

    /// Indexes into `items` of the rows to show, in the chosen order.
    pub fn order(&self, items: &[Msg]) -> Vec<usize> {
        let mut v: Vec<usize> = (0..items.len()).filter(|&i| self.shows(&items[i])).collect();
        let text = |s: &str| (0, s.to_lowercase());
        v.sort_by_cached_key(|&i| {
            let m = &items[i];
            let key = match self.sort.0 {
                0 => (m.sev as u64, String::new()),
                1 => text(&m.doc),
                2 => text(&m.from()),
                3 => text(&m.text),
                4 | 5 => (m.secs, String::new()),
                _ => (0, String::new()),
            };
            (key, m.no)
        });
        if !self.sort.1 {
            v.reverse();
        }
        v
    }
}

pub(super) fn icon(p: &egui::Painter, c: egui::Pos2, sev: Sev) {
    match sev {
        Sev::Error => {
            p.circle_filled(c, 6.0, Color32::from_rgb(0xD8, 0x3A, 0x34));
            let s = Stroke::new(1.5, Color32::WHITE);
            p.line_segment([c + vec2(-2.5, -2.5), c + vec2(2.5, 2.5)], s);
            p.line_segment([c + vec2(-2.5, 2.5), c + vec2(2.5, -2.5)], s);
        }
        Sev::Warning => {
            p.add(egui::Shape::convex_polygon(vec![c + vec2(0.0, -6.5), c + vec2(6.5, 5.0), c + vec2(-6.5, 5.0)], Color32::from_rgb(0xE8, 0xB0, 0x20), Stroke::NONE));
            p.line_segment([c + vec2(0.0, -2.0), c + vec2(0.0, 1.5)], Stroke::new(1.5, Color32::BLACK));
            p.circle_filled(c + vec2(0.0, 3.5), 0.9, Color32::BLACK);
        }
        Sev::Info => {
            p.circle_filled(c, 6.0, Color32::from_rgb(0x3A, 0x8E, 0xE0));
            p.line_segment([c + vec2(0.0, -0.5), c + vec2(0.0, 3.0)], Stroke::new(1.5, Color32::WHITE));
            p.circle_filled(c + vec2(0.0, -3.0), 0.9, Color32::WHITE);
        }
    }
}

const ROW: f32 = 20.0;

const FAILED: &str = " failed: see Messages";
/// The name a refused save, save as or save copy goes under.
pub(super) const SAVE: &str = "Save";
/// How long a notice that answers one action stays before it goes by itself.
pub(super) const NOTICE_TIME: std::time::Duration = std::time::Duration::from_secs(5);
/// How many characters a failure's reason may have to go in the status line.
const NOTICE_LINE: usize = 120;

/// What a status bar notice is for: it decides when it goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum NoticeKind {
    /// Set by hand (tests) or not classified: stays until cleared.
    #[default]
    Sticky,
    /// Answers one action: goes at the next successful action or after its time.
    Action,
    /// A failure: stays until its action succeeds or another notice replaces it.
    Error,
    /// A running tool's line, such as where to start routing: stays while the tool needs it.
    Progress,
}

/// The short circuit count a fab export warning names, when `text` is that warning.
pub(super) fn short_warning(text: &str) -> Option<usize> {
    let (n, rest) = text.split_once(' ')?;
    let n: usize = n.parse().ok()?;
    rest.starts_with("short circuit").then_some(n)
}

impl Shell {
    /// A notice that only answers one action: it goes at the next successful action or after its time.
    pub(super) fn notice_action(&mut self, text: impl Into<String>) {
        self.notice = text.into();
        self.notice_kind = NoticeKind::Action;
        self.notice_since = Some(std::time::Instant::now());
        self.notice_error_of = None;
    }

    /// A running tool's notice: stays until the tool clears it.
    pub(super) fn notice_progress(&mut self, text: impl Into<String>) {
        self.notice = text.into();
        self.notice_kind = NoticeKind::Progress;
        self.notice_since = None;
        self.notice_error_of = None;
    }

    /// A failure notice from `of`, such as "Save".
    pub(super) fn notice_error(&mut self, of: &str, text: impl Into<String>) {
        self.notice = text.into();
        self.notice_kind = NoticeKind::Error;
        self.notice_since = None;
        self.notice_error_of = Some(of.to_string());
    }

    pub(super) fn clear_notice(&mut self) {
        self.notice.clear();
        self.notice_kind = NoticeKind::Sticky;
        self.notice_since = None;
        self.notice_error_of = None;
    }

    /// The last action worked: a notice that answered an earlier one goes; errors and a running
    /// tool's line stay.
    pub(super) fn action_succeeded(&mut self) {
        if self.notice_kind == NoticeKind::Action {
            self.clear_notice();
        }
    }

    /// Action `of` worked: its own failure line and any one-action notice go; other failures stay.
    pub(super) fn action_succeeded_for(&mut self, of: &str) {
        if self.notice_kind == NoticeKind::Action || self.notice_kind == NoticeKind::Error && self.notice_error_of.as_deref() == Some(of) {
            self.clear_notice();
        }
    }

    /// Drop a one-action notice once its time is up, and ask for a frame when it will be.
    pub(super) fn age_notice(&mut self, ctx: &egui::Context) {
        if self.notice_kind != NoticeKind::Action {
            return;
        }
        let Some(since) = self.notice_since else { return };
        let left = NOTICE_TIME.saturating_sub(since.elapsed());
        if left.is_zero() {
            self.clear_notice();
        } else {
            ctx.request_repaint_after(left);
        }
    }

    /// Make the Messages panel show row `no`: clear the search text if it hides the row, or turn
    /// on the chips that do.
    fn show_message(&mut self, no: u32) {
        let Some(m) = self.messages.items.iter().find(|m| m.no == no).cloned() else { return };
        if !self.msg_view.shows(&m) {
            if !self.msg_view.matches_filter(&m) {
                self.msg_view.filter.clear();
            }
            if !self.msg_view.shows(&m) {
                self.msg_view.on[match m.sev { Sev::Error => 0, Sev::Warning => 1, Sev::Info => 2 }] = true;
                match m.kind {
                    Kind::Drc => self.msg_view.on[3] = true,
                    Kind::Erc => self.msg_view.on[4] = true,
                    _ => {}
                }
                if m.suppressed {
                    self.msg_view.show_suppressed = true;
                }
            }
        }
        self.msg_view.reveal = Some(no);
    }

    /// Every warning in an import's or export's result, listed in the Messages panel, which
    /// opens, with one status line such as "Imported with 7 warnings: see Messages". With
    /// none, only the last one's status line goes. A fab's short circuit warning comes first,
    /// as an error.
    pub(super) fn transfer_warnings(&mut self, done: &str, source: &str, result: &serde_json::Value) {
        // Notes that need no action (`info`) are listed without a status line or opening the panel.
        for i in result["info"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str) {
            let text = self.for_people(i);
            self.messages.note(Sev::Info, Kind::Transfer, "", text).source = source.into();
        }
        let list: Vec<&str> = result["warnings"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
        if list.is_empty() {
            self.clear_notice();
            return;
        }
        let short = list.iter().position(|w| short_warning(w).is_some());
        let mut order: Vec<usize> = (0..list.len()).collect();
        if let Some(i) = short {
            order.retain(|&j| j != i);
            order.insert(0, i);
        }
        let mut first = None;
        for (i, &j) in order.iter().enumerate() {
            let w = list[j];
            let text = self.for_people(w);
            let sev = if short_warning(w).is_some() { Sev::Error } else { Sev::Warning };
            let row = self.messages.note(sev, Kind::Transfer, "", text);
            row.source = source.into();
            if i == 0 {
                first = Some(row.no);
            }
        }
        if let Some(no) = first {
            self.show_message(no);
        }
        let line = match short {
            Some(i) => {
                let n = short_warning(list[i]).unwrap_or(0);
                format!("{done}, but the board has {n} short circuit{}: see Messages", if n == 1 { "" } else { "s" })
            }
            None => format!("{done} with {} warning{}: see Messages", list.len(), if list.len() == 1 { "" } else { "s" }),
        };
        self.messages.push(line.clone());
        // Short circuits in files for the fab stay in sight; other warnings are in Messages.
        if short.is_some() { self.notice_error(source, line) } else { self.notice_action(line) }
        self.show_panel("view.panel.messages");
    }

    /// A refused import or export (or Edit Footprint on a board): the reason in full in Messages, which opens, and one status
    /// line: "{name} failed: {reason}" when the reason fits one line, else "Gerber Files failed: see Messages".
    pub(super) fn transfer_failed(&mut self, name: &str, error: &str) {
        let text = self.for_people(error);
        let row = self.messages.note(Sev::Error, Kind::Transfer, "", text.clone());
        let no = row.no;
        row.source = name.into();
        self.show_message(no);
        let reason = text.trim();
        let line = if !reason.is_empty() && !reason.contains('\n') && reason.chars().count() + name.chars().count() + " failed: ".len() <= NOTICE_LINE {
            format!("{name} failed: {reason}")
        } else {
            format!("{name}{FAILED}")
        };
        self.notice_error(name, line);
        self.show_panel("view.panel.messages");
    }

    /// An import or export that worked takes the last failure's line off the status bar.
    pub(super) fn transfer_succeeded(&mut self) {
        if self.notice_kind == NoticeKind::Error {
            self.clear_notice();
        }
    }

    /// A save that worked takes a refused save's line off the status bar, and no other failure's.
    pub(super) fn save_succeeded(&mut self) {
        if self.notice_kind == NoticeKind::Error && self.notice_error_of.as_deref() == Some(SAVE) {
            self.clear_notice();
        }
    }
}

/// What the Log panel shows: a level filter, a text filter and the selected row.
pub struct LogView {
    /// Error, Warning, Info.
    pub on: [bool; 3],
    pub filter: String,
}

impl Default for LogView {
    fn default() -> Self {
        LogView { on: [true; 3], filter: String::new() }
    }
}

impl LogView {
    /// Indexes into `items` of the Log rows to show, oldest first.
    pub fn rows(&self, items: &[Msg]) -> Vec<usize> {
        let f = self.filter.trim().to_lowercase();
        (0..items.len())
            .filter(|&i| {
                let m = &items[i];
                m.dest() == Dest::Log && self.on[match m.sev { Sev::Error => 0, Sev::Warning => 1, Sev::Info => 2 }] && (f.is_empty() || m.text.to_lowercase().contains(&f) || m.source.to_lowercase().contains(&f))
            })
            .collect()
    }
}

impl Shell {
    /// The Log panel: command results, exports and export sets, file and agent activity, with
    /// time, source and level; filter by level or text, copy what is shown, clear.
    pub(super) fn log_panel(&mut self, ui: &mut egui::Ui) {
        let counts: Vec<usize> = [Sev::Error, Sev::Warning, Sev::Info].iter().map(|&s| self.messages.items.iter().filter(|m| m.dest() == Dest::Log && m.sev == s).count()).collect();
        let off = utc_offset();
        let line = |m: &Msg| format!("{}\t{}\t{}\t{}", clock(m.secs, off), m.level(), m.source, m.text);
        let mut copy = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.spacing_mut().button_padding.x = 3.0;
            for (i, name) in ["Error", "Warning", "Info"].iter().enumerate() {
                if ui.selectable_label(self.log_view.on[i], egui::RichText::new(format!("{name} {}", counts[i])).size(NOTE)).clicked() {
                    self.log_view.on[i] = !self.log_view.on[i];
                }
            }
            let w = (ui.available_width() - 90.0).max(40.0);
            super::prop_rows::entry(ui, vec2(w, CONTROL), &mut self.log_view.filter, "Filter", false);
            copy = ui.small_button("Copy").on_hover_text("Copy the lines shown").clicked();
            if ui.small_button("Clear").clicked() {
                self.messages.clear(Dest::Log);
            }
        });
        let rows = self.log_view.rows(&self.messages.items);
        if copy {
            let text: Vec<String> = rows.iter().map(|&i| line(&self.messages.items[i])).collect();
            ui.ctx().copy_text(text.join("\n"));
        }
        let h = (ui.clip_rect().bottom() - ui.cursor().top() - 4.0).max(60.0);
        egui::ScrollArea::vertical().id_salt("log").max_height(h).auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, ROW, rows.len(), |ui, range| {
            for &i in &rows[range] {
                let m = &self.messages.items[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                if m.no.is_multiple_of(2) {
                    ui.painter().rect_filled(r, 0.0, ui.visuals().faint_bg_color);
                }
                let p = ui.painter().with_clip_rect(r);
                icon(&p, pos2(r.left() + 11.0, r.center().y), m.sev);
                let txt = ui.visuals().text_color();
                p.text(pos2(r.left() + 24.0, r.center().y), Align2::LEFT_CENTER, clock(m.secs, off), FontId::monospace(NOTE), txt);
                let text = if m.source.is_empty() { m.text.clone() } else { format!("{}: {}", m.source, m.text) };
                p.text(pos2(r.left() + 88.0, r.center().y), Align2::LEFT_CENTER, text, FontId::proportional(TEXT), txt);
                resp.on_hover_text(&m.text).context_menu(|ui| {
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(line(m));
                        ui.close();
                    }
                });
            }
        });
    }
}

/// The rule class a DRC violation kind belongs to: "clearance" is a Clearance Constraint.
/// "NetAntennae (NetAntennae) R1.1 ..." becomes "R1.1 ...": the Class column already names the rule.
pub fn drop_rule_prefix(text: String) -> String {
    let Some((a, rest)) = text.split_once(" (") else { return text };
    let Some((b, tail)) = rest.split_once(")").map(|(b, t)| (b, t.trim_start_matches([':', ' ']))) else { return text };
    if a == b && !a.contains(' ') { tail.to_string() } else { text }
}

pub use coppercraft_engine::commands::drc_report::rule_class;

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub fn msgs() -> Msgs {
        let mut m = Msgs::default();
        m.source = "Tools".into();
        m.doc = "A.ccpcb".into();
        m.push("could not open x: no such file".into());
        m.push("opened y".into());
        m.push("  warning: thin".into());
        let d = m.note(Sev::Error, Kind::Drc, &rule_class("clearance"), "Track too close to pad".into());
        d.at = Some((0, Point { x: 1, y: 2 }));
        m.note(Sev::Warning, Kind::Erc, "Floating Pin", "U1.3 floats".into());
        m
    }

    #[test]
    fn plain_pushes_are_classified_and_numbered() {
        let m = msgs();
        let sev: Vec<Sev> = m.items.iter().map(|m| m.sev).collect();
        assert_eq!(sev, [Sev::Error, Sev::Info, Sev::Warning, Sev::Error, Sev::Warning]);
        assert_eq!(m.items.iter().map(|m| m.no).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert_eq!(m.items[0].source, "Tools");
        assert_eq!(m.items[0].doc, "A.ccpcb");
        assert_eq!(m.items[2].text, "warning: thin");
        assert_eq!((m.items[3].level(), m.items[3].from().as_str()), ("Error", "Clearance"));
        assert_eq!((m.items[0].level(), m.items[0].from().as_str()), ("Error", "Tools"));
        assert_eq!(m.last().unwrap(), "U1.3 floats");
    }

    #[test]
    fn import_warnings_are_listed_in_messages_and_none_say_nothing() {
        let mut shell = crate::shell::Shell::new(&egui::Context::default(), None);
        let (rows, log) = (shell.messages.design_len(), shell.messages.len());
        shell.transfer_warnings("Imported", "Import", &serde_json::json!({"warnings": []}));
        assert!(shell.notice.is_empty() && shell.messages.len() == log);
        shell.transfer_warnings("Imported", "Import", &serde_json::json!({"warnings": ["first", "second"]}));
        assert_eq!(shell.messages.design_len(), rows + 2);
        assert_eq!(shell.notice, "Imported with 2 warnings: see Messages");
        assert_eq!(View::default().order(&shell.messages.items).len(), rows + 2);
        // A later clean one does not leave the last one's line in the status bar.
        shell.transfer_warnings("Exported", "Export", &serde_json::json!({}));
        assert!(shell.notice.is_empty() && shell.messages.design_len() == rows + 2);
        // Info notes are listed as Info, with no status line of their own.
        let log_items = shell.messages.items.len();
        shell.transfer_warnings("Imported", "Import", &serde_json::json!({"info": ["one plane was filled"]}));
        assert!(shell.notice.is_empty() && shell.messages.items.len() == log_items + 1);
        assert_eq!(shell.messages.items.last().unwrap().level(), "Info");
    }

    #[test]
    fn a_warning_line_goes_on_the_next_command_or_time_and_the_warnings_stay() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let warns = serde_json::json!({"warnings": ["first", "second"]});
        shell.transfer_warnings("Exported", "Export", &warns);
        assert_eq!(shell.notice, "Exported with 2 warnings: see Messages");
        let rows = shell.messages.design_len();
        shell.dispatch("app.cancel");
        assert!(shell.notice.is_empty(), "{}", shell.notice);
        assert_eq!(shell.messages.design_len(), rows, "the warnings stay in Messages");
        shell.transfer_warnings("Exported", "Export", &warns);
        shell.notice_since = std::time::Instant::now().checked_sub(NOTICE_TIME + std::time::Duration::from_millis(1));
        let mut out = ctx.run_ui(Default::default(), |ui| shell.status_bar(ui));
        out.textures_delta.clear();
        assert!(shell.notice.is_empty(), "{}", shell.notice);
        assert_eq!(shell.messages.design_len(), rows + 2, "the warnings stay in Messages");
    }

    #[test]
    fn a_refused_export_says_why_and_a_clean_one_clears_the_status_line() {
        let mut shell = crate::shell::Shell::new(&egui::Context::default(), None);
        let dir = std::env::temp_dir().join(format!("cc-refused-{}", std::process::id()));
        let errors = |shell: &Shell| shell.messages.items.iter().filter(|m| m.dest() == Dest::Messages && m.sev == Sev::Error).map(|m| (m.source.clone(), m.text.clone())).collect::<Vec<_>>();
        // A new project's board has no outline, so there is nothing to make Gerbers of.
        shell.dispatch("app.fabrication_outputs.gerber_files");
        let rows = errors(&shell);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].0, "Gerber Files");
        assert!(rows[0].1.contains("outline"), "{rows:?}");
        let reason = rows[0].1.trim();
        let want = if !reason.is_empty() && !reason.contains('\n') && reason.chars().count() + "Gerber Files".len() + " failed: ".len() <= NOTICE_LINE { format!("Gerber Files failed: {reason}") } else { "Gerber Files failed: see Messages".into() };
        assert_eq!(shell.notice, want);
        assert!(shell.messages.items.iter().any(|m| m.dest() == Dest::Log && m.text == rows[0].1), "the Log keeps it too");
        shell.messages.source = "Netlist".into();
        assert!(shell.engine("export.netlist", serde_json::json!({"dir": dir})).is_some());
        assert_eq!(shell.notice, "");
        assert_eq!(errors(&shell).len(), 1);
        // Other commands' refusals stay in the Log.
        assert!(shell.engine("pcb.route", serde_json::json!({})).is_none());
        assert!(shell.notice.is_empty() && errors(&shell).len() == 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_one_action_notice_goes_at_the_next_successful_action_and_errors_stay() {
        let mut shell = crate::shell::Shell::new(&egui::Context::default(), None);
        shell.notice_action("Edit Footprint: select a component on the board first");
        assert!(shell.engine("pcb.route", serde_json::json!({})).is_none());
        assert!(shell.notice.contains("select a component"), "a failed action leaves it: {}", shell.notice);
        assert!(shell.engine("edit.select", serde_json::json!({"items": []})).is_some());
        assert_eq!(shell.notice, "", "a successful action takes it off the status bar");
        shell.notice_progress("Pick Top Layer to route: Mechanical 1 is not copper");
        assert!(shell.engine("edit.select", serde_json::json!({"items": []})).is_some());
        assert_eq!(shell.notice, "Pick Top Layer to route: Mechanical 1 is not copper", "a running tool's line stays");
        shell.transfer_failed("Gerber Files", "no outline");
        assert_eq!(shell.notice, "Gerber Files failed: no outline");
        assert!(shell.engine("edit.select", serde_json::json!({"items": []})).is_some());
        assert_eq!(shell.notice, "Gerber Files failed: no outline", "an error stays");
        // A one-action notice goes by itself after its time.
        shell.notice_action("Sent R1 to Parts");
        shell.notice_since = std::time::Instant::now().checked_sub(NOTICE_TIME + std::time::Duration::from_millis(1));
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| shell.status_bar(ui));
        out.textures_delta.clear();
        assert_eq!(shell.notice, "");
    }

    #[test]
    fn a_failure_shown_in_messages_clears_a_filter_only_when_it_hides_the_row() {
        let mut shell = crate::shell::Shell::new(&egui::Context::default(), None);
        let last_error = |shell: &Shell| shell.messages.items.iter().rev().find(|m| m.sev == Sev::Error && m.kind == Kind::Transfer).cloned().unwrap();
        // A search that does not match the new row is cleared, and its text box with it.
        shell.msg_view.filter = "not in this reason".into();
        shell.transfer_failed("Gerber Files", "no outline");
        assert!(shell.msg_view.filter.is_empty());
        assert!(shell.msg_view.shows(&last_error(&shell)));
        assert_eq!(shell.msg_view.reveal, Some(last_error(&shell).no));
        // A search that matches the new row stays.
        shell.msg_view.filter = "outline".into();
        shell.transfer_warnings("Imported", "Import", &serde_json::json!({"warnings": ["no outline on the board"]}));
        assert_eq!(shell.msg_view.filter, "outline");
        let warning = shell.messages.items.iter().rev().find(|m| m.sev == Sev::Warning && m.kind == Kind::Transfer).cloned().unwrap();
        assert!(shell.msg_view.shows(&warning));
        // A chip that hides the row is turned on when needed.
        shell.msg_view.filter.clear();
        shell.msg_view.on[0] = false;
        shell.transfer_failed("Gerber Files", "no outline");
        assert!(shell.msg_view.on[0]);
        assert!(shell.msg_view.shows(&last_error(&shell)));
    }

    #[test]
    fn a_failure_reason_goes_in_the_status_line_when_it_fits() {
        let mut shell = crate::shell::Shell::new(&egui::Context::default(), None);
        shell.transfer_failed("Gerber X2 Files", "no outline");
        assert_eq!(shell.notice, "Gerber X2 Files failed: no outline");
        shell.transfer_failed("Gerber X2 Files", &"x".repeat(NOTICE_LINE));
        assert_eq!(shell.notice, "Gerber X2 Files failed: see Messages");
        shell.transfer_failed("Gerber X2 Files", "first reason\nsecond reason");
        assert_eq!(shell.notice, "Gerber X2 Files failed: see Messages");
    }

    #[test]
    fn a_refused_save_says_why_and_a_later_save_clears_only_its_own_line() {
        let mut shell = crate::shell::Shell::new(&egui::Context::default(), None);
        let dir = std::env::temp_dir().join(format!("cc-refused-save-{}", std::process::id()));
        let file = dir.join("x.ccprj");
        // No file yet and no path given.
        assert!(shell.engine_now("project.save", serde_json::json!({})).is_none());
        assert_eq!(shell.notice, "Save failed: no path to save to");
        assert!(shell.messages.items.iter().any(|m| m.dest() == Dest::Messages && m.sev == Sev::Error && m.source == "Save"));
        assert!(shell.engine_now("project.save", serde_json::json!({"path": file})).is_some());
        assert_eq!(shell.notice, "");
        shell.transfer_failed("Gerber Files", "no outline");
        assert!(shell.engine_now("project.save", serde_json::json!({})).is_some());
        assert_eq!(shell.notice, "Gerber Files failed: no outline");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn chips_text_filter_and_sort_pick_the_rows() {
        let m = msgs();
        let mut v = View::default();
        // Only the design messages (the DRC and ERC rows) are Messages rows.
        assert_eq!(v.order(&m.items), [3, 4]);
        v.on[3] = false;
        assert_eq!(v.order(&m.items), [4]);
        v.on = [true; 5];
        v.on[0] = false;
        assert_eq!(v.order(&m.items), [4]);
        v.on = [true; 5];
        v.filter = "FLOAT".into();
        assert_eq!(v.order(&m.items), [4]);
        v.filter.clear();
        v.sort = (6, false);
        assert_eq!(v.order(&m.items), [4, 3]);
        for column in 0..COLS.len() {
            v.sort = (column, true);
            let up = v.order(&m.items);
            v.sort.1 = false;
            assert!(v.order(&m.items).iter().eq(up.iter().rev()), "{}", COLS[column]);
        }
        v.sort = (0, true);
        // Errors come before warnings.
        assert_eq!(v.order(&m.items), [3, 4]);
    }

    #[test]
    fn design_messages_and_everything_else_route_to_their_own_panel() {
        assert_eq!(route(Kind::Drc), Dest::Messages);
        assert_eq!(route(Kind::Erc), Dest::Messages);
        assert_eq!(route(Kind::General), Dest::Log);
        assert_eq!(route(Kind::Output), Dest::Log);
        let mut m = msgs();
        m.note(Sev::Info, Kind::Output, "", "gerbers: out/".into());
        assert_eq!(m.design_len(), 2);
        assert_eq!(m.len(), 6);
        // Clearing Messages leaves the Log and the other way round.
        m.clear(Dest::Messages);
        assert_eq!((m.design_len(), m.len()), (0, 4));
        m.note(Sev::Error, Kind::Drc, "", "x".into());
        m.clear(Dest::Log);
        assert_eq!((m.design_len(), m.len()), (1, 1));
    }

    #[test]
    fn clearing_the_log_from_its_toolbar_keeps_design_messages() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.messages = msgs();
        shell.messages.note(Sev::Info, Kind::Output, "", "gerbers: out/".into());
        let frame = |shell: &mut Shell, events| {
            let screen_rect = Some(egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 400.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| shell.log_panel(ui));
            out.textures_delta.clear();
            out
        };
        let first = frame(&mut shell, vec![]);
        let clear = first.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Clear" => Some(text.pos + text.galley.rect.center().to_vec2()),
            _ => None,
        }).expect("the Log toolbar's Clear button");
        frame(&mut shell, vec![egui::Event::PointerMoved(clear)]);
        for pressed in [true, false] {
            frame(&mut shell, vec![egui::Event::PointerButton { pos: clear, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE }]);
        }
        assert_eq!((shell.messages.len(), shell.messages.design_len()), (2, 2));
        assert!(shell.log_view.rows(&shell.messages.items).is_empty());
    }

    #[test]
    fn clearing_a_class_keeps_the_rest() {
        let mut m = msgs();
        m.clear_chip(3);
        assert_eq!(m.len(), 4);
        m.clear_chip(0);
        // The Error chip is Messages' own: the Log's error line stays.
        assert_eq!(m.items.iter().map(|m| m.no).collect::<Vec<_>>(), [1, 2, 3, 5]);
        m.clear(Dest::Messages);
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn the_rule_prefix_is_dropped_when_the_class_shows_it() {
        assert_eq!(drop_rule_prefix("NetAntennae (NetAntennae) R1.1 floats".into()), "R1.1 floats");
        assert_eq!(drop_rule_prefix("NetAntennae (NetAntennae): item 36 ends".into()), "item 36 ends");
        assert_eq!(drop_rule_prefix("Track (net A) too close".into()), "Track (net A) too close");
    }

    #[test]
    fn check_chips_count_violations_not_summary_rows() {
        let mut m = msgs();
        m.note(Sev::Info, Kind::Drc, "", "DRC finished: 1 violation(s)".into());
        m.note(Sev::Info, Kind::Erc, "", "No electrical rule violations".into());
        assert_eq!(m.items.iter().filter(|x| x.in_chip(3)).count(), 1);
        assert_eq!(m.items.iter().filter(|x| x.in_chip(4)).count(), 1);
        m.set_doc_from(3, "B.ccpcb");
        assert_eq!(m.items[2].doc, "A.ccpcb");
        assert!(m.items[3..].iter().all(|x| x.doc == "B.ccpcb"));
    }

    #[test]
    fn the_app_and_engine_count_net_antennae_under_one_rule() {
        assert_eq!(rule_class("net_antenna"), "Net Antennae");
        assert_eq!(rule_class("net_antenna"), coppercraft_engine::commands::drc_report::rule_class("net_antenna"));
        let totals = coppercraft_engine::commands::drc_report::totals(&serde_json::json!({"kinds": {"net_antenna": 1}}));
        assert_eq!(totals, vec![("Net Antennae".to_string(), 1)]);
        let mut per_rule = std::collections::BTreeMap::new();
        per_rule.insert(rule_class("net_antenna"), 1usize);
        for (class, n) in totals {
            per_rule.insert(class, n);
        }
        assert_eq!(per_rule.len(), 1, "{per_rule:?}");
        assert_eq!(per_rule.values().sum::<usize>(), 1);
    }

    #[test]
    fn the_utc_offset_comes_from_the_system_time_zone() {
        let ts = jiff::Timestamp::now();
        assert_eq!(utc_offset(), offset_for(&jiff::tz::TimeZone::system(), ts));
        assert_eq!(offset_for(&jiff::tz::TimeZone::fixed(jiff::tz::offset(9)), ts), 9 * 3600);
        assert_eq!(offset_for(&jiff::tz::TimeZone::fixed(jiff::tz::offset(-5)), ts), -5 * 3600);
    }

    #[test]
    fn the_clock_reads_time_of_day() {
        assert_eq!(clock(3 * 3600 + 5 * 60 + 9, 0), "03:05:09");
        assert_eq!(clock(1800, 10 * 3600), "10:30:00");
        assert_eq!(clock(1800, -3600), "23:30:00");
    }

    #[test]
    fn the_message_date_uses_the_same_local_day_as_the_clock() {
        assert_eq!(date(0, -3600), "1969-12-31");
        assert_eq!(date(0, 0), "1970-01-01");
        assert_eq!(date(86_399, 3600), "1970-01-02");
    }
}
