//! Sizes and boxes of sheet text, as drawn.

use super::*;

/// How far a designator and value set beside a part stand above and below its middle.
pub(super) const SIDE_GAP: Point = Point { x: 0, y: 300_000 };

/// How far text keeps from a no-connect mark's middle: the cross is 762 um each way, and text
/// beside it needs more room than text above or below, as pins sit 2.54 mm apart.
pub const NO_ERC_REACH: Point = Point { x: 1_524_000, y: 762_000 };

/// The box the capitals of a placed label cover, at the widths of Arial's letters.
pub fn label_rect(l: &LabelPlace) -> coppercraft_geom::Rect {
    label_rect_font(&crate::pcb::TextFont::Stroke, l)
}

/// [`label_rect`] for letters in `font`: measured in the font they are drawn in.
pub fn label_rect_font(font: &crate::pcb::TextFont, l: &LabelPlace) -> coppercraft_geom::Rect {
    label_rect_wide(l, font_width::width(&l.text, font, l.size))
}

/// [`label_rect`] for letters that measure `width` in the font they are drawn in.
pub fn label_rect_wide(l: &LabelPlace, width: i64) -> coppercraft_geom::Rect {
    let at = if l.flipped { l.at } else { text_baseline(l.at, l.anchor, l.size, l.angle) };
    caps_rect(width, at, l.anchor, l.size, l.angle)
}

/// Where the baseline (or middle, or tops of the capitals) of sheet text set by `anchor` on `at`
/// goes. Text set by its bottom stands on the bottom of its line, descenders included, as Altium
/// has it, so its baseline is a descent up; text set by its middle or top has its capitals there.
/// The canvas, the PDF and the boxes text is clicked and kept apart by all follow this.
pub fn text_baseline(at: Point, anchor: (f64, f64), h: i64, angle: f64) -> Point {
    if anchor.1 != 0.0 {
        return at;
    }
    at + Point { x: 0, y: (h as f64 * EM * DESCENT).round() as i64 }.rotated(angle)
}

/// The box of a power port's name, which `sch_look` puts at `at`: in the stroke font by its
/// baseline, in a TrueType face as any other text.
pub(super) fn power_rect(pp: &PowerPort, at: Point, anchor: (f64, f64)) -> coppercraft_geom::Rect {
    let h = pp.font.height();
    let at = if pp.font.face.is_stroke() { at } else { text_baseline(at, anchor, h, 0.0) };
    text_rect_font(&pp.font.face, &parse_overbar(&pp.net).0, at, anchor, h, 0.0)
}

/// Helvetica advance widths for ASCII 32..=126 in 1/1000 em (Arial's are the same).
const ADVANCE: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722,
    667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// How wide `text` is in ems of an Arial-like font.
pub fn text_ems(text: &str) -> f64 {
    text.chars().map(|c| if (' '..='~').contains(&c) { f64::from(ADVANCE[c as usize - 32]) } else { 556.0 }).sum::<f64>() / 1000.0
}

/// Capitals stand this fraction of a font's em (Arial and Helvetica).
pub const CAP: f64 = 0.716;

/// Descenders and underscores reach this fraction of the em below the baseline.
pub const DESCENT: f64 = 0.212;

/// A text size is a font height as Windows (and so Altium) gives it: the line, ascent plus
/// descent, not the em. Arial's em is this fraction of it.
pub const EM: f64 = 1.0 / 1.117;

/// The box the capitals of `text` cover in `font` at size `h`, anchored as drawn: `anchor` is the
/// fraction of its width and capital height on `at`.
pub(super) fn text_rect_font(font: &crate::pcb::TextFont, text: &str, at: Point, anchor: (f64, f64), h: i64, angle: f64) -> coppercraft_geom::Rect {
    caps_rect(font_width::width(text, font, h), at, anchor, h, angle)
}

fn caps_rect(w: i64, at: Point, anchor: (f64, f64), h: i64, angle: f64) -> coppercraft_geom::Rect {
    let h = (CAP * EM * h as f64) as i64;
    // Turned half round about its anchor, it lies on the other side of it.
    let half = (angle.rem_euclid(360.0) - 180.0).abs() < 1.0;
    let (ax, ay) = if half { (1.0 - anchor.0, 1.0 - anchor.1) } else { anchor };
    let (x0, y0) = (at.x - (ax * w as f64) as i64, at.y - (ay * h as f64) as i64);
    let turned = (angle.rem_euclid(180.0) - 90.0).abs() < 1.0;
    if turned {
        // Turned a quarter about its anchor: at 90 degrees the letters' tops point left and it
        // reads upwards; at 270 they point right and it reads downwards.
        let (x, y) = if angle.rem_euclid(360.0) < 180.0 { (1.0 - anchor.1, anchor.0) } else { (anchor.1, 1.0 - anchor.0) };
        let (x0, y0) = (at.x - (x * h as f64) as i64, at.y - (y * w as f64) as i64);
        return coppercraft_geom::Rect::new(Point { x: x0, y: y0 }, Point { x: x0 + h, y: y0 + w });
    }
    coppercraft_geom::Rect::new(Point { x: x0, y: y0 }, Point { x: x0 + w, y: y0 + h })
}

pub fn justify_anchor(j: Justify) -> (f64, f64) {
    match j {
        Justify::BottomLeft => (0.0, 0.0),
        Justify::BottomCentre => (0.5, 0.0),
        Justify::BottomRight => (1.0, 0.0),
        Justify::MiddleLeft => (0.0, 0.5),
        Justify::MiddleCentre => (0.5, 0.5),
        Justify::MiddleRight => (1.0, 0.5),
        Justify::TopLeft => (0.0, 1.0),
        Justify::TopCentre => (0.5, 1.0),
        Justify::TopRight => (1.0, 1.0),
    }
}
