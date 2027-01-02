//! Drawings of boards and sheets from the model, to a PNG (tiny-skia, no window, no GPU) or to a
//! vector PDF page ([`pdf`]). Colours follow Altium's defaults, as the app's own view does. Text
//! uses the stroke font the Gerber writer plots silk with, turned so it never reads upside down.

pub mod bare;
pub mod frame;
pub mod gerber;
pub mod pdf;
mod pdffont;

use coppercraft_model::flip::Flip;
use coppercraft_model::sch_look as look;
use sch_palette::*;
use coppercraft_model::geom::{Coord, Point, Polygon, Rect, pt};
use coppercraft_model::{panel, pcb, sch};
use coppercraft_shapes::{Corners, pad_ring};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

mod canvas;
mod view;
mod board;
mod schematic;
mod sheet_objects;
mod review;
pub use canvas::*;
pub use review::*;
pub use view::*;
pub use board::*;
pub use schematic::*;
use sheet_objects::*;

/// Longest side of a picture, in pixels, when the caller names none.
pub const DEFAULT_SIZE: u32 = 1200;
const MARGIN_PX: f32 = 24.0;

#[cfg(test)]
mod text_gap_tests {
    use super::*;
    use coppercraft_model::geom::pt;
    use coppercraft_model::pcb::TextFont;

    const MIL: i64 = 25_400;

    #[test]
    fn net_label_text_clears_its_wire_in_every_rotation() {
        for angle in [0.0, 90.0, 180.0, 270.0] {
            let mut l = sch::Label { at: pt(100 * MIL, 100 * MIL), text: "USB_D-".into(), angle, size: 0, justify: Default::default(), font: TextFont::Stroke };
            let (drawn, anchor) = l.readable();
            // How far `p` is off the wire, on the side the text is read from above.
            let above = |l: &sch::Label, p: Point| if drawn == 0.0 { p.y - l.at.y } else { l.at.x - p.x };
            assert_eq!(above(&l, l.box_bottom()), 15 * MIL / 2, "{angle}");
            assert!(l.rect().contains(l.at), "{angle}");
            // A TrueType face stands its box on the point, where Altium has it.
            l.font = TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false };
            assert_eq!(l.box_bottom(), l.at, "{angle}");
            let glyphs = coppercraft_shapes::ttf::placed(&l.text, "Liberation Sans", false, false, l.height(), l.baseline(), drawn, anchor);
            let lowest = glyphs.iter().flat_map(|g| &g.outline).map(|&p| above(&l, p)).min().expect("glyphs");
            assert!((0..30 * MIL).contains(&lowest), "{angle}: {lowest}");
        }
    }

    #[test]
    fn power_names_keep_a_small_even_gap_from_their_symbol() {
        let port = |net: &str, angle: f64| sch::PowerPort { at: pt(0, 0), net: net.into(), style: sch::PowerStyle::Bar, angle, show_net: true, label: pt(0, 0), font: Default::default() };
        // The bar is 100 mil out; the name starts 20 mil past it, whichever way the port points.
        for (angle, at) in [(0.0, pt(120 * MIL, 0)), (90.0, pt(0, 120 * MIL)), (180.0, pt(-120 * MIL, 0)), (270.0, pt(0, -120 * MIL))] {
            assert_eq!(look::power_label(&port("VBUS", angle)).0, at, "{angle}");
        }
        // Above the symbol an underscore hangs below the baseline, so the baseline sits higher.
        assert!(look::power_label(&port("USB_D-", 90.0)).0.y > 130 * MIL);
        // An imported (TrueType) name stays where Altium puts it.
        let mut p = port("VBUS", 90.0);
        p.font.face = coppercraft_model::pcb::TextFont::TrueType { family: "Times New Roman".into(), bold: false, italic: false };
        assert_eq!(look::power_label(&p).0, pt(0, 110 * MIL));
    }
}

#[cfg(test)]
mod dash_tests {
    use super::*;

    #[test]
    fn a_dashed_line_is_cut_into_dashes_and_a_dotted_one_into_dots() {
        let line = [(0.0, 0.0), (120.0, 0.0)];
        assert_eq!(dash_pattern(sch::Dash::Solid, 1.0), None);
        let dashes = dash_path(&line, false, &dash_pattern(sch::Dash::Dashed, 1.0).unwrap());
        assert_eq!(dashes.len(), 20, "3.6 on, 2.4 off along 120");
        assert!((dashes[0][1].0 - 3.6).abs() < 1e-4);
        assert!((dashes[1][0].0 - 6.0).abs() < 1e-4);
        let dots = dash_path(&line, false, &dash_pattern(sch::Dash::Dotted, 1.0).unwrap());
        assert!((35..=36).contains(&dots.len()), "{}", dots.len());
        // The pattern runs on round a corner and round a closed outline.
        let square = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let closed: f32 = dash_path(&square, true, &[3.0, 1.0]).iter().map(|d| d.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum::<f32>()).sum();
        assert!((closed - 30.0).abs() < 1.0, "three quarters of the 40 round: {closed}");
    }
}

#[cfg(test)]
mod line_tests {
    use super::*;

    /// Records where each line of text goes.
    #[derive(Default)]
    struct Lines(Vec<(String, i64, f32)>);
    impl Canvas for Lines {
        fn stroke(&mut self, _: &[&[Xy]], _: bool, _: f32, _: u32, _: u8) {}
        fn fill(&mut self, _: &[&[Xy]], _: u32, _: u8) {}
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            1.0
        }
        fn font_text(&mut self, s: &str, at: Xy, _: f32, angle: f32, _: (f32, f32), _: u32) -> bool {
            self.0.push((s.into(), at.1.round() as i64, angle));
            true
        }
        fn styled_text(&mut self, s: &str, at: Xy, size: f32, angle: f32, anchor: (f32, f32), rgb: u32, _: &pdf::Style) -> bool {
            self.font_text(s, at, size, angle, anchor, rgb)
        }
    }

    /// Records the lowest point filled, on a canvas with no fonts and y down, as a PNG is.
    struct Lowest(f32);
    impl Canvas for Lowest {
        fn stroke(&mut self, _: &[&[Xy]], _: bool, _: f32, _: u32, _: u8) {}
        fn fill(&mut self, rings: &[&[Xy]], _: u32, _: u8) {
            self.0 = rings.iter().copied().flatten().fold(self.0, |low, p| low.max(p.1));
        }
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            1.0
        }
    }

    /// An imported power name, net label or note stands at the same height in a PNG as in a PDF (#437).
    #[test]
    fn a_name_in_a_named_face_stands_as_high_in_a_png_as_in_a_pdf() {
        const MIL: i64 = 25_400;
        let face = coppercraft_model::pcb::TextFont::TrueType { family: "Times New Roman".into(), bold: false, italic: false };
        let extent = Rect::new(pt(0, 0), pt(1000 * MIL, 1000 * MIL));
        let at = pt(500 * MIL, 500 * MIL);
        let mut port = sch::PowerPort { at, net: "VBUS".into(), style: sch::PowerStyle::Bar, angle: 90.0, show_net: true, label: pt(0, 0), font: Default::default() };
        port.font.face = face.clone();
        let label = sch::Label { at, text: "VBUS".into(), angle: 0.0, size: 0, justify: Default::default(), font: face };
        for kind in [sch::Kind::PowerPort(port), sch::Kind::NetLabel(label)] {
            let sheet = sch::Sheet { items: vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind }.into()], ..Default::default() };
            let (mut pdf, mut png) = (Lines::default(), Lowest(f32::NEG_INFINITY));
            draw_sheet(&mut View::fit(&mut pdf, extent, (0.0, 0.0, 1000.0, 1000.0), false, false), &sheet);
            draw_sheet(&mut View::fit(&mut png, extent, (0.0, 0.0, 1000.0, 1000.0), true, false), &sheet);
            // VBUS has no letter below the line, so its lowest ink is the baseline. One unit is a mil.
            let (pdf, png) = (pdf.0[0].1 as f32, 1000.0 - png.0);
            assert!((pdf - png).abs() < 3.0, "PDF baseline {pdf}, PNG {png}");
        }
    }

    #[test]
    fn upside_down_lines_read_from_the_top_in_the_same_places() {
        let faces = [coppercraft_model::pcb::TextFont::Stroke, coppercraft_model::pcb::TextFont::TrueType { family: "Inter".into(), bold: false, italic: false }];
        for font in faces {
            let draw = |angle: f64| {
                let mut lines = Lines::default();
                // One canvas unit to the nanometre, y up.
                let extent = Rect::new(pt(0, 0), pt(1000, 1000));
                View::fit(&mut lines, extent, (0.0, 0.0, 1000.0, 1000.0), false, false).text_in(&font, "A\nB\nC", pt(500, 500), 100, angle, (0.0, 0.0), 1.0, 0);
                lines.0
            };
            let row = |s: &str, y| (s.to_string(), y, 0.0);
            assert_eq!(draw(0.0), [row("A", 500), row("B", 400), row("C", 300)], "{font:?}");
            // Written at 180 the block runs upwards from the point; A is still on top.
            assert_eq!(draw(180.0), [row("A", 700), row("B", 600), row("C", 500)], "{font:?}");
        }
    }
}

#[cfg(test)]
mod blanket_tests {
    use super::*;

    /// Each stroke call: its number of paths, width, colour and opacity.
    #[derive(Default)]
    struct Strokes(Vec<(usize, f32, u32, u8)>);
    impl Canvas for Strokes {
        fn stroke(&mut self, p: &[&[Xy]], _: bool, w: f32, rgb: u32, alpha: u8) {
            self.0.push((p.len(), w, rgb, alpha));
        }
        fn fill(&mut self, _: &[&[Xy]], _: u32, _: u8) {}
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            0.1
        }
    }

    #[test]
    fn a_blanket_edge_is_altiums_fine_dashed_line_not_the_width_of_a_wire() {
        const MIL: i64 = 25_400;
        let points = vec![pt(0, 0), pt(1400 * MIL, 0), pt(1400 * MIL, 1400 * MIL), pt(0, 1400 * MIL)];
        let bl = sch::Blanket { points, name: String::new(), params: vec![], tag: None, hidden: vec![] };
        let mut out = Strokes::default();
        // One canvas unit to the mil.
        let mut v = View::fit(&mut out, Rect::new(pt(0, 0), pt(1400 * MIL, 1400 * MIL)), (0.0, 0.0, 1400.0, 1400.0), false, false);
        v.tint.color = Some(0xFF_0000);
        blanket(&mut v, &bl, 10.0, &sch::Font::default(), None);
        let (dashes, width, rgb, alpha) = out.0[0];
        assert!((195..=205).contains(&dashes), "14 mil on, 14 off along 5600: {dashes}");
        assert!((width - 1.0).abs() < 1e-3 && (rgb, alpha) == (0xFF_0000, 255), "{width} {rgb:x}");
        assert!((out.0[1].1 - 1.0).abs() < 1e-3, "the triangle is as fine");
    }
}

#[cfg(test)]
mod hatch_tests {
    use super::*;

    #[test]
    fn the_hatch_stays_inside_the_outline_and_out_of_the_holes() {
        let square = |a: i64, b: i64| vec![pt(a, a), pt(b, a), pt(b, b), pt(a, b)];
        let mut polygon = Polygon::new(square(0, 8_000_000));
        polygon.holes.push(square(2_000_000, 6_000_000));
        let lines = hatch(&polygon);
        assert!(lines.len() > 20 && lines.len() % 2 == 0, "{}", lines.len());
        for line in lines.chunks_exact(2) {
            let (a, b) = (line[0], line[1]);
            for t in 1..10 {
                let q = pt(a.x + (b.x - a.x) * t / 10, a.y + (b.y - a.y) * t / 10);
                let within = |lo: i64, hi: i64| q.x > lo && q.x < hi && q.y > lo && q.y < hi;
                assert!(within(-2, 8_000_002) && !within(2_000_002, 5_999_998), "{a:?} {b:?}");
            }
        }
        // A small cutout still shows lines, and a huge one is not crowded.
        assert_eq!(hatch_pitch(&Polygon::new(square(0, 400_000))), 250_000);
        assert_eq!(hatch_pitch(&Polygon::new(square(0, 40_000_000))), 1_000_000);
    }
}

#[cfg(test)]
mod overbar_tests {
    use super::*;

    /// The words put on the canvas, and the flat lines above each one's middle.
    #[derive(Default)]
    struct Names {
        words: Vec<(String, Xy)>,
        sizes: Vec<f32>,
        lines: Vec<(Xy, Xy)>,
    }
    impl Canvas for Names {
        fn stroke(&mut self, paths: &[&[Xy]], _: bool, _: f32, _: u32, _: u8) {
            self.lines.extend(paths.iter().filter(|p| p.len() == 2).map(|p| (p[0], p[1])));
        }
        fn fill(&mut self, _: &[&[Xy]], _: u32, _: u8) {}
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            0.1
        }
        fn font_text(&mut self, s: &str, at: Xy, size: f32, _: f32, _: (f32, f32), _: u32) -> bool {
            self.words.push((s.into(), at));
            self.sizes.push(size);
            true
        }
        fn styled_text(&mut self, s: &str, at: Xy, size: f32, angle: f32, anchor: (f32, f32), rgb: u32, _: &pdf::Style) -> bool {
            self.font_text(s, at, size, angle, anchor, rgb)
        }
    }

    /// `kind` drawn at one canvas unit to the mil, y up.
    fn drawn(kind: sch::Kind) -> Names {
        let mut names = Names::default();
        let sheet = sch::Sheet { items: vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind }.into()], ..Default::default() };
        let mil = 25_400;
        draw_sheet(&mut View::fit(&mut names, Rect::new(pt(0, 0), pt(1000 * mil, 1000 * mil)), (0.0, 0.0, 1000.0, 1000.0), false, false), &sheet);
        names
    }

    /// The PDF and pictures draw names at the height the canvas does (a canvas is given the em):
    /// the default one, or a label's own.
    #[test]
    fn exported_names_have_the_height_the_sheet_gives_them() {
        let at = pt(5_080_000, 5_080_000);
        let label = |size| sch::Kind::NetLabel(sch::Label { at, text: "NET".into(), angle: 0.0, size, justify: Default::default(), font: Default::default() });
        let power = sch::Kind::PowerPort(sch::PowerPort { at, net: "NET".into(), show_net: true, ..Default::default() });
        let port = sch::Kind::Port(sch::Port { at, name: "NET".into(), width: 20_320_000, height: 2_540_000, ..Default::default() });
        for (kind, height) in [(label(0), look::TEXT_H), (label(3_000_000), 3_000_000), (power, look::TEXT_H), (port, look::TEXT_H)] {
            let sizes = drawn(kind).sizes;
            assert!(sizes.len() == 1 && (f64::from(sizes[0]) - sch::EM * height as f64 / 25_400.0).abs() < 0.01, "{sizes:?} mil for {height} nm");
        }
    }

    /// The background shows through a cutout, and the board is black beside it.
    #[test]
    fn a_board_picture_is_open_at_its_cutouts() {
        let mm = |v: i64| v * 1_000_000;
        let edges = |x: i64, y: i64| -> Vec<pcb::Edge> {
            let r = [pt(mm(-x), mm(-y)), pt(mm(x), mm(-y)), pt(mm(x), mm(y)), pt(mm(-x), mm(y))];
            (0..4).map(|i| pcb::Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect()
        };
        let mut b = pcb::Board { outline: edges(20, 10), ..Default::default() };
        // The grey of the pixels at the middle and half way to the right edge.
        let look = |b: &pcb::Board| {
            let pm = Pixmap::decode_png(&board_png(b, None, 400).unwrap()).unwrap();
            [2, 4].map(|k| pm.pixel(pm.width() - pm.width() / k, pm.height() / 2).unwrap().red())
        };
        assert_eq!(look(&b), [0, 0]);
        b.cutouts = vec![edges(2, 2)];
        assert_eq!(look(&b), [0x2B, 0]);
    }

    #[test]
    fn every_net_name_on_a_sheet_draws_its_overbar() {
        use coppercraft_model::pcb::TextFont;
        let faces = [TextFont::Stroke, TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false }];
        for face in faces {
            let font = sch::Font { face: face.clone(), ..Default::default() };
            let at = pt(5_080_000, 5_080_000);
            let kinds = |name: &str| {
                let entry = sch::SheetEntry { name: name.into(), offset: 5_080_000, font: font.clone(), ..Default::default() };
                vec![
                    sch::Kind::NetLabel(sch::Label { at, text: name.into(), angle: 0.0, size: 0, justify: Default::default(), font: face.clone() }),
                    sch::Kind::PowerPort(sch::PowerPort { at, net: name.into(), show_net: true, font: font.clone(), ..Default::default() }),
                    sch::Kind::Port(sch::Port { at, name: name.into(), width: 20_320_000, height: 2_540_000, font: font.clone(), ..Default::default() }),
                    sch::Kind::SheetSymbol(sch::SheetSymbol { at, size: pt(20_320_000, 10_160_000), entries: vec![entry], ..Default::default() }),
                    sch::Kind::HarnessConnector(sch::HarnessConnector { at, size: pt(20_320_000, 10_160_000), type_name: "T".into(), side: sch::Side::Right, entries: vec![sch::HarnessEntry { name: name.into(), offset: 5_080_000 }], exit: None }),
                ]
            };
            for (barred, plain) in kinds("/F/A/U/L/T_NOTFAULT").into_iter().zip(kinds("FAULT_NOTFAULT")) {
                let what = format!("{barred:?}");
                let (b, p) = (drawn(barred), drawn(plain));
                // The words and their places are those of the name without its markup.
                assert_eq!(b.words, p.words, "{what}");
                let bars: Vec<_> = b.lines.iter().filter(|l| !p.lines.contains(l)).collect();
                assert_eq!(bars.len(), 1, "{what}");
                let &(from, to) = bars[0];
                assert!((from.1 - to.1).abs() < 0.01 && from.1 > p.words.iter().find(|w| w.0 == "FAULT_NOTFAULT").unwrap().1.1, "{what}: over the text");
                // FAULT is 39% of the width of FAULT_NOTFAULT, not 5 letters in 14.
                let fault = sch::text_ems("FAULT") * sch::EM * look::TEXT_H as f64 / 25_400.0;
                assert!((f64::from(to.0 - from.0) - fault).abs() < 1.0, "{what}: {} for {fault}", to.0 - from.0);
            }
        }
    }

    /// Pin names and designators with Altium's overbar markup draw their bars, not backslashes.
    #[test]
    fn part_names_draw_overbars_without_markup() {
        const MIL: i64 = 25_400;
        let part = |name: &str| {
            let pin = sch::Pin { number: "1".into(), name: name.into(), at: pt(-50 * MIL, 0), length: 100 * MIL, angle: 180.0, electrical: sch::PinType::Passive, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
            let symbol = sch::Symbol { pins: vec![pin], shapes: vec![sch::Shape::Rect { a: pt(-50 * MIL, -50 * MIL), b: pt(50 * MIL, 50 * MIL), width: 254_000, filled: false }], ..Default::default() };
            let c = sch::Component { designator: name.into(), part: 1, part_count: 1, placement: coppercraft_model::geom::Placement { at: pt(500 * MIL, 500 * MIL), rotation: 0.0, mirror: false }, symbol, lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
            sch::Kind::Component(c)
        };
        let (barred, plain) = (drawn(part("R\\E\\S\\E\\T\\")), drawn(part("RESET")));
        assert_eq!(barred.words, plain.words);
        assert!(barred.words.iter().all(|w| !w.0.contains('\\')));
        assert!(barred.lines.len() > plain.lines.len(), "the overbars are drawn");
    }

    /// A part's `.Designator` text draws as its name, and a board opens without the layers it hides (#849).
    #[test]
    fn a_board_draws_special_strings_as_values_and_hides_its_hidden_layers() {
        use coppercraft_model::pcb::*;
        let text = |words: &str| Item { id: coppercraft_model::Id(2), origin: None, net: None, kind: Kind::Text(Text { layer: Layer::Mechanical(13), at: pt(0, 0), text: words.into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false }) };
        let picture = |items: Vec<Item>, hidden: Vec<Layer>| {
            let mut c = Component { part: Default::default(), id: coppercraft_model::Id(1), origin: None, designator: "R7".into(), placement: Default::default(), footprint: Default::default(), params: vec![], unique_id: String::new(), locked: false };
            c.footprint.items = items;
            let corners = [pt(-9_000_000, -9_000_000), pt(9_000_000, -9_000_000), pt(9_000_000, 9_000_000), pt(-9_000_000, 9_000_000)];
            let outline = (0..4).map(|i| Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
            board_png(&Board { outline, components: vec![c.into()], options: Some(BoardOptions { hidden_layers: hidden, ..Default::default() }), ..Default::default() }, None, 300).unwrap()
        };
        assert!(picture(vec![text(".Designator")], vec![]) == picture(vec![text("R7")], vec![]));
        let (shown, bare) = (picture(vec![text("R7")], vec![]), picture(vec![], vec![]));
        assert!(shown != bare && picture(vec![text("R7")], vec![Layer::Mechanical(13)]) == bare);
    }

    /// Glyphs are drawn in the text's colour whatever fill its object has: Altium's texts are not
    /// solid, and a sheet symbol's names are not its paper (#850).
    #[test]
    fn text_outlines_ignore_the_fill_of_their_object() {
        let picture = |hollow, fill| {
            let mut pic = Pixmap::new(200, 60).unwrap();
            let extent = Rect { min: pt(0, 0), max: pt(20_000_000, 6_000_000) };
            let mut v = View::fit(&mut pic, extent, (0.0, 0.0, 200.0, 60.0), true, false);
            v.tint = sch::Style { color: Some(0x0000FF), fill, hollow, ..Default::default() };
            let font = coppercraft_model::pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: true, italic: false };
            v.text_in(&font, "Title", pt(1_000_000, 1_000_000), 4_000_000, 0.0, (0.0, 0.0), 1.0, 0);
            pic
        };
        let plain = picture(false, None);
        assert!(plain.pixels().iter().any(|p| p.blue() > 200 && p.red() == 0));
        assert!(picture(true, None) == plain && picture(false, Some(0xFFFF00)) == plain);
    }
}

#[cfg(test)]
mod mark_tests {
    use super::*;

    /// Records strokes and fills in canvas units.
    #[derive(Default)]
    struct Record {
        strokes: Vec<(usize, f32, u32)>,
        fills: Vec<(usize, u32, Vec<Xy>)>,
    }
    impl Canvas for Record {
        fn stroke(&mut self, paths: &[&[Xy]], _: bool, width: f32, rgb: u32, _: u8) {
            for p in paths {
                self.strokes.push((p.len(), width, rgb));
            }
        }
        fn fill(&mut self, rings: &[&[Xy]], rgb: u32, _: u8) {
            for r in rings {
                self.fills.push((r.len(), rgb, r.to_vec()));
            }
        }
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            0.75
        }
    }

    /// `kind` drawn at one canvas unit to the mil, Y up.
    fn drawn(kind: sch::Kind) -> Record {
        const MIL: i64 = 25_400;
        let mut record = Record::default();
        let sheet = sch::Sheet { items: vec![sch::Item { id: coppercraft_model::Id(1), origin: None, style: Default::default(), kind }.into()], ..Default::default() };
        draw_sheet(&mut View::fit(&mut record, Rect::new(pt(0, 0), pt(1000 * MIL, 1000 * MIL)), (0.0, 0.0, 1000.0, 1000.0), false, false), &sheet);
        record
    }

    /// The smallest Altium line width (1 mil) draws thinner than Small (10 mil), not clamped to it.
    #[test]
    fn the_smallest_line_width_is_a_thin_line() {
        const MIL: i64 = 25_400;
        let widest = |r: &Record| r.strokes.iter().map(|s| s.1).fold(0.0_f32, f32::max);
        let makers: [fn(i64) -> sch::Kind; 2] = [
            |width| sch::Kind::Shape(sch::Shape::Rect { a: pt(100 * MIL, 100 * MIL), b: pt(500 * MIL, 400 * MIL), width, filled: false }),
            |width| sch::Kind::Shape(sch::Shape::Line { a: pt(100 * MIL, 100 * MIL), b: pt(500 * MIL, 400 * MIL), width }),
        ];
        for make in makers {
            let (thin, small) = (widest(&drawn(make(25_400))), widest(&drawn(make(254_000))));
            assert!(thin > 0.0 && thin < small / 5.0, "smallest {thin} vs small {small}");
        }
        let part = |width| {
            let symbol = sch::Symbol { shapes: vec![sch::Shape::Rect { a: pt(100 * MIL, 100 * MIL), b: pt(500 * MIL, 400 * MIL), width, filled: false }], ..Default::default() };
            let c = sch::Component { designator: String::new(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: Some(vec![]), attrs: Default::default() };
            sch::Kind::Component(c)
        };
        let (thin, small) = (widest(&drawn(part(25_400))), widest(&drawn(part(254_000))));
        assert!(thin > 0.0 && thin < small / 5.0, "part border {thin} vs {small}");
    }

    /// A No ERC cross is as thin as a wire, and its box for one rule is too.
    #[test]
    fn a_no_erc_cross_is_as_thin_as_a_wire() {
        const MIL: i64 = 25_400;
        let wire = drawn(sch::Kind::Wire { points: vec![pt(100 * MIL, 100 * MIL), pt(500 * MIL, 100 * MIL)], style: Default::default() });
        let width = wire.strokes[0].1;
        for violation in [None, Some("pin_conflict".into())] {
            let cross = drawn(sch::Kind::NoErc { at: pt(500 * MIL, 500 * MIL), violation });
            assert!(cross.strokes.len() >= 2 && cross.strokes.iter().all(|s| (s.1 - width).abs() < 0.01), "{:?} vs {width}", cross.strokes);
        }
    }

    /// A line from Altium with an arrow end draws its shaft and a filled triangular head at that end.
    #[test]
    fn an_arrow_ended_line_draws_its_head() {
        const MIL: i64 = 25_400;
        let arrow = |start_arrow, end_arrow| drawn(sch::Kind::Shape(sch::Shape::ArrowLine { points: vec![pt(100 * MIL, 500 * MIL), pt(300 * MIL, 500 * MIL)], width: 254_000, start_arrow, end_arrow, head_size: 0 }));
        let plain = arrow(false, false);
        assert!(plain.fills.is_empty());
        assert!(plain.strokes.iter().any(|s| s.0 == 2));
        let head = arrow(true, false);
        assert_eq!(head.fills.len(), 1);
        let (points, _, ring) = &head.fills[0];
        assert_eq!(*points, 3);
        // The tip is 15 mil past the end of this 10 mil line and the base 40 mil along it.
        assert!(ring.iter().all(|p| p.0 >= 85.0 - 0.1 && p.0 <= 140.0 + 0.1), "{ring:?}");
        let both = arrow(true, true);
        assert_eq!(both.fills.len(), 2);
        assert!(both.fills.iter().any(|(_, _, r)| r.iter().all(|p| p.0 >= 259.9) && r.iter().any(|p| p.0 > 314.9)));
        // The same line inside a part's symbol also draws its head.
        let symbol = sch::Symbol { shapes: vec![sch::Shape::ArrowLine { points: vec![pt(-50 * MIL, 0), pt(50 * MIL, 0)], width: 254_000, start_arrow: false, end_arrow: true, head_size: 0 }], ..Default::default() };
        let c = sch::Component { designator: "D1".into(), part: 1, part_count: 1, placement: coppercraft_model::geom::Placement { at: pt(500 * MIL, 500 * MIL), rotation: 0.0, mirror: false }, symbol, lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
        let part = drawn(sch::Kind::Component(c));
        assert!(part.fills.iter().any(|(n, _, _)| *n == 3));
    }
}

#[cfg(test)]
mod bare_pin_tests {
    use super::*;
    use coppercraft_model::geom::pt;
    use coppercraft_model::Id;

    #[derive(Default)]
    struct Ops {
        events: Vec<(u8, String)>,
        segments: Vec<(Xy, Xy, f32, u32)>,
        words: Vec<(String, Xy)>,
    }

    impl Canvas for Ops {
        fn stroke(&mut self, paths: &[&[Xy]], _: bool, width: f32, rgb: u32, _: u8) {
            for p in paths {
                if p.len() == 2 {
                    self.segments.push((p[0], p[1], width, rgb));
                }
                self.events.push((if rgb == 0xFF0000 { 0 } else { 2 }, String::new()));
            }
        }
        fn fill(&mut self, _: &[&[Xy]], _: u32, _: u8) {}
        fn disc(&mut self, _: Xy, _: f32, _: u32, _: u8) {}
        fn ring(&mut self, _: Xy, _: f32, _: f32, _: u32) {}
        fn hairline(&self) -> f32 {
            0.75
        }
        fn font_text(&mut self, s: &str, at: Xy, _: f32, _: f32, _: (f32, f32), _: u32) -> bool {
            self.words.push((s.into(), at));
            self.events.push((1, s.into()));
            true
        }
        fn styled_text(&mut self, s: &str, at: Xy, size: f32, angle: f32, anchor: (f32, f32), rgb: u32, _: &pdf::Style) -> bool {
            self.font_text(s, at, size, angle, anchor, rgb)
        }
    }

    fn make_sheet(label: sch::Label, wire: bool, cross_after: bool) -> sch::Sheet {
        let at = label.at;
        let pin = sch::Pin {
            number: "1".into(), name: String::new(), at: at - pt(2_540_000, 0), length: 2_540_000, angle: 0.0,
            electrical: sch::PinType::Passive, hidden: false, hide_number: true, hide_name: true,
            part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
        };
        let component = sch::Component {
            designator: String::new(), part: 1, part_count: 1, placement: Default::default(),
            symbol: sch::Symbol { pins: vec![pin], ..Default::default() },
            lib_ref: String::new(), description: String::new(), params: vec![], footprints: vec![],
            unique_id: String::new(), shown: Some(vec![]), attrs: Default::default(),
        };
        let mut items = vec![
            sch::Item { id: Id(1), origin: None, style: Default::default(), kind: sch::Kind::Component(component) },
            sch::Item { id: Id(2), origin: None, style: Default::default(), kind: sch::Kind::NetLabel(label) },
        ];
        if wire {
            items.push(sch::Item { id: Id(3), origin: None, style: Default::default(), kind: sch::Kind::Wire { points: vec![at, at + pt(2_540_000, 0)], style: Default::default() } });
        }
        if cross_after {
            items.push(sch::Item { id: Id(4), origin: None, style: Default::default(), kind: sch::Kind::NoErc { at, violation: None } });
        }
        sch::Sheet { items: items.into_iter().map(Into::into).collect(), ..Default::default() }
    }

    #[test]
    fn png_and_pdf_draw_the_same_bare_pin_lines_as_the_model() {
        let mil = 25_400;
        let at = pt(500 * mil, 500 * mil);
        let label = sch::Label { at, text: "NET".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() };
        let sheet = make_sheet(label, false, true);
        let extent = Rect::new(pt(0, 0), pt(1000 * mil, 1000 * mil));
        let area = (0.0, 0.0, 1000.0, 1000.0);
        let [a, b] = *coppercraft_model::contact::bare_pin_lines(&sheet).get(&Id(2)).expect("a line on the bare pin");
        for y_down in [true, false] {
            let mut probe_ops = Ops::default();
            let probe = View::fit(&mut probe_ops, extent, area, y_down, false);
            let (ea, eb) = (probe.xy(a), probe.xy(b));
            let thin = probe.len(THIN).max(probe.px(1.0));
            drop(probe);
            let mut ops = Ops::default();
            let mut v = View::fit(&mut ops, extent, area, y_down, false);
            draw_sheet(&mut v, &sheet);
            drop(v);
            let same = |p: Xy, q: Xy| ((p.0 - ea.0).abs() < 0.01 && (p.1 - ea.1).abs() < 0.01 && (q.0 - eb.0).abs() < 0.01 && (q.1 - eb.1).abs() < 0.01)
                || ((p.0 - eb.0).abs() < 0.01 && (p.1 - eb.1).abs() < 0.01 && (q.0 - ea.0).abs() < 0.01 && (q.1 - ea.1).abs() < 0.01);
            let line = ops.segments.iter().find(|s| same(s.0, s.1) && s.3 == sch_palette::NET_LABEL).unwrap_or_else(|| panic!("no line drawn, y_down {y_down}"));
            assert!(line.2 < thin, "thinner than a wire");
            let word = ops.events.iter().position(|(k, s)| *k == 1 && s.as_str() == "NET").expect("the name");
            let cross = ops.events.iter().position(|(k, _)| *k == 0).expect("the cross");
            assert!(cross < word, "the name draws over the cross");
        }
        let wired = make_sheet(sch::Label { at, text: "NET".into(), angle: 0.0, size: 0, justify: Default::default(), font: Default::default() }, true, false);
        assert!(!coppercraft_model::contact::bare_pin_lines(&wired).contains_key(&Id(2)));
    }
}
