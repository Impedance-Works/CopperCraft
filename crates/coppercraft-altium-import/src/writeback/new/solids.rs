//! What Altium works out itself about a 3D body: the checksum of a STEP model, and the place of a
//! body that is a plain solid.

use super::norm;
use coppercraft_altium::pcb::{OutlineVertex, nm_to_units};
use coppercraft_model::geom::Placement;
use coppercraft_model::pcb::Body;

/// The CHECKSUM of a model: each byte of the STEP data times its place, the first counted as 1.
pub(super) fn checksum(step: &[u8]) -> u32 {
    step.iter().zip(0u32..).fold(0, |sum, (&b, at)| sum.wrapping_add(at.max(1).wrapping_mul(b.into())))
}

/// Where a body is on the board, in units and degrees.
pub(super) struct Place {
    pub at: (i32, i32),
    pub angle: f64,
    /// About X, Y and Z.
    pub rotation: [f64; 3],
    pub dz: i32,
    /// Of a cylinder or sphere.
    pub radius: i32,
}

/// The place of `body`, of Altium's MODELTYPE `kind`, in the part at `part`; `verts` is its outline
/// on the board, and `embedded` that its STEP model is in the file.
pub(super) fn place(kind: &str, body: &Body, embedded: bool, verts: &[OutlineVertex], part: &Placement) -> Place {
    if let Some(plain) = plain(kind, body, verts) {
        return plain;
    }
    let mp = if embedded { body.model_place() } else { body.placement.unwrap_or_default() };
    let at = part.apply(mp.offset);
    let angle = norm(if part.mirror { part.rotation + 180.0 - mp.angle } else { part.rotation + mp.angle });
    Place { at: (nm_to_units(at.x), nm_to_units(at.y)), angle, rotation: mp.rotation, dz: nm_to_units(mp.dz), radius: 0 }
}

/// A plain solid is on the middle of its outline and not turned. None for a STEP model, or a body
/// with a place of its own.
fn plain(kind: &str, body: &Body, verts: &[OutlineVertex]) -> Option<Place> {
    if body.has_model() || body.placement.is_some() {
        return None;
    }
    let ends = |of: fn(&OutlineVertex) -> i32| Some((verts.iter().map(of).min()?, verts.iter().map(of).max()?));
    let ((x0, x1), (y0, y1)) = (ends(|v| v.x)?, ends(|v| v.y)?);
    let (standoff, tall) = (nm_to_units(body.standoff), nm_to_units(body.height - body.standoff));
    let (dz, radius) = match kind {
        "0" => (0, 0),
        "2" => (standoff, (x1 - x0) / 2),
        "3" => (standoff + tall / 2, tall / 2),
        _ => return None,
    };
    Some(Place { at: (x0 + (x1 - x0) / 2, y0 + (y1 - y0) / 2), angle: 0.0, rotation: [0.0; 3], dz, radius })
}
