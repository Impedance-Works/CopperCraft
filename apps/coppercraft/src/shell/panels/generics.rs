//! The Generic parts view of the Components panel: a row for each kind of part, the packages and
//! pinout chosen under the list, and what was used last.

use crate::shell::{Shell, panel_rows, part_rows, prop_rows as rows};
use super::generic_props::menu_line;
use super::components::{Do, Line, Listing, about, picture, source, symbol, trust};
use super::library::{default_value, fit};
use crate::shell::eco::view::bold;
use crate::shell::panel_rows::TEXT;
use coppercraft_engine::Session;
use coppercraft_parts::generics::{self, Choice, Generic};
use coppercraft_parts::{Filter, Part};
use egui::{Color32, Id, Response, Sense, Ui, vec2};
use solidcraft_theme::Tokens;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The library box's first choice, and the view that opens on it.
pub(super) const SCOPE: &str = "Generic parts";

/// The folders the Generic parts view starts with closed: every kind but the first, and the
/// Manufacturer parts group.
pub(super) fn default_closed() -> HashSet<String> {
    let mut kinds: Vec<String> = vec![];
    for g in generics::all() {
        if !kinds.iter().any(|k| k == &g.kind) {
            kinds.push(g.kind.clone());
        }
    }
    let mut closed: HashSet<String> = kinds.into_iter().skip(1).collect();
    closed.insert("Manufacturer parts".into());
    closed
}

/// What the Generic parts view has picked and chosen since the app started.
#[derive(Default)]
pub(super) struct State {
    /// The generic picked in the list.
    pub(super) picked: Option<String>,
    /// The package and pinout last used for each generic, by its name.
    remembered: HashMap<String, (String, String)>,
    /// The value to place each generic with, from a search or typed in the Value box, by its name.
    pub(super) values: HashMap<String, String>,
    /// The search text the package and value were last filled from.
    filled_for: String,
    /// What is typed to narrow a long package menu.
    package_filter: String,
}

/// The pinout to keep when a search or a person picks `package` for `g`; empty when the package
/// has more than one pinout and none of them is chosen.
fn kept_pinout(g: &Generic, state: &State, package: &str) -> String {
    let current = state.remembered.get(&g.name).map_or("", |r| r.1.as_str());
    let lines: Vec<&Choice> = g.choices.iter().filter(|c| c.package == package).collect();
    if lines.len() == 1 {
        lines[0].pinout.clone()
    } else if !current.is_empty() && lines.iter().any(|c| c.pinout == current) {
        current.to_string()
    } else {
        String::new()
    }
}

/// Fill each matched generic's package and value from `search`, once for each new search text.
/// True when the text changed to a new search that was filled from.
pub(super) fn fill_search(state: &mut State, search: &str) -> bool {
    if state.filled_for == search {
        return false;
    }
    state.filled_for = search.to_string();
    if search.trim().is_empty() {
        return false;
    }
    for found in generics::query::find(search) {
        let g = found.generic;
        if let Some(package) = found.package {
            let pinout = kept_pinout(g, state, &package);
            state.remembered.insert(g.name.clone(), (package, pinout));
        }
        if let Some(value) = found.value {
            state.values.insert(g.name.clone(), value);
        }
    }
    true
}

/// Each package of `g` with its pinout choices, in table order.
fn packages<'a>(g: &'a Generic) -> Vec<(&'a str, Vec<&'a Choice>)> {
    let mut out: Vec<(&'a str, Vec<&'a Choice>)> = vec![];
    for c in &g.choices {
        match out.iter_mut().find(|(p, _)| *p == c.package.as_str()) {
            Some((_, lines)) => lines.push(c),
            None => out.push((c.package.as_str(), vec![c])),
        }
    }
    out
}

/// The package names under a generic's row, each cut at its first bracket or comma and without
/// repeats. Three or more chip sizes in a row read "0201 to 2512".
fn package_words(g: &Generic) -> String {
    let mut short: Vec<&str> = vec![];
    for (name, _) in packages(g) {
        let word = name.split(['(', '[', ',']).next().unwrap_or(name).trim();
        if !word.is_empty() && !short.contains(&word) {
            short.push(word);
        }
    }
    let chips = short.iter().take_while(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit())).count();
    let range = (chips > 2).then(|| format!("{} to {}", short[0], short[chips - 1]));
    if let Some(range) = &range {
        short.splice(..chips, [range.as_str()]);
    }
    short.join(", ")
}

/// What is at the right of a generic's row: how many sizes, or packages, it comes in.
fn package_count(g: &Generic) -> String {
    let n = packages(g).len();
    let sizes = matches!(g.kind.as_str(), "Passives" | "LEDs");
    let word = if sizes {
        if n == 1 { "size" } else { "sizes" }
    } else if n == 1 {
        "package"
    } else {
        "packages"
    };
    format!("{n} {word}")
}

/// The newest component of `g` on any sheet, and the choice it is (None for a choose-later part).
fn sheet_choice(s: &Session, g: &Generic) -> Option<&'static Choice> {
    let mut newest: Option<(u64, Option<&'static Choice>)> = None;
    for sheet in &s.project.sheets {
        for item in &sheet.items {
            let coppercraft_model::sch::Kind::Component(c) = &item.kind else { continue };
            let Some((pg, choice)) = generics::of_part(&c.lib_ref) else { continue };
            if pg.name != g.name {
                continue;
            }
            if newest.as_ref().is_none_or(|(id, _)| item.id.0 > *id) {
                newest = Some((item.id.0, choice));
            }
        }
    }
    newest.and_then(|(_, choice)| choice)
}

/// The package, pinout and library part a generic places now.
struct Setup {
    package: String,
    multi: bool,
    selected: Option<&'static Choice>,
    part: Part,
    later: bool,
    choices: Vec<&'static Choice>,
}

fn setup(s: &Session, state: &State, g: &'static Generic) -> Option<Setup> {
    let pkgs = packages(g);
    if pkgs.is_empty() {
        return None;
    }
    let remembered = state.remembered.get(&g.name);
    let from_sheet = if remembered.is_none() { sheet_choice(s, g) } else { None };
    let package = remembered
        .and_then(|r| pkgs.iter().find(|(p, _)| *p == r.0.as_str()).map(|(p, _)| *p))
        .or_else(|| from_sheet.and_then(|c| pkgs.iter().find(|(p, _)| *p == c.package.as_str()).map(|(p, _)| *p)))
        .or_else(|| pkgs.iter().find(|(p, _)| *p == "0603 (1608 metric)").map(|(p, _)| *p))
        .or_else(|| pkgs.first().map(|(p, _)| *p))?;
    let (_, lines) = pkgs.iter().find(|(p, _)| *p == package)?;
    let by_pin = |pin: &str| lines.iter().copied().find(|c| c.pinout == pin);
    let selected = if lines.len() == 1 {
        Some(lines[0])
    } else {
        remembered.and_then(|r| by_pin(&r.1)).or_else(|| from_sheet.and_then(|c| by_pin(&c.pinout)))
    };
    let part_id = match selected {
        Some(c) => c.part.clone(),
        None => g.later.clone()?,
    };
    let part = s.library.get(&part_id)?.clone();
    Some(Setup { package: package.to_string(), multi: lines.len() > 1, selected, part, later: selected.is_none(), choices: lines.clone() })
}

/// The library part id a generic would place now.
pub(super) fn chosen_id(s: &Session, state: &State, g: &'static Generic) -> Option<String> {
    setup(s, state, g).map(|s| s.part.id)
}

/// Remember the part placed, so the next generic of its kind starts at its package and pinout.
pub(super) fn remember_placed(s: &Session, state: &mut State, id: &str) {
    let Some((g, choice)) = generics::of_part(id) else { return };
    let pair = match choice {
        Some(c) => (c.package.clone(), c.pinout.clone()),
        None => match setup(s, state, g) {
            Some(su) => (su.package, String::new()),
            None => return,
        },
    };
    state.remembered.insert(g.name.clone(), pair);
}

/// The line under a generic's name: when the search names its package or value, the package and
/// value it will place; otherwise its package words.
pub(super) fn row_under(s: &Session, state: &State, g: &Generic, search: &str) -> String {
    let Some(found) = generics::query::find(search).into_iter().find(|f| f.generic.name == g.name) else { return package_words(g) };
    if found.package.is_none() && found.value.is_none() {
        return package_words(g);
    }
    let Some(su) = setup(s, state, g) else { return package_words(g) };
    let value = match state.values.get(&g.name) {
        Some(v) => v.clone(),
        None => default_value(&su.part),
    };
    if value.is_empty() { su.package } else { format!("{}, {}", su.package, value) }
}

/// A generic's row in the list: its name, the line under it and how many packages it has at the right.
pub(super) fn row(ui: &mut Ui, g: &Generic, under: &str, selected: bool, id: Id) -> Response {
    let right = package_count(g);
    let drawing = part_rows::Drawing::of(g.name.as_str());
    let ink = Tokens::get().text_dim;
    part_rows::PartRow { drawing, name: &g.name, under, right: (&right, ink), selected }.show(ui, id)
        .on_hover_text("Double-click it or drag it onto the sheet to place it.")
}

/// The lines of the Generic parts view: generics first, then the parts in their folders.
pub(super) fn listing(s: &Session, search: &str, filter: &Filter, shut: &HashSet<String>, pick: Option<&str>, gpick: Option<&str>) -> Listing {
    let mine = super::components::mine(s);
    let parts = &s.library.parts;
    let typed = !search.trim().is_empty();
    let mut found_generics: Vec<&'static Generic> = generics::search(search);
    if !filter.is_empty() {
        found_generics.retain(|g| {
            g.choices.iter().any(|c| s.library.get(&c.part).is_some_and(|p| filter.accepts(p)))
                || g.later.as_deref().is_some_and(|id| s.library.get(id).is_some_and(|p| filter.accepts(p)))
        });
    }
    let single: Vec<usize> = s
        .library
        .hits_filtered(search, filter)
        .into_iter()
        .filter(|&i| {
            let id = parts[i].id.as_str();
            if source(s, &mine, id) == "Built-in" {
                generics::of_part(id).is_none() && !generics::is_single_value(&parts[i])
            } else {
                true
            }
        })
        .collect();
    let groups = single_groups(s, &mine, &single, parts);
    let mut out = Listing {
        total: single.len(),
        generics: found_generics.len(),
        first: single.first().map(|&i| parts[i].id.clone()),
        first_generic: found_generics.first().map(|g| g.name.clone()),
        picked: single.iter().any(|&i| Some(parts[i].id.as_str()) == pick),
        generic_picked: found_generics.iter().any(|g| Some(g.name.as_str()) == gpick),
        part_groups: groups.iter().map(|(name, inside)| (name.clone(), inside.len())).collect(),
        ..Default::default()
    };
    let mut add = |line: Line| {
        let high = if matches!(line, Line::Part(_) | Line::Generic(_)) { part_rows::HIGH } else { super::components::FOLDER };
        out.lines.push((out.high, line));
        out.high += high;
    };
    if typed {
        for g in &found_generics {
            add(Line::Generic(g.name.clone()));
        }
        for (name, inside) in groups {
            add(Line::Folder { name, count: inside.len(), open: true });
            for i in inside {
                add(Line::Part(i));
            }
        }
    } else {
        let mut kinds: Vec<(String, Vec<&'static Generic>)> = vec![];
        for g in &found_generics {
            match kinds.iter_mut().find(|(k, _)| *k == g.kind) {
                Some((_, inside)) => inside.push(*g),
                None => kinds.push((g.kind.clone(), vec![*g])),
            }
        }
        let first_kind = kinds.first().map(|(k, _)| k.clone());
        let table_first = generics::all().first().map(|g| g.kind.as_str());
        for (kind, inside) in kinds {
            let open = (first_kind.as_deref() == Some(kind.as_str()) && Some(kind.as_str()) != table_first) || !shut.contains(&kind);
            add(Line::Folder { name: kind, count: inside.len(), open });
            if open {
                for g in inside {
                    add(Line::Generic(g.name.clone()));
                }
            }
        }
        for (name, inside) in groups {
            let open = !shut.contains(&name);
            add(Line::Folder { name, count: inside.len(), open });
            if open {
                for i in inside {
                    add(Line::Part(i));
                }
            }
        }
    }
    out
}

/// The single parts of the Generic parts view in their folders: the project's, each added
/// library's and last the built-in manufacturer parts.
fn single_groups(s: &Session, mine: &HashSet<&str>, indices: &[usize], parts: &[Part]) -> Vec<(String, Vec<usize>)> {
    let (mut project, mut manufacturer) = (vec![], vec![]);
    let mut libs: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for &i in indices {
        match source(s, mine, &parts[i].id) {
            "Project" => project.push(i),
            "Built-in" => manufacturer.push(i),
            name => libs.entry(name.to_string()).or_default().push(i),
        }
    }
    let mut out = vec![];
    if !project.is_empty() {
        out.push(("Project".to_string(), project));
    }
    out.extend(libs);
    if !manufacturer.is_empty() {
        out.push(("Manufacturer parts".to_string(), manufacturer));
    }
    out
}

/// The count line over the Generic parts list.
pub(super) fn count(found: &Listing, typed: bool) -> String {
    if !typed {
        return if found.generics == 1 { "1 generic part".into() } else { format!("{} generic parts", found.generics) };
    }
    let mut parts: Vec<String> = vec![];
    if found.generics > 0 {
        parts.push(format!("{} generic{}", found.generics, if found.generics == 1 { "" } else { "s" }));
    }
    for (name, n) in &found.part_groups {
        if *n == 0 {
            continue;
        }
        let label = match name.as_str() {
            "Project" => "project",
            "Manufacturer parts" => "manufacturer",
            other => other,
        };
        parts.push(format!("{n} {label} part{}", if *n == 1 { "" } else { "s" }));
    }
    if parts.is_empty() { "No parts".into() } else { parts.join(", ") }
}

fn equal_footprint<'a>(s: &Session, choices: &[&'a Choice]) -> Option<&'a Choice> {
    let first = *choices.first()?;
    let fp = &s.library.get(&first.part)?.footprint;
    choices.iter().all(|c| s.library.get(&c.part).is_some_and(|p| &p.footprint == fp)).then_some(first)
}

fn package_menu(ui: &mut Ui, width: f32, now: &str, names: &[&str], filter: &mut String) -> Option<String> {
    let mut picked = None;
    rows::dropdown(ui, width, now, |ui| {
        if names.len() > 20 {
            rows::entry(ui, vec2(ui.available_width().max(180.0), 30.0), filter, "Narrow the packages", false);
        }
        let needle = filter.trim().to_lowercase();
        for name in names {
            if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                continue;
            }
            if ui.selectable_label(*name == now, *name).clicked() {
                picked = Some((*name).to_string());
            }
        }
    });
    if picked.is_some() {
        filter.clear();
    }
    picked
}

fn pinout_menu(ui: &mut Ui, width: f32, now: Option<&str>, choices: &[&Choice]) -> Option<String> {
    let mut picked = None;
    let t = Tokens::get();
    let ink = if now.is_none() { panel_rows::warn_ink(&t) } else { t.text };
    let text = now.unwrap_or("Choose a pinout");
    rows::dropdown_ink(ui, width, text, ink, |ui| {
        for c in choices {
            if menu_line(ui, now == Some(c.pinout.as_str()), &c.pinout, &c.source).clicked() {
                picked = Some(c.pinout.clone());
            }
        }
        ui.separator();
        if ui.selectable_label(false, egui::RichText::new("Choose later").weak()).on_hover_text("Place the symbol now with no footprint, and choose before the board").clicked() {
            picked = Some(String::new());
        }
    });
    picked
}

impl Shell {
    /// The picked generic's details: its name and Place, its pictures, and the package, pinout
    /// and value boxes, then the Details and Where used folds.
    pub(super) fn comps_generic_details(&mut self, ui: &mut Ui, name: &str, act: &mut Option<Do>) {
        let Some(g) = generics::by_name(name) else { return };
        let Some(su) = setup(&self.session, &self.pn.generic, g) else { return };
        let library = self.comps_seen();
        let Some(picked) = self.comps_picked_for(su.part.id.clone(), library) else { return };
        let from_fp = if su.later { equal_footprint(&self.session, &su.choices) } else { None };
        let (fp_pick, show_fp) = if su.later {
            match from_fp.and_then(|c| self.comps_picked_for(c.part.clone(), library)) {
                Some(fp) => (fp, true),
                None => (picked.clone(), false),
            }
        } else {
            (picked.clone(), !picked.part.footprint.name.is_empty())
        };
        let fp_name = if show_fp { fp_pick.part.footprint.name.clone() } else { "No footprint".to_string() };
        let board = self.board_index().is_some();
        let pkgs = packages(g);
        let names: Vec<&str> = pkgs.iter().map(|(p, _)| *p).collect();
        let mut filter = std::mem::take(&mut self.pn.generic.package_filter);
        let (mut want_pkg, mut want_pin) = (None, None);
        rows::section(ui, |ui| {
            if part_rows::beside(ui, |ui| rows::primary(ui, "Place", "Then click on the sheet to drop it. Space turns it, Esc stops."), |ui, wide| {
                let (r, _) = ui.allocate_exact_size(vec2(wide, 32.0), Sense::hover());
                rows::write_font(ui, r, r.left(), &g.name, bold(ui, TEXT), Tokens::get().text, wide);
            }) {
                *act = Some(Do::Place(su.part.id.clone()));
            }
            let wide = (ui.available_width() - 8.0) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let t = Tokens::get();
                if picture(ui, wide, t.control_fill, "Symbol", "Double-click to edit the symbol", |painter, r| symbol(painter, r, &picked.part.symbol, picked.symbol, crate::view::DRAWN_BLUE)) {
                    *act = Some(Do::Edit(picked.part.id.clone()));
                }
                if picture(ui, wide, Color32::from_rgb(0x10, 0x14, 0x1c), &fp_name, &format!("{fp_name}\nDouble-click to edit the footprint"), |painter, r| {
                    if show_fp && let Some((extent, land)) = &fp_pick.land {
                        land.draw(painter, &fit(r, *extent), Default::default());
                    }
                }) {
                    *act = Some(Do::Footprint(fp_pick.part.id.clone()));
                }
            });
            if let Some(pkg) = rows::row(ui, "Package", "The package the part goes on", |ui| package_menu(ui, ui.available_width(), &su.package, &names, &mut filter)) {
                want_pkg = Some(pkg);
            }
            if su.multi {
                if let Some(pin) = rows::row(ui, "Pinout", "The pinout from the datasheet of the part you will buy", |ui| {
                    pinout_menu(ui, ui.available_width(), su.selected.map(|c| c.pinout.as_str()), &su.choices)
                }) {
                    want_pin = Some(pin);
                }
                if su.selected.is_none() {
                    rows::note(ui, &format!("Manufacturers number {} differently. Choose the one in your datasheet, or place it now and choose later.", su.package));
                }
            }
            if !board {
                self.comps_value(ui, &picked.part);
            }
        });
        self.pn.generic.package_filter = filter;
        if let Some(pkg) = want_pkg {
            self.generic_pick_package(g, &su.part.id, &pkg);
        } else if let Some(pin) = want_pin {
            self.generic_pick_pinout(g, &su.part.id, &pin);
        }
        let (badge, ink, _) = trust(&picked.part);
        if rows::fold_in(ui, "Details", (badge, ink), self.pn.comps.details).clicked() {
            self.pn.comps.details ^= true;
        }
        if self.pn.comps.details {
            let pinout_from = su.selected.map(|c| c.source.as_str()).filter(|s| !s.is_empty());
            rows::fold_body(ui, |ui| about(ui, picked.as_ref(), act, pinout_from));
        }
        self.comps_used_where(ui, format!("generic:{}", g.name), act, |lib_ref| generics::of_part(lib_ref).is_some_and(|(pg, _)| pg.name == g.name));
    }

    fn generic_pick_package(&mut self, g: &'static Generic, old_id: &str, package: &str) {
        let search = self.opts.search.clone();
        fill_search(&mut self.pn.generic, &search);
        let pkgs = packages(g);
        let Some((_, lines)) = pkgs.iter().find(|(p, _)| *p == package) else { return };
        let current = setup(&self.session, &self.pn.generic, g).map_or(String::new(), |su| match su.selected {
            Some(c) => c.pinout.clone(),
            None => String::new(),
        });
        let pinout = if lines.len() == 1 {
            lines[0].pinout.clone()
        } else if !current.is_empty() && lines.iter().any(|c| c.pinout == current) {
            current
        } else {
            String::new()
        };
        self.pn.generic.remembered.insert(g.name.clone(), (package.to_string(), pinout));
        if let Some(new_id) = chosen_id(&self.session, &self.pn.generic, g) {
            self.comps_part_swapped(&g.name, old_id, &new_id);
        }
    }

    fn generic_pick_pinout(&mut self, g: &'static Generic, old_id: &str, pinout: &str) {
        let search = self.opts.search.clone();
        fill_search(&mut self.pn.generic, &search);
        let Some(su) = setup(&self.session, &self.pn.generic, g) else { return };
        self.pn.generic.remembered.insert(g.name.clone(), (su.package, pinout.to_string()));
        if let Some(new_id) = chosen_id(&self.session, &self.pn.generic, g) {
            self.comps_part_swapped(&g.name, old_id, &new_id);
        }
    }
}

#[cfg(test)]
mod tests;
