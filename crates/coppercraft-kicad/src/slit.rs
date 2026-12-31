//! Copper with holes as the one ring KiCad stores.

use coppercraft_model::geom::{Point, Polygon};

/// One KiCad filled polygon from a fill piece: holes are joined to the outline by a zero-width
/// slit, the form KiCad itself stores. No slit crosses a hole: KiCad's rule check reads a ring
/// that crosses itself as copper where there is none.
pub fn bridged(poly: &Polygon) -> Vec<Point> {
    if poly.holes.iter().all(|h| h.len() < 3) {
        return poly.outline.clone();
    }
    let mut ring = coppercraft_model::geom::bridged(poly).0;
    ring.dedup();
    ring
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::pt;

    /// Whether two edges cross, not only meet.
    fn cross(a: [Point; 2], b: [Point; 2]) -> bool {
        let side = |l: [Point; 2], p: Point| (l[1] - l[0]).cross(p - l[0]).signum();
        side(a, b[0]) * side(a, b[1]) < 0 && side(b, a[0]) * side(b, a[1]) < 0
    }

    #[test]
    fn no_slit_crosses_a_hole() {
        // Holes in rows that are off each other: the nearest corners of two are often past a third.
        let hole = |k: i64| {
            let (x, y) = (1000 * (k % 20) + 500 + 370 * (k / 20 % 3), 450 * (k / 20) + 500);
            [(450, 0), (0, 150), (-450, 0), (0, -150)].map(|(dx, dy)| pt(x + dx, y + dy)).to_vec()
        };
        let outline = vec![pt(-500, 0), pt(22_000, 0), pt(22_000, 8000), pt(-500, 8000)];
        let poly = Polygon { outline, holes: (0..300).map(|k| hole(k * 7 % 300)).collect() };
        let ring = bridged(&poly);
        let edges: Vec<_> = (0..ring.len()).map(|i| [ring[i], ring[(i + 1) % ring.len()]]).collect();
        let crossed = edges.iter().enumerate().flat_map(|(i, &a)| edges[i + 1..].iter().filter(move |&&b| cross(a, b))).count();
        assert_eq!(crossed, 0);
        assert!(bridged(&Polygon { outline: vec![], holes: vec![hole(0)] }).is_empty());
    }

    #[test]
    fn a_hole_is_cut_out_whichever_way_it_runs() {
        let square = |a: i64, b: i64| vec![pt(a, a), pt(b, a), pt(b, b), pt(a, b)];
        let mut poly = Polygon { outline: square(0, 5000), holes: vec![square(1000, 2000)] };
        for _ in 0..2 {
            assert_eq!(Polygon::new(bridged(&poly)).area().abs(), 24e6);
            poly.holes[0].reverse();
        }
    }
}
