//! The selection as Properties shows it: worked out once, kept until the selection, the design,
//! the units or the layer names change, and the commands its fields run.

use super::super::panels::{arrays, dimprops, trust_badge};
use super::super::blocked_pours::Warning;
use super::super::prop_rows as rows;
use super::super::{Shell, fp_choose};
use super::{Cells, Ed, Field, Lists, Look, MIXED, Set, board, coming_soon, dim, fold, kind_words, plural, spaced, table};
use coppercraft_engine::Sel;
use coppercraft_engine::commands::NetInfo;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::{Shared, sch};
use egui::{Ui, vec2};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;
use std::hash::{Hash, Hasher};

/// The command that sets the rows of a [`Group`].
#[derive(Default)]
pub enum Run {
    /// `pcb.items.set`.
    Items,
    /// `pcb.pour.set` on this board.
    Pours(usize),
    /// `pcb.component.set` on this board, with these designators.
    Parts(usize, Vec<String>),
    /// `pcb.text.set`.
    Texts,
    Dimension,
    Array,
    /// `sch.set_property`.
    Sheet,
    /// Only to look at.
    #[default]
    Nothing,
}

/// The selected objects of one kind and the rows they share.
pub struct Group {
    /// The kind in small letters: "track".
    pub one: &'static str,
    pub items: Vec<Sel>,
    pub rows: Vec<Field>,
    pub run: Run,
}

/// What a single object has below its rows.
#[derive(Default)]
pub enum Extra {
    #[default]
    None,
    /// The net of copper: its length and pads.
    Net { key: super::net_len::Key, name: String, pads: usize, length: Option<Coord> },
    /// A piece of a placed part.
    Owner { designator: String, part: Sel, text: bool },
    /// A part on a board: its pads with their nets, and its parameters.
    Placed { pads: Vec<[String; 2]>, params: Vec<[String; 2]> },
    /// A part on a sheet.
    Part { sheet: usize, item: Shared<sch::Item> },
    /// A wire, net label or port on a net.
    SheetNet { sheet: usize, id: u64, net: NetInfo },
    /// A blanket on a sheet: the nets it covers.
    Cover { sheet: usize },
}

#[derive(PartialEq)]
pub(super) struct Key {
    edits: u64,
    project: u64,
    mm: bool,
    active: usize,
    selection: Vec<Sel>,
    /// The layer bar, whose names the rows use: a board still being opened has not filled it yet.
    layers: Vec<(coppercraft_model::pcb::Layer, &'static str)>,
    /// The package picked while a pinout is still to choose.
    pending: Option<String>,
}

#[derive(Default)]
pub struct View {
    pub(super) key: Option<Key>,
    /// Names the selection, so a half-typed value stays with it.
    pub(super) id: String,
    pub title: String,
    pub under: String,
    /// It cannot be deleted by itself.
    pub fixed: bool,
    pub groups: Vec<Group>,
    /// The rows every group has.
    pub(super) common: Vec<Field>,
    /// The chip picked: only that group.
    pub only: Option<usize>,
    /// The points whose halves are rows of their own.
    pub points: Vec<(&'static str, Point)>,
    pub lists: Lists,
    pub note: Option<(&'static str, String)>,
    /// Notes under more rows, such as what a generic part waits for.
    pub notes: Vec<(&'static str, String)>,
    /// A few words below everything.
    pub foot: String,
    /// The help behind the closed Editing corners fold.
    pub corner_help: String,
    pub extra: Extra,
    pub(super) soon: Option<&'static str>,
    /// The pour can never fill.
    pub(super) blocked: Option<Warning>,
}

impl View {
    /// Say under the Part row what an unchecked part means.
    pub fn trust(&mut self, verified: Option<&str>) {
        let (name, _, tip) = trust_badge(verified);
        self.note = (name != "Verified").then(|| ("verified", format!("{tip}.")));
    }

    fn items(&self, group: Option<usize>) -> Vec<Sel> {
        self.groups.iter().enumerate().filter(|(n, _)| group.is_none_or(|g| g == *n)).flat_map(|(_, g)| &g.items).copied().collect()
    }
}

/// The rows every group has. One command must be able to set them on all.
fn common(groups: &[Group]) -> Vec<Field> {
    let [first, rest @ ..] = groups else { return vec![] };
    if rest.is_empty() {
        return vec![];
    }
    let copper = |g: &Group| matches!(g.run, Run::Items | Run::Pours(_));
    let mut out: Vec<Field> = first.rows.clone();
    out.retain_mut(|r| {
        rest.iter().all(|g| {
            let together = std::mem::discriminant(&g.run) == std::mem::discriminant(&first.run) || (r.prop == "net" && copper(g) && copper(first));
            let Some(t) = g.rows.iter().find(|t| together && !r.prop.is_empty() && t.prop == r.prop && t.label == r.label && t.ed == r.ed) else { return false };
            if t.now != r.now {
                r.now = MIXED.into();
            }
            true
        })
    });
    out
}

impl Shell {
    /// The view of the selection, worked out again only when it could have changed.
    pub(super) fn view(&mut self) -> Option<Box<View>> {
        let (edits, project, mm, active) = (self.session.edits, self.session.project_replacement(), self.units_mm, self.active);
        let layers: Vec<_> = self.layers.iter().map(|l| (l.id, l.name)).collect();
        let old = self.pn.props.take();
        if old.as_ref().and_then(|v| v.key.as_ref()).is_some_and(|k| k.selection != self.session.selection) {
            self.pn.generic_pick = None;
        }
        let pending = self.pn.generic_pick.clone();
        let same = |k: &Key| k.edits == edits && k.project == project && k.mm == mm && k.active == active && k.selection == self.session.selection && k.layers == layers && k.pending == pending;
        if old.as_ref().is_some_and(|v| v.key.as_ref().is_some_and(same)) {
            return old;
        }
        let key = Key { edits, project, mm, active, selection: self.session.selection.clone(), layers, pending };
        let mut v = match *key.selection.first()? {
            Sel::Sheet { .. } => self.sheet_view(&key.selection)?,
            s => self.board_view(s.board()?, &key.selection)?,
        };
        if v.groups.is_empty() {
            return None;
        }
        let mut hash = std::hash::DefaultHasher::new();
        for s in &key.selection {
            match *s {
                Sel::Sheet { sheet, id } => (0, sheet, id, 0).hash(&mut hash),
                Sel::Board { board, id } => (1, board, id, 0).hash(&mut hash),
                Sel::Part { board, id, item } => (2, board, id, item).hash(&mut hash),
            }
        }
        v.id = format!("{:x}", hash.finish());
        v.common = common(&v.groups);
        v.soon = if key.selection.len() == 1 { self.properties_kind() } else { None };
        // An edit keeps the kind picked; another selection starts with everything.
        v.only = old.filter(|o| o.key.as_ref().is_some_and(|k| k.selection == key.selection)).and_then(|o| o.only).filter(|n| *n < v.groups.len());
        v.key = Some(key);
        #[cfg(test)]
        super::tests::BUILT.with(|n| n.set(n.get() + 1));
        Some(Box::new(v))
    }

    pub(in crate::shell) fn view_props(&mut self, ui: &mut Ui) -> bool {
        if self.session.selection.is_empty() {
            self.net_len.hide();
            return false;
        }
        let Some(mut v) = self.view() else {
            self.net_len.hide();
            rows::header(ui, &format!("{} selected", self.session.selection.len()), "Nothing of it is in this document", None);
            return true;
        };
        match &mut v.extra {
            Extra::Net { key, length, .. } => {
                *length = match self.session.project.boards.get(key.board) {
                    Some(b) => self.net_len.get(ui.ctx(), *key, b),
                    None => {
                        self.net_len.hide();
                        None
                    }
                };
            }
            _ => self.net_len.hide(),
        }
        if self.net_len.busy() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        // Known a moment after the edit that changed it.
        v.blocked = if let [Sel::Board { board, id }] = self.session.selection[..] { self.blocked_warning(board, id) } else { None };
        let sets = self.draw_view(ui, &mut v);
        for (group, set) in sets {
            self.apply(&v, group, &set);
        }
        self.pn.props = Some(v);
        true
    }

    fn draw_view(&mut self, ui: &mut Ui, v: &mut View) -> Vec<(Option<usize>, Set)> {
        let count: usize = v.groups.iter().map(|g| g.items.len()).sum();
        self.view_header(ui, v, count);
        if let [Group { run: Run::Pours(_), .. }] = &v.groups[..] {
            self.pour_actions(ui);
        }
        if count == 1 && matches!(v.extra, Extra::Part { .. } | Extra::Placed { .. }) {
            self.show_other_button(ui);
        }
        if let Some(w) = &v.blocked {
            self.blocked_band(ui, w);
        } else if let [Group { run: Run::Pours(board), items, .. }] = &v.groups[..]
            && let [Sel::Board { id, .. }] = items[..]
        {
            self.poly_band(ui, *board, id);
        }
        let mut out = vec![];
        let cells: &mut Cells = &mut self.pn.cells;
        let look = |group: usize| Look { group, id: &v.id, lists: &v.lists, mm: self.units_mm, note: v.note.as_ref(), notes: &v.notes };
        if v.groups.len() == 1 || v.only.is_some() {
            let n = v.only.unwrap_or(0);
            out.extend(look(0).sections(ui, cells, v.groups[n].rows.iter()).into_iter().map(|s| (Some(n), s)));
        } else {
            out.extend(look(0).sections(ui, cells, v.common.iter()).into_iter().map(|s| (None, s)));
            for (n, g) in v.groups.iter().enumerate() {
                let own: Vec<&Field> = g.rows.iter().filter(|r| !v.common.iter().any(|c| c.prop == r.prop && c.label == r.label)).collect();
                if own.is_empty() {
                    continue;
                }
                let mut sets = vec![];
                rows::section(ui, |ui| {
                    rows::heading(ui, &plural(g.items.len(), g.one));
                    // Two kinds can both have a Width: their boxes must not share an id.
                    Look { id: &format!("{}.{n}", v.id), ..look(n + 1) }.lines(ui, cells, &own, &mut sets);
                });
                out.extend(sets.into_iter().map(|s| (Some(n), s)));
            }
        }
        if count == 1 {
            self.view_extra(ui, v);
            if !v.foot.is_empty() {
                rows::section(ui, |ui| v.foot.lines().for_each(|l| rows::note(ui, l)));
            }
            if let Some(kind) = v.soon {
                coming_soon(ui, kind);
            }
            if !v.corner_help.is_empty() {
                fold(ui, ("corners", "Editing corners"), ("", dim()), false, None, |ui| {
                    v.corner_help.lines().for_each(|l| rows::note(ui, l));
                });
            }
        }
        out
    }

    fn view_header(&mut self, ui: &mut Ui, v: &mut View, count: usize) {
        if let Extra::Part { .. } = v.extra {
            if rows::header(ui, &v.title, &v.under, Some(("Replace", "Swap this part for another one from the library, keeping its place and designator"))) {
                self.replace_ask();
            }
            return;
        }
        let fixed = v.fixed || v.groups.iter().all(|g| matches!(g.run, Run::Nothing));
        let several = (format!("{count} selected"), if let [g] = &v.groups[..] { plural(count, g.one) } else { "A change applies to every one that has it".into() });
        let (title, under) = if count == 1 { (&v.title, &v.under) } else { (&several.0, &several.1) };
        if fixed {
            rows::header(ui, title, under, None);
        } else if rows::header_delete(ui, title, under, if count == 1 { "Delete it" } else { "Delete them all" }) {
            self.dispatch("edit.delete");
        }
        if v.groups.len() < 2 {
            return;
        }
        let only = &mut v.only;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if rows::chip(ui, &format!("All {count}"), "Everything selected", only.is_none()) {
                *only = None;
            }
            for (n, g) in v.groups.iter().enumerate() {
                let name = kind_words(g.one, 2);
                let label = format!("{}{} {}", name[..1].to_uppercase(), &name[1..], g.items.len());
                if rows::chip(ui, &label, &format!("Change only the {name}. The rest stay selected"), *only == Some(n)) {
                    *only = if *only == Some(n) { None } else { Some(n) };
                }
            }
        });
        ui.add_space(14.0);
    }

    /// Actions for one or several selected polygon pours, under their heading.
    fn pour_actions(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (label, tip, command) in [
                ("Repour", "Fill the selected pours again", "pcb.tools.polygon_pours.repour_selected"),
                ("Shelve", "Put the selected pours on the shelf until you unshelve them", "pcb.tools.polygon_pours.shelve_selected"),
                ("Polygon Manager...", "Tools > Polygon Pours > Polygon Manager: every pour in its order", "pcb.tools.polygon_pours.polygon_manager"),
            ] {
                if rows::button(ui, label, 14.0).on_hover_text(tip).clicked() {
                    self.dispatch(command);
                }
            }
        });
        ui.add_space(14.0);
    }

    fn view_extra(&mut self, ui: &mut Ui, v: &View) {
        match &v.extra {
            Extra::Net { key, name, pads, length } => rows::section(ui, |ui| {
                let about = match length {
                    Some(len) => format!("{}, {}", spaced(*len, self.units_mm), plural(*pads, "pad")),
                    None => plural(*pads, "pad"),
                };
                rows::say(ui, "Whole net", "Its copper from end to end, and its pads", &about, Tokens::get().text);
                ui.horizontal_wrapped(|ui| {
                    if rows::button(ui, "Select whole net", 14.0).on_hover_text("Select every track, via, pad and polygon on the net").clicked() {
                        self.engine("pcb.select.net", json!({"board": key.board, "net": name}));
                    }
                    self.similar_button(ui);
                });
            }),
            Extra::Owner { designator, part, text } => rows::section(ui, |ui| {
                if !text {
                    rows::note(ui, &format!("From the footprint of {designator}. Change it in the footprint's library, then update the PCB."));
                }
                if rows::button(ui, &format!("Select {designator}"), 14.0).on_hover_text("Select the whole part").clicked() {
                    let _ = self.session.run("edit.select", json!({"items": [part]}));
                }
            }),
            Extra::Placed { pads, params } => {
                // The first few, as a part can have hundreds.
                let all = rows::window_id(ui, egui::Id::unique("prop-pads-all"));
                let every = ui.data(|d| d.get_temp::<bool>(all)).unwrap_or(false);
                let more = format!("Show all {}", pads.len());
                if !pads.is_empty() {
                    fold(ui, ("pads", "Pads"), (&pads.len().to_string(), dim()), true, None, |ui| {
                        table(ui, "prop-pads", ["Pad", "Net"], if every { pads } else { &pads[..pads.len().min(3)] });
                        if pads.len() > 3 && rows::link(ui, if every { "Show fewer" } else { &more }) {
                            ui.data_mut(|d| d.insert_temp(all, !every));
                        }
                    });
                }
                if !params.is_empty() {
                    fold(ui, ("params", "Parameters"), (&params.len().to_string(), dim()), false, None, |ui| {
                        table(ui, "prop-params", ["Name", "Value"], params);
                        rows::note(ui, "From the schematic part. Change them there, then update the PCB.");
                    });
                }
            }
            Extra::Part { sheet, item } => {
                let sch::Kind::Component(c) = &item.kind else { return };
                self.pn_sch_params(ui, *sheet, item.id.0, c);
            }
            Extra::SheetNet { sheet, id, net } => self.pn_sch_net(ui, *sheet, *id, net),
            Extra::Cover { sheet } => self.cover_props(ui, *sheet),
            Extra::None if matches!(v.groups[0].run, Run::Items) => rows::section(ui, |ui| self.similar_button(ui)),
            Extra::None => {}
        }
    }

    fn similar_button(&mut self, ui: &mut Ui) {
        if rows::button(ui, "Find similar", 14.0).on_hover_text("Shift+F: select every object like this one").clicked() {
            self.dispatch("edit.find_similar");
        }
    }

    /// The value typed as its command takes it. None, with a message, when it is not one.
    pub(in crate::shell) fn typed(&mut self, set: &Set) -> Option<Value> {
        let Some(t) = set.value.as_str() else { return Some(set.value.clone()) };
        let (value, what) = match set.ed {
            Ed::Len => (self.pn_parse(t).map(|v| json!(v)), "a length (try 0.3 or \"12mil\")"),
            Ed::Deg => (t.trim().trim_end_matches('\u{b0}').trim_end_matches("deg").trim().parse::<f64>().ok().filter(|a| a.is_finite()).map(|a| json!(a)), "an angle (try 45)"),
            Ed::Count => (t.trim().parse::<u32>().ok().map(|n| json!(n)), "a whole number"),
            _ => return Some(set.value.clone()),
        };
        if value.is_none() {
            self.messages.push(format!("`{t}` is not {what}"));
        }
        value
    }

    /// Give one entry of a harness connector the chosen signal.
    fn pick_entry(&mut self, one: Option<Sel>, items: &[Sel], index: &str, value: &Value) {
        let (Some(Sel::Sheet { sheet, id }), Ok(index), Some(from)) = (one, index.parse::<usize>(), value.as_str()) else { return };
        let Some((old, holder)) = self.session.project.sheets.get(sheet).and_then(|sh| sh.items.iter().find(|i| i.id.0 == id)).and_then(|i| match &i.kind {
            // The other entry that has the chosen signal now: the two trade places.
            sch::Kind::HarnessConnector(c) => c.entries.get(index).map(|e| {
                let holder = c.entries.iter().enumerate().find(|(i, o)| *i != index && coppercraft_connect::spelling::same(&o.name, from));
                (e.name.clone(), holder.map(|(_, o)| o.name.clone()))
            }),
            _ => None,
        }) else { return };
        if from == old { return; }
        let props = holder.map_or_else(|| json!({"rename_entry": [&old, from]}), |h| json!({"swap_entries": [&old, h]}));
        self.engine("sch.set_property", json!({"items": items, "props": props}));
    }

    /// Set the width or height of a compile mask. False when that is not what this row changes.
    fn mask_size(&mut self, items: &[Sel], prop: &str, value: &Value) -> bool {
        let (true, [Sel::Sheet { sheet, id }]) = (matches!(prop, "width" | "height"), items) else { return false };
        let Some(item) = self.session.project.sheets.get(*sheet).and_then(|s| s.items.iter().find(|i| i.id.0 == *id)) else { return false };
        let sch::Kind::CompileMask { a, b } = &item.kind else { return false };
        let (w, h) = ((b.x - a.x).abs(), (b.y - a.y).abs());
        let size = if prop == "width" { json!([value, h]) } else { json!([w, value]) };
        self.engine("sch.resize", json!({"sheet": *sheet, "id": *id, "size": size}));
        true
    }

    /// Run the command for one change, on `group` or on all of them.
    fn apply(&mut self, v: &View, group: Option<usize>, set: &Set) {
        let g = &v.groups[group.unwrap_or(0)];
        let one = g.items.first().copied();
        if set.ed == Ed::Opener {
            let to = match (&g.run, &v.extra) {
                (Run::Parts(board, d), _) if let [d] = &d[..] => fp_choose::Target::Placed(*board, d.clone()),
                (_, Extra::Part { item, .. }) if let sch::Kind::Component(c) = &item.kind => fp_choose::Target::Component(c.designator.clone()),
                _ => return,
            };
            return self.choose_footprint(to);
        }
        if let (Ed::Eyed(on), Value::Null, Some(Sel::Sheet { sheet, id })) = (set.ed, &set.value, one) {
            let name = match &v.extra {
                _ if set.prop == "designator" => "Designator",
                Extra::Part { item, .. } if let sch::Kind::Component(c) = &item.kind => super::super::panels::value_text(c),
                _ => "Value",
            };
            self.engine("sch.component.set_param", json!({"sheet": sheet, "id": id, "name": name, "visible": !on}));
            return;
        }
        if let (Run::Pours(board), "order", Some(Sel::Board { id, .. })) = (&g.run, set.prop.as_str(), one) {
            let from = self.session.project.boards.get(*board).and_then(|b| coppercraft_pour::pour_ids(b).iter().position(|i| i.0 == id));
            if let (Some(from), Some(to)) = (from, set.value.as_u64()) {
                self.pour_move(*board, from, to as usize);
            }
            return;
        }
        if let Run::Array = g.run {
            let Some(Sel::Board { board, id }) = one else { return };
            let Some(a) = arrays::array(&self.session.project, board, id).cloned() else { return };
            return self.array_set(board, &a, &set.prop, set.value.as_str().unwrap_or_default());
        }
        // Text of the sheet's own, such as "100mil", is read by its command.
        let value = if matches!(g.run, Run::Sheet) && set.ed == Ed::Len { set.value.as_str().map(|t| json!(super::with_unit(t, self.units_mm))) } else { self.typed(set) };
        let Some(value) = value else { return };
        if matches!(g.run, Run::Sheet) && self.mask_size(&g.items, &set.prop, &value) {
            return;
        }
        let items = v.items(group);
        let prop = set.prop.as_str();
        if matches!(g.run, Run::Sheet) && super::super::panels::generic_props::picked(self, &items, set) {
            return;
        }
        if matches!(g.run, Run::Sheet) && let Some(index) = prop.strip_prefix("entry:") {
            return self.pick_entry(one, &items, index, &value);
        }
        let mut p = match (set.ed, value) {
            (Ed::Font(_), font) => font,
            (_, value) => match board::half(&v.points, prop, &value).filter(|_| matches!(g.run, Run::Items)) {
                Some((key, both)) => json!({key: both}),
                None => json!({prop: value}),
            },
        };
        let copper = group.is_none() || matches!(g.run, Run::Items) || prop == "locked";
        let mut with = |key: &str, v: Value| p[key] = v;
        let command = match &g.run {
            Run::Nothing | Run::Array => return,
            Run::Sheet => {
                let result = self.engine("sch.set_property", json!({"items": items, "props": p}));
                if result.is_some() && prop == "type" && let Some(name) = set.value.as_str() {
                    self.remember_harness_type(name);
                }
                return;
            }
            Run::Items | Run::Pours(_) if copper || set.value.is_null() => {
                with("items", json!(items));
                "pcb.items.set"
            }
            Run::Items => return,
            Run::Pours(board) => {
                if matches!(prop, "connect" | "min_width") {
                    p = json!({"settings": p});
                }
                p["board"] = json!(board);
                p["ids"] = items.iter().filter_map(|s| if let Sel::Board { id, .. } = s { Some(*id) } else { None }).collect();
                "pcb.pour.set"
            }
            Run::Parts(board, designators) => {
                with("board", json!(board));
                match &designators[..] {
                    [one] => with("designator", json!(one)),
                    all => with("designators", json!(all)),
                }
                "pcb.component.set"
            }
            Run::Texts => match one {
                Some(Sel::Board { board, id }) if prop == "text" => {
                    p = json!({"board": board, "id": id, "text": set.value});
                    "pcb.set_text"
                }
                _ => {
                    with("items", json!(items));
                    "pcb.text.set"
                }
            },
            Run::Dimension => {
                let Some(Sel::Board { board, id }) = one else { return };
                p = dimprops::change(prop, &p[prop], &v.points);
                (p["board"], p["id"]) = (json!(board), json!(id));
                "pcb.dimension.set"
            }
        };
        self.engine_start(command, p);
    }

    /// Set `prop` of the selection as typing it in Properties does.
    #[cfg(test)]
    pub(in crate::shell) fn set_prop(&mut self, prop: &str, value: Value) {
        let v = self.view().expect("something is selected");
        let of = |rows: &[Field]| rows.iter().find(|r| r.prop == prop).map(|r| r.ed);
        let (group, ed) = of(&v.common).map(|e| (None, e)).or_else(|| (0..v.groups.len()).find_map(|n| Some((Some(n), of(&v.groups[n].rows)?)))).unwrap_or_else(|| panic!("no {prop} row"));
        self.apply(&v, group, &Set { prop: prop.into(), ed, value });
        self.pn.props = Some(v);
    }

    /// What the row of `prop` shows, if there is one.
    #[cfg(test)]
    pub(in crate::shell) fn prop(&mut self, prop: &str) -> Option<String> {
        let v = self.view()?;
        let now = v.common.iter().chain(v.groups.iter().flat_map(|g| &g.rows)).find(|r| r.prop == prop).map(|r| r.now.clone());
        self.pn.props = Some(v);
        now
    }
}
