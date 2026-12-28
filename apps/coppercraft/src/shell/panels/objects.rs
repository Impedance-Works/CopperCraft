//! The Bill of Materials panel with its pick-and-place
//! tab; and the Find Similar Objects window (Shift+F). Every edit runs pcb.items.set,
//! sch.set_param or edit.find_similar.

use crate::shell::dialog::{Part, Popup, Size, button, main_button, take_enter};
use super::len_text;
use crate::shell::bom_table::{self, Bill};
use crate::shell::Shell;
use crate::view;
use coppercraft_engine::Sel;
use coppercraft_model::geom::Rect as GRect;
use coppercraft_model::pcb;
use egui::{Ui, vec2};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

/// The open Find Similar Objects window.
pub struct Similar {
    item: Sel,
    props: Map<String, Value>,
    same: BTreeSet<String>,
    different: BTreeSet<String>,
    drafts: BTreeMap<String, String>,
    count: usize,
    /// Index into [`SCOPES`]: the reference object's sheet, the open sheets, or every sheet.
    scope: usize,
    select: bool,
    zoom: bool,
    /// Replace the selection (Altium's Clear Existing); off adds the matches to it.
    clear: bool,
    /// Fade everything that does not match (schematics).
    mask: bool,
    open_props: bool,
}

/// Find Similar's Scope choices on a schematic.
const SCOPES: [&str; 3] = ["Current Document", "Open Documents", "All Project Documents"];

/// Property order and labels in the Find Similar window.
const PROPS: &[(&str, &str)] = &[
    ("kind", "Object Kind"),
    ("net", "Net"),
    ("layer", "Layer"),
    ("width", "Width"),
    ("diameter", "Via Diameter"),
    ("hole", "Hole Size"),
    ("size", "Pad Size"),
    ("footprint", "Footprint"),
    ("comment", "Comment"),
    ("side", "Side"),
    ("lib_ref", "Library Reference"),
    ("value", "Value"),
    ("text", "Text"),
    ("description", "Description"),
    ("rotation", "Rotation"),
    ("style", "Style"),
    ("io", "I/O Type"),
    ("font", "Font"),
    ("text_size", "Text Size"),
];

/// The sch.set_property name for a Find Similar property a schematic set can take.
fn sch_prop(key: &str) -> Option<&'static str> {
    Some(match key {
        "text" => "text",
        "value" => "value",
        "description" => "description",
        "footprint" => "footprint",
        "rotation" => "angle",
        "style" => "style",
        "io" => "io",
        "text_size" => "size",
        _ => return None,
    })
}

/// Pad shapes: the shape, its name in commands and its name on screen.
const SHAPES: [(pcb::PadShape, &str, &str); 4] = [(pcb::PadShape::Round, "round", "Round"), (pcb::PadShape::Rect, "rect", "Rectangular"), (pcb::PadShape::Octagon, "octagon", "Octagonal"), (pcb::PadShape::RoundRect(25), "roundrect", "Rounded Rectangle")];

/// A pad shape's name on screen.
pub(super) fn shape_name(now: pcb::PadShape) -> &'static str {
    SHAPES.iter().find(|(s, ..)| std::mem::discriminant(s) == std::mem::discriminant(&now)).map_or("", |s| s.2)
}

/// The entries of a pad shape list. Gives the picked shape's command name, or "" for `none`, the
/// entry that means the pad has no shape of its own here.
pub(super) fn shape_choices(ui: &mut Ui, now: Option<pcb::PadShape>, none: Option<&str>) -> Option<&'static str> {
    let is = |s: pcb::PadShape| now.is_some_and(|n| std::mem::discriminant(&s) == std::mem::discriminant(&n));
    let mut picked = None;
    if let Some(label) = none
        && ui.selectable_label(now.is_none(), label).clicked()
        && now.is_some()
    {
        picked = Some("");
    }
    for (s, key, label) in SHAPES {
        if ui.selectable_label(is(s), label).clicked() && !is(s) {
            picked = Some(key);
        }
    }
    picked
}

impl Shell {
    /// Menu commands the panels carry out. True when `command` was one.
    pub(in crate::shell) fn pn_command(&mut self, command: &str) -> bool {
        match command {
            "reports.bill_of_materials" | "reports.simple_bom" => self.bom_open(),
            "pcb.view.single_layer_mode" => {
                let show = &mut self.pn.show;
                show.set_single_mode((show.single_mode() + 1) % super::SINGLE_MODES.len());
                self.messages.push(format!("Single Layer Mode: {}", super::SINGLE_MODES[show.single_mode()]));
            }
            "edit.find_similar" => self.pn_find_similar(),
            _ => return false,
        }
        true
    }

    /// Open Find Similar Objects for the one selected object.
    fn pn_find_similar(&mut self) {
        let same = ["kind"];
        match self.session.run("edit.find_similar", json!({"same": same, "select": false})) {
            Ok(v) => {
                let item = self.session.selection.first().copied();
                let props = v["props"].as_object().cloned().unwrap_or_default();
                if let Some(item) = item {
                    self.pn.similar = Some(Similar {
                        item, props, same: same.iter().map(|s| s.to_string()).collect(), different: BTreeSet::new(), drafts: BTreeMap::new(),
                        count: v["count"].as_u64().unwrap_or(0) as usize, scope: 0, select: true, zoom: true, clear: true, mask: true, open_props: true,
                    });
                }
            }
            Err(e) => self.messages.push(format!("Find Similar Objects: {e}")),
        }
    }

    /// edit.find_similar's params for the open window: its reference object, tests and scope.
    fn pn_similar_params(&self, select: bool) -> Option<Value> {
        let s = self.pn.similar.as_ref()?;
        let sheets: Option<Vec<usize>> = match s.scope {
            0 => None,
            1 => Some(self.docs.iter().filter_map(|d| d.sheet()).collect()),
            _ => Some((0..self.session.project.sheets.len()).collect()),
        };
        Some(json!({"item": s.item, "same": s.same, "different": s.different, "select": select, "add": !s.clear, "sheets": sheets}))
    }

    /// The Find Similar Objects window, when open (once a frame).
    pub(in crate::shell) fn pn_similar_window(&mut self, ctx: &egui::Context) {
        if self.dev.frame == 6 {
            for c in std::mem::take(&mut self.pn.later) {
                self.dispatch(&c);
            }
        }
        let Some(sim) = &mut self.pn.similar else { return };
        let mm = self.units_mm;
        let (mut cancel, mut changed, mut go, mut expression, mut apply) = (false, false, None::<bool>, false, None::<(String, String)>);
        let shown = Popup { id: "find_similar", title: "Find Similar Objects", subtitle: "", size: Size::Medium }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.weak("Choose how each property should compare with the reference object.");
                egui::Grid::new("pn_similar").num_columns(4).spacing(vec2(10.0, 3.0)).striped(true).show(ui, |ui| {
                    ui.strong("Match");
                    ui.strong("Property");
                    ui.strong("Value");
                    ui.strong("Set all to");
                    ui.end_row();
                    for (key, label) in PROPS {
                        let Some(v) = sim.props.get(*key) else { continue };
                        let mode = if sim.same.contains(*key) {
                            "Same"
                        } else if sim.different.contains(*key) {
                            "Different"
                        } else {
                            "Any"
                        };
                        let mut next = mode;
                        egui::ComboBox::from_id_salt(("similar_match", key)).selected_text(mode).show_ui(ui, |ui| {
                            for option in ["Any", "Same", "Different"] {
                                ui.selectable_value(&mut next, option, option);
                            }
                        });
                        if next != mode {
                            changed = true;
                            sim.same.remove(*key);
                            sim.different.remove(*key);
                            match next {
                                "Same" => { sim.same.insert(key.to_string()); }
                                "Different" => { sim.different.insert(key.to_string()); }
                                _ => {}
                            }
                        }
                        ui.label(*label);
                        ui.label(show_value(key, v, mm));
                        // Which properties one edit can set on the whole set.
                        let board = matches!(sim.item, Sel::Board { .. });
                        let settable = if board { matches!(*key, "net" | "layer" | "width" | "diameter" | "hole") } else { *key == "font" || sch_prop(key).is_some() };
                        if settable {
                            let draft = sim.drafts.entry(key.to_string()).or_default();
                            let id = ui.make_persistent_id(("similar_value", key));
                            let focused = ui.memory(|memory| memory.has_focus(id));
                            let edit = ui.add(egui::TextEdit::singleline(draft).desired_width(110.0).id(id));
                            if focused && take_enter(ui, &edit) {
                                apply = Some((key.to_string(), std::mem::take(draft)));
                            }
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                let sheet = matches!(sim.item, Sel::Sheet { .. });
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut sim.zoom, "Zoom Matching").on_hover_text("Fit the view to the matches");
                    ui.checkbox(&mut sim.select, "Select Matching").on_hover_text("Make the matches the selection");
                    ui.checkbox(&mut sim.clear, "Clear Existing").on_hover_text("Replace the selection; off adds the matches to it");
                    if sheet {
                        ui.checkbox(&mut sim.mask, "Mask Matching").on_hover_text("Fade everything that does not match (Shift+C clears)");
                    }
                    ui.checkbox(&mut sim.open_props, "Open Properties").on_hover_text("Show the matches in Properties to edit them together");
                });
                if sheet {
                    ui.horizontal(|ui| {
                        ui.label("Scope");
                        let before = sim.scope;
                        egui::ComboBox::from_id_salt("similar_scope").selected_text(SCOPES[sim.scope]).show_ui(ui, |ui| {
                            for (i, s) in SCOPES.iter().enumerate() {
                                ui.selectable_value(&mut sim.scope, i, *s);
                            }
                        });
                        changed |= sim.scope != before;
                    });
                }
                ui.weak("Type in \"Set all to\" and press Enter to change every matching object.");
            }
            Part::Buttons => {
                if main_button(ui, "OK", true).clicked() {
                    go = Some(true);
                }
                if button(ui, "Apply").on_hover_text("Run with these settings and keep this window open").clicked() {
                    go = Some(false);
                }
                let sheet = matches!(sim.item, Sel::Sheet { .. });
                expression |= button(ui, "Create Expression").on_hover_text(if sheet { "Open these tests as a query in SCH Filter" } else { "Open these tests as a query in PCB Filter" }).clicked();
                cancel |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                ui.label(format!("{} matching object(s)", sim.count));
            }
        });
        if shown.enter {
            go = Some(true);
        }
        if shown.close || cancel {
            self.pn.similar = None;
            return;
        }
        if changed
            && let Some(p) = self.pn_similar_params(false)
            && let Ok(v) = self.session.run("edit.find_similar", p)
            && let Some(s) = &mut self.pn.similar
        {
            s.count = v["count"].as_u64().unwrap_or(0) as usize;
        }
        if let Some(close) = go {
            self.pn_similar_go();
            if close {
                self.pn.similar = None;
            }
        }
        if expression && let Some(p) = self.pn_similar_params(false) && let Ok(v) = self.session.run("edit.find_similar", p) {
            let q = v["expression"].as_str().unwrap_or("All").to_string();
            if matches!(self.pn.similar.as_ref().map(|s| s.item), Some(Sel::Sheet { .. })) {
                self.pn.finds[super::query::SHEET].set(&q, false);
                self.show_panel("view.panel.sch_filter");
            } else {
                self.pn.finds[super::query::BOARD].set(&q, false);
                self.show_panel("view.panel.pcb_filter");
            }
        }
        if let Some((key, text)) = apply {
            self.pn_similar_apply(&key, &text);
        }
    }

    /// Apply / OK: select, zoom to and mask the matches as the window's options say.
    fn pn_similar_go(&mut self) {
        let Some(s) = &self.pn.similar else { return };
        let (select, zoom, mask, open_props) = (s.select, s.zoom, s.mask && matches!(s.item, Sel::Sheet { .. }), s.open_props);
        let Some(p) = self.pn_similar_params(select) else { return };
        let Some(found) = self.engine("edit.find_similar", p) else { return };
        if let Some(s) = &mut self.pn.similar {
            s.count = found["count"].as_u64().unwrap_or(0) as usize;
        }
        let items: Vec<Sel> = serde_json::from_value(found["items"].clone()).unwrap_or_default();
        let Some((sheet, board)) = self.docs.get(self.active).map(|d| (d.sheet(), d.board())) else { return };
        let here: Vec<u64> = items.iter().filter_map(|i| match (*i, sheet, board) {
            (Sel::Sheet { sheet: s, id }, Some(d), _) if s == d => Some(id),
            (Sel::Board { board: b, id }, _, Some(d)) if b == d => Some(id),
            _ => None,
        }).collect();
        if let Some(i) = sheet {
            self.pn.sch_mask = None;
            if mask {
                self.pn.mask_sheet(i, here.clone());
            }
        }
        if zoom {
            let r = match (sheet, board) {
                (Some(i), _) => self.session.project.sheets.get(i).and_then(|sh| sh.items.iter().filter(|x| here.contains(&x.id.0)).map(|i| view::sheet_item_box(i)).reduce(GRect::union)),
                (_, Some(i)) => self.session.project.boards.get(i).and_then(|b| view::owners_box(b, &here.iter().map(|&id| (id, 0)).collect())),
                _ => None,
            };
            if let Some(r) = r {
                self.pn_zoom_to(r);
            }
        }
        if open_props && select {
            self.show_panel("view.panel.properties");
        }
    }

    /// Set `key` to `text` on every object the window matches.
    fn pn_similar_apply(&mut self, key: &str, text: &str) {
        let Some(item) = self.pn.similar.as_ref().map(|s| s.item) else { return };
        let Some(p) = self.pn_similar_params(true) else { return };
        let Some(found) = self.engine("edit.find_similar", p) else { return };
        let items = found["items"].clone();
        let value = match key {
            "width" | "diameter" | "hole" => match self.pn_parse(text) {
                Some(nm) => json!(nm),
                None => return self.messages.push(format!("`{text}` is not a length (try 0.3 or \"12mil\")")),
            },
            "layer" => {
                let t = text.trim().to_ascii_lowercase();
                match self.layers.iter().find(|l| l.name.to_ascii_lowercase() == t).map(|l| l.id) {
                    Some(pcb::Layer::Copper(n)) => json!(n),
                    _ => json!(text.trim()),
                }
            }
            "net" if text.trim().is_empty() || text.trim() == "No Net" => Value::Null,
            _ => json!(text.trim()),
        };
        if matches!(item, Sel::Board { .. }) {
            self.engine_job("pcb.items.set", json!({ "items": items, key: value }), |shell, _| shell.pn_similar_read());
        } else {
            let props = match (key, sch_prop(key)) {
                ("font", _) => Value::Object(crate::shell::font_pick::params(&coppercraft_model::pcb::TextFont::from_label(text), "")),
                ("text_size", _) => match self.pn_parse(text) {
                    Some(nm) => json!({"size": nm}),
                    None => return self.messages.push(format!("`{text}` is not a length (try 10 or \"2.5mm\")")),
                },
                ("rotation", _) => match text.trim().trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<f64>() {
                    Ok(a) => json!({"angle": a}),
                    Err(_) => return self.messages.push(format!("`{text}` is not an angle (try 90)")),
                },
                ("style" | "io", Some(name)) => json!({ name: text.trim().to_ascii_lowercase().replace(' ', "_") }),
                (_, Some(name)) => json!({ name: value }),
                (_, None) => return,
            };
            if items.as_array().is_some_and(|items| !items.is_empty()) {
                self.engine("sch.set_property", json!({"items": items, "props": props}));
            }
            self.pn_similar_read();
        }
    }

    /// Read the reference object's properties again so the window shows the new values.
    fn pn_similar_read(&mut self) {
        if let Some(p) = self.pn_similar_params(false)
            && let Ok(v) = self.session.run("edit.find_similar", p)
            && let Some(s) = &mut self.pn.similar
        {
            s.props = v["props"].as_object().cloned().unwrap_or_default();
            s.count = v["count"].as_u64().unwrap_or(0) as usize;
        }
    }

    /// The pick and place table, from the View list of the BOM tab.
    pub(in crate::shell) fn pn_pick_place(&mut self) {
        self.pn.pnp_open = true;
    }

    /// The pick and place table of the BOM tab's board for the active variant, while it is open.
    pub(in crate::shell) fn pick_place_window(&mut self, ctx: &egui::Context) {
        if !self.pn.pnp_open {
            return;
        }
        let board = self.bom_board();
        let params = json!({"board": board, "units": if self.units_mm { "mm" } else { "mil" }});
        // Worked out again when the design or the request changes, not on every frame.
        let key = (self.session.edits, self.session.project_replacement(), params.to_string());
        if self.pn.pnp_table.as_ref().is_none_or(|(k, _)| *k != key) {
            let list = |v: &Value| v.as_array().into_iter().flatten().map(|v| v.as_str().unwrap_or_default().to_string()).collect::<Vec<String>>();
            let r = self.session.run("reports.pick_place", params.clone()).map_err(|e| e.to_string());
            let r = r.map(|v| (Rc::new(Bill::plain(list(&v["columns"]), v["rows"].as_array().into_iter().flatten().map(|r| (list(r), vec![])))), list(&v["warnings"])));
            self.pn.pnp_table = Some((key, r));
        }
        let table = self.pn.pnp_table.as_ref().expect("just set").1.as_ref();
        let drawn = &mut self.pn.pnp_drawn;
        let (mut close, mut export, mut pick) = (false, false, None);
        let variant = self.session.project.active_variant().map_or("[No Variations]", |v| v.name.as_str());
        let shown = Popup { id: "pick_place", title: "Pick and Place", subtitle: variant, size: Size::Large }.show(ctx, |ui, part| match (part, table) {
            (Part::Body, Err(e)) => {
                ui.label(e);
            }
            (Part::Body, Ok((bill, warnings))) => {
                for w in warnings {
                    ui.add(egui::Label::new(egui::RichText::new(w).color(solidcraft_theme::Tokens::get().warning)).wrap());
                }
                if let Some(i) = drawn.show_in(ui, "rows", bom_table::rest(ui), bill, &Default::default(), &bill.cols(), None).and_then(|h| h.line) {
                    pick = bill.lines[i].parts.first().cloned();
                }
            }
            (Part::Buttons, _) => {
                close |= button(ui, "Close").clicked();
                export |= button(ui, "Export CSV...").on_hover_text("Write this table to a CSV file (reports.export_csv)").clicked();
            }
            (Part::Status, _) => {
                let n = table.map_or(0, |t| t.0.lines.len());
                ui.label(format!("{n} placements, as Export Sets write them. Click one to select it on the board."));
            }
        });
        self.pn.pnp_open = !shown.close && !close;
        if export {
            self.export_csv("pick_place", &format!("{}-Pick-Place.csv", self.session.project.name), params);
        }
        if let (Some(d), Some(b)) = (pick, self.session.project.boards.get(board)) {
            let items: Vec<Sel> = b.components.iter().filter(|c| c.designator == d).map(|c| Sel::Board { board, id: c.id.0 }).collect();
            self.pn_select(items);
        }
    }
}

/// A Find Similar value as text: lengths in the current units.
fn show_value(key: &str, v: &Value, mm: bool) -> String {
    match (key, v) {
        ("width" | "diameter" | "hole" | "text_size", Value::Number(n)) => n.as_i64().map_or(n.to_string(), |c| len_text(c, mm)),
        ("size", Value::Array(a)) => a.iter().filter_map(Value::as_i64).map(|c| len_text(c, mm)).collect::<Vec<_>>().join(" x "),
        ("rotation", Value::Number(n)) => format!("{n} Degrees"),
        ("style" | "io", Value::String(s)) => s.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect::<Vec<_>>().join(" "),
        (_, Value::Null) => "None".into(),
        (_, Value::String(s)) if s.is_empty() => "(empty)".into(),
        (_, Value::String(s)) => s.clone(),
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
}
