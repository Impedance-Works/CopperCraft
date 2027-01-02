//! Board text as strokes and outlines. The stroke font itself is
//! [`coppercraft_model::stroke_font`].

use coppercraft_geom::{Coord, Point, pt};
pub use coppercraft_model::stroke_font::{strokes, strokes_sized, strokes_spaced};

/// The lines of `t` and the point in its own frame each starts from, before its angle. With a box
/// whose width its words run past, the lines are Altium's wrapped ones, placed in the box as
/// measured on its Gerbers of public boards: justify 2 starts each line a stroke right of the
/// left edge and centres the lines up and down, 3 starts them a stroke right and up from the
/// bottom left, and 5 centres each line left to right and the lines up and down. A line's
/// descenders (a third of a height) keep the next line below clear of them. Altium measures a box
/// a little narrower, so words up to a tenth wider still fit on one line (every text 2% wider
/// than its box stayed on one line, and the next, 40% wider and more, wrapped; commit bbd99cdcd).
/// Other justify values and outline fonts have not been measured; they stay stacked up from `at`
/// and the import says so.
pub fn text_lines(t: &coppercraft_model::pcb::Text) -> Vec<(String, Point)> {
    use coppercraft_model::pcb::TextFont;
    let Some(b) = t.text_box.filter(|b| b.width > 0) else { return vec![(t.text.clone(), Point::ZERO)] };
    let measure = |s: &str| match &t.font {
        TextFont::TrueType { family, bold, italic } => crate::ttf::advance_sized(s, family, *bold, *italic, t.wide()),
        font => coppercraft_model::stroke_font::width_spaced(s, t.wide(), font.altium_spacing()),
    };
    let mut lines = coppercraft_model::sch::wrap_by(t.text.trim(), b.width * 11 / 10, measure);
    if lines.len() == 1 {
        lines[0] = t.text.trim_matches(['\r', '\n']).to_string();
    }
    let step = line_step(t);
    let n = lines.len();
    let depths: Vec<Coord> = lines
        .iter()
        .map(|s| if t.font.is_stroke() && coppercraft_model::stroke_font::depth(s.trim(), t.height) > 0 { t.height / 3 } else { 0 })
        .collect();
    let total = (n as Coord - 1) * step + t.height + depths.iter().sum::<Coord>();
    let gap = (b.height - total) / 2;
    let measured = matches!(b.justify, 2 | 3 | 5);
    let mut ys = vec![0; n];
    let mut y = match b.justify {
        2 | 5 => gap + depths[n - 1],
        3 => t.stroke + depths[n - 1],
        _ => 0,
    };
    ys[n - 1] = y;
    for (slot, d) in ys[..n - 1].iter_mut().zip(&depths[..n - 1]).rev() {
        y += step + if measured { *d } else { 0 };
        *slot = y;
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let x = match b.justify {
                2 | 3 => t.stroke,
                5 => (b.width - measure(line.trim())) / 2,
                _ => 0,
            };
            (line, pt(if t.mirror { -x } else { x }, ys[i]))
        })
        .collect()
}

/// The baseline distance between two lines of `t` in a box: 1.2 heights plus 2.4 strokes, measured
/// on Altium's Gerbers of public boards at every stroke width they have.
fn line_step(t: &coppercraft_model::pcb::Text) -> Coord {
    (t.height * 12 + t.stroke * 24) / 10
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
    let segs = line_strokes(t);
    let flip = upright(t);
    let at = |p: Point| t.at + flip.map_or(p, |c2| c2 - p).rotated(t.angle);
    segs.into_iter().map(|(a, b)| (at(a), at(b))).collect()
}

/// Whether a text would read upside down from the side it faces, and is turned half round.
fn upside_down(t: &coppercraft_model::pcb::Text) -> bool {
    let dir = pt(if t.mirror { -1_000_000 } else { 1_000_000 }, 0).rotated(t.angle);
    let x = if t.mirror { -dir.x } else { dir.x };
    let a = (dir.y as f64).atan2(x as f64).to_degrees().rem_euclid(360.0).round();
    a > 90.0 && a <= 270.0
}

/// The offset from a TrueType text's cell corner to where its ink starts on its baseline, before
/// rotation. A text turned to read from the side it faces covers the same box, so it is the same.
fn baseline_offset(t: &coppercraft_model::pcb::Text) -> Option<Point> {
    let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = &t.font else {
        return None;
    };
    Some(crate::ttf::ink_start(&t.text, family, *bold, *italic, t.height, t.wide(), t.mirror))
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
    let polys = line_outlines(t, family, *bold, *italic);
    let flip = upright(t);
    let from = cell_corner(t);
    let at = |p: &Point| from + flip.map_or(*p, |c2| c2 - *p).rotated(t.angle);
    polys
        .iter()
        .map(|p| coppercraft_geom::Polygon { outline: p.outline.iter().map(at).collect(), holes: p.holes.iter().map(|h| h.iter().map(at).collect()).collect() })
        .collect()
}

/// The strokes of every line of `t` as they lie from its point, before any turn.
fn line_strokes(t: &coppercraft_model::pcb::Text) -> Vec<(Point, Point)> {
    text_lines(t)
        .into_iter()
        .flat_map(|(line, off)| strokes_sized(&line, t.height, t.wide(), t.mirror, t.font.altium_spacing()).into_iter().map(move |(a, b)| (a + off, b + off)))
        .collect()
}

/// The filled outlines of every line of `t` as they lie from its cell corner, before any turn.
fn line_outlines(t: &coppercraft_model::pcb::Text, family: &str, bold: bool, italic: bool) -> Vec<coppercraft_geom::Polygon> {
    text_lines(t)
        .into_iter()
        .flat_map(|(line, off)| {
            crate::ttf::outlines_sized(&line, family, bold, italic, t.height, t.wide(), t.mirror).into_iter().map(move |p| coppercraft_geom::Polygon {
                outline: p.outline.iter().map(|&q| q + off).collect(),
                holes: p.holes.iter().map(|h| h.iter().map(|&q| q + off).collect()).collect(),
            })
        })
        .collect()
}

/// Twice the middle of the marks of `t` as they lie from its cell corner, before any turn. Words
/// that make no marks count as a box their width and height.
pub fn twice_middle(t: &coppercraft_model::pcb::Text) -> Point {
    let pts: Vec<Point> = match &t.font {
        coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } => line_outlines(t, family, *bold, *italic).into_iter().flat_map(|p| p.outline).collect(),
        _ => line_strokes(t).into_iter().flat_map(|(a, b)| [a, b]).collect(),
    };
    if pts.is_empty() {
        return pt(coppercraft_model::stroke_font::width(&t.text, t.height) * if t.mirror { -1 } else { 1 }, t.height);
    }
    let r: coppercraft_geom::Rect = pts.into_iter().collect();
    r.min + r.max
}

/// When the text would read upside down from the side it faces: [`twice_middle`], to turn it 180
/// degrees about.
fn upright(t: &coppercraft_model::pcb::Text) -> Option<Point> {
    upside_down(t).then(|| twice_middle(t))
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
    fn boxed_text_wraps_to_its_width_and_stacks_its_lines() {
        use coppercraft_geom::Rect;
        use coppercraft_model::pcb::{Layer, Text, TextBox, TextFont};
        let height = 1_000_000;
        let word = "SHUTTER SYNC MODULE";
        let t = Text { layer: Layer::TopOverlay, at: pt(2_000_000, 3_000_000), text: word.into(), height, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: TextFont::StrokeAltium, text_box: None, on_baseline: false };
        let plain = board_text(&t);
        let r_plain: Rect = plain.iter().flat_map(|(a, b)| [*a, *b]).collect();
        let wide = coppercraft_model::stroke_font::width_spaced(word, height, true) * 11 / 10;
        let same = Text { text_box: Some(TextBox { width: wide, height: 5_000_000, justify: 3 }), ..t.clone() };
        let shift = pt(t.stroke, t.stroke);
        let shifted: Vec<_> = plain.iter().map(|(a, b)| (*a + shift, *b + shift)).collect();
        assert_eq!(board_text(&same), shifted, "a box whose words fit on one line draws at its place in the box");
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
            on_baseline: false,
        };
        let fits = text_lines(&boxed(140_000_000));
        assert_eq!(fits, vec![(words.to_string(), pt(150_000, 150_000))]);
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
                on_baseline: false,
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

    #[test]
    fn boxed_text_uses_measured_altium_line_gap_and_placements() {
        use coppercraft_geom::Rect;
        use coppercraft_model::pcb::{Layer, Text, TextBox, TextFont};
        let boxed = |text: &str, height, stroke, width, tall, justify| Text {
            layer: Layer::TopOverlay,
            at: pt(0, 0),
            text: text.into(),
            height,
            width: None,
            stroke,
            angle: 0.0,
            mirror: false,
            font: TextFont::StrokeAltium,
            text_box: Some(TextBox { width, height: tall, justify }),
            on_baseline: false,
        };
        let texts = text_lines;
        let near = |got: Point, want: f64, h: Coord, what: &str| assert!((got.y as f64 / h as f64 - want).abs() < 0.01, "{what}: {:?} not {want} heights", got);

        let boot = boxed("FX3 BOOT", 700_000, 180_000, 2_965_841, 2_419_502, 2);
        let l = texts(&boot);
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["FX3", "BOOT"]);
        near(l[0].1, 2.14, boot.height, "FX3");
        near(l[1].1, 0.32, boot.height, "BOOT");
        assert_eq!((l[0].1.x, l[1].1.x), (180_000, 180_000));

        let jtag = boxed("FX3 JTAG", 800_001, 200_000, 3_400_001, 2_639_431, 5);
        let l = texts(&jtag);
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["FX3", "JTAG"]);
        near(l[0].1, 2.05, jtag.height, "JTAG top");
        near(l[1].1, 0.25, jtag.height, "JTAG bottom");
        assert!((l[0].1.x as f64 / jtag.height as f64 - 0.79).abs() < 0.01 && (l[1].1.x as f64 / jtag.height as f64 - 0.29).abs() < 0.01, "{l:?}");

        let rst = boxed("FX3 RST", 1_000_001, 200_000, 4_774_999, 3_079_290, 5);
        let l = texts(&rst);
        near(l[0].1, 1.88, rst.height, "RST top");
        near(l[1].1, 0.20, rst.height, "RST bottom");
        assert_eq!(l[0].1.x, l[1].1.x);

        let fan = boxed("12V FAN", 1_150_000, 250_000, 3_900_000, 3_959_144, 5);
        let l = texts(&fan);
        near(l[0].1, 2.08, fan.height, "12V");
        near(l[1].1, 0.36, fan.height, "FAN");
        assert!((l[0].1.x as f64 / fan.height as f64 - 0.45).abs() < 0.01 && (l[1].1.x as f64 / fan.height as f64 - 0.36).abs() < 0.01, "{l:?}");

        let pci = boxed("PCI connector\r\nedge chamfer", 1_500_000, 300_000, 19_000_000, 5_168_753, 5);
        let l = texts(&pci);
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["PCI connector", "edge chamfer"]);
        near(l[0].1, 2.23, pci.height, "PCI");
        near(l[1].1, 0.55, pci.height, "chamfer");

        let notes = boxed("FAN \r\nscrews and standoffs. See notes below", 800_001, 200_000, 8_500_016, 7_400_000, 3);
        let l = texts(&notes);
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["FAN", "screws and", "standoffs.", "See notes", "below"]);
        for (line, want) in l.iter().zip([7.45, 5.65, 3.85, 2.05, 0.25]) {
            assert!((line.1.y as f64 / notes.height as f64 - want).abs() < 0.01, "{line:?} not {want} heights");
            assert_eq!(line.1.x, 200_000);
        }
        assert!(l.iter().all(|x| !x.0.contains('\r')), "{l:?}");

        let drill = boxed("0.2mm drill\r\n0.31mm ring", 1_200_000, 200_000, 15_489_151, 4_977_150, 2);
        let l = texts(&drill);
        assert_eq!(l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["0.2mm drill", "0.31mm ring"]);
        near(l[0].1, 2.54, drill.height, "drill top");
        near(l[1].1, 0.94, drill.height, "drill bottom");
        assert_eq!(drill.text, "0.2mm drill\r\n0.31mm ring");

        let vendor = boxed("Vendor Logo, RoHS \r\nand PCB number (bottom)", 700_001, 150_000, 15_678_422, 2_652_761, 5);
        let l = texts(&vendor);
        assert_eq!(l.len(), 2);
        near(l[0].1, 2.42, vendor.height, "Vendor");
        near(l[1].1, 0.37, vendor.height, "bottom");

        let one = boxed("6.8mil", 1_000_001, 150_000, 5_298_382, 1_999_480, 2);
        let l = texts(&one);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].1.x, 150_000);
        near(l[0].1, 0.50, one.height, "6.8mil");

        let typed = boxed("6.8mil\r\n", 1_000_001, 150_000, 5_298_382, 1_999_480, 2);
        assert_eq!(texts(&typed), l, "a line break at the end is not drawn");

        let gnd = boxed("GND", 800_001, 200_000, 2_532_644, 1_199_741, 5);
        let l = texts(&gnd);
        assert_eq!(l.len(), 1);
        assert!((l[0].1.x as f64 / gnd.height as f64 - 0.25).abs() < 0.01, "{l:?}");
        near(l[0].1, 0.25, gnd.height, "GND");

        let bottom = Text { layer: Layer::BottomOverlay, at: pt(10_000_000, 5_000_000), text: "3".into(), height: 900_001, width: None, stroke: 200_000, angle: 0.0, mirror: true, font: TextFont::StrokeAltium, text_box: Some(TextBox { width: 999_805, height: 1_299_708, justify: 2 }), on_baseline: false };
        let l = texts(&bottom);
        assert_eq!(l[0].1.x, -200_000, "a mirrored line starts a stroke right of the box's left edge");
        near(l[0].1, 0.22, bottom.height, "mirrored");
        let r: Rect = board_text(&bottom).iter().flat_map(|(a, b)| [*a, *b]).collect();
        assert!((r.max.x - (bottom.at.x - bottom.stroke)).abs() <= bottom.height / 20, "{r:?}");
    }
}
