//! A sheet's border and title block ([`coppercraft_model::frame`]) drawn on any [`Canvas`]: the PNG
//! screenshot, the PDF export and (through the same [`Prim`]s) the app all show the same frame.

use crate::{Canvas, View, pdf};
use coppercraft_model::Project;
use coppercraft_model::frame::{self, Font, Prim};
use coppercraft_model::geom::{Coord, Point, Rect, pt};

/// The area to fit when showing a whole sheet: its paper when it has a size, else what is drawn.
pub fn sheet_page(sheet: &coppercraft_model::sch::Sheet) -> Rect {
    if sheet.size.x > 0 && sheet.size.y > 0 { Rect::new(Point::ZERO, sheet.size) } else { crate::sheet_extent(sheet) }
}

/// Sheet `i` as it prints: the frame its template draws, then everything on the sheet, then the
/// frame's text and logos over it (the paper is the caller's).
pub fn draw_page(v: &mut View, project: &Project, i: usize) {
    let prims = frame::draw(project, i);
    for p in &prims {
        shape(v, p);
    }
    let values = crate::sheet_diff_pair_values(project, i);
    let sheet = &project.sheets[i];
    crate::draw_sheet_with_params(v, sheet, &values, &coppercraft_model::params::project_scope(project, sheet));
    crate::draw_port_xrefs(v, project, i);
    for p in &prims {
        match p {
            Prim::Logo { min, max, fallback, art } if !v.canvas.image(frame::logo_png(&project.logo, *art), v.xy(*min), v.xy(*max), true) => {
                // The company name stands in for a logo that is missing or cannot be drawn.
                let c = pt((min.x + max.x) / 2, (min.y + max.y) / 2);
                label(v, fallback, c, ((max.y - min.y) / 5).min(3_000_000), (0.5, 0.5), true, frame::INK, max.x - min.x, Font::Plain);
            }
            Prim::Text { text, at, height, anchor, bold, rgb, fit, font } => label(v, text, *at, *height, *anchor, *bold, *rgb, *fit, *font),
            _ => {}
        }
    }
}

fn shape(v: &mut View, p: &Prim) {
    match p {
        Prim::Line { a, b, width, rgb } => {
            let w = v.len(*width).max(v.hairline());
            v.polyline(&[*a, *b], w, *rgb, 255, false);
        }
        Prim::Rect { min, max, width, rgb, fill } => {
            let ring = [*min, pt(max.x, min.y), *max, pt(min.x, max.y)];
            if let Some(f) = fill {
                v.fill(&[&ring], *f, 255);
            }
            if *width > 0 {
                let w = v.len(*width).max(v.hairline());
                v.polyline(&ring, w, *rgb, 255, true);
            }
        }
        Prim::Text { .. } | Prim::Logo { .. } => {}
    }
}

/// Text with capitals `height` high, drawn smaller when it is wider than `fit` (0 for no limit):
/// real text where the canvas has fonts, else the outlines of the same face.
#[allow(clippy::too_many_arguments)]
fn label(v: &mut View, s: &str, at: Point, height: Coord, anchor: (f64, f64), bold: bool, rgb: u32, fit: Coord, font: Font) {
    if s.is_empty() {
        return;
    }
    let family = match font {
        Font::Plain => "Arial",
        Font::Serif => "Times New Roman",
        Font::Inter => "Inter",
    };
    let style = pdf::Style::new(family, bold, false);
    let wide = pdf::text_width_in(s, height as f32 / style.cap_em(), &style);
    let height = if fit > 0 && wide > fit as f32 { (height as f64 * fit as f64 / f64::from(wide)) as Coord } else { height };
    let size = v.len(height) / style.cap_em();
    if v.canvas.styled_text(s, v.xy(at), size, 0.0, (anchor.0 as f32, anchor.1 as f32), rgb, &style) {
        return;
    }
    let m = coppercraft_shapes::ttf::em_metrics(&coppercraft_shapes::ttf::face(family, bold, false));
    let cell = (height as f64 / m.cap * (m.ascender - m.descender)).round() as Coord;
    for poly in coppercraft_shapes::ttf::placed(s, family, bold, false, cell, at, 0.0, anchor) {
        let rings: Vec<&[Point]> = std::iter::once(&poly.outline).chain(&poly.holes).map(Vec::as_slice).collect();
        v.fill(&rings, rgb, 255);
    }
}

/// Sheet `i` of `project` as a PNG of the whole paper, `size` pixels on its longest side: the
/// border and title block with everything on the sheet, as the PDF prints it.
pub fn page_png(project: &Project, i: usize, size: u32) -> Result<Vec<u8>, String> {
    let sheet = project.sheets.get(i).ok_or_else(|| format!("no sheet {i}"))?;
    let page = sheet_page(sheet);
    if page.is_empty() {
        return Err(format!("sheet `{}` has no paper size and nothing on it: give it one with sch.sheet.set {{\"size\": \"A4\"}}", sheet.name));
    }
    let scale = f64::from(size.clamp(64, 8192)) / page.width().max(page.height()) as f64;
    let (w, h) = ((page.width() as f64 * scale).round().max(1.0) as f32, (page.height() as f64 * scale).round().max(1.0) as f32);
    let mut pm = tiny_skia::Pixmap::new(w as u32, h as u32).ok_or("picture too large")?;
    pm.fill(crate::color(frame::paper_color(sheet), 255));
    let canvas: &mut dyn Canvas = &mut pm;
    let mut v = View::fit(canvas, page, (0.0, 0.0, w, h), true, false).with_images(&project.images);
    draw_page(&mut v, project, i);
    crate::encode(&pm)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The model wraps a column's text by its own table of Inter's widths.
    #[test]
    fn the_models_inter_widths_are_the_fonts() {
        let cap = 10_000_000;
        for bold in [false, true] {
            for c in (0x20..0x7Fu8).chain(0xA0..=0xFF).map(char::from) {
                let (own, real) = (frame::inter::width(&c.to_string(), bold, cap), coppercraft_shapes::ttf::advance(&c.to_string(), "Inter", bold, frame::inter::cell(cap)));
                assert!((own - real).abs() <= 2, "{c:?} bold {bold}: {own} in the table, {real} in the font");
            }
        }
    }

    #[test]
    fn a_page_picture_is_the_paper_with_its_title_column() {
        let mut p = Project::new("Lamp");
        p.sheets.push(coppercraft_model::sch::Sheet { name: "Main".into(), size: pt(297_000_000, 210_000_000), template: frame::NEW.into(), ..Default::default() }.into());
        let pm = tiny_skia::Pixmap::decode_png(&page_png(&p, 0, 594).unwrap()).unwrap();
        assert_eq!((pm.width(), pm.height()), (594, 420));
        let at = |x: u32, y: u32| pm.pixel(x, y).map(|c| (c.red(), c.green(), c.blue()));
        assert_eq!(at(590, 4), Some((0xF6, 0xF3, 0xEF)), "the column reaches the corner");
        assert_eq!(at(200, 200), Some((0xFF, 0xFC, 0xF8)), "and the rest is paper");
        // The mark beside the project's name.
        assert!((497..514).any(|x| at(x, 27).is_some_and(|c| c.0 < 60)), "the logo is drawn");
        p.sheets[0].size = Point::ZERO;
        assert!(page_png(&p, 0, 594).unwrap_err().contains("sch.sheet.set"));
    }
}
