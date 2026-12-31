//! The Convert to CopperCraft window: what the old program's files are, what Save As writes,
//! and converting the project into a new folder without touching the originals.

use super::dialog::{Part, Popup, Size, button, main_button, problem};
use super::export_window::folder_row;
use super::jobs::Worker;
use super::{Shell, dialog};
use coppercraft_engine::{Error, Session};
use coppercraft_model::{Project, sch};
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

    /// What the format badge explains when it is clicked. A save never writes Altium files on its own.
    pub fn explains(self) -> &'static str {
        match self {
            From::KiCad => "Convert makes a CopperCraft project in a new folder and leaves the KiCad files untouched. Saving asks before it writes into the KiCad files.",
            From::Altium => "Convert makes a CopperCraft project in a new folder and leaves the Altium files untouched. Saving writes a CopperCraft project, not the Altium files.",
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

/// Where the original files of an imported project are.
pub fn source_folder(s: &Session) -> Option<PathBuf> {
    s.project.altium.as_ref().map(|l| folder_of(&l.path)).or_else(|| s.project.kicad.as_ref().map(|l| folder_of(&l.path)))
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
    points: Vec<(String, String)>,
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
        let left = source_rows(s, from, source);
        let right = new_rows(s, &folder);
        let points = window_points(s, &folder);
        Self { from, project: s.project.name.clone(), folder, left, right, points, error: None }
    }

    /// Whether the folder is empty, so Convert can write into it.
    pub fn can_convert(&self) -> bool {
        !occupied(&self.folder)
    }

    pub(super) fn set_folder(&mut self, s: &Session, folder: PathBuf) {
        self.right = new_rows(s, &folder);
        self.points = window_points(s, &folder);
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
        if shown.enter && can {
            return Some(Act::Convert);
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
        for (head, text) in &self.points {
            ui.label(RichText::new(head.as_str()).strong().color(t.text));
            ui.label(RichText::new(text.as_str()).color(t.text_dim));
        }
        ui.label(match self.from {
            From::KiCad => "You can still export to KiCad.".to_string(),
            From::Altium => "You can still export to Altium as new files.".to_string(),
        });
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

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn joined(words: &[String]) -> String {
    let Some((last, rest)) = words.split_last() else { return String::new() };
    if rest.is_empty() {
        return last.clone();
    }
    format!("{} and {last}", rest.join(", "))
}

fn model_paths(p: &Project) -> Vec<String> {
    let mut seen = BTreeSet::new();
    p.models.iter().filter(|m| !m.missing()).map(coppercraft_model::file::model_path).filter(|path| seen.insert(path.clone())).collect()
}

fn picture_paths(p: &Project) -> Vec<String> {
    let used: BTreeSet<&str> = p.sheets.iter().flat_map(|sh| &sh.items).filter_map(|i| if let sch::Kind::Image(m) = &i.kind { Some(m.hash.as_str()) } else { None }).collect();
    used.into_iter().filter(|h| p.images.contains_key(*h)).map(coppercraft_model::file::image_path).collect()
}

fn window_points(s: &Session, folder: &Path) -> Vec<(String, String)> {
    let header = coppercraft_model::file::destination(&s.project, folder)
        .unwrap_or_else(|_| folder.join(format!("{}.ccprj", s.project.name)));
    let panels = s.project.boards.iter().filter(|b| !b.arrays.is_empty()).count();
    let harnesses = !s.project.harness_types.is_empty()
        || s.project.sheets.iter().flat_map(|sh| &sh.items).any(|i| matches!(i.kind, sch::Kind::HarnessConnector(_) | sch::Kind::SignalHarness { .. }));
    let models = model_paths(&s.project).len();
    let pictures = picture_paths(&s.project).len();
    let mut kept = vec![];
    if panels > 0 {
        kept.push(count(panels, "panel", "panels"));
    }
    if harnesses {
        kept.push("signal harnesses".into());
    }
    if models > 0 {
        kept.push(count(models, "3D model", "3D models"));
    }
    if pictures > 0 {
        kept.push(count(pictures, "picture", "pictures"));
    }
    if !s.project.logo.is_empty() {
        kept.push("the company logo".into());
    }
    let detail = if kept.is_empty() { "Its sheets, boards and parts stay together.".into() } else { format!("That includes {}.", joined(&kept)) };
    let mut points = vec![
        ("Files made for git".into(), "One line for each object, so two people can work on one design and merge.".into()),
        ("Everything CopperCraft can store is kept".into(), detail),
    ];
    let lib = header.with_extension(coppercraft_parts::cclib::EXT);
    if let Ok(Some(lib)) = s.project_lib(&lib) {
        let (parts, footprints) = (lib.contents.parts.len(), lib.contents.footprints.len());
        let mut has = vec![];
        if parts > 0 {
            has.push(count(parts, "part", "parts"));
        }
        if footprints > 0 {
            has.push(count(footprints, "footprint", "footprints"));
        }
        if !has.is_empty() {
            let verb = if parts + footprints == 1 { "stays" } else { "stay" };
            points.push(("A library for this project".into(), format!("Its {} {verb} with the design.", joined(&has))));
        }
    }
    points
}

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
    let file_name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut rows = vec![Entry { name: names.project.clone(), note: String::new() }];
    rows.extend(names.sheets.iter().map(|n| Entry { name: n.clone(), note: String::new() }));
    rows.extend(names.boards.iter().map(|n| Entry { name: n.clone(), note: String::new() }));
    rows.extend(model_paths(&s.project).into_iter().map(|name| Entry { name, note: "3D model".into() }));
    if !s.project.logo.is_empty() {
        rows.push(Entry { name: coppercraft_model::file::LOGO_FILE.into(), note: "Logo".into() });
    }
    rows.extend(picture_paths(&s.project).into_iter().map(|name| Entry { name, note: "Picture".into() }));
    let lib = header.with_extension(coppercraft_parts::cclib::EXT);
    if let Ok(Some(lib)) = s.project_lib(&lib) {
        let n = lib.contents.parts.len();
        let note = match n {
            0 => "Footprints".into(),
            1 => "1 part".into(),
            n => format!("{n} parts"),
        };
        rows.push(Entry { name: file_name(&lib.path), note });
    }
    if let Some(link) = &s.project.kicad
        && link.there()
        && link.differs(&link.path).is_empty()
        && let Some(path) = coppercraft_model::file::kept_kicad_path(&header)
    {
        rows.push(Entry { name: file_name(&path), note: "KiCad originals".into() });
    }
    if !s.project.change_orders.is_empty() {
        let path = coppercraft_model::change_order::path_of(&header);
        rows.push(Entry { name: file_name(&path), note: "Change orders".into() });
    }
    rows
}

/// What the project format badge's popover was asked to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BadgeAct {
    Convert,
    Hide,
}

/// The popover of the project's format badge: what its source files are, the Convert action and
/// the per-project hide control. Returns the control that was clicked.
pub fn badge_menu(badge: &egui::Response, from: From) -> Option<BadgeAct> {
    let mut act = None;
    egui::Popup::menu(badge).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        let t = Tokens::get();
        ui.set_max_width(300.0);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(format!("This project came from {} files.", from.name())).strong().color(t.text)).selectable(false));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let cross = ui.add(egui::Button::new(RichText::new("\u{d7}").size(16.0).color(t.text_dim)).frame(false).min_size(egui::vec2(20.0, 20.0))).on_hover_text("Hide for this project");
                if cross.clicked() {
                    act = Some(BadgeAct::Hide);
                    ui.close();
                }
            });
        });
        ui.add(egui::Label::new(RichText::new(from.explains()).color(t.text_dim)).wrap().selectable(false));
        ui.add_space(4.0);
        if ui.button("Convert to CopperCraft").clicked() {
            act = Some(BadgeAct::Convert);
            ui.close();
        }
    });
    act
}

/// State kept for the convert window, where the imported files are and whether its project format badge was hidden.
#[derive(Default)]
pub struct State {
    pub(in crate::shell) window: Option<Window>,
    pub(in crate::shell) source: Option<PathBuf>,
    pub(in crate::shell) hidden: bool,
}

impl Shell {
    /// Whether the Projects panel shows the format badge and offers to convert an imported project that has no `.ccprj` yet.
    pub(in crate::shell) fn offered(&self) -> bool {
        from_session(&self.session).is_some() && !has_project_file(&self.session)
    }

    /// Open the Convert to CopperCraft window for an imported project, or say why not.
    pub(super) fn convert_open(&mut self) {
        let Some(from) = from_session(&self.session) else {
            self.messages.push("Convert to CopperCraft needs a project imported from KiCad or Altium. Open an imported project first.".into());
            return;
        };
        if has_project_file(&self.session) {
            self.messages.push("This project already has a CopperCraft project file, so there is nothing to convert.".into());
            return;
        }
        let source = self.convert.source.clone().or_else(|| source_folder(&self.session));
        let Some(source) = source else {
            self.messages.push("Convert to CopperCraft could not find the imported project's files. Open the imported project from its folder again, then try again.".into());
            return;
        };
        let folder = default_folder(&source);
        self.convert.window = Some(Window::open(&self.session, from, &source, folder));
    }

    /// File > Convert to CopperCraft...: open the window for an eligible imported project, or say why not.
    pub(super) fn convert_command(&mut self) {
        self.convert_open();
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
        self.run_job_writing("Convert to CopperCraft", true, work, move |shell, got| shell.convert_done(&seen, got));
    }

    fn convert_done(&mut self, seen: &(u64, u64, u64, bool, Option<PathBuf>), got: Result<(Session, Result<Value, Error>), String>) {
        let (mut copy, result) = match got {
            Ok((s, r)) => (Some(s), r),
            Err(why) => (None, Err(Error::Refused(why))),
        };
        let now = (self.session.project_generation(), self.session.project_replacement(), self.session.edits, self.session.dirty, self.session.path.clone());
        let result = match (copy.take(), result) {
            (Some(s), Ok(v)) if now == *seen => {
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
    use egui::{Event, Key, Modifiers, Pos2, Rect, vec2};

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

    /// A KiCad 10 project called `name` in `dir`, with board text so an import has a KiCad origin.
    fn kicad_project(dir: &Path, name: &str) -> PathBuf {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        s.run("pcb.place.text", json!({"board": 0, "at": ["5mm", "5mm"], "text": "Rev 1"})).unwrap();
        s.run("export.kicad", json!({"dir": dir, "name": name})).unwrap();
        for (end, version) in [("kicad_pcb", "20260206"), ("kicad_sch", "20260306")] {
            let file = dir.join(format!("{name}.{end}"));
            if let Ok(text) = std::fs::read_to_string(&file) {
                let at = text.find("(version ").expect("a version") + 9;
                std::fs::write(&file, format!("{}{version}{}", &text[..at], &text[at + 8..])).unwrap();
            }
        }
        dir.join(format!("{name}.kicad_pro"))
    }

    /// Import the KiCad project at `pro` from `script` and return where Convert starts.
    fn converted_from_script(script: &Path, pro: &Path) -> PathBuf {
        std::fs::write(script, json!([{"command": "project.import_kicad", "params": {"path": pro.to_string_lossy().into_owned()}}]).to_string()).unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.open_reporting(script);
        finish(&ctx, &mut shell);
        assert_eq!((shell.session.project.name.as_str(), shell.session.project.boards.len()), ("Thing", 1), "the script imported: {:?}", shell.messages.last());
        assert!(shell.session.came_from_kicad(), "the imported board has KiCad origins");
        shell.convert.source.expect("Convert remembers a source folder")
    }

    /// Every file under `dir`, by its path from `dir`.
    fn all_files(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        fn walk(root: &Path, at: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                let rel = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    out.insert(rel, std::fs::read(&path).unwrap());
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(dir, dir, &mut out);
        out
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

    fn shell_frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| shell.convert_window(ui.ctx()));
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
        let enter = vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }];
        assert_eq!(frame(&ctx, &w, enter).0, None, "Enter does not close the window while Convert is off");
        std::fs::remove_dir_all(&src).ok();
        std::fs::remove_dir_all(&target).ok();
    }

    #[test]
    fn the_window_shows_both_sides_points_and_buttons() {
        let dir = temp("window");
        std::fs::write(dir.join("Demo.kicad_pro"), "x").unwrap();
        let s = small("Demo");
        let w = Window::open(&s, From::KiCad, &dir, default_folder(&dir));
        let source = dir.file_name().expect("the temp folder has a name").to_string_lossy().into_owned();
        let expected = dir.parent().expect("the temp folder has a parent").join(format!("{source}-coppercraft"));
        assert_eq!(expected.parent(), dir.parent(), "the new folder is beside the source");
        assert_eq!(w.folder, expected, "the default folder is the sibling named after the source");
        let expected_text = expected.display().to_string();
        let tail: String = expected_text.chars().rev().take(36).collect::<Vec<_>>().into_iter().rev().collect();
        let expected_name = expected.file_name().expect("the new folder has a name").to_string_lossy().into_owned();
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
            "Change...",
            "Files made for git",
            "One line for each object, so two people can work on one design and merge.",
            "Everything CopperCraft can store is kept",
            "Its sheets, boards and parts stay together.",
            "A library for this project",
            "Its 1 part stays with the design.",
            "You can still export to KiCad.",
        ] {
            assert!(texts.iter().any(|t| t.0 == want), "missing {want:?} in {texts:?}");
        }
        assert!(
            !texts.iter().any(|t| ["signal harnesses", "panels", "3D model", "pictures", "the company logo"].iter().any(|w| t.0.contains(w))),
            "no features the design lacks are claimed: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t.0 == expected_text || t.0.ends_with(tail.as_str()) || t.0.ends_with(expected_name.as_str())),
            "the destination folder is shown: {texts:?}"
        );
        let at = texts.iter().find(|t| t.0 == "Convert").expect("the Convert button").1.center();
        let mut got = None;
        for events in fake::click(at) {
            let (act, _) = frame(&ctx, &w, events);
            got = act.or(got);
        }
        assert_eq!(got, Some(Act::Convert));
        assert_eq!(std::fs::read_to_string(dir.join("Demo.kicad_pro")).unwrap(), "x", "the source is unchanged");
        assert!(!expected.exists(), "opening the window creates no folder beside the source");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_window_lists_real_project_assets_and_their_preview_files() {
        let dir = temp("assets");
        std::fs::write(dir.join("Demo.kicad_pro"), "x").unwrap();
        let mut s = small("Demo");
        let picture = s.project.add_image(b"picture".to_vec());
        s.project.sheets[0].items.push(
            sch::Item {
                id: coppercraft_model::Id(900),
                origin: None,
                style: Default::default(),
                kind: sch::Kind::Image(sch::Image { a: coppercraft_model::geom::Point::ZERO, b: coppercraft_model::geom::Point::ZERO, hash: picture.clone(), keep_aspect: false, border: false }),
            }
            .into(),
        );
        s.project.harness_types.push(sch::HarnessType { name: "SPI".into(), signals: vec!["SCK".into()] });
        s.project.boards[0].arrays.push(coppercraft_model::pcb::EmbeddedBoard {
            id: coppercraft_model::Id(901),
            child: "Board.ccpcb".into(),
            at: coppercraft_model::geom::Point::ZERO,
            rows: 1,
            cols: 2,
            spacing: coppercraft_model::geom::Point::ZERO,
            rotation: 0.0,
            mirror: false,
        });
        let model = coppercraft_model::Model::new(coppercraft_model::Id(902), "Box.step".into(), b"ISO-10303-21; box".to_vec());
        let model_file = format!("models/{}.step", model.sha256());
        s.project.models.push(model);
        s.project.logo = b"logo".to_vec().into();
        let picture_file = format!("images/{picture}.png");

        let w = Window::open(&s, From::KiCad, &dir, default_folder(&dir));
        let detail = w.points.iter().find(|p| p.0.as_str() == "Everything CopperCraft can store is kept").map(|p| p.1.as_str()).expect("the kept-files point");
        for want in ["1 panel", "signal harnesses", "1 3D model", "1 picture", "the company logo"] {
            assert!(detail.contains(want), "{want} in {detail:?}");
        }
        let note = |name: &str| w.right.iter().find(|e| e.name.as_str() == name).map(|e| e.note.clone());
        assert_eq!(note(&model_file).as_deref(), Some("3D model"), "the preview lists the Save As model path: {:?}", w.right.iter().map(|e| &e.name).collect::<Vec<_>>());
        assert_eq!(note(coppercraft_model::file::LOGO_FILE).as_deref(), Some("Logo"));
        assert_eq!(note(&picture_file).as_deref(), Some("Picture"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_altium_window_offers_new_files_without_promising_to_overwrite_originals() {
        let dir = temp("altium-export");
        std::fs::write(dir.join("Demo.PrjPcb"), "x").unwrap();
        let s = small("Demo");
        let w = Window::open(&s, From::Altium, &dir, default_folder(&dir));
        let ctx = egui::Context::default();
        let texts = warm(&ctx, &w);
        assert!(texts.iter().any(|t| t.0 == "You can still export to Altium as new files."), "{texts:?}");
        assert!(!texts.iter().any(|t| t.0 == "You can still export to Altium."), "{texts:?}");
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
    fn convert_preview_lists_exactly_the_project_files_it_writes() {
        let root = temp("preview-files");
        let kicad = root.join("design");
        std::fs::create_dir_all(&kicad).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        let snapshot = |dir: &Path| -> Vec<(String, Vec<u8>)> {
            let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(dir)
                .unwrap()
                .flatten()
                .filter(|e| e.path().is_file())
                .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
                .collect();
            files.sort();
            files
        };
        let before = snapshot(&kicad);
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("project.import_kicad", json!({"path": pro.to_string_lossy().into_owned()})).unwrap();
        assert!(shell.session.came_from_kicad());
        shell.convert_open();
        let win = shell.convert.window.as_ref().expect("the Convert window opens");
        let preview: BTreeSet<String> = win.right.iter().map(|e| e.name.clone()).collect();
        assert!(preview.contains("Thing.cckicad"), "the preview lists the KiCad files Save As keeps: {preview:?}");
        assert!(!preview.iter().any(|n| n.ends_with(".cclib")), "no library is promised when the design has no parts: {preview:?}");
        assert!(!win.points.iter().any(|p| p.0.as_str() == "A library for this project"), "the points promise no library when the design has no parts: {:?}", win.points);
        let new = win.folder.clone();
        shell.convert_act(Act::Convert);
        finish(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "the window closed: {:?}", shell.convert.window.as_ref().map(|w| w.error.clone()));
        let actual: BTreeSet<String> = std::fs::read_dir(&new)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with(".git"))
            .collect();
        assert_eq!(actual, preview, "the preview lists exactly the files Convert writes");
        assert_eq!(snapshot(&kicad), before, "Convert leaves the KiCad source bytes alone");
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

    pub(super) fn panel_frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Vec<(String, Rect)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(420.0, 500.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| shell.pn_projects(ui));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()))) } else { None }).collect()
    }

    pub(super) fn panel_click(ctx: &egui::Context, shell: &mut Shell, at: Pos2) -> Vec<(String, Rect)> {
        panel_frame(ctx, shell, vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            panel_frame(ctx, shell, vec![Event::PointerButton { pos: at, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE }]);
        }
        panel_frame(ctx, shell, vec![])
    }

    pub(super) fn panel_at(texts: &[(String, Rect)], what: &str) -> Pos2 {
        texts.iter().rfind(|t| t.0 == what).unwrap_or_else(|| panic!("{what} is not in {:?}", texts.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center()
    }

    fn hide_badge(ctx: &egui::Context, shell: &mut Shell, from: From) {
        let texts = panel_frame(ctx, shell, vec![]);
        let menu = panel_click(ctx, shell, panel_at(&texts, from.name()));
        let _ = panel_click(ctx, shell, panel_at(&menu, "\u{d7}"));
        assert!(shell.convert.hidden, "the badge is hidden for this project");
    }

    #[test]
    fn the_format_badge_offers_convert_and_can_be_hidden() {
        let root = temp("badge");
        let src = root.join("Demo");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("Demo.PrjPcb"), "x").unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: src.join("Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        shell.rebuild_docs();
        panel_frame(&ctx, &mut shell, vec![]);
        let texts = panel_frame(&ctx, &mut shell, vec![]);
        let name = texts.iter().find(|t| t.0 == "Demo").expect("the project name").1;
        let badge = texts.iter().find(|t| t.0 == "Altium").expect("the project format badge").1;
        assert!(badge.left() > name.right() && (badge.center().y - name.center().y).abs() < 4.0, "the badge is beside the project name: {name:?} {badge:?}");
        let menu = panel_click(&ctx, &mut shell, panel_at(&texts, "Altium"));
        assert!(menu.iter().any(|t| t.0 == "This project came from Altium files."), "{menu:?}");
        assert!(menu.iter().any(|t| t.0.contains("not the Altium files")), "Saving does not claim to write Altium files: {menu:?}");
        assert!(menu.iter().any(|t| t.0 == "Convert to CopperCraft"), "the existing Convert action is offered: {menu:?}");
        assert!(!menu.iter().any(|t| t.0.to_lowercase().contains("save to altium")), "no claim of direct Save to Altium: {menu:?}");
        let after = panel_click(&ctx, &mut shell, panel_at(&menu, "Convert to CopperCraft"));
        assert!(shell.convert.window.is_some(), "the Convert action opens the existing window");
        assert_eq!(shell.convert.window.as_ref().unwrap().from, From::Altium);
        assert!(after.iter().any(|t| t.0 == "Altium"), "the badge stays after opening Convert");
        hide_badge(&ctx, &mut shell, From::Altium);
        let texts = panel_frame(&ctx, &mut shell, vec![]);
        assert!(!texts.iter().any(|t| t.0 == "Altium"), "the cross hides the badge: {texts:?}");
        std::fs::remove_dir_all(&root).ok();
        let shell = Shell::new(&ctx, None);
        assert!(!shell.offered());
    }

    #[test]
    fn the_badge_is_only_for_an_import_without_a_ccprj() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        panel_frame(&ctx, &mut shell, vec![]);
        let texts = panel_frame(&ctx, &mut shell, vec![]);
        assert!(!texts.iter().any(|t| matches!(t.0.as_str(), "KiCad" | "Altium")), "a CopperCraft project has no import badge: {texts:?}");
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: PathBuf::from("/tmp/Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        shell.rebuild_docs();
        panel_frame(&ctx, &mut shell, vec![]);
        assert!(panel_frame(&ctx, &mut shell, vec![]).iter().any(|t| t.0 == "Altium"), "an imported project shows its badge");
        shell.session.path = Some(PathBuf::from("/tmp/Demo.ccprj"));
        let texts = panel_frame(&ctx, &mut shell, vec![]);
        assert!(!texts.iter().any(|t| t.0 == "Altium"), "a saved CopperCraft project has no Convert badge: {texts:?}");
    }

    #[test]
    fn the_kicad_badge_explains_the_source_and_keeps_the_save_confirmation() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut s = small("Demo");
        s.project.sheets[0].items[0].origin = Some(coppercraft_model::Origin { file: "Demo.kicad_sch".into(), stream: String::new(), index: 0 });
        shell.replace_project_session(s);
        shell.rebuild_docs();
        panel_frame(&ctx, &mut shell, vec![]);
        let texts = panel_frame(&ctx, &mut shell, vec![]);
        assert!(texts.iter().any(|t| t.0 == "KiCad"), "the KiCad badge is shown: {texts:?}");
        let menu = panel_click(&ctx, &mut shell, panel_at(&texts, "KiCad"));
        assert!(menu.iter().any(|t| t.0 == "This project came from KiCad files."), "{menu:?}");
        assert!(menu.iter().any(|t| t.0.contains("Saving asks before it writes into the KiCad files")), "{menu:?}");
        assert!(menu.iter().any(|t| t.0 == "Convert to CopperCraft"), "{menu:?}");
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

    #[test]
    fn cancel_closes_the_convert_window() {
        let dir = temp("cancel");
        std::fs::write(dir.join("Demo.kicad_pro"), "x").unwrap();
        let s = small("Demo");
        let w = Window::open(&s, From::KiCad, &dir, default_folder(&dir));
        let ctx = egui::Context::default();
        let texts = warm(&ctx, &w);
        let at = texts.iter().find(|t| t.0 == "Cancel").expect("the Cancel button").1.center();
        let mut got = None;
        for events in fake::click(at) {
            let (act, _) = frame(&ctx, &w, events);
            got = act.or(got);
        }
        assert_eq!(got, Some(Act::Close));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn convert_reopens_after_cancel_and_finishes_without_touching_the_source() {
        let root = temp("cancel-reopen");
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
        shell_click(&ctx, &mut shell, "Cancel");
        assert!(shell.convert.window.is_none(), "Cancel closes the Convert window");
        assert!(!shell.job_running(), "cancelling leaves no task running");
        let new = root.join("Demo-coppercraft");
        assert!(!new.exists(), "cancelling writes no new project");
        assert!(shell.session.path.is_none(), "no CopperCraft project is open yet");
        assert!(shell.offered(), "the project still offers to convert");
        for (f, old) in files.iter().zip(&before) {
            assert_eq!(&std::fs::read(src.join(f)).unwrap(), old, "{f} is untouched after Cancel");
        }
        shell.convert_open();
        let win = shell.convert.window.as_ref().expect("Convert reopens after Cancel");
        assert_eq!(win.folder, new, "the reopened window starts from the default new folder");
        assert!(win.can_convert(), "the new folder is still empty");
        assert!(win.error.is_none(), "the reopened window has no stale error");
        shell_click(&ctx, &mut shell, "Convert");
        finish(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "the window closed: {:?}", shell.convert.window.as_ref().map(|w| w.error.clone()));
        let expected = new.join("Demo.ccprj");
        assert!(expected.is_file(), "the new project was written");
        assert_eq!(shell.session.path.as_deref(), Some(expected.as_path()), "the new project is open");
        assert!(!shell.session.dirty, "the converted project is saved");
        assert!(!shell.offered(), "the converted project no longer offers to convert");
        for (f, old) in files.iter().zip(&before) {
            assert_eq!(&std::fs::read(src.join(f)).unwrap(), old, "{f} is untouched after Convert");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn an_imported_project_without_a_ccprj_is_offered_convert() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        assert!(!shell.offered(), "a project made here has nothing to convert");
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: PathBuf::from("/tmp/Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        assert!(shell.offered(), "an imported project offers to convert");
        shell.session.path = Some(PathBuf::from("/tmp/Demo.ccprj"));
        assert!(!shell.offered(), "a saved CopperCraft project has nothing to convert");
    }

    #[test]
    fn script_convert_source_stays_in_its_sibling_project_folder() {
        let root = temp("source-sibling");
        let kicad = root.join("design");
        let scripts = root.join("design-tools");
        std::fs::create_dir_all(&kicad).unwrap();
        std::fs::create_dir_all(&scripts).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        let source = converted_from_script(&scripts.join("import.json"), &pro);
        assert_eq!(source.canonicalize().unwrap(), kicad.canonicalize().unwrap());
        assert_ne!(source.canonicalize().unwrap(), scripts.canonicalize().unwrap(), "not the script's sibling folder");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn script_convert_source_uses_the_nested_imported_folder() {
        let root = temp("source-nested-project");
        let kicad = root.join("work").join("design").join("kicad");
        std::fs::create_dir_all(&kicad).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        let script = root.join("work").join("import.json");
        let source = converted_from_script(&script, &pro);
        assert_eq!(source.canonicalize().unwrap(), kicad.canonicalize().unwrap());
        assert_ne!(source.canonicalize().unwrap(), script.parent().unwrap().canonicalize().unwrap(), "not the script's folder");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn script_convert_source_widens_from_a_nested_script_to_the_imported_folder() {
        let root = temp("source-nested-script");
        let kicad = root.join("design");
        let scripts = kicad.join("tools").join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        let source = converted_from_script(&scripts.join("import.json"), &pro);
        assert_eq!(source.canonicalize().unwrap(), kicad.canonicalize().unwrap());
        assert_ne!(source.canonicalize().unwrap(), scripts.canonicalize().unwrap(), "not the script's nested folder");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn convert_in_the_file_menu_works_after_the_offer_is_hidden_and_keeps_the_originals() {
        let root = temp("menu-altium");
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
        for menus in [&shell.ui.sch_menus, &shell.ui.pcb_menus] {
            let path = super::super::guide::menu_path(menus, "project.convert").expect("Convert is in the File menu");
            assert_eq!(path.iter().map(String::as_str).collect::<Vec<_>>(), ["File", "Convert to CopperCraft"]);
        }
        hide_badge(&ctx, &mut shell, From::Altium);
        assert!(shell.offered(), "dismissing the badge keeps the project eligible");
        for menus in [&shell.ui.sch_menus, &shell.ui.pcb_menus] {
            let path = super::super::guide::menu_path(menus, "project.convert").expect("Convert stays in the File menu");
            assert_eq!(path.iter().map(String::as_str).collect::<Vec<_>>(), ["File", "Convert to CopperCraft"]);
        }
        shell.dispatch("project.convert");
        let win = shell.convert.window.as_ref().expect("File > Convert opens the window after dismissal");
        assert_eq!(win.from, From::Altium);
        assert_eq!(win.folder, default_folder(&src));
        for (f, old) in files.iter().zip(&before) {
            assert_eq!(&std::fs::read(src.join(f)).unwrap(), old, "{f} is untouched when Convert opens");
        }
        shell.convert_act(Act::Convert);
        finish(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "the window closed: {:?}", shell.convert.window.as_ref().map(|w| w.error.clone()));
        let expected = root.join("Demo-coppercraft").join("Demo.ccprj");
        assert!(expected.is_file(), "the new project was written");
        assert_eq!(shell.session.path.as_deref(), Some(expected.as_path()), "the new project is open");
        for (f, old) in files.iter().zip(&before) {
            assert_eq!(&std::fs::read(src.join(f)).unwrap(), old, "{f} is untouched after Convert");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn convert_in_the_file_menu_reaches_a_kicad_project_after_dismissal_without_writing() {
        let root = temp("menu-kicad");
        let kicad = root.join("design");
        std::fs::create_dir_all(&kicad).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        assert!(pro.is_file(), "the fixture has a project file");
        let files: Vec<PathBuf> = ["Thing.kicad_pro", "Thing.kicad_sch", "Thing.kicad_pcb"].into_iter().map(|f| kicad.join(f)).filter(|p| p.is_file()).collect();
        let before: Vec<Vec<u8>> = files.iter().map(|p| std::fs::read(p).unwrap()).collect();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("project.import_kicad", json!({"path": pro.to_string_lossy().into_owned()})).unwrap();
        assert!(shell.session.came_from_kicad());
        assert!(shell.offered());
        hide_badge(&ctx, &mut shell, From::KiCad);
        assert!(shell.offered(), "dismissing the badge keeps the KiCad project eligible");
        shell.dispatch("project.convert");
        let win = shell.convert.window.as_ref().expect("File > Convert opens the window after dismissal");
        assert_eq!(win.from, From::KiCad);
        for (p, old) in files.iter().zip(&before) {
            assert_eq!(&std::fs::read(p).unwrap(), old, "{} is untouched", p.display());
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn convert_in_the_file_menu_explains_when_there_is_nothing_to_convert() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.dispatch("project.convert");
        assert!(shell.convert.window.is_none());
        let said: Vec<&str> = shell.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert!(said.iter().any(|m| m.contains("imported from KiCad or Altium")), "{said:?}");
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: PathBuf::from("/tmp/Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        shell.session.path = Some(PathBuf::from("/tmp/Demo.ccprj"));
        let before = shell.messages.len();
        shell.dispatch("project.convert");
        assert!(shell.convert.window.is_none());
        let new: Vec<&str> = shell.messages.items.iter().skip(before).map(|m| m.text.as_str()).collect();
        assert!(new.iter().any(|m| m.contains("already has a CopperCraft project file")), "{new:?}");
    }

    #[test]
    fn hiding_the_convert_offer_is_only_for_that_project() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        let mut s = small("Demo");
        s.project.sheets[0].imported = 1;
        s.project.altium = Some(coppercraft_model::AltiumLink { path: PathBuf::from("/tmp/Demo.PrjPcb"), ..Default::default() });
        shell.replace_project_session(s);
        hide_badge(&ctx, &mut shell, From::Altium);
        assert!(!panel_frame(&ctx, &mut shell, vec![]).iter().any(|t| t.0 == "Altium"), "the badge is hidden for this project");
        let mut next = small("Next");
        next.project.sheets[0].imported = 1;
        next.project.altium = Some(coppercraft_model::AltiumLink { path: PathBuf::from("/tmp/Next.PrjPcb"), ..Default::default() });
        shell.replace_project_session(next);
        assert!(!shell.convert.hidden, "opening another imported project shows the badge again");
        assert!(shell.offered());
        let texts = panel_frame(&ctx, &mut shell, vec![]);
        assert!(texts.iter().any(|t| t.0 == "Altium"), "the next project shows its format badge: {texts:?}");
    }

    #[test]
    fn missing_source_after_opening_reports_it_without_writing_beside_the_script() {
        let root = temp("source-missing");
        let kicad = root.join("design");
        let scripts = root.join("scripts");
        std::fs::create_dir_all(&kicad).unwrap();
        std::fs::create_dir_all(&scripts).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        let script = scripts.join("import.json");
        std::fs::write(&script, json!([{"command": "project.import_kicad", "params": {"path": pro.to_string_lossy().into_owned()}}]).to_string()).unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.open_reporting(&script);
        finish(&ctx, &mut shell);
        assert!(shell.session.came_from_kicad(), "the imported board has KiCad origins");
        let source = shell.convert.source.clone().expect("Convert remembers the imported folder");
        assert_eq!(source.canonicalize().unwrap(), kicad.canonicalize().unwrap(), "the source is the imported folder, not the script's");
        std::fs::remove_dir_all(&kicad).unwrap();
        assert!(!source.exists(), "the source folder is gone after opening");
        shell.convert_open();
        let win = shell.convert.window.as_ref().expect("the window opens for the imported project");
        assert_eq!(win.folder, source.parent().unwrap().join("design-coppercraft"), "the new folder stays beside the imported folder");
        assert!(!win.right.iter().any(|e| e.name.ends_with(".cckicad")), "the preview lists no kept KiCad file when the source is gone: {:?}", win.right.iter().map(|e| &e.name).collect::<Vec<_>>());
        shell.convert_act(Act::Convert);
        finish(&ctx, &mut shell);
        let said: Vec<&str> = shell.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert!(
            said.iter().any(|m| m.contains("the KiCad files were not kept") && m.contains("Thing.kicad_pcb") && m.contains("not there")),
            "the missing source is reported: {said:?}"
        );
        assert_eq!(std::fs::read_dir(&scripts).unwrap().count(), 1, "nothing is written beside the script");
        assert!(!scripts.join("Thing-coppercraft").exists(), "the script folder is not the fallback location");
        let new = source.parent().unwrap().join("design-coppercraft");
        assert!(new.join("Thing.ccprj").is_file(), "the new project was written beside the missing source");
        assert!(!new.join("Thing.cckicad").exists(), "no kept KiCad file was written when the source is gone");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn same_size_source_edit_is_reported_and_no_fixture_file_is_clobbered() {
        let root = temp("same-size-edit");
        let kicad = root.join("design");
        let scripts = root.join("scripts");
        std::fs::create_dir_all(&kicad).unwrap();
        std::fs::create_dir_all(&scripts).unwrap();
        let pro = kicad_project(&kicad, "Thing");
        let script = scripts.join("import.json");
        std::fs::write(&script, json!([{"command": "project.import_kicad", "params": {"path": pro.to_string_lossy().into_owned()}}]).to_string()).unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.open_reporting(&script);
        finish(&ctx, &mut shell);
        assert!(shell.session.came_from_kicad(), "the imported board has KiCad origins");
        let source = shell.convert.source.clone().expect("Convert remembers the imported folder");
        assert_eq!(source.canonicalize().unwrap(), kicad.canonicalize().unwrap(), "the source is the imported folder, not the script's");

        // A same-byte-count edit outside CopperCraft: size alone cannot tell it from what was read.
        let board = kicad.join("Thing.kicad_pcb");
        let before = std::fs::read_to_string(&board).unwrap();
        let edited = before.replace("Rev 1", "Rev 2");
        assert_ne!(edited, before, "the fixture has the board text");
        std::fs::write(&board, &edited).unwrap();
        assert_eq!(edited.as_bytes().len(), before.as_bytes().len(), "the edit keeps the byte count");
        let fixtures = all_files(&kicad);

        shell.convert_open();
        assert!(shell.convert.window.is_some(), "the window opens for the imported project");
        shell.convert_act(Act::Convert);
        finish(&ctx, &mut shell);
        assert!(shell.convert.window.is_none(), "the window closed: {:?}", shell.convert.window.as_ref().map(|w| w.error.clone()));
        let said: Vec<&str> = shell.messages.items.iter().map(|m| m.text.as_str()).collect();
        assert!(
            said.iter().any(|m| m.contains("the KiCad files were not kept") && m.contains("Thing.kicad_pcb") && m.contains("changed")),
            "the same-size external edit is reported: {said:?}"
        );
        assert_eq!(all_files(&kicad), fixtures, "no fixture file was written over");
        let new = source.parent().unwrap().join("design-coppercraft");
        assert!(new.join("Thing.ccprj").is_file(), "the new project was still written");
        assert!(!new.join("Thing.cckicad").exists(), "no copy of the changed files was kept");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn unresolved_source_reports_the_fix_without_writing_or_changing_the_project() {
        for (file, from) in [("Demo.kicad_sch", From::KiCad), ("Demo.SchDoc", From::Altium)] {
            let root = temp(&format!("unresolved-{}", from.name().to_lowercase()));
            let ctx = egui::Context::default();
            let mut shell = Shell::new(&ctx, None);
            let mut s = small("Demo");
            s.project.sheets[0].items[0].origin = Some(coppercraft_model::Origin { file: file.into(), stream: String::new(), index: 0 });
            shell.replace_project_session(s);
            shell.session.altium_originals = Some(root.clone());
            assert_eq!(super::from_session(&shell.session), Some(from));
            assert!(shell.offered(), "the imported project offers Convert");
            let (dirty, edits, path) = (shell.session.dirty, shell.session.edits, shell.session.path.clone());
            shell.convert_open();
            assert!(shell.convert.window.is_none(), "there is no source folder to show");
            let said: Vec<&str> = shell.messages.items.iter().map(|m| m.text.as_str()).collect();
            assert!(said.iter().any(|m| m.contains("could not find the imported project's files") && m.contains("Open the imported project from its folder again")), "the fix is in Messages: {said:?}");
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0, "nothing is written");
            assert_eq!((shell.session.dirty, shell.session.edits, shell.session.path.clone()), (dirty, edits, path));
            std::fs::remove_dir_all(&root).ok();
        }
    }
}

#[cfg(test)]
#[path = "convert_regression_tests.rs"]
mod regression_tests;
