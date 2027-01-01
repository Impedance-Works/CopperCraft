//! Flat contours on i_overlay's i64 engine (nanometres), shared by the 3D view and pours.

use coppercraft_geom::Point;
use i_overlay::i_float::int::point::IntPoint;

pub type Ip = IntPoint<i64>;
pub type Contour = Vec<Ip>;
pub type Shape = Vec<Contour>;
pub type Shapes = Vec<Shape>;

pub fn ip(p: Point) -> Ip {
    IntPoint::new(p.x, p.y)
}

pub fn ipf(x: f64, y: f64) -> Ip {
    IntPoint::new(x.round() as i64, y.round() as i64)
}

pub fn signed_area(c: &[Ip]) -> f64 {
    let mut a = 0.0;
    for i in 0..c.len() {
        let (p, q) = (c[i], c[(i + 1) % c.len()]);
        a += p.x as f64 * q.y as f64 - q.x as f64 * p.y as f64;
    }
    a / 2.0
}

/// Turn a contour to wind counter-clockwise (`ccw`) or clockwise.
pub fn rewind(c: &mut Contour, ccw: bool) {
    if (signed_area(c) > 0.0) != ccw {
        c.reverse();
    }
}

/// A ring wound counter-clockwise (`ccw`) or clockwise.
pub fn ring(pts: &[Point], ccw: bool) -> Contour {
    let mut c: Contour = pts.iter().map(|p| ip(*p)).collect();
    rewind(&mut c, ccw);
    c
}
