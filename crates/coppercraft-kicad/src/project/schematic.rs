//! A KiCad schematic as our sheets: one for each sheet file, however often KiCad uses it.

use super::board::VARIANT;
use super::nets::{protected, restored, unescaped};
use super::notes::Notes;
use super::sheets::{Tree, Use, sheet_name};
use super::symbol::{colour, shape};
use super::text::{Style as TextStyle, hidden, resolved, style, yes};
use super::variables::{Texts, Vars, of_sheets};
use super::{Imported, Origins, SheetText};
use crate::import::{child_text, num, p2, stroke_of, xy_list};
use crate::sexpr::Node;
use crate::symbols::KICAD_TEXT;
use coppercraft_connect::channels::{self, key_board_by_path};
use coppercraft_connect::kicad::{ALIAS_PARAM, TEXT_PARAM, TOP_PARAM};
use coppercraft_connect::{NetScope, Netlist, SCOPE_PARAM, netlist};
use coppercraft_model::contact::{Lines, entry_point, port_ends};
use coppercraft_model::frame::{Orientation, paper_named, paper_size};
use coppercraft_model::geom::{Coord, Point, mm, pt};
use coppercraft_model::pcb::COMPONENT_KIND;
use coppercraft_model::sch::{Blanket, ChannelPart, Dash, Font, FrameAlign, FrameStyle, Item, Justify, Kind, Label, LineStyle, LineWidth, ParameterSet, PartType, Port, PortIo, PortStyle, Shape, Sheet, SheetEntry, SheetSymbol, Side, Style, Text, TextFrame};
use coppercraft_model::sch_look::TEXT_H;
use coppercraft_model::variant::{PartRef, StoredVariant};
use coppercraft_model::{Id, Param, Project, stroke_font};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Half of KiCad's 100 mil grid times two: what a page's height is rounded to, so that what is on
/// KiCad's grid is on ours.
const GRID: Coord = 2_540_000;
/// How high a port is drawn.
const PORT_HEIGHT: Coord = 2_540_000;
/// A port is this much longer than its name needs, so that its far end meets no wire on the grid.
const OFF_GRID: Coord = 350_000;

/// One use of a placed symbol: what it is called there, and what KiCad's variants change.
#[derive(Clone)]
pub(super) struct Unit {
    pub designator: String,
    pub part: u32,
    pub variants: Vec<Node>,
}

/// A symbol that became a part.
pub(super) struct Placed {
    pub id: Id,
    /// By use of its sheet.
    pub units: Vec<Unit>,
    pub not_fitted: bool,
    /// Left out of the bill of materials, the position files or the board.
    pub out: [bool; 3],
    /// Only drawn: it is no part of the product.
    pub drawing: bool,
}

type Varying = BTreeSet<(usize, String)>;

/// A sheet while it is read.
pub(super) struct Sx<'a> {
    pub project: &'a mut Project,
    pub notes: Notes,
    origins: Origins,
    /// The variables of every sheet file, which one this is, and those that are the same in all its uses.
    texts: &'a [Texts],
    pub file: usize,
    vars: &'a Vars,
    /// The variables in the names of nets that differ by the use of a sheet, with its file.
    varying: &'a mut Varying,
    /// The fields of the symbol being read, by their names in capitals.
    pub field_vars: Vars,
    flip: Coord,
    /// The drawings of the symbols, by the name the placed ones give.
    pub lib: HashMap<&'a str, &'a Node>,
    pub uses: Vec<&'a Use>,
    /// The KiCad project's name.
    pub name: &'a str,
    /// The file each sheet symbol opens, by its uuid, and our sheet file for it.
    below: HashMap<&'a str, (usize, String)>,
    pub placed: Vec<Placed>,
    /// Where each port has its label's point.
    near: HashMap<Id, Point>,
    items: Vec<Item>,
    /// A name or value of "~" is an empty one, as KiCad wrote it before version 10.
    pub tilde: bool,
}

/// A KiCad text height as ours, where 0 is the usual one. Ours is the height of the line.
pub(super) fn text_size(height: Coord) -> Coord {
    if height == KICAD_TEXT { 0 } else { (height as f64 * TEXT_H as f64 / KICAD_TEXT as f64).round() as Coord }
}

pub(super) fn justify(s: &TextStyle) -> Justify {
    use Justify::*;
    let rows = [[TopLeft, TopCentre, TopRight], [MiddleLeft, MiddleCentre, MiddleRight], [BottomLeft, BottomCentre, BottomRight]];
    rows[(s.up + 1) as usize][(s.across + 1) as usize]
}

pub(super) fn dash(stroke: &Node) -> Dash {
    match child_text(stroke, "type") {
        Some("dash") => Dash::Dashed,
        Some("dot") => Dash::Dotted,
        Some("dash_dot" | "dash_dot_dot") => Dash::DashDot,
        _ => Dash::Solid,
    }
}

fn font(s: &TextStyle) -> Font {
    Font { size: text_size(s.height), face: s.font.clone() }
}

/// The size of the page, and the height that turns KiCad's Y, which goes down, into ours.
pub(crate) fn page(root: &Node) -> (Point, Coord) {
    let paper = root.find("paper");
    let name = paper.and_then(|p| p.arg(0)).unwrap_or("A4");
    let portrait = paper.is_some_and(|p| p.arg(1) == Some("portrait"));
    let inches = |w: f64, h: f64| pt(mm(w * 25.4), mm(h * 25.4));
    let size = match (name, paper) {
        ("User", Some(p)) => pt(mm(num(p, 1)), mm(num(p, 2))),
        ("A5", _) => pt(mm(210.0), mm(148.0)),
        ("USLetter", _) => inches(11.0, 8.5),
        ("USLegal", _) => inches(14.0, 8.5),
        ("USLedger", _) => inches(17.0, 11.0),
        _ => paper_named(name).or_else(|| paper_named("A4")).map_or(pt(mm(297.0), mm(210.0)), |p| paper_size(p, Orientation::Landscape)),
    };
    let size = if portrait { pt(size.y, size.x) } else { size };
    (size, (size.y + GRID / 2).div_euclid(GRID) * GRID)
}

fn io(shape: Option<&str>) -> PortIo {
    match shape {
        Some("input") => PortIo::Input,
        Some("output") => PortIo::Output,
        Some("bidirectional" | "tri_state") => PortIo::Bidirectional,
        _ => PortIo::Unspecified,
    }
}

/// `shape`, drawn with Y down, as it is with Y up.
fn upright(mut shape: Shape, flip: Coord) -> Shape {
    shape.map(&|p| pt(p.x, flip - p.y), 0.0);
    if let Shape::Arc { arc, .. } = &mut shape {
        (arc.start, arc.sweep) = ((-arc.start).rem_euclid(360.0), -arc.sweep);
    }
    shape
}

impl<'a> Sx<'a> {
    pub fn point(&self, p: (f64, f64)) -> Point {
        pt(mm(p.0), self.flip - mm(p.1))
    }

    /// Keep `kind` as what the KiCad object `n` is here.
    pub fn push(&mut self, n: &Node, kind: Kind, style: Style) -> Id {
        let id = self.project.new_id();
        let origin = self.origins.next(child_text(n, "uuid").unwrap_or(""));
        self.items.push(Item { id, origin: Some(origin), style, kind });
        id
    }

    pub(super) fn resolve(&mut self, text: &str, who: &str) -> String {
        resolve_vars(&self.field_vars, self.vars, text, &mut self.notes, who)
    }

    /// The same for the name of a net on the sheet of `file`. What differs by the use of that sheet
    /// stays a variable, for the netlist to fill in.
    pub(super) fn net_text(&mut self, text: &str, file: usize, who: &str) -> String {
        let of = &self.texts[file];
        let mut varying = |v: &str| {
            self.varying.insert((file, v.into()));
            format!("${{{v}}}")
        };
        resolved(text, |v| self.field_vars.get(&v.to_uppercase()).or_else(|| of.fixed.get(v)).cloned().or_else(|| of.varies(v).then(|| varying(v))), &mut self.notes, who)
    }

    /// The name on a label, or on a sheet pin, which KiCad reads as on the sheet `file` below.
    fn net_name(&mut self, n: &Node, file: usize) -> String {
        let text = n.arg(0).unwrap_or("");
        unescaped(&self.net_text(text, file, text))
    }

    /// The direction of a label or pin, to a quarter turn.
    fn turn(n: &Node) -> i64 {
        (n.find("at").map_or(0.0, |a| num(a, 2)) / 90.0).round() as i64 * 90
    }

    fn line(&mut self, n: &Node, bus: bool) {
        let points: Vec<Point> = xy_list(n).into_iter().map(|p| self.point(p)).collect();
        if points.len() < 2 {
            return;
        }
        let stroke = n.find("stroke");
        let width = Some(mm(stroke_of(n))).filter(|w| *w > 0).and_then(|w| LineWidth::ALL.into_iter().min_by_key(|l| (l.nm() - w).abs()));
        let style = LineStyle { width, color: stroke.and_then(colour) };
        let look = Style { dash: stroke.map(dash).unwrap_or_default(), ..Default::default() };
        self.push(n, if bus { Kind::Bus { points, style } } else { Kind::Wire { points, style } }, look);
    }

    /// A net class on a label or a directive, as a directive at the same place.
    fn directive(&mut self, n: &Node) {
        let mut params = vec![];
        for p in n.find_all("property") {
            let (name, value) = (p.arg(0).unwrap_or(""), p.arg(1).unwrap_or(""));
            if value.is_empty() {
                continue;
            }
            match name {
                "Netclass" => params.push(Param { name: "ClassName".into(), value: self.resolve(value, value) }),
                "Intersheetrefs" => {}
                _ if hidden(p) => self.notes.note(&format!("the hidden field {name} of a label is left out"), n.arg(0).unwrap_or("")),
                _ => self.field(p, name, value),
            }
        }
        if !params.is_empty() {
            let set = ParameterSet { at: self.point(p2(n, "at")), angle: (Self::turn(n) + 90).rem_euclid(360) as f64, params, ..Default::default() };
            self.push(n, Kind::ParameterSet(set), Style::default());
        }
    }

    /// A drawn field of a label or sheet as text, at the field's own place and style.
    fn field(&mut self, p: &Node, name: &str, value: &str) {
        let value = self.resolve(value, value);
        let shown = if yes(p, "show_name") { format!("{name}: {value}") } else { value };
        self.add_text(p, &shown);
    }

    fn label(&mut self, n: &Node) {
        let (text, s) = (self.net_name(n, self.file), style(n));
        let angle = Self::turn(n).rem_euclid(360) as f64;
        let look = Style { color: n.find("effects").and_then(|e| e.find("font")).and_then(colour), ..Default::default() };
        self.push(n, Kind::NetLabel(Label { at: self.point(p2(n, "at")), text, angle, size: text_size(s.height), font: s.font, justify: Justify::default() }), look);
        self.directive(n);
    }

    /// A global or hierarchical label.
    fn port(&mut self, n: &Node, global: bool) {
        let (name, s, at) = (self.net_name(n, self.file), style(n), self.point(p2(n, "at")));
        let kind = io(child_text(n, "shape"));
        let width = Port::fit_width(&name) + OFF_GRID;
        let turn = Self::turn(n).rem_euclid(360);
        // KiCad's arrow points at the wire for an input and away from it for an output.
        let back = turn >= 180;
        let style = match (kind, back) {
            (PortIo::Input, false) | (PortIo::Output, true) => PortStyle::Left,
            (PortIo::Input, true) | (PortIo::Output, false) => PortStyle::Right,
            (PortIo::Bidirectional, _) => PortStyle::LeftRight,
            _ => PortStyle::None,
        };
        let vertical = turn == 90 || turn == 270;
        let label = at;
        let at = match (back, vertical) {
            (false, _) => at,
            (true, false) => at - pt(width, 0),
            (true, true) => at - pt(0, width),
        };
        let color = n.find("effects").and_then(|e| e.find("font")).and_then(colour);
        let port = Port { at, name, io: if global { PortIo::OffSheet } else { kind }, width, height: PORT_HEIGHT, vertical, font: font(&s), style, text_color: color, ..Default::default() };
        let id = self.push(n, Kind::Port(port), Style::default());
        self.near.insert(id, label);
        self.directive(n);
    }

    fn sheet(&mut self, n: &Node) {
        let name = unescaped(sheet_name(n));
        let (at, size) = (self.point(p2(n, "at")), p2(n, "size"));
        let size = pt(mm(size.0), mm(size.1));
        let (below, file) = self.below.get(child_text(n, "uuid").unwrap_or("")).cloned().unwrap_or_else(|| (self.file, super::sheets::sheet_field(n, "Sheetfile", "Sheet file").into()));
        let mut entries = vec![];
        for p in n.find_all("pin") {
            let to = self.point(p2(p, "at"));
            let (side, offset) = match Self::turn(p).rem_euclid(360) {
                0 => (Side::Right, at.y - to.y),
                90 => (Side::Top, to.x - at.x),
                180 => (Side::Left, at.y - to.y),
                _ => (Side::Bottom, to.x - at.x),
            };
            entries.push(SheetEntry { name: self.net_name(p, below), side, offset, io: io(p.arg(1)), font: font(&style(p)) });
        }
        for p in n.find_all("property") {
            let (of, value) = (p.arg(0).unwrap_or(""), p.arg(1).unwrap_or(""));
            if value.is_empty() || matches!(of, "Sheetname" | "Sheetfile" | "Sheet name" | "Sheet file") {
                continue;
            }
            if hidden(p) {
                self.notes.note(&format!("the hidden field {of} of a sheet is left out"), &name);
            } else {
                self.field(p, of, value);
            }
        }
        let look = Style { color: n.find("stroke").and_then(colour), fill: n.find("fill").and_then(colour), ..Default::default() };
        self.push(n, Kind::SheetSymbol(SheetSymbol { at, size, name, file, entries, ..Default::default() }), look);
    }

    fn text(&mut self, n: &Node) {
        let text = self.resolve(n.arg(0).unwrap_or(""), "");
        if hidden(n) {
            return;
        }
        self.add_text(n, &text);
    }

    /// Text `text` at the place, angle and style of `n`.
    fn add_text(&mut self, n: &Node, text: &str) {
        let (s, at) = (style(n), self.point(p2(n, "at")));
        if text.trim().is_empty() {
            return;
        }
        let look = Style { color: n.find("effects").and_then(|e| e.find("font")).and_then(colour), ..Default::default() };
        let upright = Self::turn(n).rem_euclid(180) == 90;
        let size = text_size(s.height);
        let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
        if lines.len() > 1 && !upright {
            let kind = Kind::TextFrame(paragraph(&lines, &s, at, look.color));
            self.push(n, kind, Style::default());
            return;
        }
        let pitch = if size > 0 { size } else { TEXT_H } * 3 / 2;
        let below = pitch * (lines.len() as Coord - 1);
        for (i, line) in lines.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let across = below * (s.up + 1) / 2 - pitch * i as Coord;
            let angle = if upright { 90.0 } else { 0.0 };
            let at = at + pt(0, across).rotated(angle);
            self.push(n, Kind::Text(Text { at, text: (*line).into(), size, angle, justify: justify(&s), font: s.font.clone() }), look);
        }
    }

    fn text_box(&mut self, n: &Node) {
        let text = self.resolve(n.arg(0).unwrap_or(""), "");
        let (at, size) = (self.point(p2(n, "at")), p2(n, "size"));
        if Self::turn(n).rem_euclid(180) == 90 {
            self.notes.note("a text box that reads upwards reads across here", "");
        }
        let frame = text_frame(n, at, size, text, stroke_of(n) >= 0.0);
        self.push(n, Kind::TextFrame(frame), Style::default());
    }

    fn drawing(&mut self, n: &Node) {
        let mut said = vec![];
        let made = shape(n, &mut said);
        said.iter().for_each(|s| self.notes.note(s, ""));
        if let Some((shape, look)) = made {
            self.push(n, Kind::Shape(upright(shape, self.flip)), look);
        }
    }

    fn rule_area(&mut self, n: &Node) {
        let mut points: Vec<Point> = n.find("polyline").map(xy_list).unwrap_or_default().into_iter().map(|p| self.point(p)).collect();
        if points.first() == points.last() {
            points.pop();
        }
        if ["exclude_from_sim", "dnp"].iter().any(|w| child_text(n, w) == Some("yes")) || ["in_bom", "on_board"].iter().any(|w| child_text(n, w) == Some("no")) {
            self.notes.note("a rule area that leaves parts out sets only net classes here", "");
        }
        if points.len() > 2 {
            // KiCad gives the uuid to the line inside.
            let of = if n.find("uuid").is_some() { n } else { n.find("polyline").unwrap_or(n) };
            self.push(of, Kind::Blanket(Blanket { points, ..Default::default() }), Style::default());
        }
    }

    fn object(&mut self, n: &Node) {
        match n.head().unwrap_or("") {
            "wire" => self.line(n, false),
            "bus" => self.line(n, true),
            "junction" => drop(self.push(n, Kind::Junction { at: self.point(p2(n, "at")) }, Style::default())),
            "no_connect" => drop(self.push(n, Kind::NoErc { at: self.point(p2(n, "at")), violation: None }, Style::default())),
            "bus_entry" => {
                let (a, size) = (self.point(p2(n, "at")), p2(n, "size"));
                self.push(n, Kind::BusEntry { a, b: a + pt(mm(size.0), -mm(size.1)) }, Style::default());
            }
            "label" => self.label(n),
            "global_label" => self.port(n, true),
            "hierarchical_label" => self.port(n, false),
            "directive_label" | "netclass_flag" => self.directive(n),
            "symbol" => self.symbol(n),
            "sheet" => self.sheet(n),
            "text" => self.text(n),
            "text_box" => self.text_box(n),
            "polyline" | "rectangle" | "arc" | "circle" | "bezier" => self.drawing(n),
            "rule_area" => self.rule_area(n),
            "image" => self.picture(n),
            "table" => self.table(n),
            "group" => self.notes.note("a group is taken apart: its objects are all here", n.arg(0).unwrap_or("")),
            "embedded_files" if matches!(n, Node::List(v) if v.len() > 1) => self.notes.note("files embedded in the sheet are left out", ""),
            _ => {}
        }
    }
}

/// A text frame from a text box or table cell `n`: its top left corner `at`, size `size` in
/// millimetres and whether it has a border.
pub(super) fn text_frame(n: &Node, at: Point, size: (f64, f64), text: String, border: bool) -> TextFrame {
    let s = style(n);
    let fill = n.find("fill").filter(|_| crate::import::filled(n));
    let height = text_size(s.height);
    TextFrame {
        a: at, b: at + pt(mm(size.0), -mm(size.1)), text, size: if height > 0 { height } else { TEXT_H },
        border, fill: fill.is_some(), note: false, author: String::new(),
        color: n.find("effects").and_then(|e| e.find("font")).and_then(colour),
        style: FrameStyle { align: align(&s), border_color: n.find("stroke").and_then(colour), fill_color: fill.and_then(colour), ..Default::default() },
        font: s.font,
    }
}

fn align(s: &TextStyle) -> FrameAlign {
    match s.across {
        -1 => FrameAlign::Left,
        0 => FrameAlign::Centre,
        _ => FrameAlign::Right,
    }
}

/// Several lines of text as a frame without a border that just holds them.
fn paragraph(lines: &[&str], s: &TextStyle, at: Point, color: Option<u32>) -> TextFrame {
    let size = match text_size(s.height) { 0 => TEXT_H, n => n };
    let pad = size / 3;
    let wide = lines.iter().map(|l| stroke_font::width(l, s.height)).max().unwrap_or(0) * 6 / 5 + 2 * pad;
    let high = size * 3 / 2 * lines.len() as Coord + 2 * pad;
    let x = at.x - pad - (wide - 2 * pad) * (s.across + 1) / 2;
    let y = at.y + pad + (high - 2 * pad) * (s.up + 1) / 2;
    TextFrame {
        a: pt(x, y - high), b: pt(x + wide, y), text: lines.join("\n"), size, border: false, fill: false, note: false, author: String::new(),
        font: s.font.clone(), color, style: FrameStyle { align: align(s), no_wrap: true, ..Default::default() },
    }
}

/// The title block, as parameters of the sheet.
fn title_block(root: &Node) -> Vec<Param> {
    let Some(t) = root.find("title_block") else { return vec![] };
    let mut out: Vec<(String, &str)> = [("Title", "title"), ("Date", "date"), ("Revision", "rev"), ("Company", "company")].into_iter().filter_map(|(name, of)| Some((name.into(), child_text(t, of)?))).collect();
    for c in t.find_all("comment") {
        let name = match c.arg(0) {
            Some("1") => "DocumentNumber".to_string(),
            Some("2") => "DrawnBy".into(),
            Some("3") => "CheckedBy".into(),
            n => format!("Comment{}", n.unwrap_or("")),
        };
        out.push((name, c.arg(1).unwrap_or("")));
    }
    out.into_iter().filter(|(_, v)| !v.is_empty()).map(|(name, value)| Param { name, value: value.into() }).collect()
}

/// The bus aliases of the sheets (to KiCad 9) and of the project (from KiCad 10).
fn aliases(tree: &Tree, settings: &Value) -> Vec<Param> {
    let mut all: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for a in tree.files.iter().flat_map(|f| f.root.find_all("bus_alias")) {
        if let (Some(name), Some(Node::List(v))) = (a.arg(0), a.find("members")) {
            all.entry(name.into()).or_insert_with(|| v.iter().skip(1).filter_map(Node::text).map(String::from).collect());
        }
    }
    for (name, members) in settings["schematic"]["bus_aliases"].as_object().into_iter().flatten() {
        all.insert(name.clone(), members.as_array().into_iter().flatten().filter_map(|m| m.as_str()).map(String::from).collect());
    }
    all.into_iter().map(|(name, members)| Param { name: format!("{ALIAS_PARAM}{name}"), value: members.join(" ") }).collect()
}

/// KiCad's labels connect at one end and our ports at both, so change the length of a port whose
/// far end meets something. `near` is where each port is on its label's point.
fn clear_ports(items: &mut [Item], near: &HashMap<Id, Point>, notes: &mut Notes) {
    let ends: Vec<[Point; 2]> = items.iter().filter_map(|i| match &i.kind {
        Kind::Component(c) => Some(c.symbol.pins.iter().map(|p| [c.placement.apply(p.hot()); 2]).collect::<Vec<_>>()),
        Kind::Wire { points, .. } | Kind::Bus { points, .. } => Some(points.windows(2).map(|w| [w[0], w[1]]).collect()),
        Kind::PowerPort(p) => Some(vec![[p.at; 2]]),
        Kind::NetLabel(l) => Some(vec![[l.at; 2]]),
        Kind::Port(_) => near.get(&i.id).map(|p| vec![[*p; 2]]),
        Kind::SheetSymbol(s) => Some(s.entries.iter().map(|e| [entry_point(s, e); 2]).collect()),
        _ => None,
    }).flatten().collect();
    let lines = Lines::new(ends.iter().enumerate().map(|(i, e)| (i, &e[..])));
    for item in items {
        let (Kind::Port(p), Some(&at)) = (&mut item.kind, near.get(&item.id)) else { continue };
        let long = p.width;
        let fits = |width: Coord| {
            let mut q = p.clone();
            (q.at, q.width) = (if p.at == at { at } else if p.vertical { at - pt(0, width) } else { at - pt(width, 0) }, width);
            let far = port_ends(&q).into_iter().find(|e| *e != at)?;
            (!lines.near(far, None)).then_some(q)
        };
        let steps = (0..200).flat_map(|k| [long + k * GRID / 4, long - k * GRID / 4]).filter(|w| *w > GRID / 2);
        match steps.into_iter().find_map(fits) {
            Some(q) => *p = q,
            None => notes.note("both ends of a port meet a wire, which KiCad's label did with one; check its net", &p.name),
        }
    }
}

/// KiCad joins only what is exactly on one point, and the side of a wire only with a junction or a
/// label. Name the places where more than that joins here.
fn joins_more(items: &[Item], flip: Coord, notes: &mut Notes) {
    let wires: Vec<(usize, &[Point])> = items.iter().enumerate().filter_map(|(i, x)| if let Kind::Wire { points, .. } = &x.kind { Some((i, &points[..])) } else { None }).collect();
    let lines = Lines::new(wires.iter().copied());
    let mut joined: HashSet<Point> = HashSet::new();
    let mut ends: Vec<(Point, Option<usize>)> = wires.iter().flat_map(|(i, w)| w.iter().map(|p| (*p, Some(*i)))).collect();
    for item in items {
        match &item.kind {
            Kind::Junction { at } => drop(joined.insert(*at)),
            Kind::NetLabel(l) => drop(joined.insert(l.at)),
            Kind::Port(p) => joined.extend(port_ends(p)),
            Kind::Component(c) => ends.extend(c.symbol.pins.iter().filter(|p| !p.no_connect && (p.part == 0 || p.part == c.part)).map(|p| (c.placement.apply(p.hot()), None))),
            Kind::PowerPort(p) => ends.push((p.at, None)),
            Kind::SheetSymbol(s) => ends.extend(s.entries.iter().map(|e| (entry_point(s, e), None))),
            _ => {}
        }
    }
    let mut said = HashSet::new();
    for (p, me) in ends.into_iter().filter(|e| !joined.contains(&e.0)) {
        let ends_here = |i: usize| matches!(&items[i].kind, Kind::Wire { points, .. } if points.contains(&p));
        if lines.joined(p, me).into_iter().any(|i| !ends_here(i)) && said.insert(p) {
            notes.note("something ends on or beside a wire without a junction, which joins them here and not in KiCad; add a junction or move one of them", &format!("{} mm, {} mm", p.x as f64 / 1e6, (flip - p.y) as f64 / 1e6));
        }
    }
}

/// Read file `i` as a sheet. Returns its placed parts.
fn sheet(tree: &Tree, i: usize, name: &str, texts: &[Texts], varying: &mut Varying, out: &mut Imported) -> Vec<Placed> {
    let f = &tree.files[i];
    let uses: Vec<&Use> = tree.uses.iter().filter(|u| u.file == i).collect();
    let (size, flip) = page(&f.root);
    let lib = f.root.find("lib_symbols").map(|l| l.find_all("symbol").filter_map(|s| Some((s.arg(0)?, s))).collect()).unwrap_or_default();
    let below = f.root.find_all("sheet").filter_map(|s| { let id = child_text(s, "uuid")?; let file = *tree.below.get(&(i, id.to_string()))?; Some((id, (file, tree.sheet_file(file)))) }).collect();
    let id = out.project.new_id();
    let tilde = child_text(&f.root, "version").and_then(|v| v.parse::<i64>().ok()).is_none_or(|v| v < 20250318);
    let mut sx = Sx { project: &mut out.project, notes: Notes::default(), origins: Origins::new(&f.name), texts, file: i, vars: &texts[i].fixed, varying, field_vars: Vars::new(), flip, lib, uses, name, below, placed: vec![], near: HashMap::new(), items: vec![], tilde };
    if let Node::List(children) = &f.root {
        children.iter().for_each(|n| sx.object(n));
    }
    let Sx { mut notes, mut items, placed, near, .. } = sx;
    clear_ports(&mut items, &near, &mut notes);
    joins_more(&items, flip, &mut notes);
    out.warnings.extend(notes.sentences(&f.name).into_iter().map(|(s, _)| s));
    let stem = tree.sheet_file(i);
    let stem = stem.strip_suffix(".kicad_sch").unwrap_or(&stem).to_string();
    out.project.sheets.push(Sheet { id, name: stem, file: tree.sheet_file(i), size, items: items.into_iter().map(Into::into).collect(), params: title_block(&f.root), ..Default::default() }.into());
    placed
}

/// The item that each sheet symbol became, by its file and uuid.
fn symbols(tree: &Tree, project: &Project) -> HashMap<(usize, String), Id> {
    let mut out = HashMap::new();
    for (i, _) in tree.files.iter().enumerate() {
        for item in project.sheets[i].items.iter().filter(|x| matches!(x.kind, Kind::SheetSymbol(_))) {
            out.insert((i, item.origin.as_ref().map(|o| o.stream.clone()).unwrap_or_default()), item.id);
        }
    }
    out
}

/// The ids of the sheet symbols that lead to a use, as the netlist has them.
fn use_path(u: &Use, ids: &HashMap<(usize, String), Id>) -> String {
    u.above.iter().map(|a| ids.get(a).map_or(0, |i| i.0).to_string()).collect::<Vec<_>>().join("/")
}

/// What the variables that are left in the names of nets stand for in each use of their sheet. The
/// netlist knows the names of the sheets itself.
fn net_variables(tree: &Tree, texts: &[Texts], varying: &Varying, ids: &HashMap<(usize, String), Id>) -> Vec<Param> {
    let mut out = vec![];
    for (file, name) in varying.iter().filter(|v| !matches!(v.1.as_str(), "SHEETNAME" | "SHEETPATH")) {
        for (u, vars) in tree.uses.iter().filter(|u| u.file == *file).zip(&texts[*file].each) {
            out.extend(vars.get(name).map(|v| Param { name: format!("{TEXT_PARAM}{}.{name}", use_path(u, ids)), value: unescaped(v) }));
        }
    }
    out
}

/// Give each channel's parts their KiCad designators. The compiler says which use of a sheet is
/// its first, and that one's designators are the drawn ones.
fn name_channels(tree: &Tree, placed: &[Vec<Placed>], ids: &HashMap<(usize, String), Id>, project: &mut Project) {
    let mut first: HashMap<usize, String> = HashMap::new();
    for (k, i) in channels::expand(project).instances.iter().enumerate() {
        if k == i.sheet {
            first.insert(k, i.path.clone());
        }
    }
    for (file, placed) in placed.iter().enumerate() {
        let paths: Vec<String> = tree.uses.iter().filter(|u| u.file == file).map(|u| use_path(u, ids)).collect();
        if paths.len() < 2 {
            continue;
        }
        let by_id: HashMap<Id, &Placed> = placed.iter().map(|p| (p.id, p)).collect();
        for item in &mut project.sheets[file].items {
            let Some(p) = by_id.get(&item.id) else { continue };
            let Kind::Component(c) = &mut item.kind else { continue };
            for (path, u) in paths.iter().zip(&p.units) {
                if first.get(&file) == Some(path) {
                    (c.designator, c.part) = (u.designator.clone(), u.part);
                } else {
                    c.attrs.channels.insert(format!("{path}/{}", p.id.0), ChannelPart { designator: u.designator.clone(), part: u.part });
                }
            }
        }
    }
}

/// A KiCad variant: which parts it fits or leaves out, its three flags, and the fields it changes.
#[derive(Default)]
struct Changes {
    off: BTreeMap<String, bool>,
    not_in_bom: BTreeMap<String, bool>,
    not_in_pos_files: BTreeMap<String, bool>,
    not_on_board: BTreeMap<String, bool>,
    values: BTreeMap<(String, String), Param>,
}

/// `text` with the variables of a part's fields and its sheet filled in.
fn resolve_vars(fields: &Vars, vars: &Vars, text: &str, notes: &mut Notes, who: &str) -> String {
    resolved(text, |v| fields.get(&v.to_uppercase()).or_else(|| vars.get(v)).cloned(), notes, who)
}

/// What a variant changes that our overrides cannot hold.
pub(super) const CANNOT: [(&str, &str); 1] = [
    ("exclude_from_sim", "a variant changes whether a part is excluded from simulation, which it cannot here"),
];

/// What is told of a variant that fits back what the design leaves out.
pub(super) const PUT_BACK: &str = "a variant puts a part back in the bill of materials, the position files or the board, which it cannot here";

/// Note `text` of `who` once, so a part of several units or a designator used twice is not counted twice.
fn told(notes: &mut Notes, seen: &mut BTreeSet<(String, String)>, text: &str, who: &str) {
    if seen.insert((text.to_string(), who.to_string())) {
        notes.note(text, who);
    }
}

/// Whether a sheet symbol above `u` leaves this use out in `name`.
fn sheet_off(u: &Use, name: &str) -> bool {
    u.levels.iter().any(|(base, _, nodes)| {
        let mut off = *base;
        for v in nodes.iter().filter(|v| child_text(v, "name") == Some(name)) {
            if let Some(dnp) = child_text(v, "dnp") {
                off = dnp == "yes";
            }
        }
        off
    })
}

/// For the BOM, the position files and the board, in `name`: whether the variant itself leaves
/// `unit` of `p` out, and whether it puts back what the design leaves out, which our lists
/// cannot hold. As KiCad has it, a variant takes the place of the setting at its own level, and
/// the part is left out if any level leaves it out. What a variant of a sheet symbol says about
/// the board counts for nothing in KiCad.
fn variant_flags(p: &Placed, unit: &Unit, u: &Use, name: &str) -> [(bool, bool); 3] {
    let own = (p.out, unit.variants.as_slice());
    [(0, "in_bom"), (1, "in_pos_files"), (2, "on_board")].map(|(i, word)| {
        let levels = || u.levels.iter().map(|(_, out, nodes)| (*out, if i == 2 { &[][..] } else { nodes.as_slice() })).chain([own]);
        let said = |nodes: &[Node]| nodes.iter().filter(|v| child_text(v, "name") == Some(name)).filter_map(|v| child_text(v, word)).next_back().map(|x| x == "no");
        let left = levels().any(|(_, nodes)| said(nodes) == Some(true));
        let before = levels().any(|(out, _)| out[i]);
        let after = levels().any(|(out, nodes)| said(nodes).unwrap_or(out[i]));
        (left, before && !after)
    })
}

/// Whether unit `unit` of `p` is left out in `name`.
fn unit_off(p: &Placed, unit: &Unit, u: &Use, name: &str) -> bool {
    if sheet_off(u, name) {
        return true;
    }
    let mut off = p.not_fitted;
    for v in unit.variants.iter().filter(|v| child_text(v, "name") == Some(name)) {
        if let Some(dnp) = child_text(v, "dnp") {
            off = dnp == "yes";
        }
    }
    off
}

/// The names of the variants, from the project, its parts and its sheet symbols.
fn variant_names(tree: &Tree, placed: &[Vec<Placed>], settings: &Value) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for v in settings["schematic"]["variants"].as_array().into_iter().flatten() {
        if let Some(name) = v["name"].as_str().or(v.as_str()).filter(|n| !n.is_empty()) {
            names.insert(name.into());
        }
    }
    for p in placed.iter().flatten() {
        for unit in &p.units {
            names.extend(unit.variants.iter().filter_map(|v| child_text(v, "name").filter(|n| !n.is_empty()).map(String::from)));
        }
    }
    for u in &tree.uses {
        for (_, _, nodes) in &u.levels {
            names.extend(nodes.iter().filter_map(|v| child_text(v, "name").filter(|n| !n.is_empty()).map(String::from)));
        }
    }
    names
}

/// Note what variants change on sheet symbols that they cannot here.
fn sheet_changes(tree: &Tree, notes: &mut Notes, seen: &mut BTreeSet<(String, String)>) {
    for u in &tree.uses {
        let who = u.names.last().map_or("", String::as_str);
        for (_, _, nodes) in &u.levels {
            for v in nodes {
                if child_text(v, "name").is_none_or(|n| n.is_empty()) {
                    continue;
                }
                for f in v.find_all("field") {
                    let field = child_text(f, "name").unwrap_or("");
                    if !field.is_empty() {
                        told(notes, seen, &format!("a variant changes the {field} of a sheet, which it cannot here"), who);
                    }
                }
                for (word, text) in CANNOT {
                    if v.find(word).is_some() {
                        told(notes, seen, &text.replace("a part", "a sheet"), who);
                    }
                }
            }
        }
    }
}

/// Puts `designator` on the lists of the variant `ch` that `variant_flags` leaves it out of.
fn list_flags(ch: &mut Changes, flags: [(bool, bool); 3], designator: &str, notes: &mut Notes, seen: &mut BTreeSet<(String, String)>) {
    for (list, (left, back)) in [&mut ch.not_in_bom, &mut ch.not_in_pos_files, &mut ch.not_on_board].into_iter().zip(flags) {
        if left {
            list.insert(designator.to_string(), true);
        }
        if back {
            told(notes, seen, PUT_BACK, designator);
        }
    }
}

/// What KiCad does not fit, and its own variants.
fn variants(tree: &Tree, placed: &[Vec<Placed>], texts: &[Texts], settings: &Value, out: &mut Imported) {
    let mut changes: BTreeMap<String, Changes> = variant_names(tree, placed, settings).into_iter().map(|name| (name, Changes::default())).collect();
    let fields: HashMap<(usize, Id), Vars> = out.project.sheets.iter().enumerate().flat_map(|(file, sheet)| {
        sheet.items.iter().filter_map(move |item| {
            let Kind::Component(c) = &item.kind else { return None };
            let vars: Vars = c.params.iter().map(|p| (p.name.to_uppercase(), p.value.clone())).collect();
            Some(((file, item.id), vars))
        })
    }).collect();
    let (mut off, mut occurrences) = (BTreeSet::new(), BTreeMap::<(String, u32), usize>::new());
    let (mut notes, mut seen) = (Notes::default(), BTreeSet::new());
    for (file, parts) in placed.iter().enumerate() {
        let uses: Vec<&Use> = tree.uses.iter().filter(|u| u.file == file).collect();
        for p in parts.iter().filter(|p| !p.drawing) {
            for (nth, (u, unit)) in uses.iter().zip(&p.units).enumerate() {
                let designator = unit.designator.as_str();
                if !designator.is_empty() {
                    *occurrences.entry((unit.designator.clone(), unit.part)).or_default() += 1;
                }
                if (p.not_fitted || u.not_fitted) && !designator.is_empty() {
                    off.insert(unit.designator.clone());
                }
                for (name, Changes { off: fit, .. }) in changes.iter_mut() {
                    let entry = fit.entry(unit.designator.clone()).or_insert(false);
                    *entry |= unit_off(p, unit, u, name);
                }
                if !designator.is_empty() {
                    for (name, ch) in changes.iter_mut() {
                        list_flags(ch, variant_flags(p, unit, u, name), designator, &mut notes, &mut seen);
                    }
                }
                for v in &unit.variants {
                    let Some(name) = child_text(v, "name").filter(|n| !n.is_empty()) else { continue };
                    let Some(ch) = changes.get_mut(name) else { continue };
                    let Changes { values, .. } = ch;
                    // The part as it is in this use of its sheet and in this variant.
                    let mut own = fields.get(&(file, p.id)).cloned().unwrap_or_default();
                    own.insert("REFERENCE".into(), unit.designator.clone());
                    let changed = |f: &Node| Some((child_text(f, "name")?.to_uppercase(), child_text(f, "value")?.to_string()));
                    let new: Vars = v.find_all("field").filter_map(changed).filter(|(k, _)| k != "REFERENCE").collect();
                    let sheet = texts[file].each.get(nth).unwrap_or(&texts[file].fixed);
                    for f in v.find_all("field") {
                        let field = child_text(f, "name").unwrap_or("");
                        let value = child_text(f, "value").unwrap_or("");
                        if ["Footprint", "Reference"].iter().any(|n| field.eq_ignore_ascii_case(n)) {
                            told(&mut notes, &mut seen, &format!("a variant changes the {field}, which it cannot here"), designator);
                        } else if !field.is_empty() {
                            let this = field.to_uppercase();
                            // A field that names itself has what it was before.
                            let get = |v: &str| {
                                let v = v.to_uppercase();
                                new.get(&v).filter(|_| v != this).or_else(|| own.get(&v)).cloned()
                            };
                            let value = resolved(value, |v| get(v).or_else(|| sheet.get(v).cloned()), &mut notes, designator);
                            values.insert((unit.designator.clone(), field.to_ascii_lowercase()), Param { name: field.into(), value });
                        }
                    }
                    for (word, text) in CANNOT {
                        if v.find(word).is_some() {
                            told(&mut notes, &mut seen, text, designator);
                        }
                    }
                }
            }
        }
    }
    sheet_changes(tree, &mut notes, &mut seen);
    let repeated: BTreeSet<String> = occurrences.iter().filter(|(_, n)| **n > 1).map(|((d, _), _)| d.clone()).collect();
    for d in repeated {
        told(&mut notes, &mut seen, "parts have the same designator; give each its own (Tools > Annotation)", &d);
        if off.contains(&d) || changes.values().any(|c| c.off.get(&d) == Some(&true)) {
            told(&mut notes, &mut seen, "parts marked Do not populate share a designator with another part, so they are fitted here; give each its own (Tools > Annotation)", &d);
        }
    }
    let refs = |list: &BTreeSet<String>| list.iter().cloned().map(PartRef::Legacy).collect::<Vec<_>>();
    let known: BTreeSet<&str> = occurrences.keys().map(|(d, _)| d.as_str()).collect();
    // What only the footprints say is left out: it is so in every variant.
    let board_only: BTreeSet<String> = out.project.variants.iter().find(|v| v.name == VARIANT)
        .map(|v| v.not_fitted.iter().map(|r| r.was().to_string()).filter(|d| !off.contains(d)).collect())
        .unwrap_or_default();
    // The fields of a part come from its symbol, when it has one.
    for v in &mut out.project.variants {
        v.overrides.retain(|(r, _)| !known.contains(r.was()));
    }
    if !off.is_empty() {
        match out.project.variants.iter_mut().find(|v| v.name == VARIANT) {
            Some(v) => {
                let more: Vec<PartRef> = refs(&off).into_iter().filter(|r| !v.not_fitted.contains(r)).collect();
                v.not_fitted.extend(more);
            }
            None => {
                out.info.push(format!("{} parts marked Do not populate are not fitted in the variant {VARIANT}", off.len()));
                out.project.variants.push(StoredVariant { name: VARIANT.into(), not_fitted: refs(&off), overrides: vec![], active: true, ..Default::default() });
            }
        }
    }
    for (name, Changes { off: fit, not_in_bom, not_in_pos_files, not_on_board, values }) in changes {
        let mut gone: BTreeSet<String> = fit.into_iter().filter(|(d, off)| *off && !d.is_empty()).map(|(d, _)| d).collect();
        let flagged = |m: BTreeMap<String, bool>| -> Vec<PartRef> { m.into_iter().filter(|(_, excluded)| *excluded).map(|(d, _)| PartRef::Legacy(d)).collect() };
        let (bom, pos, board) = (flagged(not_in_bom), flagged(not_in_pos_files), flagged(not_on_board));
        let overrides: Vec<(PartRef, Param)> = values.into_iter().map(|((d, _), p)| (PartRef::Legacy(d), p)).collect();
        match out.project.variants.iter_mut().find(|v| v.name == name) {
            Some(v) => {
                // A part this variant fits on the schematic is fitted, though its footprint is not updated.
                v.not_fitted.retain(|r| !off.contains(r.was()) || gone.contains(r.was()));
                let more: Vec<PartRef> = refs(&gone).into_iter().filter(|r| !v.not_fitted.contains(r)).collect();
                v.not_fitted.extend(more);
                v.overrides.extend(overrides);
                for (list, extra) in [(&mut v.not_in_bom, bom), (&mut v.not_in_pos_files, pos), (&mut v.not_on_board, board)] {
                    let more: Vec<PartRef> = extra.into_iter().filter(|r| !list.contains(r)).collect();
                    list.extend(more);
                }
            }
            None => {
                gone.extend(board_only.iter().cloned());
                let active = name == VARIANT;
                out.project.variants.push(StoredVariant { name, not_fitted: refs(&gone), not_in_bom: bom, not_in_pos_files: pos, not_on_board: board, overrides, active });
            }
        }
    }
    out.warnings.extend(notes.sentences("the schematic").into_iter().map(|(s, _)| s));
}

/// Tie the board's parts to the schematic's by the path of uuids each footprint has.
fn link_board(ids: &HashMap<(usize, String), Id>, out: &mut Imported) {
    let Some(at) = (!out.project.boards.is_empty()).then_some(0) else { return };
    let uuids: HashMap<Id, String> = ids.iter().map(|((_, uuid), id)| (*id, uuid.clone())).collect();
    let mut board = (*out.project.boards[at]).clone();
    for c in board.components.iter_mut().filter(|c| !c.unique_id.is_empty()) {
        c.unique_id = format!("\\{}", c.unique_id.replace('/', "\\"));
    }
    let ties: HashMap<String, PartType> = {
        let design = channels::expand(&out.project);
        key_board_by_path(&out.project, &uuids, &design, &mut board);
        let kind = |c: &coppercraft_model::pcb::Component| c.params.iter().find(|p| p.name == COMPONENT_KIND).and_then(|p| PartType::named(&p.value)).filter(|k| k.is_net_tie());
        board.components.iter().filter_map(|c| Some((c.part.rsplit('/').next()?.to_string(), kind(c)?))).collect()
    };
    // A footprint with no symbol (a logo, a mounting hole) is the board's own: KiCad's update
    // leaves it, and its bill of materials, made from the schematic, does not list it.
    let (mut lone, mut lost) = (0, vec![]);
    for c in board.components.iter_mut().filter(|c| c.part.is_empty()) {
        if !c.unique_id.is_empty() && c.kind().is_none_or(PartType::on_board) {
            lost.push(if c.designator.is_empty() { c.footprint.name.clone() } else { c.designator.clone() });
        } else if !c.is_net_tie() {
            lone += 1;
            c.params.retain(|p| p.name != COMPONENT_KIND);
            c.params.push(Param { name: COMPONENT_KIND.into(), value: PartType::Graphical.label().into() });
        }
    }
    if lone > 0 {
        out.info.push(format!("{lone} parts are on the board only, with no symbol in the schematic: they have the Type Graphical, so Update PCB leaves them"));
    }
    if !lost.is_empty() {
        out.warnings.push(format!("the board has parts whose symbol is not in the schematic any more: {}; Update PCB takes them off, so to keep them leave that change out (`leave_out`: `remove_component`)", lost.join(", ")));
    }
    out.project.boards[at] = board.into();
    // KiCad says on the footprint that a part is a net tie, and we on the symbol.
    if !ties.is_empty() {
        for item in out.project.sheets.iter_mut().flat_map(|s| s.items.iter_mut()) {
            if let Some(kind) = ties.get(&item.id.0.to_string()) && let Kind::Component(c) = &mut item.kind {
                c.attrs.kind = *kind;
            }
        }
    }
}

/// The nets KiCad has in the sheets `files` (name and text) below `root`, by KiCad's names.
pub(crate) fn nets_of(files: &[(String, String)], root: &str) -> Result<Netlist, String> {
    // The importer reads KiCad's `{word}` escapes as signs, which could then not be told from the
    // slashes and braces of the path; hold them as markers and put the words back after.
    let given = files.iter().map(|(name, text)| (PathBuf::from(name), protected(text))).collect();
    let mut out = Imported::default();
    import(Path::new(""), "", &[(PathBuf::from(root), String::new())], given, &Value::Null, &mut out)?;
    let mut nets = netlist(&out.project);
    nets.nets.iter_mut().for_each(|n| n.name = restored(&n.name));
    Ok(nets)
}

/// Read the sheets below the top sheets `tops`. Files in `given` have the text there.
pub(super) fn import(dir: &Path, name: &str, tops: &[(PathBuf, String)], given: HashMap<PathBuf, String>, settings: &Value, out: &mut Imported) -> Result<(), String> {
    let roots: Vec<PathBuf> = tops.iter().map(|t| t.0.clone()).collect();
    let mut tree = Tree::open(dir, &roots, given, &mut out.warnings, &mut out.info)?;
    tree.split_units(name);
    if roots.len() > 1 {
        out.warnings.push(format!("the project has {} top sheets: nets on them join only by global names, as in KiCad; check the nets", roots.len()));
    }
    out.project.params.push(Param { name: SCOPE_PARAM.into(), value: NetScope::KiCad.name().into() });
    out.project.params.extend(aliases(&tree, settings));
    let (texts, mut varying) = (of_sheets(&tree, name, tops, settings), Varying::new());
    let placed: Vec<Vec<Placed>> = (0..tree.files.len()).map(|i| sheet(&tree, i, name, &texts, &mut varying, out)).collect();
    if tops.len() > 1 {
        for (u, (_, name)) in tree.uses.iter().filter(|u| u.above.is_empty()).zip(tops).filter(|t| !t.1.1.is_empty()) {
            out.project.sheets[u.file].params.push(Param { name: TOP_PARAM.into(), value: unescaped(name) });
        }
    }
    let ids = symbols(&tree, &out.project);
    out.project.params.extend(net_variables(&tree, &texts, &varying, &ids));
    name_channels(&tree, &placed, &ids, &mut out.project);
    variants(&tree, &placed, &texts, settings, out);
    link_board(&ids, out);
    out.sheets = tree.files.into_iter().map(|f| SheetText { path: f.path, text: f.text }).collect();
    Ok(())
}
