//! Drawn shapes: lines, rectangles, circles, arcs, polygons and curves, on the board or in a part.

use super::board::Cx;
use super::layers::names;
use crate::import::{arc3, child_text, fill_type, filled, num, p2, stroke_of};
use crate::sexpr::Node;
use coppercraft_model::geom::{Arc, BoardPlacement, Point, Polygon, mm, pt};
use coppercraft_model::flip::Flip;
use coppercraft_model::pcb::{Edge, Item, Kind, Layer, NetId, RegionKind};
use std::collections::BTreeMap;

type Xy = (f64, f64);

/// Where a KiCad part's own coordinates are, and how they become our footprint's. The board itself
/// is the frame at its origin.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub place: BoardPlacement,
    pub flip: Flip,
    /// A part's, not the board's own.
    pub part: bool,
}

impl Frame {
    /// A point of the KiCad part, millimetres Y down, in ours: exact, with no turn in between.
    pub fn local(&self, p: Xy) -> Point {
        pt(mm(p.0), mm(if self.place.mirror { p.1 } else { -p.1 }))
    }

    /// A point KiCad gives where it is on the board, also in a part, as it does for barcodes and
    /// dimensions; in the part's own directions.
    pub fn from_board(&self, p: Xy) -> Point {
        self.place.unapply(pt(mm(p.0), mm(-p.1)))
    }

    /// An angle on the board, as KiCad gives it for pads and texts too, in ours.
    pub fn angle(&self, a: f64) -> f64 {
        let o = self.place.rotation;
        (if self.place.mirror { o - a } else { a - o }).rem_euclid(360.0)
    }

    pub fn layer(&self, l: Layer) -> Layer {
        if self.place.mirror { l.other_side(self.flip) } else { l }
    }
}

/// An arc through three KiCad points; None when they are on one line.
fn arc(at: impl Fn(Xy) -> Point, s: Xy, m: Xy, e: Xy) -> Option<Arc> {
    let (a, across) = (at(s), at(m));
    if a == at(e) && a != across {
        // An arc that ends where it starts goes all the way round.
        let radius = (a.distance(across) / 2.0).round() as i64;
        return Some(Arc { centre: pt((a.x + across.x) / 2, (a.y + across.y) / 2), radius, start: 0.0, sweep: 360.0 });
    }
    let f = |p: Point| (p.x as f64 / 1e6, p.y as f64 / 1e6);
    arc3(f(at(s)), f(at(m)), f(at(e))).filter(|a| !a.is_dot())
}

fn arc_or_line(at: impl Fn(Xy) -> Point, s: Xy, m: Xy, e: Xy) -> Edge {
    match arc(&at, s, m, e) {
        Some(arc) => Edge::Arc { arc },
        None => Edge::Line { a: at(s), b: at(e) },
    }
}

/// The edges of a `(pts ..)` list, which may have arcs in it, closed or not.
fn pts_edges(n: &Node, at: &impl Fn(Xy) -> Point, close: bool) -> Vec<Edge> {
    let Some(Node::List(v)) = n.find("pts") else { return vec![] };
    let mut out: Vec<Edge> = vec![];
    let (mut first, mut last): (Option<Point>, Option<Point>) = (None, None);
    let mut join = |out: &mut Vec<Edge>, last: Option<Point>, to: Point| {
        first.get_or_insert(to);
        if let Some(a) = last.filter(|a| *a != to) {
            out.push(Edge::Line { a, b: to });
        }
    };
    for c in v {
        match c.head() {
            Some("xy") => {
                let p = at((num(c, 0), num(c, 1)));
                join(&mut out, last, p);
                last = Some(p);
            }
            Some("arc") => {
                let (s, m, e) = (p2(c, "start"), p2(c, "mid"), p2(c, "end"));
                join(&mut out, last, at(s));
                out.push(arc_or_line(at, s, m, e));
                last = Some(at(e));
            }
            _ => {}
        }
    }
    if let (true, Some(a), Some(b)) = (close, last, first)
        && a != b
    {
        out.push(Edge::Line { a, b });
    }
    out
}

/// The points of a polygon's `(pts ..)`, arcs flattened.
pub(super) fn pts_ring(n: &Node, at: &impl Fn(Xy) -> Point) -> Vec<Point> {
    super::outline::ring(&pts_edges(n, at, true))
}

fn rectangle(a: Xy, b: Xy, radius: f64, at: &impl Fn(Xy) -> Point) -> Vec<Edge> {
    let (x0, x1, y0, y1) = (a.0.min(b.0), a.0.max(b.0), a.1.min(b.1), a.1.max(b.1));
    let r = radius.min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
    let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    // Each side, then the corner after it: from, middle, to.
    let sides = [
        ((x0 + r, y0), (x1 - r, y0), (x1 - k, y0 + k), (x1, y0 + r)),
        ((x1, y0 + r), (x1, y1 - r), (x1 - k, y1 - k), (x1 - r, y1)),
        ((x1 - r, y1), (x0 + r, y1), (x0 + k, y1 - k), (x0, y1 - r)),
        ((x0, y1 - r), (x0, y0 + r), (x0 + k, y0 + k), (x0 + r, y0)),
    ];
    let mut out = vec![];
    for (from, to, middle, next) in sides {
        if at(from) != at(to) {
            out.push(Edge::Line { a: at(from), b: at(to) });
        }
        if r > 0.0 {
            out.push(arc_or_line(at, to, middle, next));
        }
    }
    out
}

/// A cubic Bezier curve in short lines.
fn curve(n: &Node, at: &impl Fn(Xy) -> Point) -> Vec<Edge> {
    let p = crate::import::xy_list(n);
    let [a, b, c, d] = p[..] else { return vec![] };
    let point = |t: f64| {
        let u = 1.0 - t;
        let k = [u.powi(3), 3.0 * u * u * t, 3.0 * u * t * t, t.powi(3)];
        at((k[0] * a.0 + k[1] * b.0 + k[2] * c.0 + k[3] * d.0, k[0] * a.1 + k[1] * b.1 + k[2] * c.1 + k[3] * d.1))
    };
    (0..32).map(|i| (point(f64::from(i) / 32.0), point(f64::from(i + 1) / 32.0))).filter(|(a, b)| a != b).map(|(a, b)| Edge::Line { a, b }).collect()
}

/// The filled rectangles of a grid of cells, merged down equal runs, in the board's coordinates.
pub(super) fn cell_areas(grid: &[Vec<bool>], (width, height): (i64, i64), centre: Point, angle: f64) -> Vec<Polygon> {
    let rows = grid.len();
    let cols = grid.iter().map(Vec::len).max().unwrap_or(0);
    if rows == 0 || cols == 0 || width <= 0 || height <= 0 {
        return vec![];
    }
    let mut open: BTreeMap<(usize, usize), (usize, usize)> = BTreeMap::new();
    let mut done = vec![];
    for (r, row) in grid.iter().enumerate() {
        let mut next = BTreeMap::new();
        let mut c = 0;
        while c < cols {
            if !row.get(c).copied().unwrap_or(false) {
                c += 1;
                continue;
            }
            let left = c;
            while c < cols && row.get(c).copied().unwrap_or(false) {
                c += 1;
            }
            let start = open.remove(&(left, c)).map_or(r, |(start, _)| start);
            next.insert((left, c), (start, r + 1));
        }
        done.extend(open.into_iter().map(|(key, (start, end))| (key, start, end)));
        open = next;
    }
    done.extend(open.into_iter().map(|(key, (start, end))| (key, start, end)));
    let x = |c: usize| -width / 2 + ((width as i128 * c as i128 + cols as i128 / 2) / cols as i128) as i64;
    let y = |r: usize| height / 2 - ((height as i128 * r as i128 + rows as i128 / 2) / rows as i128) as i64;
    let at = |x: i64, y: i64| centre + pt(x, y).rotated(angle);
    done.into_iter().filter_map(|((left, right), r0, r1)| {
        let (x0, x1, yt, yb) = (x(left), x(right), y(r0), y(r1));
        (x1 > x0 && yt > yb).then(|| Polygon::new(vec![at(x0, yb), at(x1, yb), at(x1, yt), at(x0, yt)]))
    }).collect()
}

/// The edges a `gr_..` or `fp_..` shape draws. `at` places its points.
pub(super) fn edges(n: &Node, at: &impl Fn(Xy) -> Point) -> Vec<Edge> {
    let what = n.head().and_then(|h| h.split_once('_')).map_or("", |(_, w)| w);
    match what {
        "line" => vec![Edge::Line { a: at(p2(n, "start")), b: at(p2(n, "end")) }],
        "rect" => rectangle(p2(n, "start"), p2(n, "end"), child_text(n, "radius").and_then(|r| r.parse().ok()).unwrap_or(0.0), at),
        "circle" => {
            let (c, e) = (p2(n, "center"), p2(n, "end"));
            vec![Edge::Arc { arc: Arc { centre: at(c), radius: mm((e.0 - c.0).hypot(e.1 - c.1)), start: 0.0, sweep: 360.0 } }]
        }
        "arc" => vec![arc_or_line(at, p2(n, "start"), p2(n, "mid"), p2(n, "end"))],
        "poly" => pts_edges(n, at, true),
        "curve" => curve(n, at),
        _ => vec![],
    }
}

/// The edges a shape draws on the board.
pub(crate) fn board_edges(n: &Node) -> Vec<Edge> {
    edges(n, &crate::import::fp)
}

/// Whether the shape is one that can be filled, and is.
fn solid(n: &Node) -> bool {
    filled(n) && !matches!(n.head(), Some("gr_line" | "fp_line" | "gr_arc" | "fp_arc" | "gr_curve" | "fp_curve"))
}

/// What the shape is on `layer`: its area when it is filled, else its lines. `grow` widens it.
fn drawn(n: &Node, layer: Layer, edges: &[Edge], grow: i64) -> Vec<Kind> {
    let width = mm(stroke_of(n).max(0.0));
    if solid(n) {
        let area = Polygon::new(super::outline::ring(edges));
        if area.outline.len() < 3 {
            return vec![];
        }
        return coppercraft_pour::grown(&area, width / 2 + grow).into_iter().map(|polygon| Kind::Region { layer, polygon, kind: RegionKind::Copper }).collect();
    }
    // A width of 0 is a hairline to KiCad.
    let width = if width == 0 { mm(0.1) } else { width } + 2 * grow;
    edges.iter().map(|e| match e {
        Edge::Line { a, b } => Kind::Track { layer, a: *a, b: *b, width },
        Edge::Arc { arc } => Kind::Arc { layer, arc: *arc, width },
    }).collect()
}

impl Cx<'_> {
    /// The mask opening a track or copper shape asks for: how far it reaches past the copper.
    pub fn mask_margin(&self, n: &Node) -> i64 {
        child_text(n, "solder_mask_margin").and_then(|m| m.parse().ok()).map_or(self.margins.mask, mm)
    }

    /// The items of one shape, which are pieces of the KiCad object `uuid`.
    pub fn shape(&mut self, n: &Node, frame: &Frame, uuid: &str, who: &str) -> Vec<Item> {
        let edges = edges(n, &|p| frame.local(p));
        let net = self.nets.of(n);
        match n.find("stroke").and_then(|s| child_text(s, "type")) {
            None | Some("solid" | "default") => {}
            Some(_) => self.notes.note("dashed and dotted lines are drawn solid", who),
        }
        if solid(n) && matches!(fill_type(n), "hatch" | "reverse_hatch" | "cross_hatch") {
            self.notes.note("a hatched shape is filled solid", who);
        }
        let layers = names(n);
        let copper = layers.iter().any(|l| l.ends_with(".Cu"));
        let mut out = vec![];
        for name in layers {
            let grow = if copper && name.ends_with(".Mask") { self.mask_margin(n) } else { 0 };
            let Some(layer) = self.layer(name) else {
                self.notes.note(&format!("shapes on the KiCad layer {name}, which has no layer here, are left out"), who);
                continue;
            };
            let kinds = drawn(n, frame.layer(layer), &edges, grow);
            if kinds.is_empty() {
                self.notes.note("a shape with no area or length is left out", who);
            }
            let net = net.filter(|_| layer.is_copper());
            out.extend(kinds.into_iter().map(|k| self.item(uuid, k, net)));
        }
        out
    }

    /// One item, a piece of the KiCad object `uuid`.
    pub fn item(&mut self, uuid: &str, kind: Kind, net: Option<NetId>) -> Item {
        let origin = self.origin(uuid);
        Item { id: self.project.new_id(), origin: Some(origin), net, kind }
    }
}
