//! Drawing the objects of a sheet: parts, shapes, frames, directives and power ports.

use super::*;

/// `pins` is the sheet's system font, which pin names and numbers are drawn in.
pub(super) fn component(v: &mut View, c: &sch::Component, labels: (sch::LabelPlace, Option<sch::LabelPlace>), pins: &sch::Font, scopes: &[&[coppercraft_model::Param]]) {
    let f = |q: Point| c.placement.apply(q);
    let thin = v.len(THIN).max(v.px(1.0));
    for (i, s) in c.symbol.shapes.iter().enumerate() {
        v.tint = c.symbol.style(i);
        match s {
            // The designator and comment are placed by `sch::component_labels`, clear of the pins.
            sch::Shape::Text(t) if t.text.contains(".Designator") => {}
            sch::Shape::Text(t) => {
                let mut all = vec![&c.params[..]];
                all.extend_from_slice(scopes);
                let text = coppercraft_model::params::special(&t.text, &all);
                v.text_in(&t.font, &text, f(t.at), look::text_height(t.size), t.angle + c.placement.rotation, sch::justify_anchor(t.justify), thin, DESIGNATOR);
            }
            _ => shape(v, s, &f),
        }
    }
    v.tint = sch::Style::default();
    if c.symbol.pins.is_empty() && c.symbol.shapes.is_empty() {
        shape(v, &sch::empty_symbol_shape(), &f);
    }
    for pin in c.symbol.pins.iter().filter(|p| !p.hidden && (p.part == 0 || p.part == c.part)) {
        let (a, b) = (f(pin.at), f(pin.hot()));
        v.polyline(&[a, b], thin, PIN, 255, false);
        let number_h = pin.number_height(pins);
        let n = look::pin_number(a, b, pin.number.chars().count(), number_h);
        if !pin.hide_number {
            v.text_in(pin.number_face(pins), &pin.number, n.at, number_h, n.angle, n.anchor, thin * 0.8, PIN);
        }
        if let Some(l) = sch::pin_label(&c.symbol, pin, &c.placement) {
            let h = pin.name_height(pins);
            v.name_in(pin.name_face(pins), sch::LabelPlace { text: pin.name.clone(), at: l.at, anchor: l.anchor, size: h, angle: l.angle, flipped: false }, thin * 0.8, PIN);
        }
    }
    let (d, val) = labels;
    // The designator, value and parameters are set in the sheet's system font, as Altium prints them.
    // A font chosen for one text wins over the sheet's.
    let face = |name| coppercraft_model::part_text::drawn_font(c, name, &pins.face);
    label(v, &face(coppercraft_model::part_text::DESIGNATOR_TEXT), &d, thin, DESIGNATOR);
    if let Some(val) = val {
        label(v, &face(coppercraft_model::part_text::COMMENT_TEXT), &val, thin, PARAMETER);
    }
    // Visible parameters, each its own text as in Altium.
    for (name, l) in coppercraft_model::params::component_params(c) {
        let face = coppercraft_model::params::shown_font(c, &name, &pins.face);
        label(v, &face, &l, thin, PARAMETER);
    }
}

/// A line through `pts` in `color`, with filled arrow heads at the ends asked for.
fn arrow_line(v: &mut View, pts: &[Point], width: Coord, size: u8, (start, end): (bool, bool), color: u32) {
    let w = v.len(width).max(v.px(1.0));
    v.polyline(pts, w, color, 255, false);
    let ink = v.tint.color.unwrap_or(color);
    for head in look::line_arrows(pts, width, size, start, end) {
        v.fill_plain(&[&head], ink, 255);
    }
}

fn shape(v: &mut View, s: &sch::Shape, f: &dyn Fn(Point) -> Point) {
    let w = |v: &View, width: Coord| v.len(width).max(v.px(1.0));
    match s {
        sch::Shape::Line { a, b, width } => {
            let w = w(v, *width);
            v.polyline(&[f(*a), f(*b)], w, SYMBOL_LINE, 255, false);
        }
        sch::Shape::Polyline { points, width } => {
            let pts: Vec<Point> = points.iter().map(|q| f(*q)).collect();
            let w = w(v, *width);
            v.polyline(&pts, w, SYMBOL_LINE, 255, false);
        }
        sch::Shape::ArrowLine { points, width, start_arrow, end_arrow, head_size } => {
            let pts: Vec<Point> = points.iter().map(|q| f(*q)).collect();
            arrow_line(v, &pts, *width, *head_size, (*start_arrow, *end_arrow), SYMBOL_LINE);
        }
        sch::Shape::Bezier { points, width } => {
            let pts: Vec<Point> = sch::bezier(points).into_iter().map(f).collect();
            let w = w(v, *width);
            v.polyline(&pts, w, SYMBOL_LINE, 255, false);
        }
        sch::Shape::Polygon { points, width, filled } => {
            let pts: Vec<Point> = points.iter().map(|q| f(*q)).collect();
            v.fill(&[&pts], if *filled { SYMBOL_LINE } else { BODY_FILL }, 255);
            let w = w(v, *width);
            v.polyline(&pts, w, SYMBOL_LINE, 255, true);
        }
        sch::Shape::Rect { a, b, width, filled } => {
            let pts = [*a, pt(b.x, a.y), *b, pt(a.x, b.y)].map(f);
            v.fill(&[&pts], if *filled { BODY_LINE } else { BODY_FILL }, 255);
            let w = w(v, *width);
            v.polyline(&pts, w, BODY_LINE, 255, true);
        }
        sch::Shape::RoundRect { a, b, radius, width, filled } => {
            let pts: Vec<Point> = sch::round_rect(*a, *b, *radius).into_iter().map(f).collect();
            v.fill(&[&pts], if *filled { BODY_LINE } else { BODY_FILL }, 255);
            let w = w(v, *width);
            v.polyline(&pts, w, BODY_LINE, 255, true);
        }
        sch::Shape::Arc { arc, width } => {
            let pts: Vec<Point> = arc.flatten(25_400).into_iter().map(f).collect();
            let w = w(v, *width);
            v.polyline(&pts, w, SYMBOL_LINE, 255, false);
        }
        sch::Shape::Ellipse { centre, radius, width, filled } => {
            let pts: Vec<Point> = ellipse(*centre, *radius).into_iter().map(f).collect();
            if *filled {
                v.fill(&[&pts], BODY_FILL, 255);
            }
            let w = w(v, *width);
            v.polyline(&pts, w, BODY_LINE, 255, true);
        }
        sch::Shape::Text(_) => {}
    }
}

/// A drawing shape on a sheet: outlines in blue, closed shapes filled pale when `filled`, or in
/// the item's fill colour when its style sets one (a symbol's shapes use the body colours instead).
pub(super) fn sheet_shape(v: &mut View, s: &sch::Shape, scopes: &[&[coppercraft_model::Param]]) {
    let w = |v: &View, width: Coord| v.len(width).max(v.px(1.0));
    let (ring, width, filled): (Vec<Point>, Coord, bool) = match s {
        sch::Shape::Rect { a, b, width, filled } => (vec![*a, pt(b.x, a.y), *b, pt(a.x, b.y)], *width, *filled),
        sch::Shape::RoundRect { a, b, radius, width, filled } => (sch::round_rect(*a, *b, *radius), *width, *filled),
        sch::Shape::Polygon { points, width, filled } => (points.clone(), *width, *filled),
        sch::Shape::Ellipse { centre, radius, width, filled } => (ellipse(*centre, *radius), *width, *filled),
        sch::Shape::Line { a, b, width } => return v.polyline(&[*a, *b], w(v, *width), DRAWING, 255, false),
        sch::Shape::Polyline { points, width } => return v.polyline(points, w(v, *width), DRAWING, 255, false),
        sch::Shape::ArrowLine { points, width, start_arrow, end_arrow, head_size } => return arrow_line(v, points, *width, *head_size, (*start_arrow, *end_arrow), DRAWING),
        sch::Shape::Bezier { points, width } => return v.polyline(&sch::bezier(points), w(v, *width), DRAWING, 255, false),
        sch::Shape::Arc { arc, width } => return v.polyline(&arc.flatten(25_400), w(v, *width), DRAWING, 255, false),
        sch::Shape::Text(t) => return v.text_in(&t.font, &coppercraft_model::params::special(&t.text, scopes), t.at, look::text_height(t.size), t.angle, sch::justify_anchor(t.justify), v.len(THIN).max(v.px(1.0)), DESIGNATOR),
    };
    if filled || v.tint.fill.is_some() {
        v.fill(&[&ring], DRAWING_FILL, 255);
    }
    let w = w(v, width);
    v.polyline(&ring, w, DRAWING, 255, true);
}

fn ellipse(centre: Point, radius: Point) -> Vec<Point> {
    (0..48).map(|i| {
        let t = f64::from(i) / 48.0 * std::f64::consts::TAU;
        centre + pt((radius.x as f64 * t.cos()) as Coord, (radius.y as f64 * t.sin()) as Coord)
    }).collect()
}

/// A text frame (word-wrapped text in a box) or a note (yellow, folded corner, author).
/// A picture: the stored PNG when the view has it, else just the outline so the place shows.
pub(super) fn image(v: &mut View, m: &sch::Image, thin: f32) {
    let (lo, hi) = (pt(m.a.x.min(m.b.x), m.a.y.min(m.b.y)), pt(m.a.x.max(m.b.x), m.a.y.max(m.b.y)));
    let drawn = match v.images.and_then(|i| i.get(&m.hash)) {
        Some(png) => {
            let (p, q) = (v.xy(lo), v.xy(hi));
            v.canvas.image(png, p, q, m.keep_aspect)
        }
        None => false,
    };
    if m.border || !drawn {
        v.polyline(&[lo, pt(hi.x, lo.y), hi, pt(lo.x, hi.y)], thin, DRAWING, 255, true);
    }
}

pub(super) fn text_frame(v: &mut View, f: &sch::TextFrame) {
    let thin = v.len(THIN).max(v.px(1.0));
    let (lo, hi) = f.corners();
    let (ring, fold) = f.outline();
    let (paper, ink) = f.box_colours((DRAWING_FILL, DRAWING));
    if f.note || f.fill {
        v.fill(&[&ring], paper, 255);
    }
    if f.note || f.border {
        let border = f.style.border_width.map_or(thin, |w| v.len(w.nm()).max(v.px(1.0)));
        v.polyline(&ring, border, ink, 255, true);
    }
    if let Some(fold) = fold {
        v.polyline(&fold, thin, ink, 255, false);
    }
    // The item's colour is the box's; the text has its own.
    v.tint.color = None;
    let lines = coppercraft_shapes::ttf::frame_lines(f, hi.x - lo.x - 2 * f.margin().0);
    for (line, (at, ax)) in lines.iter().zip(f.line_places(lines.len())) {
        v.text_in(&f.font, line, at, f.size, 0.0, (ax, 1.0), thin, f.color.unwrap_or(DESIGNATOR));
        if f.style.underline {
            v.polyline(&coppercraft_shapes::ttf::underline(f, line, at, ax), thin, f.color.unwrap_or(DESIGNATOR), 255, false);
        }
    }
    // Altium keeps the author of a note off the printed page, so only the note text is drawn.
}

/// A blanket: its dashed outline in the item's colour, the triangle at the top left and the
/// directive as an "i" circle on a stem with its name beside it, as Altium prints them.
pub(super) fn blanket(v: &mut View, bl: &sch::Blanket, thin: f32, font: &sch::Font, value: Option<&str>) {
    let tint = v.tint;
    let colour = tint.color.unwrap_or(BLANKET_LINE);
    let edge = v.len(look::BLANKET_W).max(v.px(1.0));
    let dash = v.len(look::BLANKET_DASH).max(2.0 * edge);
    let ring: Vec<Xy> = bl.points.iter().map(|q| v.xy(*q)).collect();
    let dashes = dash_path(&ring, true, &[dash, dash]);
    v.canvas.stroke(&dashes.iter().map(|d| &d[..]).collect::<Vec<_>>(), false, edge, colour, 255);
    let Some(l) = look::blanket(bl) else { return };
    v.tint = sch::Style { dash: sch::Dash::Solid, ..tint };
    v.polyline(&l.triangle, edge, colour, 204, true);
    if bl.name.is_empty() && bl.tag.is_none() {
        return;
    }
    let w = v.len(10 * 25_400).max(v.px(1.0));
    if bl.is_diff_pair() {
        let w = v.len(look::DIFF_PAIR_W).max(v.px(1.0));
        let angle = bl.tag.map_or(90.0, |t| t.1);
        for line in look::diff_pair_with(l.stem[0], angle, value) {
            v.polyline(&line, w, colour, 255, false);
        }
        if let Some(text) = value.filter(|_| v.len(look::DIFF_PAIR_TEXT_H) >= v.px(3.0)) {
            v.text_in(&look::diff_pair_font(), text, look::diff_pair_text_at(l.stem[0], angle), look::DIFF_PAIR_TEXT_H, angle, (0.5, 0.5), thin, colour);
        }
        return;
    }
    v.polyline(&l.stem, w, colour, 255, false);
    v.ring(l.circle.0, l.circle.1, w, colour);
    v.text_in(&font.face, "i", l.circle.0, font.height(), 0.0, (0.5, 0.5), thin, colour);
    if !bl.name.is_empty() {
        v.text_in(&font.face, &bl.name, l.label, font.height(), 0.0, l.anchor, thin, colour);
    }
    v.tint = tint;
}

/// A parameter set: the "i" circle on a stem, its name and its visible parameters, in the
/// sheet's system font; a differential pair directive is its symbol, with its parameters beside it
/// when it has no name.
pub(super) fn parameter_set(v: &mut View, p: &sch::ParameterSet, thin: f32, font: &sch::Font, value: Option<&str>) {
    let w = v.len(10 * 25_400).max(v.px(1.0));
    if p.is_diff_pair() {
        let w = v.len(look::DIFF_PAIR_W).max(v.px(1.0));
        for l in look::diff_pair_with(p.at, p.angle, value) {
            v.polyline(&l, w, DIRECTIVE, 255, false);
        }
        if let Some(text) = value.filter(|_| v.len(look::DIFF_PAIR_TEXT_H) >= v.px(3.0)) {
            v.text_in(&look::diff_pair_font(), text, look::diff_pair_text_at(p.at, p.angle), look::DIFF_PAIR_TEXT_H, p.angle, (0.5, 0.5), thin, DIRECTIVE);
        }
    } else {
        let l = look::directive(p.at, p.angle);
        v.polyline(&l.stem, w, DIRECTIVE, 255, false);
        v.ring(l.circle.0, l.circle.1, w, DIRECTIVE);
        v.text_in(&font.face, "i", l.circle.0, font.height(), 0.0, (0.5, 0.5), thin, DIRECTIVE);
    }
    for l in look::parameter_set_lines(p, value, font.height(), true) {
        v.text_in(&font.face, &l.text, l.at, l.size, 0.0, l.anchor, thin, DIRECTIVE);
    }
}

pub(super) fn power_port(v: &mut View, pp: &sch::PowerPort, thin: f32) {
    let l = look::power_port(pp);
    for [a, b] in &l.lines {
        v.polyline(&[*a, *b], thin, POWER, 255, false);
    }
    if let Some((c, r)) = l.ring {
        v.ring(c, r, thin, POWER);
    }
    if pp.show_net {
        // In the stroke font the look places the baseline itself, so the name is not lifted by its descent.
        let lifted = v.box_bottom;
        v.box_bottom &= !pp.font.face.is_stroke();
        v.name_in(&pp.font.face, sch::LabelPlace { text: pp.net.clone(), at: l.label, anchor: l.anchor, size: pp.font.height(), angle: 0.0, flipped: false }, thin, POWER);
        v.box_bottom = lifted;
    }
}
