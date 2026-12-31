//! The board and sheet stroke font: single-stroke glyphs on a grid 6 units high (y up, baseline
//! 0), up to 4 units wide. Small letters are 4 units high, and g, j, p, q and y reach 2 below the
//! baseline ([`depth`]). Round letters are drawn as smooth arcs so they stay clean at 1 mm. Each
//! glyph is polylines separated by `|`, points as `x,y`. Every character advances by its own width
//! plus [`GAP`].
//!
//! It lives here so that everything which plots or measures stroke text shares one width.

use coppercraft_geom::{Coord, Point, pt};

const HEIGHT: f64 = 6.0;
/// Between the centre lines of neighbouring glyphs, in grid units: 0.3 mm on 1 mm text, which
/// leaves one stroke width of clear space at the default 0.15 mm stroke.
const GAP: f64 = 1.8;
/// Altium's advance: one text height a character, but for the [`narrow`] ones.
const ADVANCE: f64 = HEIGHT;
/// A space's own width.
const SPACE: f64 = 3.2;

fn glyph(c: char) -> &'static str {
    match c {
        '0' => "1.70,6 1.05,5.77 0.50,5.12 0.13,4.15 0,3 0.13,1.85 0.50,0.88 1.05,0.23 1.70,0 2.35,0.23 2.90,0.88 3.27,1.85 3.40,3 3.27,4.15 2.90,5.12 2.35,5.77 1.70,6",
        'O' => "2,6 1.23,5.77 0.59,5.12 0.15,4.15 0,3 0.15,1.85 0.59,0.88 1.23,0.23 2,0 2.77,0.23 3.41,0.88 3.85,1.85 4,3 3.85,4.15 3.41,5.12 2.77,5.77 2,6",
        '1' => "0.50,4.70 2,6 2,0",
        '2' => "0.07,4.74 0.41,5.33 0.98,5.76 1.71,5.98 2.48,5.95 3.18,5.67 3.70,5.19 3.97,4.58 3.95,3.92 3.64,3.32 0,0 4,0",
        '3' => "0.25,5.25 0.86,5.75 1.68,5.99 2.55,5.91 3.28,5.53 3.72,4.93 3.77,4.24 3.42,3.60 2.75,3.16 1.90,3 2.84,2.84 3.58,2.40 3.97,1.76 3.91,1.07 3.43,0.47 2.62,0.09 1.66,0.01 0.75,0.25 0.08,0.75",
        '5' => "3.70,6 0.40,6 0.20,3.30 1.01,3.81 1.95,4 2.89,3.77 3.61,3.16 3.97,2.31 3.90,1.40 3.41,0.61 2.60,0.11 1.64,0.01 0.74,0.33 0.08,1",
        '6' => "2,3.80 1.13,3.61 0.44,3.08 0.05,2.32 0.05,1.48 0.44,0.72 1.13,0.19 2,0 2.87,0.19 3.56,0.72 3.95,1.48 3.95,2.32 3.56,3.08 2.87,3.61 2,3.80|0,1.90 0.05,3.60 0.60,5.10 1.50,5.85 2.60,6 3.40,5.70",
        '8' => "2,3 2.85,3.20 3.47,3.75 3.70,4.50 3.47,5.25 2.85,5.80 2,6 1.15,5.80 0.53,5.25 0.30,4.50 0.53,3.75 1.15,3.20 2,3|2,3 1,2.80 0.27,2.25 0,1.50 0.27,0.75 1,0.20 2,0 3,0.20 3.73,0.75 4,1.50 3.73,2.25 3,2.80 2,3",
        '9' => "2,2.20 2.87,2.39 3.56,2.92 3.95,3.68 3.95,4.52 3.56,5.28 2.87,5.81 2,6 1.13,5.81 0.44,5.28 0.05,4.52 0.05,3.68 0.44,2.92 1.13,2.39 2,2.20|4,4.10 3.95,2.40 3.40,0.90 2.50,0.15 1.40,0 0.60,0.30",
        'A' => "0,0 2,6 4,0|0.70,2 3.30,2",
        'B' => "0,0 0,6 2.40,6 2.97,5.89 3.46,5.56 3.79,5.07 3.90,4.50 3.79,3.93 3.46,3.44 2.97,3.11 2.40,3 2.40,3 0,3|2.40,3 2.40,3 3.01,2.89 3.53,2.56 3.88,2.07 4,1.50 3.88,0.93 3.53,0.44 3.01,0.11 2.40,0 0,0",
        'C' => "3.49,5.01 2.85,5.72 2.07,6 1.28,5.80 0.61,5.16 0.16,4.17 0,3 0.16,1.83 0.61,0.84 1.28,0.20 2.07,0 2.85,0.28 3.49,0.99",
        'D' => "0,0 0,6 1.60,6 2.52,5.77 3.30,5.12 3.82,4.15 4,3 3.82,1.85 3.30,0.88 2.52,0.23 1.60,0 1.60,0 0,0",
        'G' => "3.49,5.01 2.85,5.71 2.09,6 1.31,5.82 0.64,5.20 0.18,4.24 0,3.09 0.13,1.92 0.55,0.93 1.20,0.25 1.97,0 2.74,0.22 3.40,0.86 3.84,1.84 4,3 4,2.60 2.20,2.60",
        'J' => "4,6 4,1.80 3.87,1.17 3.50,0.61 2.94,0.21 2.26,0.02 1.55,0.05 0.89,0.30 0.37,0.75 0.07,1.33",
        'P' => "0,0 0,6 2.50,6 3.07,5.88 3.56,5.53 3.89,5.01 4,4.40 3.89,3.79 3.56,3.27 3.07,2.92 2.50,2.80 2.50,2.80 0,2.80",
        'Q' => "2,6 1.23,5.77 0.59,5.12 0.15,4.15 0,3 0.15,1.85 0.59,0.88 1.23,0.23 2,0 2.77,0.23 3.41,0.88 3.85,1.85 4,3 3.85,4.15 3.41,5.12 2.77,5.77 2,6|2.40,1.80 4,0.20",
        'R' => "0,0 0,6 2.50,6 3.07,5.88 3.56,5.53 3.89,5.01 4,4.40 3.89,3.79 3.56,3.27 3.07,2.92 2.50,2.80 2.50,2.80 0,2.80|2,2.80 4,0",
        'S' => "3.64,5.36 2.86,5.85 1.87,6 0.91,5.76 0.23,5.19 0,4.45 0.29,3.72 1.02,3.19 2,3 2.98,2.81 3.71,2.28 4,1.55 3.77,0.81 3.09,0.24 2.13,0 1.14,0.15 0.36,0.64",
        'U' => "0,6 0,2 0.15,1.23 0.59,0.59 1.23,0.15 2,0 2.77,0.15 3.41,0.59 3.85,1.23 4,2 4,6",
        'a' => "2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4|3.6,4 3.6,0",
        'b' => "0.4,6 0.4,0|2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4",
        'c' => "3.3,3.41 2.43,3.96 1.45,3.85 0.69,3.11 0.4,2 0.69,0.89 1.45,0.15 2.43,0.04 3.3,0.59",
        'd' => "2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4|3.6,6 3.6,0",
        'e' => "0.4,2.1 3.6,2.1 3.6,2 3.4,2.97 2.85,3.69 2.09,4 1.31,3.8 0.7,3.16 0.41,2.23 0.52,1.24 1,0.44 1.73,0.03 2.52,0.11 3.19,0.66",
        'f' => "3.1,5.83 2.5,6 1.9,5.83 1.46,5.35 1.3,4.7 1.3,0|0.4,4 2.7,4",
        'g' => "2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4|3.6,4 3.6,-0.5 3.41,-1.23 2.89,-1.77 2.18,-2 1.44,-1.85 0.87,-1.36",
        'h' => "0.4,6 0.4,0|0.4,2.4 0.61,3.2 1.2,3.79 2,4 2.8,3.79 3.39,3.2 3.6,2.4 3.6,0",
        'i' => "2,4 2,0|2,6 2,6",
        'j' => "2.6,4 2.6,-0.9 2.45,-1.45 2.05,-1.85 1.5,-2 0.95,-1.85|2.6,6 2.6,6",
        'k' => "0.5,6 0.5,0|3.4,4 0.5,1.5|1.55,2.4 3.6,0",
        'l' => "1.5,6 1.5,1.1 1.65,0.55 2.05,0.15 2.6,0",
        'm' => "0,4 0,0|0,2.9 0.13,3.45 0.5,3.85 1,4 1.5,3.85 1.87,3.45 2,2.9 2,0|2,2.9 2.13,3.45 2.5,3.85 3,4 3.5,3.85 3.87,3.45 4,2.9 4,0",
        'n' => "0.4,4 0.4,0|0.4,2.4 0.61,3.2 1.2,3.79 2,4 2.8,3.79 3.39,3.2 3.6,2.4 3.6,0",
        'o' => "2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4",
        'p' => "0.4,4 0.4,-2|2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4",
        'q' => "2,4 1.2,3.73 0.61,3 0.4,2 0.61,1 1.2,0.27 2,0 2.8,0.27 3.39,1 3.6,2 3.39,3 2.8,3.73 2,4|3.6,4 3.6,-2",
        'r' => "0.8,4 0.8,0|0.8,2.2 1.04,3.1 1.7,3.76 2.6,4 3.5,3.76",
        's' => "3.23,3.57 2.65,3.9 1.9,4 1.18,3.84 0.67,3.46 0.5,2.97 0.72,2.48 1.27,2.13 2,2 2.73,1.87 3.28,1.52 3.5,1.03 3.33,0.54 2.82,0.16 2.1,0 1.35,0.1 0.77,0.43",
        't' => "1.3,5.6 1.3,1.2 1.42,0.67 1.77,0.25 2.27,0.02 2.81,0.04|0.4,4 2.8,4",
        'u' => "0.4,4 0.4,1.6 0.61,0.8 1.2,0.21 2,0 2.8,0.21 3.39,0.8 3.6,1.6|3.6,4 3.6,0",
        'v' => "0.4,4 2,0 3.6,4",
        'w' => "0,4 1,0 2,3 3,0 4,4",
        'x' => "0.5,0 3.5,4|0.5,4 3.5,0",
        'y' => "0.4,4 2,0|3.6,4 1.2,-2",
        'z' => "0.5,4 3.5,4 0.5,0 3.5,0",
        '4' => "3,0 3,6 0,2 4,2",
        '7' => "0,6 4,6 1,0",
        'E' => "4,6 0,6 0,0 4,0|0,3 3,3",
        'F' => "4,6 0,6 0,0|0,3 3,3",
        'H' => "0,0 0,6|4,0 4,6|0,3 4,3",
        'I' => "1,0 3,0|2,0 2,6|1,6 3,6",
        'K' => "0,0 0,6|4,6 0,3 4,0",
        'L' => "0,6 0,0 4,0",
        'M' => "0,0 0,6 2,3 4,6 4,0",
        'N' => "0,0 0,6 4,0 4,6",
        'T' => "0,6 4,6|2,6 2,0",
        'V' => "0,6 2,0 4,6",
        'W' => "0,6 1,0 2,3 3,0 4,6",
        'X' => "0,0 4,6|0,6 4,0",
        'Y' => "0,6 2,3 4,6|2,3 2,0",
        'Z' => "0,6 4,6 0,0 4,0",
        '-' => "1,3 3,3",
        '+' => "1,3 3,3|2,2 2,4",
        '.' => "2,0 2,0",
        '_' => "0,0 4,0",
        '/' => "0,0 4,6",
        '(' => "3,6 2,5 2,1 3,0",
        ')' => "1,6 2,5 2,1 1,0",
        ':' => "2,1 2,1|2,4 2,4",
        ',' => "2,0 1,-1",
        '=' => "0,2 4,2|0,4 4,4",
        '!' => "2,6 2,2|2,0 2,0",
        '*' => "0,4 4,2|0,2 4,4|2,5 2,1",
        '<' => "4,5 0,3 4,1",
        '>' => "0,5 4,3 0,1",
        '#' => "0.80,0 1.40,6|2.60,0 3.20,6|0,2 3.80,2|0.20,4 4,4",
        '$' => "3.60,4.60 2.90,5.10 2,5.30 1,5.10 0.40,4.60 0.30,4 0.80,3.40 2,3 3.20,2.60 3.70,2 3.60,1.40 3,0.90 2,0.70 1,0.90 0.40,1.40|2,0 2,6",
        '%' => "0,0 4,6|0,6 1.40,6 1.40,4.60 0,4.60 0,6|2.60,1.40 4,1.40 4,0 2.60,0 2.60,1.40",
        '&' => "4,0 0.90,3.90 0.70,4.90 1.10,5.70 1.90,6 2.70,5.70 3,4.90 2.60,4.10 0.50,2.50 0,1.50 0.30,0.60 1.10,0 2.20,0 3.20,0.80 4,2.40",
        '\'' => "2,6 2,4.50",
        '"' => "1.30,6 1.30,4.50|2.70,6 2.70,4.50",
        ';' => "2,4 2,4|2,1 1.20,-0.80",
        '@' => "3,2.20 2.60,1.80 1.80,1.80 1.30,2.40 1.30,3.60 1.80,4.20 2.60,4.20 3,3.80|3,4.20 3,2.20 3.40,1.80 3.80,2.20 4,3.20 3.80,4.60 3.10,5.60 2,6 0.90,5.60 0.20,4.40 0,3 0.20,1.60 0.90,0.40 2,0 3.20,0.20",
        '[' => "3,6 1.50,6 1.50,0 3,0",
        ']' => "1,6 2.50,6 2.50,0 1,0",
        '\\' => "0,6 4,0",
        '^' => "0.50,4 2,6 3.50,4",
        '`' => "1.50,6 2.50,4.80",
        '{' => "3,6 2.20,5.60 2.20,3.60 1.30,3 2.20,2.40 2.20,0.40 3,0",
        '}' => "1,6 1.80,5.60 1.80,3.60 2.70,3 1.80,2.40 1.80,0.40 1,0",
        '~' => "0,2.60 0.70,3.50 1.40,3.50 2.60,2.50 3.30,2.50 4,3.40",
        '|' => "2,0 2,6",
        '?' => "0,5 1,6 3,6 4,5 4,4 2,3 2,2|2,0 2,0",
        ' ' => "",
        _ => "0,5 1,6 3,6 4,5 4,4 2,3 2,2|2,0 2,0",
    }
}

/// The characters that Altium's Default stroke font sets closer, 5 units on: how far left of its
/// place in a 4 unit cell each starts, and how wide it is. Measured on the Gerbers Altium made of
/// two public boards (LimeSDR-USB 1v4 and LimeSDR-QPCIe 1v2), where the capitals, the other digits,
/// `+ - _ # ,` and the space take 6. The rest are not on those boards and keep 6.
fn narrow(c: char) -> Option<(f64, f64)> {
    match c {
        '1' => Some((0.0, 2.0)),
        'I' => Some((1.0, 2.0)),
        '.' => Some((1.5, 1.0)),
        _ => None,
    }
}

/// The glyph's polylines in grid units.
fn lines(c: char) -> impl Iterator<Item = Vec<(f64, f64)>> {
    glyph(c).split('|').filter(|l| !l.is_empty()).map(|line| {
        line.split(' ').filter_map(|p| p.split_once(',')).filter_map(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?))).collect()
    })
}

/// Walk `text`, calling `draw` with each polyline moved to its place, and return where the last
/// glyph ends (trailing spaces do not count), all in grid units.
fn layout(text: &str, altium: bool, mut draw: impl FnMut(&[(f64, f64)])) -> f64 {
    let (mut pen, mut end) = (0.0, 0.0);
    for c in text.chars() {
        let mut glyph: Vec<Vec<(f64, f64)>> = lines(c).collect();
        let xs = glyph.iter().flatten().map(|p| p.0);
        let (lo, hi) = xs.fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        if altium {
            // Each glyph where it sits in its 4 unit cell, a cell every 6 units.
            let (left, wide) = narrow(c).unwrap_or((0.0, 4.0));
            for line in &mut glyph {
                line.iter_mut().for_each(|p| p.0 += pen - left);
                draw(line);
            }
            end = pen + wide;
            pen += if wide < 4.0 { ADVANCE - 1.0 } else { ADVANCE };
            continue;
        }
        if lo > hi {
            pen += SPACE;
            continue;
        }
        for line in &mut glyph {
            line.iter_mut().for_each(|p| p.0 += pen - lo);
            draw(line);
        }
        end = pen + hi - lo;
        pen = end + GAP;
    }
    end
}

/// Line segments for `text`, anchored bottom left at the origin, before rotation. With `mirror`
/// the text runs to the left and its glyphs flip.
pub fn strokes(text: &str, height: Coord, mirror: bool) -> Vec<(Point, Point)> {
    strokes_spaced(text, height, mirror, false)
}

/// [`strokes`], at Altium's spacing when `altium` ([`TextFont::altium_spacing`]).
///
/// [`TextFont::altium_spacing`]: crate::pcb::TextFont::altium_spacing
pub fn strokes_spaced(text: &str, height: Coord, mirror: bool, altium: bool) -> Vec<(Point, Point)> {
    strokes_sized(text, height, height, mirror, altium)
}

/// [`strokes_spaced`] with each character `width` wide, for text set wider or narrower than it is high.
pub fn strokes_sized(text: &str, height: Coord, width: Coord, mirror: bool, altium: bool) -> Vec<(Point, Point)> {
    let (sx, sy) = (width as f64 / HEIGHT, height as f64 / HEIGHT);
    let mut out = Vec::new();
    layout(text, altium, |line| {
        let pts: Vec<Point> = line.iter().map(|&(x, y)| pt(if mirror { -x * sx } else { x * sx }.round() as Coord, (y * sy).round() as Coord)).collect();
        if pts.len() == 1 {
            out.push((pts[0], pts[0]));
        }
        out.extend(pts.windows(2).map(|w| (w[0], w[1])));
    });
    out
}

/// How far `text` reaches along its baseline, as [`strokes`] draws it (the stroke itself adds
/// half its width at each end).
pub fn width(text: &str, height: Coord) -> Coord {
    width_spaced(text, height, false)
}

/// [`width`] at Altium's spacing when `altium`.
pub fn width_spaced(text: &str, height: Coord, altium: bool) -> Coord {
    width_sized(text, height, height, altium)
}

/// [`width_spaced`] with each character `width` wide.
pub fn width_sized(text: &str, height: Coord, width: Coord, altium: bool) -> Coord {
    (layout(text, altium, |_| {}) * width as f64 / HEIGHT).round() as Coord
}

/// How far `text` reaches below its baseline: a third of its height with a letter such as `g`,
/// nothing with none that goes below it.
pub fn depth(text: &str, height: Coord) -> Coord {
    let low = text.chars().flat_map(lines).flatten().fold(0.0, |low: f64, p| low.min(p.1));
    (-low * height as f64 / HEIGHT).round() as Coord
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every printable ASCII character but the space.
    fn chars() -> impl Iterator<Item = char> + Clone {
        '!'..='~'
    }

    fn reach(s: &[(Point, Point)]) -> Coord {
        s.iter().flat_map(|(a, b)| [a.x, b.x]).max().unwrap_or(0)
    }

    #[test]
    fn narrow_characters_take_only_their_own_room() {
        let h = 1_000_000;
        // The fixed 6-unit cell made this 22 units; a dot now sits as close as a letter does.
        assert!(width("R1.1", h) < 13 * h / 6, "{}", width("R1.1", h));
        assert!(width("1.1", h) < width("MMM", h) / 2);
        for text in ["", " ", "R1.1", "C10", "+3V3", "USB_D-", "Rev A 2026-12-22", "  A  "] {
            assert!((width(text, h) - reach(&strokes(text, h, false))).abs() <= 1, "{text:?}");
            let mirrored: Vec<_> = strokes(text, h, true).iter().map(|(a, b)| (pt(-a.x, a.y), pt(-b.x, b.y))).collect();
            assert_eq!(mirrored, strokes(text, h, false), "{text:?}");
        }
        assert_eq!(width("A ", h), width("A", h), "trailing spaces");
        assert!(width("A B", h) > width("AB", h));
        for c in (' '..='~').map(String::from) {
            assert!((width(&c, h) - reach(&strokes(&c, h, false))).abs() <= 1, "{c:?}");
        }
        let unknown = strokes("?", h, false);
        for c in chars().filter(|c| *c != '?') {
            assert_ne!(strokes(&c.to_string(), h, false), unknown, "{c} has no glyph of its own");
        }
    }

    #[test]
    fn neighbouring_glyphs_stay_a_stroke_apart_at_the_default_silk_size() {
        let (h, stroke) = (1_000_000, 150_000);
        for a in chars() {
            for b in chars() {
                let first = strokes(&a.to_string(), h, false);
                // The second glyph on its own, moved to where the pair puts it.
                let pair = strokes(&format!("{a}{b}"), h, false);
                let second = &pair[first.len()..];
                let clear = first
                    .iter()
                    .flat_map(|p| second.iter().map(|q| coppercraft_geom::segment_distance(p.0, p.1, q.0, q.1)))
                    .fold(f64::MAX, f64::min)
                    - stroke as f64;
                assert!(clear >= (stroke - 2) as f64, "{a}{b}: {clear}");
            }
        }
    }

    /// Small letters are their own, smaller than the capitals, and only those with a tail go
    /// below the baseline.
    #[test]
    fn small_letters_are_small_and_have_tails() {
        let h = 6_000_000;
        for c in 'a'..='z' {
            let (small, big) = (strokes(&c.to_string(), h, false), strokes(&c.to_ascii_uppercase().to_string(), h, false));
            assert_ne!(small, big, "{c}");
            let top = small.iter().flat_map(|(a, b)| [a.y, b.y]).max().unwrap();
            let want = match c { 't' => 5_600_000, 'b' | 'd' | 'f' | 'h' | 'i' | 'j' | 'k' | 'l' => 6_000_000, _ => 4_000_000 };
            // A round letter is drawn in straight pieces, which may stop just short of its height.
            assert!((want - 100_000..=want).contains(&top), "{c}: {top}");
            assert_eq!(depth(&c.to_string(), h), if "gjpqy".contains(c) { 2_000_000 } else { 0 }, "{c}");
        }
        assert_eq!((depth("SENSOR V1.2", h), depth("Sensor type", h)), (0, 2_000_000));
    }

    #[test]
    fn altium_spacing_is_that_of_its_default_stroke_font() {
        let h = 6_000_000;
        // Where the characters start and how far the text reaches on Altium's own Gerbers.
        for (text, starts, end) in [
            ("C230", vec![0, 6, 12, 18], 22),
            ("J13", vec![0, 6, 11], 15),
            ("IC4", vec![0, 5, 11], 15),
            ("6V-12V", vec![0, 6, 12, 18, 23, 29], 33),
            ("3.3V", vec![0, 6, 11, 17], 21),
            ("DDR3 BOT", vec![0, 6, 12, 18, 24, 30, 36, 42], 46),
            ("1", vec![0], 2),
        ] {
            assert_eq!(width_spaced(text, h, true), end * 1_000_000, "{text:?}");
            let all = strokes_spaced(text, h, false, true);
            assert!(reach(&all) <= end * 1_000_000, "{text:?}");
            // The last character starts in its own place.
            let last = strokes(&text[text.len() - 1..], h, false).len();
            let from = all[all.len() - last..].iter().flat_map(|(a, b)| [a.x, b.x]).min().unwrap();
            assert!((0..=1_000_000).contains(&(from - starts.last().unwrap() * 1_000_000)), "{text:?}: {from}");
        }
        // The dot sits in its cell, not against its neighbours.
        let dot = strokes_spaced("2.", h, false, true);
        assert!(dot.last().unwrap().0.x > 6_000_000);
        assert!(width("R1.1", h) < width_spaced("R1.1", h, true));
    }

    #[test]
    fn every_glyph_fits_its_cell() {
        // One glyph at 6 mm: at most 4 mm wide, 6 mm high, and 2 mm below the baseline.
        for c in chars() {
            let s = strokes(&c.to_string(), 6_000_000, false);
            assert!(!s.is_empty(), "{c} has no strokes");
            for p in s.iter().flat_map(|(a, b)| [a, b]) {
                assert!((0..=4_000_000).contains(&p.x) && (-2_000_000..=6_000_000).contains(&p.y), "{c}: {p:?}");
            }
        }
    }
}
