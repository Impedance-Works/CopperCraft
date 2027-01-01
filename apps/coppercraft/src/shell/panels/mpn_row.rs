//! The MPN row of a placed schematic part in Properties, with the numbers that fit its value and package.

use crate::shell::prop_rows as rows;
use crate::shell::props::{Field, Lists, MIXED, Set};
use crate::shell::Shell;
use coppercraft_engine::Sel;
use coppercraft_model::sch;
use egui::{Response, Ui};
use solidcraft_theme::Tokens;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const NO_SUGGESTION: &str = "No MPN is known for this value and package. Type one from your distributor.";

fn value_of(c: &sch::Component) -> String {
    coppercraft_model::param(&c.params, "Value").map(str::trim).filter(|v| !v.is_empty()).map(str::to_string).or_else(|| coppercraft_model::params::comment(c)).unwrap_or_default()
}

/// Ask `library.mpns` for the suggestions of the selected components, once when the selection changes.
pub(in crate::shell) fn finish_sheet(shell: &mut Shell, v: &mut crate::shell::props::view::View, sel: &[Sel]) {
    let query = {
        let comps = super::generic_props::selected_components(&shell.session.project, sel);
        match comps.first() {
            None => None,
            Some(&(sheet, id, first)) => {
                let value = value_of(first);
                // The units of one part are drawn differently and are still one part.
                let same = comps.iter().all(|&(_, _, c)| {
                    !c.designator.ends_with('?') && c.designator == first.designator
                        || c.lib_ref.eq_ignore_ascii_case(&first.lib_ref) && value_of(c) == value
                            && c.footprints == first.footprints && c.symbol == first.symbol
                            && coppercraft_parts::mpn::same_ratings(&c.params, &first.params)
                });
                (comps.len() == 1 || same).then_some((sheet, id))
            }
        }
    };
    v.lists.mpns = match query {
        None => None,
        Some((sheet, id)) => {
            let got = shell.session.run("library.mpns", json!({"sheet": sheet, "id": id})).ok();
            Some(got.and_then(|r| r.get("mpns").and_then(Value::as_array).cloned()).unwrap_or_default())
        }
    };
}

fn menu_button(ui: &mut Ui) -> Response {
    let edge = egui::Stroke::new(1.0, Tokens::get().control_border);
    let r = ui.add(egui::Button::new("").fill(egui::Color32::TRANSPARENT).stroke(edge).corner_radius(6).min_size(egui::Vec2::splat(rows::CONTROL)));
    rows::chevron(ui, r.rect.center(), true, ui.visuals().text_color());
    r.on_hover_text("MPNs that fit this value and package")
}

fn suggestion_text(s: &Value, on: bool) -> String {
    let mpn = s["mpn"].as_str().unwrap_or_default().trim();
    let mfg = s["manufacturer"].as_str().unwrap_or_default().trim();
    let desc = s["description"].as_str().unwrap_or_default().trim();
    let mut head = mpn.to_string();
    if !mfg.is_empty() {
        head.push_str("  ");
        head.push_str(mfg);
    }
    if on {
        head.push_str("  (in use)");
    }
    if desc.is_empty() { head } else { format!("{head}\n{desc}") }
}

fn picked_value(s: &Value) -> Option<Value> {
    let mpn = s["mpn"].as_str()?.trim();
    if mpn.is_empty() {
        return None;
    }
    let mut o = serde_json::Map::new();
    o.insert("mpn".into(), json!(mpn));
    for key in ["manufacturer", "lcsc"] {
        if let Some(v) = s[key].as_str().map(str::trim).filter(|v| !v.is_empty()) {
            o.insert(key.into(), json!(v));
        }
    }
    Some(Value::Object(o))
}

fn menu(ui: &mut Ui, list: &[Value], current: &Field) -> Option<Value> {
    let mut out = None;
    ui.set_min_width(320.0);
    if list.is_empty() {
        ui.add(egui::Label::new(NO_SUGGESTION).wrap());
        return None;
    }
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for s in list {
            let mpn = s["mpn"].as_str().unwrap_or_default().trim();
            let on = current.now != MIXED && mpn.eq_ignore_ascii_case(current.now.trim());
            if ui.add(egui::Button::selectable(on, suggestion_text(s, on))).clicked() && !on {
                out = picked_value(s);
            }
        }
    });
    out
}

/// The row: a box that sets the MPN on Enter or when left, and a button of suggestions.
pub(in crate::shell) fn row(ui: &mut Ui, id: &str, label: &str, tip: &str, f: &Field, lists: &Lists) -> Option<Value> {
    rows::row(ui, label, tip, |ui| {
        let mut out = None;
        let show_menu = lists.mpns.is_some();
        let button = if show_menu { rows::CONTROL + ui.spacing().item_spacing.x } else { 0.0 };
        let width = (ui.available_width() - button).max(60.0);
        let (value, hint) = if f.now == MIXED {
            ("", "Various")
        } else if f.now.trim().is_empty() {
            ("", "None")
        } else {
            (f.now.as_str(), "")
        };
        if let Some(v) = rows::field(ui, format!("{id}.mpn"), width, rows::Shown { value, hint, unit: "" }) {
            out = Some(json!(v));
        }
        if let Some(list) = &lists.mpns {
            let r = menu_button(ui);
            egui::Popup::menu(&r).show(|ui| {
                if let Some(v) = menu(ui, list, f) {
                    out = Some(v);
                }
            });
        }
        out
    })
}

/// A typed MPN, an emptied box, or a picked suggestion, on all the selected components in one step.
pub(in crate::shell) fn picked(shell: &mut Shell, items: &[Sel], set: &Set) -> bool {
    let comps = super::generic_props::selected_components(&shell.session.project, items);
    if comps.is_empty() {
        return false;
    }
    let p = match &set.value {
        Value::String(text) if !text.trim().is_empty() => json!({"mpn": text.trim()}),
        Value::String(_) | Value::Null => json!({"clear": true}),
        picked => picked.clone(),
    };
    // Numbered parts go by designator so one call, and one undo, covers every sheet they are on.
    let mut names: Vec<String> = vec![];
    let mut ids: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
    for (sheet, id, c) in comps {
        if c.designator.ends_with('?') {
            ids.entry(sheet).or_default().push(id);
        } else if !names.iter().any(|d| d.eq_ignore_ascii_case(c.designator.as_str())) {
            names.push(c.designator.clone());
        }
    }
    if !names.is_empty() {
        let mut p = p.clone();
        p["designators"] = json!(names);
        shell.engine("sch.component.set_mpn", p);
    }
    for (sheet, ids) in ids {
        let mut p = p.clone();
        (p["sheet"], p["ids"]) = (json!(sheet), json!(ids));
        shell.engine("sch.component.set_mpn", p);
    }
    true
}
