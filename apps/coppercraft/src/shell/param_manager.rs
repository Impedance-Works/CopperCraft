//! Tools > Parameter Manager: Parameter Editor Options, then the Parameter Table Editor. Cells are
//! edited freely; Accept Changes shows the change order (old to new per cell) and applies it in one
//! undo step through sch.parameters.apply.

use super::dialog::{Part, Popup, Size, button, button_when, main_button, take_enter};
use super::Shell;
use coppercraft_engine::Sel;
use egui::{Color32, RichText};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct ParamManager {
    /// Parameter Editor Options is up (the table follows OK).
    options: bool,
    parts: bool,
    ports: bool,
    symbols: bool,
    selected_only: bool,
    exclude_system: bool,
    /// Only the sheet that was open when the manager opened; else all sheets.
    this_sheet: bool,
    /// The sheet open when the manager opened, if a schematic was in front.
    sheet: Option<usize>,
    /// The objects selected when the manager opened, for Selected Objects Only.
    selection: Vec<(usize, u64)>,
    /// Edited cells not yet accepted, by (sheet, id, parameter).
    pending: BTreeMap<(usize, u64, String), String>,
    /// The change order being reviewed.
    review: Option<Vec<Change>>,
    filter: String,
    new_column: String,
    rename: Option<(String, String)>,
    sort: Option<(usize, bool)>,
    /// The table as last built, reused until an edit, an option, the filter or the sort changes.
    cache: Option<Cache>,
}

/// What a click in the table asks for, done after the table is drawn.
enum Action {
    /// Run the change order.
    Execute(Value),
    /// Leave the change order.
    Back,
    Rename(String, String),
    Remove(String),
    /// Move a column left (-1) or right (1).
    Move(String, i32),
    /// A column header was dragged onto another: (dragged, onto).
    Drop(String, String),
}

/// The table for one state of the design and of the dialog's controls.
struct Cache {
    key: (u64, String, String, Option<(usize, bool)>),
    table: Value,
    columns: Vec<String>,
    /// Filtered and sorted.
    rows: Vec<Value>,
}

struct Change {
    designator: String,
    sheet: usize,
    id: u64,
    name: String,
    from: String,
    to: String,
}

impl Shell {
    /// Dev hook (COPPERCRAFT_PANELS=pm:ok): press OK in Parameter Editor Options.
    pub(super) fn pm_dev_ok(&mut self) {
        if let Some(m) = &mut self.param_manager {
            m.options = false;
        }
    }

    pub(super) fn show_param_manager(&mut self) {
        let selection = self.session.selection.iter().filter_map(|s| if let Sel::Sheet { sheet, id } = s { Some((*sheet, *id)) } else { None }).collect();
        let sheet = self.sheet_index();
        self.param_manager = Some(ParamManager { options: true, parts: true, ports: false, symbols: false, selected_only: false, exclude_system: true, this_sheet: false, sheet, selection, pending: BTreeMap::new(), review: None, filter: String::new(), new_column: String::new(), rename: None, sort: None, cache: None });
    }

    pub(super) fn param_manager_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut pm) = self.param_manager.take() else { return };
        let mut open = true;
        if pm.options {
            let (mut go, mut cancel) = (false, false);
            let shown = Popup { id: "pm_options", title: "Parameter Editor Options", subtitle: "", size: Size::Small }.show(ctx, |ui, part| match part {
                Part::Body => {
                    ui.strong("Include Parameters Owned By");
                    ui.checkbox(&mut pm.parts, "Parts");
                    ui.checkbox(&mut pm.ports, "Ports");
                    ui.checkbox(&mut pm.symbols, "Sheet Symbols");
                    ui.separator();
                    ui.strong("Scope");
                    ui.radio_value(&mut pm.this_sheet, false, "All sheets");
                    ui.add_enabled_ui(pm.sheet.is_some(), |ui| ui.radio_value(&mut pm.this_sheet, true, "This sheet only").on_disabled_hover_text("Open a schematic sheet first"));
                    ui.separator();
                    ui.checkbox(&mut pm.selected_only, "Selected Objects Only").on_hover_text("List only the objects selected when the manager was opened");
                    ui.checkbox(&mut pm.exclude_system, "Exclude System Parameters");
                }
                Part::Buttons => {
                    go |= main_button(ui, "OK", true).clicked();
                    cancel |= button(ui, "Cancel").clicked();
                }
                Part::Status => {}
            });
            open = !shown.close && !cancel;
            if go || shown.enter {
                pm.options = false;
            }
        } else {
            self.param_table_window(ctx, &mut pm, &mut open);
        }
        if open {
            self.param_manager = Some(pm);
        }
    }

    fn param_table_window(&mut self, ctx: &egui::Context, pm: &mut ParamManager, open: &mut bool) {
        let mut args = json!({"include": {"parts": pm.parts, "ports": pm.ports, "sheet_symbols": pm.symbols}, "exclude_system": pm.exclude_system});
        if let Some(sheet) = pm.sheet.filter(|_| pm.this_sheet) {
            args["sheet"] = json!(sheet);
        }
        if pm.selected_only {
            args["only"] = pm.selection.iter().map(|(s, i)| json!({"sheet": s, "id": i})).collect();
        }
        let key = (self.session.edits, args.to_string(), pm.filter.trim().to_lowercase(), pm.sort);
        if pm.cache.as_ref().is_none_or(|c| c.key != key) {
            let table = self.session.run("sch.parameters.table", args).unwrap_or_else(|e| json!({"columns": [], "rows": [], "error": e.to_string()}));
            let columns: Vec<String> = table["columns"].as_array().map(|c| c.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
            let mut rows: Vec<Value> = table["rows"].as_array().cloned().unwrap_or_default();
            let cell = |r: &Value, name: &str| r["values"][name].as_str().unwrap_or("").to_string();
            if !key.2.is_empty() {
                rows.retain(|r| r["designator"].as_str().unwrap_or("").to_lowercase().contains(&key.2) || columns.iter().any(|c| cell(r, c).to_lowercase().contains(&key.2)));
            }
            match pm.sort {
                Some((0, _)) => rows.sort_by_cached_key(|r| coppercraft_model::designator_key(r["designator"].as_str().unwrap_or(""))),
                Some((c, _)) if c <= columns.len() => rows.sort_by_cached_key(|r| cell(r, &columns[c - 1]).to_lowercase()),
                _ => {}
            }
            if let Some((_, false)) = pm.sort {
                rows.reverse();
            }
            pm.cache = Some(Cache { key, table, columns, rows });
        }
        let cache = pm.cache.take().unwrap_or_else(|| unreachable!("the cache was just built"));
        let (table, columns, rows) = (&cache.table, &cache.columns, &cache.rows);
        let cell_now = |r: &Value, name: &str| r["values"][name].as_str().unwrap_or("").to_string();
        let (mut accept, mut revert, mut cross, mut column_op): (bool, bool, Option<(usize, u64)>, Option<Action>) = (false, false, None, None);
        let mut add_column: Option<String> = None;
        let mut close = false;
        let shown = Popup { id: "pm_table", title: "Parameter Table Editor", subtitle: "", size: Size::Large }.show(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut pm.filter).hint_text("Filter").desired_width(120.0));
                    let e = ui.add(egui::TextEdit::singleline(&mut pm.new_column).hint_text("New column").desired_width(100.0));
                    let go = ui.add_enabled(!pm.new_column.trim().is_empty(), egui::Button::new("Add Column")).clicked() || (take_enter(ui, &e) && !pm.new_column.trim().is_empty());
                    if go {
                        add_column = Some(std::mem::take(&mut pm.new_column));
                    }
                });
                if let Some(e) = table["error"].as_str() {
                    ui.colored_label(Color32::LIGHT_RED, e);
                }
                if pm.selected_only && pm.selection.is_empty() {
                    ui.weak("Nothing was selected when the manager opened: close it, select parts, and open it again.");
                }
                ui.separator();
                if let Some(order) = &pm.review {
                    ui.strong("Change Order");
                    egui::ScrollArea::vertical().max_height(ui.available_height()).show(ui, |ui| {
                        egui::Grid::new("pm_review").striped(true).num_columns(4).show(ui, |ui| {
                            for h in ["Object", "Parameter", "Old", "New"] {
                                ui.strong(h);
                            }
                            ui.end_row();
                            for c in order {
                                ui.label(&c.designator);
                                ui.label(&c.name);
                                ui.label(&c.from);
                                ui.label(RichText::new(&c.to).strong());
                                ui.end_row();
                            }
                        });
                    });
                    return;
                }
                let heads: Vec<&str> = std::iter::once("Designator").chain(columns.iter().map(String::as_str)).collect();
                // The header stays put; only the rows in view are built.
                // Only the columns in the horizontal view are built (the Designator always is); the
                // ones off to either side are a blank gap of the same width.
                let (cw, sp) = (120.0, ui.spacing().item_spacing.x);
                let n = columns.len();
                egui::ScrollArea::horizontal().auto_shrink([false, false]).show_viewport(ui, |ui, view| {
                    let lo = (((view.min.x - 90.0 - sp) / (cw + sp)).floor().max(0.0) as usize).min(n);
                    let hi = (((view.max.x - 90.0 - sp) / (cw + sp)).ceil().max(0.0) as usize + 1).clamp(lo, n);
                    let gap = |ui: &mut egui::Ui, k: usize| {
                        if k > 0 {
                            ui.add_space(k as f32 * (cw + sp) - sp);
                        }
                    };
                    ui.horizontal(|ui| {
                        for (c, h) in heads.iter().enumerate() {
                            if c > 0 && !(lo + 1..=hi).contains(&c) {
                                continue;
                            }
                            if c == lo + 1 {
                                gap(ui, lo);
                            }
                            let arrow = match pm.sort {
                                Some((s, up)) if s == c => if up { " ^" } else { " v" },
                                _ => "",
                            };
                            let r = ui.add_sized([if c == 0 { 90.0 } else { 120.0 }, ui.spacing().interact_size.y], egui::Button::new(RichText::new(format!("{h}{arrow}")).strong()).frame(false).sense(if c > 0 { egui::Sense::click_and_drag() } else { egui::Sense::click() }));
                            if c > 0 {
                                r.dnd_set_drag_payload(h.to_string());
                                if let Some(from) = r.dnd_release_payload::<String>() {
                                    column_op = Some(Action::Drop((*from).clone(), h.to_string()));
                                }
                            }
                            if r.clicked() {
                                pm.sort = match pm.sort {
                                    Some((s, true)) if s == c => Some((c, false)),
                                    Some((s, false)) if s == c => None,
                                    _ => Some((c, true)),
                                };
                            }
                            if c > 0 {
                                r.context_menu(|ui| {
                                    let (old, typed) = pm.rename.get_or_insert_with(|| (h.to_string(), h.to_string()));
                                    if old != h {
                                        *old = h.to_string();
                                        *typed = h.to_string();
                                    }
                                    if !coppercraft_model::params::BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(h)) {
                                        ui.horizontal(|ui| {
                                            let e = ui.add(egui::TextEdit::singleline(typed).desired_width(110.0));
                                            if (ui.button("Rename Column").clicked() || take_enter(ui, &e)) && typed.trim() != *h {
                                                column_op = Some(Action::Rename(h.to_string(), typed.trim().to_string()));
                                                ui.close();
                                            }
                                        });
                                        if ui.button("Remove Column").clicked() {
                                            column_op = Some(Action::Remove(h.to_string()));
                                            ui.close();
                                        }
                                    }
                                    if ui.add_enabled(c > 1, egui::Button::new("Move Left")).clicked() {
                                        column_op = Some(Action::Move(h.to_string(), -1));
                                        ui.close();
                                    }
                                    if ui.add_enabled(c < columns.len(), egui::Button::new("Move Right")).clicked() {
                                        column_op = Some(Action::Move(h.to_string(), 1));
                                        ui.close();
                                    }
                                });
                            }
                        }
                        if hi == lo {
                            gap(ui, lo);
                        }
                        gap(ui, n - hi);
                    });
                    let row_h = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
                        for r in &rows[range] {
                          ui.horizontal(|ui| {
                            let (sheet, id) = (r["sheet"].as_u64().unwrap_or(0) as usize, r["id"].as_u64().unwrap_or(0));
                            let readonly = r["readonly"].as_bool().unwrap_or(false);
                            let key = (sheet, id, "Designator".to_string());
                            let designator = r["designator"].as_str().unwrap_or("");
                            let mut cells: Vec<(String, String)> = vec![("Designator".into(), pm.pending.get(&key).cloned().unwrap_or_else(|| designator.to_string()))];
                            for c in &columns[lo..hi] {
                                cells.push((c.clone(), pm.pending.get(&(sheet, id, c.clone())).cloned().unwrap_or_else(|| cell_now(r, c))));
                            }
                            let count = cells.len();
                            for (k, (name, mut text)) in cells.into_iter().enumerate() {
                                let i = if k == 0 { 0 } else { lo + k };
                                if k == 1 {
                                    gap(ui, lo);
                                }
                                let now = if i == 0 { designator.to_string() } else { cell_now(r, &name) };
                                let edited = pm.pending.contains_key(&(sheet, id, name.clone()));
                                if readonly {
                                    let resp = ui.add_sized([if i == 0 { 90.0 } else { 120.0 }, ui.spacing().interact_size.y], egui::Label::new(RichText::new(&text).weak()).sense(egui::Sense::click()));
                                    if i == 0 && resp.double_clicked() {
                                        cross = Some((sheet, id));
                                    }
                                    continue;
                                }
                                if edited {
                                    ui.visuals_mut().override_text_color = Some(Color32::from_rgb(255, 200, 80));
                                }
                                let w = if i == 0 { 90.0 } else { 120.0 };
                                let resp = ui.add_sized([w, ui.spacing().interact_size.y], egui::TextEdit::singleline(&mut text).id_salt((sheet, id, i)));
                                ui.visuals_mut().override_text_color = None;
                                if resp.changed() {
                                    let k = (sheet, id, name.clone());
                                    if text == now {
                                        pm.pending.remove(&k);
                                    } else {
                                        pm.pending.insert(k, text.clone());
                                    }
                                }
                                if i == 0 && resp.double_clicked() {
                                    cross = Some((sheet, id));
                                }
                            }
                            if count == 1 {
                                gap(ui, lo);
                            }
                            gap(ui, n - hi);
                          });
                        }
                    });
                });
            }
            Part::Buttons => {
                let Some(order) = &pm.review else {
                    accept |= main_button(ui, &format!("Accept Changes ({})", pm.pending.len()), !pm.pending.is_empty()).on_hover_text("Review the change order, then apply it in one step").clicked();
                    close |= button(ui, "Close").clicked();
                    revert |= button_when(ui, "Revert", !pm.pending.is_empty()).on_hover_text("Throw away the edits not yet accepted").clicked();
                    return;
                };
                if main_button(ui, "Execute", true).clicked() {
                    let changes: Vec<Value> = order.iter().map(|c| json!({"sheet": c.sheet, "id": c.id, "name": c.name, "value": c.to})).collect();
                    column_op = Some(Action::Execute(json!(changes)));
                }
                if button(ui, "Back").clicked() {
                    column_op = Some(Action::Back);
                }
            }
            Part::Status => {
                ui.add(egui::Label::new(format!("{} objects, {} columns. Double-click a designator to go to the part.", rows.len(), columns.len())).truncate());
            }
        });
        // Enter ends a cell here; only a click starts or runs the change order.
        *open = !shown.close && !close;
        if revert {
            pm.pending.clear();
        }
        if accept {
            // The change order: each edited cell, old to new (cells edited back to the current value are gone already).
            let order: Vec<Change> = pm
                .pending
                .iter()
                .filter_map(|((sheet, id, name), to)| {
                    let r = table["rows"].as_array()?.iter().find(|r| r["sheet"] == *sheet && r["id"] == *id)?;
                    let from = if name == "Designator" { r["designator"].as_str().unwrap_or("").to_string() } else { cell_now(r, name) };
                    Some(Change { designator: r["designator"].as_str().unwrap_or("").to_string(), sheet: *sheet, id: *id, name: name.clone(), from, to: to.clone() })
                })
                .collect();
            pm.review = Some(order);
        }
        if let Some(name) = add_column {
            self.engine("sch.parameters.add_column", json!({"name": name.trim()}));
        }
        if let Some((sheet, id)) = cross {
            self.nav_go(sheet, vec![id], true, true);
        }
        match column_op {
            None => {}
            Some(Action::Back) => pm.review = None,
            Some(Action::Execute(changes)) => {
                if self.engine("sch.parameters.apply", json!({"changes": changes})).is_some() {
                    pm.pending.clear();
                    pm.review = None;
                }
            }
            Some(Action::Move(name, by)) => {
                let mut order = columns.clone();
                if let Some(i) = order.iter().position(|c| *c == name) {
                    let j = (i as i32 + by).clamp(0, order.len() as i32 - 1) as usize;
                    order.swap(i, j);
                    self.engine("sch.parameters.set_columns", json!({"columns": order}));
                }
            }
            Some(Action::Drop(name, onto)) => {
                if let Some(order) = dragged(columns, &name, &onto) {
                    self.engine("sch.parameters.set_columns", json!({"columns": order}));
                }
            }
            Some(Action::Rename(name, to)) => {
                pm.pending.retain(|k, _| k.2 != name);
                self.engine("sch.parameters.rename_column", json!({"name": name, "to": to}));
            }
            Some(Action::Remove(name)) => {
                pm.pending.retain(|k, _| k.2 != name);
                self.engine("sch.parameters.remove_column", json!({"name": name}));
            }
        }
        pm.cache = Some(cache);
    }
}

/// The column order after `name` is dropped on `onto`: it takes that place and the columns between
/// move over. None when nothing moves.
fn dragged(columns: &[String], name: &str, onto: &str) -> Option<Vec<String>> {
    let from = columns.iter().position(|c| c == name)?;
    let to = columns.iter().position(|c| c == onto)?;
    let mut order = columns.to_vec();
    let moved = order.remove(from);
    order.insert(to, moved);
    (from != to).then_some(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dragged_column_takes_the_place_it_is_dropped_on() {
        let c: Vec<String> = ["A", "B", "C", "D"].map(String::from).to_vec();
        assert_eq!(dragged(&c, "A", "C").unwrap(), ["B", "C", "A", "D"]);
        assert_eq!(dragged(&c, "D", "B").unwrap(), ["A", "D", "B", "C"]);
        assert_eq!(dragged(&c, "B", "B"), None);
        assert_eq!(dragged(&c, "Z", "B"), None);
    }

    #[test]
    fn this_sheet_scope_lists_only_its_parts() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("sch.sheet.add", json!({"name": "Two"})).unwrap();
        for (sheet, d) in [(0, "R1"), (1, "R2")] {
            shell.session.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": d})).unwrap();
        }
        shell.show_param_manager();
        let pm = shell.param_manager.as_mut().unwrap();
        (pm.options, pm.sheet, pm.this_sheet) = (false, Some(1), true);
        frame(&mut shell, &ctx);
        let cache = shell.param_manager.as_ref().unwrap().cache.as_ref().unwrap();
        assert_eq!(cache.rows.len(), 1);
        assert_eq!(cache.rows[0]["designator"], "R2");
    }

    fn frame(shell: &mut Shell, ctx: &egui::Context) {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| shell.param_manager_dialog(&ui.ctx().clone()));
        out.textures_delta.clear();
    }

    #[test]
    fn the_table_is_built_once_per_edit_and_rebuilt_after_one() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        shell.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})).unwrap();
        shell.show_param_manager();
        shell.param_manager.as_mut().unwrap().options = false;
        frame(&mut shell, &ctx);
        let key = shell.param_manager.as_ref().unwrap().cache.as_ref().map(|c| c.key.clone()).expect("the first frame builds the table");
        assert_eq!(key.0, shell.session.edits);
        shell.param_manager.as_mut().unwrap().cache.as_mut().unwrap().rows.clear();
        frame(&mut shell, &ctx);
        assert!(shell.param_manager.as_ref().unwrap().cache.as_ref().unwrap().rows.is_empty(), "no edit, so the cached table is reused");
        shell.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2"})).unwrap();
        frame(&mut shell, &ctx);
        let cache = shell.param_manager.as_ref().unwrap().cache.as_ref().unwrap();
        assert_eq!((cache.key.0, cache.rows.len()), (shell.session.edits, 2), "an edit rebuilds it");
    }

    #[test]
    fn the_filter_and_sort_are_part_of_the_cache_key() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(&ctx, None);
        for (d, v, x) in [("R1", "Zeta", 1000), ("R2", "Mid", 2000), ("C1", "Alpha", 3000)] {
            shell.session.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [format!("{x}mil"), "1000mil"], "designator": d})).unwrap();
            shell.session.run("sch.set_param", json!({"designator": d, "name": "Value", "value": v})).unwrap();
        }
        shell.show_param_manager();
        shell.param_manager.as_mut().unwrap().options = false;
        let order = |s: &Shell| s.param_manager.as_ref().unwrap().cache.as_ref().unwrap().rows.iter().map(|r| r["designator"].as_str().unwrap()).collect::<Vec<_>>().join(",");
        let key = |s: &Shell| s.param_manager.as_ref().unwrap().cache.as_ref().unwrap().key.clone();
        frame(&mut shell, &ctx);
        assert_eq!(order(&shell), "R1,R2,C1");
        let first = key(&shell);
        shell.param_manager.as_mut().unwrap().sort = Some((0, false));
        frame(&mut shell, &ctx);
        assert_eq!(order(&shell), "R2,R1,C1", "designators sort down");
        let second = key(&shell);
        assert_ne!(second, first, "the sort is part of the cache key");
        shell.param_manager.as_mut().unwrap().sort = Some((0, true));
        frame(&mut shell, &ctx);
        assert_eq!(order(&shell), "C1,R1,R2", "designators sort up");
        let column = shell.param_manager.as_ref().unwrap().cache.as_ref().unwrap().columns.iter().position(|c| c == "Value").unwrap() + 1;
        shell.param_manager.as_mut().unwrap().sort = Some((column, true));
        frame(&mut shell, &ctx);
        assert_eq!(order(&shell), "C1,R2,R1", "values sort up");
        assert_ne!(key(&shell), second, "a column sort rebuilds the table");
        shell.param_manager.as_mut().unwrap().sort = None;
        frame(&mut shell, &ctx);
        shell.param_manager.as_mut().unwrap().filter = "c1".into();
        frame(&mut shell, &ctx);
        assert_eq!(order(&shell), "C1");
    }
}
