//! What Measure Distance snaps to: the exact centres, ends and corners of what is on the board,
//! else the nearest point of an edge. Which kinds of object count comes from the snap options
//! (`board_props::Snap::kinds`), the same ones the placement tools read.

use super::board_props::{SNAP_KINDS, Snap};
use super::sel_filter::on;
use crate::view;
use coppercraft_model::geom::{Arc, Coord, Point, pt};
use coppercraft_model::pcb;

/// A snapped point and what it is on, for the label beside the cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub at: Point,
    pub what: String,
}

type Best = Option<(f64, Point, String)>;

/// A circle holding everything of `kind` that can be snapped to, or `None` if nothing of it can.
/// Cheap, so that what is out of reach is left out before any detailed work.
fn extent(kind: &pcb::Kind) -> Option<(Point, f64)> {
    let mid = |a: Point, b: Point| pt((a.x + b.x) / 2, (a.y + b.y) / 2);
    let points = |pts: &[Point]| pts.first().map(|c| (*c, pts.iter().map(|p| c.distance(*p)).fold(0.0, f64::max)));
    Some(match kind {
        // The sum of the sides is at least the diagonal, whatever the angle.
        pcb::Kind::Pad(p) => {
            let side = |s: Point| s.x + s.y;
            let size = side(p.size).max(p.bottom.map_or(0, |b| side(b.1))).max(p.mid.map_or(0, |m| side(m.1)));
            (p.at, (size + p.hole.as_ref().map_or(0, |h| h.diameter + h.slot.unwrap_or(0))) as f64)
        }
        pcb::Kind::Via(v) => (v.at, v.diameter.max(v.hole) as f64),
        pcb::Kind::Track { a, b, width, .. } => (mid(*a, *b), a.distance(*b) / 2.0 + *width as f64),
        pcb::Kind::Arc { arc, width, .. } => (arc.centre, (arc.radius + *width) as f64),
        pcb::Kind::Fill { a, b, .. } => (mid(*a, *b), ((b.x - a.x).abs() + (b.y - a.y).abs()) as f64),
        pcb::Kind::Region { polygon, .. } => points(&polygon.outline)?,
        pcb::Kind::Pour(p) => points(&p.outline)?,
        _ => return None,
    })
}

struct Search {
    raw: Point,
    reach: f64,
    /// The nearest centre, end or corner; points beat edges.
    point: Best,
    edge: Best,
    /// The centre of a pad or via the cursor is inside, when nothing is closer.
    body: Best,
}

fn offer(slot: &mut Best, d: f64, at: Point, name: &str, part: &str) {
    if slot.as_ref().is_none_or(|b| d < b.0) {
        *slot = Some((d, at, format!("{name} {part}")));
    }
}

impl Search {
    fn point(&mut self, at: Point, name: &str, part: &str) {
        let d = self.raw.distance(at);
        if d <= self.reach {
            offer(&mut self.point, d, at, name, part);
        }
    }

    fn body(&mut self, at: Point, inside: bool, name: &str) {
        if inside {
            offer(&mut self.body, self.raw.distance(at), at, name, "centre");
        }
    }

    fn segment(&mut self, a: Point, b: Point, name: &str, part: &str) {
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let l2 = dx * dx + dy * dy;
        if l2 == 0.0 {
            return;
        }
        let t = (((self.raw.x - a.x) as f64 * dx + (self.raw.y - a.y) as f64 * dy) / l2).clamp(0.0, 1.0);
        let at = pt(a.x + (dx * t).round() as Coord, a.y + (dy * t).round() as Coord);
        let d = self.raw.distance(at);
        if d <= self.reach {
            offer(&mut self.edge, d, at, name, part);
        }
    }

    fn circle(&mut self, c: Point, r: Coord, name: &str, part: &str) {
        let len = self.raw.distance(c);
        let d = (len - r as f64).abs();
        if len > 0.0 && d <= self.reach {
            let k = r as f64 / len;
            offer(&mut self.edge, d, c + pt(((self.raw.x - c.x) as f64 * k).round() as Coord, ((self.raw.y - c.y) as f64 * k).round() as Coord), name, part);
        }
    }

    /// The segments of a closed or open run of points, and each point as a corner.
    fn run(&mut self, pts: &[Point], closed: bool, name: &str) {
        for (i, a) in pts.iter().enumerate() {
            self.point(*a, name, "corner");
            if let Some(b) = pts.get(i + 1).or_else(|| pts.first().filter(|_| closed)) {
                self.segment(*a, *b, name, "edge");
            }
        }
    }

    fn arc(&mut self, arc: &Arc, width: Coord, name: &str) {
        self.point(arc.centre, name, "centre");
        self.point(arc.start_point(), name, "end");
        self.point(arc.end_point(), name, "end");
        self.point(arc.mid_point(), name, "midpoint");
        for (radius, part) in [(arc.radius, "centre line"), (arc.radius - width / 2, "edge"), (arc.radius + width / 2, "edge")] {
            if radius > 0 {
                for w in (Arc { radius, ..*arc }).flatten(1_000).windows(2) {
                    self.segment(w[0], w[1], name, part);
                }
            }
        }
    }

    fn pad(&mut self, pad: &pcb::Pad, name: &str) {
        let half = pad.size.x.max(pad.size.y) / 2;
        self.point(pad.at, name, "centre");
        let ring = coppercraft_render::pad_outline(pad.at, pad.angle, pad.shape, pad.size);
        self.body(pad.at, coppercraft_model::outline::contains(&ring, self.raw), name);
        if self.raw.distance(pad.at) > half as f64 * 1.5 + self.reach {
            return;
        }
        if pad.shape == pcb::PadShape::Round && pad.size.x == pad.size.y {
            self.circle(pad.at, half, name, "edge");
        } else if matches!(pad.shape, pcb::PadShape::Rect | pcb::PadShape::Octagon) {
            self.run(&ring, true, name);
        } else {
            // Rounded outlines have no corners to speak of, only edges.
            for (i, a) in ring.iter().enumerate() {
                self.segment(*a, ring[(i + 1) % ring.len()], name, "edge");
            }
        }
        let Some(hole) = &pad.hole else { return };
        match hole.slot.filter(|s| *s > hole.diameter) {
            Some(slot) => {
                let (s, c) = pad.angle.to_radians().sin_cos();
                let k = (slot - hole.diameter) as f64 / 2.0;
                let off = pt((c * k).round() as Coord, (s * k).round() as Coord);
                self.point(pad.at + off, name, "slot end");
                self.point(pad.at - off, name, "slot end");
            }
            None => self.circle(pad.at, hole.diameter / 2, name, "hole edge"),
        }
    }

    fn item(&mut self, kind: &pcb::Kind, pad_name: &dyn Fn(&pcb::Pad) -> String, kinds: u16, seen: &dyn Fn(pcb::Layer) -> bool) {
        if extent(kind).is_none_or(|(c, r)| self.raw.distance(c) > r + self.reach) {
            return;
        }
        let wants = |name: &str| SNAP_KINDS.iter().position(|k| *k == name).is_some_and(|i| on(kinds, i));
        match kind {
            pcb::Kind::Pad(pad) if wants("Pads") && seen(pad.layer) => self.pad(pad, &pad_name(pad)),
            pcb::Kind::Via(v) if wants("Vias") && seen(pcb::Layer::MultiLayer) => {
                self.point(v.at, "Via", "centre");
                self.body(v.at, self.raw.distance(v.at) <= (v.diameter / 2) as f64, "Via");
                self.circle(v.at, v.diameter / 2, "Via", "edge");
                self.circle(v.at, v.hole / 2, "Via", "hole edge");
            }
            pcb::Kind::Track { layer, a, b, width } if wants("Tracks") && seen(*layer) => {
                self.point(*a, "Track", "end");
                self.point(*b, "Track", "end");
                self.point(pt((a.x + b.x) / 2, (a.y + b.y) / 2), "Track", "midpoint");
                self.segment(*a, *b, "Track", "centre line");
                let len = a.distance(*b);
                if len > 0.0 {
                    let k = *width as f64 / 2.0 / len;
                    let n = pt((-(b.y - a.y) as f64 * k).round() as Coord, ((b.x - a.x) as f64 * k).round() as Coord);
                    self.segment(*a + n, *b + n, "Track", "edge");
                    self.segment(*a - n, *b - n, "Track", "edge");
                }
            }
            pcb::Kind::Arc { layer, arc, width } if wants("Arcs") && seen(*layer) => self.arc(arc, *width, "Arc"),
            pcb::Kind::Fill { layer, a, b, angle } if wants("Fills") && seen(*layer) => {
                let c = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
                let size = pt((b.x - a.x).abs(), (b.y - a.y).abs());
                self.point(c, "Fill", "centre");
                self.run(&coppercraft_render::pad_outline(c, *angle, pcb::PadShape::Rect, size), true, "Fill");
            }
            pcb::Kind::Region { layer, polygon, .. } if wants("Regions") && seen(*layer) => {
                self.run(&polygon.outline, true, "Region");
                polygon.holes.iter().for_each(|h| self.run(h, true, "Region"));
            }
            pcb::Kind::Pour(p) if wants("Polygons") && seen(p.layer) => self.run(&p.outline, true, "Polygon"),
            _ => {}
        }
    }
}

/// What `raw` snaps to on `b`: a centre, end or corner within the snap distance (or the pick
/// tolerance), else the nearest edge within it, else the pad or via the cursor is inside. Nothing
/// with Snap To Objects off; layers that are not `seen` are left out. A pad is as the `active` layer has it.
pub fn find(b: &pcb::Board, raw: Point, tol: Coord, o: &Snap, active: Option<pcb::Layer>, seen: &dyn Fn(pcb::Layer) -> bool) -> Option<Hit> {
    if !o.objects {
        return None;
    }
    let wants = |name: &str| SNAP_KINDS.iter().position(|k| *k == name).is_some_and(|i| on(o.kinds, i));
    let mut s = Search { raw, reach: tol.max(o.distance) as f64, point: None, edge: None, body: None };
    let (flip, side) = (b.flip(), view::PadSide::of(b, active));
    for c in &b.components {
        // A placement only moves, turns and mirrors, so distances from the footprint's origin hold.
        let radius = c.footprint.items.iter().filter_map(|i| extent(&i.kind)).map(|(at, r)| pt(0, 0).distance(at) + r).fold(0.0, f64::max);
        if raw.distance(c.placement.at) > radius + s.reach {
            continue;
        }
        let name = |p: &pcb::Pad| format!("{}.{}", c.designator, p.name);
        let mut there = false;
        for kind in coppercraft_render::placed(c, flip) {
            there |= seen(view::layer_of(&kind));
            s.item(&side.see(&kind), &name, o.kinds, seen);
        }
        if there && wants("Components") {
            s.point(c.placement.at, &c.designator, "origin");
        }
    }
    for i in &b.items {
        s.item(&side.see(&i.kind), &|p| format!("Pad {}", p.name), o.kinds, seen);
    }
    if wants("Board Outline") {
        for edge in b.outline.iter().chain(b.cutouts.iter().flatten()) {
            match edge {
                pcb::Edge::Line { a, b } => {
                    s.point(*a, "Board", "corner");
                    s.point(*b, "Board", "corner");
                    s.segment(*a, *b, "Board", "edge");
                }
                pcb::Edge::Arc { arc } => s.arc(arc, 0, "Board"),
            }
        }
    }
    s.point.or(s.edge).or(s.body).map(|(_, at, what)| Hit { at, what })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;
    use crate::shell::board_props::ALL_KINDS;
    use serde_json::json;

    const MM: Coord = 1_000_000;

    fn options() -> Snap {
        Snap { grids: true, axes: false, objects: true, distance: 203_200, axis_range: 508_000, kinds: ALL_KINDS }
    }

    /// A 20 mm board with a via at (5,5), a track from (8,2) to (12,2) and R1 at (10,10).
    fn board() -> pcb::Board {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": [0, 0], "b": [20 * MM, 20 * MM]})).unwrap();
        s.run("pcb.place.via", json!({"board": 0, "at": [5 * MM, 5 * MM], "diameter": "1mm", "hole": "0.5mm"})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [10 * MM, 10 * MM], "designator": "R1"})).unwrap();
        let mut b = (*s.project.boards[0]).clone();
        b.items.push(pcb::Item { id: coppercraft_model::Id(999), origin: None, net: None, kind: pcb::Kind::Track { layer: pcb::Layer::Copper(0), a: pt(8 * MM, 2 * MM), b: pt(12 * MM, 2 * MM), width: MM / 2 } }.into());
        b
    }

    fn hit(b: &pcb::Board, x: Coord, y: Coord, o: &Snap) -> Option<(Point, String)> {
        find(b, pt(x, y), 0, o, None, &|_| true).map(|h| (h.at, h.what))
    }

    #[test]
    fn measure_snaps_to_exact_points_and_edges() {
        let (b, o) = (board(), options());
        let is = |x, y, at: Point, what: &str| assert_eq!(hit(&b, x, y, &o), Some((at, what.to_string())));
        is(5 * MM + 90_000, 5 * MM - 60_000, pt(5 * MM, 5 * MM), "Via centre");
        is(5 * MM + 550_000, 5 * MM, pt(5 * MM + 500_000, 5 * MM), "Via edge");
        is(8 * MM + 50_000, 2 * MM + 50_000, pt(8 * MM, 2 * MM), "Track end");
        is(10 * MM + 40_000, 2 * MM + 10_000, pt(10 * MM, 2 * MM), "Track midpoint");
        is(9 * MM, 2 * MM + 290_000, pt(9 * MM, 2 * MM + 250_000), "Track edge");
        is(50_000, -30_000, pt(0, 0), "Board corner");
        is(7 * MM, 20 * MM + 100_000, pt(7 * MM, 20 * MM), "Board edge");
        is(10 * MM + 20_000, 10 * MM + 20_000, pt(10 * MM, 10 * MM), "R1 origin");
        let pad = coppercraft_render::placed(&b.components[0], 2usize).into_iter().find_map(|k| if let pcb::Kind::Pad(p) = k { Some(p) } else { None }).unwrap();
        let name = format!("R1.{}", pad.name);
        is(pad.at.x + 30_000, pad.at.y, pad.at, &format!("{name} centre"));
        let h = find(&b, pt(pad.at.x, pad.at.y + pad.size.y / 2 + 40_000), 0, &o, None, &|_| true).unwrap();
        assert_eq!((h.at.y, h.what), (pad.at.y + pad.size.y / 2, format!("{name} edge")));
        assert_eq!(hit(&b, 15 * MM, 15 * MM, &o), None, "bare board");
    }

    #[test]
    fn an_elongated_pad_body_does_not_reach_past_its_short_side() {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.outline.rect", json!({"a": ["0mm", "0mm"], "b": ["20mm", "20mm"]})).unwrap();
        s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"], "size": ["4mm", "1mm"], "shape": "rect"})).unwrap();
        let b = (*s.project.boards[0]).clone();
        let o = options();
        assert_eq!(hit(&b, 10 * MM, 11 * MM, &o), None, "0.5 mm above a 1 mm tall pad is outside it");
        assert_eq!(hit(&b, 10 * MM + 1 * MM, 10 * MM, &o), Some((pt(10 * MM, 10 * MM), "Pad 1 centre".into())), "a point inside it still snaps to its centre");
    }

    #[test]
    fn snap_options_choose_what_measure_snaps_to() {
        let b = board();
        let near = (5 * MM + 50_000, 5 * MM);
        let without = |name: &str| Snap { kinds: ALL_KINDS & !(1 << SNAP_KINDS.iter().position(|k| *k == name).unwrap()), ..options() };
        assert_eq!(hit(&b, near.0, near.1, &without("Vias")), None);
        assert_eq!(hit(&b, near.0, near.1, &Snap { objects: false, ..options() }), None);
        assert_eq!(hit(&b, 50_000, 0, &without("Board Outline")), None);
        let hidden = find(&b, pt(8 * MM, 2 * MM), 0, &options(), None, &|l| l != pcb::Layer::Copper(0));
        assert_eq!(hidden, None, "a hidden layer is not snapped to");
        // The placement tools read the same choice.
        assert!(options().object(&b, pt(near.0, near.1), 0, &|_| true).is_some());
        assert_eq!(without("Vias").object(&b, pt(near.0, near.1), 0, &|_| true), None);
    }

    #[test]
    fn a_pad_bigger_on_the_bottom_is_measured_from_the_bottom() {
        let mut s = coppercraft_engine::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": [10 * MM, 10 * MM], "designator": "R1"})).unwrap();
        let mut b = (*s.project.boards[0]).clone();
        let mut pad = b.components[0].footprint.items.iter().find(|i| matches!(&i.kind, pcb::Kind::Pad(_))).unwrap().clone();
        if let pcb::Kind::Pad(p) = &mut pad.kind {
            (p.name, p.at, p.shape, p.size, p.bottom, p.mid, p.hole) = ("1".into(), pt(0, 0), pcb::PadShape::Round, pt(MM / 2, MM / 2), Some((pcb::PadShape::Round, pt(4 * MM, 4 * MM))), None, None);
        }
        b.components[0].footprint.items = vec![pad];
        let hit = find(&b, pt(10 * MM + 1_900_000, 10 * MM), 0, &options(), Some(pcb::Layer::Copper(1)), &|_| true);
        assert_eq!(hit.map(|h| (h.at, h.what)), Some((pt(10 * MM + 2 * MM, 10 * MM), "R1.1 edge".into())), "the bottom pad reaches past the top one");
    }

    #[test]
    fn two_clicks_measure_between_the_snapped_points() {
        let mut shell = Shell::new(&egui::Context::default(), None);
        shell.active = shell.docs.iter().position(|d| d.kind == crate::shell::DocKind::Pcb).unwrap();
        for at in [[5 * MM, 5 * MM], [15 * MM, 5 * MM]] {
            shell.session.run("pcb.place.via", json!({"board": 0, "at": at, "diameter": "1mm", "hole": "0.5mm"})).unwrap();
        }
        shell.dispatch("reports.measure_distance");
        assert!(shell.measure_click(pt(5 * MM + 110_000, 5 * MM + 70_000), 0));
        assert!(shell.measure_click(pt(15 * MM - 90_000, 5 * MM - 80_000), 0));
        assert_eq!(shell.measured(), Some((pt(5 * MM, 5 * MM), pt(15 * MM, 5 * MM))));
    }
}
