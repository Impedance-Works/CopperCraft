//! Geometry in integer nanometres. Every length in a design is an `i64` count of nanometres, so
//! Altium's 1/10000 mil (2.54 nm) and KiCad's nanometre both convert exactly and no edit drifts.
//! Angles are `f64` degrees, counter-clockwise, Y up (the document's own axes, not the screen's).

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Neg, Sub};

mod bridge;
pub use bridge::bridged;
mod rect_grid;
pub use rect_grid::RectGrid;

/// A length in nanometres.
pub type Coord = i64;

pub const NM_PER_MIL: Coord = 25_400;
pub const NM_PER_MM: Coord = 1_000_000;
/// Altium's internal unit: 1/10000 mil.
pub const NM_PER_ALTIUM: f64 = 2.54;

pub fn mil(v: f64) -> Coord {
    (v * NM_PER_MIL as f64).round() as Coord
}
pub fn mm(v: f64) -> Coord {
    (v * NM_PER_MM as f64).round() as Coord
}
pub fn to_mil(c: Coord) -> f64 {
    c as f64 / NM_PER_MIL as f64
}
pub fn to_mm(c: Coord) -> f64 {
    c as f64 / NM_PER_MM as f64
}
/// Altium 1/10000 mil units to nanometres. Exact for every multiple of 50 units (5 nm);
/// rounding elsewhere loses at most 1.27 nm, below any manufacturing grid.
pub fn from_altium(units: i64) -> Coord {
    (units as f64 * NM_PER_ALTIUM).round() as Coord
}
pub fn to_altium(c: Coord) -> i64 {
    (c as f64 / NM_PER_ALTIUM).round() as i64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: Coord,
    pub y: Coord,
}

pub const fn pt(x: Coord, y: Coord) -> Point {
    Point { x, y }
}

impl Point {
    pub const ZERO: Point = pt(0, 0);

    pub fn length(self) -> f64 {
        (self.x as f64).hypot(self.y as f64)
    }
    pub fn distance(self, o: Point) -> f64 {
        (self - o).length()
    }
    pub fn dot(self, o: Point) -> i128 {
        self.x as i128 * o.x as i128 + self.y as i128 * o.y as i128
    }
    pub fn cross(self, o: Point) -> i128 {
        self.x as i128 * o.y as i128 - self.y as i128 * o.x as i128
    }
    /// Rotate about the origin by `deg` (exact for multiples of 90).
    pub fn rotated(self, deg: f64) -> Point {
        match deg.rem_euclid(360.0) {
            0.0 => self,
            90.0 => pt(-self.y, self.x),
            180.0 => pt(-self.x, -self.y),
            270.0 => pt(self.y, -self.x),
            d => {
                let (s, c) = d.to_radians().sin_cos();
                let (x, y) = (self.x as f64, self.y as f64);
                pt((x * c - y * s).round() as Coord, (x * s + y * c).round() as Coord)
            }
        }
    }
    pub fn polar(centre: Point, radius: Coord, deg: f64) -> Point {
        let (s, c) = deg.to_radians().sin_cos();
        centre + pt((radius as f64 * c).round() as Coord, (radius as f64 * s).round() as Coord)
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        pt(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        pt(self.x - o.x, self.y - o.y)
    }
}
impl Neg for Point {
    type Output = Point;
    fn neg(self) -> Point {
        pt(-self.x, -self.y)
    }
}
impl Mul<i64> for Point {
    type Output = Point;
    fn mul(self, k: i64) -> Point {
        pt(self.x * k, self.y * k)
    }
}

/// An axis-aligned box; `EMPTY` grows to fit whatever is added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub min: Point,
    pub max: Point,
}

impl Rect {
    pub const EMPTY: Rect = Rect { min: pt(Coord::MAX, Coord::MAX), max: pt(Coord::MIN, Coord::MIN) };

    pub fn new(a: Point, b: Point) -> Rect {
        Rect { min: pt(a.x.min(b.x), a.y.min(b.y)), max: pt(a.x.max(b.x), a.y.max(b.y)) }
    }
    pub fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y
    }
    pub fn add(&mut self, p: Point) {
        self.min = pt(self.min.x.min(p.x), self.min.y.min(p.y));
        self.max = pt(self.max.x.max(p.x), self.max.y.max(p.y));
    }
    pub fn union(mut self, o: Rect) -> Rect {
        if !o.is_empty() {
            self.add(o.min);
            self.add(o.max);
        }
        self
    }
    pub fn inflate(self, d: Coord) -> Rect {
        Rect { min: self.min - pt(d, d), max: self.max + pt(d, d) }
    }
    pub fn width(&self) -> Coord {
        self.max.x - self.min.x
    }
    pub fn height(&self) -> Coord {
        self.max.y - self.min.y
    }
    pub fn centre(&self) -> Point {
        pt((self.min.x + self.max.x) / 2, (self.min.y + self.max.y) / 2)
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x && self.min.y <= o.max.y && o.min.y <= self.max.y
    }
}

impl FromIterator<Point> for Rect {
    fn from_iter<I: IntoIterator<Item = Point>>(it: I) -> Rect {
        let mut r = Rect::EMPTY;
        it.into_iter().for_each(|p| r.add(p));
        r
    }
}

/// Place a part: mirror about the Y axis first (if asked), then rotate, then move.
/// The order Altium and KiCad both use for symbols and footprints.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Placement {
    pub at: Point,
    /// Degrees, counter-clockwise.
    pub rotation: f64,
    /// Mirrored left to right (schematic) or placed on the bottom side (board).
    pub mirror: bool,
}

impl Placement {
    pub fn apply(&self, p: Point) -> Point {
        let p = if self.mirror { pt(-p.x, p.y) } else { p };
        p.rotated(self.rotation) + self.at
    }
    /// The inverse: a document point into the part's own frame.
    pub fn unapply(&self, p: Point) -> Point {
        let p = (p - self.at).rotated(-self.rotation);
        if self.mirror { pt(-p.x, p.y) } else { p }
    }
    /// An angle in the part's frame, as seen in the document.
    pub fn angle(&self, deg: f64) -> f64 {
        let d = if self.mirror { 180.0 - deg } else { deg };
        (d + self.rotation).rem_euclid(360.0)
    }
}

/// A footprint on a board, placed as Altium places it: on the bottom side (`mirror`) flipped top
/// to bottom in its own frame, then turned by `rotation` and moved to `at`. `rotation` is the
/// number Altium shows on either side.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct BoardPlacement {
    pub at: Point,
    /// Degrees, counter-clockwise, as Altium's rotation.
    pub rotation: f64,
    /// On the bottom side.
    pub mirror: bool,
}

impl BoardPlacement {
    /// The same transform as a [`Placement`] (mirror left to right, then rotate): a bottom part
    /// turns half round more.
    pub fn xf(&self) -> Placement {
        let rotation = if self.mirror { (self.rotation + 180.0).rem_euclid(360.0) } else { self.rotation };
        Placement { at: self.at, rotation, mirror: self.mirror }
    }
    /// The placement whose [`xf`](Self::xf) is `p`.
    pub fn from_xf(p: Placement) -> BoardPlacement {
        let rotation = if p.mirror { (p.rotation - 180.0).rem_euclid(360.0) } else { p.rotation };
        BoardPlacement { at: p.at, rotation, mirror: p.mirror }
    }
    pub fn apply(&self, p: Point) -> Point {
        self.xf().apply(p)
    }
    pub fn unapply(&self, p: Point) -> Point {
        self.xf().unapply(p)
    }
    /// An angle in the footprint's frame, as seen on the board.
    pub fn angle(&self, deg: f64) -> f64 {
        self.xf().angle(deg)
    }
}

/// A circular arc: centre, radius, start angle and a signed sweep (positive counter-clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Arc {
    pub centre: Point,
    pub radius: Coord,
    pub start: f64,
    pub sweep: f64,
}

impl Arc {
    /// From Altium/KiCad style start and end angles, drawn counter-clockwise from start to end.
    pub fn from_angles(centre: Point, radius: Coord, start: f64, end: f64) -> Arc {
        let mut sweep = (end - start).rem_euclid(360.0);
        // A full turn, which worked out from its start is often a hair over or under 360.
        if sweep.min(360.0 - sweep) < 1e-6 {
            sweep = 360.0;
        }
        Arc { centre, radius, start, sweep }
    }
    pub fn end_angle(&self) -> f64 {
        self.start + self.sweep
    }
    pub fn start_point(&self) -> Point {
        Point::polar(self.centre, self.radius, self.start)
    }
    pub fn end_point(&self) -> Point {
        Point::polar(self.centre, self.radius, self.end_angle())
    }
    pub fn mid_point(&self) -> Point {
        Point::polar(self.centre, self.radius, self.start + self.sweep / 2.0)
    }
    pub fn is_circle(&self) -> bool {
        self.sweep.abs() >= 360.0
    }
    /// Whether the arc is too short to have two ends: they round to the same point. A fab file
    /// would show it as a full circle.
    pub fn is_dot(&self) -> bool {
        self.sweep.abs() < 180.0 && self.start_point() == self.end_point()
    }
    /// Whether an angle lies within the swept range.
    pub fn covers(&self, deg: f64) -> bool {
        if self.is_circle() {
            return true;
        }
        let (a, s) = if self.sweep >= 0.0 { (self.start, self.sweep) } else { (self.start + self.sweep, -self.sweep) };
        (deg - a).rem_euclid(360.0) <= s
    }
    pub fn bbox(&self) -> Rect {
        let mut r: Rect = [self.start_point(), self.end_point()].into_iter().collect();
        for q in [0.0, 90.0, 180.0, 270.0] {
            if self.covers(q) {
                r.add(Point::polar(self.centre, self.radius, q));
            }
        }
        r
    }
    /// Points along the arc, no further apart than `max_err` from the true curve.
    pub fn flatten(&self, max_err: Coord) -> Vec<Point> {
        let r = self.radius.max(1) as f64;
        let step = 4.0 * ((max_err.max(1) as f64 / (2.0 * r)).min(0.5)).sqrt().asin().to_degrees();
        let n = ((self.sweep.abs() / step).ceil() as usize).max(2);
        (0..=n).map(|i| Point::polar(self.centre, self.radius, self.start + self.sweep * i as f64 / n as f64)).collect()
    }
}

/// A closed outline. Vertices run in either direction; the closing edge is implied.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Polygon {
    pub outline: Vec<Point>,
    pub holes: Vec<Vec<Point>>,
}

impl Polygon {
    pub fn new(outline: Vec<Point>) -> Polygon {
        Polygon { outline, holes: vec![] }
    }
    pub fn rect(r: Rect) -> Polygon {
        Polygon::new(vec![r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)])
    }
    pub fn bbox(&self) -> Rect {
        self.outline.iter().copied().collect()
    }
    /// Area in square nanometres, holes removed.
    pub fn area(&self) -> f64 {
        ring_area(&self.outline).abs() - self.holes.iter().map(|h| ring_area(h).abs()).sum::<f64>()
    }
    pub fn contains(&self, p: Point) -> bool {
        ring_contains(&self.outline, p) && !self.holes.iter().any(|h| ring_contains(h, p))
    }
}

/// Signed area (positive counter-clockwise).
pub fn ring_area(ring: &[Point]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].cross(ring[(i + 1) % n]) as f64).sum::<f64>() / 2.0
}

/// Convex hull, counter-clockwise, no collinear points.
pub fn convex_hull(mut p: Vec<Point>) -> Vec<Point> {
    p.sort_by_key(|q| (q.x, q.y));
    p.dedup();
    if p.len() < 3 {
        return p;
    }
    let mut h: Vec<Point> = Vec::with_capacity(p.len() * 2);
    let push = |h: &mut Vec<Point>, start: usize, q: Point| {
        while h.len() >= start + 2 && (h[h.len() - 1] - h[h.len() - 2]).cross(q - h[h.len() - 2]) <= 0 {
            h.pop();
        }
        h.push(q);
    };
    p.iter().for_each(|&q| push(&mut h, 0, q));
    h.pop();
    let start = h.len();
    p.iter().rev().for_each(|&q| push(&mut h, start, q));
    h.pop();
    h
}

/// Whether no ring through `points` can enclose anything: there are none, or all lie on one line.
/// Unlike a [`ring_area`] of 0, this is not so for a figure of eight.
pub fn on_one_line(points: &[Point]) -> bool {
    let Some((&a, rest)) = points.split_first() else { return true };
    let Some(&b) = rest.iter().find(|&&p| p != a) else { return true };
    rest.iter().all(|&p| (b - a).cross(p - a) == 0)
}

/// Even-odd point in ring test; points on an edge count as inside.
pub fn ring_contains(ring: &[Point], p: Point) -> bool {
    let n = ring.len();
    let mut inside = false;
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        if (a.y > p.y && b.y > p.y) || (a.y < p.y && b.y < p.y) {
            continue;
        }
        if distance_to_segment(p, a, b) == 0.0 {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x as f64 + (p.y - a.y) as f64 * (b.x - a.x) as f64 / (b.y - a.y) as f64;
            if (p.x as f64) < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// Shortest distance from `p` to the segment `a`-`b`.
pub fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let len2 = ab.dot(ab);
    if len2 == 0 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) as f64 / len2 as f64).clamp(0.0, 1.0);
    let q = (a.x as f64 + ab.x as f64 * t, a.y as f64 + ab.y as f64 * t);
    (p.x as f64 - q.0).hypot(p.y as f64 - q.1)
}

/// Shortest distance between segments `a`-`b` and `c`-`d` (0 when they cross).
pub fn segment_distance(a: Point, b: Point, c: Point, d: Point) -> f64 {
    if segments_cross(a, b, c, d) {
        return 0.0;
    }
    distance_to_segment(a, c, d).min(distance_to_segment(b, c, d)).min(distance_to_segment(c, a, b)).min(distance_to_segment(d, a, b))
}

fn segments_cross(a: Point, b: Point, c: Point, d: Point) -> bool {
    let o = |p: Point, q: Point, r: Point| (q - p).cross(r - p).signum();
    let (o1, o2, o3, o4) = (o(a, b, c), o(a, b, d), o(c, d, a), o(c, d, b));
    o1 != o2 && o3 != o4 && o1 != 0 && o2 != 0 && o3 != 0 && o4 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bottom part flips top to bottom and then turns by Altium's rotation.
    #[test]
    fn bottom_parts_flip_then_turn() {
        let b = BoardPlacement { at: pt(10, 20), rotation: 90.0, mirror: true };
        // (3, 1) flips to (3, -1), turns a quarter to (1, 3).
        assert_eq!(b.apply(pt(3, 1)), pt(11, 23));
        assert_eq!(b.unapply(pt(11, 23)), pt(3, 1));
        assert_eq!(b.angle(30.0), 60.0);
        assert_eq!(BoardPlacement::from_xf(b.xf()), b);
        let top = BoardPlacement { at: pt(0, 0), rotation: 90.0, mirror: false };
        assert_eq!(top.apply(pt(3, 1)), pt(-1, 3));
    }

    #[test]
    fn units_convert_exactly() {
        assert_eq!(mil(1.0), 25_400);
        assert_eq!(mm(1.0), 1_000_000);
        assert_eq!(from_altium(10_000), 25_400);
        assert_eq!(to_altium(from_altium(123_450)), 123_450);
        assert_eq!(to_mil(mil(12.5)), 12.5);
    }

    #[test]
    fn right_angle_rotation_is_exact() {
        let p = pt(mil(100.0), mil(30.0));
        assert_eq!(p.rotated(90.0), pt(-mil(30.0), mil(100.0)));
        assert_eq!(p.rotated(-90.0), p.rotated(270.0));
        assert_eq!(p.rotated(360.0), p);
    }

    #[test]
    fn placement_round_trips() {
        let pl = Placement { at: pt(1000, 2000), rotation: 90.0, mirror: true };
        let p = pt(300, -70);
        assert_eq!(pl.unapply(pl.apply(p)), p);
        assert_eq!(pl.apply(pt(10, 0)), pt(1000, 2000 - 10));
    }

    #[test]
    fn arcs() {
        let a = Arc::from_angles(Point::ZERO, 1000, 0.0, 90.0);
        assert_eq!(a.start_point(), pt(1000, 0));
        assert_eq!(a.end_point(), pt(0, 1000));
        assert_eq!(a.bbox(), Rect::new(pt(0, 0), pt(1000, 1000)));
        let wrap = Arc::from_angles(Point::ZERO, 1000, 270.0, 90.0);
        assert_eq!(wrap.sweep, 180.0);
        assert!(wrap.covers(0.0) && !wrap.covers(180.0));
        assert!(Arc::from_angles(Point::ZERO, 5, 0.0, 360.0).is_circle());
        // A full turn a hair long or short, as worked out angles are.
        for off in [-1e-9, -6e-14, 6e-14, 1e-9] {
            assert!(Arc::from_angles(Point::ZERO, 5, 0.000_056_6, 360.000_056_6 + off).is_circle(), "{off}");
        }
        assert!(Arc::from_angles(Point::ZERO, 5, 175.761_731_291_733_6, 175.761_731_291_733_6 + 360.0).is_circle());
        assert!(!Arc::from_angles(Point::ZERO, 5, 0.0, 359.999).is_circle());
        let pts = a.flatten(10);
        assert!(pts.iter().all(|p| (p.length() - 1000.0).abs() < 2.0));
    }

    #[test]
    fn flatten_stays_within_max_err() {
        let r = 100_000_000;
        let a = Arc::from_angles(Point::ZERO, r, 0.0, 360.0);
        let pts = a.flatten(400);
        assert!(pts.len() > 720, "needs more than 720 chords to stay within 400 nm: {}", pts.len());
        for w in pts.windows(2) {
            let mid = ((w[0].x as f64 + w[1].x as f64) / 2.0, (w[0].y as f64 + w[1].y as f64) / 2.0);
            let sag = r as f64 - mid.0.hypot(mid.1);
            assert!(sag.abs() <= 402.0, "chord strays {sag} nm from the circle, more than max_err");
        }
    }

    #[test]
    fn polygons() {
        let mut sq = Polygon::rect(Rect::new(pt(0, 0), pt(10, 10)));
        assert_eq!(sq.area(), 100.0);
        assert!(sq.contains(pt(5, 5)) && sq.contains(pt(0, 5)) && !sq.contains(pt(11, 5)));
        sq.holes.push(vec![pt(4, 4), pt(6, 4), pt(6, 6), pt(4, 6)]);
        assert_eq!(sq.area(), 96.0);
        assert!(!sq.contains(pt(5, 5)));
    }

    #[test]
    fn hull_of_a_square_and_inner_point_is_the_square() {
        let h = convex_hull(vec![pt(0, 0), pt(10, 0), pt(10, 10), pt(0, 10), pt(5, 5)]);
        assert_eq!(h.len(), 4);
        assert!(ring_area(&h) > 0.0);
    }

    #[test]
    fn hull_drops_doubles_and_edge_points() {
        let h = convex_hull(vec![pt(10, 10), pt(0, 0), pt(10, 0), pt(0, 10), pt(5, 5), pt(10, 10), pt(5, 0)]);
        assert_eq!(h, vec![pt(0, 0), pt(10, 0), pt(10, 10), pt(0, 10)]);
    }

    #[test]
    fn distances() {
        assert_eq!(distance_to_segment(pt(5, 5), pt(0, 0), pt(10, 0)), 5.0);
        assert_eq!(segment_distance(pt(0, 0), pt(10, 10), pt(0, 10), pt(10, 0)), 0.0);
        assert_eq!(segment_distance(pt(0, 0), pt(10, 0), pt(0, 3), pt(10, 3)), 3.0);
    }

    #[test]
    fn serde_is_plain() {
        assert_eq!(serde_json::to_string(&pt(1, -2)).unwrap(), r#"{"x":1,"y":-2}"#);
    }
}
