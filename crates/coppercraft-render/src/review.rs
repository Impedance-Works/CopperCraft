//! A picture of the place a review comment is on, with its markup over the design.

use super::*;
use coppercraft_model::review::Markup;

/// The colour of review markup, in the app and in pictures.
pub const REVIEW_COLOR: u32 = 0xA03CFF;

/// The height of review text on a board and on a sheet.
pub const fn review_text_height(board: bool) -> Coord {
    if board { 1_000_000 } else { 2_540_000 }
}

/// Markup shapes over a drawn board or sheet; `width` is the line width in canvas units.
pub fn draw_markup(v: &mut View, shapes: &[Markup], unit: Coord, width: f32) {
    v.tint = Default::default();
    for shape in shapes {
        for path in shape.paths(unit) {
            v.polyline(&path, width, REVIEW_COLOR, 255, false);
        }
        if let Markup::Text { at, text } = shape {
            v.text(text, *at, unit, 0.0, false, (0.0, 0.0), width * 0.7, REVIEW_COLOR);
        }
    }
}

/// Board or sheet `index` round comment `number` at `at` as a PNG: the design (a sheet with its
/// border and title block), the comment's markup, a dot on the spot and the number beside it.
pub fn review_png(project: &coppercraft_model::Project, board: bool, index: usize, number: u64, at: Point, shapes: &[Markup], size: u32) -> Result<Vec<u8>, String> {
    let unit = review_text_height(board);
    let mut extent: Rect = std::iter::once(at).chain(shapes.iter().flat_map(Markup::points)).collect();
    for shape in shapes {
        if let Markup::Text { at, text } = shape {
            extent = std::iter::once(extent.min).chain([extent.max, pt(at.x + unit * text.chars().count() as i64, at.y + unit)]).collect();
        }
    }
    // Enough of the design round it to say where it is.
    let least = unit * 16;
    let extent = extent.inflate(unit * 4 + (least - extent.width().max(extent.height())).max(0) / 2);
    let flat = if board {
        project.boards.get(index).ok_or_else(|| format!("no board {index}"))?;
        Some(panel::shown(project, index)?)
    } else {
        None
    };
    let sheet = if board { None } else { Some(project.sheets.get(index).ok_or_else(|| format!("no sheet {index}"))?) };
    let background = sheet.map_or(0x2B2B2B, |s| coppercraft_model::frame::paper_color(s));
    let mut pm = png_view(extent, size, background).ok_or("picture too large")?;
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let mut v = View::fit(&mut pm, extent, (0.0, 0.0, w, h), true, false).with_images(&project.images);
    if let Some(b) = &flat {
        draw_board(&mut v, b, None);
    }
    if sheet.is_some() {
        frame::draw_page(&mut v, project, index);
    }
    let width = v.px(5.0);
    draw_markup(&mut v, shapes, unit, width);
    // Canvas units are turned back into design units to put the number up and right of the spot.
    let px = |n: f32| (f64::from(v.px(n)) / f64::from(v.len(unit)) * unit as f64) as Coord;
    let (off, height) = (px(22.0), px(18.0));
    let beside = pt(at.x + off, at.y + off);
    v.polyline(&[at, beside], v.px(2.0), REVIEW_COLOR, 255, false);
    for (spot, radius) in [(at, 5.0), (beside, 14.0)] {
        v.disc(spot, 0, v.px(radius + 2.0), 0xFFFFFF, 255);
        v.disc(spot, 0, v.px(radius), REVIEW_COLOR, 255);
    }
    v.text(&number.to_string(), beside, height, 0.0, false, (0.5, 0.5), v.px(2.0), 0xFFFFFF);
    encode(&pm)
}
