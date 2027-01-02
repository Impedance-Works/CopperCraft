//! A STEP model's own geometry, to be copied into another STEP file: its solids as the file
//! writes them, where the file puts them and their colours.

use super::solid::Units;
use super::text;
use super::tree::Tree;
use super::vec::{V, mul};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// One solid of a model and every entity it needs, in the numbers of the model's own file.
pub struct OriginalSolid {
    item: u32,
    /// Whether it is a solid of faces, which an `ADVANCED_BREP_SHAPE_REPRESENTATION` may hold.
    pub advanced: bool,
    entities: Vec<u32>,
    /// Its own colour in the file, if it has one.
    pub colour: Option<[u8; 3]>,
    /// Faces and shells of it that have a colour of their own.
    painted: Vec<(u32, [u8; 3])>,
    /// Millimetres in one length unit of its numbers.
    pub length: f64,
    /// Radians in one angle unit of its numbers.
    pub angle: f64,
    /// Where the model puts it: the images of the X, Y and Z axes, then the origin in millimetres.
    pub places: Vec<[[f64; 3]; 4]>,
}

/// A model's solids, read from its STEP text.
pub struct Original<'a> {
    text: Cow<'a, str>,
    pub solids: Vec<OriginalSolid>,
    /// The box around the vertices of every solid where the model puts it, millimetres.
    pub bounds: ([f64; 3], [f64; 3]),
    /// Whether `bounds` are exact: every solid is made of planes and lines, so its vertices are its extremes.
    pub exact: bool,
}

/// A solid written into another file: its entity, and the entities that have their own colour.
pub struct Copied {
    pub solid: usize,
    pub painted: Vec<(usize, [u8; 3])>,
}

fn rgb(packed: u32) -> [u8; 3] {
    [(packed >> 16) as u8, (packed >> 8) as u8, packed as u8]
}

impl<'a> Original<'a> {
    /// The solids a STEP file shows. What the file holds that can't be followed is an error, which
    /// says what it is; nothing is guessed.
    pub fn read(bytes: Cow<'a, [u8]>) -> Result<Original<'a>, &'static str> {
        if bytes.len() > crate::MAX_STEP_BYTES {
            return Err("the file is too large");
        }
        // STEP is 7-bit text; any other byte is inside a name and is replaced when copied.
        let text = match bytes {
            Cow::Borrowed(b) => String::from_utf8_lossy(b),
            Cow::Owned(v) => Cow::Owned(String::from_utf8(v).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())),
        };
        let file = text::File::new(&text).ok_or("text that is not STEP")?;
        let tree = Tree::new(&file);
        let found = tree.found()?;
        let (mut solids, mut lo, mut hi, mut exact) = (vec![], [f64::MAX; 3], [f64::MIN; 3], true);
        for (item, Units { length, angle }, places) in found {
            let entities = closure(&file, item)?;
            exact &= entities.iter().all(|id| {
                matches!(
                    file.name(*id),
                    "CARTESIAN_POINT" | "VERTEX_POINT" | "DIRECTION" | "VECTOR" | "LINE" | "EDGE_CURVE" | "ORIENTED_EDGE" | "EDGE_LOOP"
                        | "FACE_BOUND" | "FACE_OUTER_BOUND" | "ADVANCED_FACE" | "FACE_SURFACE" | "PLANE" | "AXIS1_PLACEMENT" | "AXIS2_PLACEMENT_3D"
                        | "CLOSED_SHELL" | "OPEN_SHELL" | "ORIENTED_CLOSED_SHELL" | "POLY_LOOP" | "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS"
                        | "SHELL_BASED_SURFACE_MODEL"
                )
            });
            let places: Vec<[V; 4]> = places.iter().map(|f| [f.x, f.y, f.z, f.o]).collect();
            for id in &entities {
                let Some(p) = file.plain(*id, "VERTEX_POINT").and_then(|a| a.get(1)?.id()).and_then(|p| file.plain(p, "CARTESIAN_POINT")?.get(1)?.nums()) else { continue };
                let &[x, y, z] = p.as_slice() else { return Err("a point that is not in space") };
                let local = mul([x, y, z], length);
                for [ax, ay, az, o] in &places {
                    for k in 0..3 {
                        let v = ax[k] * local[0] + ay[k] * local[1] + az[k] * local[2] + o[k];
                        lo[k] = lo[k].min(v);
                        hi[k] = hi[k].max(v);
                    }
                }
            }
            let painted = entities.iter().filter(|id| **id != item).filter_map(|id| Some((*id, rgb(tree.colour_of(*id)?)))).collect();
            let advanced = matches!(file.name(item), "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS");
            solids.push(OriginalSolid { item, advanced, colour: tree.colour_of(item).map(rgb), painted, length, angle, places, entities });
        }
        if solids.is_empty() || lo[0] > hi[0] {
            return Err("no solid with corners");
        }
        Ok(Original { text, solids, bounds: (lo, hi), exact })
    }

    /// Writes every solid's entities to `put`, one to a line, numbered after `last`; `last` is
    /// left at the last number used. Only the numbers change: the geometry is the model's own.
    pub fn copy(&self, last: &mut usize, mut put: impl FnMut(&str)) -> Vec<Copied> {
        // The text was read once already, so it reads again.
        let Some(file) = text::File::new(&self.text) else { return vec![] };
        self.solids.iter().map(|s| {
            let number: HashMap<u32, usize> = s.entities.iter().enumerate().map(|(i, id)| (*id, *last + 1 + i)).collect();
            let mut line = String::new();
            for id in &s.entities {
                line.clear();
                line.push_str(&format!("#{}=", number[id]));
                for piece in pieces(file.raw(*id).unwrap_or_default()) {
                    match piece {
                        Piece::Ref(r) => line.push_str(&format!("#{}", number[&r])),
                        Piece::Text(t) => line.extend(t.chars().map(|c| if c.is_ascii() { c } else { '_' })),
                        Piece::Space => line.push(' '),
                    }
                }
                line.push_str(";\n");
                put(&line);
            }
            *last += s.entities.len();
            Copied { solid: number[&s.item], painted: s.painted.iter().map(|(id, c)| (number[id], *c)).collect() }
        }).collect()
    }
}

enum Piece<'a> {
    Ref(u32),
    Text(&'a str),
    /// A line break or a comment between two words.
    Space,
}

/// An entity's text cut at its references, line breaks and comments; strings are left whole.
fn pieces(raw: &str) -> Vec<Piece<'_>> {
    let b = raw.as_bytes();
    let (mut out, mut from, mut i) = (vec![], 0, 0);
    while i < b.len() {
        let (piece, next) = match b[i] {
            b'\'' => {
                i = b[i + 1..].iter().position(|c| *c == b'\'').map_or(b.len(), |k| i + k + 2);
                continue;
            }
            b'#' => {
                let digits = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
                let Some(n) = raw.get(i + 1..i + 1 + digits).and_then(|d| d.parse().ok()) else {
                    i += 1;
                    continue;
                };
                (Piece::Ref(n), i + 1 + digits)
            }
            b'\n' | b'\r' => (Piece::Space, i + 1),
            b'/' if b.get(i + 1) == Some(&b'*') => (Piece::Space, raw[i + 2..].find("*/").map_or(b.len(), |k| i + k + 4)),
            _ => {
                i += 1;
                continue;
            }
        };
        if from < i {
            out.push(Piece::Text(&raw[from..i]));
        }
        out.push(piece);
        (i, from) = (next, next);
    }
    if from < b.len() {
        out.push(Piece::Text(&raw[from..]));
    }
    out
}

/// `item` and every entity it refers to, in no particular order: STEP needs none.
fn closure(file: &text::File<'_>, item: u32) -> Result<Vec<u32>, &'static str> {
    let (mut out, mut seen) = (vec![item], HashSet::from([item]));
    let mut at = 0;
    while at < out.len() {
        let raw = file.raw(out[at]).ok_or("a reference to an entity that is missing")?;
        for piece in pieces(raw) {
            if let Piece::Ref(r) = piece
                && seen.insert(r)
            {
                out.push(r);
            }
        }
        at += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::Original;

    const BOX: &str = include_str!("../../tests/box.step");

    fn corners(text: &str) -> ([f64; 3], [f64; 3]) {
        Original::read(text.as_bytes().into()).expect("the box reads").bounds
    }

    #[test]
    fn a_copy_keeps_the_solid_and_its_units() {
        let model = Original::read(BOX.as_bytes().into()).unwrap();
        assert_eq!((model.solids.len(), model.solids[0].places.len(), model.solids[0].length), (1, 1, 1.0));
        assert_eq!(model.bounds, ([0.0, 0.0, 0.0], [10.0, 4.0, 2.0]));
        // The same box in centimetres is ten times the size.
        assert_eq!(corners(&BOX.replace(".MILLI.,.METRE.", ".CENTI.,.METRE.")).1, [100.0, 40.0, 20.0]);
        let (mut last, mut text) = (7000, String::new());
        let copied = model.copy(&mut last, |line| text.push_str(line));
        let ids: Vec<usize> = text.lines().map(|l| l.strip_prefix('#').unwrap().split('=').next().unwrap().parse().unwrap()).collect();
        assert_eq!(ids, (7001..=last).collect::<Vec<_>>(), "one entity a line, numbered in turn");
        assert!(text.contains(&format!("#{}=MANIFOLD_SOLID_BREP(", copied[0].solid)));
        for (_, after) in text.match_indices('#').map(|(i, _)| text.split_at(i + 1)) {
            let n: usize = after.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap();
            assert!(n > 7000 && n <= last, "#{n} points outside the copy");
        }
    }

    #[test]
    fn what_is_not_a_model_is_refused() {
        assert!(Original::read(b"not a step file".as_slice().into()).is_err());
        let gone = BOX.replacen("CARTESIAN_POINT", "NOT_A_POINT", 100);
        assert!(Original::read(gone.into_bytes().into()).is_err());
    }
}
