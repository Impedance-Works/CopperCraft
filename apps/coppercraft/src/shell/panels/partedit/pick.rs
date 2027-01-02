//! What a click in the symbol and footprint editor selects, and how a selected object is outlined.

use super::*;
use coppercraft_model::geom::{Polygon, ring_contains};
use coppercraft_parts::{Part, tidy::pad_rect};

/// The object a click selects.
#[derive(Debug, PartialEq)]
pub(super) struct Hit {
    pub sel: PeSel,
    /// Only its interior is there, not its outline: a drag from here draws a selection box.
    pub inside: bool,
}

/// The nearest line of `parts` within `tol` of `q`, or with none, the smallest closed shape round it.
fn nearest(parts: impl Iterator<Item = (PeSel, f64, Option<f64>)>, tol: Coord) -> Option<Hit> {
    let rank = |d: f64, area: Option<f64>| if d <= tol as f64 { Some((false, d)) } else { area.map(|a| (true, a)) };
    let found = parts.filter_map(|(sel, d, area)| rank(d, area).map(|r| (sel, r)));
    found.min_by(|a, b| a.1.0.cmp(&b.1.0).then(a.1.1.total_cmp(&b.1.1))).map(|(sel, r)| Hit { sel, inside: r.0 })
}

/// How far `q` is from a line through `line`, and the area it closes when `q` is inside it.
fn reach(line: &[Point], closed: bool, q: Point) -> (f64, Option<f64>) {
    let last = closed.then(|| Some((*line.last()?, line[0]))).flatten();
    let d = line.windows(2).map(|w| (w[0], w[1])).chain(last).map(|(a, b)| view::seg_dist(q, a, b)).fold(f64::INFINITY, f64::min);
    (d, (closed && ring_contains(line, q)).then(|| Polygon::new(line.to_vec()).area()))
}

/// What a click at `q` selects, within `tol`: pins and pads, then text anywhere in its box, then
/// lines and outlines, then the closed shape round `q`.
pub(super) fn hit(part: &Part, symbol: bool, q: Point, tol: Coord, unit: u32) -> Option<Hit> {
    let on = |sel| Hit { sel, inside: false };
    if symbol {
        let sym = unit_symbol(part, unit);
        let far = |p: &sch::Pin| view::seg_dist(q, p.at, p.hot());
        if let Some((index, p)) = sym.pins.iter().enumerate().filter(|(_, p)| far(p) <= tol as f64).min_by(|a, b| far(a.1).total_cmp(&far(b.1))) {
            return Some(on(PeSel::Pin { part: part.id.clone(), unit, index, number: p.number.clone() }));
        }
        let on_text = |s: &sch::Shape| matches!(s, sch::Shape::Text(t) if ring_contains(&text_ring(t), q) || q.distance(t.at) <= tol as f64);
        if let Some(i) = sym.shapes.iter().rposition(on_text) {
            return Some(on(PeSel::Shape(i)));
        }
        return nearest(sym.shapes.iter().enumerate().filter(|(_, s)| !matches!(s, sch::Shape::Text(_))).map(|(i, s)| {
            let (line, closed) = shape_line(s);
            let (d, area) = reach(&line, closed, q);
            (PeSel::Shape(i), d, area)
        }), tol);
    }
    let items = &part.footprint.items;
    // The smallest pad under `q`, so a via in a thermal pad can be picked, and only then one near it.
    let pads = items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind { Some((i.id.0, pad_rect(p))) } else { None });
    if let Some((id, _)) = pads.filter(|(_, r)| r.inflate(tol).contains(q)).min_by_key(|(_, r)| (!r.contains(q), i128::from(r.width()) * i128::from(r.height()))) {
        return Some(on(PeSel::Pad(id)));
    }
    if let Some(i) = items.iter().rfind(|i| matches!(&i.kind, pcb::Kind::Text(t) if ring_contains(&view::text_ring(t), q) || q.distance(t.at) <= tol as f64)) {
        return Some(on(PeSel::Item(i.id.0)));
    }
    nearest(items.iter().filter_map(|i| {
        let (d, area) = match &i.kind {
            pcb::Kind::Track { a, b, width, .. } => (view::seg_dist(q, *a, *b) - *width as f64 / 2.0, None),
            pcb::Kind::Arc { arc, width, .. } => (reach(&arc.flatten(10_000), false, q).0 - *width as f64 / 2.0, None),
            pcb::Kind::Fill { a, b, angle, .. } => reach(&coppercraft_model::outline::fill_ring(*a, *b, *angle), true, q),
            pcb::Kind::Region { polygon, .. } => {
                let (d, area) = reach(&polygon.outline, true, q);
                (d, area.filter(|_| polygon.contains(q)))
            }
            _ => return None,
        };
        Some((PeSel::Item(i.id.0), d, area))
    }), tol)
}

/// The line a symbol shape is drawn along, and whether it closes.
fn shape_line(s: &sch::Shape) -> (Vec<Point>, bool) {
    match s {
        sch::Shape::Line { a, b, .. } => (vec![*a, *b], false),
        sch::Shape::Rect { a, b, .. } => (vec![*a, pt(b.x, a.y), *b, pt(a.x, b.y)], true),
        sch::Shape::RoundRect { a, b, radius, .. } => (sch::round_rect(*a, *b, *radius), true),
        sch::Shape::Arc { arc, .. } => (arc.flatten(MIL / 4), arc.is_circle()),
        sch::Shape::Polyline { points, .. } | sch::Shape::ArrowLine { points, .. } => (points.clone(), points.len() > 3 && points.first() == points.last()),
        sch::Shape::Polygon { points, .. } => (points.clone(), true),
        sch::Shape::Bezier { points, .. } => (sch::bezier(points), false),
        sch::Shape::Ellipse { centre, radius, .. } => {
            let at = |i: i32| (f64::from(i) * 5.0).to_radians().sin_cos();
            ((0..72).map(at).map(|(s, c)| *centre + pt((radius.x as f64 * c) as Coord, (radius.y as f64 * s) as Coord)).collect(), true)
        }
        sch::Shape::Text(t) => (text_ring(t).to_vec(), true),
    }
}

/// Outline `sel` of the part shown.
pub(super) fn mark(p: &egui::Painter, xf: &view::Xf, part: &Part, symbol: bool, unit: u32, sel: &PeSel, stroke: Stroke) {
    let line = |points: &[Point], closed: bool| {
        let points = points.iter().map(|q| xf.p(*q)).collect();
        p.add(if closed { egui::Shape::closed_line(points, stroke) } else { egui::Shape::line(points, stroke) });
    };
    if symbol {
        let sym = unit_symbol(part, unit);
        match sel {
            PeSel::Pin { part: owner, unit: u, index, number } if *owner == part.id && *u == unit => {
                if let Some(pin) = sym.pins.get(*index).filter(|pin| pin.number == *number) {
                    // As wide as the pin is drawn, or it would be lost on the black.
                    p.line_segment([xf.p(pin.at), xf.p(pin.hot())], Stroke::new(stroke.width.max(xf.len(254_000)) + 1.0, stroke.color));
                }
            }
            PeSel::Shape(i) => {
                if let Some((points, closed)) = sym.shapes.get(*i).map(shape_line) {
                    line(&points, closed);
                }
            }
            _ => {}
        }
        return;
    }
    for i in &part.footprint.items {
        match (sel, &i.kind) {
            (PeSel::Pad(id), pcb::Kind::Pad(q)) if i.id.0 == *id => {
                let r = pad_rect(q);
                p.rect_stroke(egui::Rect::from_two_pos(xf.p(r.min), xf.p(r.max)), 0.0, stroke, egui::StrokeKind::Outside);
            }
            (PeSel::Item(id), k) if i.id.0 == *id => match k {
                pcb::Kind::Track { a, b, .. } => line(&[*a, *b], false),
                pcb::Kind::Arc { arc, .. } => line(&arc.flatten(10_000), arc.is_circle()),
                pcb::Kind::Fill { a, b, angle, .. } => line(&coppercraft_model::outline::fill_ring(*a, *b, *angle), true),
                pcb::Kind::Region { polygon, .. } => line(&polygon.outline, true),
                pcb::Kind::Text(t) => line(&view::text_ring(t), true),
                _ => {}
            },
            _ => {}
        }
    }
}

thread_local! {
    /// The width and height of each text drawn, in units of its size.
    static EMS: std::cell::RefCell<std::collections::HashMap<String, (f32, f32)>> = Default::default();
}

/// The box a symbol's text is drawn in, turned with it: bottom left, then counter-clockwise.
/// A text not drawn yet is taken as half as wide as it is high for each letter.
fn text_ring(t: &sch::Text) -> [Point; 4] {
    use sch::Justify::*;
    let (w, h) = EMS.with(|c| c.borrow().get(&t.text).copied()).unwrap_or((t.text.chars().count() as f32 * 0.5, 1.2));
    let (w, h) = (w as f64 * t.size as f64, h as f64 * t.size as f64);
    let x = match t.justify {
        BottomLeft | MiddleLeft | TopLeft => 0.0,
        BottomCentre | MiddleCentre | TopCentre => -w / 2.0,
        BottomRight | MiddleRight | TopRight => -w,
    };
    let y = match t.justify {
        BottomLeft | BottomCentre | BottomRight => 0.0,
        MiddleLeft | MiddleCentre | MiddleRight => -h / 2.0,
        TopLeft | TopCentre | TopRight => -h,
    };
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(x, y)| t.at + pt(x as Coord, y as Coord).rotated(t.angle))
}

/// A symbol's own text, as the editor draws it.
pub(super) fn sym_text(p: &egui::Painter, xf: &view::Xf, t: &sch::Text, colour: Color32) {
    // Too small to read: a larger minimum would run into its neighbours when zoomed out.
    let size = xf.len(t.size);
    if size < 3.0 {
        return;
    }
    let galley = p.layout_no_wrap(t.text.clone(), FontId::proportional(size), colour);
    let em = galley.size() / size;
    EMS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 5_000 {
            c.clear();
        }
        c.insert(t.text.clone(), (em.x, em.y));
    });
    // Screen Y points down, so a counter-clockwise turn on the sheet is a negative angle here.
    p.add(egui::epaint::TextShape::new(xf.p(text_ring(t)[3]), galley, colour).with_angle(-(t.angle.to_radians() as f32)));
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: Coord = 5 * MIL;

    fn at(x: Coord, y: Coord) -> Point {
        pt(x * MIL, y * MIL)
    }

    /// A new symbol with `shapes`, the Select tool on and nothing selected.
    fn with(shapes: &[Value]) -> Shell {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.schematic_library");
        s.dispatch("part.tool.select");
        for shape in shapes {
            s.pe_run("part.shape.add", shape.clone()).unwrap();
        }
        s
    }

    fn click(s: &mut Shell, q: Point) -> Option<PeSel> {
        s.pe_click(q, true, TOL);
        s.pn.pe.sel.first().cloned()
    }

    #[test]
    fn a_click_inside_a_closed_shape_selects_it_filled_or_not() {
        for shape in [
            json!({"shape": "rect", "a": ["-300mil", "300mil"], "b": ["300mil", "-300mil"], "filled": true}),
            json!({"shape": "rect", "a": ["-300mil", "300mil"], "b": ["300mil", "-300mil"], "filled": false}),
            json!({"shape": "round_rect", "a": ["-300mil", "300mil"], "b": ["300mil", "-300mil"]}),
            json!({"shape": "ellipse", "centre": [0, 0], "radius": ["300mil", "200mil"]}),
            json!({"shape": "polygon", "points": [["-300mil", "-200mil"], ["300mil", "-200mil"], [0, "300mil"]]}),
            json!({"shape": "arc", "centre": [0, 0], "radius": "300mil", "start": 0, "end": 360}),
        ] {
            let mut s = with(std::slice::from_ref(&shape));
            assert_eq!(click(&mut s, at(0, 0)), Some(PeSel::Shape(0)), "{shape}");
            assert_eq!(click(&mut s, at(290, 290)).is_some(), shape["shape"].as_str().unwrap().ends_with("rect"), "{shape}: near the corner of its box");
            assert_eq!(click(&mut s, at(400, 0)), None);
        }
    }

    #[test]
    fn pins_then_text_then_lines_win_over_the_body_round_them() {
        let mut s = with(&[
            json!({"shape": "rect", "a": ["-500mil", "500mil"], "b": ["500mil", "-500mil"]}),
            json!({"shape": "rect", "a": ["-200mil", "200mil"], "b": ["200mil", "-200mil"]}),
            json!({"shape": "line", "a": ["-400mil", "300mil"], "b": ["400mil", "300mil"]}),
            json!({"shape": "text", "at": ["-400mil", "290mil"], "text": "SENSOR", "size": "100mil"}),
        ]);
        s.pe_run("part.pin.add", json!({"at": ["-400mil", "-300mil"], "side": "left"})).unwrap();
        assert_eq!(click(&mut s, at(400, -400)), Some(PeSel::Shape(0)), "the body");
        assert_eq!(click(&mut s, at(0, 0)), Some(PeSel::Shape(1)), "the smaller of two");
        assert_eq!(click(&mut s, at(300, 302)), Some(PeSel::Shape(2)), "the line");
        assert_eq!(click(&mut s, at(-200, 300)), Some(PeSel::Shape(3)), "the text, away from its anchor and on the line");
        assert!(matches!(click(&mut s, at(-300, -300)), Some(PeSel::Pin { index: 0, .. })), "the pin");
    }

    #[test]
    fn a_text_is_hit_where_it_is_drawn() {
        let mut s = with(&[json!({"shape": "text", "at": [0, 0], "text": "WWWWWWWW", "size": "100mil", "angle": 90})]);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            super::super::tests::canvas(&mut s, &ctx, vec![]);
        }
        let sch::Shape::Text(t) = &s.pe_active().unwrap().0.symbol.shapes[0] else { panic!() };
        let end = text_ring(t)[1];
        assert!(end.y > 500 * MIL, "eight wide letters are wider than the guess: {end:?}");
        assert_eq!(click(&mut s, end + at(-20, -20)), Some(PeSel::Shape(0)));
        assert_eq!(click(&mut s, at(100, 200)), None);
    }

    #[test]
    fn footprint_text_and_the_smaller_copper_shape_are_hit_inside() {
        let mut s = Shell::new(&egui::Context::default(), None);
        s.dispatch("app.new.library.pcb_library");
        s.dispatch("part.tool.select");
        let mm = 1_000_000;
        let mut add = |v: Value| s.pe_run("part.graphic.add", v).unwrap()["ids"][0].as_u64().map(PeSel::Item);
        let big = add(json!({"shape": "fill", "a": ["-5mm", "-5mm"], "b": ["5mm", "5mm"]}));
        let small = add(json!({"shape": "fill", "a": ["-1mm", "-1mm"], "b": ["1mm", "1mm"]}));
        let text = add(json!({"shape": "text", "at": ["-4mm", "3mm"], "text": "PIN ONE", "layer": "silk"}));
        assert_eq!(click(&mut s, pt(0, 0)), small);
        assert_eq!(click(&mut s, pt(4 * mm, -4 * mm)), big);
        assert_eq!(click(&mut s, pt(-2 * mm, 3 * mm + 400_000)), text);
    }
}
