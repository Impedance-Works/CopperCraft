//! The window that lists the files an export will write, before and after it runs.

use super::dialog::{Part, Popup, Size, bar, button, main_button, problem};
use egui::RichText;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// One export kind the window can show.
pub struct Kind {
    pub id: &'static str,
    pub title: &'static str,
    pub done: &'static str,
    pub command: &'static str,
    pub folder: &'static str,
    pub param: &'static str,
}

pub static KINDS: [Kind; 7] = [
    Kind { id: "kicad", title: "Export to KiCad", done: "Exported to KiCad", command: "export.kicad", folder: "kicad", param: "dir" },
    Kind { id: "gerber", title: "Export Gerber Files", done: "Exported Gerber files", command: "export.gerbers", folder: "gerbers", param: "dir" },
    Kind { id: "drill", title: "Export NC Drill Files", done: "Exported NC drill files", command: "export.nc_drill", folder: "", param: "dir" },
    Kind { id: "pnp", title: "Export Pick and Place", done: "Exported pick and place", command: "export.pick_and_place", folder: "", param: "dir" },
    Kind { id: "netlist", title: "Export Netlist", done: "Exported the netlist", command: "export.netlist", folder: "", param: "dir" },
    Kind { id: "ipc2581", title: "Export IPC-2581", done: "Exported IPC-2581", command: "export.ipc2581", folder: "", param: "path" },
    Kind { id: "step", title: "Export STEP 3D Model", done: "Exported the STEP 3D model", command: "export.step", folder: "", param: "path" },
];

/// The export kind with `id`, if there is one.
pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

/// One file the export would write.
pub struct File {
    pub(super) name: String,
    pub(super) bytes: u64,
    pub(super) replaces: bool,
    /// When the file it replaces was last changed, in seconds.
    pub(super) old: Option<i64>,
}

/// One line of the file list.
pub struct Row {
    name: String,
    what: &'static str,
    count: usize,
    bytes: u64,
    replaces: usize,
    old: Option<i64>,
}

struct Group {
    key: String,
    name: String,
    what: &'static str,
    combine: bool,
    last: String,
    count: usize,
    bytes: u64,
    replaces: usize,
    old: Option<i64>,
}

impl Group {
    fn add(&mut self, file: &File) {
        self.count += 1;
        self.last = bottom(&file.name).to_string();
        self.bytes += file.bytes;
        self.replaces += usize::from(file.replaces);
        self.old = self.old.max(file.old);
    }

    fn row(self) -> Row {
        let name = match self.count {
            2 if self.combine => format!("{}, {}", self.name, unshared(&self.name, &self.last)),
            n if self.combine && n > 2 => format!("{} and {} more", self.name, n - 1),
            _ => self.name,
        };
        Row { name, what: self.what, count: self.count, bytes: self.bytes, replaces: self.replaces, old: self.old }
    }
}

/// `b` without the board's name that `a` starts with too: "B_Mask.gbr" after "Hub-F_Mask.gbr".
fn unshared<'a>(a: &str, b: &'a str) -> &'a str {
    let same = a.char_indices().zip(b.chars()).find(|((_, x), y)| x != y).map_or(0, |((i, _), _)| i);
    a[..same].rfind('-').map_or(b, |i| &b[i + 1..])
}

/// The order of the list, by what a file is. Copper comes first, from the top down.
fn rank(what: &str) -> usize {
    const ORDER: [&str; 23] = [
        "Project, net classes", "Schematic", "Board", "Symbol library", "Footprint library", "3D models", "Design rules", "Drawing sheet", "Library lists",
        "Top copper", "Inner copper", "Bottom copper", "Solder mask", "Paste", "Silkscreen", "Board outline", "Drill holes", "Part positions", "Netlist", "IPC-2581 board data", "3D model", "Job file", "",
    ];
    let what = if what.starts_with("Inner copper") { "Inner copper" } else { what };
    ORDER.iter().position(|w| *w == what).unwrap_or(ORDER.len())
}

/// Group `files` into the rows of `kind`'s list. Every file is in exactly one row.
pub fn rows(kind: &Kind, files: &[File]) -> Vec<Row> {
    let mut groups: Vec<Group> = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let (key, name, what, combine) = describe(kind, file, i);
        if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
            g.add(file);
        } else {
            groups.push(Group { key, name, what, combine, last: String::new(), count: 1, bytes: file.bytes, replaces: usize::from(file.replaces), old: file.old });
        }
    }
    groups.sort_by_key(|g| (rank(g.what), INNER.iter().position(|w| *w == g.what)));
    groups.into_iter().map(Group::row).collect()
}

fn describe(kind: &Kind, file: &File, i: usize) -> (String, String, &'static str, bool) {
    if kind.command == "export.kicad" {
        kicad_file(&file.name, i)
    } else if let Some(what) = single_what(kind.id) {
        (format!("#{i}"), file.name.clone(), what, false)
    } else {
        let what = gerber_what(&file.name);
        let paired = matches!(what, "Solder mask" | "Paste" | "Silkscreen" | "Drill holes");
        (if paired { what.to_string() } else { format!("#{i}") }, file.name.clone(), what, paired)
    }
}

fn single_what(id: &str) -> Option<&'static str> {
    Some(match id {
        "drill" => "Drill holes",
        "pnp" => "Part positions",
        "netlist" => "Netlist",
        "ipc2581" => "IPC-2581 board data",
        "step" => "3D model",
        _ => return None,
    })
}

fn kicad_file(name: &str, i: usize) -> (String, String, &'static str, bool) {
    if let Some(folder) = folder_ending(name, ".pretty") {
        return (format!("pretty:{folder}"), folder, "Footprint library", false);
    }
    if let Some(folder) = folder_ending(name, ".3dshapes") {
        return (format!("models:{folder}"), folder, "3D models", false);
    }
    let base = bottom(name).to_ascii_lowercase();
    if base.ends_with(".kicad_pro") {
        return (format!("#{i}"), bottom(name).to_string(), "Project, net classes", false);
    }
    if base.ends_with(".kicad_sch") {
        return ("schematic".to_string(), bottom(name).to_string(), "Schematic", true);
    }
    if base.ends_with(".kicad_pcb") {
        return (format!("#{i}"), bottom(name).to_string(), "Board", false);
    }
    if base.ends_with(".kicad_sym") {
        return (format!("#{i}"), bottom(name).to_string(), "Symbol library", false);
    }
    if base.ends_with(".kicad_dru") {
        return (format!("#{i}"), bottom(name).to_string(), "Design rules", false);
    }
    if base.ends_with(".kicad_wks") {
        return (format!("#{i}"), bottom(name).to_string(), "Drawing sheet", false);
    }
    if matches!(base.as_str(), "fp-lib-table" | "sym-lib-table" | "design-block-lib-table") {
        return ("library lists".to_string(), bottom(name).to_string(), "Library lists", true);
    }
    (format!("#{i}"), name.to_string(), "", false)
}

fn folder_ending(name: &str, ending: &str) -> Option<String> {
    let mut start = 0;
    for (i, c) in name.char_indices() {
        if c == '/' || c == '\\' {
            if name[start..i].to_ascii_lowercase().ends_with(ending) {
                return Some(name[..=i].to_string());
            }
            start = i + c.len_utf8();
        }
    }
    None
}

fn bottom(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn stem(name: &str) -> &str {
    let base = bottom(name);
    base.rsplit_once('.').map_or(base, |(stem, _)| stem)
}

const INNER: [&str; 32] = [
    "Inner copper 1", "Inner copper 2", "Inner copper 3", "Inner copper 4", "Inner copper 5", "Inner copper 6", "Inner copper 7", "Inner copper 8",
    "Inner copper 9", "Inner copper 10", "Inner copper 11", "Inner copper 12", "Inner copper 13", "Inner copper 14", "Inner copper 15", "Inner copper 16",
    "Inner copper 17", "Inner copper 18", "Inner copper 19", "Inner copper 20", "Inner copper 21", "Inner copper 22", "Inner copper 23", "Inner copper 24",
    "Inner copper 25", "Inner copper 26", "Inner copper 27", "Inner copper 28", "Inner copper 29", "Inner copper 30", "Inner copper 31", "Inner copper 32",
];

fn gerber_what(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".drl") {
        return "Drill holes";
    }
    if lower.ends_with(".gbrjob") {
        return "Job file";
    }
    let s = stem(name);
    let ends = |token: &str| s.ends_with(token);
    if ends("F_Cu") {
        "Top copper"
    } else if ends("B_Cu") {
        "Bottom copper"
    } else if let Some(inner) = inner_copper(s) {
        inner
    } else if ends("F_Mask") || ends("B_Mask") {
        "Solder mask"
    } else if ends("F_Paste") || ends("B_Paste") {
        "Paste"
    } else if ends("F_Silkscreen") || ends("B_Silkscreen") {
        "Silkscreen"
    } else if ends("Edge_Cuts") {
        "Board outline"
    } else {
        ""
    }
}

fn inner_copper(s: &str) -> Option<&'static str> {
    let before = s.strip_suffix("_Cu")?;
    let digits = before.chars().rev().take_while(char::is_ascii_digit).count();
    if digits == 0 || !before[..before.len() - digits].ends_with("In") {
        return None;
    }
    let n = before[before.len() - digits..].parse::<usize>().ok()?;
    INNER.get(n.checked_sub(1)?).copied()
}

/// What an export command found to write.
pub struct Listing {
    pub(super) dir: PathBuf,
    pub(super) files: Vec<File>,
    pub(super) warnings: Vec<String>,
    pub(super) unmapped: Vec<String>,
}

fn changed_at(file: &Path) -> Option<i64> {
    let at = std::fs::metadata(file).and_then(|m| m.modified()).ok()?;
    jiff::Timestamp::try_from(at).ok().map(jiff::Timestamp::as_second)
}

/// "Overwrites file from 12:30pm"; the newest one's time for a row of several files.
fn overwrites(row: &Row, now: &jiff::ZonedDateTime) -> String {
    let files = match row.replaces {
        0 => return String::new(),
        1 => "Overwrites file".to_string(),
        n => format!("Overwrites {n} files"),
    };
    let Some(at) = row.old.and_then(|s| jiff::Timestamp::from_second(s).ok()) else { return files };
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let when = if at.date() == now.date() {
        at.strftime("%-I:%M%P").to_string()
    } else if now.date().yesterday().is_ok_and(|d| d == at.date()) {
        "yesterday".to_string()
    } else {
        at.strftime(if at.year() == now.year() { "%-d %b" } else { "%-d %b %Y" }).to_string()
    };
    format!("{files} from {when}")
}

/// Read the listing out of an export command's result.
pub fn listing(result: &Value) -> Listing {
    let dir = result.get("dir").and_then(Value::as_str).map(PathBuf::from).unwrap_or_default();
    let files: Vec<File> = result
        .get("list")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| {
                    let name = v.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                    let replaces = v.get("replaces").and_then(Value::as_bool).unwrap_or(false);
                    let old = if replaces { changed_at(&dir.join(&name)) } else { None };
                    File { name, bytes: v.get("bytes").and_then(Value::as_u64).unwrap_or(0), replaces, old }
                })
                .collect()
        })
        .unwrap_or_default();
    let mut warnings = strings(result.get("warnings"));
    warnings.sort_by_key(|w| super::msgs::short_warning(w).is_none());
    let unmapped: Vec<String> = result
        .get("unmapped_rules")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| {
                    v.as_str()
                        .or_else(|| v.get("name").and_then(Value::as_str))
                        .or_else(|| v.get("text").and_then(Value::as_str))
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    Listing { dir, files, warnings, unmapped }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// Where the export window is.
pub enum State {
    Looking,
    Ready(Listing),
    Stopped { listing: Option<Listing>, why: Vec<String> },
    Running { since: f64 },
    Done(Listing),
    Failed(String),
}

/// What the user did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Close,
    ChangeFolder,
    Export,
    ExportAnyway,
    Reveal,
    CopyMessage,
    TryAgain,
}

/// The export window, one for each kind of export.
pub struct ExportWindow {
    pub kind: &'static Kind,
    pub project: String,
    pub folder: Option<PathBuf>,
    pub params: Value,
    pub run: u64,
    pub state: State,
    /// The Gerber X2 menu's: its folder is not remembered, and the status bar names it when done.
    pub x2: bool,
    show_all: bool,
}

impl ExportWindow {
    pub fn open(kind: &'static Kind, project: String, folder: Option<PathBuf>, params: Value) -> Self {
        Self { kind, project, folder, params, run: 0, state: State::Looking, x2: false, show_all: false }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Option<Act> {
        let mut act = None;
        let running = matches!(&self.state, State::Running { .. });
        let short = match &self.state {
            State::Done(l) => l.warnings.iter().find_map(|w| super::msgs::short_warning(w)),
            _ => None,
        };
        let short_title = short.map(|n| format!("{}, but the board has {n} short circuit{}", self.kind.done, if n == 1 { "" } else { "s" }));
        let title = match &self.state {
            State::Done(_) => short_title.as_deref().unwrap_or(self.kind.done),
            State::Failed(_) => "Export failed",
            _ => self.kind.title,
        };
        let project = self.project.clone();
        let popup = Popup { id: "export", title, subtitle: &project, size: Size::Medium };
        let shown = popup.show_modal(ctx, |ui, part| {
            let mut show_all = self.show_all;
            match part {
                Part::Body => self.body(ui, &mut act, &mut show_all),
                Part::Buttons => self.buttons(ui, &mut act),
                Part::Status => self.status(ui),
            }
            self.show_all = show_all;
        });
        if act.is_some() {
            return act;
        }
        if running {
            return None;
        }
        if shown.enter {
            return match &self.state {
                State::Ready(_) => Some(Act::Export),
                State::Failed(_) => Some(Act::TryAgain),
                State::Looking | State::Stopped { .. } | State::Done(_) => Some(Act::Close),
                State::Running { .. } => None,
            };
        }
        shown.close.then_some(Act::Close)
    }

    fn body(&self, ui: &mut egui::Ui, act: &mut Option<Act>, show_all: &mut bool) {
        match &self.state {
            State::Looking => {
                let text = if self.folder.is_some() { "Looking at what will be written..." } else { "Choose a folder for the files." };
                ui.label(text);
            }
            State::Ready(l) => {
                ui.label(RichText::new("Will be written").strong());
                let replaced = l.files.iter().filter(|f| f.replaces).count();
                if replaced > 0 {
                    ui.label(if replaced == 1 { "1 file in this folder is overwritten.".to_string() } else { format!("{replaced} files in this folder are overwritten.") });
                }
                table(ui, &rows(self.kind, &l.files), |row| overwrites(row, &jiff::ZonedDateTime::now()));
                notes(ui, l, show_all);
                if folder_line(ui, &l.dir, true) {
                    *act = Some(Act::ChangeFolder);
                }
            }
            State::Stopped { listing, why } => {
                for line in why {
                    problem(ui, line);
                }
                ui.label("The files would not match the design.");
                if let Some(l) = listing {
                    table(ui, &rows(self.kind, &l.files), |row| overwrites(row, &jiff::ZonedDateTime::now()));
                    notes(ui, l, show_all);
                    folder_line(ui, &l.dir, false);
                }
            }
            State::Running { since } => {
                if ui.input(|i| i.time) - *since < 1.0 {
                    ui.ctx().request_repaint();
                } else {
                    ui.label("Writing the files...");
                    bar(ui, 4.0, None);
                    if let Some(folder) = &self.folder {
                        folder_path(ui, folder);
                    }
                }
            }
            State::Done(l) => {
                let total: u64 = l.files.iter().map(|f| f.bytes).sum();
                ui.label(format!("{} file{}, {}", l.files.len(), if l.files.len() == 1 { "" } else { "s" }, file_size(total)));
                table(ui, &rows(self.kind, &l.files), |row| file_size(row.bytes));
                notes(ui, l, show_all);
                folder_line(ui, &l.dir, false);
            }
            State::Failed(msg) => {
                problem(ui, msg);
                if let Some(folder) = &self.folder {
                    if folder_line(ui, folder, true) {
                        *act = Some(Act::ChangeFolder);
                    }
                } else if button(ui, "Change...").clicked() {
                    *act = Some(Act::ChangeFolder);
                }
            }
        }
    }

    fn buttons(&self, ui: &mut egui::Ui, act: &mut Option<Act>) {
        match &self.state {
            State::Looking => {
                if self.folder.is_none() && button(ui, "Change...").clicked() {
                    *act = Some(Act::ChangeFolder);
                }
                if button(ui, "Cancel").clicked() {
                    *act = Some(Act::Close);
                }
            }
            State::Ready(l) => {
                let replaced = l.files.iter().filter(|f| f.replaces).count() > 0;
                if main_button(ui, if replaced { "Overwrite and Export" } else { "Export" }, true).clicked() {
                    *act = Some(Act::Export);
                }
                if button(ui, "Cancel").clicked() {
                    *act = Some(Act::Close);
                }
            }
            State::Stopped { .. } => {
                if main_button(ui, "Cancel", true).clicked() {
                    *act = Some(Act::Close);
                }
                if button(ui, "Export Anyway").clicked() {
                    *act = Some(Act::ExportAnyway);
                }
            }
            State::Running { .. } => {}
            State::Done(_) => {
                if main_button(ui, "Done", true).clicked() {
                    *act = Some(Act::Close);
                }
                let reveal = if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Show in Folder" };
                if button(ui, reveal).clicked() {
                    *act = Some(Act::Reveal);
                }
            }
            State::Failed(_) => {
                if main_button(ui, "Try Again", true).clicked() {
                    *act = Some(Act::TryAgain);
                }
                if button(ui, "Close").clicked() {
                    *act = Some(Act::Close);
                }
                if button(ui, "Copy Message").clicked() {
                    *act = Some(Act::CopyMessage);
                }
            }
        }
    }

    fn status(&self, ui: &mut egui::Ui) {
        if let State::Ready(l) = &self.state {
            let replaced = l.files.iter().filter(|f| f.replaces).count();
            let text = if replaced > 0 {
                format!("{replaced} overwritten, {} new", l.files.len().saturating_sub(replaced))
            } else {
                format!("{} file{}", l.files.len(), if l.files.len() == 1 { "" } else { "s" })
            };
            ui.label(text);
        }
    }
}

const ROW: f32 = 24.0;

/// The files in a frame: name, what it is, and `right` at the end of the line.
fn table(ui: &mut egui::Ui, rows: &[Row], right: impl Fn(&Row) -> String) {
    if rows.is_empty() {
        return;
    }
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    let rights: Vec<RichText> = rows.iter().map(|row| RichText::new(right(row)).weak()).collect();
    let width = |t: &RichText| egui::WidgetText::from(t.clone()).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body).size().x;
    let side = rights.iter().map(width).fold(60.0, f32::max).ceil() + 4.0;
    let (all, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW * rows.len() as f32), egui::Sense::hover());
    ui.painter().rect_stroke(all, 4.0, line, egui::StrokeKind::Inside);
    for (i, (row, right)) in rows.iter().zip(rights).enumerate() {
        let top = all.top() + ROW * i as f32;
        if i > 0 {
            ui.painter().hline(all.x_range(), top, line);
        }
        let cell = |from: f32, to: f32| egui::Rect::from_min_max(egui::pos2(all.left() + from, top), egui::pos2(all.left() + to, top + ROW));
        let end = all.width() - 10.0;
        let middle = ((end - side) * 0.56).round();
        let what = if row.name.ends_with('/') { format!("{}, {} file{}", row.what, row.count, if row.count == 1 { "" } else { "s" }) } else { row.what.to_string() };
        put(ui, cell(10.0, middle - 10.0), egui::Align::Min, RichText::new(&row.name));
        put(ui, cell(middle, end - side - 6.0), egui::Align::Min, RichText::new(what).weak());
        put(ui, cell(end - side, end), egui::Align::Max, right);
    }
}

fn put(ui: &mut egui::Ui, at: egui::Rect, side: egui::Align, text: RichText) {
    if text.is_empty() {
        return;
    }
    let layout = if side == egui::Align::Max { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
    ui.scope_builder(egui::UiBuilder::new().max_rect(at).layout(layout), |ui| ui.add(egui::Label::new(text).truncate()));
}

fn notes(ui: &mut egui::Ui, l: &Listing, show_all: &mut bool) {
    let rules = match l.unmapped.len() {
        0 => String::new(),
        1 => "1 design rule has no KiCad equivalent and is left out.".to_string(),
        n => format!("{n} design rules have no KiCad equivalent and are left out."),
    };
    if !l.unmapped.is_empty() || l.warnings.len() > 5 {
        ui.horizontal(|ui| {
            if !rules.is_empty() {
                ui.label(rules);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.link(if *show_all { "Hide" } else { "Show All" }).clicked() {
                    *show_all = !*show_all;
                }
            });
        });
    }
    if *show_all {
        for rule in &l.unmapped {
            ui.label(rule);
        }
    }
    let shown = if *show_all { l.warnings.len() } else { l.warnings.len().min(5) };
    for warning in &l.warnings[..shown] {
        if super::msgs::short_warning(warning).is_some() {
            ui.label(RichText::new(warning).color(ui.visuals().error_fg_color));
        } else {
            ui.label(warning);
        }
    }
    if !*show_all && l.warnings.len() > 5 {
        ui.label(format!("and {} more", l.warnings.len() - 5));
    }
}

fn folder_line(ui: &mut egui::Ui, folder: &Path, change: bool) -> bool {
    folder_row(ui, "Folder", folder, change)
}

/// A row that says `label` and shows `folder` in a box, with a button to choose another.
pub(super) fn folder_row(ui: &mut egui::Ui, label: &str, folder: &Path, change: bool) -> bool {
    let mut changed = false;
    ui.add_space(4.0);
    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            changed = change && button(ui, "Change...").clicked();
            let (at, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
            let v = ui.visuals();
            ui.painter().rect(at, 4.0, v.extreme_bg_color, v.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
            let inside = at.shrink2(egui::vec2(8.0, 0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inside).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| folder_path(ui, folder));
        });
    });
    changed
}

fn folder_path(ui: &mut egui::Ui, folder: &Path) {
    let full = folder.display().to_string();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    ui.add(egui::Label::new(short_path(folder, home.as_deref())).truncate()).on_hover_text(full);
}

/// `path` as a person writes it: without the `\\?\` Windows puts before a full path, and from the
/// home folder on as `~`.
pub(super) fn tilde(path: &Path, home: Option<&Path>) -> String {
    let text = path.display().to_string();
    let plain = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    };
    let inside = home.filter(|h| h.components().count() > 1).and_then(|h| Path::new(&plain).strip_prefix(h).ok());
    match inside {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => plain,
    }
}

/// `path` from the home folder on, and without its middle when it is long.
pub(super) fn short_path(path: &Path, home: Option<&Path>) -> String {
    let text = tilde(path, home);
    let n = text.chars().count();
    if n <= 60 {
        return text;
    }
    let head: String = text.chars().take(20).collect();
    let tail: String = text.chars().skip(n - 36).collect();
    format!("{head}...{tail}")
}

fn file_size(bytes: u64) -> String {
    let kb = bytes as f64 / 1000.0;
    if kb >= 1000.0 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if kb < 10.0 {
        format!("{kb:.1} KB")
    } else {
        format!("{kb:.0} KB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::popout::fake;
    use egui::{Event, Modifiers, Pos2, Rect, vec2};

    fn files(names: &[&str]) -> Vec<File> {
        names.iter().map(|n| File { name: (*n).to_string(), bytes: 100, replaces: false, old: None }).collect()
    }

    fn sample() -> Listing {
        Listing {
            dir: PathBuf::from("/tmp/export"),
            files: files(&["board.kicad_pcb", "board.kicad_sch"]),
            warnings: vec!["first warning".to_string()],
            unmapped: vec!["rule A".to_string()],
        }
    }

    fn frame(ctx: &egui::Context, w: &mut ExportWindow, events: Vec<Event>) -> (Option<Act>, Vec<(String, Rect)>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))), events, ..Default::default() };
        let mut act = None;
        let mut out = ctx.run_ui(input, |ui| {
            act = w.show(ui.ctx());
        });
        out.textures_delta.clear();
        let texts = out
            .shapes
            .iter()
            .filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None })
            .collect();
        (act, texts)
    }

    fn warm(ctx: &egui::Context, w: &mut ExportWindow) -> Vec<String> {
        frame(ctx, w, vec![]);
        let (_, texts) = frame(ctx, w, vec![]);
        texts.into_iter().map(|t| t.0).collect()
    }

    fn key(key: egui::Key) -> Vec<Event> {
        vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
    }

    #[test]
    fn kicad_rows_group_footprints_and_sheets() {
        let mut list: Vec<File> = (0..54).map(|i| File { name: format!("lib.pretty/F{i}.kicad_mod"), bytes: 10, replaces: false, old: None }).collect();
        list.extend(files(&["board.kicad_sch", "sheet2.kicad_sch", "sheet3.kicad_sch", "board.kicad_pro", "board.kicad_pcb"]));
        let got = rows(&KINDS[0], &list);
        assert_eq!(got.iter().map(|r| r.count).sum::<usize>(), list.len());
        let footprints: Vec<&Row> = got.iter().filter(|r| r.what == "Footprint library").collect();
        assert_eq!(footprints.len(), 1);
        assert_eq!(footprints[0].count, 54);
        let schematic = got.iter().find(|r| r.what == "Schematic").expect("a schematic row");
        assert_eq!(schematic.count, 3);
        assert_eq!(schematic.name, "board.kicad_sch and 2 more");
    }

    #[test]
    fn gerber_rows_name_each_layer() {
        let list = files(&[
            "p-F_Cu.gbr",
            "p-B_Cu.gbr",
            "p-In2_Cu.gbr",
            "p-F_Mask.gbr",
            "p-B_Paste.gbr",
            "p-F_Silkscreen.gbr",
            "p-Edge_Cuts.gbr",
            "p.drl",
            "p-gbrjob.gbrjob",
            "notes.txt",
        ]);
        let got = rows(&KINDS[1], &list);
        let whats: Vec<&str> = got.iter().map(|r| r.what).collect();
        assert_eq!(whats, vec!["Top copper", "Inner copper 2", "Bottom copper", "Solder mask", "Paste", "Silkscreen", "Board outline", "Drill holes", "Job file", ""]);
        assert_eq!(got.iter().map(|r| r.count).sum::<usize>(), list.len());
    }

    #[test]
    fn both_sides_share_a_row() {
        let list = files(&["Hub-B_Mask.gbr", "Hub-F_Mask.gbr", "Hub-NPTH.drl", "Hub-PTH.drl", "Hub-PTH-L1-L2.drl"]);
        let got = rows(&KINDS[1], &list);
        assert_eq!(got.iter().map(|r| (r.name.as_str(), r.count)).collect::<Vec<_>>(), [("Hub-B_Mask.gbr, F_Mask.gbr", 2), ("Hub-NPTH.drl and 2 more", 3)]);
        assert_eq!(rows(&KINDS[0], &files(&["fp-lib-table", "sym-lib-table"]))[0].name, "fp-lib-table, sym-lib-table");
    }

    #[test]
    fn design_block_library_table_is_a_library_list() {
        let one = rows(&KINDS[0], &files(&["design-block-lib-table"]));
        assert_eq!(one.len(), 1);
        assert_eq!((one[0].name.as_str(), one[0].what, one[0].count), ("design-block-lib-table", "Library lists", 1));
        let all = rows(&KINDS[0], &files(&["fp-lib-table", "sym-lib-table", "design-block-lib-table"]));
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].what, all[0].count, all[0].name.as_str()), ("Library lists", 3, "fp-lib-table and 2 more"));
    }

    #[test]
    fn each_new_kind_names_its_file() {
        for (id, name, what) in [
            ("drill", "p-PTH.drl", "Drill holes"),
            ("pnp", "p-PnP.csv", "Part positions"),
            ("netlist", "p-netlist.txt", "Netlist"),
            ("ipc2581", "p-IPC-2581C.xml", "IPC-2581 board data"),
            ("step", "p-3D.step", "3D model"),
        ] {
            let k = kind(id).expect("a kind");
            let got = rows(k, &files(&[name]));
            assert_eq!(got.len(), 1);
            assert_eq!(got[0].what, what);
        }
        let drills = rows(kind("drill").expect("a kind"), &files(&["p-PTH.drl", "p-NPTH.drl"]));
        assert_eq!(drills.len(), 2);
    }

    #[test]
    fn a_folder_is_shown_from_home_on() {
        let home = Some(Path::new("/Users/me"));
        assert_eq!(short_path(&Path::new("/Users/me").join("a").join("kicad"), home), "~/a/kicad".replace('/', std::path::MAIN_SEPARATOR_STR));
        assert_eq!(short_path(Path::new("/Users/meg/kicad"), home), "/Users/meg/kicad");
        assert_eq!(short_path(Path::new("/tmp/kicad"), Some(Path::new("/"))), "/tmp/kicad");
        let long = short_path(Path::new(&format!("/tmp/{}/gerbers", "x".repeat(80))), home);
        assert!(long.contains("...") && long.ends_with("/gerbers") && long.chars().count() == 59, "{long}");
    }

    #[test]
    fn a_row_says_how_old_the_file_it_overwrites_is() {
        let now: jiff::ZonedDateTime = "2026-12-27T18:40:00+09:00[Asia/Tokyo]".parse().unwrap();
        let text = |replaces, at: Option<&str>| {
            let old = at.map(|t| format!("{t}+09:00").parse::<jiff::Timestamp>().unwrap().as_second());
            overwrites(&Row { name: String::new(), what: "", count: 3, bytes: 0, replaces, old }, &now)
        };
        assert_eq!(text(0, None), "");
        assert_eq!(text(1, None), "Overwrites file");
        assert_eq!(text(1, Some("2026-12-27T12:30:00")), "Overwrites file from 12:30pm");
        assert_eq!(text(3, Some("2026-12-27T00:05:00")), "Overwrites 3 files from 12:05am");
        assert_eq!(text(1, Some("2026-12-26T23:59:00")), "Overwrites file from yesterday");
        assert_eq!(text(1, Some("2026-03-04T12:00:00")), "Overwrites file from 4 Mar");
        assert_eq!(text(1, Some("2025-12-24T12:00:00")), "Overwrites file from 24 Dec 2025");
    }

    #[test]
    fn the_time_comes_from_the_file_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("coppercraft-overwrites-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.gbr"), "x").unwrap();
        let l = listing(&serde_json::json!({"dir": dir, "list": [{"name": "a.gbr", "replaces": true}, {"name": "b.gbr", "replaces": false}]}));
        std::fs::remove_dir_all(&dir).ok();
        let age = jiff::Timestamp::now().as_second() - l.files[0].old.unwrap();
        assert!((-2..60).contains(&age), "{age}");
        assert_eq!(l.files[1].old, None);
    }

    #[test]
    fn listing_reads_the_engine_result() {
        let value = serde_json::json!({
            "dir": "/tmp/out",
            "list": [{"name": "a.kicad_pcb", "bytes": 12, "replaces": true}],
            "warnings": ["careful"],
            "unmapped_rules": ["one", {"name": "two"}, {"other": "three"}]
        });
        let l = listing(&value);
        assert_eq!(l.dir, PathBuf::from("/tmp/out"));
        assert_eq!(l.files.len(), 1);
        assert_eq!(l.files[0].name, "a.kicad_pcb");
        assert_eq!(l.files[0].bytes, 12);
        assert!(l.files[0].replaces);
        assert_eq!(l.warnings, vec!["careful".to_string()]);
        assert_eq!(l.unmapped.len(), 3);
        assert_eq!(l.unmapped[0], "one");
        assert_eq!(l.unmapped[1], "two");
        let empty = listing(&serde_json::json!({}));
        assert!(empty.dir.as_os_str().is_empty() && empty.files.is_empty() && empty.warnings.is_empty() && empty.unmapped.is_empty());
    }

    #[test]
    fn every_state_draws_and_shows_its_buttons() {
        let ready_listing = sample();
        let done_listing = sample();
        let cases: Vec<(State, Vec<&str>)> = vec![
            (State::Looking, vec!["Looking at what will be written...", "Cancel"]),
            (State::Ready(ready_listing), vec!["Will be written", "Export", "Cancel", "Change..."]),
            (State::Stopped { listing: Some(sample()), why: vec!["bad thing".to_string()] }, vec!["bad thing", "The files would not match the design.", "Export Anyway", "Cancel"]),
            (State::Running { since: -5.0 }, vec!["Writing the files..."]),
            (State::Done(done_listing), vec!["Exported to KiCad", "Done", if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Show in Folder" }]),
            (State::Failed("it broke".to_string()), vec!["Export failed", "it broke", "Try Again", "Close", "Copy Message"]),
        ];
        for (state, expected) in cases {
            let ctx = egui::Context::default();
            let mut w = ExportWindow { kind: &KINDS[0], project: "p".to_string(), folder: Some(PathBuf::from("/tmp/out")), params: serde_json::json!({}), run: 0, state, x2: false, show_all: false };
            let texts = warm(&ctx, &mut w);
            for want in expected {
                assert!(texts.iter().any(|t| t == want), "missing {want:?} in {texts:?}");
            }
        }
        let ctx = egui::Context::default();
        let mut looking = ExportWindow::open(&KINDS[0], "p".to_string(), None, serde_json::json!({}));
        let texts = warm(&ctx, &mut looking);
        assert!(texts.iter().any(|t| t == "Choose a folder for the files.") && texts.iter().any(|t| t == "Change..."));
    }

    #[test]
    fn ready_says_where_it_writes_and_whether_it_overwrites() {
        let ctx = egui::Context::default();
        let destination = PathBuf::from("/tmp/coppercraft-export-destination");
        let mut copy_listing = sample();
        copy_listing.dir = destination.clone();
        let mut copy = ExportWindow { kind: &KINDS[0], project: "p".to_string(), folder: Some(destination.clone()), params: serde_json::json!({}), run: 0, state: State::Ready(copy_listing), x2: false, show_all: false };
        let texts = warm(&ctx, &mut copy);
        assert!(texts.iter().any(|t| t == "Will be written"), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("export-destination")), "the destination folder is shown: {texts:?}");
        assert!(texts.iter().any(|t| t == "Export"), "copy keeps the Export button: {texts:?}");
        assert!(!texts.iter().any(|t| t == "Overwrite and Export"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.contains("overwritten")), "{texts:?}");
        let mut list = sample();
        list.dir = destination.clone();
        list.files[0].replaces = true;
        let mut replace = ExportWindow { kind: &KINDS[0], project: "p".to_string(), folder: Some(destination.clone()), params: serde_json::json!({}), run: 0, state: State::Ready(list), x2: false, show_all: false };
        let texts = warm(&ctx, &mut replace);
        assert!(texts.iter().any(|t| t == "Will be written"), "{texts:?}");
        assert!(texts.iter().any(|t| t.contains("export-destination")), "the destination folder is shown: {texts:?}");
        assert!(texts.iter().any(|t| t == "1 file in this folder is overwritten."), "{texts:?}");
        assert!(texts.iter().any(|t| t.starts_with("Overwrites file")), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Overwrite and Export"), "{texts:?}");
    }

    #[test]
    fn ready_export_button_gives_export() {
        let ctx = egui::Context::default();
        let mut w = ExportWindow { kind: &KINDS[0], project: "p".to_string(), folder: None, params: serde_json::json!({}), run: 0, state: State::Ready(sample()), x2: false, show_all: false };
        frame(&ctx, &mut w, vec![]);
        let (_, texts) = frame(&ctx, &mut w, vec![]);
        let at = texts.iter().find(|t| t.0 == "Export").expect("the Export button").1.center();
        let mut got = None;
        for events in fake::click(at) {
            let (act, _) = frame(&ctx, &mut w, events);
            got = act.or(got);
        }
        assert_eq!(got, Some(Act::Export));
    }

    #[test]
    fn esc_closes_ready_but_not_running() {
        let ctx = egui::Context::default();
        let mut ready = ExportWindow { kind: &KINDS[0], project: "p".to_string(), folder: None, params: serde_json::json!({}), run: 0, state: State::Ready(sample()), x2: false, show_all: false };
        warm(&ctx, &mut ready);
        let (act, _) = frame(&ctx, &mut ready, key(egui::Key::Escape));
        assert_eq!(act, Some(Act::Close));

        let ctx = egui::Context::default();
        let mut running = ExportWindow { kind: &KINDS[0], project: "p".to_string(), folder: None, params: serde_json::json!({}), run: 0, state: State::Running { since: -5.0 }, x2: false, show_all: false };
        warm(&ctx, &mut running);
        let (act, _) = frame(&ctx, &mut running, key(egui::Key::Escape));
        assert_eq!(act, None);
    }

    #[test]
    fn enter_in_stopped_never_gives_export_anyway() {
        let ctx = egui::Context::default();
        let mut w = ExportWindow {
            kind: &KINDS[0],
            project: "p".to_string(),
            folder: None,
            params: serde_json::json!({}),
            run: 0,
            state: State::Stopped { listing: None, why: vec!["nope".to_string()] },
            x2: false,
            show_all: false,
        };
        warm(&ctx, &mut w);
        let (act, _) = frame(&ctx, &mut w, key(egui::Key::Enter));
        assert_eq!(act, Some(Act::Close));
        assert_ne!(act, Some(Act::ExportAnyway));
    }
}
