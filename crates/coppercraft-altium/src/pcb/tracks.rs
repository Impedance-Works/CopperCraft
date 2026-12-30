//! Tracks6: straight copper or drawing segments.
//!
//! Main subrecord: header (13 bytes), x1, y1, x2, y2, width (i32 each), then bytes we keep
//! opaque (keepout restrictions, flags, ...).

use super::prim::{Primitive, i32_field, prim_type, union_field};

prim_type!(Track, super::prim::kind::TRACK, 0, Some(41));

impl Track {
    i32_field!(x1, set_x1, 13);
    i32_field!(y1, set_y1, 17);
    i32_field!(x2, set_x2, 21);
    i32_field!(y2, set_y2, 25);
    i32_field!(width, set_width, 29);
    union_field!(36);
}
