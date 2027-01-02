//! The Home page: a document tab shown at start when no project was given. It opens with one large
//! board and the ways to begin (hero.rs), after a short launch (launch.rs). Below come all projects
//! with a picture of each (wall.rs, pictures.rs), or for somebody new more examples (shelf.rs), then
//! What's new (shell/whats_new.rs), Learn and the first shortcuts.
//! Recent projects live in the app data folder (recent.txt, one `unix seconds<TAB>path` per line,
//! and pinned.txt, one path per line). Dev runs (`COPPERCRAFT_SHOT`) start in the editor unless
//! `COPPERCRAFT_HOME=1`. No automated run touches the person's own files: it has Recent only in
//! the folder `COPPERCRAFT_HOME_DATA` names.

mod big;
mod film;
mod hero;
mod launch;
mod pictures;
mod shelf;
mod stage;
mod trace;
mod wall;

use super::prefs;
use super::{Shell, new_project};
use egui::{Align2, Color32, FontId, Rect, RichText, Pos2, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, WidgetInfo, pos2, vec2};
use egui::Role;
use solidcraft_theme::Tokens;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const RECENT_MAX: usize = 10;
pub(super) const COPPER: Color32 = Color32::from_rgb(0xE8, 0x8D, 0x55);

/// The examples shown first: a list, so boards downloaded from their makers can join it (#854).
const FEATURED: [usize; 3] = [3, 5, 4];

/// The examples not in [`FEATURED`].
fn other_examples() -> impl Iterator<Item = usize> {
    (0..EXAMPLES.len()).filter(|i| !FEATURED.contains(i))
}

/// A bundled example: its picture (made by scripts/home-images.sh) and the command script it
/// opens, which is also a file under examples/.
pub(super) struct Example {
    pub name: &'static str,
    pub about: &'static str,
    /// The script, relative to the repository root.
    #[cfg_attr(not(test), allow(dead_code))]
    pub path: &'static str,
    pub source: &'static str,
    pub picture: &'static [u8],
}

macro_rules! example {
    ($name:expr, $about:expr, $path:expr, $pic:expr) => {
        Example { name: $name, about: $about, path: $path, source: include_str!(concat!("../../../../../", $path)), picture: include_bytes!(concat!("../../../assets/home/", $pic, ".png")) }
    };
}

pub(super) const EXAMPLES: [Example; 6] = [
    example!("LED Board", "A header, a resistor and an LED on a small two-layer board", "examples/led-board/design.json", "led-board"),
    example!("USB LED Board", "USB-C, a 3.3 V LDO, an LED and a button, routed", "examples/usb_led_board.json", "usb-led-board"),
    example!("RP2040 Minimal", "An RP2040 with USB-C, flash and a crystal on two layers", "examples/rp2040-min/design.json", "rp2040-min"),
    example!("RP2040 Hierarchy Demo", "Six schematic sheets and a routed 33-part board", "examples/rp2040-hierarchy/design.json", "rp2040-hierarchy"),
    example!("USB 4-Layer", "USB-C to a microcontroller on a four-layer stack-up", "examples/usb-4layer/design.json", "usb-4layer"),
    example!("USB Hub", "A 4-port USB 2.0 hub controller test board", "examples/usb-hub/design.json", "usb-hub"),
];

const SHORTCUTS: [(&[&str], &str); 5] = [
    (&["P", "P"], "Place a part"),
    (&["P", "W"], "Draw a wire"),
    (&["D", "U"], "Update the PCB from the schematic"),
    (&["P", "T"], "Route a track"),
    (&["T", "D", "R"], "Run the design rule check"),
];

pub struct State {
    /// The Home tab is the one shown.
    pub active: bool,
    /// Where Recent, the pins and the pictures are kept; none in a test or an unwatched run.
    dir: Option<PathBuf>,
    recent: Vec<PathBuf>,
    pinned: Vec<PathBuf>,
    /// The app was used before this start, as it was before this start wrote anything.
    pub(super) used: bool,
    /// When each recent project was last opened, in unix seconds.
    opened: HashMap<PathBuf, u64>,
    search: String,
    pictures: pictures::Pictures,
    hero: hero::Hero,
    /// The pictures of the bundled examples.
    examples: Vec<Option<TextureHandle>>,
    /// What's new lists every release instead of the running one.
    pub(super) all_notes: bool,
    pub(super) error: Option<String>,
    /// The open project's path, and the same as Recent lists it: asked of the disk once.
    real: Option<(PathBuf, PathBuf)>,
    /// The project open now, as last written to open.txt.
    kept: Option<PathBuf>,
    /// Opening the last session's project: Home stays in front.
    pub(super) resuming: bool,
}

/// Recent, when each was opened, and the pins as the files in `dir` hold them now.
fn read_lists(dir: Option<&Path>) -> (Vec<PathBuf>, HashMap<PathBuf, u64>, Vec<PathBuf>) {
    let text = |name: &str| dir.and_then(|d| std::fs::read_to_string(d.join(name)).ok()).unwrap_or_default();
    let mut pinned: Vec<PathBuf> = vec![];
    for line in text("pinned.txt").lines().filter(|l| !l.is_empty()) {
        let path = PathBuf::from(line);
        if !pinned.contains(&path) {
            pinned.push(path);
        }
    }
    let (mut recent, mut opened) = (vec![], HashMap::new());
    for line in text("recent.txt").lines() {
        if let Some((secs, path)) = line.split_once('\t')
            && let Ok(secs) = secs.parse()
            && !path.is_empty()
        {
            let path = PathBuf::from(path);
            if !opened.contains_key(&path) {
                opened.insert(path.clone(), secs);
                recent.push(path);
            }
        }
    }
    (recent, opened, pinned)
}

impl State {
    pub fn new(show: bool) -> Self {
        Self::at(data_dir(), show)
    }

    fn at(dir: Option<PathBuf>, show: bool) -> Self {
        let (recent, opened, pinned) = read_lists(dir.as_deref());
        let used = !recent.is_empty() || has_settings(dir.as_deref());
        let pictures = pictures::Pictures::new(dir.as_deref());
        let mut state = Self { active: show, dir, recent, pinned, used, opened, search: String::new(), pictures, hero: hero::Hero::new(), examples: vec![], all_notes: false, error: None, real: None, kept: None, resuming: false };
        let gone = state.trim();
        if !gone.is_empty() {
            state.write();
            for path in gone {
                state.pictures.remove(&path);
            }
        }
        state
    }

    /// Read the lists as they are on disk now: another window may have changed them.
    fn reload(&mut self) {
        if self.dir.is_some() {
            let (recent, opened, pinned) = read_lists(self.dir.as_deref());
            (self.recent, self.opened, self.pinned) = (recent, opened, pinned);
        }
    }

    /// Keep note of the project that is open, for the next start.
    pub(super) fn keep_open(&mut self, path: Option<&Path>) {
        if self.kept.as_deref() == path || self.resuming {
            return;
        }
        self.kept = path.map(Path::to_path_buf);
        if let Some(file) = self.open_file() {
            write_open(&file, path);
        }
    }

    /// The file naming the project that is open, so the next start opens it again.
    fn open_file(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("open.txt"))
    }

    /// Recent projects, newest first.
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    /// File > Recent Projects > Clear Recent Projects. Pinned projects stay.
    pub fn clear_recent(&mut self) {
        self.reload();
        self.recent.retain(|p| self.pinned.contains(p));
        self.opened.retain(|p, _| self.pinned.contains(p));
        self.write();
        self.pictures.keep(&self.recent);
    }

    /// Put a project at the top of Recent, unless nobody is watching: an automated run opens files
    /// the person did not. Gives the path as listed.
    pub fn remember(&mut self, path: &Path) -> Option<PathBuf> {
        if (self.dir.is_none() && super::recovery::automated()) || !path.extension().is_some_and(|e| e == "ccprj" || e == "ccsch" || e == "ccpcb") {
            return None;
        }
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.reload();
        self.recent.retain(|p| *p != path);
        self.opened.insert(path.clone(), now());
        self.recent.insert(0, path.clone());
        let gone = self.trim();
        self.write();
        for path in gone {
            self.pictures.remove(&path);
        }
        // A save may have put a file where there was none.
        self.real = None;
        Some(path)
    }

    /// Drop the oldest projects that are not pinned once there are more than [`RECENT_MAX`].
    fn trim(&mut self) -> Vec<PathBuf> {
        let mut gone = vec![];
        while self.recent.len() > RECENT_MAX {
            let Some(i) = (1..self.recent.len()).rev().find(|&i| !self.pinned.contains(&self.recent[i])) else { break };
            let path = self.recent.remove(i);
            self.opened.remove(&path);
            gone.push(path);
        }
        gone
    }

    fn set_pin(&mut self, path: &Path, pin: bool) {
        self.reload();
        let gone = match (pin, self.pinned.iter().position(|p| p == path)) {
            (true, None) => {
                self.pinned.push(path.to_path_buf());
                vec![]
            }
            (false, Some(i)) => {
                self.pinned.remove(i);
                self.trim()
            }
            _ => return,
        };
        self.write();
        for path in gone {
            self.pictures.remove(&path);
        }
    }

    /// Take a project off the list.
    fn forget(&mut self, path: &Path) {
        self.reload();
        self.recent.retain(|p| p != path);
        self.pinned.retain(|p| p != path);
        self.opened.remove(path);
        self.write();
        self.pictures.remove(path);
    }

    /// Pictures are still being read or made.
    pub(super) fn loading(&self) -> bool {
        self.active && (self.pictures.waiting > 0 || self.pictures.staging.is_some() || self.hero.loading())
    }

    /// Take the projects off the list whose temporary folder was cleaned away, unless pinned.
    fn forget_temporary(&mut self) {
        let is_gone = |home: &Self, p: &PathBuf| home.pictures.card(p).is_some_and(|c| c.missing == Some(pictures::NO_FOLDER)) && temporary(p);
        if !self.recent.iter().any(|p| is_gone(self, p)) {
            return;
        }
        self.reload();
        let gone: Vec<PathBuf> = self.recent.iter().filter(|p| is_gone(self, p) && !self.pinned.contains(p)).cloned().collect();
        for path in gone {
            self.forget(&path);
        }
    }

    fn write(&self) {
        let Some(dir) = &self.dir else { return };
        let recent: String = self.recent.iter().map(|p| format!("{}\t{}\n", self.opened.get(p).copied().unwrap_or(0), p.display())).collect();
        let pinned: String = self.pinned.iter().map(|p| format!("{}\n", p.display())).collect();
        let _ = std::fs::create_dir_all(dir);
        for (name, text) in [("recent.txt", recent), ("pinned.txt", pinned)] {
            let file = dir.join(name);
            if text.is_empty() {
                let _ = std::fs::remove_file(file);
            } else {
                let _ = coppercraft_model::file::write_atomic(&file, text.as_bytes());
            }
        }
    }
}

/// Whether `path` was in a folder for temporary files, where what is gone does not come back.
fn temporary(path: &Path) -> bool {
    // Recent lists full paths, which on Windows start with `\\?\` and have no short names. Asked of the disk once.
    static FULL: LazyLock<Option<PathBuf>> = LazyLock::new(|| std::env::temp_dir().canonicalize().ok());
    path.starts_with(std::env::temp_dir()) || FULL.as_ref().is_some_and(|d| path.starts_with(d)) || ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"].iter().any(|d| path.starts_with(d))
}

/// The app data folder. A test has none, and an automated run only the one it was given.
fn data_dir() -> Option<PathBuf> {
    if cfg!(test) {
        None
    } else if super::recovery::automated() {
        std::env::var_os("COPPERCRAFT_HOME_DATA").map(PathBuf::from)
    } else {
        eframe::storage_dir("Coppercraft")
    }
}

/// Whether an earlier start left its preferences or panel layout in the app data folder `dir`: the
/// recent projects can be cleared.
pub(super) fn has_settings(dir: Option<&Path>) -> bool {
    dir.is_some_and(|d| ["prefs.json", "layout.json"].iter().any(|f| d.join(f).is_file()))
}

/// Whether Home shows at start: when no project was given, except in dev runs.
pub fn at_start(open: bool) -> bool {
    match std::env::var("COPPERCRAFT_HOME") {
        Ok(v) => v != "0",
        Err(_) => !open && std::env::var_os("COPPERCRAFT_SHOT").is_none(),
    }
}

fn write_open(file: &Path, project: Option<&Path>) {
    let _ = match project {
        Some(p) => std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).and_then(|_| std::fs::write(file, p.display().to_string())),
        None => std::fs::remove_file(file),
    };
}

/// The project open when the app last quit, if it is still there. The note is taken away: a
/// project that stops the app from starting is not opened twice.
fn take_open(file: &Path) -> Option<PathBuf> {
    let path = PathBuf::from(std::fs::read_to_string(file).ok()?.trim());
    write_open(file, None);
    path.is_file().then_some(path)
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// "5 minutes ago", "yesterday", "3 weeks ago" for a time `then` seen at `now` (unix seconds).
fn ago(now: u64, then: u64) -> String {
    let s = now.saturating_sub(then);
    let n = |v: u64, unit: &str| format!("{v} {unit}{} ago", if v == 1 { "" } else { "s" });
    match s {
        0..60 => "just now".into(),
        60..3600 => n(s / 60, "minute"),
        3600..86_400 => n(s / 3600, "hour"),
        86_400..172_800 => "yesterday".into(),
        172_800..1_209_600 => n(s / 86_400, "day"),
        1_209_600..5_184_000 => n(s / 604_800, "week"),
        5_184_000..31_536_000 => n(s / 2_592_000, "month"),
        _ => n(s / 31_536_000, "year"),
    }
}

pub(super) enum Act {
    New,
    Open,
    Import,
    ImportKicad,
    Example(usize),
    Recent(PathBuf),
    /// Open the project with this kind of document in front.
    Doc(PathBuf, super::DocKind),
    Pin(PathBuf, bool),
    Forget(PathBuf),
    ClearRecent,
    Guide,
    /// Every release on Home, or only the running one again.
    Notes,
    /// The What's New window.
    News,
}

impl Shell {
    /// Open a project or script macOS hands the app.
    pub fn open_from_os(&mut self, ctx: &egui::Context, path: &Path) {
        self.open_or_ask(path.to_path_buf());
        // The question needs a window to be seen in.
        if self.quit_or_replace_waiting() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        ctx.request_repaint();
    }

    /// A project clicked in Home's Recent list.
    pub(super) fn home_open_recent(&mut self, path: PathBuf) {
        self.open_or_ask(path);
    }

    /// Home > Import Altium Project, once a file is picked.
    pub(super) fn home_import(&mut self, path: PathBuf) {
        let after = super::recovery::After::Import(path.clone());
        if self.needs_save(&after) {
            self.guard(after);
        } else {
            self.home_import_now(&path);
        }
    }

    /// The app started without a file: only Home, with the project that was open last time
    /// opened behind it.
    pub(crate) fn start_at_home(&mut self) {
        self.no_project();
        self.home.active = true;
        // Work that was never saved is offered back first (shell/recovery.rs), in place of the project.
        let unsaved = coppercraft_engine::autosave::pending(&self.session, None).is_some();
        if let Some(path) = self.home.open_file().and_then(|f| take_open(&f)).filter(|_| !unsaved) {
            self.resume(&path);
        }
    }

    fn resume(&mut self, path: &Path) {
        self.home.resuming = true;
        self.open_reporting(path);
    }

    /// Called when a project opened: remember it and show the editor.
    pub(super) fn home_opened(&mut self, path: &Path) {
        self.home_keep(path);
        self.home.active = self.home.resuming;
        self.home.error = None;
        self.home_wanted();
    }

    /// A project was saved or opened: list it and draw its picture.
    pub(super) fn home_keep(&mut self, path: &Path) {
        if let Some(path) = self.home.remember(path) {
            self.home.pictures.draw(&path, &self.session.project);
        }
    }

    /// Import a design of another program picked in a file dialog.
    fn home_pick_import(&mut self, ctx: &egui::Context, name: &str, extensions: &[&str]) {
        if let Some(path) = crate::shell::dialog::FileDialog::new().add_filter(name, extensions).pick_file() {
            self.home_import(path);
            ctx.request_repaint();
        }
    }

    /// The Home tab at the start of the document tabs.
    pub(super) fn home_tab(&mut self, ui: &mut egui::Ui) {
        let r = ui.selectable_label(self.home.active, "Home");
        if r.clicked() {
            self.home.active = true;
        }
        ui.separator();
    }

    /// File > Home.
    pub(super) fn home_show(&mut self) {
        self.home.active = true;
    }

    /// Draw the Home page in place of the editor; false when another document is shown.
    pub(super) fn home_page(&mut self, ui: &mut egui::Ui) -> bool {
        if !self.home.active {
            return false;
        }
        self.doc_tab_strip(ui);
        let ctx = ui.ctx().clone();
        self.recovery(&ctx);
        let t = Tokens::get();
        let mut act = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.file_background)).show(ui, |ui| {
            // The first window goes to the edge, so nothing fades there.
            ui.spacing_mut().scroll.fade.strength = 0.0;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| act = self.home_body(ui));
        });
        match act {
            None => {}
            Some(Act::New) => self.dispatch("app.new.project"),
            Some(Act::Open) => self.dispatch("app.open_project"),
            Some(Act::Import) => self.home_pick_import(&ctx, "Altium project or document", &["PrjPcb", "SchDoc", "PcbDoc"]),
            Some(Act::ImportKicad) => self.home_pick_import(&ctx, "KiCad project or board", &super::project_open::KICAD),
            Some(Act::Example(i)) => {
                self.guard(super::recovery::After::Example(i));
                ctx.request_repaint();
            }
            Some(Act::Guide) => self.dispatch("help.getting_started"),
            Some(Act::Notes) => self.home.all_notes = !self.home.all_notes,
            Some(Act::News) => self.whats_new_show(),
            // The one that is open is only shown: nothing is read again.
            Some(Act::Recent(path)) if self.home_open_now().as_ref() == Some(&path) => self.home.active = false,
            Some(Act::Recent(path)) => {
                self.home_open_recent(path);
                ctx.request_repaint();
            }
            Some(Act::Doc(path, kind)) => {
                self.home_open_doc(path, kind);
                ctx.request_repaint();
            }
            Some(Act::Pin(path, pin)) => self.home.set_pin(&path, pin),
            Some(Act::Forget(path)) => self.home.forget(&path),
            Some(Act::ClearRecent) => self.dispatch("app.recent_projects.clear_recent_projects"),
        }
        true
    }

    /// The file of the project that is open, as Recent lists it.
    fn home_open_now(&mut self) -> Option<PathBuf> {
        let path = self.session.path.as_ref()?;
        if self.home.real.as_ref().is_none_or(|(of, _)| of != path) {
            self.home.real = Some((path.clone(), path.canonicalize().unwrap_or_else(|_| path.clone())));
        }
        self.home.real.as_ref().map(|(_, real)| real.clone())
    }

    /// Build the example as a background task so a big board never freezes the window.
    pub(super) fn open_home_example(&mut self, index: usize) {
        let Example { name, source, .. } = EXAMPLES[index];
        self.home.error = None;
        let build = move |w: &super::jobs::Worker<_>| {
            w.step("Building the schematic and the board");
            new_project::session_from(&new_project::script(source)).map_err(|e| e.to_string())
        };
        self.run_job(&format!("Opening the {name} example"), true, build, move |shell, built| shell.home_example_built(name, built.and_then(|b| b)));
    }

    fn home_example_built(&mut self, name: &str, built: Result<coppercraft_engine::Session, String>) {
        match built {
            Ok(s) => self.np_use(s, format!("opened the {name} example (File > Save Project As to keep a copy)")),
            Err(e) => self.home.error = Some(format!("The {name} example did not build: {e}")),
        }
    }

    fn home_body(&mut self, ui: &mut Ui) -> Option<Act> {
        if self.home.examples.is_empty() {
            self.home.examples = EXAMPLES.iter().map(|e| load_picture(ui.ctx(), e.name, e.picture)).collect();
        }
        let act = self.home_hero(ui);
        act.or(if self.home.recent.is_empty() { self.home_shelf(ui) } else { self.home_wall(ui) })
    }

    /// What's new, Learn and the shortcuts, one under another.
    fn home_side(&mut self, ui: &mut Ui, width: f32) -> Option<Act> {
        let mut act = self.home_news(ui, width);
        ui.add_space(16.0);
        heading(ui, "Learn");
        act = act.or(learn(ui));
        ui.add_space(16.0);
        heading(ui, "Shortcuts");
        shortcuts(ui, false);
        act
    }
}

/// The room left and right of the page, and between its columns.
fn margins(width: f32) -> (f32, f32) {
    if width < 1400.0 { (24.0, 24.0) } else { (32.0, 28.0) }
}

/// The width of the column at the right, or none when the page is too narrow for two.
fn side_width(width: f32) -> Option<f32> {
    (width >= 1000.0).then_some(if width >= 1200.0 { 494.0 } else { 360.0 })
}

pub(super) fn load_picture(ctx: &egui::Context, name: &str, png: &[u8]) -> Option<TextureHandle> {
    let img = pictures::cropped(&image::load_from_memory(png).ok()?.to_rgba8())?;
    let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    Some(ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()), opts))
}

fn column(ui: &mut Ui, w: f32, body: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing.y = 8.0;
        body(ui);
    });
}

fn title_font(ui: &Ui, size: f32) -> FontId {
    prefs::title_font(ui.ctx(), size)
}

pub(super) fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(title_font(ui, 17.0)).color(Tokens::get().text));
}

/// A heading with something at its right end.
fn heading_with<R>(ui: &mut Ui, text: &str, right: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        heading(ui, text);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right).inner
    })
    .inner
}

/// Wrapped text laid out at `wrap` points wide, at most `rows` lines.
pub(super) fn wrapped(ui: &Ui, text: &str, size: f32, color: Color32, wrap: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(size), color, wrap);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = false;
    ui.fonts_mut(|f| f.layout_job(job))
}

/// `text` on one line from `left` around `y`, cut with an ellipsis at `width`.
fn line(ui: &Ui, left: f32, y: f32, text: &str, font: FontId, color: Color32, width: f32) {
    super::prop_rows::write_font(ui, Rect::from_center_size(pos2(left, y), Vec2::ZERO), left, text, font, color, width);
}

/// Something on Home that is clicked or reached with Tab, under the name `label`.
fn button_area(ui: &mut Ui, size: Vec2, label: &str) -> egui::Response {
    let (_, resp) = ui.allocate_exact_size(size, Sense::click());
    named(resp, label)
}

fn named(resp: egui::Response, label: &str) -> egui::Response {
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The grey of a hovered card and of a picture's background, in either theme.
fn shade(t: &Tokens) -> Color32 {
    t.file_surface.lerp_to_gamma(t.file_border, 0.5)
}

/// The frame of a card or button: copper under the pointer, the accent with the keyboard.
fn frame(ui: &Ui, rect: Rect, resp: &egui::Response, rest: Color32) {
    let t = Tokens::get();
    let lit = resp.contains_pointer();
    let (fill, edge) = (if lit { shade(&t) } else { t.file_surface }, if resp.has_focus() { t.accent } else if lit { COPPER } else { rest });
    ui.painter().rect(rect, 8.0, fill, Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, edge), StrokeKind::Inside);
}

/// A way to begin: what Home calls it, its help and what it does.
struct Start {
    title: &'static str,
    about: &'static str,
    act: fn() -> Act,
}

const STARTS: [Start; 4] = [
    Start { title: "New Project", about: "A folder with a schematic, a board and version control", act: || Act::New },
    Start { title: "Open Project", about: "A .ccprj project, a document or a command script", act: || Act::Open },
    Start { title: "Import Altium Project", about: "A .PrjPcb with its schematics and boards", act: || Act::Import },
    Start { title: "Import KiCad Project", about: "A .kicad_pro with its schematics and board", act: || Act::ImportKicad },
];

/// The Getting Started and Release Notes rows.
fn learn(ui: &mut Ui) -> Option<Act> {
    let t = Tokens::get();
    let mut act = None;
    let rows = [("guide", "Getting Started", "From an empty project to fab files, step by step"), ("notes", "Release Notes", "Everything that is new, release by release")];
    for (glyph, title, about) in rows {
        let resp = button_area(ui, vec2(ui.available_width(), 40.0), title);
        let r = resp.rect;
        if resp.hovered() || resp.has_focus() {
            ui.painter().rect_filled(r, 6.0, shade(&t));
        }
        paint_glyph(ui.painter(), Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), Vec2::splat(20.0)), glyph, t.icon);
        line(ui, r.left() + 36.0, r.top() + 12.0, title, FontId::proportional(14.5), t.text, r.width() - 62.0);
        line(ui, r.left() + 36.0, r.top() + 29.0, about, FontId::proportional(12.5), t.file_dim, r.width() - 62.0);
        paint_glyph(ui.painter(), Rect::from_center_size(pos2(r.right() - 10.0, r.center().y), Vec2::splat(12.0)), "more", t.file_dim);
        if resp.on_hover_text(about).clicked() {
            act = Some(if glyph == "guide" { Act::Guide } else { Act::Notes });
        }
    }
    act
}

/// The first shortcuts, in one column or two.
fn shortcuts(ui: &mut Ui, two: bool) {
    let menu: (&[&str], &str) = (&["File", "Fabrication Outputs"], "Make fab files");
    let rows: Vec<_> = SHORTCUTS.into_iter().chain([menu]).collect();
    if two {
        let half = (ui.available_width() - 18.0) / 2.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            for part in rows.chunks(rows.len().div_ceil(2)) {
                column(ui, half, |ui| part.iter().for_each(|(keys, what)| shortcut_row(ui, keys, what)));
            }
        });
    } else {
        rows.iter().for_each(|(keys, what)| shortcut_row(ui, keys, what));
    }
    ui.label(RichText::new("Press the letters one after another, in the editor.").color(Tokens::get().file_dim));
}

/// A picture whole inside `rect`.
fn contain(ui: &Ui, texture: &TextureHandle, rect: Rect) {
    let size = texture.size_vec2();
    let size = size * (rect.width() / size.x).min(rect.height() / size.y);
    egui::Image::new((texture.id(), size)).paint_at(ui, Rect::from_center_size(rect.center(), size));
}

/// Key caps for a chord, or a menu path, then what it does.
pub(super) fn shortcut_row(ui: &mut egui::Ui, keys: &[&str], what: &str) {
    let t = solidcraft_theme::Tokens::get();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let menu = keys.iter().any(|k| k.len() > 1);
        let left = ui.cursor().left();
        for (i, k) in keys.iter().enumerate() {
            if menu && i > 0 {
                ui.label(RichText::new(">").color(t.file_dim));
            }
            let font = FontId::monospace(12.0);
            let w = ui.fonts_mut(|f| f.layout_no_wrap(k.to_string(), font.clone(), Color32::WHITE).size().x).max(12.0) + 12.0;
            let (r, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
            ui.painter().rect(r, 4.0, t.file_surface, Stroke::new(1.0, t.file_border), StrokeKind::Inside);
            ui.painter().line_segment([r.left_bottom() + vec2(3.0, -1.5), r.right_bottom() + vec2(-3.0, -1.5)], Stroke::new(1.0, t.file_border));
            ui.painter().text(r.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, *k, font, t.text);
        }
        // Where there is no room the words are cut, not wrapped.
        ui.add_space((92.0 - (ui.cursor().left() - left)).max(8.0));
        ui.add(egui::Label::new(what).truncate());
    });
}

/// Simple line glyphs for the Home page.
fn paint_glyph(p: &egui::Painter, r: Rect, glyph: &str, ink: Color32) {
    let s = Stroke::new(1.6, ink);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    match glyph {
        "find" => {
            p.circle_stroke(at(0.42, 0.42), r.width() * 0.30, s);
            p.line_segment([at(0.64, 0.64), at(0.92, 0.92)], s);
        }
        "more" => {
            p.line(vec![at(0.35, 0.10), at(0.75, 0.50), at(0.35, 0.90)], s);
        }
        "guide" => {
            // An open book.
            p.line(vec![at(0.50, 0.22), at(0.30, 0.12), at(0.04, 0.16), at(0.04, 0.84), at(0.30, 0.80), at(0.50, 0.90)], s);
            p.line(vec![at(0.50, 0.22), at(0.70, 0.12), at(0.96, 0.16), at(0.96, 0.84), at(0.70, 0.80), at(0.50, 0.90)], s);
            p.line_segment([at(0.50, 0.22), at(0.50, 0.90)], s);
            p.line_segment([at(0.66, 0.34), at(0.84, 0.36)], Stroke::new(1.6, COPPER));
        }
        "notes" => {
            // A sheet with a star-less list: a copper bullet and lines.
            p.rect_stroke(Rect::from_min_max(at(0.15, 0.05), at(0.85, 0.95)), 2.0, s, StrokeKind::Middle);
            for y in [0.28, 0.50, 0.72] {
                p.circle_filled(at(0.30, y), r.width() * 0.045, COPPER);
                p.line_segment([at(0.44, y), at(0.72, y)], s);
            }
        }
        "pin" => {
            p.line_segment([at(0.22, 0.05), at(0.78, 0.05)], s);
            p.line(vec![at(0.33, 0.05), at(0.33, 0.42), at(0.12, 0.62), at(0.88, 0.62), at(0.67, 0.42), at(0.67, 0.05)], s);
            p.line_segment([at(0.50, 0.62), at(0.50, 1.0)], s);
        }
        "remove" => {
            p.line_segment([at(0.12, 0.12), at(0.88, 0.88)], s);
            p.line_segment([at(0.88, 0.12), at(0.12, 0.88)], s);
        }
        "gone" => {
            // A folder with a cross.
            p.line(vec![at(0.05, 0.85), at(0.05, 0.15), at(0.35, 0.15), at(0.45, 0.28), at(0.95, 0.28), at(0.95, 0.85), at(0.05, 0.85)], s);
            p.line_segment([at(0.38, 0.44), at(0.62, 0.70)], s);
            p.line_segment([at(0.62, 0.44), at(0.38, 0.70)], s);
        }
        _ => {
            // A board: an outline with a trace and a via.
            p.rect_stroke(Rect::from_min_max(at(0.05, 0.12), at(0.95, 0.88)), 3.0, s, StrokeKind::Middle);
            p.line(vec![at(0.22, 0.66), at(0.45, 0.66), at(0.62, 0.40)], Stroke::new(1.8, COPPER));
            p.circle_stroke(at(0.70, 0.36), r.width() * 0.09, Stroke::new(1.6, COPPER));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// #586: a run nobody watches leaves the person's Recent list alone. The variables are read
    /// from the environment, so the test runs itself again with each one set.
    #[test]
    fn automated_runs_never_touch_recent() {
        const CHILD: &str = "HOME_TEST_CHILD";
        let project = Path::new("/nowhere/Work.ccprj");
        if std::env::var_os(CHILD).is_some() {
            let mut home = State::new(false);
            assert_eq!(home.remember(project), None);
            assert!(home.recent().is_empty(), "{:?}", home.recent());
            return;
        }
        for (name, value) in [("COPPERCRAFT_FPS", "300"), ("COPPERCRAFT_SHOT", "out.png"), ("COPPERCRAFT_NO_PROMPT", "1")] {
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["automated_runs_never_touch_recent", "--nocapture"])
                .env(CHILD, "1")
                .env(name, value)
                .output()
                .unwrap();
            assert!(run.status.success(), "{name}: {}", String::from_utf8_lossy(&run.stderr));
        }
    }

    /// The app starts with no project, just Home, and a new sheet starts one.
    #[test]
    fn a_start_with_nothing_open_makes_no_project() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.start_at_home();
        assert!(shell.home.active && shell.nothing_open() && shell.pn_none_open() && shell.docs.is_empty());
        let frame = |shell: &mut Shell| ctx.run_ui(egui::RawInput::default(), |ui| {
            if !shell.home_page(ui) {
                shell.pn_projects(ui);
                shell.properties(ui);
            }
        }).textures_delta.clear();
        frame(&mut shell);
        shell.home.active = false;
        frame(&mut shell);
        shell.engine("sch.sheet.add", serde_json::json!({"name": "First"})).unwrap();
        assert!(!shell.nothing_open() && shell.docs.len() == 1);
        frame(&mut shell);
    }

    /// The project open at the last quit opens again, behind Home; one closed or gone does not.
    #[test]
    fn the_last_project_opens_again_behind_home() {
        let dir = std::env::temp_dir().join(format!("cc-home-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (note, project) = (dir.join("open.txt"), dir.join("Last.ccprj"));
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.engine_now("project.save", serde_json::json!({"path": project})).unwrap();

        write_open(&note, Some(&project));
        assert_eq!(take_open(&note).as_deref(), Some(project.as_path()));
        assert_eq!(take_open(&note), None, "opened once: a project that crashes the start is not tried again");
        write_open(&note, Some(&dir.join("gone.ccprj")));
        assert_eq!(take_open(&note), None);

        let mut shell = Shell::new(&ctx, None);
        shell.start_at_home();
        shell.resume(&project);
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60);
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(shell.session.path.as_deref(), Some(project.as_path()));
        assert!(shell.home.active && !shell.home.resuming);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every card points at a script in examples/, has a decodable picture, and is one scripts/home_images.py draws.
    #[test]
    fn every_example_card_points_at_an_existing_example() {
        let images = std::fs::read_to_string(root().join("scripts/home_images.py")).unwrap();
        for e in &EXAMPLES {
            assert!(root().join(e.path).is_file(), "{}: {} does not exist", e.name, e.path);
            assert!(e.path.starts_with("examples/"), "{}: only our own examples belong on Home", e.name);
            serde_json::from_str::<serde_json::Value>(e.source).unwrap_or_else(|err| panic!("{}: {err}", e.name));
            assert!(images.contains(e.path), "{}: scripts/home_images.py does not draw {}", e.name, e.path);
            let pic = image::load_from_memory(e.picture).unwrap_or_else(|err| panic!("{}: bad picture: {err}", e.name));
            assert!(e.picture.len() < 150 * 1024, "{}: picture is {} KB, aim under 150", e.name, e.picture.len() / 1024);
            assert_eq!((pic.width(), pic.height()), (600, 384), "{}: not made by scripts/home-images.sh", e.name);
            assert!(!e.about.is_empty() && !e.about.contains('\u{2014}'));
        }
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(ago(1000, 990), "just now");
        assert_eq!(ago(1000, 1000 - 60), "1 minute ago");
        assert_eq!(ago(100_000, 100_000 - 3 * 3600), "3 hours ago");
        assert_eq!(ago(1_000_000, 1_000_000 - 86_400), "yesterday");
        assert_eq!(ago(1_000_000, 1_000_000 - 5 * 86_400), "5 days ago");
        assert_eq!(ago(10_000_000, 10_000_000 - 3 * 604_800), "3 weeks ago");
        assert_eq!(ago(100_000_000, 100_000_000 - 90 * 86_400), "3 months ago");
    }

    /// The Home page draws, in a narrow and a very wide window, with and without What's new in full.
    #[test]
    fn the_page_draws_at_any_width() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home.active = true;
        for (w, all) in [(700.0, false), (1280.0, false), (2560.0, true)] {
            shell.home.all_notes = all;
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, 1000.0))), ..Default::default() }, |ui| {
                shell.home_body(ui);
            });
            out.textures_delta.clear();
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cc-home-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    /// Draw Home until what it asked for about `path` is here.
    fn show(ctx: &egui::Context, shell: &mut Shell, path: &Path) {
        let start = std::time::Instant::now();
        loop {
            ctx.run_ui(egui::RawInput::default(), |ui| drop(shell.home_body(ui))).textures_delta.clear();
            if shell.home.pictures.card(path).is_some() {
                return;
            }
            assert!(start.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// A save draws the picture, Home only reads it, and Clear Recent Projects deletes it.
    #[test]
    fn a_save_draws_a_picture_that_home_only_reads() {
        let dir = scratch("picture");
        let (data, board, sheet) = (dir.join("data"), dir.join("board/Board.ccprj"), dir.join("sheet/Sheet.ccprj"));
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        // The whole board for one picture, and the sheet alone for the other.
        let split = script.iter().position(|c| c["command"] == "pcb.board.add").unwrap();
        for (path, commands) in [(&sheet, &script[..split]), (&board, &script[split..])] {
            for c in commands {
                shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
            }
            shell.save_as(path.clone());
            assert!(!shell.job_running() && path.is_file());
            shell.home.pictures.settle();
            assert!(pictures::file(&data.join("pictures"), path).is_file(), "{}", path.display());
        }
        assert_eq!(shell.home.recent(), [board.clone(), sheet.clone()]);
        // Save draws it again.
        std::fs::remove_file(pictures::file(&data.join("pictures"), &board)).unwrap();
        assert!(shell.save_design_now());
        shell.home.pictures.settle();
        assert!(pictures::file(&data.join("pictures"), &board).is_file());

        // The next start.
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let name = shell.session.project.name.clone();
        for (path, cutout) in [(&board, true), (&sheet, false)] {
            show(&ctx, &mut shell, path);
            let card = shell.home.pictures.card(path).unwrap();
            assert!(card.missing.is_none() && card.texture.is_some() && card.cutout == cutout, "{}", path.display());
        }
        assert_eq!(shell.home.pictures.drawn.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(shell.session.path.is_none() && shell.session.project.name == name, "Home opened a project");

        shell.home.set_pin(&sheet, true);
        shell.home.clear_recent();
        shell.home.pictures.settle();
        assert_eq!(shell.home.recent(), std::slice::from_ref(&sheet));
        let kept = |p: &Path| pictures::file(&data.join("pictures"), p).is_file();
        assert!(!kept(&board) && kept(&sheet));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Ten projects are listed; pinned ones stay past ten; one that falls off or is removed loses
    /// its picture; a missing one is marked; and the next start reads it all back.
    #[test]
    fn ten_projects_pins_and_missing_ones() {
        let dir = scratch("list");
        let data = dir.join("data");
        let pictures_dir = data.join("pictures");
        let paths: Vec<PathBuf> = (0..13).map(|i| dir.join(format!("p{i}.ccprj"))).collect();
        std::fs::create_dir_all(&pictures_dir).unwrap();
        for p in &paths {
            std::fs::write(p, "").unwrap();
            std::fs::write(pictures::file(&pictures_dir, p), "not a picture").unwrap();
        }
        let mut home = State::at(Some(data.clone()), true);
        home.remember(&paths[0]).unwrap();
        home.set_pin(&paths[0], true);
        for p in &paths[1..] {
            home.remember(p).unwrap();
        }
        home.pictures.settle();
        assert_eq!(home.recent().len(), RECENT_MAX);
        assert!(home.recent().contains(&paths[0]), "a pinned project fell off");
        assert!(paths[1..4].iter().all(|p| !home.recent().contains(p) && !pictures::file(&pictures_dir, p).exists()));
        home.forget(&paths[12]);
        home.pictures.settle();
        assert!(!home.recent().contains(&paths[12]) && !pictures::file(&pictures_dir, &paths[12]).exists());

        std::fs::remove_file(&paths[5]).unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        assert_eq!(shell.home.recent(), home.recent());
        assert_eq!(shell.home.pinned, [paths[0].clone()]);
        show(&ctx, &mut shell, &paths[5]);
        assert_eq!(shell.home.pictures.card(&paths[5]).unwrap().missing, Some("File not found"));
        show(&ctx, &mut shell, &paths[6]);
        assert_eq!(shell.home.pictures.card(&paths[6]).unwrap().missing, None);
        shell.home.pictures.settle();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A project listed without a picture gets one from its files, one that changed since gets a
    /// new one, and one that cannot be read is tried once.
    #[test]
    fn home_makes_the_pictures_that_are_missing() {
        let dir = scratch("make");
        let (data, good, bad) = (dir.join("data"), dir.join("good/Good.ccprj"), dir.join("bad/Bad.ccprj"));
        let ctx = egui::Context::default();
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        let mut session = coppercraft_engine::session();
        for c in &script {
            session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        std::fs::create_dir_all(good.parent().unwrap()).unwrap();
        std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
        coppercraft_model::file::save(&session.project, &good).unwrap();
        std::fs::write(&bad, "not a project").unwrap();
        // Starts Home, waits until nothing is left to make, and gives how many designs were read.
        let made = || {
            let mut shell = Shell::new(&ctx, None);
            shell.home = State::at(Some(data.clone()), true);
            shell.home.recent = vec![good.clone(), bad.clone()];
            let start = std::time::Instant::now();
            while [&good, &bad].iter().any(|p| shell.home.pictures.card(p).is_none_or(|c| c.making)) {
                assert!(start.elapsed().as_secs() < 60);
                ctx.run_ui(egui::RawInput::default(), |ui| drop(shell.home_body(ui))).textures_delta.clear();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert!(shell.home.pictures.card(&good).unwrap().texture.is_some());
            assert!(shell.home.pictures.card(&bad).unwrap().texture.is_none());
            shell.home.pictures.drawn.load(std::sync::atomic::Ordering::SeqCst)
        };
        assert_eq!(made(), 2);
        assert_eq!(made(), 0, "a picture was made twice");
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options().append(true).open(&good).unwrap().set_modified(later).unwrap();
        assert_eq!(made(), 1, "a changed project keeps its old picture");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A project whose temporary folder is gone leaves the list; a pinned one, one whose folder is
    /// still there and one somewhere else stay.
    #[test]
    fn projects_in_cleaned_temporary_folders_leave_the_list() {
        let dir = scratch("cleaned");
        let gone = dir.join("gone/Gone.ccprj");
        let stay = [dir.join("pinned/Pinned.ccprj"), dir.join("Deleted.ccprj"), PathBuf::from("/nowhere/Stick.ccprj")];
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(dir.join("data")), true);
        for p in [&stay[2], &stay[1], &stay[0], &gone] {
            shell.home.remember(p).unwrap();
        }
        shell.home.set_pin(&stay[0], true);
        for p in &stay {
            show(&ctx, &mut shell, p);
        }
        ctx.run_ui(egui::RawInput::default(), |ui| drop(shell.home_body(ui))).textures_delta.clear();
        assert_eq!(shell.home.recent, stay);
        shell.home.pictures.settle();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The search box takes part of a name or folder, and "/" goes to it.
    #[test]
    fn search_filters_by_name_and_folder() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home.recent = vec!["/work/clocks/Tide.ccprj".into(), "/work/lamps/Bench.ccprj".into()];
        for (search, found) in [("", 2), ("tid", 1), ("LAMPS", 1), ("work", 2), ("ccprj", 0)] {
            shell.home.search = search.into();
            assert_eq!(shell.home_projects().len(), found, "{search:?}");
        }
        shell.home.search.clear();
        let slash = egui::RawInput { events: vec![egui::Event::Text("/".into())], ..Default::default() };
        ctx.run_ui(slash, |ui| drop(shell.home_body(ui))).textures_delta.clear();
        ctx.run_ui(egui::RawInput::default(), |ui| drop(shell.home_body(ui))).textures_delta.clear();
        assert!(ctx.memory(|m| m.has_focus(egui::Id::unique("home-search"))));
        assert!(shell.home.search.is_empty(), "the slash was typed into the box");
    }

    /// Clear Recent Projects deletes pictures, not whatever else is in their folder.
    #[test]
    fn only_our_own_pictures_are_deleted() {
        let dir = scratch("ours");
        let pictures_dir = dir.join("pictures");
        std::fs::create_dir_all(&pictures_dir).unwrap();
        let ours = [pictures::file(&pictures_dir, Path::new("/a.ccprj")), pictures_dir.join("0123456789abcdef.42.part")];
        let theirs = ["holiday.png", "0123456789abcdef.txt", "0123.png"].map(|n| pictures_dir.join(n));
        for f in ours.iter().chain(&theirs) {
            std::fs::write(f, "x").unwrap();
        }
        let mut home = State::at(Some(dir.clone()), true);
        home.clear_recent();
        home.pictures.settle();
        assert!(ours.iter().all(|f| !f.exists()), "ours stayed");
        assert!(theirs.iter().all(|f| f.exists()), "a file that is not ours was deleted");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A picture drawn after Home read the files is read again.
    #[test]
    fn a_picture_drawn_later_is_read_again() {
        let dir = scratch("again");
        let project = dir.join("Board.ccprj");
        std::fs::write(&project, "").unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(dir.join("data")), true);
        shell.home.recent = vec![project.clone()];
        show(&ctx, &mut shell, &project);
        assert!(shell.home.pictures.card(&project).unwrap().texture.is_none());
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        shell.home.pictures.draw(&project, &shell.session.project);
        shell.home.pictures.settle();
        let start = std::time::Instant::now();
        while shell.home.pictures.card(&project).unwrap().texture.is_none() {
            assert!(start.elapsed().as_secs() < 60);
            show(&ctx, &mut shell, &project);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Clicking Pin in a window that has not caught up with another window's pin keeps it pinned.
    #[test]
    fn a_stale_window_does_not_unpin_another_windows_pin() {
        let dir = scratch("stale-pin");
        let data = dir.join("data");
        let p = dir.join("p.ccprj");
        std::fs::write(&p, "").unwrap();
        let mut a = State::at(Some(data.clone()), true);
        a.remember(&p).unwrap();
        let mut b = State::at(Some(data.clone()), true);
        a.set_pin(&p, true);
        b.set_pin(&p, true);
        let after = State::at(Some(data), true);
        assert!(after.pinned.contains(&p), "a pin from one window was lost");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Two windows share the lists on disk: each change starts from what is there now, and a
    /// picture goes only when neither list names its project.
    #[test]
    fn two_windows_keep_each_others_lists_and_pictures() {
        let dir = scratch("windows");
        let data = dir.join("data");
        let pictures_dir = data.join("pictures");
        std::fs::create_dir_all(&pictures_dir).unwrap();
        let paths: Vec<PathBuf> = (0..3).map(|i| { let p = dir.join(format!("p{i}.ccprj")); std::fs::write(&p, "").unwrap(); p }).collect();
        let mut a = State::at(Some(data.clone()), true);
        let mut b = State::at(Some(data.clone()), true);
        a.remember(&paths[0]).unwrap();
        b.remember(&paths[1]).unwrap();
        let mut stale = State::at(Some(data.clone()), true);
        a.set_pin(&paths[0], true);
        b.set_pin(&paths[1], true);
        let both = State::at(Some(data.clone()), true);
        assert_eq!(both.recent(), [paths[1].clone(), paths[0].clone()], "a project from one window is lost");
        assert_eq!(both.pinned, [paths[0].clone(), paths[1].clone()], "a pin from one window is lost");
        for p in &paths {
            std::fs::write(pictures::file(&pictures_dir, p), "x").unwrap();
        }
        stale.clear_recent();
        stale.pictures.settle();
        assert_eq!(stale.recent(), [paths[1].clone(), paths[0].clone()], "a pin from the other window was cleared");
        assert_eq!(stale.pinned, [paths[0].clone(), paths[1].clone()]);
        let kept = |p: &Path| pictures::file(&pictures_dir, p).is_file();
        assert!(kept(&paths[0]) && kept(&paths[1]), "a picture a list still names was deleted");
        assert!(!kept(&paths[2]), "a picture neither list names stayed");
        a.forget(&paths[0]);
        a.pictures.settle();
        let after = State::at(Some(data.clone()), true);
        assert_eq!(after.recent(), [paths[1].clone()]);
        assert_eq!(after.pinned, [paths[1].clone()], "forgetting in one window lost the other pin");
        assert!(kept(&paths[1]) && !kept(&paths[0]), "the forgotten project's picture stayed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A save an agent asks for through the open window lands on Home with its picture.
    #[test]
    fn a_save_an_agent_asks_for_draws_the_home_picture() {
        let dir = scratch("agent-save");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        let path = dir.join("board/Board.ccprj");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let picture = pictures::file(&data.join("pictures"), &path);
        let req = serde_json::json!({"id": "project.save", "params": {"path": &path}});
        shell.control_request("command.run", &req, false).unwrap();
        shell.home.pictures.settle();
        assert!(picture.is_file(), "a save by an agent left no picture");
        assert_eq!(shell.home.recent(), [path.clone()]);
        let other = dir.join("copy/Other.ccprj");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        let steps = serde_json::json!({"steps": [{"command": "project.save", "params": {"path": &other}}]});
        shell.control_request("command.script", &steps, false).unwrap();
        shell.home.pictures.settle();
        assert!(pictures::file(&data.join("pictures"), &other).is_file(), "a save in a script left no picture");
        assert_eq!(shell.home.recent(), [other.clone(), path.clone()]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A save by a command, and the Save of the question asked on quitting, both update the
    /// picture just as the normal Save does.
    #[test]
    fn every_kind_of_save_draws_the_home_picture() {
        let dir = scratch("saves");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        let path = dir.join("board/Board.ccprj");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let picture = pictures::file(&data.join("pictures"), &path);
        // A command that saves, as the recovery question and the Save Over question do.
        shell.engine_now("project.save", serde_json::json!({"path": &path})).unwrap();
        shell.home.pictures.settle();
        assert!(picture.is_file(), "a save by a command left no picture");
        assert_eq!(shell.home.recent(), [path.clone()]);
        // Give the answer Save to the unsaved-changes question on quitting.
        std::fs::remove_file(&picture).unwrap();
        shell.session.run("sch.sheet.add", serde_json::json!({"name": "More"})).unwrap();
        shell.guard(super::super::recovery::After::Window);
        shell.guard_save(&ctx);
        let start = std::time::Instant::now();
        while shell.job_running() {
            assert!(start.elapsed().as_secs() < 60);
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        shell.home.pictures.settle();
        assert!(picture.is_file(), "a save from the quit question left no picture");
        // A copy is another folder: it does not join the list.
        let copy = dir.join("copy/Copy.ccprj");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        shell.engine_now("project.save_copy", serde_json::json!({"path": &copy})).unwrap();
        shell.home.pictures.settle();
        assert_eq!(shell.home.recent(), [path.clone()]);
        assert!(!pictures::file(&data.join("pictures"), &copy).is_file(), "a copy got the open project's picture");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Bad lines and repeated entries in the lists are skipped, and a repeated pin can be undone.
    #[test]
    fn bad_lines_and_duplicates_in_the_lists_are_skipped() {
        let dir = scratch("lines");
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let (a, b) = (dir.join("a.ccprj"), dir.join("b.ccprj"));
        std::fs::write(&a, "").unwrap();
        std::fs::write(&b, "").unwrap();
        std::fs::write(data.join("recent.txt"), format!("100\t{}\nno tab here\nnot-a-number\t{}\n200\t\n300\t{}\n400\t{}\n", a.display(), b.display(), a.display(), b.display())).unwrap();
        std::fs::write(data.join("pinned.txt"), format!("{}\n\n{}\n", a.display(), a.display())).unwrap();
        let mut home = State::at(Some(data.clone()), true);
        assert_eq!(home.recent(), [a.clone(), b.clone()], "a bad line or a repeat was listed");
        assert_eq!((home.opened.get(&a), home.opened.get(&b)), (Some(&100), Some(&400)));
        assert_eq!(home.pinned, [a.clone()], "a repeated pin was kept twice");
        home.set_pin(&a, false);
        assert!(home.pinned.is_empty(), "unpinning left a repeated pin");
        let written = std::fs::read_to_string(data.join("recent.txt")).unwrap();
        assert_eq!(written.lines().count(), 2, "{written}");
        assert!(written.lines().all(|l| l.split_once('\t').is_some_and(|(s, p)| s.parse::<u64>().is_ok() && !p.is_empty())), "{written}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Starting with more projects than Recent holds drops the oldest unpinned ones and their
    /// pictures, and rewrites the lists.
    #[test]
    fn starting_with_too_many_projects_trims_the_list_and_pictures() {
        let dir = scratch("trim-start");
        let data = dir.join("data");
        let pictures_dir = data.join("pictures");
        std::fs::create_dir_all(&pictures_dir).unwrap();
        let paths: Vec<PathBuf> = (0..12).map(|i| dir.join(format!("p{i}.ccprj"))).collect();
        let recent: String = paths.iter().enumerate().map(|(i, p)| format!("{}\t{}\n", 1000 - i, p.display())).collect();
        std::fs::write(data.join("recent.txt"), recent).unwrap();
        std::fs::write(data.join("pinned.txt"), format!("{}\n", paths[11].display())).unwrap();
        for p in &paths {
            std::fs::write(p, "").unwrap();
            std::fs::write(pictures::file(&pictures_dir, p), "x").unwrap();
        }
        let mut home = State::at(Some(data.clone()), true);
        home.pictures.settle();
        let expected: Vec<PathBuf> = paths.iter().enumerate().filter(|&(i, _)| i != 9 && i != 10).map(|(_, p)| p.clone()).collect();
        assert_eq!(home.recent(), expected);
        assert_eq!(home.pinned, [paths[11].clone()]);
        let kept = |p: &Path| pictures::file(&pictures_dir, p).is_file();
        assert!(!kept(&paths[9]) && !kept(&paths[10]), "pictures of dropped projects stayed");
        assert!(kept(&paths[0]) && kept(&paths[11]), "a listed project lost its picture");
        let written = std::fs::read_to_string(data.join("recent.txt")).unwrap();
        assert_eq!(written.lines().count(), RECENT_MAX, "{written}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A pin set in another window stops this window taking a cleaned temporary project off the
    /// list; taking the pin off there lets it go.
    #[test]
    fn a_gone_temporary_project_pinned_elsewhere_stays() {
        let dir = scratch("gone-pin");
        let data = dir.join("data");
        let pictures_dir = data.join("pictures");
        std::fs::create_dir_all(&pictures_dir).unwrap();
        let folder = dir.join("old");
        let file = folder.join("Old.ccprj");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, "").unwrap();
        let ctx = egui::Context::default();
        let mut stale = Shell::new(&ctx, None);
        stale.home = State::at(Some(data.clone()), true);
        let project = stale.home.remember(&file).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        let start = std::time::Instant::now();
        while stale.home.pictures.card(&project).is_none() {
            assert!(start.elapsed().as_secs() < 60);
            stale.home.pictures.frame(&ctx, std::slice::from_ref(&project), None, 800);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(stale.home.pictures.card(&project).unwrap().missing, Some(pictures::NO_FOLDER));
        let picture = pictures::file(&pictures_dir, &project);
        std::fs::write(&picture, "x").unwrap();
        let mut other = State::at(Some(data.clone()), true);
        other.set_pin(&project, true);
        stale.home.forget_temporary();
        stale.home.pictures.settle();
        let after = State::at(Some(data.clone()), true);
        assert_eq!(after.recent(), [project.clone()], "a pinned project from the other window was dropped");
        assert_eq!(after.pinned, [project.clone()]);
        assert!(picture.is_file(), "its picture went with it");
        other.set_pin(&project, false);
        stale.home.forget_temporary();
        stale.home.pictures.settle();
        let after = State::at(Some(data.clone()), true);
        assert!(after.recent().is_empty() && after.pinned.is_empty(), "a project unpinned in the other window stayed");
        assert!(!picture.is_file(), "its picture stayed after it was forgotten");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Saving the open project again, without its path, redraws an existing picture, and so does
    /// saving after an undo. A refused save leaves both the list and the picture as they were.
    #[test]
    fn saving_again_redraws_an_existing_picture_and_a_refused_save_changes_nothing() {
        let dir = scratch("save-again");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        let path = dir.join("board/Board.ccprj");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let picture = pictures::file(&data.join("pictures"), &path);
        let drawn = |shell: &Shell| shell.home.pictures.drawn.load(std::sync::atomic::Ordering::SeqCst);
        shell.engine_now("project.save", serde_json::json!({"path": &path})).unwrap();
        shell.home.pictures.settle();
        let first = drawn(&shell);
        assert!(picture.is_file() && first > 0);
        let age = || std::fs::File::options().append(true).open(&picture).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
        shell.session.run("sch.sheet.add", serde_json::json!({"name": "More"})).unwrap();
        age();
        shell.engine_now("project.save", serde_json::json!({})).unwrap();
        shell.home.pictures.settle();
        let second = drawn(&shell);
        assert!(second > first, "an edited project kept its old picture");
        assert_eq!(shell.home.recent(), [path.clone()]);
        let sheets = shell.session.project.sheets.len();
        shell.session.run("edit.undo", serde_json::json!({})).unwrap();
        assert!(shell.session.project.sheets.len() < sheets, "the undo did not take the sheet back");
        age();
        shell.engine_now("project.save", serde_json::json!({})).unwrap();
        shell.home.pictures.settle();
        assert!(drawn(&shell) > second, "a project saved after undo kept its old picture");
        assert_eq!(shell.home.recent(), [path.clone()], "saving twice listed the project twice");
        // A different existing project file is refused without overwrite.
        let other = dir.join("other/Other.ccprj");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::write(&other, "x").unwrap();
        let before = std::fs::read(&picture).unwrap();
        let was = drawn(&shell);
        assert!(shell.engine_now("project.save", serde_json::json!({"path": &other, "overwrite": false})).is_none());
        shell.home.pictures.settle();
        assert_eq!(shell.home.recent(), [path.clone()]);
        assert_eq!(drawn(&shell), was);
        assert_eq!(std::fs::read(&picture).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Save As to a folder lists the project file made inside it and draws its picture.
    #[test]
    fn save_as_to_a_folder_lists_its_file_and_draws_the_picture() {
        let dir = scratch("save-as-folder");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        let folder = dir.join("new-place");
        let saved = shell.engine_now("project.save_as", serde_json::json!({"path": &folder})).unwrap();
        let path = PathBuf::from(saved["path"].as_str().unwrap()).canonicalize().unwrap();
        assert!(path.starts_with(folder.canonicalize().unwrap()), "{}", path.display());
        shell.home.pictures.settle();
        assert_eq!(shell.home.recent(), [path.clone()]);
        assert!(pictures::file(&data.join("pictures"), &path).is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A successful save to KiCad updates the Home entry and picture of the open project.
    #[test]
    fn a_kicad_save_updates_the_open_projects_home_picture() {
        let dir = scratch("kicad-save-home");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        let path = dir.join("board/Board.ccprj");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        shell.session.path = Some(path.clone());
        let before = (shell.session.project_generation(), shell.session.project_replacement());
        let answer = serde_json::json!({"written": [], "removed": [], "taken_out": [], "unwritten_by_kind": [], "unwritten": [], "settings": [], "warnings": []});
        shell.engine_done("project.save_kicad", before, Ok::<_, coppercraft_engine::Error>(answer));
        shell.home.pictures.settle();
        assert_eq!(shell.home.recent(), [path.clone()]);
        assert!(pictures::file(&data.join("pictures"), &path).is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A new project made from the dialog joins the list, and its next save draws its picture.
    #[test]
    fn a_new_project_joins_the_home_list_and_its_save_draws_its_picture() {
        let dir = scratch("new-project-home");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let parent = dir.join("projects");
        shell.np_fill("Fresh", &parent);
        shell.np_create();
        let file = parent.join("Fresh/Fresh.ccprj");
        assert!(file.is_file());
        let path = file.canonicalize().unwrap();
        assert_eq!(shell.home.recent(), [path.clone()]);
        shell.session.run("pcb.outline.rect", serde_json::json!({"board": 0, "a": [0, 0], "b": ["30mm", "20mm"]})).unwrap();
        shell.engine_now("project.save", serde_json::json!({})).unwrap();
        shell.home.pictures.settle();
        assert_eq!(shell.home.recent(), [path.clone()], "saving the new project listed it twice");
        assert!(pictures::file(&data.join("pictures"), &path).is_file(), "the new project's save left no picture");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Cancelling the unsaved-changes question saves nothing and leaves the list and picture as
    /// they were.
    #[test]
    fn cancelling_the_unsaved_question_saves_nothing() {
        let dir = scratch("cancel-save");
        let data = dir.join("data");
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home = State::at(Some(data.clone()), true);
        let script: Vec<serde_json::Value> = serde_json::from_str(EXAMPLES[0].source).unwrap();
        for c in &script {
            shell.session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
        }
        let path = dir.join("board/Board.ccprj");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let picture = pictures::file(&data.join("pictures"), &path);
        shell.engine_now("project.save", serde_json::json!({"path": &path})).unwrap();
        shell.home.pictures.settle();
        let (before, drawn) = (std::fs::read(&picture).unwrap(), shell.home.pictures.drawn.load(std::sync::atomic::Ordering::SeqCst));
        shell.session.run("sch.sheet.add", serde_json::json!({"name": "More"})).unwrap();
        shell.guard(super::super::recovery::After::Window);
        shell.guard_cancel();
        shell.home.pictures.settle();
        assert!(shell.session.dirty);
        assert_eq!(shell.home.recent(), [path.clone()]);
        assert_eq!(shell.home.pictures.drawn.load(std::sync::atomic::Ordering::SeqCst), drawn);
        assert_eq!(std::fs::read(&picture).unwrap(), before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The open project's path is asked of the disk once, not on every frame.
    #[test]
    fn the_open_project_is_looked_up_once() {
        let dir = scratch("real");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let project = dir.join("P.ccprj");
        std::fs::write(&project, "").unwrap();
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.path = Some(dir.join("sub").join("..").join("P.ccprj"));
        let first = shell.home_open_now().unwrap();
        assert_eq!(first, project.canonicalize().unwrap());
        std::fs::remove_file(&project).unwrap();
        assert_eq!(shell.home_open_now(), Some(first));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// "/" leaves the keyboard alone while a window is over Home.
    #[test]
    fn slash_waits_for_windows_to_close() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.home.recent = vec!["/work/Tide.ccprj".into()];
        let id = egui::Id::unique("home-search");
        for window in [true, false] {
            let mut frame = |events: Vec<egui::Event>| {
                let input = egui::RawInput { events, ..Default::default() };
                ctx.run_ui(input, |ui| {
                    if window {
                        egui::Area::new(egui::Id::unique("over-home")).order(egui::Order::Middle).show(ui.ctx(), |ui| ui.label("x"));
                    }
                    drop(shell.home_body(ui));
                })
                .textures_delta
                .clear();
            };
            frame(vec![]);
            frame(vec![egui::Event::Text("/".into())]);
            frame(vec![]);
            assert_eq!(ctx.memory(|m| m.has_focus(id)), !window, "window: {window}");
        }
    }

    /// Cards say a path as a person writes it, on Windows too.
    #[test]
    fn paths_read_as_a_person_writes_them() {
        use super::super::export_window::tilde;
        let sep = std::path::MAIN_SEPARATOR_STR;
        let home = Path::new("/Users/me");
        assert_eq!(tilde(&home.join("boards"), Some(home)), format!("~{sep}boards"));
        assert_eq!(tilde(Path::new(r"\\?\C:\Work"), None), r"C:\Work");
        assert_eq!(tilde(Path::new(r"\\?\UNC\nas\work"), None), r"\\nas\work");
        #[cfg(windows)]
        assert_eq!(tilde(Path::new(r"\\?\C:\Users\me\Boards"), Some(Path::new(r"C:\Users\me"))), r"~\Boards");
    }
}
