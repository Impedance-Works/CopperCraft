//! The Make Part window: four steps at the left, the symbol and footprint they give at the right.

use super::pins::Pins;
use super::{Wizard, choice, choices, draw_footprint, draw_symbol, fields_of};
use crate::shell::Shell;
use crate::shell::dialog::{Part, Popup, Size, button, main_button};
use crate::shell::prop_rows::{dropdown_in, entry};
use coppercraft_engine::Session;
use coppercraft_model::{pcb, sch};
use coppercraft_parts::{generate, ipc, make};
use egui::{Align, Color32, FontId, Id, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

pub(super) const ID: &str = "make_part";
const TABS: f32 = 40.0;
const PREVIEW: f32 = 330.0;
const LABEL: f32 = 150.0;
const BOX: f32 = 30.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Step {
    #[default]
    Part,
    Pins,
    Footprint,
    Check,
}

const STEPS: [(Step, &str); 4] = [(Step::Part, "Part"), (Step::Pins, "Pins"), (Step::Footprint, "Footprint"), (Step::Check, "Check")];

/// Something to put right or to look at before the part is made.
pub(super) struct Issue {
    pub step: Step,
    /// The part cannot be made until it is put right.
    pub stops: bool,
    pub text: String,
    /// The rest of the sentence, said more quietly.
    rest: &'static str,
}

/// What the form gives, kept until the form changes.
pub(super) struct Built {
    of: (Value, Vec<String>),
    symbol: sch::Symbol,
    footprint: Result<pcb::Footprint, String>,
    pub issues: Vec<Issue>,
    /// What the line under the pin table says of the pads.
    fits: Result<String, String>,
}

impl Built {
    fn new(s: &Session, w: &Wizard, of: (Value, Vec<String>)) -> Built {
        let mut issues = vec![];
        let mut stop = |step, text: String| issues.push(Issue { step, stops: true, text, rest: "" });
        let mut probe = of.0.clone();
        if w.mpn.trim().is_empty() {
            // The rest can be judged without the number.
            probe["mpn"] = json!("PART");
            stop(Step::Part, "Type the part number".into());
        }
        let pins = w.pins.specs();
        let unfinished = if pins.is_empty() { Some("Paste or add the pins".to_string()) } else { w.pins.unfinished() };
        let footprint = footprint_of(&probe["footprint"]);
        if let Some(why) = &unfinished {
            stop(Step::Pins, why.clone());
        }
        if let Err(why) = &footprint {
            stop(Step::Footprint, why.clone());
        }
        let mut fits = Ok(String::new());
        let symbol = match coppercraft_engine::commands::library::build_part(s, &probe) {
            Ok((part, _)) => {
                fits = Ok(format!("The pin numbers match the {} pads of {}.", part.symbol.pins.len(), w.package()));
                part.symbol
            }
            Err(e) => {
                if unfinished.is_none() && footprint.is_ok() {
                    fits = Err(e.to_string());
                    stop(Step::Pins, e.to_string());
                }
                make::symbol_from_pins(&pins)
            }
        };
        if let Some(why) = unfinished.filter(|_| !pins.is_empty()) {
            fits = Err(why);
        }
        if !of.1.is_empty() {
            issues.push(Issue { step: Step::Pins, stops: false, text: format!("Check the type of {}", named(&of.1)), rest: " against the datasheet." });
        }
        Built { of, symbol, footprint, issues, fits }
    }

    fn of_step(&self, step: Step) -> impl Iterator<Item = &Issue> {
        self.issues.iter().filter(move |i| i.step == step)
    }

    fn ready(&self) -> bool {
        !self.issues.iter().any(|i| i.stops)
    }

    /// The side of the symbol a pin was drawn on.
    fn side(&self, number: &str) -> Option<&'static str> {
        self.symbol.pins.iter().find(|p| p.number == number).map(|p| match p.angle as i32 {
            0 => "Right",
            180 => "Left",
            90 => "Top",
            _ => "Bottom",
        })
    }
}

/// "pin 4", or "pins 4, 8 and 12 more".
fn named(pins: &[String]) -> String {
    const SHOWN: usize = 6;
    match pins {
        [one] => format!("pin {one}"),
        few if few.len() <= SHOWN + 1 => format!("pins {}", few.join(", ")),
        many => format!("pins {} and {} more", many[..SHOWN].join(", "), many.len() - SHOWN),
    }
}

/// The footprint alone, for the picture while the pins do not fit it yet.
fn footprint_of(v: &Value) -> Result<pcb::Footprint, String> {
    match v["ipc"].as_str() {
        Some(kind) => ipc::generate_at(kind, &v["dims"], ipc::Density::parse(v["density"].as_str().unwrap_or_default())?).map(|f| f.0),
        None => generate::footprint_for(v["generator"].as_str().unwrap_or_default(), v),
    }
}

/// What was asked for this frame.
#[derive(Default)]
struct Asked {
    go: Option<Step>,
    look: bool,
    cancel: bool,
    create: bool,
    /// Enter was for the pin table.
    moved: bool,
}

impl Shell {
    pub(in crate::shell) fn part_wizard(&mut self, ctx: &egui::Context) {
        if !self.wiz.open {
            return;
        }
        self.wizard_look_poll();
        self.wiz.count_pins();
        let of = (self.wiz.params(), self.wiz.pins.guessed());
        let built = match self.wiz.built.take() {
            Some(b) if b.of == of => b,
            _ => Built::new(&self.session, &self.wiz, of),
        };
        let at = STEPS.iter().position(|s| s.0 == self.wiz.step).unwrap_or(0);
        let (before, after) = (at.checked_sub(1).map(|i| STEPS[i]), STEPS.get(at + 1).copied());
        let main = after.map_or_else(|| "Create Part".to_string(), |s| format!("Next: {}", s.1));
        let can = after.is_some() || built.ready();
        let pinned = if self.wiz.step == Step::Check { self.wizard_libraries() } else { vec![] };
        let w = &mut self.wiz;
        let subtitle = match (w.mpn.trim(), w.description.trim()) {
            ("", "") => "A part that is not in the library".to_string(),
            (one, "") | ("", one) => one.to_string(),
            (mpn, what) => format!("{mpn}, {what}"),
        };
        let mut asked = Asked::default();
        let shown = Popup { id: ID, title: "Make Part", subtitle: &subtitle, size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => w.body(ui, &built, &pinned, &mut asked),
            Part::Buttons => {
                if main_button(ui, &main, can).clicked() {
                    (asked.go, asked.create) = (after.map(|s| s.0), after.is_none());
                }
                if let Some((step, _)) = before
                    && button(ui, "Back").clicked()
                {
                    asked.go = Some(step);
                }
                asked.cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => w.status_line(ui, &built),
        });
        w.built = Some(built);
        if shown.enter && can && !asked.moved && asked.go.is_none() {
            (asked.go, asked.create) = (after.map(|s| s.0), after.is_none());
        }
        if let Some(step) = asked.go {
            (w.step, w.status) = (step, None);
        }
        if asked.cancel || shown.close {
            w.open = false;
            return;
        }
        if asked.look {
            self.wizard_look_start(ctx);
        }
        if asked.create {
            self.wizard_create();
        }
    }

    /// The git libraries a part can go into, and whether each is a folder of files.
    fn wizard_libraries(&mut self) -> Vec<(String, bool)> {
        let pinned: Vec<(String, bool)> = self.session.project.libraries.iter().filter(|l| !l.url.is_empty()).map(|l| (l.name.clone(), coppercraft_engine::commands::libs::is_folder(&l.path))).collect();
        if !self.wiz.library.is_empty() && !pinned.iter().any(|(n, _)| *n == self.wiz.library) {
            self.wiz.library.clear();
        }
        pinned
    }
}

impl Wizard {
    fn body(&mut self, ui: &mut Ui, built: &Built, pinned: &[(String, bool)], asked: &mut Asked) {
        let all = ui.available_rect_before_wrap();
        self.tabs(ui, Rect::from_min_size(all.min, vec2(all.width(), TABS)), built, asked);
        let below = Rect::from_min_max(pos2(all.left(), all.top() + TABS + 12.0), all.max);
        let split = below.right() - PREVIEW.min(below.width() / 2.0);
        let mut left = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(below.min, pos2(split - 18.0, below.bottom()))).id_salt("step"));
        let height = below.height();
        if self.step == Step::Pins {
            asked.moved = self.pins.show(&mut left, height, |n| built.side(n), built.fits.as_deref().map_err(String::as_str));
        } else {
            egui::ScrollArea::vertical().id_salt(("make_part_step", self.step as u8)).max_height(height).auto_shrink([false, false]).show(&mut left, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                match self.step {
                    Step::Part => self.part_step(ui, asked),
                    Step::Footprint => self.footprint_step(ui),
                    _ => self.check_step(ui, built, pinned, asked),
                }
            });
        }
        let mut right = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(split, below.top()), below.max)).id_salt("preview"));
        self.previews(&mut right, built);
        ui.advance_cursor_after_rect(all);
    }

    fn tabs(&self, ui: &mut Ui, rect: Rect, built: &Built, asked: &mut Asked) {
        let t = Tokens::get();
        let wide = (rect.width() - 18.0) / 4.0;
        let now = self.step as usize;
        for (i, (step, name)) in STEPS.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.left() + i as f32 * (wide + 6.0), rect.top()), vec2(wide, TABS));
            let hit = ui.interact(r, Id::unique(("make_part_tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            hit.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == now, name));
            let on = i == now;
            let done = i < now && built.of_step(step).next().is_none();
            let edge = if on || hit.hovered() || hit.has_focus() { t.accent } else { t.dialog_rule };
            ui.painter().rect(r, 7.0, if on { t.accent_soft } else { Color32::TRANSPARENT }, Stroke::new(1.0, edge), StrokeKind::Inside);
            let (fill, ink) = if done { (t.form_success_fill, t.form_success) } else { (t.panel_header, t.text) };
            let badge = pos2(r.left() + 22.0, r.center().y);
            ui.painter().circle_filled(badge, 10.0, fill);
            ui.painter().text(badge, egui::Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(12.0), ink);
            ui.painter().text(pos2(r.left() + 42.0, r.center().y), egui::Align2::LEFT_CENTER, name, FontId::proportional(14.0), t.text);
            let note = match step {
                Step::Part => if done { "Done".into() } else { String::new() },
                Step::Pins => match self.pins.specs().len() {
                    0 => String::new(),
                    1 => "1 pin".into(),
                    n => format!("{n} pins"),
                },
                Step::Footprint => self.package(),
                Step::Check => if built.issues.is_empty() { "Ready".into() } else { format!("{} to check", built.issues.len()) },
            };
            ui.painter().text(pos2(r.right() - 12.0, r.center().y), egui::Align2::RIGHT_CENTER, note, FontId::proportional(12.0), if on { t.text } else { t.text_dim });
            if hit.clicked() {
                asked.go = Some(step);
            }
        }
    }

    fn part_step(&mut self, ui: &mut Ui, asked: &mut Asked) {
        heading(ui, "Part", "What it is, from the datasheet's first page");
        row(ui, "Part number (MPN)", "", |ui| {
            let wide = ui.available_width() - 96.0;
            entry(ui, vec2(wide, BOX), &mut self.mpn, "USB2514B-I/M2", false);
            if self.look.is_some() {
                ui.spinner();
            } else if ui.add_enabled_ui(!self.mpn.trim().is_empty(), |ui| button(ui, "Look Up")).inner.on_hover_text("Find this MPN at the JLC/LCSC catalogue and fill the manufacturer, description, datasheet, LCSC number and footprint kind from it. Only the MPN is sent.").clicked() {
                asked.look = true;
            }
        });
        if let Some(n) = &self.look_note {
            quiet(ui, n);
        }
        for (label, text) in [("Manufacturer", &mut self.manufacturer), ("Description", &mut self.description), ("Value", &mut self.value), ("Designator prefix", &mut self.prefix), ("Datasheet URL", &mut self.datasheet)] {
            row(ui, label, "", |ui| drop(entry(ui, vec2(ui.available_width(), BOX), text, "", false)));
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Parameters (Name = value, one per line)").size(13.0).color(Tokens::get().text_dim));
        ui.add(egui::TextEdit::multiline(&mut self.params).desired_rows(5).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
    }

    fn footprint_step(&mut self, ui: &mut Ui) {
        heading(ui, "Footprint", "From the datasheet's package drawing");
        let before = self.generator;
        let label = |i: usize| if choice(i).2 { format!("IPC {}", choice(i).0) } else { format!("Quick {}", choice(i).0) };
        row(ui, "Kind", "", |ui| {
            dropdown_in(ui, vec2(200.0, BOX), &label(self.generator), |ui| {
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for i in 0..choices() {
                        if i == ipc::KINDS.len() {
                            ui.separator();
                        }
                        ui.selectable_value(&mut self.generator, i, label(i)).on_hover_text(choice(i).1);
                    }
                });
            });
        });
        if before != self.generator {
            self.reset_vals();
        }
        quiet(ui, if self.is_ipc() { "In mm. Ranges as min, max (0.3, 0.5). IPC-7351B, density A most, B nominal, C least." } else { choice(self.generator).1 });
        if !self.is_ipc() && matches!(self.generator_name(), "qfn" | "dfn") {
            quiet(ui, "Exposed pad dimensions in mm. Enter a nominal size or a min, max range.");
        }
        let ipc = self.is_ipc();
        for (k, label, _) in fields_of(self.generator) {
            let tip = if ipc && !matches!(k, "ep_w" | "ep_h") { ipc::describe(k) } else { "" };
            let mut typed = false;
            let text = self.vals.entry(k.into()).or_default();
            row(ui, &label, tip, |ui| typed = entry(ui, vec2(200.0, BOX), text, "", false).changed());
            if typed && k == "pins" {
                self.pins_auto = false;
            }
        }
    }

    fn check_step(&mut self, ui: &mut Ui, built: &Built, pinned: &[(String, bool)], asked: &mut Asked) {
        let t = Tokens::get();
        heading(ui, "Check", if built.issues.is_empty() { "Nothing left to put right" } else { "Before the part is made" });
        if built.issues.is_empty() {
            ui.label(RichText::new(format!("{}: {} pins, {}", self.mpn.trim(), built.symbol.pins.len(), self.package())).color(t.form_success));
        }
        for i in &built.issues {
            egui::Frame::NONE.fill(if i.stops { t.error } else { t.warning }.gamma_multiply(0.15)).corner_radius(6).inner_margin(10).show(ui, |ui| {
                ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, "Show").clicked() {
                        asked.go = Some(i.step);
                    }
                    if !i.stops && button(ui, "Types Are Right").on_hover_text("The types in the pin table match the datasheet").clicked() {
                        self.pins.accept_guesses();
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(format!("{}{}", i.text, if i.stops { "" } else { i.rest })).wrap()));
                }));
            });
        }
        ui.add_space(8.0);
        heading(ui, "Save to", "");
        row(ui, "Library", "", |ui| {
            let now = if self.library.is_empty() { "Project library".to_string() } else { self.library.clone() };
            dropdown_in(ui, vec2(240.0, BOX), &now, |ui| {
                ui.selectable_value(&mut self.library, String::new(), "Project library").on_hover_text("<project>.cclib beside the project file");
                for (n, _) in pinned {
                    ui.selectable_value(&mut self.library, n.clone(), n).on_hover_text("A pinned git library: the part goes into its checkout, for every project that pins it");
                }
            });
        });
        if pinned.iter().any(|(n, folder)| *n == self.library && *folder) {
            row(ui, "File", "", |ui| drop(entry(ui, vec2(240.0, BOX), &mut self.file, "parts.cclib", false)));
        }
        if !self.library.is_empty() {
            ui.checkbox(&mut self.share, "Commit and push").on_hover_text("library.commit after Create: commit the library's change, push it and move this project's pin");
        }
    }

    fn previews(&self, ui: &mut Ui, built: &Built) {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        heading(ui, "Symbol", "");
        let prefix = if self.prefix.trim().is_empty() { "U" } else { self.prefix.trim() };
        draw_symbol(ui, &built.symbol, &format!("{prefix}?"), vec2(ui.available_width(), 250.0));
        heading(ui, "Footprint", &self.package());
        let size = vec2(ui.available_width(), 184.0);
        match &built.footprint {
            Ok(fp) => draw_footprint(ui, fp, size),
            Err(_) => draw_footprint(ui, &pcb::Footprint::default(), size),
        }
    }

    fn status_line(&self, ui: &mut Ui, built: &Built) {
        let t = Tokens::get();
        let mut job = egui::text::LayoutJob::default();
        let mut say = |text: &str, colour| job.append(text, 0.0, egui::TextFormat::simple(FontId::proportional(13.0), colour));
        let first = built.issues.iter().find(|i| i.step == self.step || self.step == Step::Check);
        match (&self.status, first) {
            (Some(why), _) => say(why, t.error),
            (None, Some(i)) => {
                say(&i.text, t.warning);
                say(i.rest, t.text_dim);
            }
            (None, None) if self.step == Step::Check => say("Ready to make.", t.text_dim),
            _ => return,
        }
        ui.add(egui::Label::new(job).truncate());
    }

    /// The package in short, such as SOIC-8 or 0603.
    pub(super) fn package(&self) -> String {
        let val = |k| self.vals.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
        let kind = self.generator_name().replace('_', " ").to_uppercase();
        match (val("pins"), val("size")) {
            (Some(n), _) => format!("{kind}-{n}"),
            (_, Some(size)) => size.to_string(),
            _ => kind,
        }
    }

    /// The footprint's pin count follows the pin table until it is typed.
    pub(super) fn count_pins(&mut self) {
        if self.pins_auto && self.generator_name() != "usbc" && fields_of(self.generator).iter().any(|f| f.0 == "pins") {
            let n = self.pins.count();
            if n > 0 {
                self.vals.insert("pins".into(), n.to_string());
            }
        }
    }

    /// Whether what is pasted now is for the pin table.
    pub(in crate::shell) fn takes_paste(&self, ctx: &egui::Context) -> bool {
        self.open && self.step == Step::Pins && Pins::takes_paste(&self.pins, ctx)
    }
}

/// A small heading with a quiet line after it.
pub(super) fn heading(ui: &mut Ui, text: &str, after: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).size(14.0).strong());
        ui.add(egui::Label::new(RichText::new(after).size(12.0).color(Tokens::get().text_dim)).truncate());
    });
}

fn quiet(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(Tokens::get().text_dim)).wrap());
}

/// A label and, beside it, its control.
fn row(ui: &mut Ui, label: &str, tip: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (rect, r) = ui.allocate_exact_size(vec2(LABEL, BOX), Sense::hover());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), Tokens::get().text_dim);
        if !tip.is_empty() {
            r.on_hover_text(tip);
        }
        add(ui);
    });
}
