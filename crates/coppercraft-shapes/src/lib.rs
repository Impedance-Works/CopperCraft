//! Board objects as exact shapes on the board: where a footprint's object lands ([`Place`]), which
//! copper layers it is on ([`Copper`]) and what it covers there ([`Shape`], [`Copper::pad`],
//! [`drills`]), and what rule scopes see of it ([`Info`]). [`each_piece`] lists all of a board's
//! copper that way. The Gerbers, DRC, pours and drawings all start here and keep only their own last
//! step: apertures, polygons with a tolerance, or pixels.

mod copper;
pub mod font;
mod hole;
mod info;
mod list;
pub mod overlay;
mod pad;
mod place;
mod shape;
pub mod table;
#[cfg(test)]
mod tests;
pub mod ttf;

pub use copper::{Copper, PadOn, Removed};
pub use coppercraft_model::copper::position as layer_pos;
pub use hole::{Drill, covers, drills, hole_ends, slot_length, span_name};
pub use info::{Classed, Info, Nets};
pub use list::{Cover, Piece, Role, each_piece};
pub use pad::{Corners, PadOutline, corner_radius, octagon, pad_outline, pad_ring, rounded_rect};
pub use place::Place;
pub use shape::{Shape, cutouts, less, rings};
