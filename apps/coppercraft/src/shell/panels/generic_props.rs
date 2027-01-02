//! Package and pinout rows for a generic part in Properties, and choosing them.

use crate::shell::panel_rows;
use crate::shell::prop_rows as rows;
use crate::shell::props::view::View;
use crate::shell::props::{Ed, Field, Lists, Of, Set};
use crate::shell::Shell;
use coppercraft_engine::Sel;
use coppercraft_model::Project;
use coppercraft_model::sch;
use coppercraft_parts::generics::{self, Choice, Generic};
use egui::{Role as WidgetType, Sense, Stroke, Ui, WidgetInfo};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

pub(in crate::shell) const CHOOSE_PACKAGE: &str = "Choose a package";
pub(in crate::shell) const CHOOSE_PINOUT: &str = "Choose a pinout";
const LATER_NOTE: &str = "Choose the package and pinout in the datasheet of the part you will buy. It cannot go on the board before that.";

/// The package and pinout a generic part shows now.
pub(in crate::shell) fn shown(generic: &Generic, choice: Option<&Choice>) -> (String, Option<String>) {
    match choice {
        None => (CHOOSE_PACKAGE.into(), None),
        Some(c) => (c.package.clone(), (pinout_count(generic, &c.package) > 1).then(|| c.pinout.clone())),
    }
}

fn pinout_count(generic: &Generic, package: &str) -> usize {
    generic.choices.iter().filter(|c| c.package == package).count()
}

fn packages(generic: &Generic) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = vec![];
    for c in &generic.choices {
        if !out.iter().any(|(p, _)| p == &c.package) {
            out.push((c.package.clone(), json!(c.package)));
        }
    }
    out
}

fn pinouts(generic: &Generic, package: &str) -> (Vec<(String, Value)>, Vec<String>) {
    let (mut out, mut tips) = (vec![], vec![]);
    if pinout_count(generic, package) < 2 {
        return (out, tips);
    }
    for c in generic.choices.iter().filter(|c| c.package == package) {
        if !out.iter().any(|(p, _)| p == &c.pinout) {
            out.push((c.pinout.clone(), json!(c.pinout)));
            tips.push(c.source.clone());
        }
    }
    (out, tips)
}

pub(super) fn selected_components<'a>(p: &'a Project, items: &[Sel]) -> Vec<(usize, u64, &'a sch::Component)> {
    let mut out: Vec<(usize, u64, &'a sch::Component)> = vec![];
    for &s in items {
        let Sel::Sheet { sheet, id } = s else { continue };
        let Some(item) = p.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id.0 == id)) else { continue };
        if let sch::Kind::Component(c) = &item.kind {
            out.push((sheet, id, c));
        }
    }
    out
}

fn common_package(comps: &[(usize, u64, &sch::Component)]) -> Option<String> {
    let mut out: Option<String> = None;
    for &(_, _, c) in comps {
        let (_, choice) = generics::of_part(&c.lib_ref)?;
        let package = choice?.package.clone();
        match &out {
            None => out = Some(package),
            Some(pkg) if pkg != &package => return None,
            _ => {}
        }
    }
    out
}

fn common_pinout(comps: &[(usize, u64, &sch::Component)]) -> Option<String> {
    let mut out: Option<String> = None;
    for &(_, _, c) in comps {
        let pinout = generics::of_part(&c.lib_ref).map_or("", |(_, ch)| ch.map_or("", |c| c.pinout.as_str())).to_string();
        match &out {
            None => out = Some(pinout),
            Some(pin) if pin != &pinout => return None,
            _ => {}
        }
    }
    out
}

fn strip_rows(v: &mut View) {
    for grp in v.groups.iter_mut().filter(|g| g.one == "Component") {
        grp.rows.retain(|r| r.prop != "package" && r.prop != "pinout");
    }
}

fn board_note(shell: &Shell, sel: Sel, c: &sch::Component, generic: &Generic) -> Option<String> {
    let asked = c.footprints.first().cloned().filter(|n| !n.is_empty())
        .or_else(|| shell.session.library.get(&c.lib_ref).map(|p| p.footprint.name.clone()).filter(|n| !n.is_empty()))?;
    for other in crate::shell::cross::counterparts(&shell.session.project, &[sel]) {
        let Sel::Board { board, id } = other else { continue };
        let Some(bc) = shell.session.project.boards.get(board).and_then(|b| b.components.iter().find(|x| x.id.0 == id)) else { continue };
        if bc.footprint.name.is_empty() || bc.footprint.name.eq_ignore_ascii_case(&asked) {
            continue;
        }
        let package = generic.choices.iter().find_map(|ch| {
            let fp = shell.session.library.get(&ch.part)?;
            fp.footprint.name.eq_ignore_ascii_case(&bc.footprint.name).then(|| ch.package.clone())
        }).unwrap_or_else(|| bc.footprint.name.clone());
        return Some(format!("The board still has {package}. It changes at the next Update PCB."));
    }
    None
}

/// Fill the package, pinout and MPN lists and notes of a sheet selection.
pub(in crate::shell) fn finish_sheet(shell: &mut Shell, v: &mut View, sel: &[Sel]) {
    super::mpn_row::finish_sheet(shell, v, sel);
    let comps = selected_components(&shell.session.project, sel);
    if comps.is_empty() {
        return;
    }
    let Some((generic, _)) = generics::of_part(&comps[0].2.lib_ref) else { strip_rows(v); return };
    if comps.iter().any(|&(_, _, c)| generics::of_part(&c.lib_ref).is_none_or(|(g, _)| g.name != generic.name)) {
        strip_rows(v);
        return;
    }
    v.lists.packages = packages(generic);
    let pending = shell.pn.generic_pick.as_deref();
    if let Some(pkg) = pending {
        let multi = pinout_count(generic, pkg) > 1;
        for grp in v.groups.iter_mut().filter(|g| g.one == "Component") {
            let Some(at) = grp.rows.iter().position(|r| r.prop == "package") else { continue };
            grp.rows[at].now = pkg.to_string();
            if multi {
                match grp.rows.iter_mut().find(|r| r.prop == "pinout") {
                    Some(row) => row.now = CHOOSE_PINOUT.to_string(),
                    None => {
                        let section = grp.rows[at].section;
                        grp.rows.insert(at + 1, Field { section, label: "Pinout".into(), prop: "pinout".into(), ed: Ed::From(Of::Pinout), now: CHOOSE_PINOUT.into(), choices: vec![] });
                    }
                }
            } else {
                grp.rows.retain(|r| r.prop != "pinout");
            }
        }
        (v.lists.pinouts, v.lists.pinout_tips) = pinouts(generic, pkg);
    } else if let Some(pkg) = common_package(&comps) {
        (v.lists.pinouts, v.lists.pinout_tips) = pinouts(generic, &pkg);
    } else {
        // Parts in different packages share no pinout list: choosing a package comes first.
        for grp in v.groups.iter_mut().filter(|g| g.one == "Component") {
            grp.rows.retain(|r| r.prop != "pinout");
        }
    }
    if let [Sel::Sheet { sheet, id }] = *sel && comps.len() == 1 {
        let c = comps[0].2;
        if generics::of_part(&c.lib_ref).is_some_and(|(_, ch)| ch.is_none()) {
            v.notes.push(("package", LATER_NOTE.into()));
        }
        if let Some(note) = board_note(shell, Sel::Sheet { sheet, id }, c, generic) {
            v.notes.push(("package", note));
        }
    }
}

/// A package or pinout line with its datasheet as the hover text, and amber when still to choose.
pub(in crate::shell) fn choice_row(ui: &mut Ui, label: &str, tip: &str, shown: &str, of: Of, lists: &Lists) -> Option<Value> {
    let (list, tips) = match of {
        Of::Package => (&lists.packages, None),
        Of::Pinout => (&lists.pinouts, Some(lists.pinout_tips.as_slice())),
        _ => return None,
    };
    let amber = matches!(shown, CHOOSE_PACKAGE | CHOOSE_PINOUT);
    let mut out = None;
    rows::row(ui, label, tip, |ui| {
        let width = ui.available_width();
        if amber {
            let r = amber_opener(ui, width, shown);
            egui::Popup::menu(&r).show(|ui| {
                ui.set_min_width(width);
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| options(ui, list, tips, shown, &mut out));
            });
        } else {
            rows::dropdown(ui, width, shown, |ui| options(ui, list, tips, shown, &mut out));
        }
    });
    out
}

/// A pinout's source in a few words for its menu line: `onsemi style 21`, `TI LM1117`.
fn short_source(source: &str) -> String {
    let company = source.split(' ').next().unwrap_or("");
    match source.rsplit_once(", ") {
        Some((_, style)) if style.starts_with("style ") => format!("{company} {style}"),
        _ => source.split(',').next().unwrap_or("").to_string(),
    }
}

/// A line of a package or pinout menu, with where a pinout comes from at its right.
pub(in crate::shell) fn menu_line(ui: &mut Ui, on: bool, name: &str, source: &str) -> egui::Response {
    if source.is_empty() {
        return ui.selectable_label(on, name);
    }
    ui.add(egui::Button::selectable(on, name).shortcut_text(egui::RichText::new(short_source(source)).weak())).on_hover_text(source)
}

fn options(ui: &mut Ui, list: &[(String, Value)], tips: Option<&[String]>, shown: &str, out: &mut Option<Value>) {
    for (i, (name, value)) in list.iter().enumerate() {
        let tip = tips.and_then(|t| t.get(i)).map_or("", String::as_str);
        if menu_line(ui, name == shown, name, tip).clicked() && name != shown {
            *out = Some(value.clone());
        }
    }
}

fn amber_opener(ui: &mut Ui, width: f32, now: &str) -> egui::Response {
    let t = Tokens::get();
    let ink = panel_rows::warn_ink(&t);
    let (rect, r) = ui.allocate_exact_size(egui::vec2(width, rows::CONTROL), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, true, now));
    let edge = if r.hovered() || r.has_focus() { t.accent } else { t.control_border };
    ui.painter().rect(rect, 6.0, t.control_fill, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    rows::write_font(ui, rect, rect.left() + 11.0, now, egui::FontId::proportional(rows::text_size(ui)), ink, width - 36.0);
    panel_rows::arrow(ui.painter(), egui::pos2(rect.right() - 16.0, rect.center().y), true, t.text);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn run(shell: &mut Shell, comps: &[(usize, u64, String)], package: Option<&str>, pinout: Option<&str>) -> Option<Value> {
    let mut p = serde_json::Map::new();
    let same_sheet = comps.iter().all(|(s, _, _)| *s == comps[0].0);
    if same_sheet {
        p.insert("sheet".into(), json!(comps[0].0));
        p.insert("ids".into(), json!(comps.iter().map(|(_, id, _)| *id).collect::<Vec<_>>()));
    } else {
        let mut names: Vec<String> = vec![];
        for (_, _, name) in comps {
            if !names.iter().any(|d| d.eq_ignore_ascii_case(name)) {
                names.push(name.clone());
            }
        }
        p.insert("designators".into(), json!(names));
    }
    if let Some(pkg) = package {
        p.insert("package".into(), json!(pkg));
    }
    if let Some(pin) = pinout {
        p.insert("pinout".into(), json!(pin));
    }
    shell.engine("sch.component.set_package", Value::Object(p))
}

/// Pick a package or pinout for the generic components in `items`. False when this was not one.
pub(in crate::shell) fn picked(shell: &mut Shell, items: &[Sel], set: &Set) -> bool {
    if set.prop == "mpn" {
        return super::mpn_row::picked(shell, items, set);
    }
    if !matches!(set.prop.as_str(), "package" | "pinout") {
        return false;
    }
    let comps = selected_components(&shell.session.project, items);
    if comps.is_empty() || comps.len() != items.len() {
        return false;
    }
    let Some((generic, _)) = generics::of_part(&comps[0].2.lib_ref) else { return false };
    if comps.iter().any(|&(_, _, c)| generics::of_part(&c.lib_ref).is_none_or(|(g, _)| g.name != generic.name)) {
        return false;
    }
    let Some(text) = set.value.as_str() else { return true };
    let (present, common) = (common_pinout(&comps), common_package(&comps));
    let comps: Vec<(usize, u64, String)> = comps.iter().map(|&(sheet, id, c)| (sheet, id, c.designator.clone())).collect();
    match set.prop.as_str() {
        "package" => {
            let choices: Vec<&Choice> = generic.choices.iter().filter(|c| c.package == text).collect();
            if choices.len() > 1 && !present.as_deref().is_some_and(|p| choices.iter().any(|c| c.pinout == p)) {
                shell.pn.generic_pick = Some(text.to_string());
                return true;
            }
            shell.pn.generic_pick = None;
            run(shell, &comps, Some(text), None);
        }
        "pinout" => {
            let package = shell.pn.generic_pick.clone().or(common);
            if run(shell, &comps, package.as_deref(), Some(text)).is_some() {
                shell.pn.generic_pick = None;
            }
        }
        _ => return false,
    }
    true
}
