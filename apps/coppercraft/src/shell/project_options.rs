//! Project > Project Options: which violations are reported and how (Error Reporting), the
//! Connection Matrix, and the project's facts, net scope and net names (Options). Nothing changes until OK,
//! which runs one sch.erc.set_options with only what is different.

use super::dialog::{Part, Popup, Size, button, chip, field, main_button, take_enter};
use super::jobs::Job;
use super::{Shell, font_pick, prefs};
use coppercraft_connect::erc_options::{Check, ErcOptions, KINDS, Level, SLOT_NAMES, SLOTS, UNCONNECTED, kind, slot, slot_named};
use coppercraft_connect::{HIGHER_PARAM, NUMBERS_PARAM, POWER_PARAM, naming_option};
use coppercraft_engine::Session;
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch::PinType;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};

const LEVELS: [Level; 4] = [Level::NoReport, Level::Warning, Level::Error, Level::Fatal];

/// The groups of Error Reporting, in the order they are listed.
const GROUPS: [(&str, &str); 8] = [
    ("Nets", "Violations Associated with Nets"),
    ("Components", "Violations Associated with Components"),
    ("Buses", "Violations Associated with Buses"),
    ("Documents", "Violations Associated with Documents"),
    ("Harnesses", "Violations Associated with Harnesses"),
    ("Parameters", "Violations Associated with Parameters"),
    ("Others", "Violations Associated with Others"),
    ("Drawing", "Drawing (CopperCraft only, off by default)"),
];

const SCOPES: [&str; 6] = ["Automatic", "Flat", "Hierarchical", "Strict Hierarchical", "Global", "KiCad"];

/// The options for net names: the parameter, what `sch.set_net_naming` calls it, the text of its
/// box and what it does.
const NAMING: [(&str, &str, &str, &str); 3] = [
    (NUMBERS_PARAM, "sheet_numbers", "Append Sheet Numbers to Local Nets", "A net that a net label names and that stays on one sheet gets the sheet's number: CLK on sheet 3 is CLK_3"),
    (HIGHER_PARAM, "higher_level_first", "Higher Level Names Take Priority", "Of two names of the same kind on a net, the one on the higher sheet names it"),
    (POWER_PARAM, "power_ports_first", "Power Port Names Take Priority", "A power port names its net even when a net label is on it"),
];

/// The rows and columns of the matrix as shown: Power Output beside the other pins, though it is
/// stored last.
fn shown_slots() -> [usize; SLOTS] {
    let power_output = slot(PinType::PowerOutput);
    std::array::from_fn(|i| match i {
        0..8 => i,
        8 => power_output,
        _ => i - 1,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Errors,
    Matrix,
    Options,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Found,
    Changed,
}

/// What the window opens on: one check, or the pair of types that gave it its level.
pub(super) struct Show {
    pub kind: String,
    pub types: Option<(usize, usize)>,
}

/// How many of each kind, and of each pair of types, this project has now, also of what is not reported.
#[derive(Default, Debug)]
struct Counts {
    /// By the pair of types it is about, if any: an allowed pair on a net is no violation.
    kinds: HashMap<String, HashMap<Option<(usize, usize)>, usize>>,
    pairs: HashMap<(usize, usize), usize>,
}

/// The window's own copy of the options, until OK.
pub(super) struct Draft {
    tab: Tab,
    start: ErcOptions,
    now: ErcOptions,
    start_scope: String,
    scope: String,
    start_font: TextFont,
    font: TextFont,
    /// The options of [`NAMING`], as they were and as they are now.
    start_naming: [bool; 3],
    naming: [bool; 3],
    search: String,
    filter: Filter,
    open: BTreeSet<&'static str>,
    /// The square of the matrix that is chosen: its row and column.
    cell: (usize, usize),
    counts: Option<Counts>,
    job: Option<Job<Counts>>,
    /// The project it is about: another one in its place closes the window.
    project: u64,
}

pub(super) fn level_colour(l: Level) -> Color32 {
    match l {
        Level::NoReport => Color32::from_rgb(0x6F, 0x78, 0x87),
        Level::Warning => Color32::from_rgb(0xE9, 0xCB, 0x35),
        Level::Error => Color32::from_rgb(0xEE, 0x8A, 0x2C),
        Level::Fatal => Color32::from_rgb(0xE0, 0x52, 0x4C),
    }
}

/// The small square of a level; hollow when the matrix decides.
pub(super) fn level_square(p: &egui::Painter, centre: Pos2, level: Option<Level>) {
    let r = Rect::from_center_size(centre, vec2(12.0, 12.0));
    match level {
        Some(l) => drop(p.rect_filled(r, 3.0, level_colour(l))),
        None => drop(p.rect_stroke(r, 3.0, Stroke::new(1.5, level_colour(Level::NoReport)), egui::StrokeKind::Inside)),
    }
}

/// The level's name here; the engine and Altium's files say "Fatal Error".
fn level_name(l: Option<Level>) -> &'static str {
    match l {
        None => "From matrix",
        Some(Level::Fatal) => "Fatal",
        Some(l) => l.name(),
    }
}

fn count(mut session: Session) -> Counts {
    let mut out = Counts::default();
    let Ok(v) = session.run("sch.erc", json!({"show_not_reported": true})) else { return out };
    for x in ["violations", "not_reported"].iter().flat_map(|k| v[*k].as_array().into_iter().flatten()) {
        let pair = x["types"][0].as_str().and_then(slot_named).zip(x["types"][1].as_str().and_then(slot_named)).map(|(a, b)| (a.min(b), a.max(b)));
        *out.kinds.entry(x["kind"].as_str().unwrap_or_default().into()).or_default().entry(pair).or_default() += 1;
        if let Some(pair) = pair {
            *out.pairs.entry(pair).or_default() += 1;
        }
    }
    out
}

/// "An input pin with nothing connected to it."
fn pair_in_words(a: usize, b: usize) -> String {
    let name = |s: usize| SLOT_NAMES[s].split(' ').map(|w| if matches!(w, "IO" | "HiZ") { w.to_string() } else { w.to_lowercase() }).collect::<Vec<_>>().join(" ");
    let one = |s: usize| {
        let n = name(s);
        format!("{} {n}", if n.starts_with(['a', 'e', 'i', 'o', 'u', 'I']) { "an" } else { "a" })
    };
    let first = |s: usize| {
        let n = one(s);
        format!("A{}", &n[1..])
    };
    match (a, b) {
        (UNCONNECTED, UNCONNECTED) => "Nothing on its own. No check uses this square.".into(),
        (UNCONNECTED, x) | (x, UNCONNECTED) => format!("{} with nothing connected to it.", first(x)),
        _ if a == b && name(a).ends_with("entry") => format!("Two {}ies on one net.", name(a).trim_end_matches('y')),
        _ if a == b => format!("Two {}s on one net.", name(a)),
        _ => format!("{} and {} on one net.", first(a), one(b)),
    }
}

/// The check that takes its level from this square. A level set for the check itself wins.
fn fed_by(a: usize, b: usize) -> &'static str {
    let pin = |s: usize| s < 8 || s == slot(PinType::PowerOutput);
    let output = slot(PinType::Output);
    match (a, b) {
        (UNCONNECTED, x) | (x, UNCONNECTED) => if pin(x) { "unconnected_pin" } else { "unconnected_object" },
        _ if (a, b) == (output, output) => "output_conflict",
        _ if pin(a) && pin(b) => "pin_conflict",
        _ if a == b => "similar_objects",
        _ => "connection_problem",
    }
}

fn some(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl Draft {
    fn new(session: &Session, ctx: &egui::Context) -> Draft {
        let params = &session.project.params;
        let now = ErcOptions::from_params(params);
        let scope = coppercraft_model::param(params, "NetIdentifierScope").unwrap_or(SCOPES[0]).to_string();
        let naming = NAMING.map(|n| naming_option(params, n.0));
        let copy = session.clone();
        Draft {
            tab: Tab::Errors,
            start: now.clone(),
            now,
            start_scope: scope.clone(),
            scope,
            start_font: session.project.font.clone(),
            font: session.project.font.clone(),
            start_naming: naming,
            naming,
            search: String::new(),
            filter: Filter::All,
            open: ["Nets", "Components"].into(),
            cell: (slot(PinType::Input), UNCONNECTED),
            counts: None,
            job: Some(Job::start("Counting violations", ctx, move |_| count(copy))),
            project: session.project_replacement(),
        }
    }

    /// Whether it is still counting what the project has.
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }

    fn show(&mut self, what: &Show) {
        // The square decides, unless a level is set for the kind itself.
        match what.types.filter(|_| self.now.level_of(&what.kind).is_none()) {
            Some(cell) => (self.tab, self.cell) = (Tab::Matrix, cell),
            None => {
                (self.tab, self.filter) = (Tab::Errors, Filter::All);
                self.search = kind(&what.kind).map_or(String::new(), |k| k.name.to_string());
            }
        }
    }

    fn changed(&self, k: &Check) -> bool {
        self.now.level_of(k.id) != k.level
    }

    fn found(&self, id: &str) -> usize {
        let by_matrix = self.now.level_of(id).is_none();
        let allowed = |pair: &Option<(usize, usize)>| by_matrix && pair.is_some_and(|(a, b)| ![a, b].contains(&UNCONNECTED) && self.now.matrix[a][b] == Level::NoReport);
        self.counts.iter().filter_map(|c| c.kinds.get(id)).flatten().filter(|(pair, _)| !allowed(pair)).map(|(_, n)| n).sum()
    }

    /// The checks the search and the chosen chip leave.
    fn listed(&self, filter: Filter) -> impl Iterator<Item = &'static Check> {
        let words = self.search.trim().to_lowercase();
        KINDS.iter().filter(move |k| match filter {
            Filter::All => true,
            Filter::Found => self.found(k.id) > 0,
            Filter::Changed => self.changed(k),
        } && [k.name, k.plain, k.id].iter().any(|t| t.to_lowercase().contains(&words)))
    }

    /// The level a check is given; its own level is stored as nothing.
    fn set(&mut self, k: &Check, level: Option<Level>) {
        match level.filter(|_| level != k.level) {
            Some(l) => drop(self.now.levels.insert(k.id.into(), l)),
            None => drop(self.now.levels.remove(k.id)),
        }
    }

    /// What is not at its default, for the footer.
    fn summary(&self) -> String {
        let checks = KINDS.iter().filter(|k| self.changed(k)).count();
        let default = ErcOptions::default().matrix;
        let squares = (0..SLOTS).flat_map(|a| (a..SLOTS).map(move |b| (a, b))).filter(|&(a, b)| self.now.matrix[a][b] != default[a][b]).count();
        match (checks, squares) {
            (0, 0) => "Everything is at its default.".into(),
            (n, 0) => format!("{} changed from the defaults.", some(n, "check")),
            (0, n) => format!("{} of the matrix changed from the defaults.", some(n, "square")),
            (n, m) => format!("{} and {} of the matrix changed from the defaults.", some(n, "check"), some(m, "square")),
        }
    }

    /// The commands that make the project's options these, from what they were on opening.
    fn commands(&self) -> Vec<(&'static str, Value)> {
        let kinds: BTreeSet<&String> = self.start.levels.keys().chain(self.now.levels.keys()).collect();
        let levels: Map<String, Value> = kinds.into_iter().filter(|k| self.start.levels.get(*k) != self.now.levels.get(*k)).map(|k| (k.clone(), json!(self.now.levels.get(k).map_or("Default", |l| l.name())))).collect();
        let matrix: Vec<Value> = (0..SLOTS).flat_map(|a| (a..SLOTS).map(move |b| (a, b))).filter(|&(a, b)| self.start.matrix[a][b] != self.now.matrix[a][b]).map(|(a, b)| json!({"a": SLOT_NAMES[a], "b": SLOT_NAMES[b], "level": self.now.matrix[a][b].name()})).collect();
        let mut out = vec![];
        if !levels.is_empty() || !matrix.is_empty() {
            out.push(("sch.erc.set_options", json!({"levels": levels, "matrix": matrix})));
        }
        if self.scope != self.start_scope {
            out.push(("sch.set_net_scope", json!({"scope": self.scope})));
        }
        if self.font != self.start_font {
            out.push(("project.font", Value::Object(font_pick::params(&self.font, ""))));
        }
        let naming: Map<String, Value> = (0..NAMING.len()).filter(|&i| self.naming[i] != self.start_naming[i]).map(|i| (NAMING[i].1.into(), json!(self.naming[i]))).collect();
        if !naming.is_empty() {
            out.push(("sch.set_net_naming", Value::Object(naming)));
        }
        out
    }
}

/// Text that can be cut off, on one line.
fn line(ui: &Ui, at: Pos2, align: Align2, text: &str, font: FontId, colour: Color32) -> Rect {
    ui.painter().text(at, align, text, font, colour)
}

/// The names of the tabs over a rule, the chosen one underlined.
fn tabs(ui: &mut Ui, tab: &mut Tab) {
    let t = solidcraft_theme::Tokens::get();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (v, name) in [(Tab::Errors, "Error Reporting"), (Tab::Matrix, "Connection Matrix"), (Tab::Options, "Options")] {
            let on = *tab == v;
            let galley = ui.painter().layout_no_wrap(name.into(), FontId::proportional(13.5), if on { t.text } else { t.text_dim });
            let (rect, r) = ui.allocate_exact_size(galley.size() + vec2(24.0, 14.0), Sense::click());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
            let ink = if r.hovered() { t.text } else { t.text_dim };
            ui.painter().galley(rect.min + vec2(12.0, 4.0), galley, ink);
            if on {
                ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(2.0, t.accent));
            }
            if r.clicked() {
                *tab = v;
            }
        }
    });
    let y = ui.cursor().top() - ui.spacing().item_spacing.y;
    ui.painter().hline(ui.max_rect().expand(16.0).x_range(), y, Stroke::new(1.0, t.dialog_rule));
    ui.add_space(4.0);
}

/// The row of a group: a triangle, its name and how many are in it. True when pressed.
fn group_row(ui: &mut Ui, title: &str, count: usize, open: bool) -> bool {
    let t = solidcraft_theme::Tokens::get();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 31.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, true, open, title));
    let p = ui.painter();
    p.rect_filled(rect, 0.0, t.panel_header);
    p.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, t.dialog_rule));
    let c = pos2(rect.left() + 17.0, rect.center().y);
    let corners = if open { [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)] } else { [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)] };
    p.add(egui::Shape::convex_polygon(corners.map(|d| c + d).to_vec(), t.text_dim, Stroke::NONE));
    let name = line(ui, pos2(rect.left() + 30.0, c.y), Align2::LEFT_CENTER, title, FontId::proportional(14.0), t.text);
    line(ui, pos2(name.right() + 9.0, c.y), Align2::LEFT_CENTER, &count.to_string(), FontId::proportional(13.0), t.text_dim);
    r.clicked()
}

/// The drop-down of one check's level. The new level when one is picked.
fn level_pick(ui: &mut Ui, rect: Rect, k: &Check, now: Option<Level>) -> Option<Option<Level>> {
    let mut picked = None;
    // Room for the square, which is painted over the text's left end.
    let text = |l: Option<Level>| format!("          {}", level_name(l));
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("erc_level", k.id)).max_rect(rect));
    let t = solidcraft_theme::Tokens::get();
    ui.visuals_mut().widgets.inactive.weak_bg_fill = t.field;
    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, t.control_border);
    ui.spacing_mut().interact_size.y = rect.height();
    let shown = egui::ComboBox::from_id_salt("level").width(rect.width()).selected_text(text(now)).show_ui(&mut ui, |ui| {
        for choice in k.level.is_none().then_some(None).into_iter().chain(LEVELS.map(Some)) {
            let r = ui.selectable_label(now == choice, text(choice));
            level_square(ui.painter(), pos2(r.rect.left() + 12.0, r.rect.center().y), choice);
            if r.clicked() && now != choice {
                picked = Some(choice);
            }
        }
    });
    let r = shown.response.on_hover_text(match k.level {
        None => "Default: the level the connection matrix gives the two types".into(),
        l => format!("Default: {}", level_name(l)),
    });
    level_square(ui.painter(), pos2(r.rect.left() + 16.0, r.rect.center().y), now);
    picked
}

fn error_reporting(ui: &mut Ui, d: &mut Draft) {
    let t = solidcraft_theme::Tokens::get();
    ui.horizontal(|ui| {
        // As high as the chips beside it.
        ui.set_min_height(34.0);
        let hint = format!("Search {} checks", KINDS.len());
        let r = field(ui, &mut d.search, 242.0);
        take_enter(ui, &r);
        if d.search.is_empty() && !r.has_focus() {
            line(ui, r.rect.left_center() + vec2(9.0, 0.0), Align2::LEFT_CENTER, &hint, FontId::proportional(13.0), t.text_dim);
        }
        for (filter, name) in [(Filter::All, "All"), (Filter::Found, "Found now"), (Filter::Changed, "Changed")] {
            let n = d.listed(filter).count();
            if chip(ui, name, n, d.filter == filter, None).clicked() {
                d.filter = filter;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if button(ui, "Set To Installation Defaults").on_hover_text("Every check back to the level it comes with; the matrix has a button of its own").clicked() {
                // Not those of checks only Altium has: they are not listed here.
                d.now.levels.retain(|k, _| kind(k).is_none());
            }
        });
    });
    let height = (ui.clip_rect().bottom() - ui.cursor().top() - 2.0).max(120.0);
    egui::Frame::NONE.stroke(Stroke::new(1.0, t.control_border)).corner_radius(6).inner_margin(1).show(ui, |ui| {
        ui.set_height(height - 4.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 31.0), Sense::hover());
        let (mode, dim) = (head.right() - 183.0, FontId::proportional(13.0));
        line(ui, head.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, "Violation Type", dim.clone(), t.text_dim);
        line(ui, pos2(mode - 12.0, head.center().y), Align2::RIGHT_CENTER, if d.busy() { "Counting..." } else { "This project" }, dim.clone(), t.text_dim);
        line(ui, pos2(mode, head.center().y), Align2::LEFT_CENTER, "Report Mode", dim.clone(), t.text_dim);
        egui::ScrollArea::vertical().id_salt("erc_checks").auto_shrink([false, false]).show(ui, |ui| {
            // A search or a chip shows what it leaves, whatever is folded away.
            let all = d.filter == Filter::All && d.search.trim().is_empty();
            let listed: Vec<&Check> = d.listed(d.filter).collect();
            if listed.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| ui.label(egui::RichText::new("No checks match.").color(t.text_dim)));
            }
            for (group, title) in GROUPS {
                let checks: Vec<&&Check> = listed.iter().filter(|k| k.group == group).collect();
                if checks.is_empty() {
                    continue;
                }
                let open = !all || d.open.contains(group);
                if group_row(ui, title, checks.len(), open) && all && !d.open.remove(group) {
                    d.open.insert(group);
                }
                for k in checks.into_iter().filter(|_| open) {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 43.0), Sense::hover());
                    if !ui.is_rect_visible(row) {
                        continue;
                    }
                    ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, t.dialog_rule));
                    let at = row.min + vec2(30.0, 14.0);
                    let name = line(ui, at, Align2::LEFT_CENTER, k.name, FontId::proportional(13.5), t.text);
                    if d.changed(k) {
                        line(ui, pos2(name.right() + 8.0, at.y), Align2::LEFT_CENTER, "changed", FontId::proportional(13.0), t.accent);
                    }
                    line(ui, at + vec2(0.0, 15.0), Align2::LEFT_CENTER, &format!("{}.", k.plain), FontId::proportional(12.0), t.text_dim);
                    if let n @ 1.. = d.found(k.id) {
                        line(ui, pos2(mode - 12.0, row.center().y), Align2::RIGHT_CENTER, &format!("{n} found"), dim.clone(), t.text_dim);
                    }
                    let pick = Rect::from_min_size(pos2(mode, row.top() + 6.5), vec2(170.0, 30.0));
                    if let Some(level) = level_pick(ui, pick, k, d.now.level_of(k.id)) {
                        d.set(k, level);
                    }
                }
            }
        });
    });
}

fn matrix(ui: &mut Ui, d: &mut Draft) {
    const PITCH: f32 = 21.0;
    let t = solidcraft_theme::Tokens::get();
    let slots = shown_slots();
    let grid = PITCH * SLOTS as f32;
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), 112.0 + grid), Sense::hover());
    let corner = area.min + vec2(172.0, 112.0);
    let font = FontId::proportional(12.0);
    let ink = |chosen: bool| if chosen { t.text } else { t.text_dim };
    for (i, &a) in slots.iter().enumerate() {
        let middle = PITCH * i as f32 + PITCH / 2.0 - 1.0;
        line(ui, corner + vec2(-11.0, middle), Align2::RIGHT_CENTER, SLOT_NAMES[a], font.clone(), ink(d.cell.0 == a));
        // The column's name leans to the right, its middle line starting over the square.
        let galley = ui.painter().layout_no_wrap(SLOT_NAMES[a].into(), font.clone(), ink(d.cell.1 == a));
        let (lean, half) = (-50f32.to_radians(), galley.size().y / 2.0);
        let start = corner + vec2(middle, -9.0) + half * vec2(lean.sin(), -lean.cos());
        ui.painter().add(egui::epaint::TextShape::new(start, galley, t.text_dim).with_angle(lean));
        for (j, &b) in slots.iter().enumerate() {
            let square = Rect::from_min_size(corner + vec2(PITCH * j as f32, PITCH * i as f32), vec2(PITCH - 2.0, PITCH - 2.0));
            let level = d.now.matrix[a][b];
            let r = ui.interact(square, ui.scope_id().with(("erc_cell", a, b)), Sense::click());
            let fill = if level == Level::NoReport { t.control_border.gamma_multiply(0.7) } else { level_colour(level) };
            ui.painter().rect_filled(square, 3.0, fill);
            if d.cell == (a, b) {
                ui.painter().rect_stroke(square.expand(1.0), 4.0, Stroke::new(2.0, t.text), egui::StrokeKind::Middle);
            } else if r.hovered() {
                ui.painter().rect_stroke(square, 3.0, Stroke::new(1.0, t.text), egui::StrokeKind::Middle);
            }
            if r.clicked() {
                let next = LEVELS[(LEVELS.iter().position(|l| *l == level).unwrap_or(0) + 1) % LEVELS.len()];
                d.cell = (a, b);
                d.now.set_slots(a, b, next);
            }
            r.on_hover_text(format!("{} and {}: {}", SLOT_NAMES[a], SLOT_NAMES[b], level_name(Some(level))));
        }
    }
    let side = Rect::from_min_max(pos2(area.right() - 266.0, area.top() + 26.0), area.max);
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("erc_cell_side").max_rect(side).layout(egui::Layout::top_down(egui::Align::Min)));
    let ui = &mut ui;
    let (a, b) = d.cell;
    ui.add(egui::Label::new(egui::RichText::new(format!("{} and {}", SLOT_NAMES[a], SLOT_NAMES[b])).size(14.5).strong().color(t.text)).wrap());
    let found = match &d.counts {
        None => "Counting...".to_string(),
        Some(c) => match c.pairs.get(&(a.min(b), a.max(b))) {
            None => "None found in this project.".into(),
            Some(n) => format!("{n} found in this project."),
        },
    };
    let dim = |text: String| egui::Label::new(egui::RichText::new(text).size(13.0).color(t.text_dim)).wrap();
    ui.add(dim(format!("{}\n{found}", pair_in_words(a, b))));
    ui.add_space(4.0);
    for level in LEVELS {
        let on = d.now.matrix[a][b] == level;
        let (rect, r) = ui.allocate_exact_size(vec2(side.width(), 34.0), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, level_name(Some(level))));
        let edge = if on || r.hovered() { t.accent } else { t.control_border };
        ui.painter().rect(rect, 6.0, if on { t.accent_soft } else { Color32::TRANSPARENT }, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        level_square(ui.painter(), rect.left_center() + vec2(19.0, 0.0), Some(level));
        line(ui, rect.left_center() + vec2(35.0, 0.0), Align2::LEFT_CENTER, level_name(Some(level)), FontId::proportional(13.5), t.text);
        if r.clicked() {
            d.now.set_slots(a, b, level);
        }
    }
    ui.add_space(4.0);
    ui.add(dim("Click a square to go to the next level. The two halves of the matrix always match.".into()));
    if let Some((k, l)) = kind(fed_by(a, b)).and_then(|k| Some((k, d.now.levels.get(k.id)?))) {
        ui.add(dim(format!("{} is set to {} in Error Reporting, which wins over the matrix.", k.name, level_name(Some(*l)))));
    }
}

fn options(ui: &mut Ui, session: &Session, d: &mut Draft) {
    let p = &session.project;
    egui::Grid::new("vw_options").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
        let mut row = |k: &str, v: String| {
            ui.label(k);
            ui.label(v);
            ui.end_row();
        };
        row("Name", p.name.clone());
        row("File", session.path.as_ref().map_or("not saved yet".into(), |f| f.display().to_string()));
        row("Schematic sheets", p.sheets.len().to_string());
        row("Boards", p.boards.len().to_string());
        row("Variants", p.variants.len().to_string());
        row("Output folder", session.path.as_ref().map_or("-".into(), |f| prefs::output_dir(f).display().to_string()));
        row("Unsaved changes", if session.dirty { "yes" } else { "no" }.into());
    });
    ui.horizontal(|ui| {
        ui.label("Net Identifier Scope");
        egui::ComboBox::from_id_salt("net_scope").selected_text(&d.scope).show_ui(ui, |ui| {
            for o in SCOPES {
                ui.selectable_value(&mut d.scope, o.to_string(), o);
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label("Project Font");
        ui.vertical(|ui| {
            if let Some(f) = font_pick::picker_as(ui, "project_options_font", "", &d.font, "Default") {
                d.font = f;
            }
        });
    });
    for ((.., text, help), on) in NAMING.iter().zip(&mut d.naming) {
        ui.checkbox(on, *text).on_hover_text(*help);
    }
    ui.label(egui::RichText::new("Parameters, variants and outputs are edited in Properties, Project > Variants and Output Jobs.").small());
}

impl Shell {
    /// Open Project Options, on one check when `what` names it.
    pub(super) fn project_options_open(&mut self, what: Option<Show>) {
        let ctx = self.jobs.ctx().clone();
        let draft = self.project_options.get_or_insert_with(|| Draft::new(&self.session, &ctx));
        if let Some(what) = what {
            draft.show(&what);
        }
    }

    pub(super) fn project_options_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.project_options.take().filter(|d| d.project == self.session.project_replacement()) else { return };
        if let Some(counts) = d.job.as_mut().and_then(Job::poll_done) {
            (d.counts, d.job) = (Some(counts.unwrap_or_default()), None);
        }
        let session = &self.session;
        let file = session.path.as_ref().and_then(|p| p.file_name()).map_or_else(|| session.project.name.clone(), |n| n.to_string_lossy().into_owned());
        let (mut ok, mut cancel) = (false, false);
        let shown = Popup { id: "project_options", title: "Project Options", subtitle: &file, size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                tabs(ui, &mut d.tab);
                match d.tab {
                    Tab::Errors => error_reporting(ui, &mut d),
                    Tab::Matrix => matrix(ui, &mut d),
                    Tab::Options => options(ui, session, &mut d),
                }
            }
            Part::Buttons => {
                ok = main_button(ui, "OK", true).clicked();
                cancel = button(ui, "Cancel").clicked();
                if d.tab == Tab::Matrix && button(ui, "Set To Installation Defaults").on_hover_text("Every square back to the level it comes with").clicked() {
                    d.now.matrix = ErcOptions::default().matrix;
                }
            }
            Part::Status => drop(ui.add(egui::Label::new(d.summary()).truncate())),
        });
        if ok || shown.enter {
            for (command, params) in d.commands() {
                self.engine(command, params);
            }
        } else if !cancel && !shown.close {
            self.project_options = Some(d);
        }
    }
}

#[cfg(test)]
mod tests;
