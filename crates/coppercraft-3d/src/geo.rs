//! Flat shapes on i_overlay's i64 engine (nanometres), and their triangulation into meshes in
//! millimetres.

use cad_mesh::Mesh;
use cad_values::Vec3;
use coppercraft_geom::{Coord, Point};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;

pub use coppercraft_shapes::overlay::{Contour, Ip, Shape, Shapes, ip, ipf, rewind, ring, signed_area};

/// Point count below which subdividing a planar polygon is unnecessary.
pub const FACE_REGION_VERTICES: usize = 2_048;

/// Visit disjoint regions of a polygon for display tessellation. The subject's
/// outer contour and holes must have opposite winding. Clipping is in integer nm.
pub fn face_regions(shape: &Shape, mut visit: impl FnMut(&Shape)) {
    visit_region(shape, 5, &mut visit);
}

fn visit_region(shape: &Shape, splits_left: u8, visit: &mut impl FnMut(&Shape)) {
    let vertices: usize = shape.iter().map(Vec::len).sum();
    if vertices <= FACE_REGION_VERTICES || splits_left == 0 {
        visit(shape);
        return;
    }

    let bounds: coppercraft_geom::Rect = shape.iter().flatten().map(|p| Point { x: p.x, y: p.y }).collect();
    let (lo, hi) = (bounds.min, bounds.max);
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    if width <= 1 || height <= 1 {
        visit(shape);
        return;
    }
    let mut halves = [(lo, hi); 2];
    if width >= height {
        let mid = lo.x + width / 2;
        halves[0].1.x = mid;
        halves[1].0.x = mid;
    } else {
        let mid = lo.y + height / 2;
        halves[0].1.y = mid;
        halves[1].0.y = mid;
    }
    let parts = halves.map(|(a, b)| {
        let clip = [ip(a), Ip::new(b.x, a.y), ip(b), Ip::new(a.x, b.y)];
        let mut overlay = Overlay::<i64>::new(vertices + clip.len());
        for contour in shape {
            overlay.add_contour(contour, ShapeType::Subject);
        }
        overlay.add_contour(&clip, ShapeType::Clip);
        overlay.overlay(OverlayRule::Intersect, FillRule::NonZero)
    });
    for part in parts.iter().flatten() {
        visit_region(part, splits_left - 1, visit);
    }
}

/// How far a flattened arc may stray from the true one: 10 um.
pub const TOL: f64 = 10_000.0;

/// A polygon with holes: outline counter-clockwise, holes clockwise.
pub fn polygon(outline: &[Point], holes: &[Vec<Point>], out: &mut Vec<Contour>) {
    if outline.len() < 3 {
        return;
    }
    out.push(ring(outline, true));
    out.extend(holes.iter().filter(|h| h.len() > 2).map(|h| ring(h, false)));
}

fn segments_with(r: f64, sweep: f64, tol: f64) -> usize {
    let step = 2.0 * (1.0 - (tol / r.max(1.0)).min(1.0)).acos();
    ((sweep / step.max(1e-3)).ceil() as usize).clamp(8, 96)
}

fn segments(r: f64, sweep: f64) -> usize {
    segments_with(r, sweep, TOL)
}

/// Larger holes are drawn to 1 um, so they stay round when zoomed in, while holes the size of
/// small vias keep their old sides and a board full of vias no more triangles than before.
fn hole_segments(r: f64, sweep: f64) -> usize {
    segments_with(r, sweep, if r > 150_000.0 { 1_000.0 } else { TOL })
}

fn round(c: (f64, f64), r: f64, n: usize) -> Contour {
    (0..n).map(|i| {
        let a = std::f64::consts::TAU * i as f64 / n as f64;
        ipf(c.0 + r * a.cos(), c.1 + r * a.sin())
    }).collect()
}

pub fn circle(c: (f64, f64), r: f64) -> Contour {
    round(c, r, segments(r, std::f64::consts::TAU))
}

/// A drilled round hole, like [`circle`] but finer on holes bigger than a small via.
pub fn hole_circle(c: (f64, f64), r: f64) -> Contour {
    round(c, r, hole_segments(r, std::f64::consts::TAU))
}

/// Every point within `r` of segment `a`..`b`, as a round-ended stadium.
pub fn capsule(a: Point, b: Point, r: f64, out: &mut Vec<Contour>) {
    capsule_with(a, b, r, out, segments);
}

/// A drilled slot, like [`capsule`] but finer on slots bigger than a small via.
pub fn hole_capsule(a: Point, b: Point, r: f64, out: &mut Vec<Contour>) {
    capsule_with(a, b, r, out, hole_segments);
}

fn capsule_with(a: Point, b: Point, r: f64, out: &mut Vec<Contour>, sides: fn(f64, f64) -> usize) {
    if r <= 0.0 {
        return;
    }
    let (a, b) = ((a.x as f64, a.y as f64), (b.x as f64, b.y as f64));
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let n = sides(r, std::f64::consts::PI);
    if dx.hypot(dy) < 1.0 {
        out.push(round(a, r, sides(r, std::f64::consts::TAU)));
        return;
    }
    let base = dy.atan2(dx) + std::f64::consts::FRAC_PI_2;
    let mut c = Vec::with_capacity(2 * n + 2);
    for (o, off) in [(b, -std::f64::consts::PI), (a, 0.0)] {
        for i in 0..=n {
            let t = base + off + std::f64::consts::PI * i as f64 / n as f64;
            c.push(ipf(o.0 + r * t.cos(), o.1 + r * t.sin()));
        }
    }
    out.push(c);
}

/// Loose contours resolved into shapes (non-zero winding).
pub fn union(contours: &[Contour]) -> Shapes {
    if contours.is_empty() {
        return vec![];
    }
    let mut o: Overlay<i64> = Overlay::new(contours.iter().map(Vec::len).sum());
    for c in contours {
        o.add_contour(c, ShapeType::Subject);
    }
    o.overlay(OverlayRule::Subject, FillRule::NonZero)
}

pub fn op(a: &Shapes, b: &Shapes, rule: OverlayRule) -> Shapes {
    if b.is_empty() {
        return if rule == OverlayRule::Intersect { vec![] } else { a.clone() };
    }
    if a.is_empty() {
        return if rule == OverlayRule::Union { b.clone() } else { vec![] };
    }
    Overlay::from_subj_and_clip(a, b).overlay(rule, FillRule::NonZero)
}

pub fn minus(a: &Shapes, b: &Shapes) -> Shapes {
    op(a, b, OverlayRule::Difference)
}

pub fn and(a: &Shapes, b: &Shapes) -> Shapes {
    op(a, b, OverlayRule::Intersect)
}

pub fn mm(c: Coord) -> f64 {
    c as f64 / 1e6
}

fn v(p: Ip, z: f64) -> Vec3 {
    Vec3::new(p.x as f64 / 1e6, p.y as f64 / 1e6, z)
}

/// A mesh being built a face at a time. Each face has vertices of its own, so edges between faces
/// stay sharp under the renderer's smooth shading.
#[derive(Default)]
pub struct Builder {
    pub mesh: Mesh,
}

impl Builder {
    fn vertex(&mut self, p: Vec3, n: Vec3) -> u32 {
        self.mesh.positions.push(p);
        self.mesh.normals.push(n);
        (self.mesh.positions.len() - 1) as u32
    }

    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, n: Vec3) {
        let t = [self.vertex(a, n), self.vertex(b, n), self.vertex(c, n)];
        self.mesh.triangles.push(t);
        self.mesh.tri_face.push(0);
    }

    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, n: Vec3) {
        let i = [self.vertex(a, n), self.vertex(b, n), self.vertex(c, n), self.vertex(d, n)];
        self.mesh.triangles.extend([[i[0], i[1], i[2]], [i[0], i[2], i[3]]]);
        self.mesh.tri_face.extend([0, 0]);
    }

    /// The shapes filled flat at height `z`, facing up or down.
    pub fn flat(&mut self, shapes: &[Shape], z: f64, up: bool) {
        let n = if up { Vec3::Z } else { Vec3::new(0.0, 0.0, -1.0) };
        for shape in shapes {
            let mut flat = vec![];
            let mut starts = vec![];
            let mut pts = vec![];
            for (i, c) in shape.iter().enumerate() {
                if i > 0 {
                    starts.push(pts.len());
                }
                for p in c {
                    flat.extend([p.x as f64 / 1e6, p.y as f64 / 1e6]);
                    pts.push(*p);
                }
            }
            let Ok(idx) = earcutr::earcut(&flat, &starts, 2) else { continue };
            let base = self.mesh.positions.len() as u32;
            for p in &pts {
                self.vertex(v(*p, z), n);
            }
            for t in idx.chunks_exact(3) {
                let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
                let ccw = (b.x - a.x) as f64 * (c.y - a.y) as f64 - (b.y - a.y) as f64 * (c.x - a.x) as f64 > 0.0;
                let [i, j, k] = [t[0], t[1], t[2]].map(|i| base + i as u32);
                self.mesh.triangles.push(if ccw == up { [i, j, k] } else { [i, k, j] });
                self.mesh.tri_face.push(0);
            }
        }
    }

    /// Draw a planar face without bridging all the holes of a large polygon at once.
    pub(crate) fn subdivided_face(&mut self, shapes: &Shapes, z: f64, up: bool) {
        for shape in shapes {
            face_regions(shape, |part| self.flat(std::slice::from_ref(part), z, up));
        }
    }

    /// Upright walls from `z0` to `z1` around every contour of the shapes, facing out of the
    /// material (into a hole for a hole's contour).
    pub fn walls(&mut self, shapes: &Shapes, z0: f64, z1: f64) {
        self.walls_but(shapes, z0, z1, |_, _| false);
    }

    fn walls_but(&mut self, shapes: &Shapes, z0: f64, z1: f64, skip: impl Fn(Ip, Ip) -> bool) {
        for shape in shapes {
            for (i, c) in shape.iter().enumerate() {
                let mut c = c.clone();
                rewind(&mut c, i == 0);
                self.ring_wall_but(&c, z0, z1, &skip);
            }
        }
    }

    /// A wall along a ring with the material on its left.
    pub fn ring_wall(&mut self, c: &[Ip], z0: f64, z1: f64) {
        self.ring_wall_but(c, z0, z1, &|_, _| false);
    }

    fn ring_wall_but(&mut self, c: &[Ip], z0: f64, z1: f64, skip: &impl Fn(Ip, Ip) -> bool) {
        for k in 0..c.len() {
            let (p, q) = (c[k], c[(k + 1) % c.len()]);
            let (dx, dy) = ((q.x - p.x) as f64, (q.y - p.y) as f64);
            let len = dx.hypot(dy);
            if len < 1.0 || skip(p, q) {
                continue;
            }
            let n = Vec3::new(dy / len, -dx / len, 0.0);
            self.quad(v(p, z0), v(q, z0), v(q, z1), v(p, z1), n);
        }
    }

    /// An axis-aligned box.
    pub fn cuboid(&mut self, min: Vec3, max: Vec3) {
        let (a, b) = (min, max);
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        self.quad(p(a.x, a.y, b.z), p(b.x, a.y, b.z), p(b.x, b.y, b.z), p(a.x, b.y, b.z), Vec3::Z);
        self.quad(p(a.x, a.y, a.z), p(a.x, b.y, a.z), p(b.x, b.y, a.z), p(b.x, a.y, a.z), Vec3::new(0.0, 0.0, -1.0));
        self.quad(p(a.x, a.y, a.z), p(b.x, a.y, a.z), p(b.x, a.y, b.z), p(a.x, a.y, b.z), Vec3::new(0.0, -1.0, 0.0));
        self.quad(p(b.x, b.y, a.z), p(a.x, b.y, a.z), p(a.x, b.y, b.z), p(b.x, b.y, b.z), Vec3::Y);
        self.quad(p(a.x, b.y, a.z), p(a.x, a.y, a.z), p(a.x, a.y, b.z), p(a.x, b.y, b.z), Vec3::new(-1.0, 0.0, 0.0));
        self.quad(p(b.x, a.y, a.z), p(b.x, b.y, a.z), p(b.x, b.y, b.z), p(b.x, a.y, b.z), Vec3::X);
    }

    /// A solid prism: the shapes from `z0` up to `z1`, closed top and bottom.
    pub fn prism(&mut self, shapes: &Shapes, z0: f64, z1: f64) {
        self.extrude(shapes, z0, z1, |mesh, shapes, z| mesh.flat(shapes, z, true));
    }

    /// [`Builder::prism`] without the walls along segments that `skip` names.
    pub(crate) fn slab(&mut self, shapes: &Shapes, z0: f64, z1: f64, skip: impl Fn(Ip, Ip) -> bool) {
        self.faces(shapes, z0, z1, |mesh, shapes, z| mesh.flat(shapes, z, true));
        self.walls_but(shapes, z0, z1, skip);
    }

    fn extrude(&mut self, shapes: &Shapes, z0: f64, z1: f64, top: impl FnOnce(&mut Self, &Shapes, f64)) {
        self.faces(shapes, z0, z1, top);
        self.walls(shapes, z0, z1);
    }

    fn faces(&mut self, shapes: &Shapes, z0: f64, z1: f64, top: impl FnOnce(&mut Self, &Shapes, f64)) {
        let first_vertex = self.mesh.positions.len();
        let first_triangle = self.mesh.triangles.len();
        top(self, shapes, z1);
        let vertex_end = self.mesh.positions.len();
        let triangle_end = self.mesh.triangles.len();

        // The bottom has exactly the top's triangulation, at a different height and with the
        // opposite winding. In particular, do not run earcut twice across all a board's holes.
        let offset = (vertex_end - first_vertex) as u32;
        self.mesh.positions.extend_from_within(first_vertex..vertex_end);
        for p in &mut self.mesh.positions[vertex_end..] {
            p.z = z0;
        }
        self.mesh.normals.extend(std::iter::repeat_n(-Vec3::Z, offset as usize));
        self.mesh.triangles.extend_from_within(first_triangle..triangle_end);
        for t in &mut self.mesh.triangles[triangle_end..] {
            *t = [t[0] + offset, t[2] + offset, t[1] + offset];
        }
        self.mesh.tri_face.extend_from_within(first_triangle..triangle_end);
    }

    /// Append another mesh moved by `f` (points) and turned by `r` (normals).
    pub fn append(&mut self, m: &Mesh, f: impl Fn(Vec3) -> Vec3, r: impl Fn(Vec3) -> Vec3, flip: bool) {
        let base = self.mesh.positions.len() as u32;
        self.mesh.positions.extend(m.positions.iter().map(|p| f(*p)));
        self.mesh.normals.extend((0..m.positions.len()).map(|i| r(m.normals.get(i).copied().unwrap_or(Vec3::Z))));
        for t in &m.triangles {
            let t = t.map(|i| base + i);
            self.mesh.triangles.push(if flip { [t[0], t[2], t[1]] } else { t });
            self.mesh.tri_face.push(0);
        }
    }

    /// Append finished geometry without rebuilding vertices or normals.
    pub(crate) fn merge(&mut self, mut other: Self) {
        let base = self.mesh.positions.len() as u32;
        self.mesh.positions.append(&mut other.mesh.positions);
        self.mesh.normals.append(&mut other.mesh.normals);
        self.mesh.triangles.extend(other.mesh.triangles.into_iter().map(|t| t.map(|i| i + base)));
        self.mesh.tri_face.append(&mut other.mesh.tri_face);
    }

    /// All of `parts` as one.
    pub(crate) fn join(parts: Vec<Self>) -> Self {
        let mut all = Self::default();
        let count = |n: fn(&Mesh) -> usize| parts.iter().map(|p| n(&p.mesh)).sum::<usize>();
        let (points, triangles) = (count(|m| m.positions.len()), count(|m| m.triangles.len()));
        all.mesh.positions.reserve_exact(points);
        all.mesh.normals.reserve_exact(points);
        all.mesh.triangles.reserve_exact(triangles);
        all.mesh.tri_face.reserve_exact(triangles);
        parts.into_iter().for_each(|p| all.merge(p));
        all
    }

    pub fn is_empty(&self) -> bool {
        self.mesh.triangles.is_empty()
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subdivided_mask_keeps_area_holes_and_face_direction() {
        let square = |x, y, side| vec![Ip::new(x, y), Ip::new(x + side, y), Ip::new(x + side, y + side), Ip::new(x, y + side)];
        let mut shape = vec![square(0, 0, 24_000_000)];
        for row in 0..24 {
            for col in 0..24 {
                let mut hole = square(700_000 + row * 970_000, 500_000 + col * 970_000, 650_000);
                hole.reverse();
                shape.push(hole);
            }
        }
        let shapes = vec![shape];
        let mut unsplit = Builder::default();
        unsplit.flat(&shapes, 0.0, true);
        let mut split = Builder::default();
        split.subdivided_face(&shapes, 0.0, true);
        let area = |m: &Mesh| -> f64 {
            m.triangles.iter().map(|t| {
                let [a, b, c] = t.map(|i| m.positions[i as usize]);
                let twice = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
                assert!(twice >= 0.0);
                twice / 2.0
            }).sum()
        };
        let expected = 24.0 * 24.0 - 24.0 * 24.0 * 0.65 * 0.65;
        assert!((area(&unsplit.mesh) - expected).abs() < 1e-8);
        assert!((area(&split.mesh) - expected).abs() < 1e-8);
        assert!(split.mesh.positions.iter().any(|p| p.x == 12.0));
        assert!(!unsplit.mesh.positions.iter().any(|p| p.x == 12.0));
        let inside_hole = Vec3::new(12.4, 12.4, 0.0);
        let covers = |m: &Mesh, p: Vec3| m.triangles.iter().any(|t| {
            let pts = t.map(|i| m.positions[i as usize]);
            (0..3).all(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % 3]);
                (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x) >= 0.0
            })
        });
        assert!(!covers(&unsplit.mesh, inside_hole));
        assert!(!covers(&split.mesh, inside_hole));
    }

    #[test]
    fn the_prism_reuses_the_same_faces_with_opposite_winding() {
        let outer = |x| vec![Ip::new(x, 0), Ip::new(x + 40, 0), Ip::new(x + 40, 40), Ip::new(x, 40)];
        let hole = vec![Ip::new(10, 10), Ip::new(10, 30), Ip::new(30, 30), Ip::new(30, 10)];
        let shapes = vec![vec![outer(0), hole], vec![outer(60)]];
        let mut reference = Builder::default();
        reference.flat(&shapes, 1.6, true);
        reference.flat(&shapes, 0.0, false);
        reference.walls(&shapes, 0.0, 1.6);
        let mut prism = Builder::default();
        prism.prism(&shapes, 0.0, 1.6);
        assert_eq!(prism.mesh.positions, reference.mesh.positions);
        assert_eq!(prism.mesh.normals, reference.mesh.normals);
        assert_eq!(prism.mesh.triangles, reference.mesh.triangles);
        assert_eq!(prism.mesh.tri_face, reference.mesh.tri_face);
    }
}
