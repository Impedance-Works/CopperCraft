//! How a schematic is drawn: the sizes, offsets and symbol shapes the app canvas and the sheet
//! pictures (PDF, PNG) share, so the screen and a printed sheet agree. Each value is Altium's
//! default where Altium has one; the colours are in `coppercraft_render::sch_palette`.

use crate::geom::{Coord, Point, Rect};
use crate::sch::{LabelPlace, PowerPort, PowerStyle};

/// One Altium schematic unit (10 mil); its "Small" line width.
pub const UNIT: Coord = 254_000;
/// Wires, pins and object outlines: Altium's Small width.
pub const LINE_W: Coord = UNIT;
/// A blanket's edge in Altium's PDF of LimeSDR-USB: a 1 mil line, dashes and gaps about 14 mil.
pub const BLANKET_W: Coord = 25_400;
pub const BLANKET_DASH: Coord = 14 * 25_400;
pub const BUS_W: Coord = 3 * UNIT;
/// A signal harness with no width of its own: Altium's Medium, 30 mil.
pub const HARNESS_W: Coord = 3 * UNIT;
/// Measured from Altium's PDF of its automatic junctions.
pub const JUNCTION_R: Coord = 2 * UNIT;
/// Half the width of a No ERC cross.
pub const NO_ERC_R: Coord = 762_000;

/// The one default height of schematic text, for everything that has no size of its own (a stored
/// size of 0). It is the font's line height: capitals are about 1.15 mm of it, so names on pins
/// 2.54 mm apart stay clear of each other.
pub const TEXT_H: Coord = 1_800_000;
/// Free text and symbol text given a size are never drawn smaller than this.
const TEXT_MIN_H: Coord = 5 * UNIT;

/// The height a free or symbol text of `size` is drawn at.
pub fn text_height(size: Coord) -> Coord {
    if size > 0 { size.max(TEXT_MIN_H) } else { TEXT_H }
}
/// Gap between a text and the object edge it labels (port name, sheet name and file).
pub const TEXT_GAP: Coord = UNIT;

/// An overbar's width, for a name `h` high.
pub fn overbar_w(h: Coord) -> Coord {
    h / 16
}

/// The filled head at the end `end` of a line `width` wide that comes from `tail`. Measured from
/// Altium's PDFs of public boards, on lines 10 and 30 mil wide: the tip is 1.5 line widths past the
/// end, the base 4 before it and 4 across, and all of it twice that for a shape size of 1.
pub fn arrow_head(tail: Point, end: Point, width: Coord, size: u8) -> Option<[Point; 3]> {
    let (dx, dy) = ((end.x - tail.x) as f64, (end.y - tail.y) as f64);
    let len = dx.hypot(dy);
    if len <= 0.0 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let unit = width.max(1) as f64 * (f64::from(size) + 1.0);
    let at = |along: f64, across: f64| Point {
        x: (end.x as f64 + (ux * along - uy * across) * unit).round() as Coord,
        y: (end.y as f64 + (uy * along + ux * across) * unit).round() as Coord,
    };
    Some([at(1.5, 0.0), at(-4.0, 2.0), at(-4.0, -2.0)])
}

/// The heads of the arrow ends of a line through `points`.
pub fn line_arrows(points: &[Point], width: Coord, size: u8, start: bool, end: bool) -> Vec<[Point; 3]> {
    let mut out = vec![];
    if points.len() < 2 {
        return out;
    }
    if start && let Some(h) = arrow_head(points[1], points[0], width, size) {
        out.push(h);
    }
    let last = points.len() - 1;
    if end && let Some(h) = arrow_head(points[last - 1], points[last], width, size) {
        out.push(h);
    }
    out
}

/// The bars over the name `l`, its markup already taken out by [`crate::sch::parse_overbar`], which
/// gave `bars`. `top` is how far the tops of its capitals are above `l.at`, and `width` measures a
/// piece of it in the font it is drawn in.
pub fn overbars(l: &LabelPlace, bars: &[(f64, f64)], top: f64, width: impl Fn(&str) -> f64) -> Vec<[Point; 2]> {
    let letters = l.text.chars().count() as f64;
    let until = |f: f64| width(&l.text.chars().take((f * letters).round() as usize).collect::<String>());
    let (start, y) = (l.anchor.0 * width(&l.text), (top + 0.08 * l.size as f64).round() as Coord);
    let at = |f: f64| l.at + Point { x: (until(f) - start).round() as Coord, y }.rotated(l.angle);
    bars.iter().map(|(a, b)| [at(*a), at(*b)]).collect()
}

/// Where a pin's number goes and which corner of the text sits there ((0, 0) bottom left).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PinNumber {
    pub at: Point,
    pub angle: f64,
    pub anchor: (f64, f64),
}

/// The number of a pin from `a` (body end) to `b` (sheet frame), `chars` long and `h` high.
pub fn pin_number(a: Point, b: Point, chars: usize, h: Coord) -> PinNumber {
    // Altium sets the number at the body end of the pin (`a`), 60 mil along it, above a flat pin
    // and left of a vertical one.
    // One too long for that slides towards the body, so it does not run past the tip into a net label.
    let room = (b.x - a.x).abs().max((b.y - a.y).abs()) - UNIT - chars as Coord * h * 6 / 10;
    let along = room.clamp(UNIT, 8 * UNIT);
    if a.x == b.x {
        let dir = if b.y >= a.y { 1 } else { -1 };
        // Read bottom to top, its baseline left of the pin.
        PinNumber { at: Point { x: a.x - UNIT, y: a.y + dir * along }, angle: 90.0, anchor: (if dir > 0 { 0.0 } else { 1.0 }, 0.0) }
    } else {
        let dir = if b.x >= a.x { 1 } else { -1 };
        PinNumber { at: Point { x: a.x + dir * along, y: a.y + UNIT }, angle: 0.0, anchor: (if dir > 0 { 0.0 } else { 1.0 }, 0.0) }
    }
}

/// A power port's symbol in sheet coordinates: its lines, an optional ring (centre, radius) and
/// where its net name goes.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerLook {
    pub lines: Vec<[Point; 2]>,
    pub ring: Option<(Point, Coord)>,
    pub label: Point,
    pub anchor: (f64, f64),
}

/// Map a distance along and across the port, in mils, to sheet coordinates.
fn power_transform(pp: &PowerPort) -> impl Fn(f64, f64) -> Point {
    let (sn, cs) = pp.angle.to_radians().sin_cos();
    let at = pp.at;
    move |l, side| at + Point { x: ((l * cs - side * sn) * 25_400.0) as Coord, y: ((l * sn + side * cs) * 25_400.0) as Coord }
}

/// The space between a power port's symbol and its name, in mils.
const POWER_NAME_GAP: f64 = 20.0;

fn power_label_at(pp: &PowerPort, dir: impl Fn(f64, f64) -> Point) -> (Point, (f64, f64)) {
    // The name starts just past its symbol, centred on the stem: beside it its end, above it its
    // baseline, below it the tops of its capitals.
    let quarter = (pp.angle / 90.0).round().rem_euclid(4.0) as i32;
    let distance = if pp.font.face.is_stroke() {
        let mut d = POWER_NAME_GAP
            + match pp.style {
                PowerStyle::PowerGround => 190.0,
                PowerStyle::Circle => 150.0,
                PowerStyle::Arrow => 120.0,
                PowerStyle::Bar => 100.0,
                PowerStyle::Wave => 125.0,
                PowerStyle::SignalGround => 195.0,
                PowerStyle::Earth => 160.0,
                // The GOST names keep their own distances.
                PowerStyle::GostArrow | PowerStyle::GostBar => 120.0,
                PowerStyle::GostPowerGround | PowerStyle::GostEarth => 210.0,
            };
        // Above the symbol, a name with anything hanging below the baseline clears it by that much.
        if quarter == 1 && pp.net.contains(['_', 'g', 'j', 'p', 'q', 'y', 'Q', ',', '(', ')']) {
            d += pp.font.height() as f64 * crate::sch::EM * crate::sch::DESCENT / 25_400.0;
        }
        d
    } else {
        // An imported face stands where Altium puts it.
        let sideways = quarter % 2 == 0;
        match pp.style {
            PowerStyle::PowerGround if sideways => 220.0,
            PowerStyle::PowerGround | PowerStyle::SignalGround | PowerStyle::Earth | PowerStyle::GostPowerGround | PowerStyle::GostEarth => 230.0,
            PowerStyle::Circle => 180.0,
            PowerStyle::Bar if sideways => 120.0,
            PowerStyle::Bar => 110.0,
            _ => 140.0,
        }
    };
    let anchor = [(0.0, 0.5), (0.5, 0.0), (1.0, 0.5), (0.5, 1.0)][quarter as usize];
    (dir(distance, 0.0) + pp.label, anchor)
}

/// Where the net name is drawn, without building the symbol's line segments.
pub fn power_label(pp: &PowerPort) -> (Point, (f64, f64)) {
    power_label_at(pp, power_transform(pp))
}

pub fn power_port(pp: &PowerPort) -> PowerLook {
    let dir = power_transform(pp);
    let mut lines = vec![[pp.at, dir(100.0, 0.0)]];
    let mut ring = None;
    match pp.style {
        PowerStyle::PowerGround => {
            for (i, half) in [100.0, 70.0, 40.0, 10.0].iter().enumerate() {
                let l = 100.0 + i as f64 * 30.0;
                lines.push([dir(l, -half), dir(l, *half)]);
            }
        }
        PowerStyle::Circle => {
            ring = Some((dir(125.0, 0.0), 635_000));
        }
        PowerStyle::Arrow => {
            lines.push([dir(65.0, -55.0), dir(120.0, 0.0)]);
            lines.push([dir(120.0, 0.0), dir(65.0, 55.0)]);
            lines[0][1] = dir(120.0, 0.0);
        }
        PowerStyle::Bar => {
            lines.push([dir(100.0, -50.0), dir(100.0, 50.0)]);
        }
        PowerStyle::Wave => {
            let wave = [(100.0, -100.0), (125.0, -50.0), (100.0, 0.0), (75.0, 50.0), (100.0, 100.0)];
            lines.extend(wave.windows(2).map(|span| [dir(span[0].0, span[0].1), dir(span[1].0, span[1].1)]));
        }
        PowerStyle::SignalGround => {
            let a = dir(100.0, -85.0);
            let b = dir(100.0, 85.0);
            let point = dir(195.0, 0.0);
            lines.extend([[a, b], [b, point], [point, a]]);
        }
        PowerStyle::Earth => {
            lines.push([dir(100.0, -100.0), dir(100.0, 100.0)]);
            for side in [-65.0, 0.0, 65.0] {
                lines.push([dir(100.0, side), dir(160.0, side - 40.0)]);
            }
        }
        // The GOST (Russian drawing standard) set: a narrower head whose tip is the stem's end.
        // These shapes are approximations until checked against an Altium sample.
        PowerStyle::GostArrow => {
            lines.push([dir(70.0, -30.0), dir(100.0, 0.0)]);
            lines.push([dir(100.0, 0.0), dir(70.0, 30.0)]);
        }
        PowerStyle::GostBar => {
            lines.push([dir(100.0, -30.0), dir(100.0, 30.0)]);
        }
        PowerStyle::GostPowerGround => {
            for (i, half) in [100.0, 60.0, 20.0].iter().enumerate() {
                let l = 100.0 + i as f64 * 40.0;
                lines.push([dir(l, -half), dir(l, *half)]);
            }
        }
        PowerStyle::GostEarth => {
            lines.push([dir(100.0, -100.0), dir(100.0, 100.0)]);
            for side in [-80.0, -40.0, 0.0, 40.0, 80.0] {
                lines.push([dir(100.0, side), dir(140.0, side - 30.0)]);
            }
        }
    }
    let (label, anchor) = power_label_at(pp, dir);
    PowerLook { lines, ring, label, anchor }
}

// The sizes of the differential pair mark, here and in [`diff_pair_with`], were chosen by eye to be
// like Altium's mark and clear of a wire 100 mil away. They are not measured from a file or drawing.

/// A differential pair mark's line width: 8 mil, drawn like a thin sheet line.
pub const DIFF_PAIR_W: Coord = 8 * 25_400;
/// The value inside a differential pair mark, in a bold sans face, and what is written beside the
/// mark: 47 mil, so that two lines are as high as the mark.
pub const DIFF_PAIR_TEXT_H: Coord = 47 * 25_400;
/// The width of the open middle of the mark, between the two bends: 122 mil.
const DIFF_PAIR_MID: Coord = 122 * 25_400;
/// The bold sans face of a differential pair mark's value.
pub fn diff_pair_font() -> crate::pcb::TextFont {
    crate::pcb::TextFont::TrueType { family: "Liberation Sans".into(), bold: true, italic: false }
}

/// The impedance value written on a directive or blanket itself, if it has one.
pub fn direct_impedance(item: &crate::sch::Item) -> Option<String> {
    match &item.kind {
        crate::sch::Kind::ParameterSet(p) if p.is_diff_pair() => crate::impedance::param_label(&p.params),
        crate::sch::Kind::Blanket(b) if b.is_diff_pair() => crate::impedance::param_label(&b.params),
        _ => None,
    }
}

/// The differential pair directive at `at` on its wire, turned by `angle`: two lines that start
/// together and swell apart and close again, the slanted stem part of the lower one. With no
/// value it is the short mark; with a value the longer mark opens its middle to hold it.
pub fn diff_pair_with(at: Point, angle: f64, value: Option<&str>) -> [Vec<Point>; 2] {
    const MIL: f64 = 25_400.0;
    let (sn, cs) = angle.to_radians().sin_cos();
    let p = |x: f64, y: f64| Point { x: at.x + ((x * cs - y * sn) * MIL).round() as Coord, y: at.y + ((x * sn + y * cs) * MIL).round() as Coord };
    let Some(value) = value else {
        let lower = vec![p(0.0, 0.0), p(30.0, 39.0), p(88.0, 39.0), p(104.0, 23.0), p(150.0, 23.0), p(166.0, 39.0), p(224.0, 39.0)];
        let upper = vec![p(30.0, 61.0), p(88.0, 61.0), p(104.0, 77.0), p(150.0, 77.0), p(166.0, 61.0), p(224.0, 61.0)];
        return [lower, upper];
    };
    // Keep the text at its 47 mil size; if it is wider than the middle, open the middle evenly.
    let wide = (crate::sch::text_ems(value) * crate::sch::EM * DIFF_PAIR_TEXT_H as f64 * 1.12).ceil() as Coord;
    let extra = (wide - DIFF_PAIR_MID).max(0) as f64 / 2.0 / MIL;
    let (l, r) = (78.0 - extra, 200.0 + extra);
    let lower = vec![p(0.0, 0.0), p(30.0, 39.0), p(62.0, 39.0), p(l, 23.0), p(r, 23.0), p(216.0, 39.0), p(248.0, 39.0)];
    let upper = vec![p(30.0, 61.0), p(62.0, 61.0), p(l, 77.0), p(r, 77.0), p(216.0, 61.0), p(248.0, 61.0)];
    [lower, upper]
}

/// The differential pair directive at `at` with no value: the plain mark.
pub fn diff_pair(at: Point, angle: f64) -> [Vec<Point>; 2] {
    diff_pair_with(at, angle, None)
}

/// Where a differential pair mark's value is centred, turned with the mark.
pub fn diff_pair_text_at(at: Point, angle: f64) -> Point {
    const MIL: f64 = 25_400.0;
    let (sn, cs) = angle.to_radians().sin_cos();
    Point { x: at.x + ((139.0 * cs - 50.0 * sn) * MIL).round() as Coord, y: at.y + ((139.0 * sn + 50.0 * cs) * MIL).round() as Coord }
}

/// A blanket's marks beside its dashed outline: the small triangle at the top left and the
/// "i" circle on a stem where its directive touches the outline (Altium's look, measured from
/// its PDF), with the name above or beside the circle.
#[derive(Debug, Clone, PartialEq)]
pub struct BlanketLook {
    pub triangle: [Point; 3],
    pub stem: [Point; 2],
    pub circle: (Point, Coord),
    pub label: Point,
    pub anchor: (f64, f64),
}

pub fn blanket(b: &crate::sch::Blanket) -> Option<BlanketLook> {
    const MIL: f64 = 25_400.0;
    let bb = b.bbox();
    if b.points.is_empty() {
        return None;
    }
    let p = |x: f64, y: f64| Point { x: bb.min.x + (x * MIL) as Coord, y: bb.max.y + (y * MIL) as Coord };
    let triangle = [p(10.0, -87.0), p(93.0, -87.0), p(51.0, -23.0)];
    let (at, angle) = b.tag.unwrap_or((Point { x: (bb.min.x + bb.max.x) / 2, y: bb.max.y }, 90.0));
    let d = directive(at, angle);
    Some(BlanketLook { triangle, stem: d.stem, circle: d.circle, label: d.label, anchor: d.anchor })
}

/// A parameter set directive at `at`, its stem pointing along `angle` (Altium's ORIENTATION):
/// a stem, an "i" circle and the name beyond it, on a blanket or on a wire.
#[derive(Debug, Clone, PartialEq)]
pub struct DirectiveLook {
    pub stem: [Point; 2],
    pub circle: (Point, Coord),
    pub label: Point,
    pub anchor: (f64, f64),
}

pub fn directive(at: Point, angle: f64) -> DirectiveLook {
    const MIL: f64 = 25_400.0;
    let dir = (angle / 90.0).round().rem_euclid(4.0) as i32;
    let (dx, dy) = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][dir as usize];
    let along = |d: f64| Point { x: at.x + (dx * d * MIL) as Coord, y: at.y + (dy * d * MIL) as Coord };
    let (stem, r) = (70.0, 63.0);
    let anchor = [(0.0, 0.5), (0.5, 0.0), (1.0, 0.5), (0.5, 1.0)][dir as usize];
    DirectiveLook { stem: [at, along(stem)], circle: (along(stem + r), (r * MIL) as Coord), label: along(stem + 2.0 * r + 40.0), anchor }
}

/// The box a blanket covers as drawn: its outline, flag and, for a differential pair, the mark
/// with `value` in it.
pub fn blanket_box(b: &crate::sch::Blanket, value: Option<&str>) -> Rect {
    let mut r = b.bbox();
    let Some(l) = blanket(b) else { return r };
    r = r.union(l.triangle.iter().copied().collect());
    if b.name.is_empty() && b.tag.is_none() {
        return r;
    }
    if b.is_diff_pair() {
        let angle = b.tag.map_or(90.0, |t| t.1);
        return r.union(diff_pair_with(l.stem[0], angle, value).iter().flatten().copied().collect());
    }
    r = r.union(l.stem.iter().copied().collect());
    r = r.union(Rect::new(l.circle.0, l.circle.0).inflate(l.circle.1));
    if !b.name.is_empty() {
        let place = LabelPlace { text: b.name.clone(), at: l.label, anchor: l.anchor, size: TEXT_H, angle: 0.0, flipped: false };
        r = r.union(crate::sch::label_rect(&place));
    }
    r
}

/// What is written beside a parameter set directive in text of height `h`: its name, then with
/// `params` those of its parameters that are not hidden. Beside a differential pair mark, with
/// `value` in it, the lines are past its open end and off the wire, in the size of the value.
pub fn parameter_set_lines(p: &crate::sch::ParameterSet, value: Option<&str>, h: Coord, params: bool) -> Vec<LabelPlace> {
    const MIL: f64 = 25_400.0;
    let pair = p.is_diff_pair();
    let in_mark = pair && value.is_some() && crate::impedance::param_label(&p.params).as_deref() == value;
    let twice = |n: &str| in_mark && n.eq_ignore_ascii_case("Impedance");
    let shown = p.params.iter().filter(|q| params && !p.only_mark() && !p.hidden.contains(&q.name) && !twice(&q.name)).map(|q| format!("{}={}", q.name, q.value));
    let lines: Vec<String> = std::iter::once(p.name.clone()).filter(|n| !n.is_empty() && !pair).chain(shown).collect();
    let (mut at, anchor, h) = if pair {
        let end = diff_pair_with(Point::ZERO, 0.0, value)[0].iter().map(|q| q.x).max().unwrap_or(0) as f64 + 14.0 * MIL;
        let (sn, cs) = p.angle.to_radians().sin_cos();
        let off = 6.0 * MIL;
        let dir = (p.angle / 90.0).round().rem_euclid(4.0) as usize;
        let anchor = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)][dir];
        let first = if dir < 2 { DIFF_PAIR_TEXT_H * (lines.len() as Coord - 1).max(0) } else { 0 };
        let at = p.at + Point { x: (end * cs - off * sn).round() as Coord, y: (end * sn + off * cs).round() as Coord + first };
        (at, anchor, DIFF_PAIR_TEXT_H)
    } else {
        let l = directive(p.at, p.angle);
        (l.label, l.anchor, h)
    };
    lines.into_iter().map(|text| {
        let place = LabelPlace { text, at, anchor, size: h, angle: 0.0, flipped: false };
        at = at - Point { x: 0, y: h };
        place
    }).collect()
}

/// The box a parameter set directive covers as drawn: the pair mark's lines (with `value`), or the
/// "i" stem and ring, and what is written beside it, whichever way it is turned.
pub fn parameter_set_box_with(p: &crate::sch::ParameterSet, value: Option<&str>) -> Rect {
    let mark: Rect = if p.is_diff_pair() {
        diff_pair_with(p.at, p.angle, value).iter().flatten().copied().collect()
    } else {
        let l = directive(p.at, p.angle);
        l.stem.iter().copied().collect::<Rect>().union(Rect::new(l.circle.0, l.circle.0).inflate(l.circle.1))
    };
    parameter_set_lines(p, value, TEXT_H, true).iter().fold(mark, |r, l| r.union(crate::sch::label_rect(l)))
}

/// [`parameter_set_box_with`] using the value in the directive's own `Impedance`, if one is set.
pub fn parameter_set_box(p: &crate::sch::ParameterSet) -> Rect {
    let value = crate::impedance::param_label(&p.params);
    parameter_set_box_with(p, value.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_of_vertical_pins_100_mil_apart_stay_between_their_own_lines() {
        for tip in [-300, 300] {
            let mil = |x: i64, y: i64| Point { x: x * 25_400, y: y * 25_400 };
            let n = pin_number(mil(100, 0), mil(100, tip), 2, TEXT_H);
            // Turned along the pin, so only its height, not its digits, goes towards the next pin.
            assert_eq!(n.angle, 90.0);
            assert!(n.at.x < mil(100, 0).x && n.at.x - TEXT_H > mil(0, 0).x, "clear of both lines");
        }
    }

    #[test]
    fn pin_numbers_sit_above_or_beside_the_pin() {
        let mil = |x: i64, y: i64| Point { x: x * 25_400, y: y * 25_400 };
        assert_eq!(pin_number(mil(0, 0), mil(200, 0), 2, TEXT_H), PinNumber { at: mil(80, 10), angle: 0.0, anchor: (0.0, 0.0) });
        assert_eq!(pin_number(mil(0, 0), mil(0, -200), 2, TEXT_H), PinNumber { at: mil(-10, -80), angle: 90.0, anchor: (1.0, 0.0) });
        // A short pin, or a long number, keeps the number over the pin.
        for (chars, len) in [(1, 100), (2, 100), (4, 200)] {
            let end = pin_number(mil(0, 0), mil(len, 0), chars, TEXT_H).at.x + chars as Coord * TEXT_H * 6 / 10;
            assert!(end <= mil(len, 0).x, "{chars} characters on {len} mil");
        }
    }

    #[test]
    fn a_directive_is_a_ring_on_a_stem_along_its_angle() {
        for (angle, x, y) in [(0.0, 1, 0), (90.0, 0, 1), (180.0, -1, 0), (270.0, 0, -1)] {
            let d = directive(Point::ZERO, angle);
            assert_eq!((d.stem[1].x.signum(), d.stem[1].y.signum()), (x, y));
            assert_eq!((d.circle.0.x.signum(), d.circle.0.y.signum()), (x, y));
            assert!(d.label.x.abs() + d.label.y.abs() > d.circle.0.x.abs() + d.circle.0.y.abs() + d.circle.1);
        }
    }

    #[test]
    fn a_diff_pair_directive_swells_and_turns_with_its_angle() {
        let [lower, upper] = diff_pair(Point::ZERO, 0.0);
        assert_eq!(lower[0], Point::ZERO);
        assert!(upper[2].y > upper[0].y && upper[3].y > upper[4].y);
        assert!(lower[3].y < lower[1].y && lower[4].y < lower[5].y);
        assert!(lower[6].x > lower[0].x && upper[5].x > upper[0].x);
        let [lower90, upper90] = diff_pair(Point::ZERO, 90.0);
        assert_eq!(lower90[0], Point::ZERO);
        assert!(upper90[5].y > upper90[0].y && upper90[3].x < upper90[0].x);
    }

    #[test]
    fn a_diff_pair_value_opens_the_mark_and_stretches_for_a_longer_one() {
        let mil = |x: i64, y: i64| Point { x: x * 25_400, y: y * 25_400 };
        let plain = diff_pair(Point::ZERO, 0.0);
        assert_eq!(plain[0][6].x, mil(224, 0).x);
        let [lower, upper] = diff_pair_with(Point::ZERO, 0.0, Some("100Ω"));
        assert_eq!(lower[0], Point::ZERO);
        assert_eq!(lower[6].x, mil(248, 0).x);
        assert_eq!(upper[5].x, mil(248, 0).x);
        assert_eq!(lower[3].x, mil(78, 0).x);
        assert_eq!(lower[4].x, mil(200, 0).x);
        let boxed: Rect = lower.iter().chain(&upper).copied().collect();
        assert!(boxed.contains(mil(240, 39)) && boxed.contains(mil(139, 50)));
        // A value wider than the middle pushes its ends apart; the outer points and text size stay.
        let [long, _] = diff_pair_with(Point::ZERO, 0.0, Some("1000.5Ω"));
        assert!(long[3].x < mil(78, 0).x && long[4].x > mil(200, 0).x);
        assert_eq!(long[6].x, mil(248, 0).x);
        // The click box of a directive with an Impedance covers the longer mark, and no value keeps the short one.
        let p = crate::sch::ParameterSet { at: Point::ZERO, angle: 0.0, name: "DIFFPAIR".into(), params: vec![crate::Param { name: "Impedance".into(), value: "100R".into() }], ..Default::default() };
        assert!(parameter_set_box(&p).contains(mil(240, 39)));
        let mut q = p.clone();
        q.params.clear();
        assert!(!parameter_set_box(&q).contains(mil(240, 39)));
    }

    #[test]
    fn a_blanket_directive_points_out_of_its_edge() {
        let mil = |x: i64, y: i64| Point { x: x * 25_400, y: y * 25_400 };
        let b = crate::sch::Blanket { points: vec![mil(0, 0), mil(400, 0), mil(400, 200), mil(0, 200)], tag: Some((mil(100, 200), 90.0)), ..Default::default() };
        let l = blanket(&b).unwrap();
        assert_eq!(l.stem[0], mil(100, 200));
        assert_eq!(l.circle.0.x, mil(100, 0).x);
        assert!(l.circle.0.y > l.stem[1].y && l.label.y > l.circle.0.y && l.anchor == (0.5, 0.0));
        let left = crate::sch::Blanket { tag: Some((mil(0, 100), 180.0)), ..b };
        let l = blanket(&left).unwrap();
        assert!(l.circle.0.x < 0 && l.label.x < l.circle.0.x && l.anchor == (1.0, 0.5));
    }

    #[test]
    fn every_power_style_has_a_file_key_and_the_gost_ones_follow_altiums_numbering() {
        for style in PowerStyle::ALL {
            assert_eq!(serde_json::to_string(&style).unwrap(), format!("\"{}\"", style.key()));
        }
        assert_eq!(PowerStyle::ALL[7], PowerStyle::GostArrow);
        assert_eq!(PowerStyle::ALL[10], PowerStyle::GostBar);
        assert!(PowerStyle::GostEarth.is_ground() && !PowerStyle::GostBar.is_ground());
    }

    #[test]
    fn power_port_styles_have_distinct_geometry_at_the_same_connection_point() {
        let styles = PowerStyle::ALL;
        let mut drawn = Vec::new();
        for style in styles {
            let port = PowerPort { style, ..Default::default() };
            let geometry = power_port(&port);
            assert_eq!(geometry.lines[0][0], port.at);
            assert!(!drawn.iter().any(|prior: &PowerLook| prior.lines == geometry.lines && prior.ring == geometry.ring));
            drawn.push(geometry);
        }
    }

    #[test]
    fn a_ground_hangs_its_name_below() {
        let pp = PowerPort { at: Point::ZERO, net: "GND".into(), style: PowerStyle::PowerGround, angle: 270.0, show_net: true, label: Point::ZERO, ..Default::default() };
        let l = power_port(&pp);
        assert_eq!(l.lines.len(), 5);
        assert_eq!(l.anchor, (0.5, 1.0));
        assert!(l.label.y < -200 * 25_400 && l.label.x.abs() < 10);
    }

    #[test]
    fn a_moved_power_label_is_hit_where_it_draws() {
        use crate::Id;
        use crate::geom::pt;
        use crate::sch::{Item, Kind, Sheet, sheet_texts};

        let pp = PowerPort { at: pt(500_000, 100_000), net: "GND".into(), style: PowerStyle::Earth, angle: 270.0, show_net: true, label: pt(300_000, 400_000), ..Default::default() };
        let look = power_port(&pp);
        let sheet = Sheet { items: vec![Item { id: Id(1), origin: None, style: Default::default(), kind: Kind::PowerPort(pp) }.into()], ..Default::default() };
        let labels = sheet_texts(&sheet);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].rect.max.y, look.label.y);
        assert!((labels[0].rect.centre().x - look.label.x).abs() <= 1);
    }

    #[test]
    fn hex_colours_need_one_hash_and_six_hex_digits() {
        assert_eq!(parse_hex6("FFCC00"), Some(0xFFCC00));
        assert_eq!(parse_hex6(" #ffcc00 "), Some(0xFFCC00));
        assert_eq!(parse_hex6("+12345"), None);
        assert_eq!(parse_hex6("###123456"), None);
        assert_eq!(parse_hex6("#12345g"), None);
        assert_eq!(parse_hex6("FFCC0"), None);
    }
}

/// `#RRGGBB` or `RRGGBB` (exactly six hex digits) as a number; the one hex colour parser.
pub fn parse_hex6(s: &str) -> Option<u32> {
    let s = s.trim();
    let t = s.strip_prefix('#').unwrap_or(s);
    (t.len() == 6 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(t, 16).ok()).flatten()
}

#[cfg(test)]
mod arrow_tests {
    use super::*;
    use crate::geom::pt;

    /// The corners Altium's own PDFs have, in units of 10 mil, from a line ending at the origin.
    #[test]
    fn arrow_heads_are_as_large_as_altium_draws_them() {
        const U: Coord = 254_000;
        let head = |width, size| arrow_head(pt(-28 * U, 0), pt(0, 0), width, size).unwrap();
        assert_eq!(head(3 * U, 0), [pt(9 * U / 2, 0), pt(-12 * U, 6 * U), pt(-12 * U, -6 * U)]);
        assert_eq!(head(U, 1), [pt(3 * U, 0), pt(-8 * U, 4 * U), pt(-8 * U, -4 * U)]);
        assert!(arrow_head(pt(0, 0), pt(0, 0), U, 0).is_none(), "a line with no length has no direction");
    }
}
