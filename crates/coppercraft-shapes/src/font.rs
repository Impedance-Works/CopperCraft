//! Board text as strokes and outlines. The stroke font itself is
//! [`coppercraft_model::stroke_font`].

use coppercraft_geom::{Coord, Point, pt};
pub use coppercraft_model::stroke_font::{strokes, strokes_sized, strokes_spaced};

/// The lines of `t` and the point in its own frame each starts from, before its angle: when it
/// has a box whose width its words run past, the lines Altium wraps them to, a guessed line apart
/// up from `at`; otherwise the text as it is. Altium measures a box a little narrower, so words
/// up to a tenth wider still fit on one line (measured on Altium's Gerbers of a public board:
/// every text 2% wider than its box stayed on one line, and the next, 40% wider and more,
/// wrapped; commit bbd99cdcd).
pub fn text_lines(t: &coppercraft_model::pcb::Text) -> Vec<(String, Point)> {
    use coppercraft_model::pcb::TextFont;
    let Some(b) = t.text_box.filter(|b| b.width > 0) else { return vec![(t.text.clone(), Point::ZERO)] };
    let measure = |s: &str| match &t.font {
        TextFont::TrueType { family, bold, italic } => crate::ttf::advance_sized(s, family, *bold, *italic, t.wide()),
        font => coppercraft_model::stroke_font::width_spaced(s, t.wide(), font.altium_spacing()),
    };
    let lines = coppercraft_model::sch::wrap_by(t.text.trim(), b.width * 11 / 10, measure);
    if lines.len() <= 1 {
        return vec![(t.text.clone(), Point::ZERO)];
    }
    let step = line_step(t);
    let n = lines.len();
    lines.into_iter().enumerate().map(|(i, line)| (line, pt(0, (n - 1 - i) as Coord * step))).collect()
}

/// The distance between two lines of `t` in a box: chosen here as 1.5 times its height, not measured
/// against Altium's spacing.
fn line_step(t: &coppercraft_model::pcb::Text) -> Coord {
    t.height.max(1) * 3 / 2
}

/// A footprint's text as it lands on the board under `pl`: a part on the bottom side mirrors its
/// text and turns it the other way. Plot the result with [`board_text`]. The layer is left as it
/// is (the caller flips it to the other side).
pub fn placed_text(t: &coppercraft_model::pcb::Text, pl: &coppercraft_geom::Placement) -> coppercraft_model::pcb::Text {
    let angle = if pl.mirror { pl.rotation - t.angle } else { pl.rotation + t.angle };
    coppercraft_model::pcb::Text { at: pl.apply(t.at), angle: angle.rem_euclid(360.0), mirror: t.mirror ^ pl.mirror, ..t.clone() }
}

/// Board text as the Gerber plots it, as stroke segments in board coordinates. `at` is where
/// the strokes start: the lower left corner, or the lower right for mirrored text (which runs
/// left, so it reads from the bottom). Text that would read upside down from the side it faces
/// turns 180 degrees about its own middle. The app view, screenshots and PDFs draw these same
/// segments, so they match the fab output. TrueType text gives the edges of its filled
/// outlines ([`board_outline`]), so boxes and hit tests built from these segments fit it too.
pub fn board_text(t: &coppercraft_model::pcb::Text) -> Vec<(Point, Point)> {
    if !t.font.is_stroke() {
        return board_outline(t)
            .iter()
            .flat_map(|p| std::iter::once(&p.outline).chain(&p.holes))
            .flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()])))
            .collect();
    }
    let segs: Vec<(Point, Point)> = text_lines(t)
        .into_iter()
        .flat_map(|(line, off)| strokes_sized(&line, t.height, t.wide(), t.mirror, t.font.altium_spacing()).into_iter().map(move |(a, b)| (a + off, b + off)))
        .collect();
    let flip = upright(t, segs.iter().flat_map(|(a, b)| [*a, *b]));
    let at = |p: Point| t.at + flip.map_or(p, |c2| c2 - p).rotated(t.angle);
    segs.into_iter().map(|(a, b)| (at(a), at(b))).collect()
}

/// A TrueType text's filled outlines in board coordinates, placed as [`board_text`] places
/// strokes (same anchor, mirror and upright turn). Stroke text has none.
pub fn board_outline(t: &coppercraft_model::pcb::Text) -> Vec<coppercraft_geom::Polygon> {
    let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = &t.font else {
        return Vec::new();
    };
    let polys: Vec<coppercraft_geom::Polygon> = text_lines(t)
        .into_iter()
        .flat_map(|(line, off)| {
            crate::ttf::outlines_sized(&line, family, *bold, *italic, t.height, t.wide(), t.mirror).into_iter().map(move |p| coppercraft_geom::Polygon {
                outline: p.outline.iter().map(|&q| q + off).collect(),
                holes: p.holes.iter().map(|h| h.iter().map(|&q| q + off).collect()).collect(),
            })
        })
        .collect();
    let flip = upright(t, polys.iter().flat_map(|p| p.outline.iter().copied()));
    let at = |p: &Point| t.at + flip.map_or(*p, |c2| c2 - *p).rotated(t.angle);
    polys
        .iter()
        .map(|p| coppercraft_geom::Polygon { outline: p.outline.iter().map(at).collect(), holes: p.holes.iter().map(|h| h.iter().map(at).collect()).collect() })
        .collect()
}

/// When the text would read upside down from the side it faces: twice its middle (local
/// coordinates of `pts`), to turn it 180 degrees about.
fn upright(t: &coppercraft_model::pcb::Text, pts: impl Iterator<Item = Point>) -> Option<Point> {
    let dir = pt(if t.mirror { -1_000_000 } else { 1_000_000 }, 0).rotated(t.angle);
    let x = if t.mirror { -dir.x } else { dir.x };
    let a = (dir.y as f64).atan2(x as f64).to_degrees().rem_euclid(360.0).round();
    (a > 90.0 && a <= 270.0).then(|| {
        let r: coppercraft_geom::Rect = pts.collect();
        r.min + r.max
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plotted_text_is_as_wide_as_it_measures() {
        use coppercraft_model::pcb::{Layer, Text, TextFont};
        let text = "R1.1 +3V3 USB_DD";
        let plotted = |font| {
            let t = Text { layer: Layer::TopOverlay, at: pt(2_000_000, 0), text: text.into(), height: 1_200_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None };
            let r: coppercraft_geom::Rect = board_text(&t).iter().flat_map(|(a, b)| [*a, *b]).collect();
            assert_eq!(r.min.x, 2_000_000);
            r.max.x - r.min.x
        };
        assert_eq!(plotted(TextFont::Stroke), coppercraft_model::stroke_font::width(text, 1_200_000));
        // Text from Altium keeps one height a character: 16 characters, less the last gap and a
        // sixth for each of the three narrow ones.
        assert_eq!(plotted(TextFont::StrokeAltium), (16 * 6 - 2 - 3) * 200_000);
    }

    #[test]
    fn boxed_text_wraps_to_its_width_and_stacks_its_lines() {
        use coppercraft_geom::Rect;
        use coppercraft_model::pcb::{Layer, Text, TextBox, TextFont};
        let height = 1_000_000;
        let word = "SHUTTER SYNC MODULE";
        let t = Text { layer: Layer::TopOverlay, at: pt(2_000_000, 3_000_000), text: word.into(), height, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: TextFont::StrokeAltium, text_box: None };
        let plain = board_text(&t);
        let r_plain: Rect = plain.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let wide = coppercraft_model::stroke_font::width_spaced(word, height, true) * 11 / 10;
        let same = Text { text_box: Some(TextBox { width: wide, height: 5_000_000, justify: 3 }), ..t.clone() };
        assert_eq!(board_text(&same), plain, "a box whose words fit on one line draws as before");
        let width = coppercraft_model::stroke_font::width_spaced(word, height, true) / 2;
        let boxed = Text { text_box: Some(TextBox { width, height: 5_000_000, justify: 3 }), ..t.clone() };
        let lines = text_lines(&boxed);
        assert!(lines.len() > 1, "{lines:?}");
        for (line, _) in &lines {
            assert!(coppercraft_model::stroke_font::width_spaced(line, height, true) <= width * 11 / 10, "{line:?}");
        }
        let r: Rect = board_text(&boxed).iter().flat_map(|(a, b)| [*a, *b]).collect();
        assert!(r.width() < r_plain.width() && r.height() > r_plain.height(), "{r:?} vs {r_plain:?}");
        assert!(r.max.x <= boxed.at.x + width * 11 / 10 + 2, "{r:?}");
        assert!(r.min.y >= boxed.at.y && r.max.y <= boxed.at.y + 5_000_000, "{r:?}");
        assert_eq!(boxed.text, word, "the stored text is left as typed");

        let family = "Liberation Sans";
        let font = TextFont::TrueType { family: family.into(), bold: false, italic: false };
        let full = crate::ttf::advance_styled(word, family, false, false, height);
        let tt = Text { font: font.clone(), text_box: Some(TextBox { width: full / 2, height: 5_000_000, justify: 3 }), ..t.clone() };
        assert!(text_lines(&tt).len() > 1);
        let tt_plain = Text { font, text_box: None, ..t.clone() };
        let rt: Rect = board_outline(&tt).iter().flat_map(|p| p.outline.iter().copied()).collect();
        let rp: Rect = board_outline(&tt_plain).iter().flat_map(|p| p.outline.iter().copied()).collect();
        assert!(rt.width() < rp.width() && rt.height() > rp.height(), "{rt:?} vs {rp:?}");
    }

    #[test]
    fn a_box_fits_words_up_to_a_tenth_wider_than_it() {
        use coppercraft_model::pcb::{Layer, Text, TextBox, TextFont};
        let height = 33_000_000;
        let words = "AA AA";
        let width = coppercraft_model::stroke_font::width_spaced(words, height, true);
        assert_eq!(width, 154_000_000);
        let boxed = |box_width| Text {
            layer: Layer::TopOverlay,
            at: pt(0, 0),
            text: words.into(),
            height,
            width: None,
            stroke: 150_000,
            angle: 0.0,
            mirror: false,
            font: TextFont::StrokeAltium,
            text_box: Some(TextBox { width: box_width, height: 100_000_000, justify: 3 }),
        };
        let fits = text_lines(&boxed(140_000_000));
        assert_eq!(fits, vec![(words.to_string(), Point::ZERO)]);
        assert_eq!(text_lines(&boxed(139_999_999)).len(), 2);
    }

    #[test]
    fn a_boxed_text_set_wider_wraps_by_the_width_of_its_letters() {
        use coppercraft_model::pcb::{Layer, Text, TextBox, TextFont};
        let height = 1_000_000;
        let words = "AA AA";
        let fonts = [
            (TextFont::StrokeAltium, coppercraft_model::stroke_font::width_spaced(words, height, true) as f64),
            (TextFont::TrueType { family: "Liberation Sans".into(), bold: false, italic: false }, crate::ttf::advance_styled(words, "Liberation Sans", false, false, height) as f64),
        ];
        for (font, normal) in fonts {
            let wide = 2 * height;
            let box_width = (normal * 1.5) as i64;
            let t = Text {
                layer: Layer::TopOverlay,
                at: pt(0, 0),
                text: words.into(),
                height,
                width: Some(wide),
                stroke: 150_000,
                angle: 0.0,
                mirror: false,
                font,
                text_box: Some(TextBox { width: box_width, height: 5_000_000, justify: 3 }),
            };
            let narrow = Text { width: None, ..t.clone() };
            assert_eq!(text_lines(&narrow).len(), 1, "as typed, the words fit the box");
            assert_eq!(text_lines(&t).len(), 2, "twice as wide, they wrap");
            let one: coppercraft_geom::Rect = board_text(&narrow).iter().flat_map(|(a, b)| [*a, *b]).collect();
            let two: coppercraft_geom::Rect = board_text(&t).iter().flat_map(|(a, b)| [*a, *b]).collect();
            assert!(two.width() < one.width() && two.height() > one.height(), "{two:?} vs {one:?}");
        }
    }

    #[test]
    fn text_set_wider_or_narrower_plots_that_wide() {
        use coppercraft_model::pcb::{Layer, Text, TextFont};
        let width = |glyph, font| {
            let t = Text { layer: Layer::TopOverlay, at: pt(0, 0), text: "HELLO".into(), height: 1_000_000, width: glyph, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None };
            let r: coppercraft_geom::Rect = board_text(&t).iter().flat_map(|(a, b)| [*a, *b]).collect();
            r.max.x - r.min.x
        };
        let tt = TextFont::TrueType { family: "Inter".into(), bold: false, italic: false };
        for font in [TextFont::Stroke, tt] {
            let (normal, wide, narrow) = (width(None, font.clone()), width(Some(2_000_000), font.clone()), width(Some(500_000), font.clone()));
            assert_eq!(width(Some(1_000_000), font.clone()), normal);
            assert!(wide > normal * 3 / 2 && narrow < normal * 3 / 4, "{font:?}: {normal} {wide} {narrow}");
        }
    }

    #[test]
    fn bottom_text_is_mirrored_and_plots_the_same_placed_or_free() {
        use coppercraft_geom::Placement;
        use coppercraft_model::pcb::{Layer, Text};
        let t = Text { layer: Layer::BottomOverlay, at: pt(10_000_000, 0), text: "AB".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: true, font: Default::default(), text_box: None };
        let r: coppercraft_geom::Rect = board_text(&t).iter().flat_map(|(a, b)| [*a, *b]).collect();
        // Mirrored text runs left from `at`, and its first glyph (A) is at the right.
        assert!(r.max.x <= 10_000_000 && r.min.x < 9_000_000, "{r:?}");
        // A footprint's top text on a bottom-side part comes out mirrored, at every angle,
        // in the same place as the same text placed free.
        for (rot, a) in [(0.0, 0.0), (90.0, 0.0), (30.0, 45.0), (180.0, 270.0)] {
            let pl = Placement { at: pt(5_000_000, 5_000_000), rotation: rot, mirror: true };
            let local = Text { layer: Layer::TopOverlay, at: pt(1_000_000, 0), angle: a, mirror: false, ..t.clone() };
            let free = placed_text(&local, &pl);
            assert!(free.mirror);
            let want: Vec<_> = strokes(&local.text, local.height, false).into_iter().map(|(p, q)| (pl.apply(local.at + p.rotated(a)), pl.apply(local.at + q.rotated(a)))).collect();
            let got = board_text(&free);
            let near = |p: Point, q: Point| (p.x - q.x).abs() <= 2 && (p.y - q.y).abs() <= 2;
            // Equal up to the 180 degree turn that keeps text upright: compare the box.
            let bx = |v: &[(Point, Point)]| v.iter().flat_map(|(a, b)| [*a, *b]).collect::<coppercraft_geom::Rect>();
            let (w, g) = (bx(&want), bx(&got));
            assert!(near(w.min, g.min) && near(w.max, g.max), "rot {rot} angle {a}: {w:?} vs {g:?}");
        }
    }
}
