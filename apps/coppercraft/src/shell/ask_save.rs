//! The Save window for a project that came from KiCad files: save into those files, or make a
//! CopperCraft project. Nothing is written here; the answer goes back to the caller.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::Shell;
use coppercraft_engine::Session;
use coppercraft_ui::panel_rows::lit;
use egui::{Align, CursorIcon, Label, Layout, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;
use std::path::{Path, PathBuf};

/// What the user chose for a project from KiCad files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    IntoKicad,
    Convert,
    Cancel,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    IntoKicad,
    Convert,
}

impl Choice {
    fn answer(self) -> Answer {
        match self {
            Choice::IntoKicad => Answer::IntoKicad,
            Choice::Convert => Answer::Convert,
        }
    }
}

/// What to do after the save, told whether it was done.
type Then = Box<dyn FnOnce(&mut Shell, bool)>;

/// State kept for the Save window and the answer given in this session.
#[derive(Default)]
pub struct State {
    pub(in crate::shell) open: bool,
    pub(in crate::shell) answered: Option<bool>,
    answer_path: Option<PathBuf>,
    answer_project: Option<u64>,
    epoch: u64,
    asked_path: Option<PathBuf>,
    asked_project: Option<u64>,
    asked_load: u64,
    project: String,
    backup: PathBuf,
    choice: Option<Choice>,
    pub(in crate::shell) then: Option<Then>,
}

impl State {
    #[cfg(test)]
    fn opened() -> Self {
        Self { open: true, answered: None, answer_path: None, answer_project: None, epoch: 0, asked_path: None, asked_project: None, asked_load: 0, project: "Demo".into(), backup: PathBuf::from("/tmp/cc-backups"), choice: None, then: None }
    }

    /// The answer, when it was given for this project's KiCad files.
    pub(in crate::shell) fn answer_for(&self, s: &Session) -> Option<bool> {
        let path = s.project.kicad.as_ref().map(|k| k.path.as_path());
        if self.answered.is_some() && self.answer_path.as_deref() == path && self.answer_project == Some(s.project_replacement()) { self.answered } else { None }
    }

    /// Open a new question, so an older save finishing later cannot answer for it.
    fn begin(&mut self, s: &Session, backup: PathBuf, project: String, then: Option<Then>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.open = true;
        self.answered = None;
        self.answer_path = None;
        self.answer_project = None;
        self.asked_path = s.project.kicad.as_ref().map(|k| k.path.clone());
        self.asked_project = Some(s.project_replacement());
        self.asked_load = s.project_generation();
        self.project = project;
        self.backup = backup;
        self.choice = None;
        self.then = then;
    }

    /// Whether the question is still for the project and load that is open now.
    fn asked_here(&self, s: &Session) -> bool {
        let path = s.project.kicad.as_ref().map(|k| k.path.as_path());
        self.asked_path.as_deref() == path && self.asked_project == Some(s.project_replacement()) && self.asked_load == s.project_generation()
    }

    /// Close the question, dropping its pending choice and handing back any caller still waiting.
    fn close(&mut self) -> Option<Then> {
        self.open = false;
        self.answered = None;
        self.answer_path = None;
        self.answer_project = None;
        self.asked_path = None;
        self.asked_project = None;
        self.asked_load = 0;
        self.choice = None;
        self.then.take()
    }

    /// A project was loaded fresh: forget the old answer, close any prompt for it and hand back its caller.
    fn forget(&mut self) -> Option<Then> {
        self.epoch = self.epoch.wrapping_add(1);
        self.close()
    }

    /// Remember consent only when the save succeeded for the same KiCad project that was asked about.
    fn confirm(&mut self, current_path: Option<&Path>, current_project: u64, asked_path: &Path, asked_project: u64, epoch: u64) {
        if self.epoch == epoch && current_project == asked_project && current_path == Some(asked_path) {
            self.answered = Some(true);
            self.answer_path = Some(asked_path.to_path_buf());
            self.answer_project = Some(asked_project);
        }
    }

    /// Draw the window; what the user chose, if anything.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Answer> {
        if !self.open {
            return None;
        }
        let mut act = None;
        if !egui::Popup::is_any_open(ctx) {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)) {
                self.step(true);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                self.step(false);
            }
        }
        let project = self.project.clone();
        let popup = Popup { id: "ask_save", title: "Save", subtitle: &project, size: Size::Small };
        let shown = popup.show_modal(ctx, |ui, part| match part {
            Part::Body => self.body(ui),
            Part::Buttons => self.buttons(ui, &mut act),
            Part::Status => {}
        });
        if act.is_some() {
            return act;
        }
        if shown.enter {
            return self.choice.map(Choice::answer);
        }
        shown.close.then_some(Answer::Cancel)
    }

    fn step(&mut self, down: bool) {
        self.choice = Some(match (self.choice, down) {
            (None, true) => Choice::IntoKicad,
            (None, false) => Choice::Convert,
            (Some(Choice::IntoKicad), true) => Choice::Convert,
            (Some(Choice::Convert), false) => Choice::IntoKicad,
            (Some(c), _) => c,
        });
    }

    fn body(&mut self, ui: &mut Ui) {
        let t = Tokens::get();
        let (backup, full) = backup_words(&self.backup, std::env::home_dir().as_deref());
        if choice_row(ui, self.choice == Some(Choice::IntoKicad), "Save into the KiCad files", &backup, Some(&full)) {
            self.choice = Some(Choice::IntoKicad);
        }
        if choice_row(ui, self.choice == Some(Choice::Convert), "Make a CopperCraft project", "Your KiCad files stay as they are.", None) {
            self.choice = Some(Choice::Convert);
        }
        ui.add_space(4.0);
        ui.add(Label::new(RichText::new("Asked once for each project while it is open.").color(t.text_dim)).wrap());
    }

    fn buttons(&self, ui: &mut Ui, act: &mut Option<Answer>) {
        if main_button(ui, "Continue", self.choice.is_some()).clicked()
            && let Some(choice) = self.choice
        {
            *act = Some(choice.answer());
        }
        if button(ui, "Cancel").clicked() {
            *act = Some(Answer::Cancel);
        }
    }
}

/// The backup note shown with the home folder as `~`, and its full location for hover.
fn backup_words(backup: &Path, home: Option<&Path>) -> (String, String) {
    let full = format!("A backup of them is made first, in {}.", backup.display());
    let shown = format!("A backup of them is made first, in {}.", super::export_window::tilde(backup, home));
    (shown, full)
}

/// A row with a radio mark, a title and what the choice means, as tall as wrapped text needs. True when clicked.
fn choice_row(ui: &mut Ui, selected: bool, title: &str, about: &str, full: Option<&str>) -> bool {
    let t = Tokens::get();
    let width = ui.available_width();
    let words_width = (width - 48.0).max(0.0);
    let height = |words: RichText| egui::WidgetText::from(words).into_galley(ui, Some(egui::TextWrapMode::Wrap), words_width, egui::TextStyle::Body).size().y;
    let content = 9.0 + height(RichText::new(title).strong().color(t.text)) + 2.0 + height(RichText::new(about).color(t.text_dim)) + 9.0;
    let (rect, r) = ui.allocate_exact_size(vec2(width, content.max(64.0)), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, title));
    lit(ui, &r, selected, 8.0);
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, if selected { t.accent } else { t.dialog_rule }), StrokeKind::Inside);
    let dot = pos2(rect.left() + 18.0, rect.center().y);
    ui.painter().circle_stroke(dot, 6.0, Stroke::new(1.4, if selected { t.accent } else { t.text_dim }));
    if selected {
        ui.painter().circle_filled(dot, 3.0, t.accent);
    }
    let words = egui::Rect::from_min_max(pos2(rect.left() + 36.0, rect.top()), pos2(rect.right() - 12.0, rect.bottom()));
    let mut words_ui = ui.new_child(UiBuilder::new().max_rect(words).layout(Layout::top_down(Align::Min)));
    words_ui.spacing_mut().item_spacing.y = 2.0;
    words_ui.add_space(9.0);
    words_ui.add(Label::new(RichText::new(title).strong().color(t.text)).selectable(false).wrap());
    let about_r = words_ui.add(Label::new(RichText::new(about).color(t.text_dim)).selectable(false).wrap());
    if let Some(full) = full {
        about_r.on_hover_text(full);
    }
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let clicked = r.clicked();
    if clicked {
        r.surrender_focus();
    }
    clicked
}

/// True only for a project from KiCad files, with no `.ccprj`, that has no answer yet.
pub fn must_ask(from_kicad: bool, has_project_file: bool, answered: Option<bool>) -> bool {
    from_kicad && !has_project_file && answered.is_none()
}

impl Shell {
    /// A project was loaded fresh: close any Save prompt left for the old one and tell its caller.
    pub(super) fn ask_save_forget(&mut self) {
        let then = self.ask_save.forget();
        if let Some(then) = then {
            then(self, false);
        }
    }

    /// Open the Save window for a project from KiCad files, unless it has been answered for.
    pub(super) fn ask_save_open(&mut self, backup: PathBuf, then: Option<Then>) {
        let from_kicad = self.session.came_from_kicad();
        let has_project_file = super::convert::has_project_file(&self.session);
        if must_ask(from_kicad, has_project_file, self.ask_save.answer_for(&self.session)) {
            let prev = self.ask_save.then.take();
            let project = self.session.project.name.clone();
            self.ask_save.begin(&self.session, backup, project, then);
            if let Some(prev) = prev {
                prev(self, false);
            }
        } else if let Some(then) = then {
            then(self, false);
        }
    }

    pub(super) fn ask_save_window(&mut self, ctx: &egui::Context) {
        if !self.ask_save.open {
            return;
        }
        if !self.ask_save.asked_here(&self.session) {
            let then = self.ask_save.close();
            if let Some(then) = then {
                then(self, false);
            }
            return;
        }
        if !must_ask(self.session.came_from_kicad(), super::convert::has_project_file(&self.session), self.ask_save.answer_for(&self.session)) {
            self.ask_save.open = false;
            if let Some(then) = self.ask_save.then.take() {
                then(self, false);
            }
            return;
        }
        let Some(answer) = self.ask_save.show(ctx) else { return };
        self.ask_save.open = false;
        let then = self.ask_save.then.take();
        match answer {
            Answer::IntoKicad => {
                let target = self.session.project.kicad.as_ref().map(|k| k.path.clone());
                let project = self.session.project_replacement();
                let epoch = self.ask_save.epoch;
                self.save_kicad_files(move |shell, saved| {
                    if saved && let Some(path) = target.as_deref() {
                        let current = shell.session.project.kicad.as_ref().map(|k| k.path.clone());
                        let replacement = shell.session.project_replacement();
                        shell.ask_save.confirm(current.as_deref(), replacement, path, project, epoch);
                    }
                    if let Some(then) = then {
                        then(shell, saved);
                    }
                });
            }
            Answer::Convert => {
                self.convert_open();
                if let Some(then) = then {
                    then(self, false);
                }
            }
            Answer::Cancel => {
                if let Some(then) = then {
                    then(self, false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::popout::fake;
    use egui::{Event, Key, Modifiers, Pos2, Rect, vec2};
    use serde_json::json;

    fn frame(ctx: &egui::Context, w: &mut State, events: Vec<Event>) -> (Option<Answer>, Vec<(String, Rect)>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut act = None;
        let out = ctx.run_ui(input, |ui| act = w.show(ui.ctx()));
        let mut out = out;
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect();
        (act, texts)
    }

    fn warm(ctx: &egui::Context, w: &mut State) -> Vec<(String, Rect)> {
        frame(ctx, w, vec![]);
        frame(ctx, w, vec![]).1
    }

    fn layout_at(ctx: &egui::Context, state: &mut State, screen: egui::Vec2) -> (Vec<(String, Rect, Rect)>, Vec<Rect>) {
        fn walk(shape: &egui::Shape, clip: Rect, texts: &mut Vec<(String, Rect, Rect)>, cards: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Text(t) => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    texts.push((t.galley.text().to_string(), r, r.intersect(clip)));
                }
                egui::Shape::Rect(rect) if rect.corner_radius.nw == 8 && rect.stroke.width > 0.0 => cards.push(rect.rect),
                egui::Shape::Vec(v) => for shape in v { walk(shape, clip, texts, cards) },
                _ => {}
            }
        }
        let screen = Rect::from_min_size(Pos2::ZERO, screen);
        let mut texts = vec![];
        let mut cards = vec![];
        for _ in 0..4 {
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| drop(state.show(ui.ctx())));
            out.textures_delta.clear();
            texts.clear();
            cards.clear();
            for c in &out.shapes {
                walk(&c.shape, c.clip_rect.intersect(screen), &mut texts, &mut cards);
            }
        }
        cards.sort_by(|a, b| a.top().total_cmp(&b.top()));
        (texts, cards)
    }

    fn key(key: Key) -> Vec<Event> {
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    }

    fn click(ctx: &egui::Context, w: &mut State, text: &str) -> Option<Answer> {
        let seen = warm(ctx, w);
        let at = seen.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("missing {text:?} in {seen:?}")).1.center();
        let mut got = None;
        for events in fake::click(at) {
            got = frame(ctx, w, events).0.or(got);
        }
        got
    }

    #[test]
    fn continue_does_nothing_until_a_choice_is_made() {
        let ctx = egui::Context::default();
        let mut w = State::opened();
        assert_eq!(click(&ctx, &mut w, "Continue"), None, "no choice yet");
        assert_eq!(w.choice, None);
        assert_eq!(click(&ctx, &mut w, "Make a CopperCraft project"), None);
        assert_eq!(w.choice, Some(Choice::Convert));
        assert_eq!(click(&ctx, &mut w, "Continue"), Some(Answer::Convert));
    }

    #[test]
    fn each_choice_gives_its_answer() {
        for (text, want) in [("Save into the KiCad files", Answer::IntoKicad), ("Make a CopperCraft project", Answer::Convert)] {
            let ctx = egui::Context::default();
            let mut w = State::opened();
            assert_eq!(click(&ctx, &mut w, text), None);
            assert_eq!(click(&ctx, &mut w, "Continue"), Some(want), "{text}");
        }
    }

    #[test]
    fn enter_esc_and_the_arrow_keys_work() {
        let ctx = egui::Context::default();
        let mut w = State::opened();
        warm(&ctx, &mut w);
        assert_eq!(frame(&ctx, &mut w, key(Key::Enter)).0, None, "no choice yet");
        frame(&ctx, &mut w, key(Key::ArrowDown));
        assert_eq!(frame(&ctx, &mut w, key(Key::Enter)).0, Some(Answer::IntoKicad));
        frame(&ctx, &mut w, key(Key::ArrowDown));
        assert_eq!(frame(&ctx, &mut w, key(Key::Enter)).0, Some(Answer::Convert));
        frame(&ctx, &mut w, key(Key::ArrowUp));
        assert_eq!(frame(&ctx, &mut w, key(Key::Enter)).0, Some(Answer::IntoKicad));

        let mut w = State::opened();
        warm(&ctx, &mut w);
        assert_eq!(frame(&ctx, &mut w, key(Key::Escape)).0, Some(Answer::Cancel));
        assert_eq!(click(&ctx, &mut w, "Cancel"), Some(Answer::Cancel));
    }

    #[test]
    fn the_window_shows_both_choices_and_the_note() {
        let ctx = egui::Context::default();
        let mut w = State::opened();
        let texts = warm(&ctx, &mut w);
        for want in [
            "Save",
            "Demo",
            "Save into the KiCad files",
            "A backup of them is made first, in /tmp/cc-backups.",
            "Make a CopperCraft project",
            "Your KiCad files stay as they are.",
            "Asked once for each project while it is open.",
            "Continue",
            "Cancel",
        ] {
            assert!(texts.iter().any(|t| t.0 == want), "missing {want:?} in {texts:?}");
        }
    }

    #[test]
    fn backup_words_hide_the_home_name_and_keep_the_full_location() {
        let home = Path::new("/Users/alexandria");
        let backup = home.join("Library").join("Application Support").join("CopperCraft").join("kicad-backups");
        let (shown, full) = backup_words(&backup, Some(home));
        let short = Path::new("~").join("Library").join("Application Support").join("CopperCraft").join("kicad-backups").display().to_string();
        assert!(shown.contains(&short), "{shown}");
        assert!(!shown.contains("alexandria"), "{shown}");
        assert!(full.contains(&backup.display().to_string()), "{full}");
        let outside = Path::new("/tmp/cc-backups");
        let plain = format!("A backup of them is made first, in {}.", outside.display());
        let (shown, full) = backup_words(outside, Some(home));
        assert_eq!(shown, plain);
        assert_eq!(full, plain);
    }

    #[test]
    fn the_choices_leave_gaps_and_wrap_long_backup_paths_without_clipping() {
        let long = Path::new("/Users/alexandria/Library/Application Support/CopperCraft/Store/kicad-backups");
        let backup_about = format!("A backup of them is made first, in {}.", long.display());
        for (width, height) in [(1600.0, 1000.0), (520.0, 800.0), (360.0, 720.0)] {
            let ctx = egui::Context::default();
            let mut state = State::opened();
            state.backup = long.to_path_buf();
            let (texts, cards) = layout_at(&ctx, &mut state, vec2(width, height));
            assert_eq!(state.choice, None, "nothing starts selected at {width} x {height}");
            assert_eq!(cards.len(), 2, "two choice borders at {width} x {height}: {cards:?}");
            let touch = cards[1].top() - cards[0].bottom();
            assert!(touch >= 7.0, "the choice borders touch at {width} x {height}: {cards:?}");
            let text = |want: &str| {
                let found = texts.iter().find(|t| t.0 == want).unwrap_or_else(|| panic!("missing {want:?} at {width} x {height}: {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>()));
                assert!(found.2.expand(1.0).contains_rect(found.1), "{want:?} is clipped at {width} x {height}: {:?} in {:?}", found.1, found.2);
                found.1
            };
            for want in [
                "Save into the KiCad files",
                backup_about.as_str(),
                "Make a CopperCraft project",
                "Your KiCad files stay as they are.",
                "Asked once for each project while it is open.",
            ] {
                text(want);
            }
            let saved = text("Save into the KiCad files");
            let backup = text(&backup_about);
            let convert = text("Make a CopperCraft project");
            let stay = text("Your KiCad files stay as they are.");
            let note = text("Asked once for each project while it is open.");
            assert!(cards[0].expand(1.0).contains_rect(backup), "the backup note leaves its option at {width} x {height}: {backup:?} in {:?}", cards[0]);
            assert!(cards[1].expand(1.0).contains_rect(stay), "the second option's note leaves its border at {width} x {height}: {stay:?} in {:?}", cards[1]);
            assert!(saved.top() >= cards[0].top() && saved.bottom() <= backup.top(), "the first option's text overlaps at {width} x {height}");
            assert!(convert.bottom() <= stay.top() && stay.bottom() <= cards[1].bottom(), "the second option's text overlaps at {width} x {height}");
            assert!(note.top() >= cards[1].bottom() + 8.0, "the note sits on the second option at {width} x {height}: {note:?} vs {:?}", cards[1]);
            for (i, a) in texts.iter().enumerate() {
                for b in &texts[i + 1..] {
                    let both = a.1.intersect(b.1);
                    assert!(both.width() < 1.0 || both.height() < 1.0 || !both.is_positive(), "{:?} is drawn over {:?} at {width} x {height}: {both:?}", b.0, a.0);
                }
            }
        }
    }

    #[test]
    fn opening_asks_nothing_of_a_project_that_did_not_come_from_kicad() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.ask_save_open(PathBuf::from("/tmp/cc-backups"), None);
        assert!(!shell.ask_save.open);
    }

    #[test]
    fn must_ask_only_for_a_new_project_from_kicad() {
        for from_kicad in [false, true] {
            for has_project_file in [false, true] {
                for answered in [None, Some(true), Some(false)] {
                    assert_eq!(must_ask(from_kicad, has_project_file, answered), from_kicad && !has_project_file && answered.is_none(), "{:?}", (from_kicad, has_project_file, answered));
                }
            }
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-ask-save-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn kicad_project(dir: &std::path::Path, name: &str) -> PathBuf {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "Rev 1"})).unwrap();
        s.run("export.kicad", json!({"dir": dir, "name": name})).unwrap();
        // As KiCad 10 leaves them: an export is in KiCad 9's format, which can't be saved back.
        for (end, version) in [("kicad_pcb", "20260206"), ("kicad_sch", "20260306")] {
            let file = dir.join(format!("{name}.{end}"));
            if let Ok(text) = std::fs::read_to_string(&file) {
                let at = text.find("(version ").expect("a version") + 9;
                std::fs::write(&file, format!("{}{version}{}", &text[..at], &text[at + 8..])).unwrap();
            }
        }
        dir.join(format!("{name}.kicad_pro"))
    }

    fn kicad_shell(ctx: &egui::Context, root: &std::path::Path, name: &str) -> Shell {
        let from = kicad_project(&root.join(name), name);
        let mut shell = Shell::new(ctx, None);
        shell.session.run("project.import_kicad", json!({"path": from})).unwrap();
        shell.session.altium_originals = Some(root.join("store"));
        shell
    }

    fn edit(s: &mut coppercraft_engine::Session) {
        let (id, at) = s.project.boards[0].items.iter().find_map(|i| match &i.kind {
            coppercraft_model::pcb::Kind::Text(t) => Some((i.id.0, t.at)),
            _ => None,
        }).expect("the board text");
        s.run("pcb.text.set", json!({"items": [{"in": "board", "board": 0, "id": id}], "x": at.x + 1_000_000})).unwrap();
    }

    fn files(dir: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        fn walk(root: &std::path::Path, at: &std::path::Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.insert(path.strip_prefix(root).unwrap().to_string_lossy().into_owned(), std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn shell_frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| shell.ask_save_window(ui.ctx()));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect()
    }

    fn shell_click(ctx: &egui::Context, shell: &mut Shell, text: &str) {
        shell_frame(ctx, shell, vec![]);
        let seen = shell_frame(ctx, shell, vec![]);
        let at = seen.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("missing {text:?} in {seen:?}")).1.center();
        for events in fake::click(at) {
            shell_frame(ctx, shell, events);
        }
    }

    fn save_escape(ctx: &egui::Context, shell: &mut Shell) {
        shell_frame(ctx, shell, vec![]);
        shell_frame(ctx, shell, vec![]);
        let events = vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        shell_frame(ctx, shell, events);
    }

    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn hear_save(shell: &mut Shell) -> std::rc::Rc<std::cell::Cell<Option<bool>>> {
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        heard
    }

    fn continue_into_kicad(ctx: &egui::Context, shell: &mut Shell) {
        shell_click(ctx, shell, "Save into the KiCad files");
        shell_click(ctx, shell, "Continue");
    }

    fn save_into_kicad(ctx: &egui::Context, shell: &mut Shell) -> bool {
        let heard = hear_save(shell);
        assert!(shell.ask_save.open, "the Save window opens");
        continue_into_kicad(ctx, shell);
        finish(ctx, shell);
        assert!(heard.get() != Some(false), "not saved: {} {:?}", shell.notice, shell.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
        heard.get().expect("the caller heard the result")
    }

    #[test]
    fn save_opens_the_window_and_writes_nothing() {
        let root = temp("open");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the Save window opened");
        assert!(!shell.job_running(), "nothing was written");
        assert_eq!(heard.get(), None, "the caller is still waiting");
        assert_eq!(files(&root), before, "the KiCad files are untouched");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancel_writes_nothing_and_tells_the_caller() {
        let root = temp("cancel");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        shell_click(&ctx, &mut shell, "Cancel");
        assert!(!shell.ask_save.open);
        assert!(!shell.job_running());
        assert_eq!(heard.get(), Some(false));
        assert_eq!(files(&root), before, "the KiCad files are untouched");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn escape_writes_nothing_and_tells_the_caller() {
        let root = temp("escape");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the Save window opens");
        let _ = super::super::dialog::take_log();
        save_escape(&ctx, &mut shell);
        assert!(!shell.ask_save.open, "Esc closes the Save window");
        assert!(!shell.job_running(), "nothing was written");
        assert_eq!(heard.get(), Some(false), "the caller hears it was not saved");
        assert_eq!(files(&root), before, "the KiCad files are untouched");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "Esc records no answer");
        assert!(shell.session.dirty, "the project is still unsaved");
        let log = super::super::dialog::take_log();
        assert!(!log.iter().any(|l| l.starts_with("save:")), "no native Save As picker opened: {log:?}");
        shell.dispatch("app.save");
        assert!(shell.ask_save.open, "the next default Save asks again");
        assert_eq!(files(&root), before, "asking again wrote nothing");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn confirm_frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
        fake::pass(ctx, events, |ui| shell.confirm_window(ui.ctx())).0
    }

    fn confirm_click(ctx: &egui::Context, shell: &mut Shell, button: &str) {
        confirm_frame(ctx, shell, vec![]);
        let seen = confirm_frame(ctx, shell, vec![]);
        let at = seen.iter().find(|t| t.0 == button).unwrap_or_else(|| panic!("missing {button:?} in {seen:?}")).1.center();
        for events in fake::click(at) {
            confirm_frame(ctx, shell, events);
        }
    }

    #[test]
    fn a_file_kicad_has_open_waits_for_save_anyway() {
        let root = temp("open-lock");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let lock = root.join("A/~A.kicad_pcb.lck");
        std::fs::write(&lock, "").unwrap();
        let before = files(&root);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), None, "the save waits for the open file's answer");
        assert_eq!(shell.asking(), Some("KiCad Files Are Open"));
        confirm_frame(&ctx, &mut shell, vec![]);
        let seen = confirm_frame(&ctx, &mut shell, vec![]);
        assert!(seen.iter().any(|t| t.0.contains("A.kicad_pcb")), "{seen:?}");
        assert!(seen.iter().any(|t| t.0 == "Save Anyway"), "{seen:?}");
        assert!(!seen.iter().any(|t| t.0.contains("even_if_open")), "a parameter name is shown to the person: {seen:?}");
        assert_eq!(files(&root), before, "nothing was written while asking");
        confirm_click(&ctx, &mut shell, "Cancel");
        assert_eq!(heard.get(), Some(false), "Cancel does not save");
        assert_eq!(files(&root), before, "Cancel wrote nothing");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "Cancel records no answer");

        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window asks again");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(shell.asking(), Some("KiCad Files Are Open"));
        confirm_click(&ctx, &mut shell, "Save Anyway");
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "Save Anyway saves");
        assert_ne!(files(&root), before, "the KiCad files were written");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn locks_on_two_files_are_listed_and_esc_cancels_the_question() {
        let root = temp("open-locks");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        shell.session.run("pcb.impedance.profile", json!({"name": "50R", "target": 50})).unwrap();
        for name in ["A.kicad_pcb", "A.ccset"] {
            std::fs::write(root.join("A").join(format!("~{name}.lck")), "").unwrap();
        }
        let before = files(&root);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), None, "the save waits for the open files' answer");
        assert_eq!(shell.asking(), Some("KiCad Files Are Open"));
        confirm_frame(&ctx, &mut shell, vec![]);
        let seen = confirm_frame(&ctx, &mut shell, vec![]);
        for want in ["A.kicad_pcb", "A.ccset", "their lock files", "close them in KiCad", "Save Anyway"] {
            assert!(seen.iter().any(|t| t.0.contains(want)), "{want} in {seen:?}");
        }
        assert!(!seen.iter().any(|t| t.0.contains("even_if_open")), "a parameter name is shown to the person: {seen:?}");
        let key = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        confirm_frame(&ctx, &mut shell, vec![key]);
        assert_eq!(shell.asking(), None, "Esc closes the question");
        assert_eq!(heard.get(), Some(false), "Esc does not save");
        assert_eq!(files(&root), before, "Esc wrote nothing");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "Esc records no answer");

        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window asks again");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(shell.asking(), Some("KiCad Files Are Open"));
        confirm_click(&ctx, &mut shell, "Save Anyway");
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "Save Anyway saves");
        assert_ne!(files(&root), before, "the KiCad files were written");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_into_the_kicad_files_writes_them_and_tells_the_caller() {
        let root = temp("kicad");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let old_board = std::fs::read(root.join("A/A.kicad_pcb")).unwrap();
        let before = files(&root);
        assert!(save_into_kicad(&ctx, &mut shell));
        assert!(!shell.ask_save.open);
        assert_ne!(files(&root), before, "the KiCad files were written");
        let backup = files(&root.join("store").join(coppercraft_model::altium_link::KICAD_BACKUPS));
        assert!(backup.values().any(|b| b == &old_board), "the old board is in the backup");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_save_does_not_ask_again() {
        let root = temp("second");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        assert!(save_into_kicad(&ctx, &mut shell));
        edit(&mut shell.session);
        let before = files(&root);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(!shell.ask_save.open, "the second Save does not ask");
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true));
        assert_ne!(files(&root), before, "the second Save wrote the KiCad files");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_changed_file_refusal_asks_again_and_a_confirmed_save_is_remembered() {
        let root = temp("changed-refusal");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens");
        assert_eq!(heard.get(), None);
        assert_eq!(files(&root), before, "nothing is written before consent");
        let board = root.join("A/A.kicad_pcb");
        let original = std::fs::read(&board).unwrap();
        let mut changed = original.clone();
        changed.extend_from_slice(b"\n");
        std::fs::write(&board, &changed).unwrap();
        let on_disk = files(&root);
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(false), "the changed file refuses the save");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "a refusal records no consent");
        assert_eq!(files(&root), on_disk, "the changed file is not written over");
        std::fs::write(&board, &original).unwrap();
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "Save asks again after the refusal");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the refusal left no answer");
        assert_eq!(heard.get(), None, "the new caller waits for the answer");
        assert_eq!(files(&root), before, "asking again writes nothing");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "the confirmed save succeeds");
        assert_eq!(shell.ask_save.answer_for(&shell.session), Some(true), "consent is for this project");
        assert_ne!(files(&root), before, "the KiCad files were written");
        edit(&mut shell.session);
        let heard = hear_save(&mut shell);
        assert!(!shell.ask_save.open, "a confirmed session does not ask again");
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "the next Save writes the KiCad files");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_busy_refusal_asks_again_and_writes_nothing() {
        let root = temp("busy-refusal");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens");
        let (release, wait) = std::sync::mpsc::channel::<()>();
        assert!(shell.start_job("Checking Design Rules", false, move |_| wait.recv().is_ok(), |_, _| {}));
        continue_into_kicad(&ctx, &mut shell);
        assert!(shell.job_running(), "the other task is still running");
        assert_eq!(heard.get(), Some(false), "the busy save tells its caller");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "a busy refusal records no consent");
        assert_eq!(files(&root), before, "nothing was written");
        assert!(shell.messages.last().is_some_and(|m| m.contains("still running")), "{:?}", shell.messages.last());
        release.send(()).unwrap();
        finish(&ctx, &mut shell);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "Save asks again after the busy refusal");
        assert_eq!(heard.get(), None);
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the busy refusal left no answer");
        assert_eq!(files(&root), before, "asking again writes nothing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_backup_failure_asks_again_and_writes_nothing() {
        let root = temp("backup-refusal");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens");
        std::fs::write(root.join("store"), "not a folder").unwrap();
        let blocked = files(&root);
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(false), "the backup failure refuses the save");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "a backup refusal records no consent");
        assert_eq!(files(&root), blocked, "no original was written");
        std::fs::remove_file(root.join("store")).unwrap();
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "Save asks again after the backup failure");
        assert_eq!(heard.get(), None);
        assert_eq!(files(&root), before, "asking again writes nothing");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "the retry succeeds");
        assert_eq!(shell.ask_save.answer_for(&shell.session), Some(true));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_delayed_success_does_not_carry_consent_to_another_project() {
        let root = temp("delayed-switch");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        shell.jobs.wait_not_at_all();
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens");
        continue_into_kicad(&ctx, &mut shell);
        assert!(shell.job_running(), "the save is still running in the background");
        let from = kicad_project(&root.join("B"), "B");
        let before_b = files(&root.join("B"));
        shell.session.run("project.import_kicad", json!({"path": from})).unwrap();
        edit(&mut shell.session);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "the first save finished");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the first project's consent does not transfer to B");
        let heard_b = hear_save(&mut shell);
        assert!(shell.ask_save.open, "B asks for itself");
        assert_eq!(heard_b.get(), None);
        assert_eq!(files(&root.join("B")), before_b, "B's files are untouched before consent");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_explicit_fresh_load_asks_again_for_the_same_kicad_project() {
        let root = temp("fresh-load");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        assert!(save_into_kicad(&ctx, &mut shell), "the first save confirms the KiCad files");
        assert_eq!(shell.ask_save.answer_for(&shell.session), Some(true));
        let from = root.join("A/A.kicad_pro");
        let saved = files(&root);
        shell.open_reporting(&from);
        finish(&ctx, &mut shell);
        assert!(shell.session.came_from_kicad(), "the fresh load opened the real KiCad project");
        assert_eq!(shell.session.project.name, "A");
        // The temporary folder of a Mac is behind a link.
        let real = |p: &Path| p.canonicalize().unwrap();
        assert_eq!(shell.session.project.kicad.as_ref().map(|k| real(&k.path)), Some(real(&from)), "the fresh load points at the KiCad files");
        assert!(shell.session.path.is_none(), "the fresh load has no CopperCraft project file");
        assert!(!super::super::convert::has_project_file(&shell.session), "the fresh load is not a CopperCraft project");
        assert_eq!(files(&root), saved, "opening the KiCad project wrote nothing");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "a fresh load forgets the old answer");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the fresh load asks before writing the originals");
        assert_eq!(heard.get(), None);
        assert_eq!(files(&root), before, "nothing is written before consent");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "the confirmed save writes");
        assert_eq!(shell.ask_save.answer_for(&shell.session), Some(true), "consent is remembered for the fresh load");
        shell.session.run("project.import_kicad", json!({"path": &from})).unwrap();
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "another import of the same path asks again");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn another_project_asks_again() {
        let root = temp("other");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        assert!(save_into_kicad(&ctx, &mut shell));
        let from = kicad_project(&root.join("B"), "B");
        shell.session.run("project.import_kicad", json!({"path": from})).unwrap();
        edit(&mut shell.session);
        let before = files(&root);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "another project asks again");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the answer was for the first project");
        assert_eq!(heard.get(), None);
        assert_eq!(files(&root), before, "nothing was written yet");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn switching_projects_closes_an_open_save_prompt_and_asks_again() {
        let root = temp("open-prompt-switch");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before_a = files(&root.join("A"));
        let heard_a = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the Save window opens for A");
        shell_click(&ctx, &mut shell, "Save into the KiCad files");
        assert_eq!(shell.ask_save.choice, Some(Choice::IntoKicad), "A has a pending choice");
        assert_eq!(heard_a.get(), None, "A's caller still waits");
        let from = kicad_project(&root.join("B"), "B");
        let before_b = files(&root.join("B"));
        shell.session.run("project.import_kicad", json!({"path": from})).unwrap();
        edit(&mut shell.session);
        shell_frame(&ctx, &mut shell, vec![]);
        assert!(!shell.ask_save.open, "the stale prompt for A closes on the switch");
        assert_eq!(shell.ask_save.choice, None, "A's pending choice is gone");
        assert_eq!(heard_a.get(), Some(false), "A's caller hears it was not saved");
        assert!(!shell.job_running(), "no save started for either project");
        assert_eq!(files(&root.join("A")), before_a, "A's files are untouched");
        assert_eq!(files(&root.join("B")), before_b, "B's files are untouched");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the switch recorded no answer");
        let heard_b = hear_save(&mut shell);
        assert!(shell.ask_save.open, "the next Save asks for B");
        assert_eq!(shell.ask_save.project, "B", "the Save window names B");
        assert_eq!(shell.ask_save.choice, None, "B starts with no choice");
        assert_eq!(heard_b.get(), None, "B's caller waits for the answer");
        shell_frame(&ctx, &mut shell, vec![]);
        assert_eq!(files(&root.join("A")), before_a, "asking for B writes nothing in A");
        assert_eq!(files(&root.join("B")), before_b, "asking for B writes nothing in B");
        continue_into_kicad(&ctx, &mut shell);
        finish(&ctx, &mut shell);
        assert_eq!(heard_b.get(), Some(true), "the normal Save for B writes B");
        assert_eq!(files(&root.join("A")), before_a, "A's files are still untouched");
        assert_ne!(files(&root.join("B")), before_b, "B's files were written");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn convert_frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| shell.convert_window(ui.ctx()));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect()
    }

    fn convert_cancel(ctx: &egui::Context, shell: &mut Shell) {
        convert_frame(ctx, shell, vec![]);
        let seen = convert_frame(ctx, shell, vec![]);
        let at = seen.iter().find(|t| t.0 == "Cancel").unwrap_or_else(|| panic!("missing Cancel in {seen:?}")).1.center();
        for events in fake::click(at) {
            convert_frame(ctx, shell, events);
        }
    }

    fn convert_escape(ctx: &egui::Context, shell: &mut Shell) {
        convert_frame(ctx, shell, vec![]);
        convert_frame(ctx, shell, vec![]);
        let events = vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        convert_frame(ctx, shell, events);
    }

    #[test]
    fn choosing_convert_opens_the_convert_window_without_recording_an_answer() {
        let root = temp("convert-open");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the Save window opens");
        shell_click(&ctx, &mut shell, "Make a CopperCraft project");
        shell_click(&ctx, &mut shell, "Continue");
        assert_eq!(heard.get(), Some(false), "nothing is saved until the Convert window is done");
        assert!(shell.convert.window.is_some(), "the Convert window opens for a KiCad project");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the choice is not remembered until Convert is done");
        let from = kicad_project(&root.join("B"), "B");
        shell.session.run("project.import_kicad", json!({"path": from})).unwrap();
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "another project is asked separately");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancelling_convert_leaves_the_project_dirty_and_the_next_save_asks() {
        let root = temp("convert-cancel");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        shell.save_design(false, |_, _| {});
        assert!(shell.ask_save.open, "the Save window opens");
        shell_click(&ctx, &mut shell, "Make a CopperCraft project");
        shell_click(&ctx, &mut shell, "Continue");
        assert!(shell.convert.window.is_some(), "the Convert window opens");
        convert_cancel(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "Cancel closes the Convert window");
        assert!(shell.session.dirty, "the project is still unsaved");
        assert!(shell.session.path.is_none(), "there is still no CopperCraft project");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "cancelling records no answer");
        assert_eq!(files(&root), before, "cancelling wrote nothing");
        let _ = super::super::dialog::take_log();
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the next Save asks again");
        assert_eq!(heard.get(), None, "the caller waits for the answer");
        assert_eq!(files(&root), before, "the next Save wrote nothing yet");
        let log = super::super::dialog::take_log();
        assert!(!log.iter().any(|l| l.starts_with("save:")), "no native Save As picker opened: {log:?}");
        shell_click(&ctx, &mut shell, "Save into the KiCad files");
        shell_click(&ctx, &mut shell, "Continue");
        finish(&ctx, &mut shell);
        assert_eq!(heard.get(), Some(true), "the caller hears it saved");
        assert!(!shell.ask_save.open, "the Save window stays closed");
        assert_eq!(shell.ask_save.answer_for(&shell.session), Some(true), "the answer is for this project");
        assert!(!shell.session.dirty, "the saved design is clean");
        assert_ne!(files(&root), before, "the KiCad files were written");

        let saved_a = files(&root.join("A"));
        let from = kicad_project(&root.join("B"), "B");
        let before_b = files(&root.join("B"));
        shell.session.run("project.import_kicad", json!({"path": from})).unwrap();
        edit(&mut shell.session);
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "another project does not take this project's answer");
        let heard_b = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to_b = heard_b.clone();
        shell.save_design(false, move |_, saved| to_b.set(Some(saved)));
        assert!(shell.ask_save.open, "another project asks when it is saved");
        assert_eq!(heard_b.get(), None, "the other caller waits for its answer");
        assert_eq!(files(&root.join("B")), before_b, "the other project's files are untouched");
        assert_eq!(files(&root.join("A")), saved_a, "the saved project's files are untouched");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn escape_closes_convert_and_file_save_reopens_it() {
        let root = temp("convert-escape");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the Save window opens");
        shell_click(&ctx, &mut shell, "Make a CopperCraft project");
        shell_click(&ctx, &mut shell, "Continue");
        assert_eq!(heard.get(), Some(false), "nothing is saved until Convert is done");
        assert!(shell.convert.window.is_some(), "the Convert window opens");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "choosing Convert records no answer");
        convert_escape(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "Esc closes the Convert window");
        assert!(shell.session.dirty, "the project is still unsaved");
        assert!(shell.session.path.is_none(), "there is still no CopperCraft project");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "closing Convert records no answer");
        assert_eq!(files(&root), before, "closing Convert wrote nothing");
        shell.dispatch("app.save");
        assert!(shell.ask_save.open, "File > Save asks again after closing Convert");
        shell_click(&ctx, &mut shell, "Make a CopperCraft project");
        shell_click(&ctx, &mut shell, "Continue");
        assert!(shell.convert.window.is_some(), "Convert reopens from File > Save");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "the choice is still not remembered");
        assert_eq!(files(&root), before, "reopening Convert wrote nothing");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn choosing_convert_with_no_source_reports_the_fix_and_writes_nothing() {
        let root = temp("convert-unresolved");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut s = coppercraft_engine::session();
        s.project.name = "Demo".into();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s.project.sheets[0].items[0].origin = Some(coppercraft_model::Origin { file: "Demo.kicad_sch".into(), stream: String::new(), index: 0 });
        shell.replace_project_session(s);
        shell.session.altium_originals = Some(root.clone());
        let before = files(&root);
        let (dirty, path) = (shell.session.dirty, shell.session.path.clone());
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the Save window opens");
        shell_click(&ctx, &mut shell, "Make a CopperCraft project");
        shell_click(&ctx, &mut shell, "Continue");
        assert!(shell.convert.window.is_none(), "there is no source folder to show");
        assert!(!shell.job_running(), "no conversion started");
        assert_eq!(heard.get(), Some(false), "nothing is saved");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "no answer is recorded");
        let said: Vec<&str> = shell.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert!(said.iter().any(|m| m.contains("could not find the imported project's files") && m.contains("Open the imported project from its folder again")), "the fix is in Messages: {said:?}");
        assert_eq!(files(&root), before, "nothing is written");
        assert_eq!((shell.session.dirty, shell.session.path.clone()), (dirty, path), "the project is left as it was");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn save_as_writes_a_coppercraft_project_and_leaves_the_save_answer_unset() {
        let root = temp("save-as-unset");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root.join("A"));
        let out = root.join("copy");
        shell.save_as(out.join("A.ccprj"));
        finish(&ctx, &mut shell);
        assert!(out.join("A.ccprj").is_file(), "Save As wrote the CopperCraft project");
        assert_eq!(files(&root.join("A")), before, "Save As leaves the KiCad files alone");
        assert!(!shell.ask_save.open, "Save As did not open the Save window");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "Save As records no Save answer");
        assert!(shell.ask_save.answered.is_none(), "Save As does not set a saved-into-KiCad answer");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn export_kicad_does_not_record_a_save_answer_and_the_next_save_still_asks() {
        let root = temp("export-unset");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root.join("A"));
        shell.dispatch("app.export.kicad");
        finish(&ctx, &mut shell);
        assert!(shell.export.is_some(), "Export to KiCad opens its window");
        assert!(!shell.ask_save.open, "Export does not open the Save window");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "Export records no Save answer");
        assert_eq!(files(&root.join("A")), before, "previewing the export writes nothing");
        let screen = || Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0));
        ctx.run_ui(egui::RawInput { screen_rect: Some(screen()), ..Default::default() }, |ui| shell.export_window(ui.ctx())).textures_delta.clear();
        ctx.run_ui(egui::RawInput { screen_rect: Some(screen()), ..Default::default() }, |ui| shell.export_window(ui.ctx())).textures_delta.clear();
        ctx.run_ui(egui::RawInput { screen_rect: Some(screen()), events: key(Key::Escape), ..Default::default() }, |ui| shell.export_window(ui.ctx())).textures_delta.clear();
        assert!(shell.export.is_none(), "Esc closes the export window");
        assert!(shell.ask_save.answer_for(&shell.session).is_none(), "closing the export records no Save answer");
        shell.dispatch("app.save");
        assert!(shell.ask_save.open, "the next Save asks again");
        assert_eq!(files(&root.join("A")), before, "asking again writes nothing");
        let _ = std::fs::remove_dir_all(&root);
    }
}
