use super::surface::Surface;
use super::trim::{Loop, Soup, face};
use super::vec::{Frame, V, cross, dot, len, sub};
use super::mesh;
use cad_mesh::Mesh;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Writes small STEP files, an entity at a time.
#[derive(Default)]
struct Step {
    data: String,
    last: u32,
}

const UP: V = [0.0, 0.0, 1.0];

impl Step {
    fn add(&mut self, what: impl AsRef<str>) -> u32 {
        self.last += 1;
        self.data += &format!("#{}={};\n", self.last, what.as_ref());
        self.last
    }
    fn triple(&mut self, kind: &str, v: V) -> u32 {
        self.add(format!("{kind}('',({:?},{:?},{:?}))", v[0], v[1], v[2]))
    }
    fn axes(&mut self, o: V, z: V, x: V) -> u32 {
        let (o, z, x) = (self.triple("CARTESIAN_POINT", o), self.triple("DIRECTION", z), self.triple("DIRECTION", x));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }
    fn vertex(&mut self, p: V) -> u32 {
        let p = self.triple("CARTESIAN_POINT", p);
        self.add(format!("VERTEX_POINT('',#{p})"))
    }
    fn line(&mut self, a: (u32, V), b: (u32, V)) -> u32 {
        let (o, d) = (self.triple("CARTESIAN_POINT", a.1), self.triple("DIRECTION", sub(b.1, a.1)));
        let d = self.add(format!("VECTOR('',#{d},1.)"));
        let l = self.add(format!("LINE('',#{o},#{d})"));
        self.add(format!("EDGE_CURVE('',#{},#{},#{l},.T.)", a.0, b.0))
    }
    /// A whole circle round the z axis, from and to the vertex it returns.
    fn circle(&mut self, z: f64, r: f64) -> (u32, u32) {
        let (at, v) = (self.axes([0.0, 0.0, z], UP, [1.0, 0.0, 0.0]), self.vertex([r, 0.0, z]));
        let c = self.add(format!("CIRCLE('',#{at},{r:?})"));
        (self.add(format!("EDGE_CURVE('',#{v},#{v},#{c},.T.)")), v)
    }
    fn plane(&mut self, o: V, z: V) -> u32 {
        let x = if z[0].abs() > 0.5 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
        let at = self.axes(o, z, x);
        self.add(format!("PLANE('',#{at})"))
    }
    /// A face from its loops: each edge, and whether the loop runs along it forwards.
    fn face(&mut self, surface: u32, loops: &[&[(u32, bool)]], sense: bool) -> u32 {
        let flag = |b: bool| if b { ".T." } else { ".F." };
        let list = |ids: Vec<u32>| ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(",");
        let bounds = loops.iter().map(|l| {
            let edges = l.iter().map(|(e, f)| self.add(format!("ORIENTED_EDGE('',*,*,#{e},{})", flag(*f)))).collect();
            let l = self.add(format!("EDGE_LOOP('',({}))", list(edges)));
            self.add(format!("FACE_BOUND('',#{l},.T.)"))
        }).collect();
        self.add(format!("ADVANCED_FACE('',({}),#{surface},{})", list(bounds), flag(sense)))
    }
    fn solid(&mut self, faces: &[u32]) -> u32 {
        let faces: Vec<String> = faces.iter().map(|i| format!("#{i}")).collect();
        let s = self.add(format!("CLOSED_SHELL('',({}))", faces.join(",")));
        self.add(format!("MANIFOLD_SOLID_BREP('',#{s})"))
    }
    /// A box from the origin, its top a flat plane or a flat B-spline surface.
    fn block(&mut self, size: V, spline: bool) -> u32 {
        let at = |i: usize| std::array::from_fn(|k| if i >> k & 1 == 1 { size[k] } else { 0.0 });
        let v: Vec<(u32, V)> = (0..8).map(|i| (self.vertex(at(i)), at(i))).collect();
        let mut edges = std::collections::HashMap::new();
        let mut faces = vec![];
        for (corners, z) in [
            ([0, 2, 3, 1], [0.0, 0.0, -1.0]), ([4, 5, 7, 6], UP), ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ([2, 6, 7, 3], [0.0, 1.0, 0.0]), ([0, 4, 6, 2], [-1.0, 0.0, 0.0]), ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
        ] {
            let l: Vec<(u32, bool)> = (0..4).map(|i| {
                let (a, b): (usize, usize) = (corners[i], corners[(i + 1) % 4]);
                let e = *edges.entry((a.min(b), a.max(b))).or_insert_with(|| self.line(v[a.min(b)], v[a.max(b)]));
                (e, a < b)
            }).collect();
            let surface = if spline && z == UP {
                let p: Vec<u32> = [4, 6, 5, 7].map(|i| self.triple("CARTESIAN_POINT", at(i))).to_vec();
                self.add(format!(
                    "B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#{},#{}),(#{},#{})),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.)",
                    p[0], p[1], p[2], p[3]
                ))
            } else {
                self.plane(at(corners[0]), z)
            };
            faces.push(self.face(surface, &[&l], true));
        }
        self.solid(&faces)
    }
    fn context(&mut self) -> u32 {
        let mm = self.add("(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.))");
        self.add(format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{mm})) REPRESENTATION_CONTEXT('',''))"))
    }
    /// A product showing `items`: its definition and its representation.
    fn product(&mut self, items: &[u32], context: u32) -> (u32, u32) {
        let items: Vec<String> = items.iter().map(|i| format!("#{i}")).collect();
        let rep = self.add(format!("SHAPE_REPRESENTATION('',({}),#{context})", items.join(",")));
        let def = self.add("PRODUCT_DEFINITION('','',$,$)");
        let shape = self.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{def})"));
        self.add(format!("SHAPE_DEFINITION_REPRESENTATION(#{shape},#{rep})"));
        (def, rep)
    }
    fn text(&self) -> String {
        format!("ISO-10303-21;\nHEADER;\n/* The DATA; below is a test's. */\nFILE_NAME('DATA;','','','','','','');\nENDSEC;\nDATA;\n{}ENDSEC;\nEND-ISO-10303-21;\n", self.data)
    }
    /// The file with `solid` as its one product.
    fn show(mut self, solid: u32) -> String {
        let c = self.context();
        self.product(&[solid], c);
        self.text()
    }
}

fn at(m: &Mesh, t: &[u32; 3]) -> [V; 3] {
    t.map(|i| m.positions[i as usize]).map(|p| [p.x, p.y, p.z])
}

/// The volume inside a mesh; every triangle must also face the way its normals do.
fn volume(m: &Mesh) -> f64 {
    m.triangles.iter().map(|t| {
        let [a, b, c] = at(m, t);
        let n = cross(sub(b, a), sub(c, a));
        let v = m.normals[t[0] as usize];
        assert!(len(n) < 1e-9 || dot(n, [v.x, v.y, v.z]) > 0.0, "a triangle at {a:?} faces the wrong way");
        dot(a, cross(b, c)) / 6.0
    }).sum()
}

fn holds(text: &str, wanted: f64) {
    let v = volume(&mesh(text).expect("the file reads"));
    assert!((v - wanted).abs() < 0.01 * wanted, "{v} instead of {wanted}");
}

/// A tube's side and its two ends, with or without a seam up its side.
fn cylinder(seam: bool) -> String {
    let mut s = Step::default();
    let ((low, a), (high, b)) = (s.circle(0.0, 1.0), s.circle(2.0, 1.0));
    let axes = s.axes([0.0; 3], UP, [1.0, 0.0, 0.0]);
    let round = s.add(format!("CYLINDRICAL_SURFACE('',#{axes},1.)"));
    let side = if seam {
        let up = s.line((a, [1.0, 0.0, 0.0]), (b, [1.0, 0.0, 2.0]));
        s.face(round, &[&[(low, true), (up, true), (high, false), (up, false)]], true)
    } else {
        s.face(round, &[&[(low, true)], &[(high, false)]], true)
    };
    let (floor, roof) = (s.plane([0.0; 3], UP), s.plane([0.0, 0.0, 2.0], UP));
    let (floor, roof) = (s.face(floor, &[&[(low, false)]], false), s.face(roof, &[&[(high, true)]], true));
    let solid = s.solid(&[side, floor, roof]);
    s.show(solid)
}

/// A ball of radius 2 cut at z = 1: the cap above the cut, or the rest.
fn cut_ball(cap: bool) -> String {
    let mut s = Step::default();
    let (cut, _) = s.circle(1.0, 3f64.sqrt());
    let axes = s.axes([0.0; 3], UP, [1.0, 0.0, 0.0]);
    let ball = s.add(format!("SPHERICAL_SURFACE('',#{axes},2.)"));
    let flat = s.plane([0.0, 0.0, 1.0], UP);
    let faces = [s.face(ball, &[&[(cut, cap)]], true), s.face(flat, &[&[(cut, !cap)]], !cap)];
    let solid = s.solid(&faces);
    s.show(solid)
}

#[test]
fn solids_hold_what_they_should() {
    for spline in [false, true] {
        let mut s = Step::default();
        let b = s.block([3.0, 4.0, 5.0], spline);
        holds(&s.show(b), 60.0);
    }
    holds(&cylinder(false), TAU);
    holds(&cylinder(true), TAU);
    holds(&cut_ball(true), 5.0 * PI / 3.0);
    holds(&cut_ball(false), 9.0 * PI);
}

/// CopperCraft's own box: the same volume as the kernel's mesh of it.
#[test]
fn the_kernel_agrees() {
    let text = include_str!("../../tests/box.step");
    let kernel = crate::mesh_by_kernel(text, true).expect("the kernel reads the box");
    holds(text, volume(&kernel));
}

#[test]
fn parts_go_where_the_assembly_puts_them() {
    let mut s = Step::default();
    let (block, c) = (s.block([1.0, 2.0, 3.0], false), s.context());
    let here = s.axes([0.0; 3], UP, [1.0, 0.0, 0.0]);
    let (part, part_rep) = s.product(&[here, block], c);
    // One moved along x, one turned a quarter round z and lifted.
    let places = [s.axes([10.0, 0.0, 0.0], UP, [1.0, 0.0, 0.0]), s.axes([0.0, 0.0, 7.0], UP, [0.0, 1.0, 0.0])];
    let (whole, whole_rep) = s.product(&places, c);
    for place in places {
        let used = s.add(format!("NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{whole},#{part},$)"));
        let shape = s.add(format!("PRODUCT_DEFINITION_SHAPE('','',#{used})"));
        let how = s.add(format!("ITEM_DEFINED_TRANSFORMATION('','',#{here},#{place})"));
        let rel = s.add(format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{part_rep},#{whole_rep}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{how}) SHAPE_REPRESENTATION_RELATIONSHIP())"
        ));
        s.add(format!("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{rel},#{shape})"));
    }
    let m = mesh(&s.text()).expect("the assembly reads");
    assert!((volume(&m) - 12.0).abs() < 1e-9);
    let ends = |half: &[[u32; 3]]| {
        half.iter().flat_map(|t| at(&m, t)).fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), p| {
            (std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k])))
        })
    };
    let (a, b) = m.triangles.split_at(m.triangles.len() / 2);
    let near = |a: V, b: V| len(sub(a, b)) < 1e-9;
    let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
    assert!(near(a0, [10.0, 0.0, 0.0]) && near(a1, [11.0, 2.0, 3.0]), "{a0:?} {a1:?}");
    assert!(near(b0, [-2.0, 0.0, 7.0]) && near(b1, [0.0, 1.0, 10.0]), "{b0:?} {b1:?}");
}

/// A fillet's outline has a seam, so it is the quarter it encloses even when it is written the
/// wrong way round, and not the other three quarters of the ring.
#[test]
fn a_seam_settles_which_part_of_a_ring_a_face_is() {
    let s = Surface::Torus { at: Frame::HERE, big: 1.3, small: 0.2 };
    let n = 48;
    let round = |v: f64| (0..n).map(move |i| [TAU * f64::from(i) / f64::from(n), v]);
    let up = |i: i32| [0.0, FRAC_PI_2 + FRAC_PI_2 * f64::from(i) / 8.0];
    let mut points: Vec<V> = round(FRAC_PI_2).chain((0..8).map(up)).map(|q| s.at(q).0).collect();
    let back: Vec<V> = round(PI).map(|q| s.at(q).0).collect();
    points.push(back[0]);
    points.extend(back[1..].iter().rev());
    points.extend((1..=8).rev().map(|i| s.at(up(i)).0));
    let wanted = TAU * 0.2 * (1.3 * FRAC_PI_2 - 0.2);
    for wrong in [false, true] {
        if wrong {
            points.reverse();
        }
        let mut out = Soup::default();
        face(&s, &[Loop { points: points.clone(), seam: true }], true, 1e-3, &mut out).unwrap();
        let area: f64 = out.triangles.iter().map(|t| {
            let [a, b, c] = t.map(|i| out.points[i as usize]);
            len(cross(sub(b, a), sub(c, a))) / 2.0
        }).sum();
        assert!((area - wanted).abs() < 0.02 * wanted, "{area} instead of {wanted}");
    }
}

/// What it doesn't know, it leaves to the kernel instead of drawing part of a model.
#[test]
fn a_file_it_cannot_read_whole_is_refused() {
    let good = cylinder(true);
    assert!(mesh(&good.replace("CYLINDRICAL_SURFACE", "OFFSET_SURFACE")).is_err());
    assert!(mesh(&good.replace("CIRCLE", "OFFSET_CURVE_3D")).is_err());
    assert!(mesh(&good[..good.len() / 2]).is_err());
    assert!(mesh("not a step file").is_err());
}
