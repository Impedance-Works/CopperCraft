//! STEP export of the assembled board (ISO 10303-21, AP214): the board's laminate with its
//! holes and slots, and every fitted component's body, each a solid of planar faces (`MANIFOLD_SOLID_BREP`)
//! in colour. Millimetres, Z up, the board's bottom face at z = 0, as in the 3D view.
//!
//! Component bodies come from coppercraft-3d, so they match the 3D view. A part whose 3D model is a STEP
//! file keeps that file's own geometry ([`original`]); the others are written from their meshes.

mod original;

use coppercraft_3d::{Material, Models, Source, What};
use coppercraft_model::Project;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io::Write;

/// A real the way STEP writes it: always with a decimal point, never `-0`.
fn num(v: f64) -> String {
    let s = format!("{v:.6}");
    if s == "-0.000000" { "0.000000".into() } else { s }
}

/// A STEP string: ASCII only, quotes doubled.
fn text(s: &str) -> String {
    s.chars().map(|c| if c == '\'' { "''".to_string() } else if c.is_ascii() && !c.is_ascii_control() && c != '\\' { c.to_string() } else { "_".to_string() }).collect()
}

/// The file as it is written. The entities go straight to `out` and are not kept: a big board's
/// file is several gigabytes.
struct Data<'a> {
    out: &'a mut dyn Write,
    n: usize,
    /// Entities written once and shared (points and directions), by two hashes of their text:
    /// there are millions, and the texts themselves would take about a gigabyte.
    shared: HashMap<(u64, u64), usize>,
    hashers: (RandomState, RandomState),
    bytes: u64,
    solids: usize,
    /// The first write that failed; nothing is written after it.
    failed: Option<std::io::Error>,
}

impl Data<'_> {
    fn put(&mut self, text: &str) {
        if self.failed.is_none() {
            self.failed = self.out.write_all(text.as_bytes()).err();
            self.bytes += text.len() as u64;
        }
    }
    fn add(&mut self, entity: &str) -> usize {
        self.n += 1;
        self.put(&format!("#{}={entity};\n", self.n));
        self.n
    }
    /// Like `add`, but an identical entity written before is reused.
    fn uniq(&mut self, entity: &str) -> usize {
        let key = (self.hashers.0.hash_one(entity), self.hashers.1.hash_one(entity));
        if let Some(id) = self.shared.get(&key) {
            return *id;
        }
        let id = self.add(entity);
        self.shared.insert(key, id);
        id
    }
}

fn refs(ids: &[usize]) -> String {
    ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",")
}

/// A direction or length with enough digits that a long edge still lands on its end points.
fn fine(v: f64) -> String {
    let s = format!("{v:.12}");
    if s.starts_with("-0.000000000000") { "0.000000000000".into() } else { s }
}

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len(a: V) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn unit(a: V) -> V {
    let l = len(a);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// Whether a piece has no thickness (a flat sheet, two triangles): then it is no solid.
fn flat(m: &cad_mesh::Mesh, tris: impl Iterator<Item = [u32; 3]>) -> bool {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for t in tris {
        for i in t {
            let p = m.positions[i as usize];
            let p = [p.x, p.y, p.z];
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    (0..3).any(|k| hi[k] - lo[k] < 1e-4)
}

/// A mesh as one solid per connected piece (triangles that share a point): a shell with two
/// separate pieces in it is read by CAD kernels as a solid with a void, with a negative volume.
fn solid_breps(d: &mut Data<'_>, name: &str, m: &cad_mesh::Mesh) -> Vec<usize> {
    let mut id: HashMap<[i64; 3], usize> = HashMap::new();
    let pt: Vec<usize> = m.positions.iter().map(|p| { let n = id.len(); *id.entry([(p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64, (p.z * 1e6).round() as i64]).or_insert(n) }).collect();
    let mut root: Vec<usize> = (0..id.len()).collect();
    fn find(r: &mut [usize], mut a: usize) -> usize {
        while r[a] != a {
            r[a] = r[r[a]];
            a = r[a];
        }
        a
    }
    for t in &m.triangles {
        let (a, b, c) = (find(&mut root, pt[t[0] as usize]), find(&mut root, pt[t[1] as usize]), find(&mut root, pt[t[2] as usize]));
        root[b] = a;
        let c = find(&mut root, c);
        root[c] = a;
    }
    // Almost every mesh is one piece: keep only the indices then, not a copy of its triangles.
    let mut only: Option<usize> = None;
    let mut several = false;
    for t in &m.triangles {
        let r = find(&mut root, pt[t[0] as usize]);
        if only.is_some_and(|o| o != r) {
            several = true;
            break;
        }
        only = Some(r);
    }
    if !several {
        drop((id, pt, root));
        if m.triangles.is_empty() || flat(m, m.triangles.iter().copied()) {
            return vec![];
        }
        return solid_brep_of(d, name, m).into_iter().collect();
    }
    let mut groups: Vec<(usize, Vec<[u32; 3]>)> = vec![];
    let mut slot: HashMap<usize, usize> = HashMap::new();
    for t in &m.triangles {
        let r = find(&mut root, pt[t[0] as usize]);
        let g = *slot.entry(r).or_insert_with(|| { groups.push((r, vec![])); groups.len() - 1 });
        groups[g].1.push(*t);
    }
    drop((id, pt, root, slot));
    groups
        .into_iter()
        .filter_map(|(_, tris)| {
            if flat(m, tris.iter().copied()) {
                return None;
            }
            let mut sub = cad_mesh::Mesh::default();
            let mut map: HashMap<u32, u32> = HashMap::new();
            for t in tris {
                let t = t.map(|i| *map.entry(i).or_insert_with(|| { sub.positions.push(m.positions[i as usize]); (sub.positions.len() - 1) as u32 }));
                sub.triangles.push(t);
            }
            solid_brep_of(d, name, &sub)
        })
        .collect()
}

/// One mesh as a solid: points welded by position, then coplanar triangles that share an edge
/// merged into one planar `ADVANCED_FACE` whose outline (and holes, as inner bounds) are the
/// region's boundary edges, so a board top is one face with its drill holes cut out rather than
/// thousands of triangles. Edges are shared between neighbouring faces. A region whose boundary
/// is not one outer loop plus separate holes (a pinch point, say) stays as its triangles. Planar
/// faces and straight edges are what every CAD reader takes (a bare `FACE` with no surface is
/// not read by OpenCascade). Returns the `MANIFOLD_SOLID_BREP`'s id, or none when the mesh has
/// no faces.
fn solid_brep_of(d: &mut Data<'_>, name: &str, m: &cad_mesh::Mesh) -> Option<usize> {
    let mut welded: HashMap<[i64; 3], usize> = HashMap::new();
    let mut coords: Vec<V> = vec![];
    let mut corner: Vec<usize> = Vec::with_capacity(m.positions.len());
    for p in &m.positions {
        let key = [(p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64, (p.z * 1e6).round() as i64];
        let i = *welded.entry(key).or_insert_with(|| {
            coords.push([key[0] as f64 / 1e6, key[1] as f64 / 1e6, key[2] as f64 / 1e6]);
            coords.len() - 1
        });
        corner.push(i);
    }
    drop(welded);
    // The triangles with an area, each with its plane.
    let mut tris: Vec<[usize; 3]> = vec![];
    let mut planes: Vec<V> = vec![];
    let mut keys: Vec<[i64; 4]> = vec![];
    for t in &m.triangles {
        let c = [corner[t[0] as usize], corner[t[1] as usize], corner[t[2] as usize]];
        let (pa, pb, pc) = (coords[c[0]], coords[c[1]], coords[c[2]]);
        let n = cross(sub(pb, pa), sub(pc, pa));
        // Welding can collapse a sliver to a line or a point: a face needs an area.
        if c[0] == c[1] || c[1] == c[2] || c[0] == c[2] || len(n) < 1e-9 {
            continue;
        }
        let nu = unit(n);
        let off = nu[0] * pa[0] + nu[1] * pa[1] + nu[2] * pa[2];
        keys.push([(nu[0] * 1e5).round() as i64, (nu[1] * 1e5).round() as i64, (nu[2] * 1e5).round() as i64, (off * 1e4).round() as i64]);
        planes.push(nu);
        tris.push(c);
    }
    drop(corner);
    if tris.is_empty() {
        return None;
    }
    // Regions: coplanar triangles joined across a shared edge.
    let mut owner: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            owner.entry((t[k], t[(k + 1) % 3])).or_default().push(i);
        }
    }
    let mut region = vec![usize::MAX; tris.len()];
    let mut regions: Vec<Vec<usize>> = vec![];
    for s in 0..tris.len() {
        if region[s] != usize::MAX {
            continue;
        }
        let r = regions.len();
        region[s] = r;
        let mut members = vec![s];
        let mut at = 0;
        while at < members.len() {
            let t = tris[members[at]];
            at += 1;
            for k in 0..3 {
                for &o in owner.get(&(t[(k + 1) % 3], t[k])).into_iter().flatten() {
                    if region[o] == usize::MAX && keys[o] == keys[s] {
                        region[o] = r;
                        members.push(o);
                    }
                }
            }
        }
        regions.push(members);
    }
    drop(keys);

    let mut vertex: HashMap<usize, usize> = HashMap::new();
    let mut edge: HashMap<(usize, usize), usize> = HashMap::new();
    let mut faces = vec![];
    for (r, members) in regions.iter().enumerate() {
        // The region's boundary edges (directed as the triangles run), chained into loops.
        let loops = region_loops(&tris, &owner, &region, r, members, &coords, planes[members[0]]);
        let groups: Vec<Vec<Vec<(usize, usize)>>> = match loops {
            Some(l) => vec![l],
            None => members.iter().map(|&i| vec![vec![(tris[i][0], tris[i][1]), (tris[i][1], tris[i][2]), (tris[i][2], tris[i][0])]]).collect(),
        };
        for g in groups {
            let nu = planes[members[0]];
            let mut bounds = vec![];
            for (li, lp) in g.iter().enumerate() {
                let mut oriented = vec![];
                for &(a, b) in lp {
                    let key = (a.min(b), a.max(b));
                    let id = match edge.get(&key) {
                        Some(id) => *id,
                        None => {
                            let mut vp = |d: &mut Data<'_>, i: usize| *vertex.entry(i).or_insert_with(|| {
                                let p = d.uniq(&format!("CARTESIAN_POINT('',({},{},{}))", num(coords[i][0]), num(coords[i][1]), num(coords[i][2])));
                                d.add(&format!("VERTEX_POINT('',#{p})"))
                            });
                            let (va, vb) = (vp(d, key.0), vp(d, key.1));
                            let (p0, p1) = (coords[key.0], coords[key.1]);
                            let dir = sub(p1, p0);
                            let origin = d.uniq(&format!("CARTESIAN_POINT('',({},{},{}))", num(p0[0]), num(p0[1]), num(p0[2])));
                            let u = unit(dir);
                            let dd = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(u[0]), fine(u[1]), fine(u[2])));
                            let vec = d.add(&format!("VECTOR('',#{dd},{})", fine(len(dir))));
                            let line = d.add(&format!("LINE('',#{origin},#{vec})"));
                            let id = d.add(&format!("EDGE_CURVE('',#{va},#{vb},#{line},.T.)"));
                            edge.insert(key, id);
                            id
                        }
                    };
                    oriented.push(d.add(&format!("ORIENTED_EDGE('',*,*,#{id},{})", if a < b { ".T." } else { ".F." })));
                }
                let l = d.add(&format!("EDGE_LOOP('',({}))", refs(&oriented)));
                // The outer loop is first; the rest are holes.
                bounds.push(d.add(&format!("{}('',#{l},.T.)", if li == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" })));
            }
            let (a0, b0) = g[0][0];
            let ru = unit(sub(coords[b0], coords[a0]));
            let o = d.uniq(&format!("CARTESIAN_POINT('',({},{},{}))", num(coords[a0][0]), num(coords[a0][1]), num(coords[a0][2])));
            let nd = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(nu[0]), fine(nu[1]), fine(nu[2])));
            let rd = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(ru[0]), fine(ru[1]), fine(ru[2])));
            let ax = d.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{nd},#{rd})"));
            let plane = d.add(&format!("PLANE('',#{ax})"));
            faces.push(d.add(&format!("ADVANCED_FACE('',({}),#{plane},.T.)", refs(&bounds))));
        }
    }
    let shell = d.add(&format!("CLOSED_SHELL('',({}))", refs(&faces)));
    d.solids += 1;
    Some(d.add(&format!("MANIFOLD_SOLID_BREP('{}',#{shell})", text(name))))
}

type Loop = Vec<(usize, usize)>;

/// The boundary of region `r` as one outer loop (first, counter-clockwise about `n`) and its holes
/// (clockwise), or none when the boundary touches itself at a point or has several outer loops.
fn region_loops(tris: &[[usize; 3]], owner: &HashMap<(usize, usize), Vec<usize>>, region: &[usize], r: usize, members: &[usize], coords: &[V], n: V) -> Option<Vec<Loop>> {
    let mut next: HashMap<usize, (usize, bool)> = HashMap::new();
    let mut count = 0;
    for &i in members {
        let t = tris[i];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            // Interior when the neighbour across this edge is in the same region.
            if owner.get(&(b, a)).into_iter().flatten().any(|&o| region[o] == r) {
                continue;
            }
            count += 1;
            if next.insert(a, (b, false)).is_some() {
                return None;
            }
        }
    }
    let mut loops: Vec<Loop> = vec![];
    let starts: Vec<usize> = { let mut v: Vec<usize> = next.keys().copied().collect(); v.sort_unstable(); v };
    let mut used = 0;
    for s in starts {
        if next[&s].1 {
            continue;
        }
        let mut lp = vec![];
        let mut at = s;
        loop {
            let e = next.get_mut(&at)?;
            if e.1 {
                return None;
            }
            e.1 = true;
            lp.push((at, e.0));
            at = e.0;
            used += 1;
            if at == s {
                break;
            }
        }
        loops.push(lp);
    }
    if used != count {
        return None;
    }
    // Signed area about the normal: positive for the outer loop, negative for holes.
    let area = |lp: &Loop| {
        let mut sum = [0.0; 3];
        for &(a, b) in lp {
            let c = cross(coords[a], coords[b]);
            for k in 0..3 {
                sum[k] += c[k];
            }
        }
        0.5 * (sum[0] * n[0] + sum[1] * n[1] + sum[2] * n[2])
    };
    let areas: Vec<f64> = loops.iter().map(&area).collect();
    let outer: Vec<usize> = (0..loops.len()).filter(|&i| areas[i] > 0.0).collect();
    if outer.len() != 1 || areas.iter().any(|a| a.abs() < 1e-12) {
        return None;
    }
    let mut out = vec![loops.swap_remove(outer[0])];
    out.append(&mut loops);
    Some(out)
}

/// The rigid motion (a proper rotation and a shift) that carries the points `a` onto the points `b`
/// one for one, as a placement: origin, Z axis and X axis. None when the points are not a rotated
/// and moved copy (a mirror image is not), or too flat to tell.
fn rigid(a: &[V], b: &[V]) -> Option<[V; 3]> {
    if a.len() != b.len() || a.len() < 4 {
        return None;
    }
    let far = |score: &dyn Fn(V) -> f64| (0..a.len()).max_by(|&i, &j| score(a[i]).abs().total_cmp(&score(a[j]).abs())).unwrap_or(0);
    let i1 = far(&|p| len(sub(p, a[0])));
    let u = sub(a[i1], a[0]);
    let i2 = far(&|p| len(cross(u, sub(p, a[0]))));
    let v = sub(a[i2], a[0]);
    let n = cross(u, v);
    let i3 = far(&|p| { let w = sub(p, a[0]); n[0] * w[0] + n[1] * w[1] + n[2] * w[2] });
    let w = sub(a[i3], a[0]);
    let det = n[0] * w[0] + n[1] * w[1] + n[2] * w[2];
    if det.abs() < 1e-6 {
        return None;
    }
    let dot = |p: V, q: V| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    let (r0, r1, r2) = (cross(v, w), cross(w, u), cross(u, v));
    let (bu, bv, bw) = (sub(b[i1], b[0]), sub(b[i2], b[0]), sub(b[i3], b[0]));
    let dir = |x: V| {
        let (c0, c1, c2) = (dot(r0, x) / det, dot(r1, x) / det, dot(r2, x) / det);
        [c0 * bu[0] + c1 * bv[0] + c2 * bw[0], c0 * bu[1] + c1 * bv[1] + c2 * bw[1], c0 * bu[2] + c1 * bv[2] + c2 * bw[2]]
    };
    let (ex, ey, ez) = (dir([1.0, 0.0, 0.0]), dir([0.0, 1.0, 0.0]), dir([0.0, 0.0, 1.0]));
    let tol = 1e-5;
    if [ex, ey, ez].iter().any(|e| (len(*e) - 1.0).abs() > tol) || dot(ex, ey).abs() > tol || dot(ex, ez).abs() > tol || dot(ey, ez).abs() > tol || dot(cross(ex, ey), ez) < 0.0 {
        return None;
    }
    let shift = sub(b[0], dir(a[0]));
    let moved = |p: V| { let d = dir(p); [d[0] + shift[0], d[1] + shift[1], d[2] + shift[2]] };
    a.iter().zip(b).all(|(p, q)| len(sub(moved(*p), *q)) < 1e-4).then_some([shift, unit(ez), unit(ex)])
}

/// Parts that are rotated and moved copies of each other (the same footprint or model, as the
/// resistors of one size are) are written once and placed: a map from each copy to the first one
/// and its placement. Points of a part are only copied when another part may copy it.
fn find_twins(pieces: &[coppercraft_3d::Piece], bodies: &[coppercraft_3d::BodyInfo], board: &coppercraft_model::pcb::Board) -> HashMap<usize, (usize, [V; 3])> {
    let mut shape: Vec<Vec<usize>> = vec![vec![]; bodies.len()];
    let mut at: Vec<Vec<usize>> = vec![vec![]; bodies.len()];
    for (k, p) in pieces.iter().enumerate() {
        if let What::Body(i) = p.what {
            shape[i].push(p.mesh.positions.len());
            at[i].push(k);
        }
    }
    let points_of = |i: usize| {
        let mut out: Vec<V> = vec![];
        for &k in &at[i] {
            let m = pieces[k].world();
            out.extend(m.positions.iter().map(|q| [q.x, q.y, q.z]));
        }
        out
    };
    let mut points: Vec<Option<Vec<V>>> = vec![None; bodies.len()];
    let mut firsts: Vec<usize> = vec![];
    let mut placed: HashMap<usize, (usize, [V; 3])> = HashMap::new();
    for i in 0..bodies.len() {
        if at[i].is_empty() {
            continue;
        }
        let kind = board.components.get(i).map(|c| c.footprint.name.as_str());
        let same = |r: usize| kind.is_some() && board.components.get(r).map(|c| c.footprint.name.as_str()) == kind && shape[r] == shape[i];
        let pts = firsts.iter().any(|&r| same(r)).then(|| points_of(i));
        let twin = firsts.iter().find_map(|&r| {
            if !same(r) {
                return None;
            }
            let rp = points[r].get_or_insert_with(|| points_of(r));
            rigid(rp.as_slice(), pts.as_deref()?).map(|pl| (r, pl))
        });
        match twin {
            Some(t) => {
                placed.insert(i, t);
            }
            None => {
                firsts.push(i);
                if let Some(p) = pts {
                    points[i] = Some(p);
                }
            }
        }
    }
    placed
}

/// The whole file as text, for the tests here, which read it back.
#[cfg(test)]
pub(crate) fn write(project: &Project, bi: usize, variant: Option<&str>, when: &str, warnings: &mut Vec<String>) -> Result<String, String> {
    write_with(project, bi, variant, when, warnings, &coppercraft_models::StepModels::new(project))
}

/// [`write`] with another source of part 3D models.
#[cfg(test)]
pub(crate) fn write_with(project: &Project, bi: usize, variant: Option<&str>, when: &str, warnings: &mut Vec<String>, models: &dyn Models) -> Result<String, String> {
    let mut out = vec![];
    write_to(project, bi, variant, when, warnings, models, &mut out).map_err(|e| e.to_string())?;
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// Colours: one style chain per distinct colour, a `STYLED_ITEM` per solid. Returns the items.
fn colours(d: &mut Data<'_>, solids: &[(usize, (u8, u8, u8), bool)]) -> Vec<usize> {
    let mut style_of: HashMap<(u8, u8, u8), usize> = HashMap::new();
    let mut styled = vec![];
    for (brep, rgb, _) in solids {
        let psa = match style_of.get(rgb) {
            Some(s) => *s,
            None => {
                let c = d.add(&format!("COLOUR_RGB('',{},{},{})", num(f64::from(rgb.0) / 255.0), num(f64::from(rgb.1) / 255.0), num(f64::from(rgb.2) / 255.0)));
                let fac = d.add(&format!("FILL_AREA_STYLE_COLOUR('',#{c})"));
                let fas = d.add(&format!("FILL_AREA_STYLE('',(#{fac}))"));
                let sfa = d.add(&format!("SURFACE_STYLE_FILL_AREA(#{fas})"));
                let sss = d.add(&format!("SURFACE_SIDE_STYLE('',(#{sfa}))"));
                let ssu = d.add(&format!("SURFACE_STYLE_USAGE(.BOTH.,#{sss})"));
                let psa = d.add(&format!("PRESENTATION_STYLE_ASSIGNMENT((#{ssu}))"));
                style_of.insert(*rgb, psa);
                psa
            }
        };
        styled.push(d.add(&format!("STYLED_ITEM('',(#{psa}),#{brep})")));
    }
    styled
}

/// What [`write_to`] wrote.
pub struct Written {
    pub bytes: u64,
    pub solids: usize,
    /// Parts whose 3D model is written as its own STEP geometry, and as triangles.
    pub original: usize,
    pub triangles: usize,
}

/// Why [`write_to`] stopped.
#[derive(Debug)]
pub enum Failed {
    /// The board cannot be exported; nothing was written to the file that is worth keeping.
    Refused(String),
    Write(std::io::Error),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failed::Refused(why) => f.write_str(why),
            Failed::Write(e) => write!(f, "could not write the STEP file: {e}"),
        }
    }
}

/// Write the assembled board `bi` as a STEP file into `out`, entity by entity, so the file is
/// never held in memory. `variant` decides which parts are fitted. A part whose 3D model `models`
/// can read is placed from it, with the model's own STEP geometry where that can be copied and as
/// triangles where not (said in `warnings`); the others are built from their footprints. Give a
/// buffered writer. On an error what `out` holds is not a whole file.
pub fn write_to(project: &Project, bi: usize, variant: Option<&str>, when: &str, warnings: &mut Vec<String>, models: &dyn Models, out: &mut dyn Write) -> Result<Written, Failed> {
    let refused = |why: &str| Failed::Refused(why.to_string());
    let mut board = project.boards.get(bi).map(|x| &**x).ok_or_else(|| Failed::Refused(format!("no board {bi}")))?.clone();
    let rows = crate::Rows::build(project, Some(&board), variant).map_err(|e| Failed::Refused(e.to_string()))?;
    rows.say(false, warnings);
    let mut fitted = rows.by_index().into_iter().map(|l| l.fitted);
    board.components.retain(|_| fitted.next().unwrap_or(true));
    drop(fitted);
    drop(rows);
    if board.outline.is_empty() {
        return Err(refused("the board has no outline, so there is no board body to export (draw a board shape first)"));
    }
    let coppercraft_3d::Board3d { mut pieces, bodies, thickness, .. } = coppercraft_3d::build(&board, models);
    // Only the laminate and the part bodies are written: let the copper, mask and silk go.
    pieces.retain(|p| !matches!(p.what, What::Board(m) if m != Material::Core));
    let originals = original::Originals::find(project, &board, &bodies, thickness, models);
    pieces.retain(|p| !matches!(p.what, What::Body(i) if originals.parts.contains(&i)));

    let name = if project.name.is_empty() { board.name.as_str() } else { project.name.as_str() };
    let mut d = Data { out, n: 0, shared: HashMap::new(), hashers: Default::default(), bytes: 0, solids: 0, failed: None };
    d.put(&format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('CopperCraft assembled board: laminate and component bodies as solid B-reps'),'2;1');\nFILE_NAME('{}.step','{}',('CopperCraft'),(''),'CopperCraft','CopperCraft','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n",
        text(name),
        text(when)
    ));
    let placed = find_twins(&pieces, &bodies, &board);
    let mut solids: Vec<(usize, (u8, u8, u8), bool)> = vec![];
    let mut source: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut board_body = false;
    for p in pieces {
        let name = match p.what {
            // The laminate carries the holes and slots; the mask, copper and silk are
            // coatings thinner than a STEP viewer can show, and the plating is open tubes.
            What::Board(Material::Core) => "Board".to_string(),
            What::Board(_) => continue,
            What::Body(i) => bodies[i].designator.clone(),
        };
        if let What::Body(i) = p.what
            && placed.contains_key(&i)
        {
            continue;
        }
        let instanced = matches!(p.what, What::Body(i) if placed.values().any(|t| t.0 == i));
        for id in solid_breps(&mut d, &name, &p.world()) {
            board_body |= matches!(p.what, What::Board(_));
            solids.push((id, (p.color.0, p.color.1, p.color.2), !instanced));
            if let What::Body(i) = p.what
                && instanced
            {
                source.entry(i).or_default().push(id);
            }
        }
    }
    let generated = bodies.iter().filter(|i| matches!(i.source, Source::Generated { .. })).count();
    let triangles = bodies.iter().enumerate().filter(|(i, b)| matches!(b.source, Source::Model(_)) && !originals.parts.contains(i)).count();
    if !board_body {
        return Err(refused("the board outline encloses no area, so there is no board body to export"));
    }
    if generated > 0 {
        warnings.push(format!("{generated} component bodies are built from their footprints (no 3D model was available for them)"));
    }
    for (i, c) in bodies.iter().zip(board.components.iter()).filter(|(i, _)| i.unread > 0 && matches!(i.source, Source::Model(_))) {
        warnings.push(format!("{} (footprint {}): {} of its 3D models could not be read and are left out; set the folder variable its path names, or attach a STEP file to the part (part.model.set)", i.designator, c.footprint.name, i.unread));
    }

    warnings.extend(originals.warnings());

    // The product and the representation that holds every solid.
    let app = d.add("APPLICATION_CONTEXT('automotive design')");
    d.add(&format!("APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app})"));
    let mech = d.add(&format!("MECHANICAL_CONTEXT('none',#{app},'mechanical')"));
    let product = d.add(&format!("PRODUCT('{0}','{0}','',(#{mech}))", text(name)));
    d.add(&format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#{product}))"));
    let formation = d.add(&format!("PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE('','',#{product},.NOT_KNOWN.)"));
    let pdc = d.add(&format!("PRODUCT_DEFINITION_CONTEXT('part definition',#{app},'design')"));
    let pd = d.add(&format!("PRODUCT_DEFINITION('design','',#{formation},#{pdc})"));
    let pds = d.add(&format!("PRODUCT_DEFINITION_SHAPE('','',#{pd})"));
    let len = d.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let ang = d.add("(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let sol = d.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let unc = d.add(&format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-05),#{len},'distance_accuracy_value','')"));
    let ctx = d.add(&format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len},#{ang},#{sol}))REPRESENTATION_CONTEXT('','3D'))"));
    let origin = d.uniq("CARTESIAN_POINT('',(0.,0.,0.))");
    let z = d.uniq("DIRECTION('',(0.,0.,1.))");
    let x = d.uniq("DIRECTION('',(1.,0.,0.))");
    let axis = d.add(&format!("AXIS2_PLACEMENT_3D('',#{origin},#{z},#{x})"));
    let mut items = vec![axis];
    items.extend(solids.iter().filter(|s| s.2).map(|s| s.0));
    items.extend(originals.write(&mut d, &bodies, axis, &mut solids));
    let mut refs_first: Vec<&usize> = source.keys().collect();
    refs_first.sort();
    for r in refs_first {
        let mut members = vec![(*r, axis)];
        let mut users: Vec<_> = placed.iter().filter(|(_, t)| t.0 == *r).collect();
        users.sort_by_key(|(i, _)| **i);
        for (i, (_, pl)) in users {
            let o = d.uniq(&format!("CARTESIAN_POINT('',({},{},{}))", num(pl[0][0]), num(pl[0][1]), num(pl[0][2])));
            let zd = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(pl[1][0]), fine(pl[1][1]), fine(pl[1][2])));
            let xd = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(pl[2][0]), fine(pl[2][1]), fine(pl[2][2])));
            members.push((*i, d.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{zd},#{xd})"))));
        }
        let mut inside = vec![axis];
        inside.extend(source[r].iter().copied());
        let src = d.add(&format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#{ctx})", refs(&inside)));
        let map = d.add(&format!("REPRESENTATION_MAP(#{axis},#{src})"));
        for (i, at) in members {
            items.push(d.add(&format!("MAPPED_ITEM('{}',#{map},#{at})", text(&bodies[i].designator))));
        }
    }
    let styled = colours(&mut d, &solids);
    let rep = d.add(&format!("ADVANCED_BREP_SHAPE_REPRESENTATION('',({}),#{ctx})", refs(&items)));
    d.add(&format!("SHAPE_DEFINITION_REPRESENTATION(#{pds},#{rep})"));
    d.add(&format!("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',({}),#{ctx})", refs(&styled)));

    d.put("ENDSEC;\nEND-ISO-10303-21;\n");
    if d.failed.is_none() {
        d.failed = d.out.flush().err();
    }
    match d.failed {
        Some(e) => Err(Failed::Write(e)),
        None => Ok(Written { bytes: d.bytes, solids: d.solids, original: originals.parts.len(), triangles }),
    }
}
