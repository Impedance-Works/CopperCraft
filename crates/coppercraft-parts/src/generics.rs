//! The generic parts: one entry for each kind of part, over the library parts that its packages
//! and pinouts place. `generics.txt` holds the list.

mod parts;

pub(crate) use parts::all as parts;
pub use parts::later;
