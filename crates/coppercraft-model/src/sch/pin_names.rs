//! Pin name text inside symbol bodies, and overbar markup.

use super::*;

/// Where and how to draw a pin's name inside the symbol body, Altium style. Shared by the app
/// and the screenshot renderer so both draw the same thing.
#[derive(Debug, Clone, PartialEq)]
pub struct PinLabel {
    /// The name with overbar markup removed.
    pub text: String,
    /// The end of the text that touches the body, in the sheet frame.
    pub at: Point,
    /// 0 for left and right pins, 90 for top and bottom pins (reads upwards).
    pub angle: f64,
    /// Anchor in the text's own frame: (0, 0.5) starts at `at`, (1, 0.5) ends there.
    pub anchor: (f64, f64),
    /// Overbars as fractions (0..1) of the text length.
    pub bars: Vec<(f64, f64)>,
}

/// Split a net or pin name into plain text and overbar ranges, as fractions of its letters. A
/// leading `~` overbars the whole name (`~RESET`), `~{WR}` a part (`A~{B}C`). Altium's forms bar a
/// letter at a time: a backslash after each (`E\N\`), or a slash before each from the start of the
/// name (`/E/N`, at least two, so `/RESET`, `I/O` and `A/B/C` are plain names).
pub fn parse_overbar(name: &str) -> (String, Vec<(f64, f64)>) {
    let mut text = String::new();
    let mut ranges: Vec<(usize, usize)> = vec![];
    if !name.starts_with('/') && !name.contains(['~', '\\']) {
        return (name.into(), vec![]);
    }
    let cs: Vec<char> = name.chars().collect();
    let slashed = cs.chunks_exact(2).take_while(|p| p[0] == '/' && !p[1].is_whitespace() && !matches!(p[1], '/' | '\\' | '~')).count();
    let mut i = 0;
    if slashed >= 2 {
        text.extend(cs[..slashed * 2].iter().skip(1).step_by(2));
        ranges.push((0, slashed));
        i = slashed * 2;
    }
    while i < cs.len() {
        if cs[i] == '~' && cs.get(i + 1) == Some(&'{') && let Some(end) = cs[i + 2..].iter().position(|c| *c == '}') {
            let start = text.chars().count();
            text.extend(&cs[i + 2..i + 2 + end]);
            ranges.push((start, text.chars().count()));
            i += end + 3;
        } else if cs[i] == '~' && i == 0 && cs.len() > 1 {
            text.extend(&cs[1..]);
            ranges.push((0, text.chars().count()));
            break;
        } else if cs.get(i + 1) == Some(&'\\') {
            // Altium's own form: a backslash after each barred character (`E\N\`).
            let start = text.chars().count();
            text.push(cs[i]);
            match ranges.last_mut() {
                Some(last) if last.1 == start => last.1 += 1,
                _ => ranges.push((start, start + 1)),
            }
            i += 2;
        } else {
            text.push(cs[i]);
            i += 1;
        }
    }
    let n = text.chars().count().max(1) as f64;
    (text, ranges.into_iter().map(|(a, b)| (a as f64 / n, b as f64 / n)).collect())
}

/// Whether the symbol has a body outline to write pin names inside: a rectangle, or a closed
/// outline (polygon, closed polyline or a loop of lines, like an op-amp's triangle) at least
/// 300 mil across both ways, so a diode's or transistor's small arrows do not count.
pub fn has_body(symbol: &Symbol) -> bool {
    const BIG: i64 = 300 * 25_400;
    let big = |pts: &[Point]| {
        let (xs, ys) = (pts.iter().map(|p| p.x), pts.iter().map(|p| p.y));
        let w = xs.clone().max().unwrap_or(0) - xs.min().unwrap_or(0);
        let h = ys.clone().max().unwrap_or(0) - ys.min().unwrap_or(0);
        w >= BIG && h >= BIG
    };
    let mut segs: Vec<(Point, Point)> = vec![];
    for s in &symbol.shapes {
        match s {
            Shape::Rect { .. } | Shape::RoundRect { .. } => return true,
            Shape::Polygon { points, .. } if points.len() >= 3 && big(points) => return true,
            Shape::Polyline { points, .. } if points.len() >= 4 && points.first() == points.last() && big(points) => return true,
            Shape::Polyline { points, .. } | Shape::ArrowLine { points, .. } => segs.extend(points.windows(2).map(|w| (w[0], w[1]))),
            Shape::Line { a, b, .. } => segs.push((*a, *b)),
            _ => {}
        }
    }
    // Lines that close a loop: drop segments with a loose end until none are left to drop.
    loop {
        let degree = |p: Point| segs.iter().filter(|(a, b)| *a == p || *b == p).count();
        let before = segs.len();
        let keep: Vec<bool> = segs.iter().map(|(a, b)| degree(*a) >= 2 && degree(*b) >= 2).collect();
        let mut k = keep.into_iter();
        segs.retain(|_| k.next().unwrap_or(false));
        if segs.len() == before {
            break;
        }
    }
    let pts: Vec<Point> = segs.iter().flat_map(|(a, b)| [*a, *b]).collect();
    segs.len() >= 3 && big(&pts)
}

/// The label for `pin` placed with `pl`, or None when the name adds nothing (empty, the same as
/// the number) or the symbol has no body to put it in.
pub fn pin_label(symbol: &Symbol, pin: &Pin, pl: &crate::geom::Placement) -> Option<PinLabel> {
    pin_name_label(pin, pl).filter(|_| has_body(symbol))
}

/// [`pin_label`] whether or not the symbol has a body yet, as the symbol editor shows it.
pub fn pin_name_label(pin: &Pin, pl: &crate::geom::Placement) -> Option<PinLabel> {
    if pin.hidden || pin.hide_name || pin.name.is_empty() || (pin.name == pin.number && !pin.hide_number) || pin.name == "~" || pin.name == "*" {
        return None;
    }
    let (body, hot) = (pl.apply(pin.at), pl.apply(pin.hot()));
    let (dx, dy) = (body.x - hot.x, body.y - hot.y);
    // 70 mil inside the body, as Altium prints it.
    let gap = 1_778_000;
    let (text, bars) = parse_overbar(&pin.name);
    Some(if dx.abs() >= dy.abs() {
        let s = dx.signum();
        PinLabel { text, at: Point { x: body.x + s * gap, y: body.y }, angle: 0.0, anchor: (if s > 0 { 0.0 } else { 1.0 }, 0.5), bars }
    } else {
        let s = dy.signum();
        PinLabel { text, at: Point { x: body.x, y: body.y + s * gap }, angle: 90.0, anchor: (if s > 0 { 0.0 } else { 1.0 }, 0.5), bars }
    })
}

#[cfg(test)]
mod overbar_tests {
    use super::*;

    #[test]
    fn a_slash_or_backslash_with_each_letter_overbars_it() {
        let fault = ("FAULT_NOTFAULT".to_string(), vec![(0.0, 5.0 / 14.0)]);
        for name in ["/F/A/U/L/T_NOTFAULT", "F\\A\\U\\L\\T\\_NOTFAULT", "~{FAULT}_NOTFAULT"] {
            assert_eq!(parse_overbar(name), fault, "{name}");
        }
        assert_eq!(parse_overbar("/C/S"), ("CS".into(), vec![(0.0, 1.0)]));
        for name in ["I/O", "R/W", "PA5/SPI1_SCK", "/RESET", "A/B/C", "/", "//", "", "~", "/CPU/SDA"] {
            assert_eq!(parse_overbar(name), (name.to_string(), vec![]), "{name}");
        }
    }

    #[test]
    fn overbar_markup_takes_no_room() {
        let label = |text: &str| Label { at: Point::ZERO, text: text.into(), angle: 0.0, size: 0, justify: Justify::BottomLeft, font: Default::default() };
        let power = |net: &str| Sheet { items: vec![Item { id: Id(1), origin: None, style: Default::default(), kind: Kind::PowerPort(PowerPort { net: net.into(), show_net: true, ..Default::default() }) }.into()], ..Default::default() };
        for name in ["/F/A/U/L/T", "F\\A\\U\\L\\T\\", "~{FAULT}", "~FAULT"] {
            assert_eq!(label(name).rect(), label("FAULT").rect(), "{name}");
            assert_eq!(sheet_texts(&power(name))[0].rect, sheet_texts(&power("FAULT"))[0].rect, "{name}");
            assert_eq!(Port::fit_width(name), Port::fit_width("FAULT"), "{name}");
        }
    }
}

#[cfg(test)]
mod pin_label_tests {
    use super::*;

    #[test]
    fn overbar_markup() {
        assert_eq!(parse_overbar("~RESET"), ("RESET".into(), vec![(0.0, 1.0)]));
        assert_eq!(parse_overbar("PB5"), ("PB5".into(), vec![]));
        let (t, b) = parse_overbar("A~{WR}B");
        assert_eq!(t, "AWRB");
        assert_eq!(b, vec![(0.25, 0.75)]);
        assert_eq!(parse_overbar("~").0, "~");
        assert_eq!(parse_overbar("E\\N\\"), ("EN".into(), vec![(0.0, 1.0)]));
    }

    #[test]
    fn a_name_equal_to_a_hidden_number_is_still_printed() {
        let pin = Pin { number: "2".into(), name: "2".into(), at: Point::ZERO, length: 2_540_000, angle: 180.0, electrical: PinType::Passive, hidden: false, hide_number: true, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        let s = Symbol { pins: vec![pin.clone()], shapes: vec![Shape::Rect { a: Point::ZERO, b: Point { x: 7_620_000, y: 7_620_000 }, width: 0, filled: false }], ..Default::default() };
        let pl = crate::geom::Placement::default();
        assert_eq!(pin_label(&s, &pin, &pl).map(|l| l.text), Some("2".into()));
        assert!(pin_label(&s, &Pin { hide_number: false, ..pin }, &pl).is_none());
    }

    #[test]
    fn a_text_frame_lower_than_its_text_still_prints_one_line() {
        let f = TextFrame { a: Point::ZERO, b: Point { x: 10_000_000, y: 2_000_000 }, text: "NF".into(), size: 3_500_000, border: false, fill: false, note: false, author: String::new(), font: Default::default(), color: None, style: FrameStyle { align: FrameAlign::Centre, ..Default::default() } };
        let at: Vec<_> = f.line_places(3).collect();
        assert_eq!((at.len(), at[0].0.x, at[0].1), (1, 5_000_000, 0.5));
    }

    #[test]
    fn a_triangle_body_gets_pin_names_but_small_arrows_do_not() {
        let mil = |x: i64, y: i64| Point { x: x * 25_400, y: y * 25_400 };
        let line = |a, b| Shape::Line { a, b, width: 254_000 };
        let pin = Pin { number: "3".into(), name: "IN+".into(), at: mil(-200, 100), length: 200 * 25_400, angle: 180.0, electrical: PinType::Input, hidden: false, hide_number: false, hide_name: false, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None };
        let mut s = Symbol { pins: vec![pin.clone()], ..Default::default() };
        s.shapes = vec![line(mil(-200, 300), mil(-200, -300)), line(mil(-200, -300), mil(300, 0)), line(mil(300, 0), mil(-200, 300))];
        let l = pin_label(&s, &pin, &crate::geom::Placement::default()).expect("op-amp triangle of lines is a body");
        assert_eq!(l.text, "IN+");
        assert!(l.at.x > pin.at.x, "inside the body");
        // An open pair of lines is not a body, nor is a small filled arrow. The symbol editor
        // shows the name all the same.
        s.shapes.pop();
        assert_eq!(pin_name_label(&pin, &crate::geom::Placement::default()), Some(l));
        assert!(pin_label(&s, &pin, &crate::geom::Placement::default()).is_none());
        s.shapes = vec![Shape::Polygon { points: vec![mil(0, 0), mil(40, 20), mil(0, 40)], width: 0, filled: true }];
        assert!(!has_body(&s));
        s.shapes = vec![Shape::Polygon { points: vec![mil(-200, 300), mil(-200, -300), mil(300, 0)], width: 254_000, filled: false }];
        assert!(has_body(&s));

        // A pin whose name Altium keeps off the page gets no label.
        s.shapes = vec![line(mil(-200, 300), mil(-200, -300)), line(mil(-200, -300), mil(300, 0)), line(mil(300, 0), mil(-200, 300))];
        let quiet = Pin { hide_name: true, ..pin.clone() };
        assert!(pin_name_label(&quiet, &crate::geom::Placement::default()).is_none());
        assert!(pin_label(&s, &quiet, &crate::geom::Placement::default()).is_none());
    }
}
