//! The Altium files behind an imported design, while it is open: a thread looks at them now and
//! then, a changed one is marked in the Projects panel, and a message says what changed on each
//! side and offers to load it.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::jobs::{Job, Update, Worker};
use super::{Shell, msgs, recovery};
use coppercraft_engine::altium_exports::{exports, holder};
use coppercraft_engine::commands::altium_reload::{OVER_ORIGINALS, altium_now, keep_copy};
use coppercraft_model::AltiumLink;
use egui::{Align, Context, Frame, Label, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How often the files are looked at. One is read only when its time or size changed, and only
/// once two looks agree, so a file Altium is still writing is left alone.
const EVERY: Duration = Duration::from_secs(2);
/// What closing the message means, true to whether Altium's files can be saved over.
const fn foot(over_originals: bool) -> &'static str {
    if over_originals {
        "Close this to carry on. The file stays marked Changed, and Save asks again before it writes over Altium's version."
    } else {
        "Close this to carry on. The file stays marked Changed.\nSaving over the Altium files is not available yet: your changes stay in the CopperCraft project."
    }
}
/// What closing it means when the files were not found.
const FOOT_MISSING: &str = "Close this to carry on. Your design is all here: only taking in changes from Altium, and writing yours into its files, need them.";
/// The rows of one side that are shown; the rest are counted.
const SHOWN: usize = 8;
/// The rows of objects that may have moved in Altium that are shown; the rest are counted.
const MOVED: usize = 12;

/// The files that are not as they were imported.
struct News {
    changed: Vec<String>,
    /// Found by the first look: they changed before the design was opened here.
    first: bool,
    /// Why there is no copy of the files as they were imported, when it could not be written.
    uncopied: Option<String>,
}

#[derive(Default)]
pub struct State {
    link: Option<AltiumLink>,
    watch: Option<Job<News>>,
    changed: Vec<String>,
    before: bool,
    /// The message is to be shown as soon as nothing is in its way.
    due: bool,
    look: Option<Job<Result<Value, String>>>,
    /// The edits when the look began.
    edits: u64,
    ask: Option<Value>,
    /// What is in the files somebody just found: the message for the link that comes with them.
    found: Option<Value>,
    /// The message is on the screen.
    open: bool,
    /// The question about objects that may have moved in Altium is open.
    moved: bool,
}

impl State {
    /// The message is on the screen.
    pub(super) fn asks(&self) -> bool {
        self.open
    }
}

type Sign = Vec<Option<(SystemTime, u64)>>;

fn watch(link: &AltiumLink, store: Option<&Path>, worker: &Worker<News>) {
    let dir = link.path.parent().unwrap_or(Path::new(""));
    let files: Vec<PathBuf> = std::iter::once(link.path.clone()).chain(link.files.keys().map(|f| dir.join(link.place(f)))).collect();
    let look = || -> Sign { files.iter().map(|f| std::fs::metadata(f).ok().and_then(|m| Some((m.modified().ok()?, m.len())))).collect() };
    let (mut read, mut last) = (None, None);
    for round in 0u64.. {
        if worker.cancelled() {
            return;
        }
        // The copy of a design that stays open is in use, however many others are imported meanwhile.
        if round % 300 == 0 && let Some(store) = store {
            link.used(store);
        }
        let now = look();
        if read.as_ref() != Some(&now) && (read.is_none() || last.as_ref() == Some(&now)) {
            let first = read.is_none();
            let differs = link.differs(&link.path);
            // One that is there and cannot be read is held by Altium: try again.
            let held = differs.missing.iter().any(|f| dir.join(link.place(f)).exists());
            if !held && look() == now {
                if let Some(store) = store.filter(|_| !differs.is_empty()) {
                    // An export put in their place is marked as taken, before Altium saves over it.
                    exports(link, store);
                }
                let uncopied = store.filter(|_| differs.is_empty()).and_then(|s| keep_copy(link, s));
                if !worker.part(News { changed: differs.changed, first, uncopied }) {
                    return;
                }
                read = Some(now.clone());
            }
        }
        last = Some(now);
        for _ in 0..10 {
            if worker.cancelled() {
                return;
            }
            std::thread::sleep(EVERY / 10);
        }
    }
}

fn file_name(f: &str) -> String {
    f.rsplit('/').next().unwrap_or(f).to_string()
}

fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or_else(String::new, |first| first.to_uppercase().chain(c).collect())
}

/// The message in words.
#[derive(Debug, PartialEq)]
struct Words {
    title: String,
    text: String,
    rows: [(&'static str, String); 3],
    /// Something was changed here since the import, or may have been.
    mine: bool,
    can_keep: bool,
    /// The objects made here that may be ones Altium's files have in another place.
    asks: usize,
}

fn words(v: &Value, before: bool, dirty: bool) -> Words {
    let list = |v: &Value| -> Vec<String> { v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
    let short = |mut all: Vec<String>| {
        let more = all.len().saturating_sub(SHOWN);
        all.truncate(SHOWN);
        if more > 0 {
            all.push(format!("and {more} more"));
        }
        if all.is_empty() { "Nothing".to_string() } else {
            // "C12 moved 3 mm, turned 90" is one of them.
            all.join(if all.iter().any(|t| t.contains(", ")) { "; " } else { ", " })
        }
    };
    let mut files: Vec<String> = list(&v["files"]).iter().map(|f| file_name(f)).collect();
    // The documents say more than the project file that lists them.
    files.sort_by_key(|f| f.to_lowercase().ends_with(".prjpcb"));
    let (title, it) = match &files[..] {
        [] => ("The Altium files were changed in Altium".into(), "They were"),
        [one] => (format!("{one} was changed in Altium"), "It was"),
        [one, other] => (format!("{one} and {other} were changed in Altium"), "They were"),
        [one, rest @ ..] => (format!("{one} and {} more files were changed in Altium", rest.len()), "They were"),
    };
    let (theirs, both, here) = (list(&v["theirs"]), list(&v["both"]), v["here"].as_array().map(|_| list(&v["here"])));
    let mine = here.as_ref().is_none_or(|h| !h.is_empty());
    let can_keep = v["can_keep"] == true;
    let asks = v["asks"].as_array().map_or(0, Vec::len);
    let unsaved = if dirty && mine { " You also have changes here that are not saved." } else { "" };
    let when = if before { "after this design was imported" } else { "while you had it open" };
    let rows = match here {
        None => {
            let why = v["why"].as_str().unwrap_or("nothing to compare with");
            [("In Altium", "Cannot be told apart from the changes here".into()), ("Here", "Cannot be told either".into()), ("Changed in both", format!("Not known: {why}"))]
        }
        Some(here) => {
            let both = match (both.is_empty(), mine) {
                (true, true) => "Nothing, so both sets of changes can be kept".into(),
                (true, false) => "Nothing".into(),
                (false, _) => both.join("\n"),
            };
            [("In Altium", short(theirs)), ("Here", short(here)), ("Changed in both", both)]
        }
    };
    Words { title, text: format!("{it} saved outside CopperCraft {when}.{unsaved}"), rows, mine, can_keep, asks }
}

fn row(ui: &mut Ui, name: &str, text: &str) {
    let t = solidcraft_theme::Tokens::get();
    ui.horizontal_top(|ui| {
        let left = ui.cursor().min.x;
        ui.add(Label::new(RichText::new(name).color(t.text_dim)).selectable(false));
        let used = ui.cursor().min.x - left;
        ui.allocate_exact_size(vec2((150.0 - used).max(0.0), 1.0), Sense::hover());
        ui.vertical(|ui| ui.add(Label::new(capital(text)).wrap()));
    });
}

fn cell(ui: &mut Ui, width: f32, words: RichText, cut: bool) {
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(width);
        let label = Label::new(words);
        ui.add(if cut { label.truncate() } else { label.wrap() });
    });
}

fn moved_table(ui: &mut Ui, rows: &[(String, String, String)]) {
    let t = solidcraft_theme::Tokens::get();
    Frame::NONE.stroke(Stroke::new(1.0, t.control_border)).corner_radius(6).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let gap = 12.0;
        let room = (ui.available_width() - 24.0).max(0.0);
        let first = room * 0.45;
        let rest = ((room - first - 2.0 * gap) / 2.0).max(0.0);
        let pad = Margin::symmetric(12, 6);
        Frame::NONE.inner_margin(pad).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (name, width) in [("Object", first), ("Here", rest), ("In Altium", rest)] {
                    cell(ui, width, RichText::new(name).color(t.text_dim), false);
                }
            });
        });
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, t.dialog_rule);
        for (i, (object, here, there)) in rows.iter().take(MOVED).enumerate() {
            let fill = if i % 2 == 1 { t.panel_header } else { egui::Color32::TRANSPARENT };
            Frame::NONE.fill(fill).inner_margin(pad).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    cell(ui, first, RichText::new(object), true);
                    cell(ui, rest, RichText::new(here), false);
                    cell(ui, rest, RichText::new(there), false);
                });
            });
        }
    });
}

fn answer_height(ui: &Ui, width: f32, title: &str, text: &str) -> f32 {
    let t = solidcraft_theme::Tokens::get();
    let height = |words: RichText| egui::WidgetText::from(words).into_galley(ui, Some(egui::TextWrapMode::Wrap), width, egui::TextStyle::Body).size().y;
    height(RichText::new(title).strong()) + ui.spacing().item_spacing.y + height(RichText::new(text).color(t.text_dim))
}

fn answer_box(ui: &mut Ui, title: &str, text: &str, height: f32) {
    let t = solidcraft_theme::Tokens::get();
    Frame::NONE.stroke(Stroke::new(1.0, t.control_border)).corner_radius(6).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(height);
        ui.add(Label::new(RichText::new(title).strong()).wrap());
        ui.add(Label::new(RichText::new(text).color(t.text_dim)).wrap());
    });
}

enum Do {
    Compare,
    /// Load Altium's version, keeping the changes here or not.
    Load(Option<bool>),
    /// Ask whether the objects made here moved in Altium.
    Ask,
}

impl Shell {
    /// Each frame: follow the design's Altium files, and show the message when it is due.
    pub(super) fn altium_window(&mut self, ctx: &Context) {
        if self.altium.link != self.session.project.altium {
            self.altium = State { link: self.session.project.altium.clone(), before: true, ask: self.altium.found.take(), edits: self.session.edits, ..Default::default() };
            self.pn.marks.set_outside(vec![]);
            if let Some(link) = self.altium.link.clone().filter(|l| l.lost.is_none() && !recovery::automated()) {
                let store = self.session.altium_originals.clone();
                self.altium.watch = Some(Job::start("Watching the Altium files", ctx, move |w| {
                    watch(&link, store.as_deref(), w);
                    News { changed: vec![], first: true, uncopied: None }
                }));
            }
        }
        while let Some(Update::Part(news)) = self.altium.watch.as_mut().and_then(Job::poll) {
            self.altium_news(news);
        }
        if let Some(done) = self.altium.look.as_mut().and_then(Job::poll_done) {
            self.altium.look = None;
            self.altium_looked(done.and_then(|v| v));
        }
        // It does not open under a drag; once open, a press is for its own buttons.
        let clear = !self.job_running() && !self.rec.asks();
        let free = clear && !ctx.input(|i| i.pointer.any_down());
        if self.altium.due && self.altium.look.is_none() && free {
            self.altium.due = false;
            let mut copy = self.session.clone();
            self.altium.edits = copy.edits;
            self.altium.look = Some(Job::start("Reading the Altium files", ctx, move |_| copy.run("project.altium_changes", json!({})).map_err(|e| e.to_string())));
        }
        self.altium.open = self.altium.ask.is_some() && clear && (self.altium.open || free);
        if self.altium.open {
            if self.altium.moved {
                self.altium_moved(ctx);
            } else {
                self.altium_message(ctx);
            }
        }
    }

    /// What a load, or the copy it needs later, warns of: once, as each load would say it again.
    pub(super) fn altium_warnings(&mut self, warnings: impl IntoIterator<Item = String>) {
        for w in warnings {
            if !self.messages.items.iter().any(|m| m.text == w) {
                self.messages.note(msgs::Sev::Warning, msgs::Kind::General, "", w).source = "Changes In Altium".into();
            }
        }
    }

    fn altium_news(&mut self, news: News) {
        self.altium_warnings(news.uncopied);
        let names: Vec<String> = news.changed.iter().map(|f| file_name(f)).collect();
        self.pn.marks.set_outside(names.clone());
        let a = &mut self.altium;
        (a.changed, a.before) = (news.changed, news.first);
        // The first look finds what a message that is already there tells.
        if !news.first {
            (a.ask, a.look, a.moved) = (None, None, false);
        }
        a.due = !names.is_empty() && !news.first;
        if !names.is_empty() {
            let when = if news.first { "after this design was imported" } else { "while it was open here" };
            let text = format!("{} changed in Altium {when}. Click Changed in the Projects panel to see what, and to load it.", names.join(", "));
            self.messages.note(msgs::Sev::Warning, msgs::Kind::General, "", text).source = "Changes In Altium".into();
        }
    }

    fn altium_looked(&mut self, got: Result<Value, String>) {
        match got {
            // The design was edited meanwhile: what is listed as changed here is out of date.
            Ok(_) if self.altium.edits != self.session.edits => self.altium.due = true,
            Ok(v) if v["state"] == "changed" || v["state"] == "missing" => {
                self.altium.ask = Some(v);
                self.altium.moved = false;
            }
            Ok(v) => {
                if let Some(why) = v["why"].as_str() {
                    self.messages.note(msgs::Sev::Warning, msgs::Kind::General, "", why.into()).source = "Changes In Altium".into();
                }
            }
            Err(e) => drop(self.messages.note(msgs::Sev::Error, msgs::Kind::General, "", e)),
        }
    }

    /// Whether there is something to say about the Altium files: they changed, or were not found.
    pub(super) fn altium_differs(&self) -> bool {
        !self.pn.marks.outside().is_empty() || self.session.project.altium.as_ref().is_some_and(|l| !l.there())
    }

    /// Ask where the Altium files are, and show what changed in them.
    fn altium_find(&mut self) {
        let Some(link) = &self.session.project.altium else { return };
        let ext = link.path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(source) = super::dialog::FileDialog::new().set_title("The Altium project this design was imported from").add_filter("Altium design", &[ext]).pick_file() else { return };
        self.altium_found_at(&source);
    }

    fn altium_found_at(&mut self, source: &Path) {
        self.engine_job("project.find_altium", json!({"source": source}), |shell, got| match got {
            Some(v) => {
                shell.altium.ask = None;
                shell.altium.moved = false;
                shell.altium.found = Some(v).filter(|v| v["state"] == "changed");
            }
            None => {
                // Why not, in place of what was asked.
                if let (Some(ask), Some(m)) = (&mut shell.altium.ask, shell.messages.items.last()) {
                    ask["why"] = json!(m.text);
                }
            }
        });
    }

    fn altium_missing(&mut self, ctx: &Context) {
        let why = self.altium.ask.as_ref().and_then(|v| v["why"].as_str()).unwrap_or_default();
        let text = capital(why) + ".";
        let mut find = false;
        let shown = Popup { id: "altium_missing", title: "The Altium files were not found", subtitle: "", size: Size::Note { width: 820, foot: FOOT_MISSING } }.show_modal(ctx, |ui, part| match part {
            Part::Body => drop(ui.add(Label::new(&text).wrap())),
            Part::Buttons => find |= main_button(ui, "Find Originals...", true).clicked(),
            Part::Status => {}
        });
        if find {
            self.altium_find();
        } else if shown.close {
            self.altium.ask = None;
            self.altium.moved = false;
        }
    }

    /// Show the message again: a click on Changed in the Projects panel.
    pub(super) fn altium_ask(&mut self) {
        let mut copy = self.session.clone();
        self.altium.edits = copy.edits;
        self.altium.moved = false;
        self.run_job("Reading the Altium files", true, move |_| copy.run("project.altium_changes", json!({})).map_err(|e| e.to_string()), |shell, got| shell.altium_looked(got.and_then(|v| v)));
    }

    fn altium_message(&mut self, ctx: &Context) {
        let Some(v) = &self.altium.ask else { return };
        if v["state"] == "missing" {
            return self.altium_missing(ctx);
        }
        let w = words(v, self.altium.before, self.session.dirty);
        let (mut act, mut close) = (None, false);
        let shown = Popup { id: "altium_changed", title: &w.title, subtitle: "", size: Size::Note { width: 820, foot: foot(OVER_ORIGINALS) } }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                ui.add(Label::new(&w.text).wrap());
                ui.add_space(6.0);
                for (i, (name, text)) in w.rows.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    row(ui, name, text);
                }
            }
            Part::Buttons => {
                // Right to left. What cannot lose work is the main one.
                if !w.mine {
                    act = main_button(ui, "Load", true).clicked().then_some(Do::Load(None)).or(act.take());
                } else {
                    if (w.can_keep || w.asks > 0) && main_button(ui, "Load And Keep My Changes", true).clicked() {
                        act = Some(if w.asks > 0 { Do::Ask } else { Do::Load(Some(true)) });
                    }
                    if button(ui, "Load Altium's, Drop Mine").clicked() {
                        act = Some(Do::Load(Some(false)));
                    }
                }
                if button(ui, "Compare").clicked() {
                    act = Some(Do::Compare);
                }
            }
            Part::Status => {}
        });
        close |= shown.close;
        if act.is_none() && !close {
            return;
        }
        if matches!(&act, Some(Do::Ask)) {
            self.altium.moved = true;
            return;
        }
        self.altium.ask = None;
        self.altium.moved = false;
        match act {
            None | Some(Do::Ask) => {}
            Some(Do::Load(keep)) => {
                let params = keep.map_or_else(|| json!({}), |k| json!({"keep": k}));
                self.engine_start("project.reload_altium", params);
            }
            Some(Do::Compare) => {
                let label = format!("{} in Altium", self.altium.changed.iter().map(|f| file_name(f)).collect::<Vec<_>>().join(", "));
                let (project, who, store) = (self.session.project.clone(), holder(&self.session), self.session.altium_originals.clone());
                self.run_job("Reading the Altium files", true, move |_| altium_now(&project, &who, store.as_deref()).map_err(|e| e.to_string()), move |shell, got| match got.and_then(|p| p) {
                    Ok(from) => shell.compare_with(label, from),
                    Err(e) => drop(shell.messages.note(msgs::Sev::Error, msgs::Kind::General, "", e)),
                });
            }
        }
    }

    /// Whether objects made here are in another place in Altium's files, and where to load them.
    fn altium_moved(&mut self, ctx: &Context) {
        let Some(v) = &self.altium.ask else { return };
        let rows: Vec<(String, String, String)> = v["asks"].as_array().into_iter().flatten().map(|a| {
            let text = |k: &str| a[k].as_str().unwrap_or_default().to_string();
            match a["document"].as_str() {
                Some(d) => (capital(d), "Changed here".into(), "Changed there too".into()),
                None => (text("object"), text("here"), text("there")),
            }
        }).collect();
        // Of a document it is not known whether anything in it moved.
        let documents = v["asks"].as_array().is_some_and(|a| a.iter().any(|a| a["document"].is_string()));
        let body = if documents {
            "Altium's files have some of what was changed here before that export, but not all.".to_string()
        } else if rows.len() == 1 {
            "This object was made here and is in a different place in Altium's files.".to_string()
        } else {
            format!("These {} objects were made here and are in a different place in Altium's files.", rows.len())
        };
        let taken = if documents {
            "What differs from that export was changed in Altium, and is taken."
        } else if rows.len() == 1 {
            "Altium's place is taken. The object is there once."
        } else {
            "Altium's place is taken. Each object is there once."
        };
        let both = if documents {
            "What was changed here is kept beside Altium's changes. If both changed the same thing, nothing is loaded and it is named."
        } else {
            "Both are kept: the one made here and the one in Altium's files."
        };
        let yes = if documents { "Yes, Take Altium's Changes" } else { "Yes, They Moved" };
        let (mut act, mut close) = (None, false);
        let shown = Popup { id: "altium_moved", title: "Load Changes From Altium", subtitle: "Keeping the changes made here", size: Size::Note { width: 820, foot: "" } }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                let t = solidcraft_theme::Tokens::get();
                Frame::NONE.fill(t.file_surface.lerp_to_gamma(t.warning, 0.18)).corner_radius(7).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(Label::new(RichText::new("Was your last export copied over the Altium files before they were changed there?").strong()).wrap());
                    ui.add(Label::new(RichText::new(&body).color(t.text_dim)).wrap());
                });
                ui.add_space(12.0);
                moved_table(ui, &rows);
                if rows.len() > MOVED {
                    ui.add(Label::new(format!("and {} more", rows.len() - MOVED)));
                }
                ui.add_space(12.0);
                let width = ((ui.available_width() - 12.0) / 2.0).max(0.0);
                let inner = (width - 30.0).max(0.0);
                let height = answer_height(ui, inner, "Yes, I copied it over", taken).max(answer_height(ui, inner, "No, I did not", both));
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for (title, text) in [("Yes, I copied it over", taken), ("No, I did not", both)] {
                        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| answer_box(ui, title, text, height));
                    }
                });
            }
            Part::Buttons => {
                if main_button(ui, yes, true).clicked() {
                    act = Some(true);
                }
                if button(ui, "No, Keep Both").clicked() {
                    act = Some(false);
                }
                if button(ui, "Cancel").clicked() {
                    close = true;
                }
            }
            Part::Status => drop(ui.label("Undo takes the whole load back.")),
        });
        close |= shown.close;
        if shown.enter && act.is_none() && !close {
            act = Some(true);
        }
        if let Some(from_export) = act {
            self.altium.ask = None;
            self.altium.moved = false;
            self.engine_start("project.reload_altium", json!({"keep": true, "from_export": from_export}));
        } else if close {
            self.altium.moved = false;
        }
    }
}

#[cfg(test)]
#[path = "altium_watch_tests.rs"]
mod tests;
