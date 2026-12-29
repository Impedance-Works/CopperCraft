//! The Save window for a project that came from KiCad files: save into those files, or make a
//! CopperCraft project. Nothing is written here; the answer goes back to the caller.

use super::dialog::{Part, Popup, Size, button, main_button};
use super::Shell;
use coppercraft_engine::Session;
use coppercraft_ui::panel_rows::lit;
use egui::{Align, CursorIcon, Label, Layout, RichText, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use solidcraft_theme::Tokens;
use std::path::PathBuf;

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

/// State kept for the Save window and the answer given in this session.
#[derive(Default)]
pub struct State {
    pub(in crate::shell) open: bool,
    pub(in crate::shell) answered: Option<bool>,
    answer_path: Option<PathBuf>,
    project: String,
    backup: PathBuf,
    choice: Option<Choice>,
    pub(in crate::shell) then: Option<Box<dyn FnOnce(&mut Shell, bool)>>,
}

impl State {
    #[cfg(test)]
    fn opened() -> Self {
        Self { open: true, answered: None, answer_path: None, project: "Demo".into(), backup: PathBuf::from("/tmp/cc-backups"), choice: None, then: None }
    }

    /// The answer, when it was given for this project's KiCad files.
    pub(in crate::shell) fn answer_for(&self, s: &Session) -> Option<bool> {
        let path = s.project.kicad.as_ref().map(|k| k.path.as_path());
        if self.answered.is_some() && self.answer_path.as_deref() == path { self.answered } else { None }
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
        let popup = Popup { id: "ask_save", title: "Save", subtitle: &project, size: Size::Medium };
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
        let backup = format!("A backup of them is made first, in {}.", self.backup.display());
        if choice_row(ui, self.choice == Some(Choice::IntoKicad), "Save into the KiCad files", &backup) {
            self.choice = Some(Choice::IntoKicad);
        }
        if choice_row(ui, self.choice == Some(Choice::Convert), "Make a CopperCraft project", "Your KiCad files stay as they are.") {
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

/// A large row with a radio mark, a title and what the choice means. True when clicked.
fn choice_row(ui: &mut Ui, selected: bool, title: &str, about: &str) -> bool {
    let t = Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, title));
    lit(ui, &r, selected, 8.0);
    ui.painter().rect_stroke(rect, 8.0, Stroke::new(1.0, if selected { t.accent } else { t.dialog_rule }), StrokeKind::Inside);
    let dot = pos2(rect.left() + 18.0, rect.center().y);
    ui.painter().circle_stroke(dot, 6.0, Stroke::new(1.4, if selected { t.accent } else { t.text_dim }));
    if selected {
        ui.painter().circle_filled(dot, 3.0, t.accent);
    }
    let words = egui::Rect::from_min_max(pos2(rect.left() + 36.0, rect.top()), pos2(rect.right() - 12.0, rect.bottom()));
    ui.scope_builder(UiBuilder::new().max_rect(words).layout(Layout::top_down(Align::Min)), |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add_space(9.0);
        ui.add(Label::new(RichText::new(title).strong().color(t.text)).selectable(false));
        ui.add(Label::new(RichText::new(about).color(t.text_dim)).selectable(false).wrap());
    });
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
    /// Open the Save window for a project from KiCad files, unless it has been answered for.
    pub(super) fn ask_save_open(&mut self, backup: PathBuf, then: Option<Box<dyn FnOnce(&mut Shell, bool)>>) {
        let from_kicad = self.session.came_from_kicad();
        let has_project_file = super::convert::has_project_file(&self.session);
        if must_ask(from_kicad, has_project_file, self.ask_save.answer_for(&self.session)) {
            let prev = self.ask_save.then.take();
            self.ask_save = State { open: true, answered: None, answer_path: None, project: self.session.project.name.clone(), backup, choice: None, then };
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
                self.ask_save.answered = Some(true);
                self.ask_save.answer_path = self.session.project.kicad.as_ref().map(|k| k.path.clone());
                self.save_kicad_files(move |shell, saved| {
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

    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn save_into_kicad(ctx: &egui::Context, shell: &mut Shell) -> bool {
        let heard = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let to = heard.clone();
        shell.save_design(false, move |_, saved| to.set(Some(saved)));
        assert!(shell.ask_save.open, "the Save window opens");
        shell_click(ctx, shell, "Save into the KiCad files");
        shell_click(ctx, shell, "Continue");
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
    fn save_into_the_kicad_files_writes_them_and_tells_the_caller() {
        let root = temp("kicad");
        let ctx = egui::Context::default();
        let mut shell = kicad_shell(&ctx, &root, "A");
        edit(&mut shell.session);
        let before = files(&root);
        assert!(save_into_kicad(&ctx, &mut shell));
        assert!(!shell.ask_save.open);
        assert_ne!(files(&root), before, "the KiCad files were written");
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
}
