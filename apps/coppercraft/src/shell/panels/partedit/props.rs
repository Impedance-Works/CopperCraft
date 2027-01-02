//! Properties for the symbol and footprint editor: what is selected first (its header has the bin
//! that deletes it), then folds for the part, the grid and what is not built yet. With nothing
//! selected the part itself, or the tool in hand, takes the place of the selection.

use super::super::super::prop_rows::{self as rows, Shown};
use super::super::super::fp_choose;
use super::super::super::props::{coming_soon_rows, field_row, group, pair, pick, plural, soon_count, text};
use super::super::super::tool_rows;
use super::super::objects::{shape_choices, shape_name};
use super::*;
use coppercraft_engine::commands::footprint::is_footprint;
use coppercraft_parts::{Part, Trust};
use solidcraft_theme::Tokens;

/// The pin types: what they are called here, and the command's name as a JSON literal.
pub(super) const KINDS: &[(&str, &str)] = &[
    ("Input", "\"in\""), ("Output", "\"out\""), ("I/O", "\"bidir\""), ("Power", "\"power\""), ("Power output", "\"power_out\""), ("Passive", "\"passive\""),
    ("Open collector", "\"open_collector\""), ("Open emitter", "\"open_emitter\""), ("HiZ", "\"hiz\""),
];

/// Where a pin points, by its angle.
const POINTS: [(Option<i64>, &str, &str); 4] = [(Some(180), "\u{2190}", "Points left"), (Some(0), "\u{2192}", "Points right"), (Some(90), "\u{2191}", "Points up"), (Some(270), "\u{2193}", "Points down")];

const PART: usize = 0;
const MORE: usize = 1;
const USED: usize = 2;
const GRID: usize = 3;
const SOON: usize = 4;

/// A pin type's place in [`KINDS`], as its JSON literal.
pub(super) fn kind(t: sch::PinType) -> &'static str {
    let i = match t {
        sch::PinType::Input => 0,
        sch::PinType::Output => 1,
        sch::PinType::Io => 2,
        sch::PinType::Power => 3,
        sch::PinType::PowerOutput => 4,
        sch::PinType::Passive => 5,
        sch::PinType::OpenCollector => 6,
        sch::PinType::OpenEmitter => 7,
        sch::PinType::HiZ => 8,
    };
    KINDS[i].1
}

/// What a pin type is called.
pub(in crate::shell::panels) fn kind_name(t: sch::PinType) -> &'static str {
    KINDS.iter().find(|k| k.1 == kind(t)).map_or("", |k| k.0)
}

/// "IN+, input": what a pin is, under its number.
fn about(pin: &sch::Pin) -> String {
    let kind = kind_name(pin.electrical);
    match pin.name.trim() {
        "" => kind.into(),
        name if matches!(kind, "I/O" | "HiZ") => format!("{name}, {kind}"),
        name => format!("{name}, {}", kind.to_lowercase()),
    }
}

/// Which way pins point. `now` is the angle, or None when they differ.
pub(super) fn points(ui: &mut Ui, now: Option<i64>) -> Option<i64> {
    rows::row(ui, "Points", "Which way the pin points out of the body", |ui| rows::segmented(ui, ui.available_width(), now, &POINTS)).flatten()
}

impl Shell {
    /// Properties while a symbol or footprint is open. False when none is.
    pub(in crate::shell) fn pe_props(&mut self, ui: &mut Ui) -> bool {
        let Some((part, symbol)) = self.pe_active() else { return false };
        if !symbol && self.pn.pe.pad_tool_armed() {
            self.pe_pad_tool_props(ui);
            rows::body(ui, |ui| self.pe_folds(ui, &part, symbol, &[PART, GRID, SOON], "part.footprint"));
            return true;
        }
        rows::body(ui, |ui| self.pe_rows(ui, &part, symbol));
        true
    }

    /// Properties while a pad tool is armed: the settings of the next pad, not the selected pad.
    fn pe_pad_tool_props(&mut self, ui: &mut Ui) {
        let focus = self.lib_take_focus();
        let st = &mut self.pn.pe;
        let through = st.tool == PeTool::ThPad;
        let opts = if through { &mut st.th_pad } else { &mut st.pad };
        let title = if through { "Next Through-Hole Pad" } else { "Next SMD Pad" };
        tool_rows::panel(ui, title, "Click to place the next pad; Esc puts the tool down", |ui| {
            rows::section(ui, |ui| pad_tool_rows(ui, opts, through, focus));
        });
    }

    fn pe_rows(&mut self, ui: &mut Ui, part: &Part, symbol: bool) {
        if self.pn.pe.sel.len() > 1 {
            return self.pe_several_props(ui, part);
        }
        let soon = match self.pn.pe.sel.first().cloned() {
            Some(PeSel::Pin { part: owner, unit, index, number })
                if owner == part.id && let Some(pin) = unit_symbol(part, unit).pins.get(index).filter(|pin| pin.number == number) => {
                self.pe_pin_props(ui, part, (unit, index), pin);
                "part.pin"
            }
            Some(PeSel::Pad(id)) if let Some(pad) = pad_item(part, id) => {
                self.pe_pad_props(ui, part, (id, pad));
                "part.pad"
            }
            Some(sel @ (PeSel::Shape(_) | PeSel::Item(_))) => {
                if rows::header_delete(ui, "Graphic", if matches!(sel, PeSel::Shape(_)) { "Drawn on the symbol" } else { "Drawn on the footprint" }, "Delete graphic") {
                    self.pe_command("edit.delete");
                }
                "part.graphic"
            }
            _ => return self.pe_idle(ui, part, symbol),
        };
        self.pe_folds(ui, part, symbol, &[PART, GRID, SOON], soon);
    }

    /// Nothing is selected: the tool in hand, else the part.
    fn pe_idle(&mut self, ui: &mut Ui, part: &Part, symbol: bool) {
        let soon = if symbol { "part.symbol" } else { "part.footprint" };
        if self.pn.pe.tool != PeTool::Select {
            self.pe_tool_props(ui);
            return self.pe_folds(ui, part, symbol, &[PART, GRID, SOON], soon);
        }
        rows::header(ui, part.id.trim_start_matches("footprint:"), "Nothing selected", None);
        self.pe_part_rows(ui, part, symbol, true);
        self.pe_folds(ui, part, symbol, if symbol { &[MORE, GRID, SOON] } else { &[MORE, USED, GRID, SOON] }, soon);
    }

    /// The closed lines at the foot of the panel, each with its rows while it is open.
    fn pe_folds(&mut self, ui: &mut Ui, part: &Part, symbol: bool, which: &[usize], kind: &str) {
        let id = egui::Id::unique("part-panel-folds");
        let mut open = ui.data(|d| d.get_temp::<[bool; 5]>(id)).unwrap_or_default();
        let dim = Tokens::get().text_dim;
        let alone = is_footprint(&part.id);
        for &i in which {
            let (title, summary, colour) = match i {
                PART if alone => (part.footprint.name.as_str(), String::new(), dim),
                PART => {
                    let (name, colour) = trust(part);
                    (part.id.as_str(), name.to_string(), colour)
                }
                MORE if alone => continue,
                MORE => ("More details", coppercraft_model::param(&part.params, "Value").unwrap_or_default().to_string(), dim),
                USED => ("Where it is used", String::new(), dim),
                GRID => ("Grid", grid_text(symbol).into(), dim),
                _ if soon_count(kind) == 0 => continue,
                _ => ("Coming soon", soon_count(kind).to_string(), dim),
            };
            if rows::fold_in(ui, title, (if open[i] { "" } else { &summary }, colour), open[i]).clicked() {
                open[i] = !open[i];
                ui.ctx().request_repaint();
            }
            if !open[i] {
                continue;
            }
            rows::fold_body(ui, |ui| match i {
                PART => {
                    self.pe_part_rows(ui, part, symbol, false);
                    if !alone {
                        self.pe_more_rows(ui, part);
                    }
                }
                MORE => self.pe_more_rows(ui, part),
                USED => self.lib_fp_info(ui, part),
                GRID => rows::note(ui, &format!("Everything lands on a {} grid{}.", grid_text(symbol), if symbol { ", so pins meet the sheet's wires" } else { "" })),
                _ => coming_soon_rows(ui, kind),
            });
        }
        ui.data_mut(|d| d.insert_temp(id, open));
    }

    fn pe_pin_props(&mut self, ui: &mut Ui, part: &Part, at: (u32, usize), pin: &sch::Pin) {
        if rows::header_delete(ui, &format!("Pin {}", pin.number), &about(pin), "Delete pin") {
            self.pe_command("edit.delete");
            return;
        }
        let id = format!("pin.{}.{}.{}", part.id, at.0, at.1);
        let fields = super::several::pin_fields(pin);
        let mut set = None;
        let one = |ui: &mut Ui, prop: &str, tip: &str, set: &mut Option<Value>| {
            if let Some(f) = fields.iter().find(|f| f.prop == prop)
                && let Some(v) = field_row(ui, &id, f, tip)
            {
                *set = Some(json!({prop: v}));
            }
        };
        rows::section(ui, |ui| {
            one(ui, "name", "", &mut set);
            if let Some(v) = rows::row(ui, "Number", "The pad this pin joins (Designator)", |ui| text(ui, &format!("{id}.number"), ui.available_width(), &pin.number, "")) {
                set = Some(json!({"number": v}));
            }
            one(ui, "type", "Electrical Type", &mut set);
        });
        rows::section(ui, |ui| {
            let hot = pin.hot();
            if let Some((key, v)) = pair(ui, ("Position", "Where a wire joins the pin, in mil"), &id, [("x", &mil_num(hot.x), "X"), ("y", &mil_num(hot.y), "Y")]) {
                let v = with_unit(&v, false);
                set = Some(if key == "x" { json!({"at": [v, hot.y]}) } else { json!({"at": [hot.x, v]}) });
            }
            one(ui, "length", "Pin Length", &mut set);
            if let Some(a) = points(ui, Some(pin.angle.rem_euclid(360.0) as i64)) {
                set = Some(json!({"angle": a}));
            }
        });
        rows::section(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for (prop, tip) in [("show_name", "Draw the name beside the pin"), ("show_number", "Draw the number beside the pin"), ("hidden", "Leave the pin off the drawing")] {
                one(ui, prop, tip, &mut set);
            }
        });
        if let Some(change) = set {
            self.pe_set_pin(at, &pin.number, change);
        }
    }

    /// Change one pin, which stays selected when its number is what changed.
    pub(super) fn pe_set_pin(&mut self, (unit, index): (u32, usize), number: &str, mut change: Value) {
        let new = change["number"].as_str().map(str::to_string);
        (change["pin"], change["unit"], change["index"]) = (json!(number), json!(unit), json!(index));
        if self.pe_run("part.pin.set", change).is_none() {
            return;
        }
        let Some(new) = new else { return };
        for s in &mut self.pn.pe.sel {
            if let PeSel::Pin { unit: u, index: i, number, .. } = s && (*u, *i) == (unit, index) {
                number.clone_from(&new);
            }
        }
    }

    /// One text field of the part (`part.set`), wide as the row.
    fn pe_part_text(&mut self, ui: &mut Ui, part: &Part, (label, tip, key): (&str, &str, &str), now: &str, hint: &str) {
        let v = rows::row(ui, label, tip, |ui| rows::field(ui, format!("part.{}.{key}", part.id), ui.available_width(), Shown { value: now, hint, unit: "" }));
        if let Some(v) = v {
            self.pe_run("part.set", json!({key: v}));
        }
    }

    /// The part: what it is, whether it was checked, and its pins and footprint. `ruled` draws the
    /// sections of the panel; without it the rows sit in a fold.
    fn pe_part_rows(&mut self, ui: &mut Ui, part: &Part, symbol: bool, ruled: bool) {
        let alone = is_footprint(&part.id);
        if !alone {
            group(ui, ruled, |ui| {
                self.pe_part_text(ui, part, ("Part name", "Design Item ID", "id"), &part.id, "");
                self.pe_part_text(ui, part, ("MPN", "Manufacturer part number", "mpn"), &part.mpn, "Such as TLV9061");
                self.pe_part_text(ui, part, ("Datasheet", "The link to the manufacturer's PDF", "datasheet"), &part.datasheet, "Paste a link");
            });
            group(ui, ruled, |ui| self.pe_trust_rows(ui, part));
        }
        group(ui, ruled, |ui| {
            if !alone {
                rows::row(ui, "Pins", "", |ui| {
                    ui.label(part.pins().count().to_string());
                    if part.unit_count() > 1 {
                        ui.label(format!("in {}", plural(part.unit_count() as usize, "unit")));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if rows::button(ui, "Edit pin table", 13.0).on_hover_text("Component Pin Editor").clicked() {
                            self.pe_command("part.pin_editor");
                        }
                    });
                });
            }
            if !symbol {
                let pads = part.footprint.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pad(_))).count();
                rows::row(ui, "Pads", "", |ui| ui.label(pads.to_string()));
            }
            if !alone {
                rows::row(ui, "Footprint", "The pads this part lands on. Use one from the library or a .kicad_mod file.", |ui| {
                    if rows::opener(ui, ui.available_width(), if part.symbol_only() { "Choose" } else { &part.footprint.name }).clicked() {
                        self.choose_footprint(fp_choose::Target::Part(part.id.clone()));
                    }
                });
            }
        });
    }

    /// Whether the part was checked against its datasheet, and the way to check it.
    fn pe_trust_rows(&mut self, ui: &mut Ui, part: &Part) {
        let (name, colour) = trust(part);
        // Beside each other they need this much; a narrower panel puts the button under the words.
        let (open, beside) = (part.verified.is_none(), ui.available_width() >= 200.0);
        let press = |ui: &mut Ui| rows::button(ui, "Check the part", 13.0).clicked();
        let mut check = ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.label(egui::RichText::new(name).size(rows::text_size(ui)).strong().color(colour));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| open && beside && press(ui)).inner
        }).inner;
        rows::note(ui, &match &part.verified {
            Some(v) => format!("Checked by {} on {}. Changing the part clears this.", v.by, v.date),
            None => "Compare the pins and pads with the datasheet, then mark it verified.".into(),
        });
        check |= open && !beside && press(ui);
        if check {
            self.pn.pe.check = Some(Default::default());
        }
    }

    fn pe_more_rows(&mut self, ui: &mut Ui, part: &Part) {
        let value = coppercraft_model::param(&part.params, "Value").unwrap_or_default();
        self.pe_part_text(ui, part, ("Designator", "The letter placed parts are numbered with, such as R or U", "prefix"), &part.prefix, "Such as U");
        self.pe_part_text(ui, part, ("Value", "", "value"), value, "Such as 10k");
        self.pe_part_text(ui, part, ("Description", "", "description"), &part.description, "");
        self.pe_part_text(ui, part, ("Manufacturer", "", "manufacturer"), &part.manufacturer, "");
        if !part.symbol_only() {
            self.pe_part_text(ui, part, ("Pads name", "The footprint's name. Changing it leaves the pads as they are and makes this footprint the part's own.", "footprint"), &part.footprint.name, "");
        }
        ui.horizontal(|ui| {
            if rows::button(ui, "Save", 13.0).on_hover_text("Write the part into its library").clicked() {
                self.pe_command("part.save");
            }
            if rows::button(ui, "Close", 13.0).on_hover_text("Close without saving").clicked() {
                self.pe_command("part.close");
            }
        });
    }

    /// The tool in hand and what it places.
    fn pe_tool_props(&mut self, ui: &mut Ui) {
        // Tab while placing puts the keyboard in the tool's first field.
        let focus = self.lib_take_focus();
        let st = &mut self.pn.pe;
        rows::header(ui, st.tool.name(), "Right click or Esc puts it down", None);
        rows::section(ui, |ui| {
            let mut first = true;
            let mut edit = |ui: &mut Ui, label: &str, unit: &str, now: &mut String| {
                let id = format!("tool.{label}");
                if focus && std::mem::take(&mut first) {
                    rows::focus_field(ui, &id);
                }
                if let Some(v) = rows::row(ui, label, "", |ui| text(ui, &id, ui.available_width(), now, unit)) {
                    *now = v;
                }
            };
            match st.tool {
                PeTool::Pin => {
                    if let Some(v) = rows::row(ui, "Type", "Electrical Type", |ui| pick(ui, KINDS, &json!(st.pin_type).to_string())) {
                        st.pin_type = v.as_str().unwrap_or_default().into();
                    }
                    if let Some(a) = points(ui, Some(st.pin_angle.rem_euclid(360.0) as i64)) {
                        st.pin_angle = a as f64;
                    }
                }
                PeTool::Pad | PeTool::ThPad => {
                    let through = st.tool == PeTool::ThPad;
                    let opts = if through { &mut st.th_pad } else { &mut st.pad };
                    pad_tool_rows(ui, opts, through, focus);
                }
                PeTool::Text => edit(ui, "Text", "", &mut st.text),
                _ => {}
            }
            rows::note(ui, tool_help(st.tool));
        });
    }
}

/// The rows of a pad tool's settings: the next pad's size, shape and layer, its drill (for a
/// through-hole pad) and the row one click places.
fn pad_tool_rows(ui: &mut Ui, opts: &mut PadOptions, through: bool, focus: bool) {
    let mut first = focus;
    tool_rows::length_focus(ui, "Width", "Width of the next pad, in mm", &mut opts.w, "", true, std::mem::take(&mut first));
    tool_rows::length_focus(ui, "Height", "Height of the next pad, in mm", &mut opts.h, "", true, std::mem::take(&mut first));
    if through {
        tool_rows::length_focus(ui, "Hole", "Drill diameter of the next pad, in mm", &mut opts.hole, "", true, std::mem::take(&mut first));
    }
    rows::row(ui, "Shape", "Shape of the next pad", |ui| {
        let now = super::pad::shape_of(&opts.shape);
        rows::dropdown(ui, ui.available_width(), now.map_or("", shape_name), |ui| {
            if let Some(k) = shape_choices(ui, now, None) {
                opts.shape = k.into();
            }
        });
    });
    if through {
        rows::say(ui, "Layer", "A pad with a hole goes through every layer", "Multi-layer", Tokens::get().text);
    } else {
        rows::row(ui, "Layer", "Side of the board the next pad goes on", |ui| {
            let now = if opts.layer == "bottom" { "Bottom" } else { "Top" };
            rows::dropdown(ui, ui.available_width(), now, |ui| {
                for (key, name) in [("top", "Top"), ("bottom", "Bottom")] {
                    if ui.selectable_label(opts.layer == key, name).clicked() {
                        opts.layer = key.into();
                    }
                }
            });
        });
    }
    tool_rows::text(ui, "Pads a click", "How many pads one click places; Rows repeats them", &mut opts.count, "", false);
    tool_rows::text(ui, "Rows", "How many rows one click places, down the page unless Row pitch says otherwise", &mut opts.rows, "", false);
    tool_rows::pair_focus(ui, "Pitch X", "From one pad to the next, in mm; two lengths, as 2.54mm, 1mm, go across and up", &mut opts.pitch, "", true, false);
    tool_rows::pair_focus(ui, "Row pitch", "From one row to the next, in mm; two lengths, as 1.27mm, -2.54mm, go across and up", &mut opts.row_pitch, "", true, false);
}

/// How far a part can be trusted, in a word or two, and its colour.
fn trust(part: &Part) -> (&'static str, Color32) {
    let t = Tokens::get();
    match part.trust() {
        Trust::Verified => ("Verified", t.form_success),
        Trust::ReferenceChecked => ("Reference-checked", t.warning),
        Trust::Unverified => ("Not verified", t.warning),
    }
}

/// The snap grid ([`step`]) in words.
fn grid_text(symbol: bool) -> &'static str {
    if symbol { "50 mil" } else { "0.05 mm" }
}

/// What to click with a tool.
fn tool_help(tool: PeTool) -> &'static str {
    match tool {
        PeTool::Pin => "Click to place a pin. Space turns it.",
        PeTool::Pad | PeTool::ThPad => "Click to place the next pad. Pitch X and Row pitch are the steps between the pads and rows of one click.",
        PeTool::Text => "Click to place it. Space turns it.",
        PeTool::Arc => "Click the center, the start, then the end.",
        PeTool::Ellipse => "Click the center, then a corner of the box it fits, or drag from one to the other.",
        PeTool::RoundRect => "Click two corners, or drag. The corners round by 20 mil.",
        PeTool::Fill => "Click two corners of a solid copper rectangle, or drag.",
        PeTool::Bezier => "Click a start, then two control points and an end for each curve. Right click to finish.",
        PeTool::Polygon | PeTool::Region | PeTool::Keepout => "Click the corners, then right click to close it.",
        _ => "Click the start, then the end, or drag from one to the other. Right click stops.",
    }
}
