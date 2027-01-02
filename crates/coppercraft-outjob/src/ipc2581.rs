//! IPC-2581 revision C: one XML file with the stackup, every layer's copper, mask, paste and
//! legend, the drills, the board profile, the packages and components, the netlist and the bill
//! of materials. Geometry comes from the same flattening the Gerber writer uses, so the two
//! agree. Units are millimetres.

use coppercraft_geom::{Arc, Coord, Point, Polygon, Rect, to_mm};
use coppercraft_gerber::{Ap, Attr, Prim};
use coppercraft_model::pcb::{Board, Component, Edge, Kind, Layer, PadShape, Ply, RegionKind, StackKind};
use coppercraft_model::{Project, param};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Millimetres with up to six decimals.
fn mm(nm: Coord) -> String {
    let s = format!("{:.6}", to_mm(nm));
    let t = s.trim_end_matches('0');
    let t = if t.ends_with('.') { format!("{t}0") } else { t.to_string() };
    if t == "-0.0" { "0.0".into() } else { t }
}

/// An angle in [0, 360) with two decimals at most, as the schema's angle types allow.
fn deg(a: f64) -> String {
    let a = (a.rem_euclid(360.0) * 100.0).round() / 100.0;
    let a = if a >= 360.0 { 0.0 } else { a };
    format!("{a}")
}

use crate::outputs::xml_escape as esc;

/// A name the schema accepts as a reference (non-empty, at most one colon), escaped for XML.
fn qname(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() { "_".into() } else { esc(&s.replace(':', "_")) }
}

fn xy(p: Point) -> String {
    format!("x=\"{}\" y=\"{}\"", mm(p.x), mm(p.y))
}

fn line_desc(w: Coord) -> String {
    format!("<LineDesc lineEnd=\"ROUND\" lineWidth=\"{}\"/>", mm(w))
}

/// A closed polygon: the outline back to its first point.
fn polygon(tag: &str, pts: &[Point], off: Point) -> String {
    let mut s = format!("<{tag}>");
    if let Some(first) = pts.first() {
        let _ = write!(s, "<PolyBegin {}/>", xy(*first - off));
        for p in pts[1..].iter().chain(std::iter::once(first)) {
            let _ = write!(s, "<PolyStepSegment {}/>", xy(*p - off));
        }
    }
    let _ = write!(s, "</{tag}>");
    s
}

fn contour(g: &Polygon, off: Point) -> String {
    let mut s = format!("<Contour>{}", polygon("Polygon", &g.outline, off));
    for h in g.holes.iter().filter(|h| h.len() >= 2) {
        s.push_str(&polygon("Cutout", h, off));
    }
    s.push_str("</Contour>");
    s
}

/// The standard primitive of an aperture.
fn ap_shape(ap: Ap) -> String {
    match ap {
        Ap::C(d) => format!("<Circle diameter=\"{}\"/>", mm(d)),
        Ap::R(w, h) => format!("<RectCenter width=\"{}\" height=\"{}\"/>", mm(w), mm(h)),
        Ap::O(w, h) => format!("<Oval width=\"{}\" height=\"{}\"/>", mm(w), mm(h)),
        Ap::RoundRect(w, h, r) => format!("<RectRound width=\"{}\" height=\"{}\" radius=\"{}\" upperRight=\"true\" upperLeft=\"true\" lowerLeft=\"true\" lowerRight=\"true\"/>", mm(w), mm(h), mm(r)),
    }
}

/// The shape of a pad in its own frame (unrotated).
fn pad_shape(shape: PadShape, size: Point) -> String {
    let (w, h) = (size.x.max(1), size.y.max(1));
    match shape {
        PadShape::Round if w == h => ap_shape(Ap::C(w)),
        PadShape::Round => ap_shape(Ap::O(w, h)),
        PadShape::Rect => ap_shape(Ap::R(w, h)),
        PadShape::Octagon => format!("<RectCham width=\"{}\" height=\"{}\" chamfer=\"{}\" upperRight=\"true\" upperLeft=\"true\" lowerLeft=\"true\" lowerRight=\"true\"/>", mm(w), mm(h), mm(w.min(h) / 4)),
        PadShape::RoundRect(pct) => {
            let r = (w.min(h) as f64 / 2.0 * pct as f64 / 100.0).round() as Coord;
            if r <= 0 { ap_shape(Ap::R(w, h)) } else { ap_shape(Ap::RoundRect(w, h, r)) }
        }
    }
}

fn arc_el(a: &Arc, w: Coord, off: Point) -> String {
    if a.is_dot() {
        return line_el(a.start_point(), a.start_point(), w, off);
    }
    let (s, e, c) = (a.start_point() - off, a.end_point() - off, a.centre - off);
    format!(
        "<Arc startX=\"{}\" startY=\"{}\" endX=\"{}\" endY=\"{}\" centerX=\"{}\" centerY=\"{}\" clockwise=\"{}\">{}</Arc>",
        mm(s.x),
        mm(s.y),
        mm(e.x),
        mm(e.y),
        mm(c.x),
        mm(c.y),
        a.sweep < 0.0,
        line_desc(w)
    )
}

fn line_el(a: Point, b: Point, w: Coord, off: Point) -> String {
    let (a, b) = (a - off, b - off);
    format!("<Line startX=\"{}\" startY=\"{}\" endX=\"{}\" endY=\"{}\">{}</Line>", mm(a.x), mm(a.y), mm(b.x), mm(b.y), line_desc(w))
}

/// Where a primitive sits, for a pad's `Location`.
fn anchor(p: &Prim) -> Point {
    match p {
        Prim::Flash(at, _) => *at,
        Prim::Draw(a, b, _) => Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 },
        Prim::Arc(a, _) => a.centre,
        Prim::Region(g) => {
            let r = g.bbox();
            Point { x: (r.min.x + r.max.x) / 2, y: (r.min.y + r.max.y) / 2 }
        }
    }
}

/// The feature of a primitive relative to `off`.
fn feature(p: &Prim, off: Point) -> String {
    match p {
        Prim::Flash(_, ap) => ap_shape(*ap),
        Prim::Draw(a, b, w) => format!("<UserSpecial>{}</UserSpecial>", line_el(*a, *b, *w, off)),
        Prim::Arc(a, w) => format!("<UserSpecial>{}</UserSpecial>", arc_el(a, *w, off)),
        Prim::Region(g) => contour(g, off),
    }
}

/// `Features` elements for a run of primitives: strokes share one `UserSpecial`, flashes and
/// regions get one each.
fn features(prims: &[&Prim]) -> String {
    let mut s = String::new();
    let mut strokes = String::new();
    for p in prims {
        match p {
            Prim::Draw(a, b, w) => strokes.push_str(&line_el(*a, *b, *w, Point::ZERO)),
            Prim::Arc(a, w) => strokes.push_str(&arc_el(a, *w, Point::ZERO)),
            Prim::Flash(at, ap) => {
                let _ = write!(s, "<Features><Location {}/>{}</Features>", xy(*at), ap_shape(*ap));
            }
            Prim::Region(g) => {
                let _ = write!(s, "<Features>{}</Features>", contour(g, Point::ZERO));
            }
        }
    }
    if !strokes.is_empty() {
        let _ = write!(s, "<Features><UserSpecial>{strokes}</UserSpecial></Features>");
    }
    s
}

/// A component pad on a copper layer, with the pin it belongs to.
fn pad_el(p: &Prim, pin: &(String, String)) -> String {
    let at = anchor(p);
    format!("<Pad><Location {}/>{}<PinRef componentRef=\"{}\" pin=\"{}\"/></Pad>", xy(at), feature(p, at), qname(&pin.0), esc(&pin.1))
}

type PrimAttr = (Prim, Attr);

/// Names that are unique: a repeat gets `_2`, `_3`...
#[derive(Default)]
struct Names(BTreeMap<String, usize>);

impl Names {
    fn take(&mut self, base: &str) -> String {
        let base = if base.trim().is_empty() { "Layer".to_string() } else { base.trim().replace(':', "_") };
        let n = self.0.entry(base.clone()).or_insert(0);
        *n += 1;
        if *n == 1 { base } else { format!("{base}_{n}") }
    }
}

struct LayerDef {
    name: String,
    function: &'static str,
    side: &'static str,
    thickness: Coord,
    material: String,
    er: Option<f64>,
}

/// The board's layers from top to bottom: legend, paste, mask, the stack, then mask, paste and
/// legend again. Layers the stack does not list get Altium's names and typical thicknesses.
fn layer_defs(board: &Board) -> (Vec<LayerDef>, Vec<usize>, [usize; 6]) {
    let st = &board.stack.layers;
    let mut names = Names::default();
    let find = |l: Layer, fallback: &str, t: Coord| st.iter().find(|s| s.layer == Some(l)).map_or((fallback.to_string(), t, String::new()), |s| (s.name.clone(), s.thickness, s.material.clone()));
    let mut out = vec![];
    let side = |l: Layer, fallback: &str, function: &'static str, side: &'static str, t: Coord, out: &mut Vec<LayerDef>, names: &mut Names| {
        let (n, t, m) = find(l, fallback, t);
        out.push(LayerDef { name: names.take(&n), function, side, thickness: t, material: m, er: None });
        out.len() - 1
    };
    let ts = side(Layer::TopOverlay, "Top Overlay", "SILKSCREEN", "TOP", 0, &mut out, &mut names);
    let tp = side(Layer::TopPaste, "Top Paste", "SOLDERPASTE", "TOP", 0, &mut out, &mut names);
    let tm = side(Layer::TopSolder, "Top Solder", "SOLDERMASK", "TOP", 10_000, &mut out, &mut names);
    let mut copper = vec![];
    let n_cu = board.stack.copper_count();
    for s in st {
        let (function, side) = match s.kind {
            StackKind::Signal | StackKind::Plane => {
                let i = copper.len();
                copper.push(out.len());
                (if s.kind == StackKind::Plane { "PLANE" } else { "CONDUCTOR" }, if i == 0 { "TOP" } else if i + 1 == n_cu { "BOTTOM" } else { "INTERNAL" })
            }
            StackKind::Dielectric => {
                let ply = Ply::of(&s.material).or(s.ply);
                (if ply == Some(Ply::Prepreg) { "DIELPREG" } else { "DIELCORE" }, "INTERNAL")
            }
            _ => continue,
        };
        out.push(LayerDef { name: names.take(&s.name), function, side, thickness: s.thickness, material: s.material.clone(), er: s.dielectric_constant });
    }
    if copper.is_empty() {
        for (i, n) in ["Top Layer", "Bottom Layer"].into_iter().enumerate() {
            copper.push(out.len());
            out.push(LayerDef { name: names.take(n), function: "CONDUCTOR", side: if i == 0 { "TOP" } else { "BOTTOM" }, thickness: 35_000, material: "Copper".into(), er: None });
        }
    }
    let bm = side(Layer::BottomSolder, "Bottom Solder", "SOLDERMASK", "BOTTOM", 10_000, &mut out, &mut names);
    let bp = side(Layer::BottomPaste, "Bottom Paste", "SOLDERPASTE", "BOTTOM", 0, &mut out, &mut names);
    let bs = side(Layer::BottomOverlay, "Bottom Overlay", "SILKSCREEN", "BOTTOM", 0, &mut out, &mut names);
    (out, copper, [ts, tp, tm, bm, bp, bs])
}

/// A step along an outline: where it ends, and the arc it follows if not straight.
type Step = (Point, Option<Arc>);

/// The outline edges joined end to end into one closed loop of points; arcs are kept as
/// `(end, Some(arc))` steps.
fn chain(edges: &[Edge]) -> Option<(Point, Vec<Step>)> {
    let ends = |e: &Edge| match e {
        Edge::Line { a, b } => (*a, *b),
        Edge::Arc { arc } => (arc.start_point(), arc.end_point()),
    };
    let near = |a: Point, b: Point| (a.x - b.x).abs() <= 1_000 && (a.y - b.y).abs() <= 1_000;
    let mut left: Vec<&Edge> = edges.iter().collect();
    let first = left.remove(0);
    let (start, mut at) = ends(first);
    let mut steps = vec![(at, if let Edge::Arc { arc } = first { Some(*arc) } else { None })];
    while !left.is_empty() {
        let i = left.iter().position(|e| {
            let (a, b) = ends(e);
            near(a, at) || near(b, at)
        })?;
        let e = left.remove(i);
        let (a, b) = ends(e);
        let forward = near(a, at);
        at = if forward { b } else { a };
        let arc = match e {
            Edge::Arc { arc } if forward => Some(*arc),
            Edge::Arc { arc } => Some(Arc { centre: arc.centre, radius: arc.radius, start: arc.start + arc.sweep, sweep: -arc.sweep }),
            Edge::Line { .. } => None,
        };
        steps.push((at, arc));
    }
    near(at, start).then_some((start, steps))
}

fn profile_polygon(tag: &str, start: Point, steps: &[Step]) -> String {
    let mut s = format!("<{tag}><PolyBegin {}/>", xy(start));
    for (p, arc) in steps {
        match arc.filter(|a| !a.is_dot()) {
            Some(a) => {
                let _ = write!(s, "<PolyStepCurve {} centerX=\"{}\" centerY=\"{}\" clockwise=\"{}\"/>", xy(*p), mm(a.centre.x), mm(a.centre.y), a.sweep < 0.0);
            }
            None => {
                let _ = write!(s, "<PolyStepSegment {}/>", xy(*p));
            }
        }
    }
    let _ = write!(s, "</{tag}>");
    s
}

/// A component's pads and drawing in its own frame, for its package.
fn package_key(c: &Component) -> String {
    let mut k = String::new();
    for i in &c.footprint.items {
        if let Kind::Pad(p) = &i.kind {
            let _ = write!(k, "{}|{:?}|{:?}|{}|{:?}|{:?};", p.name, p.at, p.size, p.angle, p.shape, p.hole.as_ref().map(|h| (h.diameter, h.plated)));
        }
    }
    k
}

fn package(name: &str, c: &Component) -> String {
    let pads: Vec<_> = c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p) } else { None }).collect();
    let mut r: Option<Rect> = None;
    let mut grow = |a: Point, b: Point| {
        let q = Rect::new(a, b);
        r = Some(r.map_or(q, |r| r.union(q)));
    };
    for p in &pads {
        let h = Point { x: p.size.x.max(p.size.y) / 2, y: p.size.x.max(p.size.y) / 2 };
        grow(p.at - h, p.at + h);
    }
    for i in &c.footprint.items {
        match &i.kind {
            Kind::Track { a, b, .. } => grow(*a, *b),
            Kind::Arc { arc, .. } => {
                let b = arc.bbox();
                grow(b.min, b.max);
            }
            _ => {}
        }
    }
    let r = r.unwrap_or(Rect::new(Point { x: -500_000, y: -500_000 }, Point { x: 500_000, y: 500_000 }));
    let corners = [r.min, Point { x: r.max.x, y: r.min.y }, r.max, Point { x: r.min.x, y: r.max.y }];
    let mut s = format!("<Package name=\"{}\" type=\"OTHER\"", qname(name));
    if let Some(p) = pads.first() {
        let _ = write!(s, " pinOne=\"{}\"", esc(&p.name));
    }
    let _ = write!(s, " pinOneOrientation=\"OTHER\"><Outline>{}{}</Outline>", polygon("Polygon", &corners, Point::ZERO), line_desc(50_000));
    for p in pads {
        let th = p.hole.is_some();
        let _ = write!(s, "<Pin number=\"{}\" type=\"{}\" mountType=\"{}\">", qname(&p.name), if th { "THRU" } else { "SURFACE" }, if th { "THROUGH_HOLE_PIN" } else { "SURFACE_MOUNT_PAD" });
        if p.angle.rem_euclid(360.0) > 0.005 {
            let _ = write!(s, "<Xform rotation=\"{}\"/>", deg(p.angle));
        }
        let _ = write!(s, "<Location {}/>{}</Pin>", xy(p.at), pad_shape(p.shape, p.size));
    }
    s.push_str("</Package>");
    s
}

/// One line of the bill of materials: the components it covers and what they are.
struct BomLine {
    oem: String,
    refs: Vec<(usize, bool, bool)>,
    pins: usize,
    category: &'static str,
    chars: Vec<(String, String)>,
    mpn: String,
    maker: String,
}

/// The net and whether it is a via, at each pad's and via's centre, so drills take their object's net.
fn drill_nets(board: &Board) -> BTreeMap<(Coord, Coord), (Option<String>, bool)> {
    let mut out = BTreeMap::new();
    let mut add = |out: &mut BTreeMap<(Coord, Coord), (Option<String>, bool)>, at: Point, id: Option<coppercraft_model::pcb::NetId>, via: bool| {
        let net = id.and_then(|n| board.net_name(n)).map(str::to_string);
        out.entry((at.x, at.y)).or_insert((net, via));
    };
    for it in &board.items {
        match &it.kind {
            Kind::Via(v) => add(&mut out, v.at, it.net, true),
            Kind::Pad(p) => add(&mut out, p.at, p.net.or(it.net), false),
            _ => {}
        }
    }
    for comp in &board.components {
        let pl = comp.placement.xf();
        for it in &comp.footprint.items {
            match &it.kind {
                Kind::Via(v) => add(&mut out, pl.apply(v.at), it.net, true),
                Kind::Pad(p) => add(&mut out, pl.apply(p.at), p.net.or(it.net), false),
                _ => {}
            }
        }
    }
    out
}

/// Write the IPC-2581C document for board `bi`. `variant` decides which parts are populated;
/// `when` is the creation time (`YYYY-MM-DDTHH:MM:SS`).
pub fn write(project: &Project, bi: usize, variant: Option<&str>, when: &str, warnings: &mut Vec<String>) -> Result<String, String> {
    write_with(project, bi, variant, when, &coppercraft_gerber::Options::default(), warnings)
}

/// [`write`], with the mask and paste openings of `opts`.
pub fn write_with(project: &Project, bi: usize, variant: Option<&str>, when: &str, opts: &coppercraft_gerber::Options, warnings: &mut Vec<String>) -> Result<String, String> {
    let board = project.boards.get(bi).map(|x| &**x).ok_or_else(|| format!("no board {bi} in the project (it has {})", project.boards.len()))?;
    if board.outline.is_empty() {
        return Err("the board has no outline (Design > Board Shape first)".into());
    }
    coppercraft_gerber::check_vias(board)?;
    for w in coppercraft_gerber::fab_warnings(board) {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    }
    let rows = crate::Rows::build(project, Some(board), variant).map_err(|e| e.to_string())?;
    rows.say(true, warnings);
    let step = qname(if board.name.trim().is_empty() { &project.name } else { &board.name });
    let (layers, copper, [ts, tp, tm, bm, bp, bs]) = layer_defs(board);
    let top = layers[copper[0]].name.clone();
    let bottom = layers[*copper.last().unwrap_or(&copper[0])].name.clone();
    let c = coppercraft_gerber::collect(board, opts);

    // Packages, one per distinct footprint, then the components placed from them.
    let mut pkg_of: Vec<String> = vec![];
    let mut by_key: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut pkg_names = Names::default();
    let mut pkg_xml = vec![];
    for comp in &board.components {
        let key = (comp.footprint.name.clone(), package_key(comp));
        let name = match by_key.get(&key) {
            Some(n) => n.clone(),
            None => {
                let n = pkg_names.take(&comp.footprint.name.replace(':', "_"));
                pkg_xml.push(package(&n, comp));
                by_key.insert(key, n.clone());
                n
            }
        };
        pkg_of.push(name);
    }
    // Bill of materials, grouped by value, MPN and footprint.
    let mut lines: Vec<BomLine> = vec![];
    let mut index: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    let mut part_of: Vec<String> = vec![String::new(); board.components.len()];
    let mut listed: Vec<bool> = vec![true; board.components.len()];
    for (comp, row) in board.components.iter().zip(rows.by_index()) {
        let Some(ci) = row.index else { continue };
        let get = |n: &str| param(&row.params, n).unwrap_or("").trim().to_string();
        let (value, mpn) = (get("Value"), get("MPN"));
        let key = (value.clone(), mpn.clone(), comp.footprint.name.clone());
        let pads = comp.footprint.items.iter().filter(|i| matches!(i.kind, Kind::Pad(_))).count();
        let wired = comp.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.net.or(i.net).is_some()));
        let i = *index.entry(key).or_insert_with(|| {
            let oem = if mpn.is_empty() { format!("{}_{}", comp.footprint.name, value) } else { mpn.clone() };
            let mut chars = vec![];
            for n in ["Value", "Description", "Manufacturer", "MPN"] {
                let v = get(n);
                if !v.is_empty() {
                    chars.push((n.to_string(), v));
                }
            }
            lines.push(BomLine { oem, refs: vec![], pins: pads, category: if wired { "ELECTRICAL" } else { "MECHANICAL" }, chars, mpn: mpn.clone(), maker: get("Manufacturer") });
            lines.len() - 1
        });
        lines[i].refs.push((ci, row.fitted, comp.bottom()));
        part_of[ci] = lines[i].oem.clone();
        listed[ci] = row.in_bom;
    }
    // OEM numbers must differ between lines: a repeat (same MPN, different footprint) gets a suffix.
    let mut seen = Names::default();
    for l in &mut lines {
        let o = seen.take(&l.oem);
        if o != l.oem {
            for (ci, _, _) in &l.refs {
                part_of[*ci] = o.clone();
            }
            l.oem = o;
        }
    }
    // A part whose Type keeps it out of the BOM stays on the board, with its part name.
    for l in &mut lines {
        l.refs.retain(|(ci, _, _)| listed.get(*ci).copied().unwrap_or(true));
    }
    lines.retain(|l| !l.refs.is_empty());
    let makers: Vec<String> = {
        let mut m: Vec<String> = lines.iter().filter(|l| !l.mpn.is_empty()).map(|l| if l.maker.is_empty() { "Unknown".into() } else { qname(&l.maker) }).collect();
        m.sort();
        m.dedup();
        m
    };

    let mut x = String::new();
    let o = &mut x;
    o.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    o.push_str("<IPC-2581 xmlns=\"http://webstds.ipc.org/2581\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" revision=\"C\">\n");
    // Content: what this file is and what it holds.
    let _ = writeln!(o, "<Content roleRef=\"Owner\"><FunctionMode mode=\"ASSEMBLY\"/><StepRef name=\"{step}\"/>");
    for l in &layers {
        let _ = writeln!(o, "<LayerRef name=\"{}\"/>", esc(&l.name));
    }
    let bom_name = format!("{step}_BOM");
    if !lines.is_empty() {
        let _ = writeln!(o, "<BomRef name=\"{bom_name}\"/><AvlRef name=\"{step}_AVL\"/>");
    }
    o.push_str("</Content>\n");
    // Who sent it.
    o.push_str("<LogisticHeader><Role id=\"Owner\" roleFunction=\"SENDER\"/><Enterprise id=\"Designer\" code=\"NONE\"/>");
    for m in &makers {
        let _ = write!(o, "<Enterprise id=\"{m}\" name=\"{m}\" code=\"NONE\"/>");
    }
    o.push_str("<Person name=\"Designer\" enterpriseRef=\"Designer\" roleRef=\"Owner\"/></LogisticHeader>\n");
    let rev = param(&project.params, "Revision").filter(|r| !r.trim().is_empty()).unwrap_or("1");
    let _ = writeln!(
        o,
        "<HistoryRecord number=\"1\" origination=\"{when}\" software=\"CopperCraft\" lastChange=\"{when}\"><FileRevision fileRevisionId=\"{}\" comment=\"{}\"><SoftwarePackage name=\"CopperCraft\" vendor=\"CopperCraft\" revision=\"{}\"><Certification certificationStatus=\"SELFTEST\"/></SoftwarePackage></FileRevision></HistoryRecord>",
        esc(rev),
        esc(&project.name),
        env!("CARGO_PKG_VERSION")
    );
    // Bill of materials.
    if !lines.is_empty() {
        let _ = writeln!(o, "<Bom name=\"{bom_name}\"><BomHeader assembly=\"{step}\" revision=\"{}\"><StepRef name=\"{step}\"/></BomHeader>", esc(rev));
        for l in &lines {
            let _ = write!(o, "<BomItem OEMDesignNumberRef=\"{}\" quantity=\"{}\" pinCount=\"{}\" category=\"{}\">", esc(&l.oem), l.refs.len(), l.pins, l.category);
            for (ci, fit, bot) in &l.refs {
                let pkg = qname(&pkg_of[*ci]);
                let _ = write!(o, "<RefDes name=\"{}\" packageRef=\"{pkg}\" populate=\"{fit}\" layerRef=\"{}\"/>", qname(&board.components[*ci].designator), esc(if *bot { &bottom } else { &top }));
            }
            let _ = write!(o, "<Characteristics category=\"{}\">", l.category);
            for (n, v) in &l.chars {
                let _ = write!(o, "<Textual definitionSource=\"CopperCraft\" textualCharacteristicName=\"{}\" textualCharacteristicValue=\"{}\"/>", esc(n), esc(v));
            }
            o.push_str("</Characteristics></BomItem>\n");
        }
        o.push_str("</Bom>\n");
    }

    // The design: layers, stackup and the board step.
    o.push_str("<Ecad name=\"Design\"><CadHeader units=\"MILLIMETER\">\n");
    for l in &layers {
        let _ = write!(o, "<Spec name=\"{}_SPEC\"><General type=\"MATERIAL\"><Property text=\"{}\"/></General>", esc(&l.name), esc(if l.material.is_empty() { l.function } else { &l.material }));
        if matches!(l.function, "CONDUCTOR" | "PLANE") {
            o.push_str("<Conductor type=\"CONDUCTIVITY\"><Property unit=\"SIEMENS/M\" value=\"5.959E7\"/></Conductor>");
        }
        if let Some(er) = l.er {
            let _ = write!(o, "<Dielectric type=\"DIELECTRIC_CONSTANT\"><Property value=\"{er}\"/></Dielectric>");
        }
        o.push_str("</Spec>\n");
    }
    o.push_str("</CadHeader><CadData>\n");
    for l in &layers {
        let _ = writeln!(o, "<Layer name=\"{}\" layerFunction=\"{}\" side=\"{}\" polarity=\"POSITIVE\"/>", esc(&l.name), l.function, l.side);
    }
    let (drill, rout) = ("Drill", "Rout");
    let _ = writeln!(o, "<Layer name=\"{drill}\" layerFunction=\"DRILL\" side=\"ALL\" polarity=\"POSITIVE\"><Span fromLayer=\"{}\" toLayer=\"{}\"/></Layer>", esc(&top), esc(&bottom));
    let _ = writeln!(o, "<Layer name=\"{rout}\" layerFunction=\"ROUT\" side=\"ALL\" polarity=\"POSITIVE\"><Span fromLayer=\"{}\" toLayer=\"{}\"/></Layer>", esc(&top), esc(&bottom));
    // A drill layer for each blind or buried span, so those holes are not drilled right through.
    let mut spans: Vec<(u8, u8)> = c.drills.iter().filter_map(|d| d.span).collect();
    spans.sort_unstable();
    spans.dedup();
    let drill_name = |s: Option<(u8, u8)>| s.map_or_else(|| drill.to_string(), |s| format!("{drill}_{}", coppercraft_gerber::span_name(s)));
    for &(a, b) in &spans {
        let at = |p: u8| copper.get(usize::from(p)).map_or_else(String::new, |&li| esc(&layers[li].name).to_string());
        let _ = writeln!(o, "<Layer name=\"{}\" layerFunction=\"DRILL\" side=\"ALL\" polarity=\"POSITIVE\"><Span fromLayer=\"{}\" toLayer=\"{}\"/></Layer>", drill_name(Some((a, b))), at(a), at(b));
    }
    let total: Coord = layers.iter().map(|l| l.thickness).sum();
    let _ = writeln!(o, "<Stackup name=\"Stackup\" overallThickness=\"{t}\" tolPlus=\"0.0\" tolMinus=\"0.0\" whereMeasured=\"MASK\" stackupStatus=\"PROPOSED\"><StackupGroup name=\"Stackup_Group\" thickness=\"{t}\" tolPlus=\"0.0\" tolMinus=\"0.0\">", t = mm(total));
    for (i, l) in layers.iter().enumerate() {
        let _ = writeln!(o, "<StackupLayer layerOrGroupRef=\"{n}\" thickness=\"{}\" tolPlus=\"0.0\" tolMinus=\"0.0\" sequence=\"{i}\"><SpecRef id=\"{n}_SPEC\"/></StackupLayer>", mm(l.thickness), n = esc(&l.name));
    }
    o.push_str("</StackupGroup></Stackup>\n");

    let _ = writeln!(o, "<Step name=\"{step}\" type=\"BOARD\">");
    if let Some(f) = &board.fab {
        for (n, v) in [("SURFACE_FINISH", &f.finish), ("SOLDER_MASK_COLOR", &f.mask), ("SILKSCREEN_COLOR", &f.silk)] {
            let _ = writeln!(o, "<NonstandardAttribute name=\"{n}\" type=\"STRING\" value=\"{}\"/>", esc(v));
        }
    }
    o.push_str("<Datum x=\"0.0\" y=\"0.0\"/>\n");
    let Some((start, steps)) = chain(&board.outline) else {
        return Err("the board outline is not one closed loop (Design > Board Shape > Redefine)".into());
    };
    let _ = write!(o, "<Profile>{}", profile_polygon("Polygon", start, &steps));
    for (k, cut) in board.cutouts.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
        match chain(cut) {
            Some((s, st)) => o.push_str(&profile_polygon("Cutout", s, &st)),
            None => warnings.push(format!("board cutout {k} is not a closed loop: left out of the profile")),
        }
    }
    // Cutouts drawn as regions, on the board or in a footprint (as the Gerber outline has them).
    let free = board.items.iter().map(|i| (&i.kind, None));
    let placed = board.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (&i.kind, Some(c.placement.xf()))));
    for (kind, xf) in free.chain(placed) {
        let Kind::Region { polygon, kind: RegionKind::BoardCutout, .. } = kind else { continue };
        let ring: Vec<Point> = polygon.outline.iter().map(|p| xf.map_or(*p, |x| x.apply(*p))).collect();
        if let [first, rest @ ..] = ring.as_slice() {
            let steps: Vec<Step> = rest.iter().chain([first]).map(|p| (*p, None)).collect();
            o.push_str(&profile_polygon("Cutout", *first, &steps));
        }
    }
    o.push_str("</Profile>\n");
    if board.items.iter().any(|i| matches!(&i.kind, Kind::Track { layer, .. } if *layer == Layer::VSCORE)) {
        warnings.push("the V-score lines (Mechanical 9) are not in the IPC-2581 file: send the V-score Gerber (the -V_Score.gbr file of export.gerbers) with it".into());
    }

    for p in &pkg_xml {
        o.push_str(p);
        o.push('\n');
    }
    for (ci, comp) in board.components.iter().enumerate() {
        let th = comp.footprint.items.iter().any(|i| matches!(&i.kind, Kind::Pad(p) if p.hole.is_some()));
        // IPC-2581 mirrors about the Y axis before it rotates.
        let pl = comp.placement.xf();
        let _ = write!(
            o,
            "<Component refDes=\"{}\" packageRef=\"{}\" part=\"{}\" layerRef=\"{}\" mountType=\"{}\">",
            qname(&comp.designator),
            qname(&pkg_of[ci]),
            esc(&part_of[ci]),
            esc(if comp.bottom() { &bottom } else { &top }),
            if th { "THMT" } else { "SMT" }
        );
        let rot = pl.rotation.rem_euclid(360.0) > 0.005;
        if rot || pl.mirror {
            let _ = write!(o, "<Xform{}{}/>", if rot { format!(" rotation=\"{}\"", deg(pl.rotation)) } else { String::new() }, if pl.mirror { " mirror=\"true\"" } else { "" });
        }
        let _ = writeln!(o, "<Location {}/></Component>", xy(pl.at));
    }

    // The netlist: every net with the pins on it.
    let mut nets: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for comp in &board.components {
        for i in &comp.footprint.items {
            if let Kind::Pad(p) = &i.kind
                && let Some(n) = p.net.or(i.net).and_then(|n| board.net_name(n))
            {
                nets.entry(n.to_string()).or_default().push((comp.designator.clone(), p.name.clone()));
            }
        }
    }
    for (n, pins) in &nets {
        let _ = write!(o, "<LogicalNet name=\"{}\">", qname(n));
        for (c, p) in pins {
            let _ = write!(o, "<PinRef componentRef=\"{}\" pin=\"{}\"/>", qname(c), esc(p));
        }
        o.push_str("</LogicalNet>\n");
    }

    // Copper: one set per net, with pads (and their pins), vias and conductors apart.
    for (i, prims) in c.copper.iter().enumerate() {
        let Some(&li) = copper.get(i) else { continue };
        let mut sets: BTreeMap<(Option<String>, u8), Vec<&PrimAttr>> = BTreeMap::new();
        for pa in prims {
            let usage = if pa.1.func == Some("ViaPad") {
                1
            } else if pa.1.pad.is_some() {
                2
            } else {
                0
            };
            sets.entry((pa.1.net.clone(), usage)).or_default().push(pa);
        }
        if sets.is_empty() {
            continue;
        }
        let _ = writeln!(o, "<LayerFeature layerRef=\"{}\">", esc(&layers[li].name));
        for ((net, usage), items) in sets {
            o.push_str("<Set");
            if let Some(n) = &net {
                let _ = write!(o, " net=\"{}\"", qname(n));
            }
            o.push_str(match usage {
                1 => " padUsage=\"VIA\">",
                2 => " padUsage=\"TERMINATION\">",
                _ => ">",
            });
            if usage == 2 {
                for (p, a) in &items {
                    o.push_str(&pad_el(p, a.pad.as_ref().expect("pad set")));
                }
            } else {
                o.push_str(&features(&items.iter().map(|pa| &pa.0).collect::<Vec<_>>()));
            }
            o.push_str("</Set>\n");
        }
        o.push_str("</LayerFeature>\n");
    }
    // Mask, paste and legend.
    for (li, prims, usage) in [(tm, &c.mask[0], ""), (bm, &c.mask[1], ""), (tp, &c.paste[0], ""), (bp, &c.paste[1], ""), (ts, &c.silk[0], " geometryUsage=\"GRAPHIC\""), (bs, &c.silk[1], " geometryUsage=\"GRAPHIC\"")] {
        if prims.is_empty() {
            continue;
        }
        let _ = writeln!(o, "<LayerFeature layerRef=\"{}\"><Set{usage}>{}</Set></LayerFeature>", esc(&layers[li].name), features(&prims.iter().collect::<Vec<_>>()));
    }
    // Drills: each hole with the net of the pad or via it goes through; slots are routed.
    let net_at = drill_nets(board);
    let (mut holes, mut slots): (BTreeMap<(Option<(u8, u8)>, Option<String>), String>, BTreeMap<Option<String>, String>) = Default::default();
    for (k, d) in c.drills.iter().enumerate() {
        let (net, via) = net_at.get(&(d.at.x, d.at.y)).cloned().unwrap_or((None, false));
        let plating = if !d.plated { "NONPLATED" } else if via { "VIA" } else { "PLATED" };
        match d.slot {
            None => {
                let _ = write!(holes.entry((d.span, net)).or_default(), "<Hole name=\"H{}\" diameter=\"{}\" platingStatus=\"{plating}\" plusTol=\"0.0\" minusTol=\"0.0\" {}/>", k + 1, mm(d.dia), xy(d.at));
            }
            Some((a, b)) => {
                let len = ((b.x - a.x) as f64).hypot((b.y - a.y) as f64).round() as Coord + d.dia;
                let ang = ((b.y - a.y) as f64).atan2((b.x - a.x) as f64).to_degrees();
                let mid = Point { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
                let _ = write!(
                    slots.entry(net).or_default(),
                    "<SlotCavity name=\"S{}\" platingStatus=\"{plating}\" plusTol=\"0.0\" minusTol=\"0.0\"><Location {}/><Xform rotation=\"{}\"/><Oval width=\"{}\" height=\"{}\"/></SlotCavity>",
                    k + 1,
                    xy(mid),
                    deg(ang),
                    mm(len),
                    mm(d.dia)
                );
            }
        }
    }
    let mut drilled: BTreeMap<String, Vec<(Option<String>, String)>> = BTreeMap::new();
    for ((span, net), body) in holes {
        drilled.entry(drill_name(span)).or_default().push((net, body));
    }
    if !slots.is_empty() {
        drilled.insert(rout.into(), slots.into_iter().collect());
    }
    for (layer, sets) in drilled {
        let _ = writeln!(o, "<LayerFeature layerRef=\"{layer}\">");
        for (net, body) in sets {
            let n = net.map(|n| format!(" net=\"{}\"", qname(&n))).unwrap_or_default();
            let _ = writeln!(o, "<Set{n}>{body}</Set>");
        }
        o.push_str("</LayerFeature>\n");
    }
    o.push_str("</Step>\n</CadData></Ecad>\n");

    // Approved vendor list: the manufacturer part number of each line.
    if !lines.is_empty() {
        let _ = writeln!(o, "<Avl name=\"{step}_AVL\"><AvlHeader title=\"{step}\" source=\"CopperCraft\" author=\"Designer\" datetime=\"{when}\" version=\"1\"/>");
        for l in &lines {
            let _ = write!(o, "<AvlItem OEMDesignNumber=\"{}\">", esc(&l.oem));
            if !l.mpn.is_empty() {
                let maker = if l.maker.is_empty() { "Unknown".into() } else { qname(&l.maker) };
                let _ = write!(o, "<AvlVmpn qualified=\"true\" chosen=\"true\"><AvlMpn name=\"{}\" rank=\"1\"/><AvlVendor enterpriseRef=\"{maker}\"/></AvlVmpn>", qname(&l.mpn));
            }
            o.push_str("</AvlItem>\n");
        }
        o.push_str("</Avl>\n");
    }
    o.push_str("</IPC-2581>\n");
    Ok(x)
}

/// The UTC date and time of Unix time `secs`, as `YYYY-MM-DDTHH:MM:SS`.
fn utc(secs: u64) -> String {
    format!("{}T{:02}:{:02}:{:02}", coppercraft_model::date::date_of(secs as i64), secs % 86400 / 3600, secs % 3600 / 60, secs % 60)
}

/// The current UTC time as `YYYY-MM-DDTHH:MM:SS`.
pub fn now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    utc(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_timestamp_uses_the_utc_date_for_the_utc_time() {
        assert_eq!(utc(1_798_156_800), "2026-12-25T00:00:00");
        assert_eq!(utc(1_798_156_800 + 86_399), "2026-12-25T23:59:59");
        assert_eq!(utc(1_798_156_800 + 86_400), "2026-12-26T00:00:00");
    }

    #[test]
    fn an_open_outline_is_refused() {
        use coppercraft_geom::{mm, pt};
        let r = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let board = |n: usize| Board { name: "B".into(), outline: (0..n).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect(), ..Default::default() };
        let mut p = Project::new("P");
        p.boards.push(board(3).into());
        let err = write(&p, 0, None, "2026-12-25T00:00:00", &mut vec![]).unwrap_err();
        assert!(err.contains("not one closed loop"), "{err}");
        p.boards[0] = board(4).into();
        assert!(write(&p, 0, None, "2026-12-25T00:00:00", &mut vec![]).is_ok());
    }

    #[test]
    fn a_prepreg_layer_does_not_need_the_word_in_its_material() {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::pcb::StackLayer;
        let r = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let cu = |i, n: &str| StackLayer { layer: Some(Layer::Copper(i)), name: n.into(), kind: StackKind::Signal, thickness: 35_000, material: "Copper".into(), dielectric_constant: None, ply: None, altium: None };
        let pp = StackLayer { layer: None, name: "PP 1".into(), kind: StackKind::Dielectric, thickness: 101_600, material: "PP-006".into(), dielectric_constant: Some(4.1), ply: Some(Ply::Prepreg), altium: None };
        let mut board = Board { name: "B".into(), outline: (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect(), ..Default::default() };
        board.stack.layers = vec![cu(0, "Top"), pp, cu(1, "Bottom")];
        let mut p = Project::new("P");
        p.boards.push(board.into());
        let xml = write(&p, 0, None, "2026-12-25T00:00:00", &mut vec![]).unwrap();
        let l = xml.split("<Layer name=\"PP 1\"").nth(1).expect("no PP 1 layer").split('\n').next().unwrap();
        assert!(l.contains("layerFunction=\"DIELPREG\""), "{l}");
    }

    #[test]
    fn a_material_that_says_prepreg_is_not_overridden_by_a_stale_ply() {
        use coppercraft_geom::{mm, pt};
        use coppercraft_model::pcb::StackLayer;
        let r = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let cu = |i| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: StackKind::Signal, thickness: 35_000, material: "Copper".into(), dielectric_constant: None, ply: None, altium: None };
        let d = StackLayer { layer: None, name: "D".into(), kind: StackKind::Dielectric, thickness: 101_600, material: "Prepreg 2116".into(), dielectric_constant: Some(4.1), ply: Some(Ply::Core), altium: None };
        let mut board = Board { name: "B".into(), outline: (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect(), ..Default::default() };
        board.stack.layers = vec![cu(0), d, cu(1)];
        let mut p = Project::new("P");
        p.boards.push(board.into());
        let xml = write(&p, 0, None, "2026-12-25T00:00:00", &mut vec![]).unwrap();
        let l = xml.split("<Layer name=\"D\"").nth(1).expect("no D layer").split('\n').next().unwrap();
        assert!(l.contains("layerFunction=\"DIELPREG\""), "{l}");
    }

    #[test]
    fn repeated_designators_keep_their_own_package_and_part() {
        use coppercraft_geom::{BoardPlacement, Placement, mm, pt};
        use coppercraft_model::pcb::{Edge, Footprint};
        let r = [pt(0, 0), pt(mm(20.0), 0), pt(mm(20.0), mm(20.0)), pt(0, mm(20.0))];
        let outline = (0..4).map(|i| Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect();
        let part = |id, name: &str, value: &str, mpn: &str| Component {
            id: coppercraft_model::Id(id),
            origin: None,
            designator: "R1".into(),
            placement: BoardPlacement::from_xf(Placement { at: pt(0, 0), rotation: 0.0, mirror: false }),
            footprint: Footprint { name: name.into(), ..Default::default() },
            params: vec![
                coppercraft_model::Param { name: "Value".into(), value: value.into() },
                coppercraft_model::Param { name: "MPN".into(), value: mpn.into() },
            ],
            unique_id: String::new(),
            locked: false,
            part: String::new(),
        };
        let board = Board { name: "B".into(), outline, components: vec![part(1, "0603", "10k", "A").into(), part(2, "0805", "1k", "B").into()], ..Default::default() };
        let mut project = Project::new("P");
        project.boards.push(board.into());
        let xml = write(&project, 0, None, "2026-12-25T00:00:00", &mut vec![]).unwrap();
        for s in [
            "<Component refDes=\"R1\" packageRef=\"0603\" part=\"A\"",
            "<Component refDes=\"R1\" packageRef=\"0805\" part=\"B\"",
            "<RefDes name=\"R1\" packageRef=\"0603\"",
            "<RefDes name=\"R1\" packageRef=\"0805\"",
        ] {
            assert_eq!(xml.matches(s).count(), 1, "{s} in {xml}");
        }
    }
}
