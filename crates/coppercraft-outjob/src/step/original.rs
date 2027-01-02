//! Parts whose 3D model is written with its own STEP geometry: each model once, placed where
//! the part stands. A part whose model can't be copied faithfully stays as triangles.

use super::{Data, V, fine, num, refs, text, unit};
use coppercraft_3d::{BodyInfo, Mesh, Models, Source, Vec3, Xf, board, bodies};
use coppercraft_model::{Project, pcb};
use coppercraft_models::{Original, OriginalSolid};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

type Colour = (u8, u8, u8);

/// One model of one part: which model, the colour of what the model leaves uncoloured and the
/// way from the model's own space to the board's.
struct Use {
    part: usize,
    model: usize,
    colour: Colour,
    xf: Xf,
}

#[derive(Default)]
pub(super) struct Originals<'p> {
    models: Vec<Original<'p>>,
    uses: Vec<Use>,
    /// The parts (by index on the board) written this way.
    pub parts: HashSet<usize>,
    /// Parts whose model is written as triangles, by the reason.
    pub triangles: BTreeMap<&'static str, Vec<String>>,
    /// The models read, by the hash of their file.
    read: HashMap<u64, Result<usize, &'static str>>,
}

/// The box around a mesh, millimetres.
fn around(m: &Mesh) -> (V, V) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &m.positions {
        for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (lo, hi)
}

/// Whether the model's solids stand where its mesh is and are as big: a file read with the
/// wrong unit or a part left out would not. `exact` bounds are checked both ways.
fn fits((lo, hi): (V, V), mesh: &Mesh, exact: bool) -> bool {
    let (a, b) = around(mesh);
    let size = (0..3).map(|k| b[k] - a[k]).fold(0.0, f64::max);
    let slack = (size * 0.01).max(0.05);
    if exact {
        return (0..3).all(|k| (lo[k] - a[k]).abs() <= slack && (hi[k] - b[k]).abs() <= slack);
    }
    (0..3).all(|k| lo[k] >= a[k] - slack && hi[k] <= b[k] + slack) && (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max) >= size * 0.3
}

impl<'p> Originals<'p> {
    /// The parts of `board` whose every model can be copied as it is.
    pub fn find(project: &'p Project, board: &pcb::Board, infos: &[BodyInfo], thickness: f64, models: &dyn Models) -> Self {
        let mut out = Originals::default();
        let mut known: HashMap<coppercraft_3d::ModelRef, Result<usize, &'static str>> = HashMap::new();
        for (part, (c, info)) in board.components.iter().zip(infos).enumerate() {
            if !matches!(info.source, Source::Model(_)) {
                continue;
            }
            let frame = bodies::Frame::new(c, thickness + board::COPPER, -board::COPPER);
            let (wanted, placed) = (bodies::models_of(c), bodies::placed(c, &frame, models));
            // A model that can't be read is warned about already; the part stays as it is drawn.
            if wanted.len() != placed.len() {
                continue;
            }
            let uses: Result<Vec<Use>, &'static str> = wanted.iter().zip(&placed).map(|((r, body), p)| {
                if let Some(pl) = body.and_then(|b| b.placement)
                    && pl.scaled()
                {
                    return Err(if pl.scale.iter().product::<f64>() < 0.0 { "the part mirrors the model" } else { "the part stretches the model" });
                }
                if p.xf.flips() {
                    return Err("the part mirrors the model");
                }
                let model = match known.get(r) {
                    Some(m) => *m,
                    None => {
                        let bytes = coppercraft_models::step_bytes(project, r).ok_or("its STEP file is not at hand")?;
                        let mut hash = DefaultHasher::new();
                        bytes.hash(&mut hash);
                        let hash = hash.finish();
                        let m = match out.read.get(&hash) {
                            Some(m) => *m,
                            None => {
                                let m = Original::read(bytes).map(|m| {
                                    out.models.push(m);
                                    out.models.len() - 1
                                });
                                out.read.insert(hash, m);
                                m
                            }
                        };
                        known.insert(r.clone(), m);
                        m
                    }
                }?;
                if !fits(out.models[model].bounds, &p.mesh, out.models[model].exact) {
                    return Err("its solids do not match what its mesh shows");
                }
                Ok(Use { part, model, colour: (p.colour.0, p.colour.1, p.colour.2), xf: p.xf })
            }).collect();
            match uses {
                Ok(uses) => {
                    out.uses.extend(uses);
                    out.parts.insert(part);
                }
                Err(why) => out.triangles.entry(why).or_default().push(info.designator.clone()),
            }
        }
        out
    }

    /// What to tell the user about the models written as triangles.
    pub fn warnings(&self) -> impl Iterator<Item = String> {
        self.triangles.iter().map(|(why, parts)| {
            let mut named = parts.iter().take(10).cloned().collect::<Vec<_>>().join(", ");
            if parts.len() > 10 {
                named.push_str(&format!(" and {} more", parts.len() - 10));
            }
            format!("{} parts have their 3D model written as triangles, not as its own STEP geometry ({why}): {named}", parts.len())
        })
    }

    /// Writes each model's geometry once and places it for every part: returns the `MAPPED_ITEM`s.
    /// `axis` is the placement at the origin; coloured entities are added to `styled`.
    pub fn write(&self, d: &mut Data<'_>, infos: &[BodyInfo], axis: usize, styled: &mut Vec<(usize, Colour, bool)>) -> Vec<usize> {
        let mut contexts: Vec<((u64, u64), usize)> = vec![];
        let mut maps: HashMap<(usize, Option<Colour>), Vec<usize>> = HashMap::new();
        let mut items = vec![];
        for u in &self.uses {
            let model = &self.models[u.model];
            // A model that colours all its solids is the same whatever the part's colour.
            let key = (u.model, model.solids.iter().any(|s| s.colour.is_none()).then_some(u.colour));
            let maps = maps.entry(key).or_insert_with(|| {
                let mut last = d.n;
                let copied = model.copy(&mut last, |line| d.put(line));
                d.n = last;
                copied.iter().zip(&model.solids).map(|(c, s)| {
                    let ctx = context(d, &mut contexts, s);
                    styled.push((c.solid, s.colour.map_or(u.colour, |c| (c[0], c[1], c[2])), false));
                    styled.extend(c.painted.iter().map(|(id, c)| (*id, (c[0], c[1], c[2]), false)));
                    d.solids += 1;
                    let kind = if s.advanced { "ADVANCED_BREP_SHAPE_REPRESENTATION" } else { "SHAPE_REPRESENTATION" };
                    let rep = d.add(&format!("{kind}('',({}),#{ctx})", refs(&[axis, c.solid])));
                    d.add(&format!("REPRESENTATION_MAP(#{axis},#{rep})"))
                }).collect()
            });
            for (map, solid) in maps.iter().zip(&model.solids) {
                for place in &solid.places {
                    let [x, _, z, o] = place.map(|[x, y, z]| Vec3::new(x, y, z));
                    let (o, z, x) = (u.xf.p(o), u.xf.d(z), u.xf.d(x));
                    let (z, x) = (unit([z.x, z.y, z.z]), unit([x.x, x.y, x.z]));
                    let o = d.uniq(&format!("CARTESIAN_POINT('',({},{},{}))", num(o.x), num(o.y), num(o.z)));
                    let z = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(z[0]), fine(z[1]), fine(z[2])));
                    let x = d.uniq(&format!("DIRECTION('',({},{},{}))", fine(x[0]), fine(x[1]), fine(x[2])));
                    let at = d.add(&format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"));
                    items.push(d.add(&format!("MAPPED_ITEM('{}',#{map},#{at})", text(&infos[u.part].designator))));
                }
            }
        }
        items
    }
}

/// The geometric context for a model's own units, each written once.
fn context(d: &mut Data<'_>, have: &mut Vec<((u64, u64), usize)>, s: &OriginalSolid) -> usize {
    let key = (s.length.to_bits(), s.angle.to_bits());
    if let Some((_, id)) = have.iter().find(|h| h.0 == key) {
        return *id;
    }
    const MILLI: &str = "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))";
    const RADIAN: &str = "(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))";
    let len = if s.length == 1.0 {
        d.add(MILLI)
    } else if s.length == 1000.0 {
        d.add("(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT($,.METRE.))")
    } else {
        let mm = d.add(MILLI);
        let exponents = d.add("DIMENSIONAL_EXPONENTS(1.,0.,0.,0.,0.,0.,0.)");
        let size = d.add(&format!("LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),#{mm})", fine(s.length)));
        d.add(&format!("(CONVERSION_BASED_UNIT('UNIT',#{size})LENGTH_UNIT()NAMED_UNIT(#{exponents}))"))
    };
    let mut angle = d.add(RADIAN);
    if (s.angle - 1.0).abs() > 1e-12 {
        let exponents = d.add("DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.)");
        let size = d.add(&format!("PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE({}),#{angle})", fine(s.angle)));
        angle = d.add(&format!("(CONVERSION_BASED_UNIT('DEGREE',#{size})NAMED_UNIT(#{exponents})PLANE_ANGLE_UNIT())"));
    }
    let solid = d.add("(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let unc = d.add(&format!("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE({}),#{len},'distance_accuracy_value','')", fine(0.005 / s.length)));
    let id = d.add(&format!("(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len},#{angle},#{solid}))REPRESENTATION_CONTEXT('','3D'))"));
    have.push((key, id));
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_mesh(lo: V, hi: V) -> Mesh {
        let mut m = Mesh::default();
        for i in 0..8 {
            m.positions.push(Vec3::new(
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ));
        }
        m
    }

    #[test]
    fn a_mesh_of_another_size_is_not_the_models_own() {
        let (lo, hi) = ([0.0, 0.0, 0.0], [10.0, 4.0, 2.0]);
        assert!(fits((lo, hi), &box_mesh(lo, hi), true));
        assert!(!fits((lo, hi), &box_mesh([0.0, 0.0, 0.0], [20.0, 8.0, 4.0]), true));
        assert!(!fits((lo, hi), &box_mesh([0.0, 0.0, 0.0], [20.0, 4.0, 2.0]), true));
    }
}
