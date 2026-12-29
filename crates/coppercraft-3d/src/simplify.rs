//! Fewer triangles for drawing: vertex clustering on a grid, keeping hard edges by also
//! clustering on the normal's direction. Fast and memory-light, for the 3D view only; checks and
//! exports use the full mesh.

use cad_mesh::Mesh;
use cad_values::Vec3;
use std::collections::HashMap;

/// `m` with at most about `budget` triangles; the same mesh when it already has no more.
pub fn simplify(m: &Mesh, budget: usize) -> Mesh {
    if m.triangles.len() <= budget || m.positions.is_empty() {
        return m.clone();
    }
    let (mut lo, mut hi) = (Vec3::new(f64::MAX, f64::MAX, f64::MAX), Vec3::new(f64::MIN, f64::MIN, f64::MIN));
    for p in &m.positions {
        (lo.x, lo.y, lo.z) = (lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        (hi.x, hi.y, hi.z) = (hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    let size = Vec3::new((hi.x - lo.x).max(1e-9), (hi.y - lo.y).max(1e-9), (hi.z - lo.z).max(1e-9));
    // Start with cells so a surface of `budget` triangles has about one vertex per two of them,
    // then make the cells coarser until the result fits.
    let area = 2.0 * (size.x * size.y + size.y * size.z + size.z * size.x);
    let mut cell = (area / (budget as f64 / 2.0).max(1.0)).sqrt().max(1e-6);
    for _ in 0..12 {
        let out = cluster(m, lo, cell);
        if out.triangles.len() <= budget {
            return out;
        }
        cell *= 1.5;
    }
    cluster(m, lo, cell)
}

/// `m` without the detail finer than `cell`.
pub fn thin(m: &Mesh, cell: f64) -> Mesh {
    let lo = m.positions.iter().fold(Vec3::new(f64::MAX, f64::MAX, f64::MAX), |l, p| Vec3::new(l.x.min(p.x), l.y.min(p.y), l.z.min(p.z)));
    cluster(m, lo, cell)
}

/// Normals in one of 26 directions: the cube's faces, edges and corners.
fn bucket(n: Vec3) -> u8 {
    let q = |v: f64| if v > 0.38 { 2u8 } else if v < -0.38 { 0 } else { 1 };
    q(n.x) * 9 + q(n.y) * 3 + q(n.z)
}

fn cluster(m: &Mesh, lo: Vec3, cell: f64) -> Mesh {
    let key = |p: Vec3, n: Vec3| (((p.x - lo.x) / cell) as i32, ((p.y - lo.y) / cell) as i32, ((p.z - lo.z) / cell) as i32, bucket(n));
    let mut slot: HashMap<(i32, i32, i32, u8), u32> = HashMap::new();
    let mut sum: Vec<(Vec3, Vec3, f64)> = vec![];
    let remap: Vec<u32> = m.positions.iter().enumerate().map(|(i, p)| {
        let n = m.normals.get(i).copied().unwrap_or(Vec3::new(0.0, 0.0, 1.0));
        let k = *slot.entry(key(*p, n)).or_insert_with(|| {
            sum.push((Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), 0.0));
            (sum.len() - 1) as u32
        });
        let s = &mut sum[k as usize];
        s.0 = s.0 + *p;
        s.1 = s.1 + n;
        s.2 += 1.0;
        k
    }).collect();
    let mut out = Mesh::default();
    for (p, n, w) in &sum {
        out.positions.push(*p * (1.0 / w));
        let len = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
        out.normals.push(if len > 1e-12 { *n * (1.0 / len) } else { Vec3::new(0.0, 0.0, 1.0) });
    }
    for (t, f) in m.triangles.iter().zip(m.tri_face.iter().copied().chain(std::iter::repeat(0))) {
        let [a, b, c] = t.map(|k| remap[k as usize]);
        if a != b && b != c && a != c {
            out.triangles.push([a, b, c]);
            out.tri_face.push(f);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A finely split square plate: many triangles, simplified under budget, still the same size.
    fn plate(n: usize) -> Mesh {
        let mut m = Mesh::default();
        for j in 0..=n {
            for i in 0..=n {
                m.positions.push(Vec3::new(i as f64 / n as f64 * 10.0, j as f64 / n as f64 * 10.0, 0.0));
                m.normals.push(Vec3::new(0.0, 0.0, 1.0));
            }
        }
        let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
        for j in 0..n {
            for i in 0..n {
                m.triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                m.triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
                m.tri_face.extend([0, 0]);
            }
        }
        m
    }

    #[test]
    fn a_dense_mesh_fits_its_budget_and_keeps_its_extent() {
        let m = plate(200);
        assert_eq!(m.triangles.len(), 80_000);
        let s = simplify(&m, 2_000);
        assert!(s.triangles.len() <= 2_000 && s.triangles.len() > 100, "{}", s.triangles.len());
        assert_eq!(s.normals.len(), s.positions.len());
        let max_x = s.positions.iter().map(|p| p.x).fold(f64::MIN, f64::max);
        assert!(max_x > 9.0, "{max_x}");
        assert!(s.triangles.iter().flatten().all(|&k| (k as usize) < s.positions.len()));
    }

    #[test]
    fn thinning_drops_only_what_is_finer_than_the_cell() {
        let m = plate(200);
        assert_eq!(thin(&m, 0.01).triangles.len(), m.triangles.len());
        let s = thin(&m, 0.2);
        assert!(s.triangles.len() < m.triangles.len() / 8, "{}", s.triangles.len());
        let (lo, hi) = s.positions.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
        assert!(lo < 0.2 && hi > 9.8, "{lo} {hi}");
    }

    #[test]
    fn a_small_mesh_is_left_alone() {
        let m = plate(4);
        assert_eq!(simplify(&m, 1_000).triangles.len(), m.triangles.len());
    }
}
