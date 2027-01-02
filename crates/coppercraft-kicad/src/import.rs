//! Reading KiCad libraries: a `.kicad_sym` file and `.pretty` footprint folders become
//! `.cclib` library parts. Parts are paired through each symbol's Footprint property, come out
//! unverified, and say where they came from.

use crate::sexpr::{self, Node};
use crate::util::read_text;
use coppercraft_model::Param;
use coppercraft_model::geom::{Arc, Point, Polygon, mm, pt};
use coppercraft_model::pcb::{Body, Footprint, Hole, Item, Kind, Layer, ModelPlacement, Pad, PadShape, RegionKind};
use coppercraft_model::sch::{Pin, PinType, Shape, Symbol};
use coppercraft_model::{Id, pcb};
use coppercraft_parts::Part;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const LINE: i64 = 254_000;

/// What to import.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Only these symbols (by name); empty means all.
    pub only: Vec<String>,
    /// The footprint for symbols that name none: `Lib:Name` or just `Name`.
    pub footprint: Option<String>,
}

/// One imported part and the things that were approximated or dropped on the way.
#[derive(Debug)]
pub struct Imported {
    pub part: Part,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub parts: Vec<Imported>,
    /// Symbols that were not imported, each with the reason.
    pub skipped: Vec<(String, String)>,
}

pub(crate) fn num(n: &Node, i: usize) -> f64 {
    n.arg(i).and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

/// The value of a `(name value)` child.
pub(crate) fn child_text<'a>(n: &'a Node, name: &'a str) -> Option<&'a str> {
    n.find(name).and_then(|c| c.arg(0))
}

pub(crate) fn pin_hidden(n: &Node) -> bool {
    match n {
        Node::List(v) => v.iter().any(|c| matches!(c, Node::Atom(a) if a == "hide") || (c.head() == Some("hide") && c.arg(0).is_none_or(|v| v == "yes" || v == "true"))),
        _ => false,
    }
}

pub(crate) fn stroke_of(n: &Node) -> f64 {
    n.find("stroke").and_then(|s| child_text(s, "width")).or_else(|| child_text(n, "width")).and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

fn width_of(n: &Node) -> i64 {
    let w = stroke_of(n);
    if w <= 0.0 { LINE } else { mm(w) }
}

/// KiCad fill types: `outline` (stroke colour), `background` (the body colour), `none`.
pub(crate) fn fill_type(n: &Node) -> &str {
    n.find("fill").and_then(|f| child_text(f, "type").or_else(|| f.arg(0))).unwrap_or("none")
}

pub(crate) fn filled(n: &Node) -> bool {
    !matches!(fill_type(n), "none" | "no")
}

fn norm(a: f64) -> f64 {
    a.rem_euclid(360.0)
}

/// An arc through three points, as KiCad stores it (start, mid, end), in a Y-up frame.
pub(crate) fn arc3(s: (f64, f64), m: (f64, f64), e: (f64, f64)) -> Option<Arc> {
    let d = 2.0 * (s.0 * (m.1 - e.1) + m.0 * (e.1 - s.1) + e.0 * (s.1 - m.1));
    if d.abs() < 1e-9 {
        return None;
    }
    let sq = |p: (f64, f64)| p.0 * p.0 + p.1 * p.1;
    let ux = (sq(s) * (m.1 - e.1) + sq(m) * (e.1 - s.1) + sq(e) * (s.1 - m.1)) / d;
    let uy = (sq(s) * (e.0 - m.0) + sq(m) * (s.0 - e.0) + sq(e) * (m.0 - s.0)) / d;
    let radius = (s.0 - ux).hypot(s.1 - uy);
    // So wide an arc is a line.
    if radius >= 10_000.0 {
        return None;
    }
    let ang = |p: (f64, f64)| (p.1 - uy).atan2(p.0 - ux).to_degrees();
    let (a0, am, a1) = (ang(s), ang(m), ang(e));
    let ccw = norm(a1 - a0);
    let sweep = if norm(am - a0) <= ccw { ccw } else { ccw - 360.0 };
    Some(Arc { centre: pt(mm(ux), mm(uy)), radius: mm(radius), start: a0, sweep })
}

pub(crate) fn xy_list(n: &Node) -> Vec<(f64, f64)> {
    n.find("pts").map(|p| p.find_all("xy").map(|q| (num(q, 0), num(q, 1))).collect()).unwrap_or_default()
}

pub(crate) fn p2(n: &Node, name: &str) -> (f64, f64) {
    n.find(name).map(|c| (num(c, 0), num(c, 1))).unwrap_or((0.0, 0.0))
}

// ---------------------------------------------------------------- symbols

struct Def<'a> {
    node: &'a Node,
    parent: Option<&'a str>,
}

pub(crate) fn pin_type(t: &str) -> PinType {
    match t {
        "input" => PinType::Input,
        "output" => PinType::Output,
        "bidirectional" => PinType::Io,
        "tri_state" => PinType::HiZ,
        "open_collector" => PinType::OpenCollector,
        "open_emitter" => PinType::OpenEmitter,
        "power_in" => PinType::Power,
        "power_out" => PinType::PowerOutput,
        _ => PinType::Passive,
    }
}

/// Arrowheads and dots: no side longer than 2.54 mm.
fn small(pts: &[Point]) -> bool {
    let span = |f: fn(&Point) -> i64| pts.iter().map(f).max().unwrap_or(0) - pts.iter().map(f).min().unwrap_or(0);
    span(|p| p.x).max(span(|p| p.y)) <= mm(2.54)
}

pub(crate) fn symbol_shape(n: &Node, out: &mut Symbol, warn: &mut Vec<String>) {
    let (w, kind) = (width_of(n), fill_type(n));
    let p = |q: (f64, f64)| pt(mm(q.0), mm(q.1));
    match n.head() {
        // Our rectangle and ellipse draw the pale body fill when `filled` is false (rect) or true (ellipse), and the stroke colour when a rect is `filled`;
        // so `background` is the standard body fill, `outline` is the stroke colour (small shapes only) and `none` stays empty where the shape can be.
        Some("rectangle") => {
            let (a, b) = (p(p2(n, "start")), p(p2(n, "end")));
            let solid = kind == "outline" && small(&[a, b]);
            out.shapes.push(Shape::Rect { a, b, width: w, filled: solid });
        }
        Some("circle") => {
            let r = mm(child_text(n, "radius").and_then(|s| s.parse().ok()).unwrap_or(0.0));
            out.shapes.push(Shape::Ellipse { centre: p(p2(n, "center")), radius: pt(r, r), width: w, filled: kind == "background" });
        }
        Some("arc") => match n.find("mid").and_then(|_| arc3(p2(n, "start"), p2(n, "mid"), p2(n, "end"))) {
            Some(arc) => out.shapes.push(Shape::Arc { arc, width: w }),
            None => warn.push("an arc in the old KiCad format was dropped".into()),
        },
        Some("polyline") => {
            let pts: Vec<Point> = xy_list(n).into_iter().map(p).collect();
            if pts.len() >= 2 {
                if kind != "none" && pts.len() >= 3 {
                    let mut pg = pts;
                    if pg.first() == pg.last() {
                        pg.pop();
                    }
                    // A polygon is either outlined or solid stroke colour: `background` ones sit on the body fill outlined; small `outline` ones (arrowheads) are solid.
                    let solid = kind == "outline" && small(&pg);
                    out.shapes.push(Shape::Polygon { points: pg, width: w, filled: solid });
                } else {
                    out.shapes.push(Shape::Polyline { points: pts, width: w });
                }
            }
        }
        Some("bezier") => out.shapes.push(Shape::Bezier { points: xy_list(n).into_iter().map(p).collect(), width: w }),
        Some("text" | "text_box") => warn.push("symbol text was dropped".into()),
        _ => {}
    }
}

pub(crate) fn symbol_pin(n: &Node) -> Pin {
    let (x, y) = n.find("at").map_or((0.0, 0.0), |a| (num(a, 0), num(a, 1)));
    let ka = n.find("at").map_or(0.0, |a| num(a, 2));
    let len = mm(child_text(n, "length").and_then(|s| s.parse().ok()).unwrap_or(0.0));
    let hot = pt(mm(x), mm(y));
    // KiCad's angle points from the wire end towards the body; ours points from the body out.
    let angle = norm(ka + 180.0);
    let at = Point::polar(hot, len, ka);
    let name = n.find("name").and_then(|c| c.arg(0)).unwrap_or("");
    // Only a hidden power input joins the net of its name in KiCad; other hidden pins (the extra
    // drains of a MOSFET) are ordinary pins. An unconnected pin stays hidden and loses its name,
    // which joins it to nothing.
    let kind = n.arg(0).unwrap_or("passive");
    let unconnected = kind == "no_connect" && pin_hidden(n);
    let hidden = unconnected || kind == "power_in" && pin_hidden(n);
    Pin {
        number: n.find("number").and_then(|c| c.arg(0)).unwrap_or("").into(),
        name: if unconnected || name == "~" { String::new() } else { name.into() },
        at,
        length: len,
        angle,
        electrical: pin_type(kind),
        hidden,
        hide_number: false,
        hide_name: false,
        part: 0,
        number_size: 0,
        name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: kind == "no_connect", own_name: None,
    }
}

/// The most units a symbol may have. Units that are missing are made too, so one absurd number
/// would fill the memory.
pub(crate) const MAX_UNITS: u32 = 1000;

/// `Name_unit_style` of a sub-symbol.
pub(crate) fn unit_style(name: &str) -> Option<(u32, u32)> {
    let mut it = name.rsplitn(3, '_');
    let style = it.next()?.parse().ok()?;
    let unit = it.next()?.parse().ok()?;
    Some((unit, style))
}

/// A parsed symbol library: each part with its `Lib:Name` footprint, and the symbols left out with why.
pub type ParsedSymbols = (Vec<(Imported, String)>, Vec<(String, String)>);

/// Parse every symbol in a `.kicad_sym` text into parts that still lack a footprint. The second
/// element of each pair is the Footprint property (`Lib:Name`, possibly empty).
pub fn parse_symbols(text: &str, lib: &str) -> Result<ParsedSymbols, String> {
    let root = sexpr::parse(text).map_err(|e| format!("not a KiCad symbol library: {e}"))?;
    if root.head() != Some("kicad_symbol_lib") {
        return Err("not a KiCad symbol library (no kicad_symbol_lib); open and save it in KiCad, or get a new copy".into());
    }
    let mut defs: HashMap<&str, Def> = HashMap::new();
    let mut order = vec![];
    for s in root.find_all("symbol") {
        if let Some(name) = s.arg(0) {
            defs.insert(name, Def { node: s, parent: s.find("extends").and_then(|e| e.arg(0)) });
            order.push(name);
        }
    }
    let mut out = vec![];
    let mut skipped = vec![];
    for name in order {
        match convert_symbol(name, &defs, lib) {
            Ok(v) => out.push(v),
            Err(why) => skipped.push((name.to_string(), why)),
        }
    }
    Ok((out, skipped))
}

fn convert_symbol(name: &str, defs: &HashMap<&str, Def>, lib: &str) -> Result<(Imported, String), String> {
    let mut warnings = vec![];
    // Walk the extends chain: properties of the child win; units come from the nearest ancestor that has any.
    let mut props: HashMap<String, String> = HashMap::new();
    let mut unit_nodes: Vec<&Node> = vec![];
    let mut power = false;
    let mut cur = Some(name);
    let mut depth = 0;
    while let Some(n) = cur {
        let d = defs.get(n).ok_or_else(|| format!("extends `{n}`, which is not in the library"))?;
        for p in d.node.find_all("property") {
            if let (Some(k), Some(v)) = (p.arg(0), p.arg(1)) {
                props.entry(k.to_string()).or_insert_with(|| v.to_string());
            }
        }
        power |= d.node.find("power").is_some();
        if unit_nodes.is_empty() {
            unit_nodes = d.node.find_all("symbol").collect();
        }
        cur = d.parent;
        depth += 1;
        if depth > 8 {
            return Err("extends chain too deep".into());
        }
    }
    if power {
        return Err("a power symbol; use sch.place.power_port instead".into());
    }
    let reference = props.get("Reference").cloned().unwrap_or_default();
    if reference.starts_with('#') {
        return Err(format!("`{reference}` is a schematic-only symbol, not a component"));
    }
    // Style 0 and 1 only: the first body style; style 2 is the De Morgan alternate.
    let mut units: std::collections::BTreeMap<u32, Symbol> = Default::default();
    let mut dropped_alt = false;
    for u in unit_nodes {
        let Some((unit, style)) = u.arg(0).and_then(unit_style) else { continue };
        if style > 1 {
            dropped_alt = true;
            continue;
        }
        let sym = units.entry(unit).or_default();
        for g in u.find_all("pin") {
            sym.pins.push(symbol_pin(g));
        }
        for g in match u {
            Node::List(v) => v.iter().filter(|c| c.head().is_some_and(|h| h != "pin" && h != "unit_name")),
            _ => unreachable!(),
        } {
            symbol_shape(g, sym, &mut warnings);
        }
    }
    if dropped_alt {
        warnings.push("only the first body style was imported (the alternate De Morgan style was dropped)".into());
    }
    let common = units.remove(&0).unwrap_or_default();
    let n_units = units.keys().max().copied().unwrap_or(1);
    if n_units > MAX_UNITS {
        return Err(format!("it has a unit {n_units}, and a symbol may have {MAX_UNITS}: correct the unit's number in KiCad's symbol editor"));
    }
    let mut built: Vec<Symbol> = vec![];
    for u in 1..=n_units {
        let mut s = common.clone();
        if let Some(own) = units.get(&u) {
            s.pins.extend(own.pins.iter().cloned());
            s.shapes.extend(own.shapes.iter().cloned());
        }
        // A unit with pins and no drawing (the power unit of an op-amp or gate) gets a box round its pins.
        if s.shapes.is_empty() && !s.pins.is_empty() {
            let (x0, x1) = (s.pins.iter().map(|p| p.at.x).min().unwrap_or(0), s.pins.iter().map(|p| p.at.x).max().unwrap_or(0));
            let (y0, y1) = (s.pins.iter().map(|p| p.at.y).min().unwrap_or(0), s.pins.iter().map(|p| p.at.y).max().unwrap_or(0));
            // Pins end on the box edge; a box with no extent along one axis is widened to 200 mil.
            let pad = 2_540_000;
            let (x0, x1) = if x1 - x0 < pad { (x0 - pad, x1 + pad) } else { (x0, x1) };
            let (y0, y1) = if y1 - y0 < pad { (y0 - pad, y1 + pad) } else { (y0, y1) };
            s.shapes.push(Shape::Rect { a: Point { x: x0, y: y1 }, b: Point { x: x1, y: y0 }, width: 254_000, filled: false });
        }
        built.push(s);
    }
    if built.is_empty() || built.iter().all(|s| s.pins.is_empty()) {
        return Err("no pins".into());
    }
    let prefix: String = reference.chars().filter(|c| c.is_alphabetic()).collect();
    let get = |k: &[&str]| k.iter().find_map(|k| props.get(*k)).filter(|v| !v.is_empty() && *v != "~").cloned().unwrap_or_default();
    let value = get(&["Value"]);
    let datasheet = get(&["Datasheet"]);
    let model3d = String::new();
    let part = Part {
        id: format!("{}_{}", sanitize(lib), sanitize(name)),
        mpn: get(&["MPN", "Mfr. Part #", "Manufacturer_Part_Number", "MANUFACTURER_PART_NUMBER", "Manufacturer Part Number", "Mfr Part Number"]),
        manufacturer: get(&["Manufacturer", "MANUFACTURER", "Mfr", "Mfr.", "Manufacturer_Name"]),
        description: get(&["Description", "ki_description"]),
        prefix: if prefix.is_empty() { "U".into() } else { prefix },
        params: if value.is_empty() { vec![] } else { vec![Param { name: "Value".into(), value }] },
        symbol: built[0].clone(),
        units: if n_units > 1 { built } else { vec![] },
        footprint: Footprint::default(),
        datasheet: if datasheet.starts_with("http") { datasheet } else { String::new() },
        model3d,
        source: format!("imported from KiCad {lib}:{name}"),
        ..Part::default()
    };
    Ok((Imported { part, warnings }, get(&["Footprint"])))
}

fn sanitize(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || "-_.+".contains(c) { c } else { '_' }).collect();
    t.trim_matches('_').to_string()
}

// -------------------------------------------------------------- footprints

fn layer_of(name: &str) -> Option<Layer> {
    Some(match name {
        "F.SilkS" | "F.Silkscreen" => Layer::TopOverlay,
        "B.SilkS" | "B.Silkscreen" => Layer::BottomOverlay,
        "F.CrtYd" | "F.Courtyard" => Layer::COURTYARD,
        "F.Mask" => Layer::TopSolder,
        "B.Mask" => Layer::BottomSolder,
        "F.Paste" => Layer::TopPaste,
        "B.Paste" => Layer::BottomPaste,
        "F.Fab" => Layer::Mechanical(13),
        "B.Fab" => Layer::Mechanical(12),
        _ => return None,
    })
}

/// A footprint file's content.
pub struct ParsedFootprint {
    pub footprint: Footprint,
    pub model3d: String,
    pub warnings: Vec<String>,
}

/// KiCad footprints are Y down; ours are Y up.
pub(crate) fn fp(p: (f64, f64)) -> Point {
    pt(mm(p.0), mm(-p.1))
}

struct Ids(u64);
impl Ids {
    fn item(&mut self, kind: Kind) -> Item {
        self.0 += 1;
        Item { id: Id(self.0), origin: None, net: None, kind }
    }
}

fn track_loop(ids: &mut Ids, out: &mut Vec<Item>, layer: Layer, pts: &[Point], width: i64) {
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        if a != b {
            out.push(ids.item(Kind::Track { layer, a, b, width }));
        }
    }
}

/// The footprint's own mask and paste margins, which its pads take unless they set their own.
/// Its other overrides have no equivalent in a footprint here and are warned about.
fn footprint_margins(root: &Node, warnings: &mut Vec<String>) -> pcb::Expansion {
    let value = |n: &str| child_text(root, n).and_then(|s| s.parse::<f64>().ok()).filter(|v| *v != 0.0);
    if let Some(r) = value("solder_paste_margin_ratio").or(value("solder_paste_ratio")) {
        warnings.push(format!("the footprint's paste margin as a ratio ({}%) was dropped; set the paste expansion of its pads in the footprint editor", r * 100.0));
    }
    if let Some(c) = value("clearance") {
        warnings.push(format!("the footprint's own clearance ({c} mm) was dropped; add a clearance rule for the part on your board"));
    }
    pcb::Expansion { mask: value("solder_mask_margin").map(mm), paste: value("solder_paste_margin").map(mm), tented: Default::default() }
}

/// A rule area (keepout zone) of the footprint: a keepout where it forbids tracks, a pour cutout
/// where it forbids only pours. What cannot be kept is warned about.
fn rule_area(c: &Node, ids: &mut Ids, items: &mut Vec<Item>, warnings: &mut Vec<String>) {
    let Some(k) = c.find("keepout") else {
        warnings.push("a copper zone in the footprint was dropped; draw it as a polygon pour on your board".into());
        return;
    };
    let no = |what: &str| child_text(k, what) == Some("not_allowed");
    let kind = if no("tracks") {
        RegionKind::KeepOut
    } else if no("copperpour") {
        RegionKind::Cutout
    } else {
        warnings.push("a rule area that keeps out only vias, pads or footprints was dropped; draw a keepout in the footprint editor if the part needs one".into());
        return;
    };
    let names: Vec<&str> = match c.find("layers").or(c.find("layer")) {
        Some(Node::List(v)) => v.iter().skip(1).filter_map(Node::text).collect(),
        _ => vec![],
    };
    let on = |side: &str| names.iter().any(|l| l.strip_suffix(".Cu").is_some_and(|p| p == side || p == "*" || p == "F&B"));
    let layer = match (on("F"), on("B")) {
        (true, true) if kind == RegionKind::KeepOut => Layer::KeepOut,
        (true, true) => Layer::MultiLayer,
        (true, false) => Layer::Copper(0),
        // As for a pad on the back only: no footprint layer is the bottom of every board.
        _ => {
            warnings.push("a rule area that is not on the front copper was dropped; draw it in the footprint editor on your board's layer".into());
            return;
        }
    };
    let outline: Vec<Point> = c.find("polygon").map(xy_list).unwrap_or_default().into_iter().map(fp).collect();
    if outline.len() < 3 {
        return;
    }
    if kind == RegionKind::KeepOut && !(no("vias") && no("pads") && no("copperpour")) {
        warnings.push("a rule area that keeps out tracks was imported as a keepout for all copper (tracks, vias, pads and pours)".into());
    }
    items.push(ids.item(Kind::Region { layer, polygon: Polygon { outline, holes: vec![] }, kind }));
}

/// One `(model ...)` of a footprint, or why it cannot be shown.
pub(crate) fn model_or_why(c: &Node) -> Result<Option<(String, ModelPlacement)>, (String, &'static str)> {
    let Some(path) = c.arg(0).filter(|p| !p.is_empty()).map(str::to_string) else { return Ok(None) };
    let xyz = |name: &str, none: f64| c.find(name).and_then(|n| n.find("xyz")).map_or([none; 3], |n| [0, 1, 2].map(|i| num(n, i)));
    let scale = xyz("scale", 1.0);
    if pin_hidden(c) {
        return Err((path, "it is hidden in KiCad"));
    }
    if path.starts_with("kicad-embed:") {
        return Err((path, "it is embedded in the KiCad file, which is not read yet; export it from Embedded Files in KiCad and attach it with part.model.set"));
    }
    if scale.contains(&0.0) {
        return Err((path, "its scale is 0"));
    }
    // `offset` is in mm; the `at` of older files is in inches.
    let at = if c.find("offset").is_some() { xyz("offset", 0.0) } else { xyz("at", 0.0).map(|v| v * 25.4) };
    // 0 minus the angle, so no angle is 0 and not -0.
    Ok(Some((path, ModelPlacement { offset: pt(mm(at[0]), mm(at[1])), angle: 0.0, rotation: xyz("rotate", 0.0).map(|v| 0.0 - v), dz: mm(at[2]), scale })))
}

/// One `(model ...)` of a footprint: its file, and where KiCad puts it: sized, then turned
/// clockwise about X, Y and Z, then moved. None, with a warning, for one that cannot be shown.
pub(crate) fn model(c: &Node, footprint: &str, warnings: &mut Vec<String>) -> Option<(String, ModelPlacement)> {
    match model_or_why(c) {
        Ok(model) => model,
        Err((path, why)) => {
            warnings.push(format!("3D model {path} of footprint {footprint} was left out: {why}"));
            None
        }
    }
}

/// Put `models` on a footprint: the first is the part's own model (returned), and each further
/// one is named by the body that places it.
fn place_models(footprint: &mut Footprint, models: Vec<(String, ModelPlacement)>) -> String {
    for (i, (path, place)) in models.iter().enumerate() {
        let file = if i == 0 { String::new() } else { path.clone() };
        footprint.bodies.push(Body { file, ..Body::for_model(vec![], Some(*place)) });
    }
    models.into_iter().next().map(|(p, _)| p).unwrap_or_default()
}

/// Read a `.kicad_mod` file, with the model paths that KiCad takes from the project's folder
/// (`${KIPRJMOD}/...`, or relative) made whole.
pub fn read_footprint(path: &Path) -> Result<ParsedFootprint, String> {
    let mut p = parse_footprint(&read_text(path)?).map_err(|e| format!("{}: {e}", path.display()))?;
    let project = std::path::absolute(path).ok().and_then(|f| f.ancestors().skip(1).find(|d| holds_project(d)).map(Path::to_path_buf));
    for m in std::iter::once(&mut p.model3d).chain(p.footprint.bodies.iter_mut().map(|b| &mut b.file)).filter(|m| !m.is_empty()) {
        let own = m.strip_prefix("${KIPRJMOD}").map(|r| r.trim_start_matches(['/', '\\']));
        if own.is_none() && (m.starts_with("${") || Path::new(m.as_str()).is_absolute()) {
            continue;
        }
        match &project {
            Some(d) => *m = d.join(own.unwrap_or(m)).to_string_lossy().into_owned(),
            None => p.warnings.push(format!("3D model {m} of footprint {} is in the folder of a KiCad project, and no folder above {} holds a .kicad_pro; attach the file with part.model.set", p.footprint.name, path.display())),
        }
    }
    Ok(p)
}

fn holds_project(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|d| d.flatten().any(|f| f.path().extension().is_some_and(|e| e == "kicad_pro")))
}

pub fn parse_footprint(text: &str) -> Result<ParsedFootprint, String> {
    let root = sexpr::parse(text).map_err(|e| format!("not a KiCad footprint: {e}"))?;
    if !matches!(root.head(), Some("footprint" | "module")) {
        return Err("not a KiCad footprint (no footprint node); open and save it in KiCad, or get a new copy".into());
    }
    let mut warnings = vec![];
    let mut ids = Ids(0);
    let mut items: Vec<Item> = vec![];
    let mut ignored = 0usize;
    let mut texts = 0usize;
    let mut models = vec![];
    let name = root.arg(0).unwrap_or("").to_string();
    let margins = footprint_margins(&root, &mut warnings);
    let Node::List(children) = &root else { unreachable!() };
    for c in children {
        let Some(h) = c.head() else { continue };
        let layer = c.find("layer").and_then(|l| l.arg(0)).and_then(layer_of);
        let w = width_of(c);
        match h {
            "pad" => pad(c, margins, &mut ids, &mut items, &mut warnings),
            "zone" => rule_area(c, &mut ids, &mut items, &mut warnings),
            "model" => models.extend(model(c, &name, &mut warnings)),
            "fp_text" if c.arg(0) == Some("user") => texts += 1,
            "fp_line" | "fp_rect" | "fp_circle" | "fp_arc" | "fp_poly" | "fp_curve" => {
                let Some(layer) = layer else {
                    ignored += 1;
                    continue;
                };
                match h {
                    "fp_line" => items.push(ids.item(Kind::Track { layer, a: fp(p2(c, "start")), b: fp(p2(c, "end")), width: w })),
                    "fp_rect" => {
                        let (a, b) = (fp(p2(c, "start")), fp(p2(c, "end")));
                        if filled(c) {
                            items.push(ids.item(Kind::Fill { layer, a, b, angle: 0.0 }));
                        } else {
                            track_loop(&mut ids, &mut items, layer, &[a, pt(b.x, a.y), b, pt(a.x, b.y)], w);
                        }
                    }
                    "fp_circle" => {
                        let (c0, e) = (p2(c, "center"), p2(c, "end"));
                        let r = mm(((e.0 - c0.0).powi(2) + (e.1 - c0.1).powi(2)).sqrt());
                        if filled(c) {
                            // The stroke straddles the radius, so half of it widens the disc.
                            let r = (r + mm(stroke_of(c).max(0.0)) / 2) as f64;
                            let outline = (0..48).map(|i| {
                                let a = f64::from(i) * std::f64::consts::TAU / 48.0;
                                fp(c0) + pt((r * a.cos()).round() as i64, (r * a.sin()).round() as i64)
                            }).collect();
                            items.push(ids.item(Kind::Region { layer, polygon: Polygon { outline, holes: vec![] }, kind: RegionKind::Copper }));
                        } else {
                            items.push(ids.item(Kind::Arc { layer, arc: Arc { centre: fp(c0), radius: r, start: 0.0, sweep: 360.0 }, width: w }));
                        }
                    }
                    "fp_arc" => match c.find("mid").and_then(|_| arc3((p2(c, "start").0, -p2(c, "start").1), (p2(c, "mid").0, -p2(c, "mid").1), (p2(c, "end").0, -p2(c, "end").1))) {
                        Some(arc) => items.push(ids.item(Kind::Arc { layer, arc, width: w })),
                        None => ignored += 1,
                    },
                    "fp_poly" => {
                        let pts: Vec<Point> = xy_list(c).into_iter().map(fp).collect();
                        if filled(c) && pts.len() >= 3 {
                            items.push(ids.item(Kind::Region { layer, polygon: Polygon { outline: pts, holes: vec![] }, kind: RegionKind::Copper }));
                        } else {
                            track_loop(&mut ids, &mut items, layer, &pts, w);
                        }
                    }
                    _ => {
                        // fp_curve: a cubic Bezier, flattened.
                        let p = xy_list(c);
                        if p.len() == 4 {
                            let at = |t: f64| {
                                let u = 1.0 - t;
                                let k = [u.powi(3), 3.0 * u * u * t, 3.0 * u * t * t, t.powi(3)];
                                (k.iter().zip(&p).map(|(k, q)| k * q.0).sum::<f64>(), k.iter().zip(&p).map(|(k, q)| k * q.1).sum::<f64>())
                            };
                            for i in 0..8 {
                                items.push(ids.item(Kind::Track { layer, a: fp(at(i as f64 / 8.0)), b: fp(at((i + 1) as f64 / 8.0)), width: w }));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if ignored > 0 {
        warnings.push(format!("{ignored} graphics on layers other than silk, courtyard and fab were dropped"));
    }
    if texts > 0 {
        warnings.push(format!("{texts} footprint text items were dropped"));
    }
    let mut footprint = Footprint { name, description: child_text(&root, "descr").unwrap_or("").to_string(), items, bodies: vec![] };
    coppercraft_parts::tidy::finish_footprint(&mut footprint);
    let model3d = place_models(&mut footprint, models);
    Ok(ParsedFootprint { footprint, model3d, warnings })
}

/// One pad. `footprint` holds the footprint's own margins, which the pad's own replace.
fn pad(c: &Node, footprint: pcb::Expansion, ids: &mut Ids, items: &mut Vec<Item>, warnings: &mut Vec<String>) {
    let (kind, shape_name) = (c.arg(1).unwrap_or("smd"), c.arg(2).unwrap_or("rect"));
    let at = c.find("at").map_or((0.0, 0.0, 0.0), |a| (num(a, 0), num(a, 1), num(a, 2)));
    let size = p2(c, "size");
    let layers: Vec<&str> = c.find("layers").map(|l| match l {
        Node::List(v) => v.iter().skip(1).filter_map(Node::text).collect(),
        _ => vec![],
    }).unwrap_or_default();
    // `F.Cu`, `*.Cu` and `F&B.Cu` all name the front; a pad with no layer list is an ordinary front pad.
    let on = |side: &str, kind: &str| layers.iter().any(|l| l.strip_suffix(kind).is_some_and(|p| p.strip_suffix('.').is_some_and(|p| p == side || p == "*" || p == "F&B")));
    let (front, back, mask, paste) = if layers.is_empty() { (true, false, true, true) } else { (on("F", "Cu"), on("B", "Cu"), on("F", "Mask") || on("B", "Mask"), on("F", "Paste") || on("B", "Paste")) };
    let who = match c.arg(0).unwrap_or("") {
        "" => "an unnumbered pad".to_string(),
        n => format!("pad {n}"),
    };
    let through = matches!(kind, "thru_hole" | "np_thru_hole");
    // Our slots run along the pad's X: a KiCad slot along Y turns the pad (but not a custom pad's
    // own shapes) a quarter turn.
    let turned = c.find("drill").is_some_and(|d| d.arg(0) == Some("oval") && num(d, 2) > num(d, 1));
    let hole = c.find("drill").map(|d| {
        let (a, b) = if d.arg(0) == Some("oval") { (num(d, 1), num(d, 2)) } else { (num(d, 0), num(d, 0)) };
        let (dia, long) = (a.min(b), a.max(b));
        Hole { diameter: mm(dia), slot: (long > dia).then(|| mm(long)), plated: kind != "np_thru_hole" }
    });
    let layer = if through || hole.is_some() {
        Layer::MultiLayer
    } else if !front && back {
        // A footprint layer counts copper from the top, so there is none that is the bottom of
        // every board it may be placed on.
        warnings.push(format!("{who} is only on the back copper and was left out; add it in the footprint editor on your board's bottom layer"));
        return;
    } else {
        Layer::Copper(0)
    };
    let anchor = if shape_name == "custom" { child_text(c.find("options").unwrap_or(c), "anchor").unwrap_or("circle") } else { shape_name };
    let shape = match anchor {
        "circle" | "oval" => PadShape::Round,
        "roundrect" => PadShape::RoundRect((child_text(c, "roundrect_rratio").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.25) * 200.0).round().clamp(0.0, 100.0) as u8),
        "trapezoid" => {
            warnings.push(format!("pad {} is a trapezoid; imported as a rectangle", c.arg(0).unwrap_or("")));
            PadShape::Rect
        }
        _ => if c.find("chamfer").is_some() { PadShape::Octagon } else { PadShape::Rect },
    };
    let mut size = pt(mm(size.0), mm(size.1));
    if (size.x <= 0 || size.y <= 0)
        && let Some(h) = &hole
    {
        size = pt(h.diameter, h.diameter);
    }
    if turned {
        size = pt(size.y, size.x);
    }
    let angle = norm(at.2 + if turned { 90.0 } else { 0.0 });
    let margin = |n: &str| child_text(c, n).and_then(|s| s.parse::<f64>().ok()).map(mm);
    let mut expansion = pcb::Expansion { mask: margin("solder_mask_margin").or(footprint.mask), paste: margin("solder_paste_margin").or(footprint.paste), tented: Default::default() };
    if child_text(c, "solder_paste_margin_ratio").and_then(|s| s.parse::<f64>().ok()).is_some_and(|r| r != 0.0) {
        warnings.push(format!("pad {} has a paste margin as a ratio, which was dropped; set its paste expansion in the footprint editor", c.arg(0).unwrap_or("")));
    }
    if c.find("drill").and_then(|d| d.find("offset")).is_some() {
        warnings.push(format!("pad {} has an offset drill; the hole was centred", c.arg(0).unwrap_or("")));
    }
    let origin = fp((at.0, at.1));
    // Shrinking a pad to nothing is how an opening is left off.
    let none = Some(-(size.x.min(size.y) + 1) / 2);
    // Where the pad's custom shapes go.
    let front_only = layer != Layer::MultiLayer || front && !back && !layers.is_empty();
    let mut on_layers = vec![if front_only { Layer::Copper(0) } else { Layer::MultiLayer }];
    if layer != Layer::MultiLayer && !front {
        // No copper: a mask or paste opening of its own.
        on_layers.clear();
        for (side, kind, l, grow) in [("F", "Paste", Layer::TopPaste, expansion.paste), ("F", "Mask", Layer::TopSolder, expansion.mask), ("B", "Paste", Layer::BottomPaste, expansion.paste), ("B", "Mask", Layer::BottomSolder, expansion.mask)] {
            let outline = outline(shape, size, origin, angle, grow.unwrap_or(0));
            if on(side, kind) && outline.len() >= 3 {
                items.push(ids.item(Kind::Region { layer: l, polygon: Polygon { outline, holes: vec![] }, kind: RegionKind::Copper }));
                on_layers.push(l);
            }
        }
        if on_layers.is_empty() {
            warnings.push(format!("{who} has no copper, mask or paste layer and was left out"));
            return;
        }
    } else {
        if !mask {
            expansion.mask = none;
        } else if layer == Layer::MultiLayer && !layers.is_empty() && on("F", "Mask") != on("B", "Mask") {
            warnings.push(format!("{who} has a mask opening on one side only; it was opened on both sides"));
        }
        if layer != Layer::MultiLayer && !paste {
            expansion.paste = none;
        }
        items.push(ids.item(Kind::Pad(Pad { name: c.arg(0).unwrap_or("").into(), at: origin, angle, layer, shape, size, bottom: None, mid: None, expansion, hole, net: None })));
    }
    // A custom pad is its anchor plus drawn shapes, which come in the pad's own frame.
    if let Some(prims) = c.find("primitives") {
        let local = |p: (f64, f64)| origin + pt(mm(p.0), mm(-p.1)).rotated(norm(at.2));
        if on_layers == [Layer::MultiLayer] && !layers.is_empty() && !layers.contains(&"*.Cu") {
            warnings.push(format!("custom {who} is not on all copper layers in KiCad; its added shapes were put on every copper layer"));
        }
        let mut shapes = 0;
        let mut dropped: Vec<&str> = vec![];
        let Node::List(v) = prims else { return };
        for g in v {
            let w = width_of(g);
            match g.head() {
                Some("gr_poly") => {
                    let pts: Vec<Point> = xy_list(g).into_iter().map(local).collect();
                    // A polygon with no fill written is solid, as older files are.
                    let solid = filled(g) || g.find("fill").is_none();
                    if pts.len() >= 3 && solid {
                        for &layer in &on_layers {
                            items.push(ids.item(Kind::Region { layer, polygon: Polygon { outline: pts.clone(), holes: vec![] }, kind: RegionKind::Copper }));
                        }
                        shapes += 1;
                    } else if pts.len() >= 2 {
                        for &layer in &on_layers {
                            track_loop(ids, items, layer, &pts, w);
                        }
                        shapes += 1;
                    }
                }
                Some("gr_line") => {
                    for &layer in &on_layers {
                        items.push(ids.item(Kind::Track { layer, a: local(p2(g, "start")), b: local(p2(g, "end")), width: w }));
                    }
                    shapes += 1;
                }
                Some("gr_rect") => {
                    let (a, b) = (p2(g, "start"), p2(g, "end"));
                    let pts = [a, (b.0, a.1), b, (a.0, b.1)].map(local).to_vec();
                    // With no fill written, a shape with no line width is solid.
                    if filled(g) || g.find("fill").is_none() && stroke_of(g) <= 0.0 {
                        for &layer in &on_layers {
                            items.push(ids.item(Kind::Region { layer, polygon: Polygon { outline: pts.clone(), holes: vec![] }, kind: RegionKind::Copper }));
                        }
                    } else {
                        for &layer in &on_layers {
                            track_loop(ids, items, layer, &pts, w);
                        }
                    }
                    shapes += 1;
                }
                Some("gr_circle") => {
                    let (c0, e) = (p2(g, "center"), p2(g, "end"));
                    let r = ((e.0 - c0.0).powi(2) + (e.1 - c0.1).powi(2)).sqrt();
                    if filled(g) || g.find("fill").is_none() && stroke_of(g) <= 0.0 {
                        let pts: Vec<Point> = (0..24).map(|i| {
                            let a = i as f64 * std::f64::consts::TAU / 24.0;
                            local((c0.0 + r * a.cos(), c0.1 + r * a.sin()))
                        }).collect();
                        for &layer in &on_layers {
                            items.push(ids.item(Kind::Region { layer, polygon: Polygon { outline: pts.clone(), holes: vec![] }, kind: RegionKind::Copper }));
                        }
                    } else {
                        let arc = Arc { centre: local(c0), radius: mm(r), start: 0.0, sweep: 360.0 };
                        for &layer in &on_layers {
                            items.push(ids.item(Kind::Arc { layer, arc, width: w }));
                        }
                    }
                    shapes += 1;
                }
                other => dropped.extend(other),
            }
        }
        if !dropped.is_empty() {
            warnings.push(format!("custom {who}: {} shapes were dropped ({}); draw them in the footprint editor", dropped.len(), dropped.join(", ")));
        }
        if shapes == 0 {
            warnings.push(format!("custom {who} kept only its anchor shape"));
        } else if front && (mask || paste) {
            warnings.push(format!("custom {who}: the mask and paste openings cover only its anchor, not the added copper; add openings in the footprint editor"));
        }
    }
}

/// A pad's outline grown by `grow`, empty when nothing is left: each corner is an arc of the
/// shape's corner radius (none for a rectangle, one straight cut for an octagon).
pub(crate) fn outline(shape: PadShape, size: Point, at: Point, angle: f64, grow: i64) -> Vec<Point> {
    let (w, h) = (size.x + 2 * grow, size.y + 2 * grow);
    if w <= 0 || h <= 0 {
        return vec![];
    }
    let short = w.min(h) as f64;
    let (r, steps) = match shape {
        PadShape::Rect => (0.0, 0),
        PadShape::Round => (short / 2.0, 6),
        PadShape::RoundRect(pct) => (short * f64::from(pct) / 200.0, 6),
        PadShape::Octagon => (short * 0.29, 1),
    };
    let mut pts: Vec<Point> = vec![];
    for (quarter, (sx, sy)) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)].into_iter().enumerate() {
        let (cx, cy) = (sx * (w as f64 / 2.0 - r), sy * (h as f64 / 2.0 - r));
        for k in 0..=steps {
            let a = (quarter as f64 + f64::from(k) / f64::from(steps.max(1))) * std::f64::consts::FRAC_PI_2;
            let p = if steps == 0 { pt(cx.round() as i64, cy.round() as i64) } else { pt((cx + r * a.cos()).round() as i64, (cy + r * a.sin()).round() as i64) };
            let p = at + p.rotated(angle);
            if pts.last() != Some(&p) && pts.first() != Some(&p) {
                pts.push(p);
            }
        }
    }
    pts
}

// ------------------------------------------------------------------ import

fn find_footprint(dirs: &[PathBuf], reference: &str) -> Option<PathBuf> {
    let (lib, name) = reference.split_once(':').map_or((None, reference), |(l, n)| (Some(l), n));
    let file = format!("{name}.kicad_mod");
    let stem = |d: &PathBuf| d.file_stem().and_then(|s| s.to_str()).map(str::to_string);
    let direct = |d: &PathBuf| {
        if d.is_file() { (d.file_name().and_then(|f| f.to_str()) == Some(file.as_str())).then(|| d.clone()) } else { Some(d.join(&file)).filter(|p| p.exists()) }
    };
    dirs.iter().filter(|d| lib.is_none_or(|l| stem(d).as_deref() == Some(l))).find_map(direct).or_else(|| dirs.iter().find_map(direct))
}

/// Import a symbol library. `footprints` are `.pretty` folders (or single `.kicad_mod` files).
pub fn import(symbols: &Path, footprints: &[PathBuf], opts: &Options) -> Result<Report, String> {
    let lib = symbols.file_stem().and_then(|s| s.to_str()).unwrap_or("library").to_string();
    let text = read_text(symbols)?;
    let mut report = Report::default();
    let (all, skipped) = parse_symbols(&text, &lib).map_err(|e| format!("{}: {e}", symbols.display()))?;
    report.skipped = skipped.into_iter().filter(|(n, _)| opts.only.is_empty() || opts.only.contains(n)).collect();
    let mut cache: HashMap<PathBuf, Result<ParsedFootprint, String>> = HashMap::new();
    let mut too_large: Option<String> = None;
    for (mut imp, fp_ref) in all {
        let name = imp.part.source.rsplit(':').next().unwrap_or("").to_string();
        if !opts.only.is_empty() && !opts.only.contains(&name) {
            continue;
        }
        let reference = if !fp_ref.is_empty() { fp_ref } else { opts.footprint.clone().unwrap_or_default() };
        if reference.is_empty() {
            report.skipped.push((name, "names no footprint; pass `footprint` (for example \"R_0603_1608Metric\")".into()));
            continue;
        }
        let Some(path) = find_footprint(footprints, &reference) else {
            report.skipped.push((name, format!("footprint `{reference}` was not found in the footprint folders given")));
            continue;
        };
        if !cache.contains_key(&path) && let Some(e) = crate::util::size_refusal(&path) {
            too_large.get_or_insert(e.clone());
            cache.insert(path.clone(), Err(e));
        }
        let parsed = cache.entry(path.clone()).or_insert_with(|| read_footprint(&path));
        match parsed {
            Ok(p) => {
                imp.part.footprint = p.footprint.clone();
                imp.part.model3d = p.model3d.clone();
                imp.warnings.extend(p.warnings.iter().cloned());
                if let Err(e) = check_pairing(&imp.part) {
                    // A pad left out is why its pin has none.
                    let why: Vec<&str> = p.warnings.iter().filter(|w| w.contains("left out")).map(String::as_str).collect();
                    report.skipped.push((name, if why.is_empty() { e } else { format!("{e} ({})", why.join("; ")) }));
                    continue;
                }
                report.parts.push(imp);
            }
            Err(e) => report.skipped.push((name, e.clone())),
        }
    }
    if report.parts.is_empty() && let Some(e) = too_large {
        return Err(e);
    }
    Ok(report)
}

/// One symbol of a `.kicad_sym` file bound to one `.kicad_mod` file, whatever footprint the symbol names.
pub fn pair(symbols: &Path, name: &str, footprint: &Path) -> Result<Imported, String> {
    let lib = symbols.file_stem().and_then(|s| s.to_str()).unwrap_or("library").to_string();
    let (all, _) = parse_symbols(&read_text(symbols)?, &lib).map_err(|e| format!("{}: {e}", symbols.display()))?;
    let have: Vec<String> = all.iter().map(|(i, _)| i.part.source.rsplit(':').next().unwrap_or("").to_string()).collect();
    let (mut imp, _) = all.into_iter().find(|(i, _)| i.part.source.rsplit(':').next() == Some(name)).ok_or_else(|| format!("no symbol `{name}` in {} (it has {} symbols, such as {})", symbols.display(), have.len(), have.iter().take(5).cloned().collect::<Vec<_>>().join(", ")))?;
    let p = read_footprint(footprint)?;
    imp.part.footprint = p.footprint;
    imp.part.model3d = p.model3d;
    imp.warnings.extend(p.warnings);
    check_pairing(&imp.part)?;
    Ok(imp)
}

/// Every symbol pin number must be a pad, as library.create_part insists.
pub fn check_pairing(p: &Part) -> Result<(), String> {
    let missing = p.footprint.pins_without_pad(std::iter::once(&p.symbol).chain(p.units.iter()).flat_map(|s| s.pins.iter()).map(|q| q.number.as_str()));
    if missing.is_empty() { Ok(()) } else { Err(format!("pins {} have no pad on footprint {}", missing.join(", "), p.footprint.name)) }
}

#[cfg(test)]
mod tests;
