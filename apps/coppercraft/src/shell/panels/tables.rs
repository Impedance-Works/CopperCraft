//! PCB List and SCH List, one design: a table of the objects of a board or sheet whose cells run
//! engine commands when edited.

use super::{Ui, len_number, view};
use crate::shell::Shell;
use crate::shell::dialog::Kept;
use crate::shell::panel_parts::{CONTROL, Col, Editing, Table, button, empty, height_left, soon_room};
use crate::shell::panel_rows::NOTE;
use crate::shell::prop_rows;
use crate::shell::props::{kind_words, plural};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{Coord, Point};
use coppercraft_model::{designator_key, param, pcb, sch};
use egui::{Align, RichText, vec2};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::rc::Rc;

const PARTS: &str = "Component";

pub(super) fn kind_name(k: &pcb::Kind) -> &'static str {
    match k {
        pcb::Kind::Track { .. } => "Track",
        pcb::Kind::Arc { .. } => "Arc",
        pcb::Kind::Via(_) => "Via",
        pcb::Kind::Pad(_) => "Pad",
        pcb::Kind::Fill { .. } => "Fill",
        pcb::Kind::Region { .. } => "Region",
        pcb::Kind::Text(_) => "Text",
        pcb::Kind::Pour(_) => "Polygon",
        pcb::Kind::Dimension(_) => "Dimension",
    }
}

/// The layer something is on; None is a via, which goes through several.
pub(super) fn kind_layer(k: &pcb::Kind) -> Option<pcb::Layer> {
    match k {
        pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } | pcb::Kind::Fill { layer, .. } | pcb::Kind::Region { layer, .. } => Some(*layer),
        pcb::Kind::Via(_) => None,
        pcb::Kind::Pad(p) => Some(p.layer),
        pcb::Kind::Text(t) => Some(t.layer),
        pcb::Kind::Pour(p) => Some(p.layer),
        pcb::Kind::Dimension(d) => Some(d.layer),
    }
}

/// A line's width, a via's diameter or a pad's smaller side; 0 for what has no size of its own.
pub(super) fn kind_size(k: &pcb::Kind) -> Coord {
    match k {
        pcb::Kind::Track { width, .. } | pcb::Kind::Arc { width, .. } => *width,
        pcb::Kind::Via(v) => v.diameter,
        pcb::Kind::Pad(p) => p.size.x.min(p.size.y),
        _ => 0,
    }
}

fn kind_at(k: &pcb::Kind) -> Option<Point> {
    match k {
        pcb::Kind::Track { a, .. } | pcb::Kind::Fill { a, .. } => Some(*a),
        pcb::Kind::Arc { arc, .. } => Some(arc.centre),
        pcb::Kind::Via(v) => Some(v.at),
        pcb::Kind::Pad(p) => Some(p.at),
        pcb::Kind::Text(t) => Some(t.at),
        pcb::Kind::Dimension(d) => Some(d.anchor()),
        pcb::Kind::Region { .. } | pcb::Kind::Pour(_) => None,
    }
}

/// What a sheet object is called, and where it is.
fn sheet_item(k: &sch::Kind) -> (&str, Option<Point>) {
    match k {
        sch::Kind::Component(c) => (&c.designator, Some(c.placement.at)),
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } => ("", points.first().copied()),
        sch::Kind::BusEntry { a, .. } | sch::Kind::CompileMask { a, .. } => ("", Some(*a)),
        sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => ("", Some(*at)),
        sch::Kind::NetLabel(l) => (&l.text, Some(l.at)),
        sch::Kind::PowerPort(p) => (&p.net, Some(p.at)),
        sch::Kind::Port(p) => (&p.name, Some(p.at)),
        sch::Kind::SheetSymbol(s) => (&s.name, Some(s.at)),
        sch::Kind::HarnessConnector(c) => (&c.type_name, Some(c.at)),
        sch::Kind::SignalHarness { points, name, .. } => (name, points.first().copied()),
        sch::Kind::Text(t) => (&t.text, Some(t.at)),
        sch::Kind::Shape(sh) => ("", Some(sh.bbox().min)),
        sch::Kind::TextFrame(f) => (f.text.lines().next().unwrap_or_default(), Some(f.a)),
        sch::Kind::Image(m) => ("", Some(m.a)),
        sch::Kind::ParameterSet(p) => (&p.name, Some(p.at)),
        sch::Kind::Blanket(b) => (&b.name, b.points.first().copied()),
    }
}

/// A row: its place in the board's parts or items, or in the sheet's items.
#[derive(Clone, Copy)]
struct Place {
    part: bool,
    at: usize,
    sel: Sel,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Kind,
    Name,
    Value,
    Source,
    Layer,
    X,
    Y,
    Rotation,
    Locked,
    Size,
}

/// The board or the sheet that is listed.
#[derive(Clone, Copy)]
enum On<'a> {
    Board(usize, &'a pcb::Board),
    Sheet(usize, &'a sch::Sheet),
}

/// The Comment of a board part, or its Value.
pub(super) fn comment(c: &pcb::Component) -> &str {
    param(&c.params, "Comment").or(param(&c.params, "Value")).unwrap_or_default()
}

impl<'a> On<'a> {
    /// Every object, parts first, with its kind.
    fn all(self) -> Vec<(&'static str, Place)> {
        match self {
            On::Board(board, b) => {
                let parts = b.components.iter().enumerate().map(|(at, c)| (PARTS, Place { part: true, at, sel: Sel::Board { board, id: c.id.0 } }));
                parts.chain(b.items.iter().enumerate().map(|(at, i)| (kind_name(&i.kind), Place { part: false, at, sel: Sel::Board { board, id: i.id.0 } }))).collect()
            }
            On::Sheet(sheet, s) => s.items.iter().enumerate().map(|(at, i)| (i.kind.title(), Place { part: matches!(i.kind, sch::Kind::Component(_)), at, sel: Sel::Sheet { sheet, id: i.id.0 } })).collect(),
        }
    }

    fn at(self, p: Place) -> Option<Point> {
        match self {
            On::Board(_, b) if p.part => Some(b.components[p.at].placement.at),
            On::Board(_, b) => kind_at(&b.items[p.at].kind),
            On::Sheet(_, s) => sheet_item(&s.items[p.at].kind).1,
        }
    }

    fn name(self, p: Place) -> &'a str {
        match self {
            On::Board(_, b) if p.part => &b.components[p.at].designator,
            On::Board(_, b) => match &b.items[p.at] {
                i if i.net.is_some() => i.net.and_then(|n| b.net_name(n)).unwrap_or_default(),
                i => match &i.kind {
                    pcb::Kind::Text(t) => &t.text,
                    pcb::Kind::Pour(p) => &p.name,
                    _ => "",
                },
            },
            On::Sheet(_, s) => sheet_item(&s.items[p.at].kind).0,
        }
    }

    /// A part's comment (its Value on a sheet), and its footprint (its library name on a sheet).
    fn part(self, p: Place) -> (&'a str, &'a str) {
        match self {
            On::Board(_, b) if p.part => (comment(&b.components[p.at]), &b.components[p.at].footprint.name),
            On::Sheet(_, s) if let sch::Kind::Component(c) = &s.items[p.at].kind => (param(&c.params, "Value").unwrap_or_default(), &c.lib_ref),
            _ => ("", ""),
        }
    }

    fn cell(self, p: Place, f: Field, mm: bool) -> String {
        let part = match self {
            On::Board(_, b) if p.part => Some(&b.components[p.at]),
            _ => None,
        };
        match f {
            Field::Kind => match self {
                _ if p.part => PARTS,
                On::Board(_, b) => kind_name(&b.items[p.at].kind),
                On::Sheet(_, s) => s.items[p.at].kind.title(),
            }.into(),
            Field::Name => self.name(p).into(),
            Field::Value => self.part(p).0.into(),
            Field::Source => self.part(p).1.into(),
            Field::Layer => match (self, part) {
                (_, Some(c)) => if c.bottom() { "Bottom Layer" } else { "Top Layer" }.into(),
                (On::Board(_, b), _) => kind_layer(&b.items[p.at].kind).map_or_else(|| "Multi-Layer".into(), |l| view::layer_name(l, b.stack.copper_count())),
                _ => String::new(),
            },
            Field::X => self.at(p).map(|a| len_number(a.x, mm)).unwrap_or_default(),
            Field::Y => self.at(p).map(|a| len_number(a.y, mm)).unwrap_or_default(),
            Field::Rotation => match (part, self) {
                (Some(c), _) => angle(c.placement.rotation),
                (_, On::Sheet(_, s)) if let sch::Kind::Component(c) = &s.items[p.at].kind => angle(c.placement.rotation),
                _ => String::new(),
            },
            Field::Locked => match part {
                Some(c) if c.locked => "Yes".into(),
                _ => "No".into(),
            },
            Field::Size => match self {
                On::Board(_, b) if !p.part => match &b.items[p.at].kind {
                    pcb::Kind::Pad(p) => format!("{} x {}", len_number(p.size.x, mm), len_number(p.size.y, mm)),
                    pcb::Kind::Via(v) => format!("{} / {}", len_number(v.diameter, mm), len_number(v.hole, mm)),
                    k if kind_size(k) > 0 => len_number(kind_size(k), mm),
                    _ => String::new(),
                },
                _ => String::new(),
            },
        }
    }

    /// Whether a cell can be typed in.
    fn editable(self, p: Place, f: Field) -> bool {
        match f {
            Field::Name | Field::Value => p.part,
            Field::X | Field::Y => self.at(p).is_some(),
            Field::Rotation => p.part && matches!(self, On::Board(..)),
            _ => false,
        }
    }

    /// The columns for `kind`: the field, its title and its width (0 takes what is left).
    fn columns(self, kind: Option<&str>) -> Vec<(Field, &'static str, f32)> {
        let place = [(Field::X, "X", 80.0), (Field::Y, "Y", 80.0)];
        let mut out = match (self, kind) {
            (On::Board(..), Some(PARTS)) => vec![(Field::Name, "Designator", 88.0), (Field::Value, "Comment", 140.0), (Field::Source, "Footprint", 0.0), (Field::Layer, "Layer", 100.0)],
            (On::Board(..), Some(_)) => vec![(Field::Name, "Net", 0.0), (Field::Layer, "Layer", 120.0)],
            (On::Board(..), None) => vec![(Field::Kind, "Kind", 88.0), (Field::Name, "Designator or net", 0.0), (Field::Layer, "Layer", 120.0)],
            (On::Sheet(..), Some(PARTS)) => vec![(Field::Name, "Designator", 88.0), (Field::Value, "Value", 140.0), (Field::Source, "Library Reference", 0.0)],
            (On::Sheet(..), Some(_)) => vec![(Field::Name, "Name", 0.0)],
            (On::Sheet(..), None) => vec![(Field::Kind, "Kind", 120.0), (Field::Name, "Name", 0.0)],
        };
        out.extend(place);
        match (self, kind) {
            (On::Board(..), Some(PARTS)) => out.extend([(Field::Rotation, "Rotation, °", 72.0), (Field::Locked, "Locked", 52.0)]),
            (On::Sheet(..), Some(PARTS)) => out.push((Field::Rotation, "Rotation, °", 72.0)),
            (On::Board(..), _) => out.push((Field::Size, "Size", 110.0)),
            _ => {}
        }
        out
    }
}

/// An angle without needless zeros.
fn angle(a: f64) -> String {
    let s = format!("{a:.2}");
    s.trim_end_matches('0').trim_end_matches('.').into()
}

/// The edits, document, kind, search and, when only the selection is listed, its hash.
type Key = (u64, usize, Option<&'static str>, String, Option<u64>);

/// The kinds of object there are and how many of each.
type Kinds = Vec<(&'static str, usize)>;

/// What one of the two lists remembers.
pub struct List {
    edit: bool,
    /// List only what is selected.
    selected: bool,
    kind: Option<&'static str>,
    search: String,
    editing: Option<Editing>,
    kinds: Kept<(u64, usize), Rc<Kinds>>,
    rows: Kept<Key, Rc<Vec<Place>>>,
    /// The rows of the last frame: the cell being typed in is one of these.
    last: Rc<Vec<Place>>,
    selection: Kept<u64, Rc<HashSet<Sel>>>,
    count: Kept<(Key, u64), usize>,
}

impl Default for List {
    fn default() -> Self {
        Self { edit: true, selected: false, kind: Some(PARTS), search: String::new(), editing: None, kinds: Kept::default(), rows: Kept::default(), last: Rc::default(), selection: Kept::default(), count: Kept::default() }
    }
}

impl List {
    /// Another project is open.
    pub fn forget(&mut self) {
        *self = Self { edit: self.edit, ..Self::default() };
    }

    /// The rows, made again only when the design or what is listed changed.
    fn make(&mut self, on: On, key: &Key, selection: &HashSet<Sel>) -> Rc<Vec<Place>> {
        let rows = self.rows.get(key.clone(), || {
            let holds = |s: &str| super::project_find::holds(s, &key.3);
            let mut rows: Vec<Place> = on.all().into_iter().filter(|(kind, p)| {
                let (value, source) = on.part(*p);
                key.2.is_none_or(|k| k == *kind) && (key.4.is_none() || selection.contains(&p.sel)) && (key.3.is_empty() || holds(on.name(*p)) || holds(value) || holds(source))
            }).map(|r| r.1).collect();
            if key.2 == Some(PARTS) {
                rows.sort_by_cached_key(|p| designator_key(on.name(*p)));
            }
            Rc::new(rows)
        }).clone();
        if !Rc::ptr_eq(&rows, &self.last) {
            // The cell being typed in may be in another row now.
            let was = self.editing.as_ref().and_then(|e| self.last.get(e.row)).map(|p| p.sel);
            let now = was.and_then(|s| rows.iter().position(|p| p.sel == s));
            match (&mut self.editing, now) {
                (Some(e), Some(row)) => e.row = row,
                (editing, _) => *editing = None,
            }
            self.last = rows.clone();
        }
        rows
    }

    /// The choices above the table, and how many rows there are. True when they are to be copied.
    fn choices(&mut self, ui: &mut Ui, locked: bool, kinds: &[(&'static str, usize)], count: &str) -> bool {
        let mut copy = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let edit = if locked { "Board Planning Mode leaves the parts as they are: edit in 2D Layout Mode" } else { "Click a cell to change it" };
            if let Some(on) = prop_rows::segmented_in(ui, vec2(104.0, CONTROL), self.edit && !locked, &[(false, "View", "Only look, and select rows"), (true, "Edit", edit)]) {
                self.edit = if locked { self.edit } else { on };
            }
            prop_rows::dropdown_in(ui, vec2(150.0, CONTROL), if self.selected { "Selected objects" } else { "All objects" }, |ui| {
                for (on, name) in [(false, "All objects"), (true, "Selected objects")] {
                    if ui.selectable_label(self.selected == on, name).clicked() {
                        self.selected = on;
                    }
                }
            });
            let name = |k: Option<&str>| k.map_or("All kinds".into(), |k| kind_words(k, 2));
            prop_rows::dropdown_in(ui, vec2(150.0, CONTROL), &name(self.kind), |ui| {
                let all: usize = kinds.iter().map(|k| k.1).sum();
                for (k, n) in std::iter::once((None, all)).chain(kinds.iter().map(|k| (Some(k.0), k.1))) {
                    if ui.selectable_label(self.kind == k, format!("{} ({n})", name(k))).clicked() {
                        // The columns differ.
                        (self.kind, self.editing) = (k, None);
                    }
                }
            });
            prop_rows::entry(ui, vec2(190.0, CONTROL), &mut self.search, "Search this list", false);
            let label = RichText::new(count).size(NOTE).color(solidcraft_theme::Tokens::get().form_dim);
            let mut end = |ui: &mut Ui| copy = button(ui, "Copy as table", "Copy these rows with their headings, to paste into a spreadsheet").clicked();
            if ui.available_width() > 280.0 {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    end(ui);
                    ui.label(label);
                });
            } else {
                ui.label(label);
                end(ui);
            }
        });
        copy
    }
}

impl Shell {
    pub(super) fn pn_pcb_list(&mut self, ui: &mut Ui) {
        match self.board_index() {
            Some(bi) => self.pn_list(ui, 0, bi),
            None => empty(ui, "", "Open a PCB document to list what is on it.", |_| {}),
        }
    }

    pub(super) fn pn_sch_list(&mut self, ui: &mut Ui) {
        match self.sheet_index() {
            Some(si) => self.pn_list(ui, 1, si),
            None => empty(ui, "", "Open a schematic document to list what is on it.", |_| {}),
        }
    }

    /// The list of `side` (0 for a board): the document `doc`.
    fn pn_list(&mut self, ui: &mut Ui, side: usize, doc: usize) {
        let project = &self.session.project;
        let on = match side {
            0 => project.boards.get(doc).map(|b| On::Board(doc, b)),
            _ => project.sheets.get(doc).map(|s| On::Sheet(doc, s)),
        };
        let Some(on) = on else { return };
        // Board Planning Mode leaves the board's objects alone.
        let locked = side == 0 && self.plan_on();
        let (edits, mm) = (self.session.edits, self.units_mm);
        let hash = BuildHasherDefault::<DefaultHasher>::default().hash_one(&self.session.selection);
        let list = &mut self.pn.lists[side];
        let selection = list.selection.get(hash, || Rc::new(self.session.selection.iter().copied().collect())).clone();
        let kinds = list.kinds.get((edits, doc), || {
            let mut kinds: Vec<(&str, usize)> = vec![(PARTS, 0)];
            for (kind, _) in on.all() {
                match kinds.iter_mut().find(|k| k.0 == kind) {
                    Some(k) => k.1 += 1,
                    None => kinds.push((kind, 1)),
                }
            }
            Rc::new(kinds)
        }).clone();
        let key = (edits, doc, list.kind, list.search.trim().to_lowercase(), list.selected.then_some(hash));
        let rows = list.make(on, &key, &selection);
        let chosen = *list.count.get((key, hash), || rows.iter().filter(|p| selection.contains(&p.sel)).count());
        let copy = list.choices(ui, locked, &kinds, &format!("{}, {chosen} selected", plural(rows.len(), list.kind.unwrap_or("object"))));
        ui.add_space(2.0);

        let mut fields = on.columns(list.kind);
        // The name gets the width that is left, or a readable one when the list scrolls sideways.
        let taken: f32 = fields.iter().map(|f| f.2 + 8.0).sum();
        let left = (ui.available_width() - taken).max(140.0);
        fields.iter_mut().filter(|f| f.2 == 0.0).for_each(|f| f.2 = left);
        let unit = if mm { "mm" } else { "mil" };
        let titles: Vec<String> = fields.iter().map(|f| if matches!(f.0, Field::X | Field::Y | Field::Size) { format!("{}, {unit}", f.1) } else { f.1.into() }).collect();
        let cols: Vec<Col> = fields.iter().zip(&titles).map(|(f, title)| Col { title, width: f.2, right: matches!(f.0, Field::X | Field::Y | Field::Size | Field::Rotation) }).collect();
        if copy {
            let line = |cells: Vec<String>| cells.iter().map(|c| c.replace(['\t', '\n', '\r'], " ")).collect::<Vec<_>>().join("\t") + "\n";
            let table = rows.iter().map(|p| line(fields.iter().map(|f| on.cell(*p, f.0, mm)).collect()));
            ui.ctx().copy_text(std::iter::once(line(titles.clone())).chain(table).collect());
        }
        let edit = list.edit && !locked;
        if !edit {
            list.editing = None;
        }
        let can = |row: usize, col: usize| on.editable(rows[row], fields[col].0);
        let table = Table { id: ["pcb_list", "sch_list"][side], cols: &cols, rows: rows.len(), tip: "", selected: |i: usize| selection.contains(&rows[i].sel), cell: |row: usize, col: usize| on.cell(rows[row], fields[col].0, mm) };
        let done = table.show_in(ui, height_left(ui, 160.0) + soon_room(), edit.then_some((&mut list.editing, &can)));
        if rows.is_empty() {
            crate::shell::panel_parts::dim(ui, if list.selected { "Nothing that is selected is of this kind" } else { "Nothing here matches" });
        }
        let only_selected = list.selected;
        let change = done.changed.map(|(row, col, text)| (rows[row], fields[col].0, text));
        let mut run = change.map(|(p, f, text)| self.list_change(side, doc, p, f, &text));
        if let Some((row, col)) = done.picked {
            let sel = rows[row].sel;
            let was = selection.contains(&sel);
            if edit && was && fields[col].0 == Field::Locked && let Some(c) = self.session.project.boards.get(doc).and_then(|b| b.components.get(rows[row].at)) {
                run = Some(Ok(("pcb.component.set", json!({"board": doc, "designator": c.designator, "locked": !c.locked}))));
            }
            if ui.input(|i| i.modifiers.command) {
                let mut all = self.session.selection.clone();
                if was { all.retain(|s| *s != sel) } else { all.push(sel) }
                self.pn_select(all);
            } else if !only_selected {
                self.pn_select(vec![sel]);
            }
        }
        match run {
            Some(Ok(command)) => self.engine_each([command]),
            Some(Err(e)) => self.messages.push(e),
            None => {}
        }
    }

    /// The command that puts `text` in a cell, or what to type instead.
    fn list_change(&self, side: usize, doc: usize, p: Place, f: Field, text: &str) -> Result<(&'static str, Value), String> {
        let project = &self.session.project;
        let length = || {
            let unit = if self.units_mm { "mm" } else { "mil" };
            self.pn_parse(text).ok_or_else(|| format!("\"{text}\" is not a length: type a number in {unit}, or one with its unit such as 2.5mm or 100mil"))
        };
        if side == 0 && p.part {
            let mut v = match f {
                Field::Name => json!({"new_designator": text.trim()}),
                Field::Value => json!({"comment": text}),
                Field::X => json!({"x": length()?}),
                Field::Y => json!({"y": length()?}),
                _ => json!({"rotation": text.trim().trim_end_matches('°').parse::<f64>().ok().filter(|a| a.is_finite()).ok_or_else(|| format!("\"{text}\" is not an angle: type degrees, such as 90"))?}),
            };
            v["board"] = json!(doc);
            v["designator"] = json!(project.boards[doc].components[p.at].designator);
            return Ok(("pcb.component.set", v));
        }
        let on = if side == 0 { On::Board(doc, &project.boards[doc]) } else { On::Sheet(doc, &project.sheets[doc]) };
        let at = on.at(p).unwrap_or_default();
        match (f, p.sel) {
            (Field::Name | Field::Value, Sel::Sheet { sheet, id }) => Ok(("sch.set_param", json!({"sheet": sheet, "id": id, "name": if f == Field::Name { "Designator" } else { "Value" }, "value": text}))),
            (Field::X, _) => Ok(("edit.move", json!({"items": [p.sel], "dx": length()? - at.x, "dy": 0}))),
            _ => Ok(("edit.move", json!({"items": [p.sel], "dx": 0, "dy": length()? - at.y}))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::DocKind;
    use crate::shell::popout::fake;
    use egui::{Event, Key as Press, Modifiers, PointerButton, Pos2, Rect, pos2};

    /// A board with R7 (at 10mm), R10 and R2 on it, and the frames of its list.
    struct Rig {
        ctx: egui::Context,
        shell: Shell,
        wide: f32,
    }

    impl Rig {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let mut shell = Shell::new(&ctx, None);
            shell.active = shell.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("the new project has a board");
            for (i, d) in ["R7", "R10", "R2"].into_iter().enumerate() {
                shell.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [format!("{}mm", 10 * (i + 1)), "10mm"], "designator": d})).unwrap();
            }
            Self { ctx, shell, wide: 1100.0 }
        }

        fn frame(&mut self, events: Vec<Event>) -> (Vec<(String, Rect)>, Vec<String>) {
            let screen_rect = Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(self.wide, 400.0)));
            let mut out = self.ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| self.shell.pn_pcb_list(ui));
            out.textures_delta.clear();
            let copied = out.platform_output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            }).collect();
            (fake::text(&out.shapes), copied)
        }

        fn at(&mut self, text: &str) -> Pos2 {
            self.frame(vec![]);
            let shown = self.frame(vec![]).0;
            shown.iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text} in {shown:?}")).1.center()
        }

        fn click(&mut self, pos: Pos2) -> Vec<String> {
            self.frame(vec![Event::PointerMoved(pos)]);
            let copied = [true, false].into_iter().flat_map(|pressed| self.frame(vec![Event::PointerButton { pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE }]).1).collect();
            // The box of a cell opens in the next frame.
            self.frame(vec![]);
            copied
        }

        fn enter(&mut self) {
            self.frame(vec![Event::Key { key: Press::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
            self.frame(vec![]);
        }

        /// Click a cell, type more in it and press Enter.
        fn retype(&mut self, cell: &str, more: &str) {
            let at = self.at(cell);
            self.click(at);
            self.frame(vec![Event::Text(more.into())]);
            self.enter();
        }

        fn part(&self, i: usize) -> &pcb::Component {
            &self.shell.session.project.boards[0].components[i]
        }
    }

    #[test]
    fn the_list_panel_is_read_only_in_planning_mode() {
        let mut rig = Rig::new();
        rig.shell.dispatch("view.board_planning_mode");
        rig.retype("R7", "9");
        assert_eq!(rig.part(0).designator, "R7");
        rig.shell.dispatch("view.2d_layout_mode");
        rig.retype("R7", "9");
        assert_eq!(rig.part(0).designator, "R79", "the list edits in 2D");
    }

    #[test]
    fn cells_move_and_lock_a_part_and_say_what_a_length_is() {
        let mut rig = Rig::new();
        rig.shell.units_mm = true;
        let x = rig.at("20");
        rig.click(x);
        rig.frame(vec![Event::Text(".5".into())]);
        rig.enter();
        assert_eq!(rig.part(1).placement.at, Point { x: 20_500_000, y: 10_000_000 });
        rig.retype("30", "abc");
        assert_eq!(rig.part(2).placement.at.x, 30_000_000);
        assert!(rig.shell.messages.last().unwrap().contains("30abc\" is not a length"), "{:?}", rig.shell.messages.last());
        // The first click on Locked picks the row, the second turns it.
        let heading = rig.at("Locked");
        let row = rig.at("R7");
        let locked = pos2(heading.x, row.y);
        rig.click(locked);
        assert!(!rig.part(0).locked);
        rig.click(locked);
        assert!(rig.part(0).locked);
        rig.shell.pn.lists[0].edit = false;
        rig.click(locked);
        assert!(rig.part(0).locked, "View changes nothing");
    }

    #[test]
    fn the_rows_are_in_order_searched_and_copied() {
        let mut rig = Rig::new();
        let at = rig.at("Copy as table");
        let copied = rig.click(at).pop().expect("a table is copied");
        let first: Vec<&str> = copied.lines().map(|l| l.split('\t').next().unwrap()).collect();
        assert_eq!(first, ["Designator", "R2", "R7", "R10"]);
        assert!(copied.lines().all(|l| l.split('\t').count() == 8), "{copied}");
        rig.shell.pn.lists[0].search = "r1".into();
        rig.at("R10");
        assert_eq!(rig.shell.pn.lists[0].last.len(), 1);
        // Idle frames keep the rows; only the selection can be listed.
        let kept = Rc::as_ptr(&rig.shell.pn.lists[0].last);
        rig.frame(vec![]);
        assert_eq!(Rc::as_ptr(&rig.shell.pn.lists[0].last), kept);
        rig.shell.pn.lists[0].search.clear();
        rig.shell.pn.lists[0].selected = true;
        rig.frame(vec![]);
        assert!(rig.shell.pn.lists[0].last.is_empty());
        let id = rig.part(2).id.0;
        rig.shell.pn_select(vec![Sel::Board { board: 0, id }]);
        rig.at("1 component, 1 selected");
        // In a narrow dock every choice is still there.
        rig.wide = 300.0;
        for text in ["Edit", "Selected objects", "Components", "Copy as table", "R2"] {
            assert!(rig.at(text).x < 300.0, "{text}");
        }
    }

    #[test]
    fn typing_goes_on_in_the_same_part_when_the_rows_change() {
        let mut rig = Rig::new();
        let at = rig.at("R7");
        rig.click(at);
        rig.frame(vec![Event::Text("0".into())]);
        rig.shell.session.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["40mm", "10mm"], "designator": "C1"})).unwrap();
        rig.frame(vec![]);
        rig.enter();
        assert_eq!(rig.part(0).designator, "R70");
    }

    #[test]
    fn more_than_one() {
        assert_eq!(["Bus", "Bus Entry", "Via"].map(|k| kind_words(k, 2)), ["Buses", "Bus Entries", "Vias"]);
        assert_eq!((kind_words("Via", 1), angle(90.0), angle(12.5)), ("Via".into(), "90".into(), "12.5".into()));
    }
}
