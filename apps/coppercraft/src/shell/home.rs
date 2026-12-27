//! The Home page: a document tab shown at start when no project was given. A grid of sections:
//! Start (new, open, Altium import) and the last ten projects with when they were opened, What's
//! new in this version (shell/whats_new.rs), picture cards for the bundled examples
//! (assets/home, made by scripts/home-images.sh) and Learn (the guide and the first shortcuts).
//! Recent projects live in the app data folder (recent.txt, one `unix seconds<TAB>path` per line). Dev runs
//! (`COPPERCRAFT_SHOT`) start in the editor unless `COPPERCRAFT_HOME=1`, and no automated run touches Recent.

use super::{Shell, new_project};
use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind, TextureHandle, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const RECENT_MAX: usize = 10;
pub(super) const COPPER: Color32 = Color32::from_rgb(0xE8, 0x8D, 0x55);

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
        Example { name: $name, about: $about, path: $path, source: include_str!(concat!("../../../../", $path)), picture: include_bytes!(concat!("../../assets/home/", $pic, ".png")) }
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
    recent: Vec<PathBuf>,
    /// The app was used before this start, as it was before this start wrote anything.
    pub(super) used: bool,
    /// When each recent project was last opened, in unix seconds.
    opened: HashMap<PathBuf, u64>,
    art: Option<[TextureHandle; 2]>,
    pictures: Vec<Option<TextureHandle>>,
    /// What's new lists every release instead of the running one.
    pub(super) all_notes: bool,
    pub(super) error: Option<String>,
    /// The project open now, as last written to open.txt.
    kept: Option<PathBuf>,
    /// Opening the last session's project: Home stays in front.
    pub(super) resuming: bool,
}

impl State {
    pub fn new(show: bool) -> Self {
        let (recent, opened) = load_recent();
        Self { active: show, used: !recent.is_empty() || has_settings(eframe::storage_dir("Coppercraft").as_deref()), recent, opened, art: None, pictures: vec![], all_notes: false, error: None, kept: None, resuming: false }
    }

    /// Keep note of the project that is open, for the next start.
    pub(super) fn keep_open(&mut self, path: Option<&Path>) {
        if self.kept.as_deref() == path || self.resuming {
            return;
        }
        self.kept = path.map(Path::to_path_buf);
        if let Some(file) = open_file() {
            write_open(&file, path);
        }
    }

    /// Recent projects, newest first.
    pub fn recent(&self) -> &[PathBuf] {
        &self.recent
    }

    /// File > Recent Projects > Clear Recent Projects.
    pub fn clear_recent(&mut self) {
        self.recent.clear();
        self.opened.clear();
        if let Some(file) = recent_file() {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Put a project at the top of Recent, unless nobody is watching: an automated run opens files
    /// the person did not.
    pub fn remember(&mut self, path: &Path) {
        if super::recovery::automated() || !path.extension().is_some_and(|e| e == "ccprj" || e == "ccsch" || e == "ccpcb") {
            return;
        }
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.recent.retain(|p| *p != path);
        self.opened.insert(path.clone(), now());
        self.recent.insert(0, path);
        self.recent.truncate(RECENT_MAX);
        if let Some(file) = recent_file() {
            let text: String = self.recent.iter().map(|p| format!("{}\t{}\n", self.opened.get(p).copied().unwrap_or(0), p.display())).collect();
            let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).and_then(|_| std::fs::write(&file, text));
        }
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

fn recent_file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    eframe::storage_dir("Coppercraft").map(|d| d.join("recent.txt"))
}

/// The file naming the project that is open, so the next start opens it again.
fn open_file() -> Option<PathBuf> {
    recent_file().map(|f| f.with_file_name("open.txt"))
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

fn load_recent() -> (Vec<PathBuf>, HashMap<PathBuf, u64>) {
    let text = recent_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
    let mut opened = HashMap::new();
    let recent = text
        .lines()
        .filter_map(|l| {
            let (secs, path) = l.split_once('\t')?;
            let path = PathBuf::from(path);
            opened.insert(path.clone(), secs.parse().ok()?);
            Some(path)
        })
        .take(RECENT_MAX)
        .collect();
    (recent, opened)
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
    Example(usize),
    Recent(PathBuf),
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
        if let Some(path) = open_file().and_then(|f| take_open(&f)).filter(|_| !unsaved) {
            self.resume(&path);
        }
    }

    fn resume(&mut self, path: &Path) {
        self.home.resuming = true;
        self.open_reporting(path);
    }

    /// Called when a project opened: remember it and show the editor.
    pub(super) fn home_opened(&mut self, path: &Path) {
        self.home.remember(path);
        self.home.active = self.home.resuming;
        self.home.error = None;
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
        let t = solidcraft_theme::Tokens::get();
        let mut act = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(t.file_background)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| act = self.home_body(ui));
        });
        match act {
            None => {}
            Some(Act::New) => self.dispatch("app.new.project"),
            Some(Act::Open) => self.dispatch("app.open_project"),
            Some(Act::Import) => {
                if let Some(path) = crate::shell::dialog::FileDialog::new().add_filter("Altium project or document", &["PrjPcb", "SchDoc", "PcbDoc"]).pick_file() {
                    self.home_import(path);
                    ui.ctx().request_repaint();
                }
            }
            Some(Act::Example(i)) => {
                self.guard(super::recovery::After::Example(i));
                ui.ctx().request_repaint();
            }
            Some(Act::Guide) => self.dispatch("help.getting_started"),
            Some(Act::Notes) => self.home.all_notes = !self.home.all_notes,
            Some(Act::News) => self.whats_new_show(),
            Some(Act::Recent(path)) => {
                self.home_open_recent(path);
                ui.ctx().request_repaint();
            }
        }
        true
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

    fn home_body(&mut self, ui: &mut egui::Ui) -> Option<Act> {
        let t = solidcraft_theme::Tokens::get();
        let mut act = None;
        let full = ui.available_width();
        let width = (full - 2.0 * 32.0).clamp(560.0, 1640.0);
        let margin = ((full - width) / 2.0).max(24.0);
        let [logo, name] = self.home.art.get_or_insert_with(|| crate::splash::home_textures(ui.ctx())).each_ref().map(|t| (t.id(), t.size_vec2()));
        ui.add_space((ui.available_height() * 0.06).clamp(14.0, 40.0));
        ui.horizontal(|ui| {
            ui.add_space(margin);
            ui.add(egui::Image::new((logo.0, Vec2::splat(64.0))));
            ui.add_space(14.0);
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.add(egui::Image::new((name.0, name.1 * (190.0 / name.1.x))).tint(t.text).alt_text("CopperCraft"));
                ui.label(RichText::new(super::home_version_line()).color(t.file_dim));
            });
        });
        ui.add_space(26.0);
        if let Some(e) = &self.home.error {
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.label(RichText::new(e).color(t.error));
            });
            ui.add_space(12.0);
        }
        let gap = 28.0;
        // Start, Recent and What's new side by side; one under another on a narrow window.
        let wide = width >= 1000.0;
        let col = if wide { (width - 2.0 * gap) / 3.0 } else { width };
        let sections: [fn(&mut Self, &mut egui::Ui, f32) -> Option<Act>; 3] = [Self::home_start, Self::home_recent, Self::home_news];
        if wide {
            ui.horizontal_top(|ui| {
                ui.add_space(margin);
                ui.spacing_mut().item_spacing.x = gap;
                for section in sections {
                    column(ui, col, |ui| act = act.take().or(section(self, ui, col)));
                }
            });
        } else {
            for section in sections {
                ui.horizontal_top(|ui| {
                    ui.add_space(margin);
                    column(ui, col, |ui| act = act.take().or(section(self, ui, col)));
                });
                ui.add_space(gap);
            }
        }
        ui.add_space(24.0);
        ui.horizontal_top(|ui| {
            ui.add_space(margin);
            column(ui, width, |ui| act = act.take().or(self.home_examples(ui, width, gap)));
        });
        ui.add_space(34.0);
        ui.horizontal_top(|ui| {
            ui.add_space(margin);
            column(ui, width, |ui| act = act.take().or(self.home_learn(ui, width, gap)));
        });
        ui.add_space(48.0);
        act
    }

    fn home_start(&mut self, ui: &mut egui::Ui, _w: f32) -> Option<Act> {
        let mut act = None;
        heading(ui, "Start");
        if tile(ui, "new", "New Project", "A folder with a schematic, a board and version control") {
            act = Some(Act::New);
        }
        if tile(ui, "open", "Open Project", "A .ccprj project, a document or a command script") {
            act = Some(Act::Open);
        }
        if tile(ui, "import", "Import Altium Project", "A .PrjPcb with its schematics and boards") {
            act = Some(Act::Import);
        }
        act
    }

    fn home_recent(&mut self, ui: &mut egui::Ui, _w: f32) -> Option<Act> {
        let t = solidcraft_theme::Tokens::get();
        let mut act = None;
        heading(ui, "Recent projects");
        if self.home.recent.is_empty() {
            ui.label(RichText::new("Projects you create, open or save appear here.").color(t.file_dim));
        }
        let now = now();
        for p in &self.home.recent {
            let when = self.home.opened.get(p).filter(|s| **s > 0).map(|s| ago(now, *s));
            if recent_row(ui, p, when.as_deref()) {
                act = Some(Act::Recent(p.clone()));
            }
        }
        act
    }

    /// Picture cards for the bundled examples.
    fn home_examples(&mut self, ui: &mut egui::Ui, width: f32, gap: f32) -> Option<Act> {
        let mut act = None;
        heading(ui, "Example projects");
        let cols = if width >= 1000.0 { 3 } else if width >= 700.0 { 2 } else { 1 };
        let card_w = (width - gap * (cols - 1) as f32) / cols as f32;
        if self.home.pictures.is_empty() {
            self.home.pictures = EXAMPLES.iter().map(|e| load_picture(ui.ctx(), e.name, e.picture)).collect();
        }
        for row in (0..EXAMPLES.len()).collect::<Vec<_>>().chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &i in row {
                    if example_card(ui, card_w, &EXAMPLES[i], self.home.pictures[i].as_ref()) {
                        act = Some(Act::Example(i));
                    }
                }
            });
            ui.add_space(gap - 6.0);
        }
        act
    }

    fn home_learn(&mut self, ui: &mut egui::Ui, width: f32, gap: f32) -> Option<Act> {
        let t = solidcraft_theme::Tokens::get();
        let mut act = None;
        heading(ui, "Learn");
        let two = width >= 800.0;
        let col = if two { (width - gap) / 2.0 } else { width };
        let guide = |ui: &mut egui::Ui, act: &mut Option<Act>| {
            if tile(ui, "guide", "Getting Started", "From an empty project to fab files, step by step") {
                *act = Some(Act::Guide);
            }
            if tile(ui, "notes", "Release Notes", "Everything that is new, release by release") {
                *act = Some(Act::Notes);
            }
        };
        let keys = |ui: &mut egui::Ui| {
            ui.label(RichText::new("Shortcuts are key sequences: press the letters one after another, in the editor.").color(t.file_dim));
            ui.add_space(4.0);
            for (keys, what) in SHORTCUTS {
                shortcut_row(ui, keys, what);
            }
            shortcut_row(ui, &["File", "Fabrication Outputs"], "Gerber and drill files for the fab");
        };
        if two {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                column(ui, col, |ui| guide(ui, &mut act));
                column(ui, col, keys);
            });
        } else {
            guide(ui, &mut act);
            keys(ui);
        }
        act
    }
}

pub(super) fn load_picture(ctx: &egui::Context, name: &str, png: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    Some(ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()), opts))
}

fn column(ui: &mut egui::Ui, w: f32, body: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing.y = 8.0;
        body(ui);
    });
}

pub(super) fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).size(11.5).strong().color(solidcraft_theme::Tokens::get().file_dim));
    ui.add_space(2.0);
}

/// Wrapped text laid out at `wrap` points wide, at most `rows` lines.
pub(super) fn wrapped(ui: &egui::Ui, text: &str, size: f32, color: Color32, wrap: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(size), color, wrap);
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = false;
    ui.fonts_mut(|f| f.layout_job(job))
}

/// A clickable card with a glyph, a title and one line of help.
fn tile(ui: &mut egui::Ui, glyph: &str, title: &str, about: &str) -> bool {
    let t = solidcraft_theme::Tokens::get();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
    let hover = resp.hovered();
    let p = ui.painter();
    p.rect(r, 6.0, if hover { t.file_rail_hover } else { t.file_surface }, Stroke::new(1.0, if hover { COPPER } else { t.file_border }), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(r.left() + 30.0, r.center().y), Vec2::splat(22.0));
    paint_glyph(p, icon, glyph, if hover { COPPER } else { t.icon });
    p.text(pos2(r.left() + 56.0, r.top() + 19.0), Align2::LEFT_CENTER, title, FontId::proportional(14.0), t.text);
    let about = egui::WidgetText::from(RichText::new(about).size(12.0).color(t.file_dim)).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 66.0, egui::TextStyle::Body);
    ui.painter().galley(pos2(r.left() + 56.0, r.top() + 31.0), about, t.file_dim);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// An example: its picture over a title and a line of help; the border warms on hover.
fn example_card(ui: &mut egui::Ui, w: f32, e: &Example, picture: Option<&TextureHandle>) -> bool {
    let t = solidcraft_theme::Tokens::get();
    let pic_h = (w * 0.5).round();
    let (r, resp) = ui.allocate_exact_size(vec2(w, pic_h + 66.0), Sense::click());
    let hover = resp.hovered();
    let p = ui.painter();
    p.rect(r, 8.0, if hover { t.file_rail_hover } else { t.file_surface }, Stroke::new(1.0, if hover { COPPER } else { t.file_border }), StrokeKind::Inside);
    let pic = Rect::from_min_size(r.min + vec2(1.0, 1.0), vec2(w - 2.0, pic_h));
    match picture {
        Some(tex) => {
            egui::Image::new((tex.id(), pic.size())).corner_radius(egui::CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }).paint_at(ui, pic);
        }
        None => {
            ui.painter().rect_filled(pic, egui::CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }, t.file_background);
        }
    }
    let p = ui.painter();
    p.line_segment([pic.left_bottom(), pic.right_bottom()], Stroke::new(1.0, t.file_border));
    p.text(pos2(r.left() + 16.0, pic.bottom() + 20.0), Align2::LEFT_CENTER, e.name, FontId::proportional(15.0), t.text);
    if hover {
        p.text(pos2(r.right() - 16.0, pic.bottom() + 20.0), Align2::RIGHT_CENTER, "Open example", FontId::proportional(12.0), COPPER);
    }
    let about = wrapped(ui, e.about, 12.0, t.file_dim, w - 32.0, 2);
    ui.painter().galley(pos2(r.left() + 16.0, pic.bottom() + 34.0), about, t.file_dim);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn recent_row(ui: &mut egui::Ui, path: &Path, when: Option<&str>) -> bool {
    let t = solidcraft_theme::Tokens::get();
    let missing = !path.exists();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    if resp.hovered() && !missing {
        ui.painter().rect_filled(r, 5.0, t.file_rail_hover);
    }
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let dir = if !home.is_empty() && dir.starts_with(&home) { format!("~{}", &dir[home.len()..]) } else { dir };
    super::icons::doc(ui.painter(), Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), Vec2::splat(16.0)), super::icons::doc_type(&path.to_string_lossy()));
    let ink = if missing { t.file_dim } else { t.text };
    // The time sits at the right of the name line; the name gives way to it.
    let time = when.map(|w| ui.painter().layout_no_wrap(w.to_string(), FontId::proportional(11.5), t.file_dim));
    let time_w = time.as_ref().map_or(0.0, |g| g.size().x + 12.0);
    if let Some(g) = time {
        ui.painter().galley(pos2(r.right() - g.size().x - 6.0, r.top() + 13.0 - g.size().y / 2.0), g, t.file_dim);
    }
    let title = egui::WidgetText::from(RichText::new(if missing { format!("{name} (missing)") } else { name }).size(13.5).color(ink)).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 40.0 - time_w, egui::TextStyle::Body);
    ui.painter().galley(pos2(r.left() + 34.0, r.top() + 13.0 - title.size().y / 2.0), title, ink);
    let dir = egui::WidgetText::from(RichText::new(dir).size(11.5).color(t.file_dim)).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 40.0, egui::TextStyle::Body);
    ui.painter().galley(pos2(r.left() + 34.0, r.top() + 24.0), dir, t.file_dim);
    let resp = resp.on_hover_text(path.display().to_string());
    !missing && resp.clicked()
}

/// Key caps for a chord, or a menu path, then what it does.
pub(super) fn shortcut_row(ui: &mut egui::Ui, keys: &[&str], what: &str) {
    let t = solidcraft_theme::Tokens::get();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let menu = keys.iter().any(|k| k.len() > 1);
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
        ui.add_space(8.0);
        ui.label(what);
    });
}

/// Simple line glyphs for the Home page.
fn paint_glyph(p: &egui::Painter, r: Rect, glyph: &str, ink: Color32) {
    let s = Stroke::new(1.6, ink);
    let at = |x: f32, y: f32| pos2(r.left() + x * r.width(), r.top() + y * r.height());
    match glyph {
        "new" => {
            p.rect_stroke(Rect::from_min_max(at(0.15, 0.05), at(0.75, 0.95)), 2.0, s, StrokeKind::Middle);
            p.line_segment([at(0.75, 0.62), at(0.75, 0.98)], Stroke::new(2.0, COPPER));
            p.line_segment([at(0.57, 0.80), at(0.93, 0.80)], Stroke::new(2.0, COPPER));
        }
        "open" => {
            p.line(vec![at(0.05, 0.85), at(0.05, 0.15), at(0.35, 0.15), at(0.45, 0.28), at(0.85, 0.28), at(0.85, 0.42)], s);
            p.line(vec![at(0.05, 0.85), at(0.22, 0.42), at(0.98, 0.42), at(0.80, 0.85), at(0.05, 0.85)], s);
        }
        "import" => {
            p.rect_stroke(Rect::from_min_max(at(0.30, 0.05), at(0.95, 0.95)), 2.0, s, StrokeKind::Middle);
            p.line_segment([at(0.02, 0.50), at(0.62, 0.50)], s);
            p.line(vec![at(0.45, 0.33), at(0.62, 0.50), at(0.45, 0.67)], s);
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
            home.remember(project);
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
            assert_eq!(pic.width(), pic.height() * 2, "{}: pictures are 2:1", e.name);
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
}
