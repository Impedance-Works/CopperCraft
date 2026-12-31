//! How a schematic is drawn: the sizes, offsets and symbol shapes the app canvas and the sheet
//! pictures (PDF, PNG) share, so the screen and a printed sheet agree. Each value is Altium's
//! default where Altium has one; the colours are in `coppercraft_render::sch_palette`.

use crate::geom::{Coord, Point};
use crate::sch::{LabelPlace, PowerPort, PowerStyle};

/// One Altium schematic unit (10 mil); its "Small" line width.
pub const UNIT: Coord = 254_000;
/// Wires, pins and object outlines: Altium's Small width.
pub const LINE_W: Coord = UNIT;
/// A blanket's edge in Altium's PDF of LimeSDR-USB: a 1 mil line, dashes and gaps about 14 mil.
pub const BLANKET_W: Coord = 25_400;
pub const BLANKET_DASH: Coord = 14 * 25_400;
pub const BUS_W: Coord = 3 * UNIT;
pub const HARNESS_W: Coord = 6 * UNIT;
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

/// The filled head of an arrow-ended line whose tip is `tip`, coming from `tail`, for a line
/// `width` wide: a triangle three widths long and wide.
pub fn arrow_head(tail: Point, tip: Point, width: Coord) -> Option<[Point; 3]> {
    let (dx, dy) = ((tip.x - tail.x) as f64, (tip.y - tail.y) as f64);
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.0 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let size = (width.max(1) as f64 * 3.0).max(1.0);
    let (bx, by) = (tip.x as f64 - ux * size, tip.y as f64 - uy * size);
    let (hx, hy) = (-uy * size * 0.5, ux * size * 0.5);
    let at = |x: f64, y: f64| Point { x: x.round() as Coord, y: y.round() as Coord };
    Some([tip, at(bx + hx, by + hy), at(bx - hx, by - hy)])
}

/// The heads of the arrow ends of a line through `points`.
pub fn line_arrows(points: &[Point], width: Coord, start: bool, end: bool) -> Vec<[Point; 3]> {
    let mut out = vec![];
    if points.len() < 2 {
        return out;
    }
    if start && let Some(h) = arrow_head(points[1], points[0], width) {
        out.push(h);
    }
    let last = points.len() - 1;
    if end && let Some(h) = arrow_head(points[last - 1], points[last], width) {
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

/// The differential pair directive at `at`, turned by `angle`: a short stem from the wire to a pair
/// of lines that swell apart and close again (stem, upper line, lower line), measured from
/// Altium's PDF.
pub fn diff_pair(at: Point, angle: f64) -> [Vec<Point>; 3] {
    const MIL: f64 = 25_400.0;
    let (sn, cs) = angle.to_radians().sin_cos();
    let p = |x: f64, y: f64| Point { x: at.x + ((x * cs - y * sn) * MIL).round() as Coord, y: at.y + ((x * sn + y * cs) * MIL).round() as Coord };
    let line = |s: f64| vec![p(51.0, 61.0 + s * 14.0), p(112.0, 61.0 + s * 14.0), p(127.0, 61.0 + s * 38.0), p(173.0, 61.0 + s * 38.0), p(191.0, 61.0 + s * 14.0), p(235.0, 61.0 + s * 14.0)];
    [vec![p(31.0, 31.0), p(51.0, 61.0)], line(1.0), line(-1.0)]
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
        let [stem, up, down] = diff_pair(Point::ZERO, 0.0);
        assert!(stem[0].x > 0 && stem[0].y > 0);
        assert!(up[3].y > up[0].y && down[3].y < down[0].y && up[5].x > up[0].x);
        let [_, up90, _] = diff_pair(Point::ZERO, 90.0);
        assert!(up90[5].y > up90[0].y && up90[3].x < up90[0].x);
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
}

/// `#RRGGBB` or `RRGGBB` (exactly six hex digits) as a number; the one hex colour parser.
pub fn parse_hex6(s: &str) -> Option<u32> {
    let t = s.trim().trim_start_matches('#');
    (t.len() == 6 && t.is_ascii()).then(|| u32::from_str_radix(t, 16).ok()).flatten()
}
