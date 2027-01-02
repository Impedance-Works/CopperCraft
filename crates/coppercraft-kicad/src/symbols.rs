//! The project symbol library: one symbol per unique schematic symbol, and generated power symbols.

use crate::sexpr::{Node, node};
use crate::fields::{Field, field};
use crate::save::nodes;
use crate::util::*;
use coppercraft_model::geom::{Arc, Coord, Placement, Point};
use coppercraft_model::sch::{Component, Justify, PinType, PowerStyle, Shape, Style, Text, component_labels, pin_label};
use coppercraft_model::sch_look::TEXT_H;
use coppercraft_model::Param;
use std::borrow::Cow;
use std::collections::HashMap;

/// The part `c` with the hidden power pins shown that join no net on a sheet made here, and that
/// KiCad would join to every other of their name. A part on an `imported` sheet stays as it is.
pub fn pins_apart(c: &Component, imported: bool) -> Cow<'_, Component> {
    let apart = |p: &coppercraft_model::sch::Pin| p.electrical == PinType::Power && p.joins_only_elsewhere();
    if imported || !c.symbol.pins.iter().any(apart) { return Cow::Borrowed(c) }
    let mut c = c.clone();
    c.symbol.pins.iter_mut().filter(|p| apart(p)).for_each(|p| p.hidden = false);
    Cow::Owned(c)
}

pub type PtFn<'a> = &'a dyn Fn(Point) -> (f64, f64);

/// A lib symbol under its bare name.
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub node: Node,
}

impl Entry {
    /// The same symbol under `nick:name`, as a schematic's `lib_symbols` wants it.
    pub fn prefixed(&self, nick: &str) -> Node {
        let mut n = self.node.clone();
        if let Node::List(v) = &mut n {
            v[1] = Node::Str(format!("{nick}:{}", self.name));
        }
        n
    }
}

#[derive(Debug, Default)]
pub struct SymLib {
    pub entries: Vec<Entry>,
    by_key: HashMap<String, String>,
    names: Unique,
    /// A symbol here has a rectangle with rounded corners, which KiCad 9 cannot read.
    rounded: bool,
}

fn prefix_of(designator: &str) -> String {
    let p: String = designator.chars().take_while(|c| c.is_alphabetic()).collect();
    if p.is_empty() { "U".into() } else { p }
}

fn pin_type(t: PinType) -> &'static str {
    match t {
        PinType::Input => "input",
        PinType::Io => "bidirectional",
        PinType::Output => "output",
        PinType::OpenCollector => "open_collector",
        PinType::Passive => "passive",
        PinType::HiZ => "tri_state",
        PinType::OpenEmitter => "open_emitter",
        PinType::Power => "power_in",
        PinType::PowerOutput => "power_out",
    }
}

pub fn justify_str(j: Justify) -> &'static str {
    match j {
        Justify::BottomLeft => "left bottom",
        Justify::BottomCentre => "bottom",
        Justify::BottomRight => "right bottom",
        Justify::MiddleLeft => "left",
        Justify::MiddleCentre => "",
        Justify::MiddleRight => "right",
        Justify::TopLeft => "left top",
        Justify::TopCentre => "top",
        Justify::TopRight => "right top",
    }
}

fn stroke(width: f64) -> Node {
    node("stroke").child(node("width").num(width)).child(node("type").atom("default"))
}

fn fill(filled: bool) -> Node {
    node("fill").child(node("type").atom(if filled { "background" } else { "none" }))
}

pub(crate) fn arc_nodes(a: &Arc, pt: PtFn) -> (Node, Node, Node) {
    let p = |q: Point| {
        let (x, y) = pt(q);
        (x, y)
    };
    let (s, m, e) = (p(a.start_point()), p(a.mid_point()), p(a.end_point()));
    (xy_node("start", s), xy_node("mid", m), xy_node("end", e))
}

pub(crate) fn xy_node(name: &str, p: (f64, f64)) -> Node {
    node(name).num(p.0).num(p.1)
}

/// The nodes for one schematic shape. `seed` adds uuids (on a sheet; none in a library).
pub fn shape_nodes(shape: &Shape, pt: PtFn, seed: Option<&str>) -> Vec<Node> {
    drawn_nodes(shape, pt, seed, &|width| stroke(mm(width)), &fill)
}

/// A shape of a symbol, with the line and the inside the app draws it with.
fn symbol_nodes(shape: &Shape, style: &Style, pt: PtFn) -> Vec<Node> {
    drawn_nodes(shape, pt, None, &|width| nodes::stroke(width, style.dash, style.color), &|_| nodes::fill(shape, style))
}

/// The first version of a symbol library that has rounded rectangles.
const ROUNDED: i64 = 20250829;

/// The radius of a rectangle's corners; 0 for a square one and for other shapes.
fn corner(shape: &Shape) -> Coord {
    if let Shape::RoundRect { radius, .. } = shape { radius.x.min(radius.y) } else { 0 }
}

fn drawn_nodes(shape: &Shape, pt: PtFn, seed: Option<&str>, stroke: &dyn Fn(Coord) -> Node, fill: &dyn Fn(bool) -> Node) -> Vec<Node> {
    let uid = |n: Node| match seed {
        Some(s) => n.child(node("uuid").str(&uuid(&format!("{s}/shape")))),
        None => n,
    };
    let poly = |points: Vec<(f64, f64)>, w: i64, filled: bool| {
        uid(node("polyline").child(pts(&points)).child(stroke(w)).child(fill(filled)))
    };
    match shape {
        Shape::Line { a, b, width } => vec![poly(vec![pt(*a), pt(*b)], *width, false)],
        Shape::Polyline { points, width } => vec![poly(points.iter().map(|&p| pt(p)).collect(), *width, false)],
        Shape::ArrowLine { points, width, start_arrow, end_arrow, head_size } => {
            let mut out = vec![poly(points.iter().map(|&p| pt(p)).collect(), *width, false)];
            for head in coppercraft_model::sch_look::line_arrows(points, *width, *head_size, *start_arrow, *end_arrow) {
                out.push(poly(head.iter().copied().chain(std::iter::once(head[0])).map(|p| pt(p)).collect(), *width, true));
            }
            out
        }
        Shape::Polygon { points, width, filled } => {
            let mut v: Vec<_> = points.iter().map(|&p| pt(p)).collect();
            if let Some(&f) = v.first() {
                v.push(f);
            }
            vec![poly(v, *width, *filled)]
        }
        Shape::Rect { a, b, width, filled } | Shape::RoundRect { a, b, width, filled, .. } => {
            let radius = corner(shape);
            vec![uid(
                node("rectangle")
                    .child(xy_node("start", pt(*a)))
                    .child(xy_node("end", pt(*b)))
                    .children((radius > 0).then(|| node("radius").num(mm(radius))))
                    .child(stroke(*width))
                    .child(fill(*filled)),
            )]
        }
        Shape::Arc { arc, width } => {
            if arc.is_circle() {
                let c = pt(arc.centre);
                return vec![uid(
                    node("circle")
                        .child(xy_node("center", c))
                        .child(node("radius").num(mm(arc.radius)))
                        .child(stroke(*width))
                        .child(fill(false)),
                )];
            }
            let (s, m, e) = arc_nodes(arc, pt);
            vec![uid(node("arc").child(s).child(m).child(e).child(stroke(*width)).child(fill(false)))]
        }
        Shape::Ellipse { centre, radius, width, filled } => {
            if radius.x == radius.y {
                return vec![uid(
                    node("circle")
                        .child(xy_node("center", pt(*centre)))
                        .child(node("radius").num(mm(radius.x)))
                        .child(stroke(*width))
                        .child(fill(*filled)),
                )];
            }
            let v: Vec<_> = (0..=48)
                .map(|i| {
                    let t = (i as f64 / 48.0) * std::f64::consts::TAU;
                    pt(Point {
                        x: centre.x + (radius.x as f64 * t.cos()).round() as i64,
                        y: centre.y + (radius.y as f64 * t.sin()).round() as i64,
                    })
                })
                .collect();
            vec![poly(v, *width, *filled)]
        }
        Shape::Bezier { points, width } => {
            let v: Vec<_> = points.iter().map(|&p| pt(p)).collect();
            if v.len() == 4 {
                vec![uid(node("bezier").child(pts(&v)).child(stroke(*width)).child(fill(false)))]
            } else {
                vec![poly(v, *width, false)]
            }
        }
        // A symbol's `.Designator` is the Reference field KiCad already draws (the app skips it too).
        Shape::Text(t) if seed.is_none() && t.text.trim().eq_ignore_ascii_case(".Designator") => vec![],
        Shape::Text(t) => vec![text_node(t, pt, seed)],
    }
}

/// Special strings as KiCad text variables. In a symbol (`in_symbol`), Altium's `.Designator`,
/// `.Comment` / `.Value` and other `.Name` strings read the part's fields (`${REFERENCE}`,
/// `${VALUE}`, `${Name}`); on a sheet, `=Name` reads the title block or a project variable as the
/// sheet template does (`=Title` is `${TITLE}`). Other text is itself.
pub fn kicad_special(text: &str, in_symbol: bool) -> String {
    let t = text.trim();
    fn name(n: &str) -> Option<&str> {
        Some(n.trim()).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_'))
    }
    if in_symbol && let Some(n) = t.strip_prefix(['.', '=']).and_then(name) {
        return match n.to_ascii_lowercase().as_str() {
            "designator" => "${REFERENCE}".into(),
            "comment" | "value" => "${VALUE}".into(),
            "description" => "${DESCRIPTION}".into(),
            "footprint" => "${FOOTPRINT}".into(),
            "datasheet" => "${DATASHEET}".into(),
            _ => format!("${{{n}}}"),
        };
    }
    if !in_symbol && let Some(n) = t.strip_prefix('=').and_then(name) {
        return crate::wks::var(n);
    }
    text.to_string()
}

/// KiCad's usual text height in a schematic, where ours is `TEXT_H`.
pub(crate) const KICAD_TEXT: Coord = 1_270_000;

pub(crate) fn kicad_height(size: Coord) -> Coord {
    (size as f64 * KICAD_TEXT as f64 / TEXT_H as f64).round() as Coord
}

pub fn text_node(t: &Text, pt: PtFn, seed: Option<&str>) -> Node {
    let (x, y) = pt(t.at);
    // Our size is the height of the line, and KiCad's that of its capitals.
    let size = if t.size > 0 { mm(kicad_height(t.size)) } else { 1.27 };
    let ang = if (t.angle.rem_euclid(180.0) - 90.0).abs() < 45.0 { 90.0 } else { 0.0 };
    let mut n = node("text").str(&kicad_special(&t.text, seed.is_none()));
    if seed.is_some() {
        n = n.child(node("exclude_from_sim").atom("no"));
    }
    n = n.child(at_angle(x, y, ang)).child(effects(size, Some(justify_str(t.justify)), false));
    match seed {
        Some(s) => n.child(node("uuid").str(&uuid(&format!("{s}/text")))),
        None => n,
    }
}

fn prop_lib(name: &str, value: &str, y: f64, hide: bool) -> Node {
    let n = node("property").str(name).str(value).child(at_angle(0.0, y, 0.0));
    let n = if hide { n.child(node("hide").atom("yes")) } else { n };
    n.child(effects(1.27, None, false))
}

impl SymLib {
    /// Leave the name `taken` to a symbol that is there already.
    pub(crate) fn reserve(&mut self, taken: &str) {
        self.names.take(taken);
    }

    fn unique_name(&mut self, base: &str) -> String {
        self.names.take(&sanitize(base))
    }

    /// The library name for a component's symbol, adding it when it is new.
    pub fn component(&mut self, c: &Component) -> String {
        let key = format!("{}|{}|{:?}", c.lib_ref, c.part_count, c.symbol);
        if let Some(n) = self.by_key.get(&key) {
            return n.clone();
        }
        let name = self.unique_name(if c.lib_ref.is_empty() { "Symbol" } else { &c.lib_ref });
        let node = build_component(&name, c);
        self.rounded |= c.symbol.shapes.iter().any(|s| corner(s) > 0);
        self.entries.push(Entry { name: name.clone(), node });
        self.by_key.insert(key, name.clone());
        name
    }

    /// A power symbol for a net and style, flagged as power so KiCad names the net after it. A
    /// `local` one is only the picture: it names nothing, and a net label beside it keeps the net
    /// on its sheet.
    pub fn power(&mut self, net: &str, style: PowerStyle, local: bool) -> String {
        let key = format!("power|{net}|{style:?}|{local}");
        if let Some(n) = self.by_key.get(&key) {
            return n.clone();
        }
        let name = self.unique_name(&format!("{net}_{style:?}{}", if local { "_sheet" } else { "" }).to_lowercase());
        let node = build_power(&name, net, style, local);
        self.entries.push(Entry { name: name.clone(), node });
        self.by_key.insert(key, name.clone());
        name
    }

    /// The whole `.kicad_sym` file.
    pub fn file(&self) -> Node {
        node("kicad_symbol_lib")
            .child(node("version").int(if self.rounded { ROUNDED } else { 20241209 }))
            .child(node("generator").str(GENERATOR))
            .child(node("generator_version").str(GENERATOR_VERSION))
            .children(self.entries.iter().map(|e| e.node.clone()))
    }
}

/// A field of the library symbol, where the schematic puts the text of a part placed upright.
fn prop_shown(name: &str, value: &str, f: &Field) -> Node {
    node("property").str(name).str(value).child(at_angle(mm(f.at.x), mm(f.at.y), f.angle)).child(effects(f.size, Some(&f.justify), false))
}

fn build_component(name: &str, c: &Component) -> Node {
    let id = |p: Point| (mm(p.x), mm(p.y));
    let units = c.part_count.max(1);
    let upright = Placement::default();
    let params = vec![Param { name: "Value".into(), value: c.lib_ref.clone() }];
    let (reference, value) = component_labels(&Component { placement: upright, shown: None, params, ..c.clone() });
    let value = value.unwrap_or_else(|| reference.clone());
    // KiCad shows the numbers, or the names, of every pin of a symbol or of none.
    let pins = || c.symbol.pins.iter().filter(|p| !p.hidden);
    let hide = || node("hide").atom("yes");
    let no_numbers = pins().next().is_some() && pins().all(|p| p.hide_number);
    let no_names = pins().next().is_some() && pins().all(|p| pin_label(&c.symbol, p, &upright).is_none());
    let mut sym = node("symbol")
        .str(name)
        .children(no_numbers.then(|| node("pin_numbers").child(hide())))
        .child(node("pin_names").child(node("offset").num(0.508)).children(no_names.then(hide)))
        .child(node("exclude_from_sim").atom("no"))
        .child(node("in_bom").atom("yes"))
        .child(node("on_board").atom("yes"))
        .child(prop_shown("Reference", &prefix_of(&c.designator), &field(&reference, &upright)))
        .child(prop_shown("Value", &c.lib_ref, &field(&value, &upright)))
        .child(prop_lib("Footprint", "", 0.0, true))
        .child(prop_lib("Datasheet", "", 0.0, true))
        .child(prop_lib("Description", &c.description, 0.0, true));
    let mut common = node("symbol").str(&format!("{name}_0_1"));
    for (i, s) in c.symbol.shapes.iter().enumerate() {
        common = common.children(symbol_nodes(s, &c.symbol.style(i), &id));
    }
    // Pins that belong to every unit of a part with several are drawn on each: KiCad's unit 0.
    let shared = |p: &&coppercraft_model::sch::Pin| units > 1 && p.part == 0;
    common = common.children(c.symbol.pins.iter().filter(shared).map(pin_node));
    if !c.symbol.shapes.is_empty() || c.symbol.pins.iter().any(|p| shared(&p)) {
        sym = sym.child(common);
    }
    for u in 1..=units {
        let mut un = node("symbol").str(&format!("{name}_{u}_1"));
        for p in c.symbol.pins.iter().filter(|p| p.part == u || (u == 1 && !shared(p) && (p.part == 0 || p.part > units))) {
            un = un.child(pin_node(p));
        }
        sym = sym.child(un);
    }
    sym.child(node("embedded_fonts").atom("no"))
}

fn pin_node(p: &coppercraft_model::sch::Pin) -> Node {
    let pe = || effects(1.27, None, false);
    let mut n = node("pin")
        .atom(if p.no_connect { "no_connect" } else { pin_type(p.electrical) })
        .atom("line")
        // KiCad's pin position is the wire end, and its angle points from there to the body.
        .child(at_angle(mm(p.hot().x), mm(p.hot().y), norm_angle(p.angle + 180.0)))
        .child(node("length").num(mm(p.length)));
    if p.hidden {
        n = n.child(node("hide").atom("yes"));
    }
    let name = if p.name.is_empty() { "" } else { &p.name };
    n.child(node("name").str(name).child(pe())).child(node("number").str(&p.number).child(pe()))
}

fn build_power(name: &str, net: &str, style: PowerStyle, local: bool) -> Node {
    let line = |pts_: &[(f64, f64)]| {
        node("polyline")
            .child(pts(pts_))
            .child(stroke(0.0))
            .child(fill(false))
    };
    // Everything is drawn pointing up from the pin at the origin; the instance rotation turns it.
    let mut g: Vec<Node> = vec![];
    let mut label_y = 1.9;
    match style {
        PowerStyle::Circle => {
            g.push(line(&[(0.0, 0.0), (0.0, 0.635)]));
            g.push(node("circle").child(xy_node("center", (0.0, 1.27))).child(node("radius").num(0.635)).child(stroke(0.0)).child(fill(false)));
            label_y = 2.4;
        }
        PowerStyle::Arrow | PowerStyle::GostArrow => {
            g.push(line(&[(0.0, 0.0), (0.0, 1.27)]));
            g.push(line(&[(-0.762, 1.27), (0.0, 2.54), (0.762, 1.27), (-0.762, 1.27)]));
            label_y = 3.2;
        }
        PowerStyle::Bar | PowerStyle::GostBar => {
            g.push(line(&[(0.0, 0.0), (0.0, 1.27)]));
            g.push(line(&[(-1.016, 1.27), (1.016, 1.27)]));
        }
        PowerStyle::Wave => {
            g.push(line(&[(0.0, 0.0), (0.0, 1.016)]));
            g.push(line(&[(-1.016, 1.27), (-0.5, 1.6), (0.5, 0.9), (1.016, 1.27)]));
        }
        PowerStyle::PowerGround | PowerStyle::SignalGround | PowerStyle::Earth | PowerStyle::GostPowerGround | PowerStyle::GostEarth => {
            // Ground symbols hang below the pin.
            g.push(line(&[(0.0, 0.0), (0.0, -1.27)]));
            g.push(line(&[(-1.27, -1.27), (1.27, -1.27)]));
            if style == PowerStyle::SignalGround {
                g.push(line(&[(-1.27, -1.27), (0.0, -2.54), (1.27, -1.27)]));
            } else {
                g.push(line(&[(-0.762, -1.778), (0.762, -1.778)]));
                g.push(line(&[(-0.254, -2.286), (0.254, -2.286)]));
            }
            label_y = -3.3;
        }
    }
    let pin_angle = if label_y < 0.0 { 90.0 } else { 270.0 };
    let pn = effects(1.27, None, false);
    let mut sym = node("symbol").str(name);
    if !local {
        sym = sym.child(node("power").atom("global"));
    }
    sym.child(node("pin_numbers").child(node("hide").atom("yes")))
        .child(node("pin_names").child(node("offset").num(0.0)).child(node("hide").atom("yes")))
        .child(node("exclude_from_sim").atom("no"))
        .child(node("in_bom").atom("yes"))
        .child(node("on_board").atom("yes"))
        .child(prop_lib("Reference", "#PWR", -6.35, true))
        .child(prop_lib("Value", net, label_y, false))
        .child(prop_lib("Footprint", "", 0.0, true))
        .child(prop_lib("Datasheet", "", 0.0, true))
        .child(prop_lib("Description", &format!("Power symbol for net {net}"), 0.0, true))
        .child(node("symbol").str(&format!("{name}_0_1")).children(g))
        .child(
            node("symbol").str(&format!("{name}_1_1")).child(
                node("pin")
                    .atom(if local { "passive" } else { "power_in" })
                    .atom("line")
                    .child(at_angle(0.0, 0.0, pin_angle))
                    .child(node("length").num(0.0))
                    .child(node("hide").atom("yes"))
                    .child(node("name").str(net).child(pn.clone()))
                    .child(node("number").str("1").child(pn)),
            ),
        )
        .child(node("embedded_fonts").atom("no"))
}

/// Whether the symbol hangs below its anchor, so the instance needs no extra rotation tweak.
pub fn power_points_down(style: PowerStyle) -> bool {
    style.is_ground()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn special_strings_become_kicad_variables() {
        assert_eq!(kicad_special(".Comment", true), "${VALUE}");
        assert_eq!(kicad_special(".Value", true), "${VALUE}");
        assert_eq!(kicad_special(".Designator", true), "${REFERENCE}");
        assert_eq!(kicad_special("=Manufacturer", true), "${Manufacturer}");
        assert_eq!(kicad_special("=Title", false), "${TITLE}");
        assert_eq!(kicad_special("=Drawn By", false), "=Drawn By");
        assert_eq!(kicad_special("=DrawnBy", false), "${COMMENT2}");
        assert_eq!(kicad_special("3.3V", true), "3.3V");
        assert_eq!(kicad_special(".5 mm", true), ".5 mm");
        // A symbol's .Designator is dropped (KiCad draws the Reference field); its .Comment reads the value.
        let id = |p: Point| (mm(p.x), mm(p.y));
        let text = |s: &str| Shape::Text(Text { at: Point::default(), text: s.into(), size: 0, angle: 0.0, justify: Justify::default(), font: Default::default() });
        assert!(shape_nodes(&text(".Designator"), &id, None).is_empty());
        assert!(shape_nodes(&text(".Comment"), &id, None)[0].to_text().contains("${VALUE}"));
        assert!(shape_nodes(&text("=Title"), &id, Some("s"))[0].to_text().contains("${TITLE}"));
    }
}
