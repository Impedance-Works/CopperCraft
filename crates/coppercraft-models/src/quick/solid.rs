//! A solid's faces and edges read from the file and meshed.

use super::curve::{Curve, Spline, slack};
use super::surface::{Net, Surface};
use super::text::{Arg, Entity, File};
use super::trim::{self, Soup};
use super::vec::{Frame, Knots, V, cross, dist, dot, mul, unit};
use std::collections::HashMap;
use std::rc::Rc;

pub(super) type Read<T> = Result<T, &'static str>;

/// What a representation's numbers mean: millimetres and radians in one of its units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Units {
    pub length: f64,
    pub angle: f64,
}

pub struct Shape<'f, 'a> {
    pub file: &'f File<'a>,
    pub units: Units,
}

/// A solid in millimetres, with a colour for each triangle.
#[derive(Default)]
pub struct Solid {
    pub soup: Soup,
    pub colours: Vec<u32>,
}

struct Edge {
    ends: [V; 2],
    closed: bool,
    curve: Curve,
    forward: bool,
}

enum Outline {
    /// Edges, and whether each is followed forwards.
    Edges(Vec<(u32, bool)>),
    Points(Vec<V>),
}

struct Face {
    id: u32,
    surface: u32,
    sense: bool,
    outlines: Vec<Outline>,
}

impl Shape<'_, '_> {
    pub fn point(&self, id: u32) -> Option<V> {
        let p = self.file.plain(id, "CARTESIAN_POINT")?.get(1)?.nums()?;
        (p.len() == 3).then(|| mul([p[0], p[1], p[2]], self.units.length))
    }

    fn direction(&self, id: u32) -> Option<V> {
        let p = self.file.plain(id, "DIRECTION")?.get(1)?.nums()?;
        if p.len() == 3 { unit([p[0], p[1], p[2]]) } else { None }
    }

    pub fn frame(&self, id: u32) -> Option<Frame> {
        let e = self.file.get(id)?;
        let a = e.args();
        let way = |i: usize| a.get(i).and_then(Arg::id).and_then(|d| self.direction(d));
        match e.name() {
            "AXIS2_PLACEMENT_3D" => Frame::new(self.point(a.get(1)?.id()?)?, way(2).unwrap_or(Frame::HERE.z), way(3)),
            "AXIS1_PLACEMENT" => Frame::new(self.point(a.get(1)?.id()?)?, way(2).unwrap_or(Frame::HERE.z), None),
            _ => None,
        }
    }

    fn vector(&self, id: u32) -> Option<V> {
        self.direction(self.file.plain(id, "VECTOR")?.get(1)?.id()?)
    }

    fn curve(&self, id: u32, depth: usize) -> Option<Curve> {
        let e = self.file.get(id)?;
        let a = e.args();
        let size = |i: usize| a.get(i).and_then(Arg::num).map(|n| n * self.units.length).filter(|n| *n > 0.0);
        Some(match e.name() {
            "LINE" => Curve::Line { o: self.point(a.get(1)?.id()?)?, d: self.vector(a.get(2)?.id()?)? },
            "CIRCLE" => Curve::Ellipse { at: self.frame(a.get(1)?.id()?)?, a: size(2)?, b: size(2)? },
            "ELLIPSE" => Curve::Ellipse { at: self.frame(a.get(1)?.id()?)?, a: size(2)?, b: size(3)? },
            "HYPERBOLA" => Curve::Hyperbola { at: self.frame(a.get(1)?.id()?)?, a: size(2)?, b: size(3)? },
            "TRIMMED_CURVE" | "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" if depth < 8 => self.curve(a.get(1)?.id()?, depth + 1)?,
            "POLYLINE" => {
                let points = self.weighted(&a.get(1)?.ids()?, None)?;
                Curve::Spline(Spline { knots: Knots::even(1, points.len())?, points })
            }
            _ => self.spline(&e)?,
        })
    }

    fn weighted(&self, ids: &[u32], weights: Option<&[f64]>) -> Option<Vec<[f64; 4]>> {
        if weights.as_ref().is_some_and(|w| w.len() != ids.len() || w.iter().any(|w| *w <= 0.0)) {
            return None;
        }
        ids.iter().enumerate().map(|(i, id)| {
            let (p, w) = (self.point(*id)?, weights.as_ref().map_or(1.0, |w| w[i]));
            Some([p[0] * w, p[1] * w, p[2] * w, w])
        }).collect()
    }

    fn spline(&self, e: &Entity) -> Option<Curve> {
        let (name, a) = parts(e, "B_SPLINE_CURVE")?;
        let degree = count(a.first()?)?;
        let ids = a.get(1)?.ids()?;
        let knots = match name {
            Some(k) => Knots::new(degree, ids.len(), &k.first()?.nums()?, &k.get(1)?.nums()?)?,
            None => Knots::even(degree, ids.len())?,
        };
        let weights = match e.part("RATIONAL_B_SPLINE_CURVE") {
            Some(w) => Some(w.first()?.nums()?),
            None => None,
        };
        Some(Curve::Spline(Spline { knots, points: self.weighted(&ids, weights.as_deref())? }))
    }

    fn net(&self, e: &Entity) -> Option<Surface> {
        let (name, a) = parts(e, "B_SPLINE_SURFACE")?;
        let degrees = [count(a.first()?)?, count(a.get(1)?)?];
        let rows: Vec<Vec<u32>> = a.get(2)?.list()?.iter().map(Arg::ids).collect::<Option<_>>()?;
        let size = [rows.len(), rows.first()?.len()];
        if rows.iter().any(|r| r.len() != size[1]) {
            return None;
        }
        let knots = match name {
            Some(k) => {
                let n = |i: usize| k.get(i).and_then(Arg::nums);
                [Knots::new(degrees[0], size[0], &n(0)?, &n(2)?)?, Knots::new(degrees[1], size[1], &n(1)?, &n(3)?)?]
            }
            None => [Knots::even(degrees[0], size[0])?, Knots::even(degrees[1], size[1])?],
        };
        let weights = match e.part("RATIONAL_B_SPLINE_SURFACE") {
            Some(w) => Some(w.first()?.list()?.iter().map(Arg::nums).collect::<Option<Vec<_>>>()?.concat()),
            None => None,
        };
        Some(Surface::Spline(Net::new(knots, self.weighted(&rows.concat(), weights.as_deref())?)))
    }

    fn surface(&self, id: u32, depth: usize) -> Option<Surface> {
        let e = self.file.get(id)?;
        let a = e.args();
        let frame = || self.frame(a.get(1)?.id()?);
        let size = |i: usize| a.get(i).and_then(Arg::num).map(|n| n * self.units.length).filter(|n| *n >= 0.0);
        Some(match e.name() {
            "PLANE" => Surface::Plane(frame()?),
            "CYLINDRICAL_SURFACE" => Surface::Cone { at: frame()?, r: size(2)?, slope: 0.0 },
            "CONICAL_SURFACE" => Surface::Cone { at: frame()?, r: size(2)?, slope: (a.get(3)?.num()? * self.units.angle).tan() },
            "SPHERICAL_SURFACE" => Surface::Sphere { at: frame()?, r: size(2)? },
            "TOROIDAL_SURFACE" => Surface::Torus { at: frame()?, big: size(2)?, small: size(3)? },
            "DEGENERATE_TOROIDAL_SURFACE" if a.get(4)?.yes()? => Surface::Torus { at: frame()?, big: size(2)?, small: size(3)? },
            "SURFACE_OF_LINEAR_EXTRUSION" => Surface::Extruded { curve: self.curve(a.get(1)?.id()?, 0)?, along: self.vector(a.get(2)?.id()?)? },
            "SURFACE_OF_REVOLUTION" => Surface::Turned { curve: self.curve(a.get(1)?.id()?, 0)?, at: self.frame(a.get(2)?.id()?)? },
            "RECTANGULAR_TRIMMED_SURFACE" if depth < 8 => self.surface(a.get(1)?.id()?, depth + 1)?,
            _ => self.net(&e)?,
        })
    }

    fn edge(&self, id: u32) -> Option<Edge> {
        let a = self.file.plain(id, "EDGE_CURVE")?;
        let end = |i: usize| self.point(self.file.plain(a.get(i)?.id()?, "VERTEX_POINT")?.get(1)?.id()?);
        Some(Edge { ends: [end(1)?, end(2)?], closed: a.get(1)?.id()? == a.get(2)?.id()?, curve: self.curve(a.get(3)?.id()?, 0)?, forward: a.get(4)?.yes()? })
    }

    fn face(&self, id: u32) -> Read<Face> {
        let e = self.file.get(id).ok_or("a face that is missing")?;
        if !matches!(e.name(), "ADVANCED_FACE" | "FACE_SURFACE") {
            return Err("a face of another kind");
        }
        let read = || {
            let a = e.args();
            let outlines = a.get(1)?.ids()?.into_iter().map(|b| self.outline(b)).collect::<Option<Vec<_>>>()?;
            Some(Face { id, surface: a.get(2)?.id()?, sense: a.get(3)?.yes()?, outlines })
        };
        read().ok_or("a face's outline")
    }

    fn outline(&self, id: u32) -> Option<Outline> {
        let e = self.file.get(id)?;
        if !matches!(e.name(), "FACE_BOUND" | "FACE_OUTER_BOUND") {
            return None;
        }
        let forward = e.args().get(2)?.yes()?;
        let ring = self.file.get(e.args().get(1)?.id()?)?;
        let a = ring.args();
        match ring.name() {
            "EDGE_LOOP" => {
                let mut edges = a.get(1)?.ids()?.into_iter().map(|o| {
                    let o = self.file.plain(o, "ORIENTED_EDGE")?;
                    Some((o.get(3)?.id()?, o.get(4)?.yes()? == forward))
                }).collect::<Option<Vec<_>>>()?;
                if !forward {
                    edges.reverse();
                }
                Some(Outline::Edges(edges))
            }
            "POLY_LOOP" => {
                let mut p = a.get(1)?.ids()?.into_iter().map(|p| self.point(p)).collect::<Option<Vec<_>>>()?;
                if !forward {
                    p.reverse();
                }
                Some(Outline::Points(p))
            }
            "VERTEX_LOOP" => Some(Outline::Points(vec![self.point(self.file.plain(a.get(1)?.id()?, "VERTEX_POINT")?.get(1)?.id()?)?])),
            _ => None,
        }
    }

    /// The shells of a solid or a surface model, the outer one first, and whether it is closed.
    fn shells(&self, item: u32) -> Read<(Vec<u32>, bool)> {
        let e = self.file.get(item).ok_or("a solid that is missing")?;
        let a = e.args();
        let (mut shells, closed) = match e.name() {
            "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => (a.get(1).and_then(Arg::id).into_iter().collect(), true),
            "BREP_WITH_VOIDS" => (a.get(1).and_then(Arg::id).into_iter().chain(a.get(2).and_then(Arg::ids).into_iter().flatten()).collect(), true),
            "SHELL_BASED_SURFACE_MODEL" => (a.get(1).and_then(Arg::ids).unwrap_or_default(), false),
            _ => (vec![], false),
        };
        for s in &mut shells {
            if let Some(o) = self.file.plain(*s, "ORIENTED_CLOSED_SHELL") {
                *s = o.get(2).and_then(Arg::id).ok_or("a shell")?;
            }
        }
        if shells.is_empty() { Err("a solid of another kind") } else { Ok((shells, closed)) }
    }

    /// Reads and meshes one solid. `colour` gives an item's own colour.
    pub fn solid(&self, item: u32, colour: impl Fn(u32) -> Option<u32>) -> Read<Solid> {
        let (shells, closed) = self.shells(item)?;
        let mut faces: Vec<Vec<Face>> = vec![];
        for s in &shells {
            let e = self.file.get(*s).ok_or("a shell that is missing")?;
            if !matches!(e.name(), "CLOSED_SHELL" | "OPEN_SHELL") {
                return Err("a shell of another kind");
            }
            let ids = e.args().get(1).and_then(Arg::ids).ok_or("a shell's faces")?;
            faces.push(ids.into_iter().map(|f| self.face(f)).collect::<Read<_>>()?);
        }
        let mut edges: HashMap<u32, Edge> = HashMap::new();
        let mut reach = Reach::default();
        for o in faces.iter().flatten().flat_map(|f| &f.outlines) {
            match o {
                Outline::Points(p) => p.iter().for_each(|p| reach.add(*p)),
                Outline::Edges(list) => {
                    for (id, _) in list {
                        if !edges.contains_key(id) {
                            let e = self.edge(*id).ok_or("an edge")?;
                            reach.add(e.ends[0]);
                            reach.add(e.ends[1]);
                            if let Curve::Ellipse { a, .. } = e.curve {
                                reach.round = reach.round.max(2.0 * a);
                            }
                            edges.insert(*id, e);
                        }
                    }
                }
            }
        }
        let tol = (reach.size() * 1e-3).max(1e-3);
        let mut lines: HashMap<u32, Rc<Vec<V>>> = HashMap::with_capacity(edges.len());
        for (id, e) in &edges {
            lines.insert(*id, Rc::new(e.points(tol)?));
        }
        let own = colour(item);
        let mut out = Solid::default();
        for (shell, faces) in shells.iter().zip(&faces) {
            let from = (out.soup.normals.len(), out.soup.triangles.len());
            let plain = colour(*shell).or(own).unwrap_or(super::NO_COLOUR);
            for f in faces {
                let outlines = f.outlines.iter().map(|o| join(o, &lines)).collect::<Read<Vec<_>>>()?;
                let surface = self.surface(f.surface, 0).ok_or("a surface of another kind")?;
                trim::face(&surface, &outlines, f.sense, tol, &mut out.soup)?;
                out.colours.resize(out.soup.triangles.len(), colour(f.id).unwrap_or(plain));
            }
            // A closed shell drawn inside out: the outer one holds material, a void doesn't.
            if closed && (volume(&out.soup, from.1) < 0.0) == (from.1 == 0) {
                out.soup.normals[from.0..].iter_mut().for_each(|n| *n = mul(*n, -1.0));
                out.soup.triangles[from.1..].iter_mut().for_each(|t| t.swap(1, 2));
            }
        }
        Ok(out)
    }
}

/// The knots and the plain part of a B-spline, simple or complex: `kind` followed by its
/// degrees and points.
fn parts<'e, 'a>(e: &'e Entity<'a>, kind: &str) -> Option<(Option<&'e [Arg<'a>]>, &'e [Arg<'a>])> {
    let surface = kind == "B_SPLINE_SURFACE";
    // A plain entity has its name first, then the degrees and points, then what all have.
    let (own, with) = if surface { (7, "B_SPLINE_SURFACE_WITH_KNOTS") } else { (5, "B_SPLINE_CURVE_WITH_KNOTS") };
    let even: [&str; 2] = if surface { ["QUASI_UNIFORM_SURFACE", "BEZIER_SURFACE"] } else { ["QUASI_UNIFORM_CURVE", "BEZIER_CURVE"] };
    if e.records.len() == 1 {
        let a = e.args();
        return if e.name() == with { Some((Some(a.get(own + 1..)?), a.get(1..)?)) } else { even.contains(&e.name()).then_some((None, a.get(1..)?)) };
    }
    let a = e.part(kind)?;
    match e.part(with) {
        Some(k) => Some((Some(k), a)),
        None => even.iter().any(|n| e.part(n).is_some()).then_some((None, a)),
    }
}

fn count(a: &Arg) -> Option<usize> {
    a.num().filter(|n| (1.0..100.0).contains(n)).map(|n| n as usize)
}

#[derive(Default)]
struct Reach {
    ends: Option<(V, V)>,
    round: f64,
}

impl Reach {
    fn add(&mut self, p: V) {
        let (lo, hi) = self.ends.get_or_insert((p, p));
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    fn size(&self) -> f64 {
        self.ends.map_or(0.0, |(a, b)| dist(a, b)).max(self.round)
    }
}

/// Six times the volume the triangles from `from` on enclose.
fn volume(s: &Soup, from: usize) -> f64 {
    let o = s.points.first().copied().unwrap_or_default();
    s.triangles[from..].iter().map(|t| {
        let [a, b, c] = t.map(|i| super::vec::sub(s.points[i as usize], o));
        dot(a, cross(b, c))
    }).sum()
}

/// One outline as points, the first not repeated at the end.
fn join(o: &Outline, lines: &HashMap<u32, Rc<Vec<V>>>) -> Read<trim::Loop> {
    let list = match o {
        Outline::Points(p) => return Ok(trim::Loop { points: p.clone(), seam: false }),
        Outline::Edges(list) => list,
    };
    let mut out: Vec<V> = vec![];
    for (id, forward) in list {
        let line = lines.get(id).ok_or("an edge")?;
        let n = line.len() - 1;
        if *forward { out.extend(&line[..n]) } else { out.extend(line[1..].iter().rev()) }
    }
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    let mut ids: Vec<u32> = list.iter().map(|e| e.0).collect();
    ids.sort_unstable();
    Ok(trim::Loop { points: out, seam: ids.windows(2).any(|w| w[0] == w[1]) })
}

impl Edge {
    /// Points along the edge, from its first end to its second.
    fn points(&self, tol: f64) -> Read<Vec<V>> {
        let [p, q] = self.ends;
        if let Curve::Line { .. } = self.curve {
            return Ok(vec![p, q]);
        }
        let ((mut a, off_a), (mut b, off_b)) = (self.curve.find(p), self.curve.find(q));
        if off_a.max(off_b).is_nan() || off_a.max(off_b) > slack(tol) {
            return Err("an edge's end off its curve");
        }
        let mut ts = vec![];
        if let Some(w) = self.curve.period() {
            let way = if self.forward { 1.0 } else { -1.0 };
            let (lo, hi) = if let Curve::Spline(s) = &self.curve { s.knots.domain() } else { (f64::MIN, f64::MAX) };
            // Start from the end of the domain that has the whole curve ahead of it.
            if (if self.forward { hi - a } else { a - lo }) < 1e-9 * w {
                a -= way * w;
            }
            let mut on = ((b - a) * way).rem_euclid(w);
            if self.closed || on < 1e-9 * w || dist(p, q) < 1e-9 {
                on = w;
            }
            b = a + way * on;
            let stop = if self.forward { hi } else { lo };
            if (b - stop) * way > 1e-9 * w {
                ts = self.curve.steps(a, stop, tol);
                let rest = self.curve.steps(stop - way * w, b - way * w, tol);
                ts.extend(&rest[1..]);
            }
        }
        if ts.is_empty() {
            ts = self.curve.steps(a, b, tol);
        }
        let mut out: Vec<V> = ts.into_iter().map(|t| self.curve.at(t).0).collect();
        let last = out.len() - 1;
        (out[0], out[last]) = (p, q);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{Shape, Units};
    use crate::quick::text::File;

    #[test]
    fn a_self_referencing_trimmed_surface_is_refused() {
        let text = "ISO-10303-21;\nDATA;\n#10=RECTANGULAR_TRIMMED_SURFACE('',#10);\nENDSEC;\nEND-ISO-10303-21;\n";
        let file = File::new(text).expect("the file's text");
        let shape = Shape { file: &file, units: Units { length: 1000.0, angle: 1.0 } };
        assert!(shape.surface(10, 0).is_none());
    }
}
