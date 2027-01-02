//! The KiCad 10 nodes of what is on a sheet, one function for each kind of object. The same function
//! says what an object was and what it is, so that only what differs has to be written.

use crate::labels::escaped;
use crate::sch::{io_shape, label_justify, stroke0};
use crate::sexpr::{Node, node};
use crate::symbols::{arc_nodes, justify_str, kicad_height, kicad_special, xy_node};
use crate::util::{at, at_angle, mm, norm_angle, pts, quarter, xy};
use coppercraft_model::contact::port_ends;
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch::{Dash, FrameAlign, Item, Kind, Label, Port, PortIo, PortStyle, Shape, Style, TextFrame};

/// A sheet's page: the height that turns our Y, which goes up, into KiCad's.
#[derive(Clone, Copy)]
pub(super) struct Page {
    pub flip: Coord,
}

impl Page {
    /// Where KiCad has `p`, in its steps of 100 nm.
    pub fn p(self, p: Point) -> (f64, f64) {
        let step = |v: Coord| (mm(v) * 1e4).round() / 1e4;
        (step(p.x), step(self.flip - p.y))
    }

    /// The point of ours that KiCad has at `p`, in nanometres.
    pub fn ours(self, p: (Coord, Coord)) -> Point {
        pt(p.0, self.flip - p.1)
    }

    pub fn at(self, p: Point, angle: f64) -> Node {
        let (x, y) = self.p(p);
        at_angle(x, y, angle)
    }

    fn pts(self, points: &[Point]) -> Node {
        pts(&points.iter().map(|&p| self.p(p)).collect::<Vec<_>>())
    }
}

pub(super) fn yes_no(on: bool) -> &'static str {
    if on { "yes" } else { "no" }
}

pub(super) fn colour(c: u32) -> Node {
    node("color").int((c >> 16 & 255).into()).int((c >> 8 & 255).into()).int((c & 255).into()).int(1)
}

/// A text height of ours in KiCad's millimetres.
pub(super) fn height(size: Coord) -> f64 {
    if size > 0 { mm(kicad_height(size)) } else { 1.27 }
}

pub(super) fn effects(size: Coord, font: &TextFont, color: Option<u32>, justify: &str) -> Node {
    let mut f = node("font");
    if let TextFont::TrueType { family, .. } = font {
        f = f.child(node("face").str(family));
    }
    f = f.child(node("size").num(height(size)).num(height(size)));
    if let TextFont::TrueType { bold, italic, .. } = font {
        f = f.children([("bold", *bold), ("italic", *italic)].into_iter().filter(|w| w.1).map(|w| node(w.0).atom("yes")));
    }
    f = f.children(color.map(colour));
    let words = justify.split(' ').filter(|w| !w.is_empty());
    let out = node("effects").child(f);
    if justify.is_empty() { out } else { out.child(words.fold(node("justify"), Node::atom)) }
}

pub(crate) fn stroke(width: Coord, dash: Dash, color: Option<u32>) -> Node {
    let kind = match dash {
        Dash::Solid => "default",
        Dash::Dashed => "dash",
        Dash::Dotted => "dot",
        Dash::DashDot => "dash_dot",
    };
    node("stroke").child(node("width").num(mm(width))).child(node("type").atom(kind)).children(color.map(colour))
}

/// How a drawn shape is filled: `solid` in the colour of its line.
pub(crate) fn fill(shape: &Shape, s: &Style) -> Node {
    let filled = match shape {
        Shape::Polygon { filled, .. } | Shape::Rect { filled, .. } | Shape::RoundRect { filled, .. } | Shape::Ellipse { filled, .. } => Some(*filled),
        _ => None,
    };
    let kind = |k: &str| node("fill").child(node("type").atom(k));
    match (filled, s.fill) {
        (None, _) => kind("none"),
        _ if s.hollow => kind("none"),
        (_, Some(c)) => kind("color").child(colour(c)),
        // A filled ellipse is pale here, and one that is not has no fill.
        (Some(pale), _) if matches!(shape, Shape::Ellipse { .. }) => kind(if pale { "background" } else { "none" }),
        (Some(true), _) => kind("outline"),
        _ => kind("background"),
    }
}

/// A drawn shape. None for one that KiCad cannot draw.
fn shape(shape: &Shape, s: &Style, pg: Page) -> Option<Node> {
    let line = |points: &[Point]| node("polyline").child(pg.pts(points));
    let point = |name: &str, p: Point| xy_node(name, pg.p(p));
    let (n, width) = match shape {
        Shape::Line { a, b, width } => (line(&[*a, *b]), width),
        Shape::Polyline { points, width } | Shape::ArrowLine { points, width, .. } => (line(points), width),
        Shape::Polygon { points, width, .. } => (line(&points.iter().chain(points.first()).copied().collect::<Vec<_>>()), width),
        Shape::Rect { a, b, width, .. } => (node("rectangle").child(point("start", *a)).child(point("end", *b)), width),
        Shape::RoundRect { a, b, radius, width, .. } => (node("rectangle").child(point("start", *a)).child(point("end", *b)).child(node("radius").num(mm(radius.x))), width),
        Shape::Arc { arc, width } if arc.is_circle() => (node("circle").child(point("center", arc.centre)).child(node("radius").num(mm(arc.radius))), width),
        Shape::Arc { arc, width } => {
            let (a, b, c) = arc_nodes(arc, &|p| pg.p(p));
            (node("arc").child(a).child(b).child(c), width)
        }
        Shape::Ellipse { centre, radius, width, .. } if radius.x == radius.y => (node("circle").child(point("center", *centre)).child(node("radius").num(mm(radius.x))), width),
        Shape::Bezier { points, width } if points.len() == 4 => (node("bezier").child(pg.pts(points)), width),
        Shape::Ellipse { .. } | Shape::Bezier { .. } | Shape::Text(_) => return None,
    };
    Some(n.child(stroke(*width, s.dash, s.color)).child(fill(shape, s)))
}

fn text(at: Point, value: &str, angle: f64, look: Node, pg: Page) -> Node {
    let angle = if quarter(angle).rem_euclid(180.0) == 90.0 { 90.0 } else { 0.0 };
    node("text").str(&kicad_special(value, false)).child(node("exclude_from_sim").atom("no")).child(pg.at(at, angle)).child(look)
}

/// A frame of text as a text box.
fn text_box(f: &TextFrame, pg: Page) -> Node {
    let (a, b) = (pt(f.a.x.min(f.b.x), f.a.y.max(f.b.y)), pt(f.a.x.max(f.b.x), f.a.y.min(f.b.y)));
    let line = if f.border { stroke(f.style.border_width.map_or(0, |w| w.nm()), Dash::Solid, f.style.border_color) } else { node("stroke").child(node("width").num(-0.0001)).child(node("type").atom("default")) };
    let fill = match (f.fill, f.style.fill_color) {
        (false, _) => node("fill").child(node("type").atom("none")),
        (true, Some(c)) => node("fill").child(node("type").atom("color")).child(colour(c)),
        (true, None) => node("fill").child(node("type").atom("background")),
    };
    let side = match f.style.align {
        FrameAlign::Left => "left top",
        FrameAlign::Centre => "top",
        FrameAlign::Right => "right top",
    };
    node("text_box").str(&f.text).child(node("exclude_from_sim").atom("no")).child(pg.at(a, 0.0)).child(node("size").num(mm(b.x - a.x)).num(mm(a.y - b.y)))
        .child(line).child(fill).child(effects(f.size, &f.font, f.color, side))
}

pub(super) fn label(l: &Label, s: &Style, pg: Page) -> Node {
    let angle = quarter(l.angle);
    node("label").str(&escaped(&l.text)).child(pg.at(l.at, angle)).child(effects(l.size, &l.font, s.color, label_justify(angle, false)))
}

/// A port as KiCad's label at its first end, or at its far one (`back`).
pub(super) fn port(p: &Port, back: bool, pg: Page) -> Node {
    let global = p.io == PortIo::OffSheet;
    let shape = match (p.io, p.style) {
        (PortIo::OffSheet, PortStyle::Left) => if back { "output" } else { "input" },
        (PortIo::OffSheet, PortStyle::Right) => if back { "input" } else { "output" },
        (PortIo::OffSheet, PortStyle::LeftRight) => "bidirectional",
        (io, _) => io_shape(io),
    };
    let angle = norm_angle(if p.vertical { 90.0 } else { 0.0 } + if back { 180.0 } else { 0.0 });
    node(if global { "global_label" } else { "hierarchical_label" }).str(&escaped(&p.name)).child(node("shape").atom(shape))
        .child(pg.at(port_ends(p)[usize::from(back)], angle)).child(effects(p.font.size, &p.font.face, p.text_color, label_justify(angle, true)))
}

/// A property of a symbol, sheet or label.
pub(super) fn property(name: &str, value: &str, at: Node, hide: bool, look: Node) -> Node {
    let n = node("property").str(name).str(value).child(at);
    if hide { n.child(node("hide").atom("yes")).child(look) } else { n.child(look) }
}

fn class_look() -> Node {
    effects(0, &TextFont::Stroke, None, "")
}

/// A net class given by the directive or label at `at`.
pub(super) fn net_class(class: &str, at: Point, pg: Page) -> Node {
    property("Netclass", class, pg.at(at, 0.0), false, class_look())
}

/// The nodes that say what the plain object `i` is, without ids. None for what KiCad does not have,
/// and for parts, ports and sheet symbols, which are more than one node says.
pub(super) fn plain(i: &Item, pg: Page) -> Vec<Node> {
    let s = &i.style;
    let run = |head: &str, points: &[Point], width: Coord, color: Option<u32>| points.windows(2).filter(|w| w[0] != w[1]).map(|w| node(head).child(pg.pts(w)).child(stroke(width, s.dash, color))).collect();
    match &i.kind {
        Kind::Wire { points, style } => run("wire", points, style.width.map_or(0, |w| w.nm()), style.color),
        Kind::Bus { points, style } => run("bus", points, style.width.map_or(0, |w| w.nm()), style.color),
        Kind::Junction { at: p } => {
            let (x, y) = pg.p(*p);
            vec![node("junction").child(at(x, y)).child(node("diameter").num(0.0)).child(node("color").int(0).int(0).int(0).int(0))]
        }
        Kind::NoErc { at: p, violation: None } => {
            let (x, y) = pg.p(*p);
            vec![node("no_connect").child(at(x, y))]
        }
        Kind::BusEntry { a, b } => {
            let (x, y) = pg.p(*a);
            vec![node("bus_entry").child(at(x, y)).child(node("size").num(mm(b.x - a.x)).num(mm(a.y - b.y))).child(stroke0())]
        }
        Kind::NetLabel(l) => vec![label(l, s, pg)],
        Kind::Text(t) | Kind::Shape(Shape::Text(t)) => vec![text(t.at, &t.text, t.angle, effects(t.size, &t.font, s.color, justify_str(t.justify)), pg)],
        Kind::Shape(x) => shape(x, s, pg).into_iter().collect(),
        Kind::TextFrame(f) => vec![text_box(f, pg)],
        Kind::ParameterSet(p) if p.params.iter().any(|q| q.name == "ClassName") => {
            let angle = norm_angle(quarter(p.angle) - 90.0);
            let label = node("directive_label").str("").child(node("length").num(2.54)).child(node("shape").atom("round")).child(pg.at(p.at, angle)).child(class_look());
            vec![p.params.iter().filter(|q| q.name == "ClassName").fold(label, |n, q| n.child(net_class(&q.value, p.at, pg)))]
        }
        Kind::Blanket(b) => {
            let points: Vec<Point> = b.points.iter().chain(b.points.first()).copied().collect();
            vec![node("rule_area").child(node("polyline").child(pg.pts(&points)).child(stroke(0, Dash::Dashed, None)).child(node("fill").child(node("type").atom("none"))))]
        }
        _ => vec![],
    }
}

/// The points of an area, in the list KiCad keeps them in.
pub(super) fn corners(points: &[Point], pg: Page) -> Node {
    points.iter().fold(node("pts"), |n, &p| { let (x, y) = pg.p(p); n.child(xy(x, y)) })
}
