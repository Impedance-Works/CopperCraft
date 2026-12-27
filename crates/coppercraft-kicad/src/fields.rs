//! A part's texts as KiCad's symbol fields, where our schematic draws them.

use crate::util::quarter;
use coppercraft_model::geom::{Placement, Point, pt};
use coppercraft_model::sch::{LabelPlace, text_baseline};
use coppercraft_model::sch_look::TEXT_H;

/// The size KiCad gives schematic text, and ours without a size of its own, in millimetres.
pub const TEXT_MM: f64 = 1.27;

/// A field's place on our sheet, with the angle and justification to write.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub at: Point,
    pub angle: f64,
    pub justify: String,
    pub size: f64,
}

/// `l` as a field of a symbol placed as `symbol`. KiCad turns and mirrors a field with its symbol
/// and then sets the text upright in the box that gives, so the angle and the justification
/// written are the ones the symbol turns into ours.
pub fn field(l: &LabelPlace, symbol: &Placement) -> Field {
    let read = quarter(l.angle);
    let sideways = |a: f64| quarter(a).rem_euclid(180.0) == 90.0;
    let angle = if sideways(read) != sideways(symbol.rotation) { 90.0 } else { 0.0 };
    let turn = Placement { at: Point::ZERO, rotation: quarter(symbol.rotation), mirror: symbol.mirror };
    // Which way the field's right and up point once turned, against ours: 1 the same, -1 opposite.
    let way = |a: f64| turn.apply(pt(1, 0).rotated(angle + a)).dot(pt(1, 0).rotated(read + a)) as f64;
    let word = |from: f64, way: f64, near, far| match (0.5 - from) * way {
        s if s > 0.25 => near,
        s if s < -0.25 => far,
        _ => "",
    };
    let justify = format!("{} {}", word(l.anchor.0, way(0.0), "left", "right"), word(l.anchor.1, way(90.0), "bottom", "top"));
    let at = if l.flipped { l.at } else { text_baseline(l.at, l.anchor, l.size, l.angle) };
    Field { at, angle, justify: justify.trim().into(), size: TEXT_MM * l.size as f64 / TEXT_H as f64 }
}
