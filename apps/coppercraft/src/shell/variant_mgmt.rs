//! Project > Variants, laid out as Altium's Variant Management: the parts at the top with a column
//! for each variant, and the parameters of the chosen part below. An empty cell is the base design.
//! The changes are made on a copy of the design and go into it as one step with OK.

use super::Shell;
use super::bom_table::{Bill, Filter, Look, Table, count, rest, square};
use super::dialog::{Kept, Part, Popup, Size, button, button_when, either_or, field, keep_focus, main_button, problem, search, take_enter};
use coppercraft_connect::{channels, variants};
use coppercraft_engine::{Session, commands::unconfirmed_footprints};
use coppercraft_model::order::{fill_order, order_field};
use coppercraft_model::{Param, Variant, designator_key, param, params};
use egui::{Align, Layout, Rect, RichText, Ui, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

/// The columns before the variants': of the parts, and of the parameters.
const PARTS: usize = 3;
const PARAMS: usize = 2;
/// The mark of a part that some variant changes.
const VARIED: &str = "varied";

/// The window, when it is open.
#[derive(Default)]
pub struct State(Option<Box<Open>>);

struct Open {
    draft: Option<Draft>,
    model: Kept<Key, Rc<Model>>,
    params: Kept<(Key, Option<String>), Option<Rc<Bill>>>,
    tables: [Table; 2],
    /// The variant and the part that are chosen.
    variant: usize,
    part: Option<String>,
    search: String,
    varied: bool,
    typing: Option<Typing>,
    asked: Asked,
    /// Why the last change was not made.
    refused: Option<String>,
}

/// Edits and project of the design, and how many changes are made on the copy.
type Key = (u64, u64, usize);

/// The copy of the design the changes are made on, and the changes as `project.variant.update` takes them.
struct Draft {
    session: Session,
    log: Vec<Value>,
    from: (u64, u64),
}

/// A parameter being given another value in the chosen variant.
struct Typing {
    name: String,
    text: String,
    was: String,
    new: bool,
}

/// The window over this one.
#[derive(Default)]
enum Asked {
    #[default]
    Nothing,
    Name(Naming),
    Alternate(Box<Finding>),
}

/// Add Variant, and Edit Variant of the one called `of`.
struct Naming {
    of: Option<String>,
    name: String,
    from: Option<String>,
    current: bool,
}

/// Choosing the library part to fit instead.
#[derive(Default)]
struct Finding {
    search: String,
    /// The footprint of the part itself, and whether only parts with it are listed.
    footprint: String,
    same: bool,
    found: Kept<(String, bool), Rc<Bill>>,
    table: Table,
    chosen: Option<usize>,
}

/// What the tables show of the design.
struct Model {
    bill: Rc<Bill>,
    /// The variants by the designators of the sheets, and what is wrong with their alternates.
    views: Vec<Variant>,
    wrong: Vec<BTreeMap<String, String>>,
    /// The parameters and the footprint of each part itself.
    own: BTreeMap<String, (Vec<Param>, String)>,
}

/// Parameter `name`, with `=Other` followed.
fn read<'a>(of: &'a [Param], name: &str) -> &'a str {
    let v = param(of, name).unwrap_or_default();
    params::reference_name(v).and_then(|n| param(of, n)).unwrap_or(v)
}

/// The headings `first`, then the variants with the active one marked.
fn headings(first: &[&str], views: &[Variant]) -> Vec<String> {
    let variant = |v: &Variant| if v.active { format!("{} (current)", v.name) } else { v.name.clone() };
    first.iter().map(|s| s.to_string()).chain(views.iter().map(variant)).collect()
}

/// What the cell of part `d` says of variant `v`; nothing when it is as the base design.
fn cell(v: &Variant, wrong: &BTreeMap<String, String>, d: &str, own: &[Param]) -> Option<(String, Look)> {
    if v.not_fitted.iter().any(|n| n == d) {
        return Some(("Not Fitted".into(), Look::Dim));
    }
    let mpn = v.value(d, "MPN");
    if let Some(id) = v.alternate(d) {
        return Some((mpn.unwrap_or(id).into(), if wrong.contains_key(d) { Look::Error } else { Look::Changed }));
    }
    // A variant can hold the value the part has by itself.
    let new = |v: &&str| !own.iter().any(|q| q.value == *v);
    let first = || v.overrides.iter().filter(|(n, q)| n == d && read(own, &q.name) != q.value).map(|(_, q)| q.value.as_str()).find(|v| !v.is_empty());
    let said = v.shown_value(d, own).filter(new).or(mpn.filter(new)).or_else(first)?;
    Some((said.into(), Look::Changed))
}

impl Model {
    fn new(s: &Session) -> Model {
        let p = &s.project;
        let design = channels::parts(p);
        let index = variants::Index::new(&design);
        let views: Vec<Variant> = p.variants.iter().map(|v| index.view(p, v, None)).collect();
        let wrong = views.iter().map(|v| unconfirmed_footprints(s, v)).collect::<Vec<_>>();
        let mut own = BTreeMap::new();
        let mut rows: Vec<Vec<String>> = vec![];
        let mut add = |d: &str, comment: String, description: &str, params: &[Param], footprint: String| {
            if !own.contains_key(d) {
                own.insert(d.to_string(), (params.to_vec(), footprint));
                rows.push(vec![d.into(), comment.replace('\n', " "), description.replace('\n', " ")]);
            }
        };
        for (_, c) in design.project.sch_components() {
            let named = c.footprints.first().map(|f| f.trim()).filter(|f| !f.is_empty());
            let footprint = named.or_else(|| s.library.get(&c.lib_ref).map(|p| p.footprint.name.as_str())).unwrap_or_default();
            add(&c.designator, params::comment(c).unwrap_or_default(), &c.description, &c.params, footprint.into());
        }
        for c in p.boards.iter().flat_map(|b| &b.components).filter(|c| c.part.is_empty()) {
            let value = ["Comment", "Value"].iter().map(|n| read(&c.params, n)).find(|v| !v.is_empty());
            add(&c.designator, value.unwrap_or_default().into(), param(&c.params, "Description").unwrap_or_default(), &c.params, c.footprint.name.clone());
        }
        rows.sort_by_cached_key(|r| designator_key(&r[0]));
        let changed: Vec<HashSet<&str>> = views.iter().map(|v| v.not_fitted.iter().chain(v.overrides.iter().map(|(d, _)| d)).map(String::as_str).collect()).collect();
        let rows = rows.into_iter().map(|mut row| {
            let mut looks = vec![];
            for (i, v) in views.iter().enumerate() {
                let said = changed[i].contains(row[0].as_str()).then(|| cell(v, &wrong[i], &row[0], &own[&row[0]].0)).flatten();
                looks.extend(said.as_ref().map(|s| (PARTS + i, s.1)));
                row.push(said.map(|s| s.0).unwrap_or_default());
            }
            (row, looks)
        });
        let mut bill = Bill::plain(headings(&["Designator", "Comment", "Description"], &views), rows);
        for l in bill.lines.iter_mut().filter(|l| !l.looks.is_empty()) {
            l.problems.push(VARIED.into());
        }
        Model { bill: Rc::new(bill), views, wrong, own }
    }

    /// The parameters of part `d`: its own, and what each variant makes of them.
    fn params(&self, d: &str) -> Option<Bill> {
        let mut own = self.own.get(d)?.0.clone();
        fill_order(&mut own);
        let mut names: Vec<&str> = own.iter().map(|q| q.name.as_str()).collect();
        let given = self.views.iter().flat_map(|v| &v.overrides).filter(|(n, _)| n == d).map(|(_, q)| q.name.as_str());
        let value = if names.iter().any(|n| n.eq_ignore_ascii_case("Value") || n.eq_ignore_ascii_case("Comment")) { None } else { Some("Comment") };
        for n in given.chain(value).chain(["MPN", "Supplier PN"]) {
            if !names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                names.push(n);
            }
        }
        // What the alternate is stands above the table, and Verified is worked out from it.
        names.retain(|n| !n.starts_with('_') && !["Verified", "LibReference"].iter().any(|x| x.eq_ignore_ascii_case(n)));
        let first = ["Comment", "Value", "MPN", "Manufacturer", "Supplier PN", "Supplier", "LCSC"];
        names.sort_by_key(|n| first.iter().position(|f| f.eq_ignore_ascii_case(n)).unwrap_or(first.len()));
        let built: Vec<Option<Vec<Param>>> = self.views.iter().map(|v| {
            let mut p = own.clone();
            v.apply(d, &mut p);
            fill_order(&mut p);
            (!v.not_fitted.iter().any(|n| n == d)).then_some(p)
        }).collect();
        let rows = names.into_iter().map(|n| {
            let was = read(&own, n);
            let mut row = vec![n.to_string(), was.replace('\n', " ")];
            let mut looks = vec![(1, Look::Dim)];
            for (i, p) in built.iter().enumerate() {
                let now = p.as_ref().map_or(was, |p| read(p, n));
                let alternate = p.is_some() && self.views[i].alternate(d).is_some();
                let has = |f: &str| p.as_ref().is_some_and(|p| !read(p, f).is_empty());
                let missing = alternate && now.is_empty() && match order_field(n).map(|f| f.0) {
                    Some("MPN") => n.eq_ignore_ascii_case("MPN"),
                    Some("Supplier PN") => !has("LCSC"),
                    _ => false,
                };
                let (said, look) = match now {
                    _ if missing => ("None", Look::Missing),
                    _ if now == was => ("", Look::Dim),
                    "" => ("None", Look::Dim),
                    _ => (now, Look::Changed),
                };
                looks.push((PARAMS + i, look));
                row.push(said.replace('\n', " "));
            }
            (row, looks)
        });
        Some(Bill::plain(headings(&["Parameter Name", "Original Value"], &self.views), rows))
    }

    /// "Lite: 2 not fitted, 1 alternate."
    fn summary(&self, i: usize) -> Option<String> {
        let v = self.views.get(i)?;
        let on: BTreeMap<&str, bool> = v.overrides.iter().map(|(d, _)| d.as_str()).filter(|d| !v.not_fitted.iter().any(|n| n == d)).map(|d| (d, v.alternate(d).is_some())).collect();
        let alternates = on.values().filter(|a| **a).count();
        let mut said = vec![(v.not_fitted.len(), "not fitted".to_string())];
        said.push((alternates, if alternates == 1 { "alternate".into() } else { "alternates".into() }));
        said.push((on.len() - alternates, "changed".into()));
        let said: Vec<String> = said.into_iter().filter(|s| s.0 > 0).map(|(n, what)| format!("{n} {what}")).collect();
        Some(format!("{}: {}.", v.name, if said.is_empty() { "every part fitted".into() } else { said.join(", ") }))
    }
}

impl Open {
    fn new(s: &Session, part: Option<String>) -> Open {
        let p = &s.project;
        let varied = p.variants.iter().any(|v| !v.not_fitted.is_empty() || !v.not_in_bom.is_empty() || !v.not_in_pos_files.is_empty() || !v.not_on_board.is_empty() || !v.overrides.is_empty());
        let variant = p.variants.iter().position(|v| v.active).unwrap_or(0);
        Open { draft: None, model: Kept::default(), params: Kept::default(), tables: Default::default(), variant, part, search: String::new(), varied, typing: None, asked: Asked::Nothing, refused: None }
    }

    /// Make a change on the copy, from the first one on.
    fn change(&mut self, s: &Session, command: &str, params: &Value) -> bool {
        let d = self.draft.get_or_insert_with(|| Draft { session: s.clone(), log: vec![], from: (s.edits, s.project_generation()) });
        match d.session.run(command, params.clone()) {
            Ok(_) => {
                d.log.push(json!({"command": command, "params": params}));
                self.refused = None;
                true
            }
            Err(e) => {
                self.refused = Some(e.to_string());
                false
            }
        }
    }

    /// The design changed while the window was open: make the changes again on what it is now.
    fn follow(&mut self, s: &Session) {
        if let Some(d) = self.draft.take_if(|d| d.from != (s.edits, s.project_generation())) {
            for c in d.log {
                self.change(s, c["command"].as_str().unwrap_or_default(), &c["params"]);
            }
        }
    }

    /// Change the chosen part in the chosen variant.
    fn set(&mut self, s: &Session, name: &str, command: &str, mut params: Value) {
        params["variant"] = json!(name);
        self.change(s, command, &params);
    }

    /// Keep what was typed in a parameter.
    fn typed(&mut self, s: &Session, m: &Model) {
        let (Some(t), Some(v), Some(d)) = (self.typing.take(), m.views.get(self.variant), self.part.clone()) else { return };
        if t.text.trim() != t.was {
            self.set(s, &v.name, "project.variant.set_param", json!({"designator": d, "name": t.name, "value": t.text.trim()}));
        }
    }

    fn body(&mut self, ui: &mut Ui, s: &Session, m: &Model) {
        ui.horizontal(|ui| {
            search(ui, &mut self.search, &format!("Search {} components", m.own.len()), 230.0);
            ui.checkbox(&mut self.varied, "Only Show Varied Components").on_hover_text("Leave out the parts that are the same in every variant");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.add(egui::Label::new(RichText::new("Empty means fitted, the same as the base design.").color(Tokens::get().text_dim)).truncate()));
        });
        let all = rest(ui);
        let height = (all.height() - 48.0) * if self.part.is_some() { 0.56 } else { 1.0 };
        let top = Rect::from_min_size(all.min, vec2(all.width(), height));
        let filter = Filter { not_fitted: true, search: self.search.clone(), check: self.varied.then(|| VARIED.into()) };
        let chosen = self.part.as_ref().and_then(|d| m.bill.lines.iter().position(|l| l.parts[0] == *d));
        let active = m.views.iter().position(|v| v.active);
        let parts = &mut self.tables[0];
        parts.current = active.map(|i| PARTS + i);
        parts.at = chosen.map(|l| (l, PARTS + self.variant));
        let hit = parts.show_in(ui, "parts", top, &m.bill, &filter, &m.bill.cols(), chosen);
        if parts.shown.is_empty() {
            let said = if !self.varied { "No part has this in its row." } else if self.search.is_empty() { "Every part is the same in every variant. Clear Only Show Varied Components to choose one." } else { "No varied part has this in its row. Clear Only Show Varied Components to search them all." };
            ui.put(Rect::from_center_size(top.center(), vec2(top.width() - 40.0, 40.0)), egui::Label::new(said).wrap());
        }
        if let Some(h) = hit {
            self.typed(s, m);
            self.variant = h.col.checked_sub(PARTS).unwrap_or(self.variant);
            if let Some(i) = h.line {
                self.part = m.bill.lines[i].parts.first().cloned();
            }
            return;
        }
        let (Some(d), Some(v)) = (self.part.clone(), m.views.get(self.variant)) else { return };
        let row = Rect::from_min_size(pos2(all.left(), top.bottom() + 8.0), vec2(all.width(), 32.0));
        self.fitted(&mut ui.new_child(egui::UiBuilder::new().max_rect(row).layout(Layout::left_to_right(Align::Center)).id_salt("fitted")), s, m, v, &d);
        let mut below = Rect::from_min_max(pos2(all.left(), row.bottom() + 8.0), all.max);
        // On its own line, for the names of two footprints do not fit beside the buttons.
        if let Some(wrong) = m.wrong.get(self.variant).and_then(|w| w.get(&d)) {
            let error = Tokens::get().error;
            let text = ui.painter().layout(wrong.clone(), egui::TextStyle::Body.resolve(ui.style()), error, all.width() - 22.0);
            square(ui, pos2(all.left() + 7.0, below.top() + text.rows.first().map_or(0.0, |r| r.rect().center().y)), error);
            below.min.y += text.size().y + 8.0;
            ui.painter().galley(pos2(all.left() + 22.0, row.bottom() + 8.0), text, error);
        }
        let n = self.draft.as_ref().map_or(0, |d| d.log.len());
        let Some(bill) = self.params.get(((s.edits, s.project_generation(), n), Some(d.clone())), || m.params(&d).map(Rc::new)).clone() else { return };
        let params = &mut self.tables[1];
        params.current = active.map(|i| PARAMS + i);
        params.at = self.typing.as_ref().and_then(|t| Some((bill.lines.iter().position(|l| l.cells[0] == t.name)?, PARAMS + self.variant)));
        let hit = params.show_in(ui, "params", below, &bill, &Filter { not_fitted: true, ..Default::default() }, &bill.cols(), None);
        self.type_in(ui, s, m);
        let Some(h) = hit else { return };
        self.typed(s, m);
        let Some(col) = h.col.checked_sub(PARAMS) else { return };
        self.variant = col;
        if let (Some(i), Some(v)) = (h.line, m.views.get(col)) {
            let name = bill.lines[i].cells[0].clone();
            let was = v.value(&d, &name).unwrap_or_default().to_string();
            self.typing = Some(Typing { name, text: was.clone(), was, new: true });
        }
    }

    /// The box over the parameter that is being typed.
    fn type_in(&mut self, ui: &mut Ui, s: &Session, m: &Model) {
        let (Some(t), Some(r)) = (&mut self.typing, self.tables[1].at_rect) else { return };
        let r = ui.put(r.shrink(2.0), egui::TextEdit::singleline(&mut t.text).hint_text("As the part").margin(vec2(6.0, 4.0)));
        if std::mem::take(&mut t.new) {
            r.request_focus();
        } else if r.lost_focus() {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                self.typing = None;
            } else {
                take_enter(ui, &r);
                self.typed(s, m);
            }
        }
    }

    /// Whether the chosen part is fitted in the chosen variant, and which part.
    fn fitted(&mut self, ui: &mut Ui, s: &Session, m: &Model, v: &Variant, d: &str) {
        #[derive(Clone, Copy, PartialEq)]
        enum Fit {
            Own,
            Off,
            Alternate,
        }
        let t = Tokens::get();
        ui.label("Component Parameters");
        ui.label(RichText::new(d).strong());
        ui.add_space(12.0);
        ui.label(format!("In {}:", v.name));
        let was = if v.not_fitted.iter().any(|n| n == d) { Fit::Off } else if v.alternate(d).is_some() { Fit::Alternate } else { Fit::Own };
        let mut now = was;
        // As high as its choices, so that they stand in the middle of the row.
        ui.spacing_mut().interact_size.y = 30.0;
        if either_or(ui, &mut now, &[(Fit::Own, "Fitted"), (Fit::Off, "Not Fitted"), (Fit::Alternate, "Alternate Part...")]) {
            self.typing = None;
            if now == Fit::Own && was == Fit::Alternate {
                self.set(s, &v.name, "project.variant.alternate", json!({"designator": d, "part": ""}));
            } else if now != Fit::Alternate {
                self.set(s, &v.name, "project.variant.fit", json!({"designators": [d], "fitted": now == Fit::Own}));
            }
        }
        // Its button also changes the alternate there is.
        let again = was == Fit::Alternate && button(ui, "Change...").on_hover_text("Choose another library part").clicked();
        if now == Fit::Alternate && was != now || again {
            let footprint = m.own.get(d).map(|o| o.1.clone()).unwrap_or_default();
            self.asked = Asked::Alternate(Box::new(Finding { same: !footprint.is_empty(), footprint, ..Default::default() }));
        }
        let Some(alternate) = v.alternate(d).filter(|_| was == Fit::Alternate) else { return };
        if m.wrong.get(self.variant).is_some_and(|w| w.contains_key(d)) {
            if button(ui, "It Fits").on_hover_text("You checked that this part fits the footprint the board has").clicked() {
                self.set(s, &v.name, "project.variant.alternate", json!({"designator": d, "part": alternate, "confirm_footprint": true}));
            }
        } else {
            ui.add(egui::Label::new(RichText::new(alternate).color(t.text_dim)).truncate());
        }
    }

    /// Add Variant and Edit Variant.
    fn name_window(&mut self, ctx: &egui::Context, s: &Session, m: &Model) {
        let Asked::Name(n) = &mut self.asked else { return };
        let (mut go, mut close) = (false, false);
        let taken = m.views.iter().any(|v| v.name.eq_ignore_ascii_case(n.name.trim()) && n.of.as_ref() != Some(&v.name));
        let ok = !n.name.trim().is_empty() && !taken;
        let (title, what) = if n.of.is_some() { ("Edit Variant", "OK") } else { ("Add Variant", "Add Variant") };
        let shown = Popup { id: "variant_name", title, subtitle: n.of.as_deref().unwrap_or_default(), size: Size::Small }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                ui.label("Name");
                let r = field(ui, &mut n.name, ui.available_width() - 20.0);
                keep_focus(ui, &r);
                if n.of.is_none() && !m.views.is_empty() {
                    ui.label("Start From");
                    egui::ComboBox::from_id_salt("variant_from").selected_text(n.from.as_deref().unwrap_or("Every part fitted")).show_ui(ui, |ui| {
                        ui.selectable_value(&mut n.from, None, "Every part fitted");
                        for v in &m.views {
                            ui.selectable_value(&mut n.from, Some(v.name.clone()), &v.name);
                        }
                    });
                }
                ui.checkbox(&mut n.current, "Current Variant").on_hover_text("The one the sheets and boards show, and the BOM lists");
            }
            Part::Buttons => {
                go |= main_button(ui, what, ok).clicked();
                close |= button(ui, "Cancel").clicked();
            }
            Part::Status if taken => problem(ui, "There is a variant with this name."),
            Part::Status => {}
        });
        if close || shown.close {
            self.asked = Asked::Nothing;
        } else if ok && (go || shown.enter) {
            let Asked::Name(n) = std::mem::take(&mut self.asked) else { return };
            self.named(s, m, n);
        }
    }

    fn named(&mut self, s: &Session, m: &Model, n: Naming) {
        let name = n.name.trim();
        let Some(of) = n.of else {
            let mut p = json!({"name": name, "active": n.current});
            if let Some(from) = n.from {
                p["from"] = json!(from);
            }
            if self.change(s, "project.variant.add", &p) {
                self.variant = m.views.len();
                // Nothing is varied in the first one: the parts to choose from are all of them.
                self.varied &= m.bill.lines.iter().any(|l| !l.problems.is_empty());
            }
            return;
        };
        if name != of && !self.change(s, "project.variant.rename", &json!({"variant": of, "name": name})) {
            return;
        }
        if m.views.iter().any(|v| v.name == of && v.active != n.current) {
            self.change(s, "project.variant.set_active", &json!({"variant": n.current.then_some(name)}));
        }
    }

    /// The library parts that can be fitted instead of the chosen one.
    fn alternate_window(&mut self, ctx: &egui::Context, s: &mut Session, m: &Model) {
        let Asked::Alternate(f) = &mut self.asked else { return };
        let (Some(d), Some(v)) = (self.part.clone(), m.views.get(self.variant)) else { return };
        let bill = f.found.get((f.search.clone(), f.same), || {
            let r = s.run("library.search", json!({"query": f.search, "package": if f.same { f.footprint.as_str() } else { "" }, "limit": 200})).unwrap_or_default();
            let keys = ["id", "mpn", "manufacturer", "description", "package"];
            Rc::new(Bill::plain(["Part", "MPN", "Manufacturer", "Description", "Footprint"].map(String::from).to_vec(), r.as_array().into_iter().flatten().map(|p| (keys.map(|k| p[k].as_str().unwrap_or_default().replace('\n', " ")).to_vec(), vec![]))))
        }).clone();
        let (mut go, mut close) = (false, false);
        let subtitle = format!("{d} in {}", v.name);
        let shown = Popup { id: "variant_alternate", title: "Alternate Part", subtitle: &subtitle, size: Size::Large }.show_modal(ctx, |ui, part| match part {
            Part::Body => {
                ui.horizontal(|ui| {
                    let r = search(ui, &mut f.search, "Search the libraries", 280.0);
                    keep_focus(ui, &r);
                    if r.changed() {
                        f.chosen = None;
                    }
                    if !f.footprint.is_empty() && ui.checkbox(&mut f.same, format!("Only Footprint {}", f.footprint)).on_hover_text("The board keeps its footprint, so the alternate needs the same one").changed() {
                        f.chosen = None;
                    }
                });
                let frame = rest(ui);
                if let Some(h) = f.table.show_in(ui, "found", frame, &bill, &Filter::default(), &bill.cols(), f.chosen) && h.line.is_some() {
                    go |= h.double;
                    f.chosen = h.line;
                }
                if bill.lines.is_empty() {
                    ui.put(Rect::from_center_size(frame.center(), vec2(frame.width() - 40.0, 40.0)), egui::Label::new(if f.same { "No library part with this footprint matches." } else { "No library part matches." }).wrap());
                }
            }
            Part::Buttons => {
                go |= main_button(ui, "Use Part", f.chosen.is_some()).clicked();
                close |= button(ui, "Cancel").clicked();
            }
            Part::Status => {
                ui.add(egui::Label::new(parts_status(&bill)).truncate());
            }
        });
        let chosen = f.chosen.and_then(|i| bill.lines.get(i)).map(|l| l.cells[0].clone());
        if close || shown.close {
            self.asked = Asked::Nothing;
        } else if let Some(part) = chosen.filter(|_| go || shown.enter) {
            self.asked = Asked::Nothing;
            if v.not_fitted.contains(&d) {
                self.set(s, &v.name, "project.variant.fit", json!({"designators": [d], "fitted": true}));
            }
            self.set(s, &v.name, "project.variant.alternate", json!({"designator": d, "part": part}));
        }
    }
}

impl Shell {
    /// Open Variant Management, at `part` when one is given.
    pub(super) fn variants_open(&mut self, part: Option<&str>) {
        let mut open = Open::new(&self.session, part.map(str::to_string));
        open.varied &= part.is_none();
        self.variants = State(Some(Box::new(open)));
    }

    pub(super) fn variants_window(&mut self, ctx: &egui::Context) {
        let Some(mut o) = self.variants.0.take() else { return };
        o.follow(&self.session);
        let n = o.draft.as_ref().map_or(0, |d| d.log.len());
        let from = o.draft.as_ref().map_or(&self.session, |d| &d.session);
        let m = o.model.get((self.session.edits, self.session.project_generation(), n), || Rc::new(Model::new(from))).clone();
        o.variant = o.variant.min(m.views.len().saturating_sub(1));
        o.part = o.part.filter(|d| m.own.contains_key(d));
        if o.part.is_none() {
            o.part = m.bill.lines.iter().find(|l| !l.looks.is_empty()).map(|l| l.cells[0].clone());
        }
        let subtitle = self.project_file();
        let (mut ok, mut close) = (false, false);
        let s = &mut self.session;
        let shown = Popup { id: "variant_management", title: "Variant Management", subtitle: &subtitle, size: Size::Large }.show_blocking(ctx, |ui, part| match part {
            Part::Body if m.views.is_empty() => {
                ui.add(egui::Label::new("There are no variants yet. A variant is one build of this design: parts it leaves off, other values, or alternate parts. The sheets and boards stay the same.").wrap());
                ui.label("Add one with Add Variant.");
            }
            Part::Body => o.body(ui, s, &m),
            Part::Buttons => {
                ok |= main_button(ui, "OK", true).clicked();
                close |= button(ui, "Cancel").clicked();
                let v = m.views.get(o.variant);
                // Laid out from the right.
                if button_when(ui, "Delete Variant", v.is_some()).clicked() && let Some(v) = v {
                    o.typing = None;
                    o.change(s, "project.variant.remove", &json!({"variant": v.name}));
                }
                if button_when(ui, "Edit Variant...", v.is_some()).clicked() && let Some(v) = v {
                    o.asked = Asked::Name(Naming { of: Some(v.name.clone()), name: v.name.clone(), from: None, current: v.active });
                }
                if button(ui, "Add Variant").clicked() {
                    o.asked = Asked::Name(Naming { of: None, name: String::new(), from: None, current: m.views.is_empty() });
                }
            }
            Part::Status => match (&o.refused, m.summary(o.variant)) {
                (Some(e), _) => problem(ui, e),
                (None, Some(said)) => {
                    ui.add(egui::Label::new(RichText::new(said).color(Tokens::get().text_dim)).truncate());
                }
                _ => {}
            },
        });
        o.name_window(ctx, s, &m);
        o.alternate_window(ctx, s, &m);
        if close || shown.close {
            return;
        }
        if ok || shown.enter {
            o.typed(s, &m);
            let changes = o.draft.as_ref().map(|d| d.log.clone()).unwrap_or_default();
            if o.refused.is_none() && (changes.is_empty() || self.engine("project.variant.update", json!({"changes": changes})).is_some()) {
                return;
            }
        }
        self.variants.0 = Some(o);
    }
}

/// The status line of the alternates: "1 part", "2 parts".
fn parts_status(bill: &Bill) -> String {
    count(bill.lines.len(), "part")
}

#[cfg(test)]
#[path = "variant_mgmt_tests.rs"]
mod tests;
