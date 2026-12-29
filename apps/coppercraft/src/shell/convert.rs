//! The Convert to CopperCraft window: what the old program's files are, what Save As writes,
//! and converting the project into a new folder without touching the originals.

use super::dialog::{Part, Popup, Size, button, main_button, problem};
use super::export_window::folder_row;
use super::jobs::Worker;
use super::{Shell, dialog};
use coppercraft_engine::{Error, Session};
use egui::{RichText, Ui};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The program the open project came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum From {
    KiCad,
    Altium,
}

impl From {
    pub fn name(self) -> &'static str {
        match self {
            From::KiCad => "KiCad",
            From::Altium => "Altium",
        }
    }
}

/// The program the open project was imported from, if it was.
pub fn from_session(s: &Session) -> Option<From> {
    if s.came_from_kicad() {
        Some(From::KiCad)
    } else if s.came_from_altium() {
        Some(From::Altium)
    } else {
        None
    }
}

/// Whether the open project already has a `.ccprj`.
pub fn has_project_file(s: &Session) -> bool {
    s.path.as_deref().is_some_and(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ccprj")))
}

/// The folder a file or folder path names.
pub fn folder_of(path: &Path) -> PathBuf {
    if path.is_dir() {
        return path.to_path_buf();
    }
    path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_path_buf()
}

/// Where the original files of an Altium import are.
pub fn source_folder(s: &Session) -> Option<PathBuf> {
    s.project.altium.as_ref().map(|l| folder_of(&l.path))
}

/// The default new folder: the original folder's name with `-coppercraft` beside it.
pub fn default_folder(source: &Path) -> PathBuf {
    let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    source.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join(format!("{name}-coppercraft"))
}

/// Whether `folder` exists and has anything in it.
pub fn occupied(folder: &Path) -> bool {
    folder.exists() && std::fs::read_dir(folder).map_or(true, |mut d| d.next().is_some())
}

/// One row of a card: a file name and what it is.
pub struct Entry {
    pub name: String,
    pub note: String,
}

/// Where the convert window is, and the two lists it shows.
pub struct Window {
    pub from: From,
    pub project: String,
    pub folder: PathBuf,
    pub left: Vec<Entry>,
    pub right: Vec<Entry>,
    pub error: Option<String>,
}

/// What the user did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Close,
    ChangeFolder,
    Convert,
}

impl Window {
    pub fn open(s: &Session, from: From, source: &Path, folder: PathBuf) -> Self {
        Self { from, project: s.project.name.clone(), folder: folder.clone(), left: source_rows(s, from, source), right: new_rows(s, &folder), error: None }
    }

    /// Whether the folder is empty, so Convert can write into it.
    pub fn can_convert(&self) -> bool {
        !occupied(&self.folder)
    }

    pub(super) fn set_folder(&mut self, s: &Session, folder: PathBuf) {
        self.right = new_rows(s, &folder);
        self.folder = folder;
        self.error = None;
    }

    pub fn show(&self, ctx: &egui::Context) -> Option<Act> {
        let mut act = None;
        let can = self.can_convert();
        let popup = Popup { id: "convert", title: "Convert to CopperCraft", subtitle: &self.project, size: Size::Large };
        let shown = popup.show_modal(ctx, |ui, part| match part {
            Part::Body => self.body(ui, can, &mut act),
            Part::Buttons => self.buttons(ui, can, &mut act),
            Part::Status => {}
        });
        if act.is_some() {
            return act;
        }
        if shown.enter {
            return Some(if can { Act::Convert } else { Act::Close });
        }
        shown.close.then_some(Act::Close)
    }

    fn body(&self, ui: &mut Ui, can: bool, act: &mut Option<Act>) {
        let t = Tokens::get();
        ui.columns(2, |cols| {
            card(&mut cols[0], &format!("Your {} files", self.from.name()), "Kept, not touched", &self.left);
            card(&mut cols[1], "New CopperCraft project", "Save writes these", &self.right);
        });
        ui.add_space(6.0);
        if folder_row(ui, "New project in", &self.folder, true) {
            *act = Some(Act::ChangeFolder);
        }
        if !can {
            problem(ui, "The folder already has files. Choose an empty folder, or another one.");
        }
        if let Some(e) = &self.error {
            problem(ui, e);
        }
        ui.add_space(4.0);
        for (head, text) in POINTS {
            ui.label(RichText::new(head).strong().color(t.text));
            ui.label(RichText::new(text).color(t.text_dim));
        }
        ui.label(format!("You can still export to {}.", self.from.name()));
    }

    fn buttons(&self, ui: &mut Ui, can: bool, act: &mut Option<Act>) {
        if main_button(ui, "Convert", can).clicked() {
            *act = Some(Act::Convert);
        }
        if button(ui, "Cancel").clicked() {
            *act = Some(Act::Close);
        }
    }
}

const POINTS: [(&str, &str); 3] = [
    ("Files made for git", "One line for each object, so two people can work on one design and merge."),
    ("Everything CopperCraft can store is kept", "That includes signal harnesses and panels."),
    ("A library for this project", "Its parts stay with the design."),
];

fn card(ui: &mut Ui, title: &str, note: &str, rows: &[Entry]) {
    let t = Tokens::get();
    egui::Frame::NONE.fill(t.field).stroke(egui::Stroke::new(1.0, t.border)).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.label(RichText::new(title).strong().color(t.text));
        ui.label(RichText::new(note).color(t.text_dim));
        ui.add_space(4.0);
        for row in rows {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(&row.name).truncate());
                if !row.note.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(&row.note).color(t.text_dim));
                    });
                }
            });
        }
    });
}

fn extension(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    base.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
}

fn kicad_kind(name: &str) -> &'static str {
    match extension(name).as_str() {
        "kicad_pro" => "Project",
        "kicad_sch" => "Schematic",
        "kicad_pcb" => "Board",
        _ => "",
    }
}

fn altium_kind(name: &str) -> &'static str {
    match extension(name).as_str() {
        "prjpcb" => "Project",
        "schdoc" => "Schematic",
        "pcbdoc" => "Board",
        _ => "",
    }
}

fn rank(kind: &str) -> usize {
    match kind {
        "Project" => 0,
        "Schematic" => 1,
        "Board" => 2,
        _ => 3,
    }
}

fn sorted(mut rows: Vec<Entry>) -> Vec<Entry> {
    rows.sort_by(|a, b| (rank(&a.note), &a.name).cmp(&(rank(&b.note), &b.name)));
    rows.dedup_by(|a, b| a.name == b.name);
    rows
}

fn folder_rows(folder: &Path, kind: fn(&str) -> &'static str) -> Vec<Entry> {
    let mut rows = vec![];
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if !e.path().is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let note = kind(&name);
        if !note.is_empty() {
            rows.push(Entry { name, note: note.to_string() });
        }
    }
    rows
}

/// The source files of the project, by what each is.
fn source_rows(s: &Session, from: From, folder: &Path) -> Vec<Entry> {
    let mut rows = match from {
        From::KiCad => folder_rows(folder, kicad_kind),
        From::Altium => {
            let mut rows = vec![];
            if let Some(link) = &s.project.altium {
                for name in link.files.keys() {
                    let note = altium_kind(name);
                    if !note.is_empty() {
                        rows.push(Entry { name: name.clone(), note: note.to_string() });
                    }
                }
            }
            if rows.is_empty() {
                rows = folder_rows(folder, altium_kind);
            }
            rows
        }
    };
    if from == From::KiCad {
        let mut names: BTreeSet<String> = rows.into_iter().map(|e| e.name).collect();
        let mut add = |o: &Option<coppercraft_model::Origin>| {
            if let Some(o) = o
                && o.is_kicad()
            {
                names.insert(o.file.clone());
            }
        };
        for sh in &s.project.sheets {
            for i in &sh.items {
                add(&i.origin);
            }
        }
        for b in &s.project.boards {
            for i in &b.items {
                add(&i.origin);
            }
            for c in &b.components {
                add(&c.origin);
            }
        }
        rows = names.into_iter().map(|name| Entry { note: kicad_kind(&name).to_string(), name }).filter(|e| !e.note.is_empty()).collect();
    }
    sorted(rows)
}

/// The files Save As will write into `folder`.
fn new_rows(s: &Session, folder: &Path) -> Vec<Entry> {
    let header = coppercraft_model::file::destination(&s.project, folder)
        .unwrap_or_else(|_| folder.join(format!("{}.ccprj", s.project.name)));
    let names = coppercraft_model::file::doc_names(&s.project, Some(&header));
    let mut rows = vec![Entry { name: names.project.clone(), note: String::new() }];
    rows.extend(names.sheets.iter().map(|n| Entry { name: n.clone(), note: String::new() }));
    rows.extend(names.boards.iter().map(|n| Entry { name: n.clone(), note: String::new() }));
    let lib = header.with_extension(coppercraft_parts::cclib::EXT);
    let lib_name = lib.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Ok(Some((parts, _))) = s.project_lib_parts(&lib) {
        let n = parts.len();
        if n > 0 {
            rows.push(Entry { name: lib_name, note: format!("{n} part{}", if n == 1 { "" } else { "s" }) });
        }
    }
    rows
}

/// The offer at the top of the Projects panel: true when its Convert link was clicked.
pub fn offer(ui: &mut Ui, from: From, hidden: &mut bool) -> bool {
    if *hidden {
        return false;
    }
    let t = Tokens::get();
    let mut convert = false;
    egui::Frame::NONE.fill(t.accent_soft).stroke(egui::Stroke::new(1.0, t.dialog_rule)).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(format!("This project is saved as {} files.", from.name())).strong().color(t.text)).selectable(false));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let cross = ui.add(egui::Button::new(RichText::new("\u{d7}").size(16.0).color(t.text_dim)).frame(false).min_size(egui::vec2(20.0, 20.0))).on_hover_text("Hide for this project");
                if cross.clicked() {
                    *hidden = true;
                }
            });
        });
        if ui.link("Convert to CopperCraft").clicked() {
            convert = true;
        }
    });
    convert
}

/// State kept for the convert window, where the imported files are and whether its offer was hidden.
#[derive(Default)]
pub struct State {
    pub(in crate::shell) window: Option<Window>,
    pub(in crate::shell) source: Option<PathBuf>,
    pub(in crate::shell) hidden: bool,
}

impl Shell {
    /// Whether the Projects panel offers to convert. Saving into KiCad files does not exist yet, so
    /// the strip waits until it does.
    pub(in crate::shell) fn offered(&self) -> bool {
        false
    }

    /// Open the Convert to CopperCraft window for an imported project.
    pub(super) fn convert_open(&mut self) {
        let Some(from) = from_session(&self.session) else { return };
        if has_project_file(&self.session) {
            return;
        }
        let source = self.convert.source.clone().or_else(|| source_folder(&self.session));
        let Some(source) = source else { return };
        let folder = default_folder(&source);
        self.convert.window = Some(Window::open(&self.session, from, &source, folder));
    }

    pub(super) fn convert_window(&mut self, ctx: &egui::Context) {
        let act = self.convert.window.as_ref().and_then(|w| w.show(ctx));
        if let Some(act) = act {
            self.convert_act(act);
        }
    }

    fn convert_act(&mut self, act: Act) {
        match act {
            Act::Close => self.convert.window = None,
            Act::ChangeFolder => {
                let Some(dir) = dialog::FileDialog::new().set_title("Folder for the CopperCraft project").pick_folder() else { return };
                if let Some(win) = self.convert.window.as_mut() {
                    win.set_folder(&self.session, dir);
                }
            }
            Act::Convert => self.convert_start(),
        }
    }

    fn convert_start(&mut self) {
        let Some(win) = self.convert.window.as_ref() else { return };
        if !win.can_convert() {
            return;
        }
        let folder = win.folder.clone();
        if let Some(win) = self.convert.window.as_mut() {
            win.error = None;
        }
        if self.job_refuses("Convert to CopperCraft") {
            if let Some(win) = self.convert.window.as_mut() {
                win.error = Some("Another task is still running. Wait for it to finish, then try again.".into());
            }
            return;
        }
        let seen = (self.session.project_generation(), self.session.project_replacement(), self.session.edits, self.session.dirty, self.session.path.clone());
        let mut copy = self.session.clone();
        let work = move |w: &Worker<(Session, Result<Value, Error>)>| {
            let result = w.watch(|| copy.run("project.save_as", json!({"path": folder})));
            (copy, result)
        };
        self.run_job_writing("Convert to CopperCraft", true, work, move |shell, got| shell.convert_done(seen, got));
    }

    fn convert_done(&mut self, seen: (u64, u64, u64, bool, Option<PathBuf>), got: Result<(Session, Result<Value, Error>), String>) {
        let (mut copy, result) = match got {
            Ok((s, r)) => (Some(s), r),
            Err(why) => (None, Err(Error::Refused(why))),
        };
        let now = (self.session.project_generation(), self.session.project_replacement(), self.session.edits, self.session.dirty, self.session.path.clone());
        let result = match (copy.take(), result) {
            (Some(s), Ok(v)) if now == seen => {
                self.session = s;
                Ok(v)
            }
            (Some(s), Ok(v)) => {
                if (self.session.project_replacement(), &self.session.path) == (seen.1, &seen.4) {
                    self.session.take_save(s);
                }
                Ok(v)
            }
            (_, Err(e)) => Err(e),
            (None, Ok(_)) => Err(Error::Refused("the conversion did not finish".into())),
        };
        let value = self.engine_done("project.save_as", (seen.0, seen.1), result);
        if let Some(v) = &value
            && let Some(path) = v["path"].as_str()
        {
            self.home_keep(Path::new(path));
        }
        if value.is_some() {
            self.convert.window = None;
        } else if let Some(win) = self.convert.window.as_mut() {
            win.error = Some(self.messages.last().cloned().unwrap_or_else(|| "Could not convert the project.".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::popout::fake;
    use egui::{Event, Modifiers, Pos2, Rect, vec2};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-convert-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn small(name: &str) -> Session {
        let mut s = coppercraft_engine::session();
        s.project.name = name.into();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        s
    }

    /// Frames until no command runs.
    fn finish(ctx: &egui::Context, shell: &mut Shell) {
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60, "the command never finished");
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn frame(ctx: &egui::Context, w: &Window, events: Vec<Event>) -> (Option<Act>, Vec<(String, Rect)>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut act = None;
        let out = ctx.run_ui(input, |ui| act = w.show(ui.ctx()));
        let mut out = out;
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect();
        (act, texts)
    }

    fn warm(ctx: &egui::Context, w: &Window) -> Vec<(String, Rect)> {
        frame(ctx, w, vec![]);
        frame(ctx, w, vec![]).1
    }

    #[test]
    fn the_file_lists_are_right_for_a_small_project() {
        let dir = temp("lists-kicad");
        for f in ["Demo.kicad_pro", "Demo.kicad_sch", "Demo.kicad_pcb", "notes.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let s = small("Demo");
        let w = Window::open(&s, From::KiCad, &dir, default_folder(&dir));
        let left: Vec<(&str, &str)> = w.left.iter().map(|e| (e.name.as_str(), e.note.as_str())).collect();
        assert_eq!(left, [("Demo.kicad_pro", "Project"), ("Demo.kicad_sch", "Schematic"), ("Demo.kicad_pcb", "Board")]);
        let right: Vec<(&str, &str)> = w.right.iter().map(|e| (e.name.as_str(), e.note.as_str())).collect();
        assert_eq!(right, [("Demo.ccprj", ""), ("Main.ccsch", ""), ("Board.ccpcb", ""), ("Demo.cclib", "1 part")]);
        std::fs::remove_dir_all(&dir).ok();

        let dir = temp("lists-altium");
        for f in ["Demo.PrjPcb", "Main.SchDoc", "Board.PcbDoc"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let s = small("Demo");
        let w = Window::open(&s, From::Altium, &dir, default_folder(&dir));
        let left: Vec<(&str, &str)> = w.left.iter().map(|e| (e.name.as_str(), e.note.as_str())).collect();
        assert_eq!(left, [("Demo.PrjPcb", "Project"), ("Main.SchDoc", "Schematic"), ("Board.PcbDoc", "Board")]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_folder_with_files_turns_convert_off() {
        let src = temp("occup-src");
        std::fs::write(src.join("Demo.kicad_pro"), "x").unwrap();
        let target = temp("occup-target");
        let s = small("Demo");
        let w = Window::open(&s, From::KiCad, &src, target.clone());
        assert!(w.can_convert());
        std::fs::write(target.join("old.txt"), "x").unwrap();
        assert!(!w.can_convert());
        let ctx = egui::Context::default();
        let texts = warm(&ctx, &w);
        assert!(texts.iter().any(|t| t.0.contains("folder already has files")), "{texts:?}");
        let at = texts.iter().find(|t| t.0 == "Convert").expect("the Convert button").1.center();
        let mut got = None;
        for events in fake::click(at) {
            let (act, _) = frame(&ctx, &w, events);
            got = act.or(got);
        }
        assert_eq!(got, None, "a disabled Convert does nothing");
        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&target).ok();
    }

    #[test]
    fn the_window_shows_both_sides_points_and_buttons() {
        let dir = temp("window");
        std::fs::write(dir.join("Demo.kicad_pro"), "x").unwrap();
        let s = small("Demo");
        let w = Window::open(&s, From::KiCad, &dir, default_folder(&dir));
        let ctx = egui::Context::default();
        let texts = warm(&ctx, &w);
        for want in [
            "Convert to CopperCraft",
            "Demo",
            "Your KiCad files",
            "Kept, not touched",
            "New CopperCraft project",
            "Save writes these",
            "Convert",
            "Cancel",
            "New project in",
            "Files made for git",
            "One line for each object, so two people can work on one design and merge.",
            "Everything CopperCraft can store is kept",
            "That includes signal harnesses and panels.",
            "A library for this project",
            "Its parts stay with the design.",
            "You can still export to KiCad.",
        ] {
            assert!(texts.iter().any(|t| t.0 == want), "missing {want:?} in {texts:?}");
        }
        let at = texts.iter().find(|t| t.0 == "Convert").expect("the Convert button").1.center();
        let mut got = None;
        for events in fake::click(at) {
            let (act, _) = frame(&ctx, &w, events);
            got = act.or(got);
        }
        assert_eq!(got, Some(Act::Convert));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn convert_keeps_the_originals_and_opens_the_new_project() {
        let root = temp("convert");
        let src = root.join("Demo");
        std::fs::create_dir_all(&src).unwrap();
        let files = ["Demo.PrjPcb", "Main.SchDoc", "Board.PcbDoc"];
        for f in files {
            std::fs::write(src.join(f), format!("original {f}")).unwrap();
        }
        let before: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(src.join(f)).unwrap()).collect();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: src.join("Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        shell.rebuild_docs();
        shell.convert_open();
        assert!(shell.convert.window.is_some(), "the window opened");
        shell.convert_act(Act::Convert);
        finish(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "the window closed: {:?}", shell.convert.window.as_ref().map(|w| w.error.clone()));
        let new = root.join("Demo-coppercraft");
        let expected = new.join("Demo.ccprj");
        assert!(expected.is_file(), "the new project was written");
        assert_eq!(shell.session.path.as_deref(), Some(expected.as_path()), "the new project is open");
        for (f, old) in files.iter().zip(&before) {
            assert_eq!(&std::fs::read(src.join(f)).unwrap(), old, "{f} is untouched");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_failed_convert_stays_open_with_its_reason() {
        let root = temp("failed");
        let src = root.join("Demo");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("Demo.PrjPcb"), "x").unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: src.join("Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        shell.convert_open();
        // The new folder cannot be made under a file.
        if let Some(win) = shell.convert.window.as_mut() {
            win.folder = src.join("Demo.PrjPcb/inner");
        }
        shell.convert_act(Act::Convert);
        finish(&ctx, &mut shell);
        let win = shell.convert.window.as_ref().expect("the window stays open");
        assert!(win.error.is_some(), "the failure is in the window");
        std::fs::remove_dir_all(&root).ok();
    }

    fn strip_frame(ctx: &egui::Context, hidden: &mut bool, events: Vec<Event>) -> (bool, Vec<(String, Rect)>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 200.0))), events, ..Default::default() };
        let mut clicked = false;
        let mut out = ctx.run_ui(input, |ui| clicked = offer(ui, From::KiCad, hidden));
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect();
        (clicked, texts)
    }

    #[test]
    fn the_strip_offers_to_convert_and_can_be_hidden() {
        let ctx = egui::Context::default();
        let mut hidden = false;
        strip_frame(&ctx, &mut hidden, vec![]);
        let (_, texts) = strip_frame(&ctx, &mut hidden, vec![]);
        assert!(texts.iter().any(|t| t.0 == "This project is saved as KiCad files."), "{texts:?}");
        let link = texts.iter().find(|t| t.0 == "Convert to CopperCraft").expect("the Convert link").1.center();
        let mut clicked = false;
        for events in fake::click(link) {
            let (got, _) = strip_frame(&ctx, &mut hidden, events);
            clicked |= got;
        }
        assert!(clicked, "the link clicks");
        assert!(!hidden);
        let cross = texts.iter().find(|t| t.0 == "\u{d7}").expect("the hide cross").1.center();
        for events in fake::click(cross) {
            strip_frame(&ctx, &mut hidden, events);
        }
        assert!(hidden, "the cross hides it");
        let (_, texts) = strip_frame(&ctx, &mut hidden, vec![]);
        assert!(!texts.iter().any(|t| t.0 == "Convert to CopperCraft"));
        let shell = Shell::new(&ctx, None);
        assert!(!shell.offered());
    }

    #[test]
    fn esc_closes_the_convert_window() {
        let dir = temp("esc");
        std::fs::write(dir.join("Demo.kicad_pro"), "x").unwrap();
        let s = small("Demo");
        let w = Window::open(&s, From::KiCad, &dir, default_folder(&dir));
        let ctx = egui::Context::default();
        warm(&ctx, &w);
        let events = vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        let (act, _) = frame(&ctx, &w, events);
        assert_eq!(act, Some(Act::Close));
        std::fs::remove_dir_all(&dir).ok();
    }
}
