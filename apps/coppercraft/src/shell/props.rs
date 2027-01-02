//! Properties: the fields every kind of object is described with, and how they are drawn. The
//! selection is read once into a [`view::View`] and drawn from that until it or the design changes.

pub mod board;
pub mod net_len;
#[cfg(test)]
mod speed;
#[cfg(test)]
pub mod tests;
#[cfg(test)]
mod generic_tests;
#[cfg(test)]
mod mpn_tests;
mod sheet;
pub mod view;

use super::panels::{cell_lines, eye, len_number, trust_badge, with_unit};
use super::panel_parts::{Col, Table};
use super::panel_rows::ROW;
use super::prop_rows::{self as rows, Shown};
use super::{Shell, font_pick, net_pick, panel_fields, soon, tool_rows};
use coppercraft_model::geom::Coord;
use coppercraft_model::pcb::TextFont;
use egui::{Color32, Id, Ui};
use serde_json::{Value, json};
use solidcraft_theme::Tokens;

/// How a field is edited.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ed {
    Text,
    /// Text of several lines: Enter starts a new line, clicking away commits.
    Lines,
    Len,
    /// Degrees.
    Deg,
    /// A whole number.
    Count,
    Check,
    /// A fixed list: (label, value as a JSON literal).
    Pick(&'static [(&'static str, &'static str)]),
    /// An editable drop-down of the field's `choices`; typing another name is allowed.
    Combo,
    /// Either/or: (value as a JSON literal, label, hover text).
    Seg(&'static [(&'static str, &'static str, &'static str)]),
    /// A net of the board, or none.
    Net,
    /// One of a list of [`Lists`], by its name.
    From(Of),
    /// A font as JSON. The name is what the stroke font is called here.
    Font(&'static str),
    /// Text with an eye that shows it on the sheet.
    Eyed(bool),
    /// Opens a window to choose in.
    Opener,
    /// The part's "Verified" parameter.
    Trust,
    Info,
    /// A color as #RRGGBB beside a swatch of its default `Color32`.
    Color(Color32),
    /// The placed part's MPN, with its suggestions.
    Mpn,
}

/// Which of [`Lists`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Of {
    Copper,
    Print,
    Drawing,
    Boards,
    Order,
    /// What a No ERC marker waives.
    Waived,
    /// The packages of a generic part.
    Package,
    /// The pinouts of its current package.
    Pinout,
}

/// What the lists of the panel offer: the name and the value a command takes.
#[derive(Default)]
pub struct Lists {
    pub nets: Vec<String>,
    pub copper: Vec<(String, Value)>,
    pub print: Vec<(String, Value)>,
    pub drawing: Vec<(String, Value)>,
    pub boards: Vec<(String, Value)>,
    /// The places in the pour order.
    pub order: Vec<(String, Value)>,
    pub waived: Vec<(String, Value)>,
    pub packages: Vec<(String, Value)>,
    pub pinouts: Vec<(String, Value)>,
    /// The datasheet each pinout was read from, in step with `pinouts`.
    pub pinout_tips: Vec<String>,
    /// The MPNs that fit the selected part, or None when suggestions do not apply.
    pub mpns: Option<Vec<Value>>,
}

/// One row: its section, label, the property it sets, editor and current value (text for Text, Len
/// and Info, "true"/"false" for Check, the JSON literal for Pick and Seg, the name for Net and From).
#[derive(Clone, Debug)]
pub struct Field {
    pub section: &'static str,
    pub label: String,
    pub prop: String,
    pub ed: Ed,
    pub now: String,
    pub choices: Vec<String>,
}

/// One change made in the panel. An eye or an opener has no value.
#[derive(Debug)]
pub struct Set {
    pub prop: String,
    pub ed: Ed,
    pub value: Value,
}

/// What a value the selected objects disagree on is written as.
pub const MIXED: &str = "*";
pub const NO_NET: &str = "No Net";

/// The box a picked net goes to.
pub const NET_BOX: &str = "prop-net";

/// The rows every object has, from each one's own; a value they disagree on becomes `*`.
pub fn merged(mut each: impl Iterator<Item = Vec<Field>>) -> Vec<Field> {
    let mut rows = each.next().unwrap_or_default();
    for theirs in each {
        rows.retain_mut(|r| match theirs.iter().find(|t| t.section == r.section && t.label == r.label && t.prop == r.prop) {
            Some(t) => {
                if t.now != r.now {
                    r.now = MIXED.into();
                }
                true
            }
            None => false,
        });
    }
    rows
}

/// A label such as "Width (mm)" as the label and the unit its box shows.
pub fn unit_of(label: &str) -> (&str, &str) {
    label.split_once(" (").map_or((label, ""), |(l, u)| (l, u.trim_end_matches(')')))
}

/// A box for `now`. Values that differ show as a hint.
pub fn text(ui: &mut Ui, id: &str, width: f32, now: &str, unit: &str) -> Option<String> {
    let (value, hint) = match now {
        MIXED => ("", "Mixed"),
        // A length left to the board's rules. Emptying the box goes back to it.
        "rule" if !unit.is_empty() => ("", "Board rule"),
        now => (now, ""),
    };
    rows::field(ui, id, width, Shown { value, hint, unit })
}

/// Two boxes on one row, such as X and Y.
pub fn pair<'a>(ui: &mut Ui, (label, tip): (&str, &str), id: &str, boxes: [(&'a str, &str, &str); 2]) -> Option<(&'a str, String)> {
    rows::row(ui, label, tip, |ui| {
        let width = (ui.available_width() - 10.0) / 2.0;
        let mut out = None;
        for (key, now, unit) in boxes {
            if let Some(v) = text(ui, &format!("{id}.{key}"), width, now, unit) {
                out = Some((key, v));
            }
        }
        out
    })
}

/// The row of one field, with the value it was given. Lengths come back with their unit.
pub fn field_row(ui: &mut Ui, id: &str, f: &Field, tip: &str) -> Option<Value> {
    let (label, unit) = unit_of(&f.label);
    let typed = |ui: &mut Ui| text(ui, &format!("{id}.{}", f.prop), ui.available_width(), &f.now, unit);
    match f.ed {
        Ed::Check => rows::toggle(ui, label, tip, (f.now != MIXED).then_some(f.now == "true")).map(|on| json!(on)),
        Ed::Combo => rows::row(ui, label, tip, |ui| {
            let (value, hint) = if f.now == MIXED { ("", "Mixed") } else { (f.now.as_str(), "") };
            let choices: Vec<&str> = f.choices.iter().map(String::as_str).collect();
            rows::combo(ui, format!("{id}.{}", f.prop), ui.available_width(), Shown { value, hint, unit: "" }, &choices).map(|t| json!(t))
        }),
        Ed::Pick(choices) => rows::row(ui, label, tip, |ui| pick(ui, choices, &f.now)),
        Ed::Seg(choices) => rows::row(ui, label, tip, |ui| rows::segmented(ui, ui.available_width(), f.now.as_str(), choices)).and_then(|v| serde_json::from_str(v).ok()),
        Ed::Color(default) => rows::row(ui, label, tip, |ui| {
            let (value, hint) = match f.now.as_str() {
                MIXED => ("", "Mixed"),
                now => (now, "Default"),
            };
            tool_rows::color_swatch(ui, value, default);
            rows::field(ui, format!("{id}.{}", f.prop), ui.available_width(), Shown { value, hint, unit }).map(|t| json!(t))
        }),
        ed => rows::row(ui, label, tip, typed).map(|t| json!(if ed == Ed::Len { with_unit(&t, false) } else { t })),
    }
}

/// A list of (name, JSON literal). `now` is a literal or [`MIXED`].
pub fn pick(ui: &mut Ui, choices: &[(&str, &str)], now: &str) -> Option<Value> {
    let shown = choices.iter().find(|c| c.1 == now).map_or(if now == MIXED { "Mixed" } else { now }, |c| c.0);
    choose(ui, ui.available_width(), shown, choices.iter().map(|c| (c.0, c.1 == now, c.1))).and_then(|v| serde_json::from_str(v).ok())
}

/// A drop-down of (name, whether it is the one now, value). Gives the value of another one picked.
pub fn choose<'a, T>(ui: &mut Ui, width: f32, shown: &str, choices: impl Iterator<Item = (&'a str, bool, T)>) -> Option<T> {
    let mut out = None;
    rows::dropdown(ui, width, shown, |ui| {
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for (name, on, value) in choices {
                if ui.selectable_label(on, name).clicked() && !on {
                    out = Some(value);
                }
            }
        });
    });
    out
}

/// Rows with a line above when they are a section of the panel, without when they are in a fold.
pub fn group(ui: &mut Ui, ruled: bool, add: impl FnOnce(&mut Ui)) {
    if ruled { rows::section(ui, add) } else { add(ui) }
}

/// "Bus Entry" for one, "Bus Entries" for more.
pub fn kind_words(kind: &str, n: usize) -> String {
    match kind {
        _ if n == 1 => kind.into(),
        "pad or shape of a part" => "pads or shapes of a part".into(),
        k if k.ends_with('s') => format!("{k}es"),
        k if k.ends_with("ry") => format!("{}ies", &k[..k.len() - 1]),
        k => format!("{k}s"),
    }
}

/// "2 bus entries": how many, in a line of words.
pub fn plural(n: usize, one: &str) -> String {
    let name = kind_words(one, n);
    format!("{n} {}", if one == "No ERC" { name } else { name.to_lowercase() })
}

/// A length for a line of words: "219.09 mil".
pub fn spaced(c: Coord, mm: bool) -> String {
    format!("{} {}", len_number(c, mm), if mm { "mm" } else { "mil" })
}

/// Sections whose rows say what they are, so they have no heading.
const PLAIN: [&str; 6] = ["", "General", "Location", "Library", "Shape", "Range"];

/// Labels too long to sit beside their box, and what they are there. The whole one is the hover text.
fn short(label: &str) -> &str {
    match label {
        "Design Item ID" => "Item ID",
        "Library Reference" => "Library",
        "Override Text" => "Override",
        "Column Spacing" => "Column gap",
        "Row Spacing" => "Row gap",
        "Border Color" => "Border",
        "Hole Size" => "Hole",
        "Stroke Width" => "Stroke",
        "Harness Type" => "Harness",
        "Connect Style" => "Connect",
        "Remove necks" => "Necks under",
        l => l,
    }
}

/// How the rows of one selection are drawn.
pub struct Look<'a> {
    /// Its place in the panel, so each Net box has its own eyedropper.
    pub group: usize,
    /// Names the objects, so a half-typed value stays with them.
    pub id: &'a str,
    pub lists: &'a Lists,
    pub mm: bool,
    /// A few words under the row of a property.
    pub note: Option<&'a (&'static str, String)>,
    /// More notes under rows, such as what a generic part waits for.
    pub notes: &'a [(&'static str, String)],
}

/// "Start X" and "Start Y" as "Start": two fields that share a row.
fn point<'a>(a: &'a Field, b: &Field) -> Option<&'a str> {
    let (x, y) = (unit_of(&a.label).0, unit_of(&b.label).0);
    let name = x.strip_suffix('X').filter(|n| y.strip_suffix('Y') == Some(n) && a.ed == Ed::Len)?;
    Some(if matches!(name, "" | "Location ") { "Position" } else { name.trim_end() })
}

impl Look<'_> {
    /// `fields` under their sections, with what was changed.
    pub fn sections<'f>(&self, ui: &mut Ui, cells: &mut Cells, fields: impl Iterator<Item = &'f Field>) -> Vec<Set> {
        let fields: Vec<&Field> = fields.collect();
        let mut out = vec![];
        for part in fields.chunk_by(|a, b| a.section == b.section) {
            rows::section(ui, |ui| {
                if !PLAIN.contains(&part[0].section) {
                    rows::heading(ui, part[0].section);
                }
                self.lines(ui, cells, part, &mut out);
            });
        }
        out
    }

    pub fn lines(&self, ui: &mut Ui, cells: &mut Cells, fields: &[&Field], out: &mut Vec<Set>) {
        let mut n = 0;
        while let Some(f) = fields.get(n) {
            n += 1;
            if let Some(b) = fields.get(n) && let Some(name) = point(f, b) {
                n += 1;
                let tip = format!("{} and {}", f.label, b.label);
                if let Some((prop, v)) = pair(ui, (name, &tip), self.id, [(&f.prop, self.bare(&f.now), "X"), (&b.prop, self.bare(&b.now), "Y")]) {
                    out.push(Set { prop: prop.into(), ed: Ed::Len, value: json!(v) });
                }
            } else {
                self.line(ui, cells, f, out);
            }
            if let Some((_, note)) = self.note.filter(|note| note.0 == f.prop) {
                rows::note(ui, note);
            }
            for (_, note) in self.notes.iter().filter(|note| note.0 == f.prop) {
                rows::note(ui, note);
            }
        }
    }

    /// A length without its unit, which the box shows by itself.
    fn bare<'v>(&self, now: &'v str) -> &'v str {
        now.strip_suffix(self.unit()).unwrap_or(now)
    }

    fn unit(&self) -> &'static str {
        if self.mm { "mm" } else { "mil" }
    }

    fn line(&self, ui: &mut Ui, cells: &mut Cells, f: &Field, out: &mut Vec<Set>) {
        let label = short(&f.label);
        let tip = if label != f.label { &f.label } else { hint(&f.prop) };
        let mixed = f.now == MIXED;
        let mut set = |ed, value: Value| out.push(Set { prop: f.prop.clone(), ed, value });
        let boxed = |ui: &mut Ui, less: f32, now: &str, unit| text(ui, &format!("{}.{}", self.id, f.prop), ui.available_width() - less, now, unit);
        match f.ed {
            Ed::Check | Ed::Combo | Ed::Pick(_) | Ed::Seg(_) | Ed::Color(_) => {
                if let Some(v) = field_row(ui, self.id, &Field { label: label.into(), ..f.clone() }, tip) {
                    set(f.ed, v);
                }
            }
            Ed::Text | Ed::Len | Ed::Deg | Ed::Count => {
                let (now, unit) = match f.ed {
                    Ed::Len => (self.bare(&f.now), self.unit()),
                    Ed::Deg => (f.now.as_str(), "\u{b0}"),
                    _ => (f.now.as_str(), ""),
                };
                if let Some(v) = rows::row(ui, label, tip, |ui| boxed(ui, 0.0, now, unit)) {
                    set(f.ed, if f.prop == "mask_expansion" && v.trim().is_empty() { Value::Null } else { json!(v) });
                }
            }
            Ed::Lines => {
                let v = rows::row(ui, label, tip, |ui| cell_lines(ui, cells, format!("{}:{}", self.id, f.prop), &f.now));
                if let Some(v) = v.filter(|v| v != MIXED) {
                    set(f.ed, json!(v));
                }
            }
            Ed::Eyed(on) => rows::row(ui, label, tip, |ui| {
                if let Some(v) = boxed(ui, 28.0, &f.now, "") {
                    set(f.ed, json!(v));
                }
                if eye(ui, on, if on { "Shown on the sheet: click to hide" } else { "Hidden: click to show on the sheet" }) {
                    set(f.ed, Value::Null);
                }
            }),
            Ed::Net => {
                let picked = rows::row(ui, label, "The net it is on", |ui| {
                    let shown = if mixed { "Mixed" } else { &f.now };
                    let nets = std::iter::once(NO_NET).chain(self.lists.nets.iter().map(String::as_str));
                    let picked = choose(ui, ui.available_width() - 30.0, shown, nets.map(|n| (n, n == f.now, n))).map(str::to_string);
                    picked.or(net_pick::button(ui, (NET_BOX, self.group)).filter(|n| *n != f.now))
                });
                if let Some(n) = picked {
                    set(f.ed, if n == NO_NET { Value::Null } else { json!(n) });
                }
            }
            Ed::From(of) => {
                let list = match of {
                    Of::Copper => &self.lists.copper,
                    Of::Print => &self.lists.print,
                    Of::Drawing => &self.lists.drawing,
                    Of::Boards => &self.lists.boards,
                    Of::Order => &self.lists.order,
                    Of::Waived => &self.lists.waived,
                    Of::Package => &self.lists.packages,
                    Of::Pinout => &self.lists.pinouts,
                };
                let shown = if mixed { "Mixed" } else { &f.now };
                if matches!(of, Of::Package | Of::Pinout) {
                    if let Some(v) = super::panels::generic_props::choice_row(ui, label, tip, shown, of, self.lists) {
                        set(f.ed, v);
                    }
                } else if let Some(v) = rows::row(ui, label, tip, |ui| choose(ui, ui.available_width(), shown, list.iter().map(|(n, v)| (n.as_str(), *n == f.now, v)))) {
                    set(f.ed, v.clone());
                }
            }
            Ed::Font(stroke) => {
                if let Some(v) = font_rows(ui, (label, stroke), serde_json::from_str(&f.now).ok().as_ref(), "") {
                    set(f.ed, v);
                }
            }
            Ed::Opener => {
                if rows::row(ui, label, tip, |ui| rows::opener(ui, ui.available_width(), if f.now.is_empty() { "Choose" } else { &f.now })).clicked() {
                    set(f.ed, Value::Null);
                }
            }
            Ed::Trust => {
                let (name, colour, tip) = trust_badge(Some(&f.now));
                rows::say(ui, label, "", name, colour).on_hover_text(tip);
            }
            Ed::Mpn => {
                if let Some(v) = super::panels::mpn_row::row(ui, self.id, label, tip, f, self.lists) {
                    set(f.ed, v);
                }
            }
            Ed::Info => {
                rows::say(ui, label, tip, &f.now, Tokens::get().text);
            }
        }
    }
}

/// Text of several lines being typed, by the field it is in.
type Cells = std::collections::HashMap<String, String>;

/// A font: its family, then bold and italic for one that has them. None shows Mixed. The parameters of
/// a new one start with `prefix`.
pub fn font_rows(ui: &mut Ui, (label, stroke): (&str, &'static str), font: Option<&TextFont>, prefix: &str) -> Option<Value> {
    let shown = font.map_or("Mixed", |f| font_pick::name(f, stroke));
    let mut out = None;
    rows::row(ui, label, "", |ui| rows::dropdown(ui, ui.available_width(), shown, |ui| out = font_pick::choices(ui, font, stroke)));
    if let Some(TextFont::TrueType { family, bold, italic }) = font {
        let with = |bold, italic| Some(TextFont::TrueType { family: family.clone(), bold, italic });
        if coppercraft_gerber::ttf::has_bold(family) && let Some(on) = rows::toggle(ui, "Bold", "", *bold) {
            out = with(on, *italic);
        }
        if let Some(on) = rows::toggle(ui, "Italic", "", *italic) {
            out = with(*bold, on);
        }
    }
    out.map(|f| Value::Object(font_pick::params(&f, prefix)))
}

/// What a property means, where its name does not say it.
fn hint(prop: &str) -> &'static str {
    match prop {
        "autoposition" => "On: Tidy Designators may move this text. Off: it stays where you put it. Turn it on to put it back beside its part.",
        "remove_islands" => "Leave out pieces of the pour that join nothing on its net",
        "min_width" => "Leave out copper narrower than this (Remove Necks Less Than)",
        "connect" => "How pads on the net join the pour",
        "colour" | "border_colour" | "fill_colour" | "text_colour" | "border_color" | "fill_color" => "As #RRGGBB. Empty for the usual colour.",
        "mirror" => "Flip left to right",
        "violation" => "What this marker keeps out of the electrical check",
        "locked" => "Clicks and drags leave it alone",
        "plated" => "Copper goes through the hole",
        "mask" => "Where solder mask leaves a via or pad bare",
        "mask_expansion" => "How far the solder mask opening reaches past the pad; negative shrinks it, empty follows the board rules",
        "mpn" => "The manufacturer part number: the order number to buy this part by",
        _ => "",
    }
}

/// A fold that remembers whether it is open under `key`, with a link at its right while it is open.
/// True when the link was clicked.
pub fn fold(ui: &mut Ui, (key, title): (&str, &str), summary: (&str, Color32), open: bool, link: Option<&str>, add: impl FnOnce(&mut Ui)) -> bool {
    let id = rows::window_id(ui, Id::unique(("prop-fold", key)));
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(open);
    let r = rows::fold_in(ui, title, if open && link.is_some() { ("", summary.1) } else { summary }, open);
    let linked = open && link.is_some_and(|text| rows::fold_link(ui, &r, text));
    if !linked && r.clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
        ui.ctx().request_repaint();
    }
    if open {
        rows::fold_body(ui, add);
    }
    linked
}

pub fn dim() -> Color32 {
    Tokens::get().text_dim
}

/// The fields of `kind` (a name in `ui/panel_fields.txt`) that are not built.
fn unbuilt(kind: &str) -> impl Iterator<Item = &'static str> {
    panel_fields::kind(kind).into_iter().flat_map(|k| &k.sections).flat_map(|s| &s.1).filter(|f| !f.1).map(|f| f.0.as_str())
}

pub fn soon_count(kind: &str) -> usize {
    unbuilt(kind).count()
}

pub fn coming_soon_rows(ui: &mut Ui, kind: &str) {
    unbuilt(kind).for_each(|f| soon::field_row(ui, f));
}

/// [`coming_soon_rows`] in a closed fold, when there are any.
pub fn coming_soon(ui: &mut Ui, kind: &str) {
    let n = soon_count(kind);
    if n > 0 {
        fold(ui, ("soon", "Coming soon"), (&n.to_string(), dim()), false, None, |ui| coming_soon_rows(ui, kind));
    }
}

/// A table of two columns that is only read, as high as its rows.
pub fn table(ui: &mut Ui, id: &str, heads: [&str; 2], rows: &[[String; 2]]) {
    let [first, second] = heads;
    let cols = [Col { title: first, width: ui.available_width() * 0.3, right: false }, Col { title: second, width: 0.0, right: false }];
    let cell = |row: usize, col: usize| rows[row][col].clone();
    Table { id, cols: &cols, rows: rows.len(), tip: "", selected: |_| false, cell }.show_in(ui, (rows.len() + 1) as f32 * ROW, None);
}

impl Shell {
    /// Properties while the Select tool is in hand and something is selected. False when nothing is.
    pub(super) fn selection_props(&mut self, ui: &mut Ui) -> bool {
        if !self.doc_open() {
            return false;
        }
        rows::body(ui, |ui| self.sheet_entry_props(ui) || self.pn_part_text_props(ui) || self.view_props(ui))
    }
}
