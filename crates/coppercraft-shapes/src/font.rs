//! Board text as strokes and outlines. The stroke font itself is
//! [`coppercraft_model::stroke_font`].

use coppercraft_geom::{Point, pt};
pub use coppercraft_model::stroke_font::{strokes, strokes_sized, strokes_spaced};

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
    let segs = strokes_sized(&t.text, t.height, t.wide(), t.mirror, t.font.altium_spacing());
    let flip = upright(t, segs.iter().flat_map(|(a, b)| [*a, *b]));
    let at = |p: Point| t.at + flip.map_or(p, |c2| c2 - p).rotated(t.angle);
    segs.into_iter().map(|(a, b)| (at(a), at(b))).collect()
}

/// Whether a text would read upside down from the side it faces, and is turned half round.
pub fn upside_down(t: &coppercraft_model::pcb::Text) -> bool {
    let dir = pt(if t.mirror { -1_000_000 } else { 1_000_000 }, 0).rotated(t.angle);
    let x = if t.mirror { -dir.x } else { dir.x };
    let a = (dir.y as f64).atan2(x as f64).to_degrees().rem_euclid(360.0).round();
    a > 90.0 && a <= 270.0
}

/// The offset from a TrueType text's cell corner to where its ink starts on its baseline, before
/// rotation: its first letter's ink edge, turned half round when the text is.
fn baseline_offset(t: &coppercraft_model::pcb::Text) -> Option<Point> {
    let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = &t.font else {
        return None;
    };
    let ink = crate::ttf::ink_start(&t.text, family, *bold, *italic, t.height, t.wide(), t.mirror);
    Some(if upside_down(t) {
        crate::ttf::bounds_sized(&t.text, family, *bold, *italic, t.height, t.wide(), t.mirror).map_or(ink, |r| r.min + r.max - ink)
    } else {
        ink
    })
}

/// The lower left corner of a TrueType text's font cell (the lower right when mirrored), where
/// its outlines are set from: its `at`, unless that is where its ink starts on the baseline.
pub fn cell_corner(t: &coppercraft_model::pcb::Text) -> Point {
    match baseline_offset(t) {
        Some(offset) if t.on_baseline => t.at - offset.rotated(t.angle),
        _ => t.at,
    }
}

/// Where the ink of a TrueType text starts on its baseline in board coordinates, whether `at` is
/// its cell corner or already on its baseline. Other text returns `at`.
pub fn ink_baseline(t: &coppercraft_model::pcb::Text) -> Point {
    match baseline_offset(t) {
        Some(offset) if !t.on_baseline => t.at + offset.rotated(t.angle),
        _ => t.at,
    }
}

/// Where an unboxed TrueType text's ink starts on its baseline, which is what Altium stores as a
/// text's position: `at` when it is on its baseline or the text is boxed or stroke.
pub fn altium_anchor(t: &coppercraft_model::pcb::Text) -> Point {
    if t.text_box.is_none() {
        ink_baseline(t)
    } else {
        t.at
    }
}

/// A TrueType text's filled outlines in board coordinates, placed as [`board_text`] places
/// strokes (same anchor, mirror and upright turn). Stroke text has none.
pub fn board_outline(t: &coppercraft_model::pcb::Text) -> Vec<coppercraft_geom::Polygon> {
    let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = &t.font else {
        return Vec::new();
    };
    let polys = crate::ttf::outlines_sized(&t.text, family, *bold, *italic, t.height, t.wide(), t.mirror);
    let flip = upright(t, polys.iter().flat_map(|p| p.outline.iter().copied()));
    let from = cell_corner(t);
    let at = |p: &Point| from + flip.map_or(*p, |c2| c2 - *p).rotated(t.angle);
    polys
        .iter()
        .map(|p| coppercraft_geom::Polygon { outline: p.outline.iter().map(at).collect(), holes: p.holes.iter().map(|h| h.iter().map(at).collect()).collect() })
        .collect()
}

/// When the text would read upside down from the side it faces: twice its middle (local
/// coordinates of `pts`), to turn it 180 degrees about.
fn upright(t: &coppercraft_model::pcb::Text, pts: impl Iterator<Item = Point>) -> Option<Point> {
    upside_down(t).then(|| {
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
            let t = Text { layer: Layer::TopOverlay, at: pt(2_000_000, 0), text: text.into(), height: 1_200_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None, on_baseline: false };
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
    fn text_set_wider_or_narrower_plots_that_wide() {
        use coppercraft_model::pcb::{Layer, Text, TextFont};
        let width = |glyph, font| {
            let t = Text { layer: Layer::TopOverlay, at: pt(0, 0), text: "HELLO".into(), height: 1_000_000, width: glyph, stroke: 150_000, angle: 0.0, mirror: false, font, text_box: None, on_baseline: false };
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
        let t = Text { layer: Layer::BottomOverlay, at: pt(10_000_000, 0), text: "AB".into(), height: 1_000_000, width: None, stroke: 100_000, angle: 0.0, mirror: true, font: Default::default(), text_box: None, on_baseline: false };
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
