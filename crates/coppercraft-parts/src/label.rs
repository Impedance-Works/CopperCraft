//! Where a part's designator sits: centred above its courtyard and just clear of it, reading left
//! to right. Text is anchored at its bottom left, so centring it needs the name it will show:
//! [`centre_designator`] does it in the library and [`name_texts`] again when a part goes on a board.

use crate::tidy::pad_rect;
use coppercraft_model::geom::{Coord, Placement, Point, Rect, pt};
use coppercraft_model::pcb::{self, Footprint, Layer, Text};

/// Clear space between the courtyard and the designator's ink.
const GAP: Coord = 250_000;
/// The name a library footprint is centred for: most are a letter or two and a digit.
const TYPICAL: &str = "U1";

/// The box a rectangle covers once placed.
pub fn world_rect(pl: &Placement, r: Rect) -> Rect {
    [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)].into_iter().map(|p| pl.apply(p)).collect()
}

/// A placed footprint's box: its courtyard, else its pads.
pub fn part_box(fp: &Footprint, pl: &Placement) -> Rect {
    let courtyard: Rect = fp.items.iter().filter_map(|i| if let pcb::Kind::Track { layer, a, b, .. } = &i.kind { layer.is_courtyard().then_some([*a, *b]) } else { None }).flatten().collect();
    let pads = || fp.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some(pad_rect(p)) } else { None }).fold(Rect::EMPTY, Rect::union);
    let r = if courtyard.is_empty() { pads() } else { courtyard };
    world_rect(pl, if r.is_empty() { Rect::new(Point::ZERO, Point::ZERO) } else { r })
}

/// The box a footprint text covers once placed, as the Gerber plots it.
pub fn text_box(pl: &Placement, t: &Text, shown: &str) -> Rect {
    let local = Text { text: shown.into(), ..t.clone() };
    let placed = coppercraft_shapes::font::placed_text(&local, pl);
    let r: Rect = coppercraft_shapes::font::board_text(&placed).into_iter().flat_map(|(a, b)| [a, b]).collect();
    if r.is_empty() { Rect::new(pl.apply(t.at), pl.apply(t.at)) } else { r }
}

/// Put a text at `cell` around the box `bx`, reading left to right on the board. `cell` is a column
/// (-1 left, 0 centre, 1 right) and a row (-1 below, 0 middle, 1 above); `gap` is to the middle of the strokes.
pub fn put_text(t: &mut Text, shown: &str, pl: &Placement, bx: Rect, cell: (i8, i8), gap: Coord) {
    // Upright on the board: the world angle 0 taken back into the footprint frame.
    t.angle = (if pl.mirror { pl.rotation } else { -pl.rotation }).rem_euclid(360.0);
    let tb = text_box(pl, t, shown);
    let (w, h) = (tb.width(), tb.height());
    let x = match cell.0 {
        -1 if cell.1 == 0 => bx.min.x - gap - w,
        -1 => bx.min.x,
        1 if cell.1 == 0 => bx.max.x + gap,
        1 => bx.max.x - w,
        _ => (bx.min.x + bx.max.x - w) / 2,
    };
    let y = match cell.1 {
        1 => bx.max.y + gap,
        -1 => bx.min.y - gap - h,
        _ => (bx.min.y + bx.max.y - h) / 2,
    };
    t.at = pl.unapply(pl.apply(t.at) + pt(x, y) - tb.min);
}

fn above(t: &mut Text, shown: &str, pl: &Placement, bx: Rect) {
    put_text(t, shown, pl, bx, (0, 1), GAP + t.stroke / 2);
}

fn is_designator(t: &Text) -> bool {
    t.text == ".Designator" && matches!(t.layer, Layer::TopOverlay | Layer::BottomOverlay)
}

/// Centre a generated footprint's designator above its courtyard. Call it once the courtyard is final.
pub(crate) fn centre_designator(fp: &mut Footprint) {
    let flat = Placement::default();
    let bx = part_box(fp, &flat);
    for i in &mut fp.items {
        if let pcb::Kind::Text(t) = &mut i.kind
            && is_designator(t)
        {
            above(t, TYPICAL, &flat, bx);
        }
    }
}

/// Write `designator` into a footprint going on a board at `pl`. A designator still where
/// [`centre_designator`] puts it is centred again for this name and turned upright; one its
/// library put elsewhere (an imported or hand-drawn footprint) keeps that place.
pub fn name_texts(fp: &mut Footprint, designator: &str, pl: &Placement) {
    let flat = Placement::default();
    let (home, bx) = (part_box(fp, &flat), part_box(fp, pl));
    for i in &mut fp.items {
        let pcb::Kind::Text(t) = &mut i.kind else { continue };
        if is_designator(t) {
            let mut standard = t.clone();
            above(&mut standard, TYPICAL, &flat, home);
            if (standard.at.x - t.at.x).abs() <= 2 && (standard.at.y - t.at.y).abs() <= 2 && standard.angle == t.angle {
                above(t, designator, pl, bx);
            }
        }
        t.text = t.text.replace(".Designator", designator);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_true_type_text_box_is_where_its_ink_is() {
        use coppercraft_model::pcb::{Layer, TextFont};
        let t = Text { layer: Layer::TopOverlay, at: pt(1_000_000, 0), text: "NOTE".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: false, font: TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false }, text_box: None, on_baseline: true };
        let r = text_box(&Placement::default(), &t, "NOTE");
        let ink: Rect = coppercraft_shapes::font::board_outline(&t).iter().flat_map(|p| p.outline.iter().copied()).collect();
        assert_eq!(r, ink);
    }
}
