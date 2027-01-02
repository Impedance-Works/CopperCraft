//! Which solids a file shows, where, and in what colour: its products, the parts placed in them
//! and its styles, by the same rules as the kernel's reader.

use super::solid::{Read, Shape, Solid, Units};
use super::text::{Arg, File};
use super::vec::Frame;
use coppercraft_3d::paint;
use std::collections::{BTreeMap, HashMap, HashSet};

/// The most places all solids together may have.
const MAX_PLACES: usize = 200_000;

pub struct Tree<'f, 'a> {
    file: &'f File<'a>,
    /// Representation: its items and its context.
    reps: HashMap<u32, (Vec<u32>, Option<u32>)>,
    links: HashMap<u32, Vec<u32>>,
    /// Product definition: its representations.
    shapes: BTreeMap<u32, Vec<u32>>,
    /// Product definition: the parts in it, as (occurrence, part).
    children: HashMap<u32, Vec<(u32, u32)>>,
    /// Occurrence: the relationship that places it.
    placed: HashMap<u32, u32>,
    colours: HashMap<u32, u32>,
    hidden: HashSet<u32>,
    solids: Vec<u32>,
}

fn is_solid(name: &str) -> bool {
    matches!(name, "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" | "FACETED_BREP" | "SHELL_BASED_SURFACE_MODEL")
}

/// Styles of lines, points and text, which don't colour a surface.
fn not_surface(name: &str) -> bool {
    matches!(
        name,
        "CURVE_STYLE" | "CURVE_STYLE_RENDERING" | "POINT_STYLE" | "SYMBOL_STYLE" | "TEXT_STYLE" | "NULL_STYLE" | "SURFACE_STYLE_BOUNDARY"
            | "SURFACE_STYLE_SILHOUETTE" | "SURFACE_STYLE_SEGMENTATION_CURVE" | "SURFACE_STYLE_CONTROL_GRID" | "SURFACE_STYLE_PARAMETER_LINE"
    )
}

pub type Found = Vec<(u32, Units, Vec<Frame>)>;

impl<'f, 'a> Tree<'f, 'a> {
    pub fn new(file: &'f File<'a>) -> Self {
        let mut t = Tree {
            file, reps: HashMap::new(), links: HashMap::new(), shapes: BTreeMap::new(), children: HashMap::new(), placed: HashMap::new(),
            colours: HashMap::new(), hidden: HashSet::new(), solids: vec![],
        };
        let (mut defined, mut drawn, mut placed) = (HashMap::new(), vec![], vec![]);
        let (mut styled, mut hide) = (HashMap::new(), vec![]);
        let mut ids = file.ids.clone();
        ids.sort_unstable();
        for id in ids {
            let name = file.name(id);
            if is_solid(name) {
                t.solids.push(id);
            }
            let rep = name.ends_with("REPRESENTATION") && !matches!(name, "SHAPE_DEFINITION_REPRESENTATION" | "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" | "PROPERTY_DEFINITION_REPRESENTATION");
            let wanted = matches!(
                name,
                "PRODUCT_DEFINITION_SHAPE" | "SHAPE_DEFINITION_REPRESENTATION" | "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" | "NEXT_ASSEMBLY_USAGE_OCCURRENCE"
                    | "SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP" | "STYLED_ITEM" | "OVER_RIDING_STYLED_ITEM" | "INVISIBILITY"
            );
            if !rep && !wanted {
                continue;
            }
            let Some(e) = file.get(id) else { continue };
            let a = e.args();
            let r = |i: usize| a.get(i).and_then(Arg::id);
            match (name, r(0), r(1), r(2), r(3)) {
                _ if rep => {
                    if let Some(items) = a.get(1).and_then(Arg::ids) {
                        t.reps.insert(id, (items, r(2)));
                    }
                }
                ("PRODUCT_DEFINITION_SHAPE", _, _, Some(d), _) => {
                    defined.insert(id, d);
                }
                ("SHAPE_DEFINITION_REPRESENTATION", Some(d), Some(r), ..) => drawn.push((d, r)),
                ("CONTEXT_DEPENDENT_SHAPE_REPRESENTATION", Some(r), Some(d), ..) => placed.push((r, d)),
                ("NEXT_ASSEMBLY_USAGE_OCCURRENCE", _, _, _, Some(parent)) => {
                    if let Some(child) = r(4).filter(|c| *c != parent) {
                        t.children.entry(parent).or_default().push((id, child));
                    }
                }
                ("SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP", _, _, Some(x), Some(y)) => {
                    t.links.entry(x).or_default().push(y);
                    t.links.entry(y).or_default().push(x);
                }
                ("STYLED_ITEM" | "OVER_RIDING_STYLED_ITEM", _, _, Some(item), _) => {
                    styled.insert(id, item);
                    if let Some(c) = a.get(1).and_then(|s| t.colour(s)) {
                        t.colours.entry(item).or_insert(paint::pack(Some(c)));
                    }
                }
                ("INVISIBILITY", ..) => hide.extend(a.first().and_then(Arg::ids).unwrap_or_default()),
                _ => {}
            }
        }
        for (d, r) in drawn {
            if let Some(p) = defined.get(&d) {
                t.shapes.entry(*p).or_default().push(r);
            }
        }
        for (r, d) in placed {
            if let Some(o) = defined.get(&d) {
                t.placed.insert(*o, r);
            }
        }
        t.hide(hide, &styled);
        t
    }

    /// Hides what the file marks invisible: styled items, layers, and all of a representation.
    fn hide(&mut self, mut queue: Vec<u32>, styled: &HashMap<u32, u32>) {
        let mut seen = HashSet::new();
        while let Some(id) = queue.pop() {
            let id = styled.get(&id).copied().unwrap_or(id);
            if !seen.insert(id) {
                continue;
            }
            if let Some(layer) = self.file.plain(id, "PRESENTATION_LAYER_ASSIGNMENT") {
                queue.extend(layer.get(2).and_then(Arg::ids).unwrap_or_default());
            } else if let Some((items, _)) = self.reps.get(&id) {
                self.hidden.extend(items);
                queue.extend(self.links.get(&id).into_iter().flatten());
            } else {
                self.hidden.insert(id);
            }
        }
    }

    /// The surface colour a list of styles leads to.
    fn colour(&self, styles: &Arg) -> Option<[f32; 3]> {
        fn refs(a: &Arg, out: &mut Vec<u32>) {
            match a {
                Arg::Ref(r) => out.push(*r),
                Arg::List(v) | Arg::Typed(v) => v.iter().for_each(|a| refs(a, out)),
                _ => {}
            }
        }
        let (mut queue, mut seen) = (vec![], HashSet::new());
        refs(styles, &mut queue);
        while let Some(id) = queue.pop() {
            if seen.len() > 64 || !seen.insert(id) {
                continue;
            }
            let e = self.file.get(id)?;
            match e.name() {
                n if not_surface(n) => {}
                "COLOUR_RGB" => {
                    let c = |i: usize| e.args().get(i).and_then(Arg::num).map(|c| c.clamp(0.0, 1.0) as f32);
                    return Some([c(1)?, c(2)?, c(3)?]);
                }
                "DRAUGHTING_PRE_DEFINED_COLOUR" => {
                    return Some(match e.args().first().and_then(Arg::text).unwrap_or("") {
                        "red" => [1.0, 0.0, 0.0],
                        "green" => [0.0, 1.0, 0.0],
                        "blue" => [0.0, 0.0, 1.0],
                        "yellow" => [1.0, 1.0, 0.0],
                        "magenta" => [1.0, 0.0, 1.0],
                        "cyan" => [0.0, 1.0, 1.0],
                        "black" => [0.0, 0.0, 0.0],
                        _ => [1.0, 1.0, 1.0],
                    });
                }
                _ => e.records.iter().flat_map(|r| &r.1).for_each(|a| refs(a, &mut queue)),
            }
        }
        None
    }

    /// An item's own colour, packed.
    pub fn colour_of(&self, id: u32) -> Option<u32> {
        self.colours.get(&id).copied()
    }

    /// Every visible solid, meshed once, and its places.
    pub fn solids(&self) -> Read<Vec<(Solid, Vec<Frame>)>> {
        self.found()?.into_iter().map(|(item, units, places)| {
            Ok((Shape { file: self.file, units }.solid(item, |i| self.colour_of(i))?, places))
        }).collect()
    }

    /// Every visible solid, its units and its places.
    pub fn found(&self) -> Read<Found> {
        let mut found: Found = vec![];
        let mut met = HashSet::new();
        let parts: HashSet<u32> = self.children.values().flatten().map(|c| c.1).collect();
        let roots: Vec<u32> = self.shapes.keys().chain(self.children.keys()).copied().filter(|p| !parts.contains(p)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let maps = self.reps.values().flat_map(|r| &r.0).any(|i| self.file.name(*i) == "MAPPED_ITEM");
        if maps && roots.len() > 1 {
            return Err("mapped parts among several products");
        }
        for p in roots {
            self.product(p, &Frame::HERE, 0, &mut found, &mut met)?;
        }
        if self.solids.iter().any(|s| !met.contains(s)) {
            return Err("a solid outside the products");
        }
        Ok(found)
    }

    fn product(&self, p: u32, at: &Frame, depth: usize, found: &mut Found, met: &mut HashSet<u32>) -> Read<()> {
        if depth > 32 {
            return Err("parts nested too deeply");
        }
        let own = self.linked(self.shapes.get(&p).map_or(&[], |r| r.as_slice()));
        let mut here = HashSet::new();
        for r in &own {
            self.items(*r, at, depth, found, met, &mut here)?;
        }
        for (occurrence, child) in self.children.get(&p).into_iter().flatten() {
            let how = self.placed.get(occurrence).ok_or("a part without a place")?;
            let place = self.place(*how, *child).ok_or("a part's place")?;
            self.product(*child, &at.after(&place), depth + 1, found, met)?;
        }
        Ok(())
    }

    /// The solids of a representation, and those of the ones mapped into it.
    fn items(&self, rep: u32, at: &Frame, depth: usize, found: &mut Found, met: &mut HashSet<u32>, here: &mut HashSet<(u32, [u64; 12])>) -> Read<()> {
        if depth > 32 {
            return Err("parts nested too deeply");
        }
        let Some((items, _)) = self.reps.get(&rep) else { return Ok(()) };
        for i in items {
            let name = self.file.name(*i);
            if is_solid(name) {
                met.insert(*i);
                let v = [at.x, at.y, at.z, at.o].concat();
                if self.hidden.contains(i) || !here.insert((*i, std::array::from_fn(|k| (v[k] + 0.0).to_bits()))) {
                    continue;
                }
                let units = self.units(rep).ok_or("a unit")?;
                match found.iter_mut().find(|f| f.0 == *i && f.1 == units) {
                    Some(f) => f.2.push(*at),
                    None => found.push((*i, units, vec![*at])),
                }
                if found.iter().map(|f| f.2.len()).sum::<usize>() > MAX_PLACES {
                    return Err("too many parts");
                }
            } else if name == "MAPPED_ITEM" {
                let (source, place) = self.mapped(rep, *i).ok_or("a mapped part")?;
                for r in self.linked(&[source]) {
                    self.items(r, &at.after(&place), depth + 1, found, met, here)?;
                }
            } else if name.contains("BREP") || name.contains("SOLID") || name.contains("TESSELLATED") {
                return Err("an item of another kind");
            }
        }
        Ok(())
    }

    fn mapped(&self, rep: u32, item: u32) -> Option<(u32, Frame)> {
        let a = self.file.plain(item, "MAPPED_ITEM")?;
        let map = self.file.get(a.get(1)?.id()?)?;
        let source = map.args().get(1)?.id()?;
        let to = Shape { file: self.file, units: self.units(rep)? }.frame(a.get(2)?.id()?)?;
        let from = Shape { file: self.file, units: self.units(source)? }.frame(map.args().first()?.id()?)?;
        Some((source, to.after(&from.back())))
    }

    /// Where a relationship puts the part `child`.
    fn place(&self, relationship: u32, child: u32) -> Option<Frame> {
        let e = self.file.get(relationship)?;
        let both = e.part("REPRESENTATION_RELATIONSHIP")?;
        let how = e.part("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")?.first()?.id()?;
        let how = self.file.plain(how, "ITEM_DEFINED_TRANSFORMATION")?;
        let reps = [both.get(2)?.id()?, both.get(3)?.id()?];
        let frame = |i: usize| Shape { file: self.file, units: self.units(reps[i])? }.frame(how.get(2 + i)?.id()?);
        let (first, second) = (frame(0)?, frame(1)?);
        let own = self.linked(self.shapes.get(&child)?);
        match reps.map(|r| own.contains(&r)) {
            [true, false] => Some(second.after(&first.back())),
            [false, true] => Some(first.after(&second.back())),
            _ => None,
        }
    }

    /// `roots` and every representation linked to them.
    fn linked(&self, roots: &[u32]) -> Vec<u32> {
        let (mut seen, mut stack) = (vec![], roots.to_vec());
        while let Some(r) = stack.pop() {
            if !seen.contains(&r) && seen.len() < 1024 {
                seen.push(r);
                stack.extend(self.links.get(&r).into_iter().flatten());
            }
        }
        seen
    }

    fn units(&self, rep: u32) -> Option<Units> {
        let context = self.file.get(self.reps.get(&rep)?.1?)?;
        let units = context.part("GLOBAL_UNIT_ASSIGNED_CONTEXT")?.first()?.ids()?;
        let one = |kind: &str| units.iter().find_map(|u| self.unit(*u, kind, 0));
        Some(Units { length: one("LENGTH_UNIT")? * 1000.0, angle: one("PLANE_ANGLE_UNIT").unwrap_or(1.0) })
    }

    /// One unit in metres or radians, if it is of this kind.
    fn unit(&self, id: u32, kind: &str, depth: usize) -> Option<f64> {
        let e = self.file.get(id)?;
        e.part(kind).filter(|_| depth < 4)?;
        if let Some(si) = e.part("SI_UNIT") {
            return Some(match si.first()?.word() {
                None => 1.0,
                Some("KILO") => 1e3,
                Some("DECI") => 1e-1,
                Some("CENTI") => 1e-2,
                Some("MILLI") => 1e-3,
                Some("MICRO") => 1e-6,
                Some("NANO") => 1e-9,
                Some(_) => return None,
            });
        }
        let measure = self.file.get(e.part("CONVERSION_BASED_UNIT")?.get(1)?.id()?)?;
        let (value, unit) = match measure.part("MEASURE_WITH_UNIT") {
            Some(m) => (m.first()?, m.get(1)?),
            None => (measure.args().first()?, measure.args().get(1)?),
        };
        Some(value.num()? * self.unit(unit.id()?, kind, depth + 1)?)
    }
}

