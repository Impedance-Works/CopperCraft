//! A quick STEP reader for the 3D view: straight from the text to triangles.
//!
//! The kernel builds an exact solid from a file first, which takes seconds for some connectors.
//! A picture needs only the triangles, so this reads the usual kinds of solid, surface and curve
//! and meshes each face over its own outline. Anything it doesn't fully understand is an error
//! for the whole file, and the kernel reads that file instead. Exports always use the kernel. The
//! body clearance check uses these meshes only for rough bounds: parts that could clash are meshed
//! by the kernel.

mod curve;
mod solid;
mod surface;
#[cfg(test)]
mod tests;
mod text;
mod tree;
mod trim;
mod vec;

use cad_mesh::Mesh;
use cad_values::Vec3;

/// The colour of an item the file gives none.
const NO_COLOUR: u32 = u32::MAX;

/// The most triangles a file may have, all its parts counted.
const MAX_TRIANGLES: usize = 8_000_000;

/// A STEP file's visible bodies as one mesh in millimetres, or what this reader can't do.
pub fn mesh(text: &str) -> Result<Mesh, &'static str> {
    let file = text::File::new(text).ok_or("the file's text")?;
    let tree = tree::Tree::new(&file);
    let mut out = Mesh::default();
    let plain = coppercraft_3d::paint::pack(None);
    let vec = |v: vec::V| Vec3::new(v[0], v[1], v[2]);
    for (solid, places) in tree.solids()? {
        for at in &places {
            if out.triangles.len() + solid.soup.triangles.len() > MAX_TRIANGLES {
                return Err("too many triangles");
            }
            let base = out.positions.len() as u32;
            out.positions.extend(solid.soup.points.iter().map(|p| vec(at.put(*p))));
            out.normals.extend(solid.soup.normals.iter().map(|n| vec(at.turn(*n))));
            out.triangles.extend(solid.soup.triangles.iter().map(|t| t.map(|k| k + base)));
            out.tri_face.extend(solid.colours.iter().map(|c| if *c == NO_COLOUR { plain } else { *c }));
        }
    }
    if out.triangles.is_empty() || out.positions.iter().any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite())) {
        return Err("no triangles");
    }
    Ok(out)
}
