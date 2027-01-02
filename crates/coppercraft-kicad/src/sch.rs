//! Schematic output: sheets, the root sheet that holds sheet symbols, instances and `lib_symbols`.

use crate::sexpr::{Node, node};
use crate::fields::{Field, TEXT_MM, field};
use crate::harness::Bridges;
use crate::labels::{self, UnderPorts, Written};
use crate::symbols::{SymLib, justify_str, pins_apart, power_points_down, shape_nodes, text_node};
use crate::util::*;
use coppercraft_connect::channels::{Design, LeftOff, Repeat, expand, left_off, port_name, repeat_port, symbol_name};
use coppercraft_connect::{NetScope, Netlist, child_sheet, effective_scope, entry_point, hierarchical, port_ends, repeat_net};
use coppercraft_model::contact::{CONTACT_REACH, ROUNDING};
use coppercraft_model::geom::{Coord, Placement, Point, distance_to_segment, mm as to_nm};
use coppercraft_model::sch::{Component, Kind, LabelPlace, LabelRoom, PortIo, PowerPort, Shape, Sheet, SheetEntry, SheetSymbol, Side, junction_points, masked};
use coppercraft_model::sch_look;
use coppercraft_model::{Id, Project, Variant, param};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Where a model sheet's items land on a KiCad page: shifted to be non-negative, then Y flipped.
#[derive(Debug, Clone, Copy)]
pub struct Page {
    dx: Coord,
    dy: Coord,
    h: Coord,
    w: Coord,
}

/// A point of a page in KiCad's steps of 100 nm.
pub type Steps = (i64, i64);

impl Page {
    /// A page of KiCad's own, `h` high, on which things stay where they are.
    pub(crate) fn of_height(h: Coord) -> Page {
        Page { dx: 0, dy: 0, h, w: 0 }
    }
    pub fn p(&self, p: Point) -> (f64, f64) {
        (mm(p.x + self.dx), mm(self.h - (p.y + self.dy)))
    }
    /// `v` in whole steps of KiCad's, as it reads what [`mm`] writes.
    pub fn round(v: Coord) -> i64 {
        (mm(v) * 1e4).round() as i64
    }
    /// Where KiCad has `p`, in its steps of 100 nm.
    pub fn steps(&self, p: Point) -> Steps {
        (Self::round(p.x + self.dx), Self::round(self.h - (p.y + self.dy)))
    }
    /// The point that is written as `s`.
    pub fn point(&self, s: Steps) -> Point {
        Point { x: s.0 * 100 - self.dx, y: self.h - self.dy - s.1 * 100 }
    }
    /// A direction vector (no shift): Y flips.
    pub fn d(&self, v: Point) -> (f64, f64) {
        (mm(v.x), -mm(v.y))
    }
}

fn sheet_points(s: &Sheet) -> Vec<Point> {
    let mut v = vec![];
    for it in &s.items {
        match &it.kind {
            Kind::Component(c) => v.push(c.placement.at),
            Kind::Wire { points, .. } | Kind::Bus { points, .. } => v.extend(points),
            Kind::BusEntry { a, b } => v.extend([*a, *b]),
            Kind::Junction { at } | Kind::NoErc { at, .. } => v.push(*at),
            Kind::NetLabel(l) => v.push(l.at),
            Kind::PowerPort(p) => v.push(p.at),
            Kind::Port(p) => v.push(p.at),
            Kind::SheetSymbol(ss) => v.extend([ss.at, Point { x: ss.at.x + ss.size.x, y: ss.at.y - ss.size.y }]),
            Kind::Text(t) => v.push(t.at),
            Kind::Shape(_) | Kind::ParameterSet(_) => {}
            Kind::TextFrame(f) => v.extend([f.a, f.b]),
            Kind::Image(m) => v.extend([m.a, m.b]),
            Kind::CompileMask { a, b } => v.extend([*a, *b]),
            Kind::Blanket(b) => v.extend(b.points.iter().copied()),
            Kind::HarnessConnector(c) => v.extend([c.at, Point { x: c.at.x + c.size.x, y: c.at.y - c.size.y }]),
            Kind::SignalHarness { points, .. } => v.extend(points),
        }
    }
    v
}

pub fn page_for(s: &Sheet, extra: &[Point]) -> Page {
    let margin = to_nm(10.0);
    let mut pts = sheet_points(s);
    pts.extend_from_slice(extra);
    let (dx, dy, mut w, mut h) = (0, 0, s.size.x, s.size.y);
    let (mut dx, mut dy) = (dx, dy);
    if let Some((lo, hi)) = bbox_points(pts) {
        if lo.x < 0 {
            dx = -lo.x + margin;
        }
        if lo.y < 0 {
            dy = -lo.y + margin;
        }
        w = w.max(hi.x + dx + margin);
        h = h.max(hi.y + dy + margin);
    }
    if w <= 0 {
        w = to_nm(297.0);
    }
    if h <= 0 {
        h = to_nm(210.0);
    }
    Page { dx, dy, h, w }
}

/// One use of a drawn sheet: KiCad's sheet instance.
#[derive(Debug, Clone)]
pub struct Use {
    /// The instance path, starting at the root uuid.
    pub path: String,
    /// The sheet of the compiled design that holds this use's designators.
    pub compiled: usize,
}

/// One model sheet's place in the output hierarchy.
#[derive(Debug, Clone)]
pub struct SheetOut {
    pub file: String,
    /// Every use of the sheet, its first channel first: a sheet that several sheet symbols open
    /// (or a `Repeat` symbol repeats) is one file with an instance for each.
    pub uses: Vec<Use>,
    /// Entry names on the sheet symbols that point here; ports of these names also get a
    /// hierarchical label so the parent's wires reach them.
    pub entry_names: HashSet<String>,
}

/// The parent/child shape of the project's sheets.
pub struct Plan<'a> {
    /// The project as the netlist compiler reads it: a sheet for every channel, masked objects
    /// left out.
    pub design: Design<'a>,
    pub root_file: String,
    pub root_uuid: String,
    /// `Some(sheet)` when a model sheet is itself the root.
    pub root_sheet: Option<usize>,
    /// Per model sheet: file and instances.
    pub sheets: Vec<SheetOut>,
    /// Sheet symbols of the synthesised root, as (child sheet) in order.
    pub synth_children: Vec<usize>,
    /// The page of each compiled sheet.
    pub page: Vec<u32>,
    /// Designators not fitted in the active variant.
    pub not_fitted: HashSet<String>,
    /// The project's named variants, by designator.
    pub variants: Vec<(String, Variant)>,
}

/// The sheet symbols of compiled sheet `k` drawn as item `id`, with the sheet each opens: one, or
/// one per channel for a `Repeat` symbol.
fn copies<'d>(d: &'d Design, k: usize, id: Id) -> Vec<(usize, &'d SheetSymbol, Option<usize>)> {
    let items = d.project.sheets[k].items.iter().enumerate().filter(|(_, i)| i.id == id);
    items.filter_map(|(j, i)| if let Kind::SheetSymbol(ss) = &i.kind { Some((j, ss, child_sheet(&d.project, ss).filter(|&c| c != k))) } else { None }).collect()
}

/// What the uuid of a sheet symbol is made from: its drawn sheet and item, and its channel.
fn symbol_seed(project: &Project, si: usize, id: Id, repeat: Option<&Repeat>) -> String {
    let ii = project.sheets[si].items.iter().position(|i| i.id == id).unwrap_or_default();
    repeat.map_or_else(|| format!("sym/{si}/{ii}"), |r| format!("sym/{si}/{ii}:{}", r.index))
}

/// The entry's name as KiCad's sheet pin: the port it stands for.
fn pin_name(e: &SheetEntry, repeat: bool) -> &str {
    if repeat { port_name(&e.name) } else { &e.name }
}

pub fn plan<'a>(project: &'a Project, name: &str) -> Plan<'a> {
    let design = expand(project);
    let compiled = &design.project.sheets;
    let drawn = |k: usize| design.instances[k].sheet;
    // The sheets each compiled sheet opens: (index of the symbol in its items, child).
    let opens: Vec<Vec<(usize, usize)>> = (0..compiled.len())
        .map(|k| {
            let symbols = compiled[k].items.iter().enumerate().filter_map(|(j, i)| if let Kind::SheetSymbol(ss) = &i.kind { Some((j, ss)) } else { None });
            symbols.filter_map(|(j, ss)| Some((j, child_sheet(&design.project, ss).filter(|&c| c != k)?))).collect()
        })
        .collect();
    let referenced: HashSet<usize> = opens.iter().flatten().map(|&(_, c)| drawn(c)).collect();
    let mut tops: Vec<usize> = (0..project.sheets.len()).filter(|i| !referenced.contains(i)).collect();
    if tops.is_empty() {
        tops = (0..project.sheets.len()).collect();
    }
    let root_sheet = if tops.len() == 1 && project.sheets.len() == 1 || (tops.len() == 1 && !referenced.is_empty()) {
        Some(tops[0])
    } else {
        None
    };
    let root_file = format!("{}.kicad_sch", sanitize(name));
    let root_uuid = uuid(&format!("root/{name}"));
    let mut files = Unique::default();
    files.take(&sanitize(name));
    let mut sheets: Vec<SheetOut> = project
        .sheets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let file = if Some(i) == root_sheet {
                root_file.clone()
            } else {
                let base = if s.name.is_empty() { format!("sheet{}", i + 1) } else { sanitize(&s.name) };
                format!("{}.kicad_sch", files.take(&base))
            };
            SheetOut { file, uses: vec![], entry_names: HashSet::new() }
        })
        .collect();
    let synth_children = if root_sheet.is_none() { tops } else { vec![] };
    // Walk the tree from the root: each compiled sheet is one instance of its drawn sheet.
    let root_path = format!("/{root_uuid}");
    let mut stack: Vec<(usize, String)> = match root_sheet {
        Some(r) => vec![(r, root_path)],
        None => synth_children.iter().rev().map(|&c| (c, format!("{root_path}/{}", uuid(&format!("syn/{c}"))))).collect(),
    };
    let mut page = vec![0u32; compiled.len()];
    let mut pages = u32::from(root_sheet.is_none());
    while let Some((k, path)) = stack.pop() {
        if page[k] != 0 {
            continue;
        }
        pages += 1;
        page[k] = pages;
        for &(j, c) in opens[k].iter().rev() {
            let seed = symbol_seed(project, drawn(k), compiled[k].items[j].id, design.repeats.get(&(k, j)));
            stack.push((c, format!("{path}/{}", uuid(&seed))));
        }
        sheets[drawn(k)].uses.push(Use { path, compiled: k });
    }
    for (k, list) in opens.iter().enumerate() {
        for &(j, c) in list {
            if let Kind::SheetSymbol(ss) = &compiled[k].items[j].kind {
                let repeat = design.repeats.contains_key(&(k, j));
                sheets[drawn(c)].entry_names.extend(ss.entries.iter().map(|e| pin_name(e, repeat).to_string()));
            }
        }
    }
    for s in &mut sheets {
        s.uses.sort_by_key(|u| u.compiled);
    }
    let not_fitted = coppercraft_connect::variants::view(project, None, None).map(|v| v.not_fitted.into_iter().collect()).unwrap_or_default();
    let variants = crate::vars::named(project, None);
    Plan { design, root_file, root_uuid, root_sheet, sheets, synth_children, page, not_fitted, variants }
}

fn prop(name: &str, value: &str, x: f64, y: f64, hide: bool) -> Node {
    let n = node("property").str(name).str(value).child(at_angle(x, y, 0.0));
    let n = if hide { n.child(node("hide").atom("yes")) } else { n };
    n.child(effects(TEXT_MM, None, false))
}

/// A property shown where `f` says.
fn prop_at(name: &str, value: &str, pg: &Page, f: &Field, hide: bool) -> Node {
    let (x, y) = pg.p(f.at);
    let n = node("property").str(name).str(value).child(at_angle(x, y, f.angle));
    let n = if hide { n.child(node("hide").atom("yes")) } else { n };
    n.child(effects(f.size, Some(&f.justify), false))
}

pub(crate) fn stroke0() -> Node {
    node("stroke").child(node("width").num(0.0)).child(node("type").atom("default"))
}

pub(crate) fn io_shape(io: PortIo) -> &'static str {
    match io {
        PortIo::Output => "output",
        PortIo::Input => "input",
        PortIo::Bidirectional => "bidirectional",
        PortIo::Unspecified | PortIo::OffSheet => "passive",
    }
}

fn junction_node(at_: (f64, f64), seed: &str) -> Node {
    node("junction")
        .child(at(at_.0, at_.1))
        .child(node("diameter").num(0.0))
        .child(node("color").int(0).int(0).int(0).int(0))
        .child(node("uuid").str(&uuid(seed)))
}

/// Whether anything on the sheet connects at `q`, other than the port `me`.
pub(crate) fn touches(sheet: &Sheet, me: usize, q: Point) -> bool {
    let on = |p: Point| p.distance(q) <= ROUNDING;
    sheet.items.iter().enumerate().any(|(i, it)| match &it.kind {
        Kind::Wire { points, .. } | Kind::Bus { points, .. } => points.windows(2).any(|w| distance_to_segment(q, w[0], w[1]) <= ROUNDING),
        Kind::Component(c) => c.symbol.pins.iter().any(|p| (p.part == 0 || p.part == c.part) && on(c.placement.apply(p.hot()))),
        Kind::NetLabel(l) => on(l.at),
        Kind::PowerPort(p) => on(p.at),
        Kind::Port(p) => i != me && port_ends(p).into_iter().any(on),
        Kind::SheetSymbol(ss) => ss.entries.iter().any(|e| on(entry_point(ss, e))),
        _ => false,
    })
}

/// What the schematic export cannot say, naming the parts and sheet symbols.
pub fn unwritten(plan: &Plan, project: &Project) -> Vec<String> {
    let d = &plan.design;
    let mut out: Vec<String> = d.issues.iter().map(|i| format!("{}, so KiCad's schematic is without it; {}", i.message, i.fix)).collect();
    // A part drawn once is one KiCad symbol: fitted in every channel or in none.
    let mut some: Vec<String> = vec![];
    for (si, sheet) in project.sheets.iter().enumerate() {
        for item in &sheet.items {
            if let Kind::Component(c) = &item.kind
                && let LeftOff::Some(names) = left_off(&d.designators(si, &c.designator), |n| plan.not_fitted.contains(n))
                && !some.contains(&names)
            {
                some.push(names);
            }
        }
    }
    if !some.is_empty() {
        out.push(format!("{}: not fitted in the active variant while other channels of the same sheet are, which one KiCad symbol cannot say, so they are written as fitted; set Do Not Populate on their footprints in KiCad", some.join(", ")));
    }
    out
}

/// Where KiCad needs junctions: our T joints, which need no item, and power symbols on the middle
/// of a wire. Points with a junction item already are left out. Both ends of a wire shorter than
/// our reach touch what one of them is on, so the end that is there is looked for.
pub(crate) fn junctions_needed(sheet: &Sheet) -> Vec<Point> {
    let mut at = junction_points(sheet);
    let inside = |q: Point| {
        sheet.items.iter().any(|i| matches!(&i.kind, Kind::Wire { points, .. } if points.windows(2).any(|w| w.iter().all(|p| p.distance(q) > ROUNDING) && distance_to_segment(q, w[0], w[1]) <= ROUNDING)))
    };
    at.extend(sheet.items.iter().filter_map(|i| if let Kind::PowerPort(p) = &i.kind { Some(p.at).filter(|&q| inside(q)) } else { None }));
    let short = |p: &[Point]| p.len() == 2 && p[0].distance(p[1]) <= CONTACT_REACH + 2.0 * ROUNDING;
    at.extend(sheet.items.iter().filter_map(|i| if let Kind::Wire { points, .. } = &i.kind { Some(points).filter(|p| short(p)) } else { None }).flatten().copied().filter(|&q| inside(q)));
    let mut seen: HashSet<Point> = sheet.items.iter().filter_map(|i| if let Kind::Junction { at } = i.kind { Some(at) } else { None }).collect();
    at.retain(|&p| seen.insert(p));
    at
}

/// Which way a label's text runs from its point. KiCad centres the text of a global or
/// hierarchical label in its box; only a plain one stands on its wire.
pub(crate) fn label_justify(angle: f64, boxed: bool) -> &'static str {
    match (quarter(angle) as i64, boxed) {
        (180 | 270, true) => "right",
        (_, true) => "left",
        (180 | 270, false) => "right bottom",
        _ => "left bottom",
    }
}

/// A net label as KiCad's: a `local` one stays on its sheet instance, any other joins its
/// namesakes on every sheet.
fn label_node(local: bool, text: &str, at_: (f64, f64), angle: f64, seed: &str) -> Node {
    let text = crate::labels::escaped(text);
    let mut n = node(if local { "label" } else { "global_label" }).str(&text);
    if !local {
        n = n.child(node("shape").atom("passive"));
    }
    n.child(at_angle(at_.0, at_.1, angle)).child(effects(1.27, Some(label_justify(angle, !local)), false)).child(node("uuid").str(&uuid(seed)))
}

/// Everything a sheet's writer needs from the rest of the export.
pub struct Ctx<'a> {
    pub project: &'a Project,
    pub name: &'a str,
    pub nick: &'a str,
    pub fp_nick: &'a str,
    pub symlib: &'a mut SymLib,
    /// Footprint name (as the model has it) to its name in the footprint library.
    pub fp_names: &'a HashMap<String, String>,
    /// The library name a board part has, by (its designator or unique id, footprint name in lower case).
    pub fp_parts: &'a HashMap<(String, String), String>,
    pub plan: &'a Plan<'a>,
    pub pwr_count: &'a mut u32,
    /// Component unique id to the path of its KiCad instance, for the board's `(path)`.
    pub paths: &'a mut HashMap<String, String>,
    /// The same by designator, for a board part whose unique id is no schematic part's.
    pub refs: &'a mut HashMap<String, String>,
    /// The fields of each symbol, by its instance's path, which the board's footprint has too.
    pub fields: &'a mut HashMap<String, Vec<(String, String)>>,
    pub nets: &'a Netlist,
    /// The nets named by a port and, on the sheet above it, by another label.
    pub under: &'a mut UnderPorts,
    /// Net names whose labels all stay global ([`labels::entangled`]).
    pub entangled: &'a HashMap<String, bool>,
    /// Names whose labels are all plain ([`labels::plain_names`]).
    pub plain: &'a HashSet<String>,
    /// What joins in KiCad the nets only a signal harness joins.
    pub bridges: &'a Bridges,
}

/// The symbol's mirror and rotation as KiCad writes them. See the calibration test.
pub fn orientation(mirror: bool, rotation: f64) -> (f64, Option<&'static str>) {
    if mirror { (norm_angle(-rotation), Some("y")) } else { (norm_angle(rotation), None) }
}

/// Whether a part is built: KiCad's Do Not Populate, and Exclude From Board for a masked one.
#[derive(Clone, Copy, PartialEq)]
enum Fit {
    Fitted,
    NotFitted,
    Masked,
}

/// One drawn sheet while it is written.
struct Writing<'a> {
    si: usize,
    /// Whether the sheet came from Altium or KiCad.
    imported: bool,
    pg: Page,
    uses: &'a [Use],
    /// Where the channels of each `Repeat` symbol after the first are drawn.
    slots: HashMap<Id, Vec<Point>>,
    /// Net names in use on the sheet, and the labels made up for the entries channels share.
    taken: HashSet<String>,
    shared: HashMap<(Id, String), String>,
}

impl Writing<'_> {
    /// The label that joins entry `entry` of every channel of symbol `id` to the drawn one.
    fn shared_label(&mut self, id: Id, symbol: &str, entry: &str) -> String {
        if let Some(n) = self.shared.get(&(id, entry.to_string())) {
            return n.clone();
        }
        let mut name = format!("{symbol}_{entry}");
        while !self.taken.insert(name.clone()) {
            name.push('_');
        }
        self.shared.insert((id, entry.to_string()), name.clone());
        name
    }
}

/// The `(instances)` of a symbol: what it is called at each path.
fn instances<'r>(project: &str, refs: impl Iterator<Item = (&'r str, &'r str)>, unit: i64) -> Node {
    let paths = refs.map(|(path, reference)| node("path").str(path).child(node("reference").str(reference)).child(node("unit").int(unit)));
    node("instances").child(node("project").str(project).children(paths))
}

/// The properties every KiCad symbol has, which a parameter of the name does not add to.
const OWN_FIELDS: [&str; 5] = ["reference", "value", "footprint", "datasheet", "description"];

/// The property that shows `text`, a part's comment: KiCad's Value if it says so, else the parameter
/// the comment links to (`=Tolerance`), else the comment, with `text` written in it.
fn holder<'c>(c: &'c Component, value: &str, text: &str) -> &'c str {
    if text == value {
        return "Value";
    }
    let named = |n: &str| c.params.iter().find(|p| p.name.trim().eq_ignore_ascii_case(n));
    let comment = named("Comment");
    let linked = comment.and_then(|p| coppercraft_model::params::reference_name(&p.value)).filter(|n| !n.starts_with('_') && !OWN_FIELDS.contains(&n.to_lowercase().as_str()));
    linked.and_then(named).filter(|p| p.value == text).or(comment).map_or("Comment", |p| p.name.trim())
}

/// The part's designator and value where the schematic shows them; the value with the property that
/// holds it and its text.
pub(crate) fn part_fields(c: &Component, value: &str, shown: (LabelPlace, Option<LabelPlace>)) -> (Option<Field>, Option<(String, String, Field)>) {
    let (name, text) = shown;
    let field = |l: &LabelPlace| field(l, &c.placement);
    let shows = |l: &LabelPlace| !l.text.trim().is_empty();
    (Some(&name).filter(|l| shows(l)).map(field), text.filter(shows).map(|l| (holder(c, value, &l.text).to_string(), l.text.clone(), field(&l))))
}

fn component_node(ctx: &mut Ctx, pg: &Page, seed: &str, c: &Component, shown: (LabelPlace, Option<LabelPlace>), refs: &[(&str, &str)], fit: Fit) -> (Node, String) {
    let sym = ctx.symlib.component(c);
    let (x, y) = pg.p(c.placement.at);
    let (rot, mir) = orientation(c.placement.mirror, c.placement.rotation);
    let value = param(&c.params, "Value").or_else(|| param(&c.params, "Comment")).unwrap_or(&c.lib_ref).to_string();
    let fp = c
        .footprints
        .first()
        .map(|f| {
            let parts = [refs.first().map_or(c.designator.as_str(), |r| r.1), c.unique_id.as_str()];
            let own = parts.iter().find_map(|p| ctx.fp_parts.get(&(p.to_string(), f.to_lowercase())));
            format!("{}:{}", ctx.fp_nick, own.or_else(|| ctx.fp_names.get(f)).cloned().unwrap_or_else(|| sanitize(f)))
        })
        .unwrap_or_default();
    let (designator, comment) = part_fields(c, &value, shown);
    // A property where the schematic shows it, or hidden.
    let place = |name: &str, value: &str| match (&designator, &comment) {
        (Some(f), _) if name == "Reference" => prop_at(name, value, pg, f, false),
        (_, Some((n, text, f))) if n == name => prop_at(name, text, pg, f, false),
        _ => prop(name, value, x, y, true),
    };
    let yes_no = |b: bool| if b { "yes" } else { "no" };
    let unit = c.part.max(1);
    let mut n = node("symbol")
        .child(node("lib_id").str(&format!("{}:{sym}", ctx.nick)))
        .child(at_angle(x, y, rot));
    if let Some(m) = mir {
        n = n.child(node("mirror").atom(m));
    }
    // A part whose Type keeps it off the board, unless it was put there.
    let on_board = c.attrs.kind.on_board() || ctx.project.boards.iter().flat_map(|b| &b.components).any(|k| refs.iter().any(|r| r.1 == k.designator));
    n = n
        .child(node("unit").int(unit as i64))
        .child(node("exclude_from_sim").atom(yes_no(fit == Fit::Masked)))
        .child(node("in_bom").atom(yes_no(fit != Fit::Masked && c.attrs.kind.in_bom())))
        .child(node("on_board").atom(yes_no(fit != Fit::Masked && on_board)))
        .child(node("dnp").atom(yes_no(fit == Fit::NotFitted)))
        .child(node("uuid").str(&uuid(seed)))
        .child(place("Reference", refs.first().map_or(&c.designator, |r| r.1)))
        .child(place("Value", &value))
        .child(prop("Footprint", &fp, x, y, true))
        .child(prop("Datasheet", param(&c.params, "Datasheet").filter(|v| !v.is_empty() && *v != "~").unwrap_or(""), x, y, true))
        .child(prop("Description", &c.description, x, y, true));
    let mut seen: HashSet<String> = OWN_FIELDS.map(String::from).into();
    for p in &c.params {
        let key = p.name.trim();
        // Names starting with `_` are our own notes on the part.
        if key.is_empty() || key.starts_with('_') || !seen.insert(key.to_lowercase()) {
            continue;
        }
        n = n.child(place(key, &p.value));
    }
    // A part with no comment of its own that shows more than its value (`Comment: 1k`).
    if let Some((key, text, _)) = comment.as_ref().filter(|k| !seen.contains(&k.0.to_lowercase())) {
        n = n.child(place(key, text));
    }
    if !c.unique_id.is_empty() {
        n = n.child(prop("COPPERCRAFT_UniqueId", &c.unique_id, x, y, true));
    }
    let pin_numbers: Vec<&str> = {
        // A pin of every unit is on each; one of no unit the part has is on the first.
        let mut v: Vec<&str> =
            c.symbol.pins.iter().filter(|p| p.part == unit || p.part == 0 || (unit == 1 && p.part > c.part_count.max(1))).map(|p| p.number.as_str()).collect();
        v.dedup();
        v
    };
    for num in pin_numbers {
        n = n.child(node("pin").str(num).child(node("uuid").str(&uuid(&format!("{seed}/pin/{num}")))));
    }
    let paths = refs.iter().map(|(path, name)| {
        let off = ctx.plan.not_fitted.contains(*name);
        let vars = crate::vars::symbol(&ctx.plan.variants, name, off);
        node("path").str(path).child(node("reference").str(name)).child(node("unit").int(unit as i64)).children(vars)
    });
    (n.child(node("instances").child(node("project").str(ctx.name).children(paths))), sym)
}

/// A part's symbol, called what each use of its sheet calls it.
fn part_node(ctx: &mut Ctx, w: &Writing, id: Id, c: &Component, room: &LabelRoom, named: Option<&[HashMap<Id, &Component>]>) -> (Node, String) {
    let seed = format!("sch/{}/{}", w.si, id.0);
    let of = |k: usize| named.and_then(|n| n[k].get(&id).copied()).unwrap_or(c);
    let refs: Vec<(&str, &str)> = w.uses.iter().enumerate().map(|(k, u)| (u.path.as_str(), of(k).designator.as_str())).collect();
    for (k, (path, name)) in refs.iter().enumerate().filter(|_| named.is_some()) {
        let at = format!("{path}/{}", uuid(&seed));
        if !of(k).unique_id.is_empty() {
            ctx.paths.entry(of(k).unique_id.clone()).or_insert_with(|| at.clone());
        }
        ctx.refs.entry(name.to_string()).or_insert(at);
    }
    let names: Vec<String> = refs.iter().map(|r| r.1.to_string()).collect();
    let fit = match left_off(&names, |n| ctx.plan.not_fitted.contains(n)) {
        _ if named.is_none() => Fit::Masked,
        LeftOff::All => Fit::NotFitted,
        _ => Fit::Fitted,
    };
    let (n, sym) = component_node(ctx, &w.pg, &seed, &pins_apart(c, w.imported), room.labels(c), &refs, fit);
    for (path, _) in refs.iter().filter(|_| named.is_some()) {
        ctx.fields.entry(format!("{path}/{}", uuid(&seed))).or_insert_with(|| crate::fields::of_symbol(&n));
    }
    (n, sym)
}

/// Where a power port's net name goes: past its symbol, which is smaller than ours, on the side ours
/// has it.
pub(crate) fn power_field(p: &PowerPort, rotation: f64) -> Field {
    use coppercraft_model::sch::PowerStyle::*;
    let end = match p.style {
        Circle => 1.905,
        Arrow | GostArrow | SignalGround => 2.54,
        Bar | GostBar => 1.27,
        Wave => 1.6,
        PowerGround | Earth | GostPowerGround | GostEarth => 2.286,
    };
    let at = Point::polar(p.at, to_nm(end + 0.4), p.angle) + p.label;
    let name = LabelPlace { text: p.net.clone(), at, anchor: sch_look::power_label(p).1, size: sch_look::TEXT_H, angle: 0.0, flipped: false };
    field(&name, &Placement { at: p.at, rotation, mirror: false })
}

/// A power port. A `local` one (Strict Hierarchical scope) is the picture and a net label, so the
/// net stays on its sheet; any other is KiCad's power symbol, which joins every sheet.
fn power_nodes(ctx: &mut Ctx, w: &Writing, seed: &str, p: &PowerPort, local: bool) -> (Vec<Node>, String) {
    let sym = ctx.symlib.power(&p.net, p.style, local);
    let (x, y) = w.pg.p(p.at);
    let base = if power_points_down(p.style) { 270.0 } else { 90.0 };
    let rot = norm_angle(p.angle - base);
    let first = *ctx.pwr_count + 1;
    *ctx.pwr_count += w.uses.len() as u32;
    let references: Vec<String> = (0..w.uses.len() as u32).map(|k| format!("#PWR{:04}", first + k)).collect();
    let n = node("symbol")
        .child(node("lib_id").str(&format!("{}:{sym}", ctx.nick)))
        .child(at_angle(x, y, rot))
        .child(node("unit").int(1))
        .child(node("exclude_from_sim").atom("no"))
        .child(node("in_bom").atom("no"))
        .child(node("on_board").atom("no"))
        .child(node("dnp").atom("no"))
        .child(node("uuid").str(&uuid(seed)))
        .child(prop("Reference", &references[0], x, y, true))
        .child(prop_at("Value", &crate::labels::escaped(&p.net), &w.pg, &power_field(p, rot), !p.show_net))
        .child(prop("Footprint", "", x, y, true))
        .child(prop("Datasheet", "", x, y, true))
        .child(prop("Description", "", x, y, true))
        .child(node("pin").str("1").child(node("uuid").str(&uuid(&format!("{seed}/pin")))))
        .child(instances(ctx.name, w.uses.iter().map(|u| u.path.as_str()).zip(references.iter().map(String::as_str)), 1));
    let mut out = vec![n];
    if local {
        out.push(label_node(true, &p.net, (x, y), 0.0, &format!("{seed}/net")).child(node("fields_autoplaced").atom("yes")));
    }
    (out, sym)
}

/// The angle of a pin on this side, and how its name is set.
pub(crate) fn pin_side(s: Side) -> (f64, &'static str) {
    match s {
        Side::Left => (180.0, "left"),
        Side::Right => (0.0, "right"),
        Side::Top => (90.0, "right"),
        Side::Bottom => (270.0, "left"),
    }
}

/// One sheet symbol. `pages` is the page it opens at each path of its own sheet.
pub(crate) fn sheet_symbol_node(project: &str, pg: &Page, seed: &str, (name, file): (&str, &str), ss: &SheetSymbol, pages: &[(&str, u32)], fields: &[(String, String)]) -> Node {
    let (x, y) = pg.p(ss.at);
    let (w, h) = (mm(ss.size.x), mm(ss.size.y));
    let mut inst = node("project").str(project);
    for (path, page) in pages {
        inst = inst.child(node("path").str(path).child(node("page").str(&page.to_string())));
    }
    let mut n = node("sheet")
        .child(at(x, y))
        .child(node("size").num(w).num(h))
        .child(node("exclude_from_sim").atom("no"))
        .child(node("in_bom").atom("yes"))
        .child(node("on_board").atom("yes"))
        .child(node("dnp").atom("no"))
        .child(node("stroke").child(node("width").num(0.1524)).child(node("type").atom("solid")))
        .child(node("fill").child(node("color").int(0).int(0).int(0).num(0.0)))
        .child(node("uuid").str(&uuid(seed)))
        .child(prop("Sheetname", &crate::labels::escaped(name), x, y - 0.7, false))
        .child(prop("Sheetfile", file, x, y + h + 0.7, false));
    for (name, value) in fields {
        n = n.child(prop(name, value, x, y + h + 2.5, true));
    }
    for e in &ss.entries {
        let (ex, ey) = pg.p(entry_point(ss, e));
        let (ang, just) = pin_side(e.side);
        n = n.child(
            node("pin")
                .str(&crate::labels::escaped(&e.name))
                .atom(io_shape(e.io))
                .child(at_angle(ex, ey, ang))
                .child(node("uuid").str(&uuid(&format!("{seed}/pin/{}", e.name))))
                .child(effects(1.27, Some(just), false)),
        );
    }
    n.child(node("instances").child(inst))
}

/// How many channels of a `Repeat` symbol go in one column, and the room beside a symbol for the
/// labels on its entries.
const ROWS: usize = 8;
const ROOM: Coord = 30_000_000;

/// Where the channels after the first of each `Repeat` symbol are drawn: in columns to the right
/// of everything on the sheet, with the corners the page must reach. `sheet` is the compiled sheet.
fn channel_slots(sheet: &Sheet, drawn: &Sheet) -> (HashMap<Id, Vec<Point>>, Vec<Point>) {
    let mut counts: Vec<(Id, Point, usize)> = vec![];
    for i in &sheet.items {
        if let Kind::SheetSymbol(ss) = &i.kind {
            match counts.last_mut() {
                Some(last) if last.0 == i.id => last.2 += 1,
                _ => counts.push((i.id, ss.size, 1)),
            }
        }
    }
    let (_, hi) = bbox_points(sheet_points(drawn).into_iter().chain([Point::default(), drawn.size])).unwrap_or_default();
    let (mut x, top) = (hi.x + ROOM, hi.y - to_nm(10.0));
    let (mut slots, mut corners) = (HashMap::new(), vec![]);
    for (id, size, n) in counts.into_iter().filter(|c| c.2 > 1) {
        let (pitch, drop) = (size.x + 2 * ROOM, size.y + to_nm(10.0));
        let at: Vec<Point> = (0..n - 1).map(|m| Point { x: x + (m / ROWS) as Coord * pitch, y: top - (m % ROWS) as Coord * drop }).collect();
        corners.extend(at.iter().flat_map(|p| [Point { x: p.x - ROOM, y: p.y }, Point { x: p.x + size.x + ROOM, y: p.y - size.y }]));
        x += (n - 1).div_ceil(ROWS) as Coord * pitch;
        slots.insert(id, at);
    }
    (slots, corners)
}

/// The sheet symbol drawn as item `id`: one KiCad sheet for each channel of a `Repeat`, the first
/// where it is drawn. A net label on each entry joins the channels to what the drawn one is wired
/// to: the bus member of its channel for `Repeat(SIG)`, one made-up name for an entry they share.
fn symbol_nodes(ctx: &mut Ctx, w: &mut Writing, id: Id, local_labels: bool) -> Vec<Node> {
    let plan = ctx.plan;
    let d = &plan.design;
    let first = w.uses[0].compiled;
    let mut out = vec![];
    for (m, (j, ss, child)) in copies(d, first, id).into_iter().enumerate() {
        let repeat = d.repeats.get(&(first, j));
        let seed = symbol_seed(ctx.project, w.si, id, repeat);
        let at = if m == 0 { ss.at } else { w.slots.get(&id).and_then(|s| s.get(m - 1)).copied().unwrap_or(ss.at) };
        let entries = ss.entries.iter().map(|e| SheetEntry { name: pin_name(e, repeat.is_some()).to_string(), ..e.clone() }).collect();
        let placed = SheetSymbol { at, entries, ..ss.clone() };
        let name = repeat.map_or_else(|| ss.name.clone(), |r| format!("{}{}", symbol_name(&ss.name), r.index));
        let file = child.map_or_else(|| ss.file.clone(), |c| plan.sheets[d.instances[c].sheet].file.clone());
        // Each use of this sheet opens a copy of the child of its own.
        let page = |u: &Use| copies(d, u.compiled, id).get(m).and_then(|c| c.2).map_or(0, |c| plan.page[c]);
        let pages: Vec<(&str, u32)> = w.uses.iter().map(|u| (u.path.as_str(), page(u))).collect();
        out.push(sheet_symbol_node(ctx.name, &w.pg, &seed, (&name, &file), &placed, &pages, ctx.bridges.fields.get(&(w.si, id, m)).map_or(&[], Vec::as_slice)));
        for (e, pin) in ss.entries.iter().zip(&placed.entries) {
            let q = entry_point(&placed, pin);
            let (angle, away) = match e.side {
                Side::Left => (180.0, Point { x: -1, y: 0 }),
                Side::Right => (0.0, Point { x: 1, y: 0 }),
                Side::Top => (90.0, Point { x: 0, y: 1 }),
                Side::Bottom => (270.0, Point { x: 0, y: -1 }),
            };
            let seed = format!("{seed}/net/{}", e.name);
            // A port is a global label in its sheet. Under another label of a sheet that is not the
            // top one, KiCad no longer joins it to its namesakes unless its name is up here too.
            if !local_labels
                && let Some(child) = child
                && let Some(port) = under_port(ctx, first, child, &e.name)
                && ctx.plan.root_sheet != Some(w.si)
            {
                out.push(label_node(false, &port, w.pg.p(q), angle, &format!("{seed}/port")));
            }
            let Some(r) = repeat else { continue };
            if repeat_port(&e.name).is_some() {
                // With no bus to take a member of, the channel's port is joined to nothing here.
                if let Some(member) = repeat_net(&d.project.sheets[first], ss, e, r) {
                    out.push(label_node(local_labels, &member, w.pg.p(q), angle, &seed));
                }
            } else if coppercraft_connect::expand(&e.name).len() > 1 {
                // A bus the channels share joins by its members' names: the drawn symbol is on
                // the bus already, the others get a piece of bus with its name.
                if m > 0 {
                    let end = Point { x: q.x + away.x * to_nm(5.08), y: q.y + away.y * to_nm(5.08) };
                    out.push(node("bus").child(pts(&[w.pg.p(q), w.pg.p(end)])).child(stroke0()).child(node("uuid").str(&uuid(&format!("{seed}/bus")))));
                    out.push(label_node(local_labels, &e.name, w.pg.p(q), angle, &seed));
                }
            } else {
                let shared = w.shared_label(id, symbol_name(&ss.name), &e.name);
                out.push(label_node(true, &shared, w.pg.p(q), angle, &seed));
            }
        }
    }
    out
}

/// The name of the port in `child` of the entry `entry` of a symbol on sheet `si`, where that
/// sheet's own labels call its net something else: noted in `ctx.under`.
fn under_port(ctx: &mut Ctx, si: usize, child: usize, entry: &str) -> Option<String> {
    let port = repeat_port(entry).unwrap_or(entry);
    if coppercraft_connect::expand(port).len() > 1 {
        return None;
    }
    let sheets = &ctx.plan.design.project.sheets;
    let net = sheets[child].items.iter().find_map(|i| if let Kind::Port(p) = &i.kind { (p.name == port).then(|| ctx.nets.items.get(&(child, i.id)))? } else { None })?;
    let above: BTreeSet<&String> = (sheets[si].items.iter())
        .filter_map(|i| if let Kind::NetLabel(l) = &i.kind { (ctx.nets.items.get(&(si, i.id)) == Some(net) && l.text != port).then_some(&l.text) } else { None })
        .collect();
    if above.is_empty() {
        return None;
    }
    let under = ctx.under.entry(net.clone()).or_default();
    under.ports.insert(port.to_string());
    if ctx.plan.root_sheet != Some(si) {
        under.deep = true;
        under.above.extend(above.into_iter().cloned());
    }
    Some(port.to_string())
}

/// A rendered sheet file and the symbols its `lib_symbols` carried.
pub struct Rendered {
    pub text: String,
}

fn header(uuid_s: &str, pg: &Page) -> Node {
    node("kicad_sch")
        .child(node("version").int(20_260_306))
        .child(node("generator").str(GENERATOR))
        .child(node("generator_version").str(GENERATOR_VERSION))
        .child(node("uuid").str(uuid_s))
        .child(node("paper").str("User").num(mm(pg.w)).num(mm(pg.h)))
}

/// The sheet file: the header, the library symbols `used` by name, then the items of `body`.
fn finish(mut body: Node, used: &[String], symlib: &SymLib, nick: &str, head: Node) -> Node {
    let mut seen = HashSet::new();
    let entries = used.iter().filter(|n| seen.insert(n.as_str())).filter_map(|n| symlib.entries.iter().find(|e| e.name == *n));
    let lib = node("lib_symbols").children(entries.map(|e| e.prefixed(nick)));
    let mut out = head.child(lib);
    if let Node::List(v) = &mut body {
        out = out.children(v.drain(1..));
    }
    out.child(node("embedded_fonts").atom("no"))
}

/// The synthesised root: one sheet symbol per child, in a grid.
pub fn render_root(ctx: &mut Ctx) -> Rendered {
    let plan = ctx.plan;
    let n = plan.synth_children.len().max(1);
    let cols = 3usize.min(n);
    let (cw, ch, gap) = (to_nm(40.0), to_nm(25.0), to_nm(20.0));
    let rows = n.div_ceil(cols);
    let pg = Page {
        dx: 0,
        dy: 0,
        w: (cols as i64 * (cw + gap) + gap).max(to_nm(297.0)),
        h: (rows as i64 * (ch + gap) + gap).max(to_nm(210.0)),
    };
    let root_path = format!("/{}", plan.root_uuid);
    let mut body = node("_body");
    for (k, &ci) in plan.synth_children.iter().enumerate() {
        let (col, row) = ((k % cols) as i64, (k / cols) as i64);
        let at = Point { x: gap + col * (cw + gap), y: pg.h - gap - row * (ch + gap) };
        let sh = &ctx.project.sheets[ci];
        let nm = if sh.name.is_empty() { format!("sheet{}", ci + 1) } else { sh.name.clone() };
        let symbol = SheetSymbol { at, size: Point { x: cw, y: ch }, ..Default::default() };
        body = body.child(sheet_symbol_node(ctx.name, &pg, &format!("syn/{ci}"), (&nm, &plan.sheets[ci].file), &symbol, &[(&root_path, plan.page[ci])], &[]));
    }
    let node_ = finish(body, &[], ctx.symlib, ctx.nick, header(&plan.root_uuid, &pg));
    Rendered { text: node_.to_text() }
}

/// A port, as a label on each of its ends in use: ours connects at both and KiCad's at one point.
fn port_nodes(sheet: &Sheet, ii: usize, p: &coppercraft_model::sch::Port, pg: &Page, seed: &str, global: bool, entry: bool) -> Vec<Node> {
    let ends = port_ends(p);
    let mut used_ends: Vec<usize> = (0..2).filter(|&k| touches(sheet, ii, ends[k])).collect();
    if used_ends.is_empty() {
        used_ends.push(0);
    }
    let mut out = vec![];
    for k in used_ends {
        let (x, y) = pg.p(ends[k]);
        // The text runs back over the port from the far end.
        let a = norm_angle(if p.vertical { 90.0 } else { 0.0 } + 180.0 * k as f64);
        let seed = if k == 0 { seed.to_string() } else { format!("{seed}/far") };
        let mk = |head: &str| {
            node(head)
                .str(&crate::labels::escaped(&p.name))
                .child(node("shape").atom(io_shape(p.io)))
                .child(at_angle(x, y, a))
                .child(effects(1.27, Some(label_justify(a, true)), false))
        };
        if global {
            out.push(
                mk("global_label")
                    .child(node("fields_autoplaced").atom("yes"))
                    .child(node("uuid").str(&uuid(&seed)))
                    .child(
                        prop("Intersheetrefs", "${INTERSHEET_REFS}", x, y, true),
                    ),
            );
        }
        // A global label joins every sheet, so ports that stay local get only this one.
        if !global || entry {
            out.push(mk("hierarchical_label").child(node("uuid").str(&uuid(&format!("{seed}/h")))));
        }
    }
    out
}

/// Text frames and parameter sets, which KiCad does not have: frames go out as text (in a
/// rectangle when bordered), parameter sets as text of the parameters they show.
fn note_nodes(kind: &Kind, pt: crate::symbols::PtFn, seed: &str) -> Vec<Node> {
    use coppercraft_model::sch::{Justify, Text, wrap_text};
    let text = |at: Point, text: String, size: Coord| text_node(&Text { at, text, size, angle: 0.0, justify: Justify::BottomLeft, font: Default::default() }, pt, Some(seed));
    match kind {
        Kind::TextFrame(f) => {
            let top_left = Point { x: f.a.x.min(f.b.x) + f.size / 3, y: f.a.y.max(f.b.y) - f.size / 3 - f.size };
            let mut out = vec![text(top_left, wrap_text(&f.text, f.size, (f.a.x - f.b.x).abs() - f.size).join("\n"), f.size)];
            if f.border || f.note {
                out.extend(shape_nodes(&Shape::Rect { a: f.a, b: f.b, width: 0, filled: false }, pt, Some(&format!("{seed}/frame"))));
            }
            out
        }
        Kind::ParameterSet(p) => {
            let shown = p.params.iter().filter(|q| !p.hidden.contains(&q.name)).map(|q| format!("{}={}", q.name, q.value));
            let lines: Vec<String> = std::iter::once(p.name.clone()).filter(|n| !n.is_empty()).chain(shown).collect();
            if lines.is_empty() { vec![] } else { vec![text(p.at, lines.join("\n"), 1_270_000)] }
        }
        _ => vec![],
    }
}

fn components(sheet: &Sheet) -> HashMap<Id, &Component> {
    sheet.items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { Some((i.id, c)) } else { None }).collect()
}

/// Every net name written on the sheet.
fn names_on(sheet: &Sheet) -> HashSet<String> {
    let name = |i: &coppercraft_model::sch::Item| match &i.kind {
        Kind::NetLabel(l) => Some(l.text.clone()),
        Kind::Port(p) => Some(p.name.clone()),
        Kind::PowerPort(p) => Some(p.net.clone()),
        _ => None,
    };
    sheet.items.iter().filter_map(|i| name(i)).flat_map(|n| coppercraft_connect::expand(&n).into_iter().chain([n.clone()])).collect()
}

pub fn render_sheet(ctx: &mut Ctx, si: usize) -> Rendered {
    let plan = ctx.plan;
    let d = &plan.design;
    let drawn = &ctx.project.sheets[si];
    let out = &plan.sheets[si];
    let unused = [Use { path: format!("/{}", plan.root_uuid), compiled: si }];
    let uses: &[Use] = if out.uses.is_empty() { &unused } else { &out.uses };
    // The first use as the netlist compiler reads it: masked objects left out, and a `Repeat`
    // symbol once for each channel.
    let sheet = &d.project.sheets[uses[0].compiled];
    let (slots, corners) = channel_slots(sheet, drawn);
    let pg = page_for(drawn, &corners);
    let exact = crate::exact::exact(sheet, &pg);
    let sheet = &*exact.sheet;
    let is_root = plan.root_sheet == Some(si);
    let file_uuid = if is_root { plan.root_uuid.clone() } else { uuid(&format!("file/{si}")) };
    let pt = |p: Point| pg.p(p);
    let mut w = Writing { si, imported: drawn.is_imported(), pg, uses, slots, taken: names_on(sheet), shared: HashMap::new() };
    let mut used: Vec<String> = vec![];
    let mut body = node("_body");
    // Net Identifier Scope, as the netlist compiler reads it.
    let local_labels = hierarchical(ctx.project);
    let scope = effective_scope(ctx.project);
    let global_ports = !local_labels || scope == NetScope::Flat;
    let (own, named): (_, Vec<_>) = (components(drawn), uses.iter().map(|u| components(&d.project.sheets[u.compiled])).collect());
    let room = LabelRoom::new(drawn);
    let net_labels = if local_labels && scope != NetScope::Flat {
        HashMap::new()
    } else if scope == NetScope::Flat {
        let globals = labels::flat_globals(&ctx.plan.design, ctx.nets);
        let global = globals.get(&uses[0].compiled);
        let (mut forced, mut local) = (HashMap::new(), HashSet::new());
        for it in &sheet.items {
            if let Kind::NetLabel(l) = &it.kind {
                if global.is_some_and(|g| g.contains(&l.text)) {
                    forced.insert(l.text.clone(), true);
                } else {
                    local.insert(l.text.clone());
                }
            }
        }
        labels::place(sheet, &forced, &local)
    } else {
        labels::place(sheet, ctx.entangled, ctx.plain)
    };
    for (ii, it) in sheet.items.iter().enumerate() {
        let seed = format!("sch/{si}/{}", it.id.0);
        let stroke_n = stroke0();
        match &it.kind {
            Kind::Component(c) => {
                // The drawn part: a channel's copy has the channel's name and link.
                let (n, sym) = part_node(ctx, &w, it.id, own.get(&it.id).copied().unwrap_or(c), &room, Some(&named));
                used.push(sym);
                body = body.child(n);
            }
            Kind::Wire { points, .. } | Kind::Bus { points, .. } => {
                let head = if matches!(it.kind, Kind::Wire { .. }) { "wire" } else { "bus" };
                for (k, w) in points.windows(2).enumerate() {
                    body = body.child(
                        node(head)
                            .child(pts(&[pt(w[0]), pt(w[1])]))
                            .child(stroke_n.clone())
                            .child(node("uuid").str(&uuid(&format!("{seed}/{k}")))),
                    );
                }
            }
            Kind::BusEntry { a, b } => {
                let (x, y) = pt(*a);
                let (dx, dy) = pg.d(Point { x: b.x - a.x, y: b.y - a.y });
                body = body.child(
                    node("bus_entry")
                        .child(at(x, y))
                        .child(node("size").num(dx).num(dy))
                        .child(stroke_n)
                        .child(node("uuid").str(&uuid(&seed))),
                );
            }
            Kind::Junction { at: p } => body = body.child(junction_node(pt(*p), &seed)),
            Kind::NetLabel(l) => {
                let Written { local, at, angle } = net_labels.get(&ii).copied().unwrap_or_else(|| labels::as_drawn(l, true));
                body = body.child(label_node(local, &l.text, pt(at), angle, &seed));
            }
            Kind::PowerPort(p) => {
                let (nodes, sym) = power_nodes(ctx, &w, &seed, p, scope == NetScope::StrictHierarchical);
                used.push(sym);
                body = body.children(nodes);
            }
            Kind::Port(p) => {
                let global = global_ports || p.io == PortIo::OffSheet;
                body = body.children(port_nodes(sheet, ii, p, &pg, &seed, global, out.entry_names.contains(&p.name)));
            }
            // Every channel of a Repeat is written with the first.
            Kind::SheetSymbol(_) if ii > 0 && sheet.items[ii - 1].id == it.id => {}
            Kind::SheetSymbol(_) => body = body.children(symbol_nodes(ctx, &mut w, it.id, local_labels)),
            Kind::NoErc { at: p, violation: None } => {
                let (x, y) = pt(exact.snap(*p));
                body = body.child(node("no_connect").child(at(x, y)).child(node("uuid").str(&uuid(&seed))));
            }
            // KiCad's no-connect marker cannot encode a waiver for one CopperCraft rule.
            Kind::NoErc { violation: Some(_), .. } => {}
            Kind::Text(t) => body = body.child(text_node(t, &pt, Some(&seed))),
            Kind::Shape(s) => body = body.children(shape_nodes(s, &pt, Some(&seed))),
            Kind::TextFrame(_) | Kind::ParameterSet(_) => body = body.children(note_nodes(&it.kind, &pt, &seed)),
            // KiCad has no compile mask: its outline is drawn, and what is inside it is not part
            // of the design (see below).
            Kind::CompileMask { a, b } => body = body.children(shape_nodes(&Shape::Rect { a: *a, b: *b, width: 0, filled: false }, &pt, Some(&seed))),
            Kind::Blanket(_) | Kind::Image(_) => {}
            // KiCad has no signal harness: global labels at the entries join its nets (below).
            Kind::HarnessConnector(_) | Kind::SignalHarness { .. } => {}
        }
    }
    // Parts under a compile mask stay on the drawing, marked as not on the board or in the bill of
    // materials, so KiCad leaves them out of the netlist. The wires and names under the mask are
    // left out: they would join or rename the nets they touch.
    let hidden = masked(drawn);
    for it in drawn.items.iter().filter(|i| hidden.contains(&i.id)) {
        if let Kind::Component(c) = &it.kind {
            let (n, sym) = part_node(ctx, &w, it.id, c, &room, None);
            used.push(sym);
            body = body.child(n);
        }
    }
    for (k, (q, angle, text)) in ctx.bridges.labels.get(&si).into_iter().flatten().enumerate() {
        body = body.child(label_node(false, text, pt(exact.snap(*q)), *angle, &format!("sch/{si}/bridge/{k}")));
    }
    for p in junctions_needed(sheet) {
        body = body.child(junction_node(pt(exact.snap(p)), &format!("sch/{si}/junction/{},{}", p.x, p.y)));
    }
    let _ = justify_str;
    let head = header(&file_uuid, &pg).child(crate::wks::title_block(&coppercraft_model::frame::Fields::of(ctx.project, si)));
    let node_ = finish(body, &used, ctx.symlib, ctx.nick, head);
    Rendered { text: node_.to_text() }
}
