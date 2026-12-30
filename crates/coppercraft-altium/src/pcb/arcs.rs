//! Arcs6: circular arcs and full circles.
//!
//! Main subrecord: header (13), centre x, y, radius (i32), start and end angle (f64 degrees),
//! width (i32). A full circle has start 0 and end 360.

use super::prim::{Primitive, f64_field, i32_field, prim_type, union_field};

prim_type!(Arc, super::prim::kind::ARC, 0, Some(52));

impl Arc {
    i32_field!(cx, set_cx, 13);
    i32_field!(cy, set_cy, 17);
    i32_field!(radius, set_radius, 21);
    f64_field!(start_angle, set_start_angle, 25);
    f64_field!(end_angle, set_end_angle, 33);
    i32_field!(width, set_width, 41);
    union_field!(48);
}
