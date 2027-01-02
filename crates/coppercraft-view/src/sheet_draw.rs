//! Drawing a schematic sheet: symbols, shapes, labels, text and pictures.

use super::*;

/// Give compiled junctions the colour of the connected wire at that point.
pub(super) fn junction_colours(sheet: &sch::Sheet, raw_junctions: &[Point], colors: &[Option<Color32>]) -> std::collections::HashMap<Point, Color32> {
    use coppercraft_model::geom::{Rect, RectGrid};
    let masked = sch::masked(sheet);
    let filtered;
    let automatic = if masked.is_empty() {
        raw_junctions
    } else {
        let mut compiled = sheet.clone();
        compiled.items.retain(|item| !masked.contains(&item.id));
        filtered = sch::junction_points(&compiled);
        &filtered
    };
    let explicit = sheet.items.iter().filter(|item| !masked.contains(&item.id)).filter_map(|item| {
        if let sch::Kind::Junction { at } = item.kind { Some(at) } else { None }
    });
    let mut segments = vec![];
    for (item, color) in sheet.items.iter().zip(colors) {
        if let (sch::Kind::Wire { points, .. }, Some(color)) = (&item.kind, *color) {
            segments.extend(points.windows(2).map(|pair| (pair[0], pair[1], color)));
        }
    }
    let grid = RectGrid::from_entries(10_160_000, segments.iter().enumerate()
        .map(|(index, &(a, b, _))| (index, Rect::new(a, b))).collect());
    automatic.iter().copied().chain(explicit).filter_map(|at| {
        let color = grid.candidates_at(at).map(|index| segments[index])
            .find_map(|(a, b, color)| (seg_dist(at, a, b) < 1.0).then_some(color))?;
        Some((at, color))
    }).collect()
}

pub(super) fn hsv(h: f32, s: f32, v: f32) -> Color32 {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

pub(super) fn laid_out(p: &egui::Painter, s: &str, px: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    GALLEYS.with(|g| {
        let mut g = g.borrow_mut();
        // A galley points into egui's glyph atlas, and egui rebuilds the atlas when it fills up
        // or the fonts change: a kept galley would then draw whatever glyphs took its old spots.
        // A fresh start now and then also bounds the memory; the next frames refill what is on screen.
        let (window, pass) = (p.ctx().viewport_id(), p.ctx().cumulative_pass_nr());
        let stale = PROBES.with_borrow_mut(|probes| {
            if probes.get(&window).is_some_and(|probe| probe.0 == pass) {
                return false;
            }
            let now = p.layout_no_wrap("Ag".into(), FontId::proportional(13.0), Color32::WHITE);
            let old = probes.insert(window, (pass, now.clone()));
            !old.is_some_and(|(_, old)| std::sync::Arc::ptr_eq(&old, &now))
        });
        if stale || g.len() > 50_000 {
            g.clear();
        }
        // Reuse the nearest raster size. Scale its geometry to the actual canvas zoom so
        // text grows with the schematic, even while both frames use the same atlas glyphs.
        let bucket = 2f32.powf((px.log2() * 8.0).round() / 8.0);
        let key = (s.to_string(), bucket.to_bits(), p.ctx().pixels_per_point().to_bits(), color);
        let cached = g.entry(key).or_insert_with(|| CachedGalley {
            raster: p.layout_no_wrap(s.to_string(), FontId::proportional(bucket), color),
            scaled: None,
        });
        if px == bucket {
            return cached.raster.clone();
        }
        if let Some((size, galley)) = &cached.scaled
            && *size == px
        {
            return galley.clone();
        }
        let mut shape = egui::epaint::TextShape::new(Pos2::ZERO, cached.raster.clone(), color);
        shape.transform(egui::emath::TSTransform::from_scaling(px / bucket));
        cached.scaled = Some((px, shape.galley.clone()));
        shape.galley
    })
}

pub(super) fn text(p: &egui::Painter, xf: &Xf, at: Point, s: &str, size: Coord, anchor: Align2, angle: f64, color: Color32) {
    let px = xf.len(size);
    if px < 3.0 || s.is_empty() {
        return;
    }
    let galley = laid_out(p, s, px, color);
    let pos = anchor.anchor_size(xf.p(at) - vec2(0.0, words::rise(anchor) * px), galley.size()).min;
    if angle.rem_euclid(360.0) == 0.0 {
        p.galley(pos, galley, color);
    } else {
        // The galley turns about its top left corner, so place that corner where the anchor
        // lands after the turn.
        let rot = -(angle as f32).to_radians();
        let corner = xf.p(at) + egui::emath::Rot2::from_angle(rot) * (pos - xf.p(at));
        let shape = egui::epaint::TextShape::new(corner, galley, color).with_angle(rot);
        p.add(shape);
    }
}

/// One letter of a TrueType face as triangles, made once: cutting an outline into triangles is the
/// slow part of drawing text, and a sheet's thousands of labels share a few dozen letters.
pub(super) fn letter(face: &coppercraft_gerber::ttf::Face, c: char, family: &str, bold: bool, italic: bool) -> std::rc::Rc<Tess> {
    use coppercraft_gerber::ttf;
    type Letters = std::collections::HashMap<(&'static str, bool, char), std::rc::Rc<Tess>>;
    thread_local! {
        static LETTERS: std::cell::RefCell<Letters> = Default::default();
    }
    LETTERS.with(|l| l.borrow_mut().entry((face.ps_name, face.synth_italic, c)).or_insert_with(|| std::rc::Rc::new(Tess::polygons(&ttf::letter(c, family, bold, italic)))).clone())
}

/// [`text`] in `font`: a TrueType family fills its glyph outlines, `Stroke` is the schematic's
/// default font. In both, text set by its bottom stands on the bottom of its line ([`sch::text_baseline`]).
/// Outlines are tessellated once per text and placement and kept.
#[allow(clippy::too_many_arguments)]
pub fn text_in(p: &egui::Painter, xf: &Xf, font: &coppercraft_model::pcb::TextFont, at: Point, s: &str, size: Coord, anchor: Align2, angle: f64, color: Color32) {
    let coppercraft_model::pcb::TextFont::TrueType { family, bold, italic } = font else {
        return text(p, xf, at, s, size, anchor, angle, color);
    };
    if xf.len(size) < 3.0 || s.is_empty() {
        return;
    }
    let frac = |a: egui::Align| match a {
        egui::Align::Min => 0.0,
        egui::Align::Center => 0.5,
        egui::Align::Max => 1.0,
    };
    let lift = if anchor.y() == egui::Align::Max { coppercraft_gerber::ttf::descent(font, size) } else { 0 };
    let at = at + pt(0, lift).rotated(angle);
    // egui's y alignment runs top down; ours is the fraction of the capitals above the baseline.
    let an: (f64, f64) = (frac(anchor.x()), 1.0 - frac(anchor.y()));
    type Key = (String, String, bool, bool, Coord, u64, u64, u64);
    type TextMesh = (Tess, coppercraft_model::geom::Rect);
    thread_local! {
        static TTF: std::cell::RefCell<std::collections::HashMap<Key, std::rc::Rc<TextMesh>>> = Default::default();
    }
    // Pin names, net labels and power names recur all over a sheet. Keep just the outline at
    // its origin, then translate it to each placement after checking its actual glyph bounds.
    let key: Key = (s.to_string(), family.clone(), *bold, *italic, size, angle.to_bits(), an.0.to_bits(), an.1.to_bits());
    let cached = TTF.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 20_000 {
            c.clear();
        }
        c.entry(key).or_insert_with(|| {
            let mut tess = Tess::default();
            let face = coppercraft_gerber::ttf::face(family, *bold, *italic);
            coppercraft_gerber::ttf::placed_letters(s, family, *bold, *italic, size, angle, an, |c, to| tess.add_moved(&letter(&face, c, family, *bold, *italic), to));
            let bounds = tess.pts.iter().copied().collect();
            std::rc::Rc::new((tess, bounds))
        }).clone()
    });
    let (tess, bounds) = cached.as_ref();
    if tess.tris.is_empty() {
        return;
    }
    let screen_bounds = egui::Rect::from_two_pos(xf.p(at + bounds.min), xf.p(at + bounds.max));
    if p.clip_rect().intersects(screen_bounds) {
        p.add(tess.mesh_at(xf, color, at));
    }
}

/// The net or pin name `l` in `font`, its overbar markup drawn as bars over the text.
pub(super) fn name_in(p: &egui::Painter, xf: &Xf, font: &coppercraft_model::pcb::TextFont, mut l: sch::LabelPlace, color: Color32) {
    let (text, bars) = sch::parse_overbar(&l.text);
    text_in(p, xf, font, l.at, &text, l.size, align(l.anchor), l.angle, color);
    let px = xf.len(l.size);
    if px < 3.0 || bars.is_empty() {
        return;
    }
    l.text = text;
    let lines = if font.is_stroke() {
        // The default font is egui's here, the bar 0.07 of the height below the top of the line.
        let h = l.size as f64;
        let size = |s: &str| laid_out(p, s, px, color).size() / px;
        let top = (1.0 - l.anchor.1) * f64::from(size(&l.text).y) - 0.15 + f64::from(words::rise(align(l.anchor)));
        look::overbars(&l, &bars, top * h, |s| f64::from(size(s).x) * h)
    } else {
        if l.anchor.1 < 0.25 {
            l.at = l.at + pt(0, coppercraft_gerber::ttf::descent(font, l.size)).rotated(l.angle);
        }
        coppercraft_gerber::ttf::overbars(font, &l, &bars)
    };
    for line in lines {
        p.line_segment(line.map(|q| xf.p(q)), xf.stroke(look::overbar_w(l.size), 1.0, color));
    }
}

/// Draw a port in `style`: its outline and its name.
pub fn port(p: &egui::Painter, xf: &Xf, port: &sch::Port, style: &sch::Style) {
    port_with(p, xf, port, style, None);
}

/// [`port`] with the end a wire meets (`true` at its `at` end, `false` at its far end).
pub fn port_with(p: &egui::Painter, xf: &Xf, port: &sch::Port, style: &sch::Style, wire_end: Option<bool>) {
    let outline: Vec<Pos2> = port.shape_with(wire_end).iter().map(|q| xf.p(*q)).collect();
    p.add(Shape::convex_polygon(outline, fill_rgb(style.fill.unwrap_or(PORT_FILL)), Stroke::new(1.0 + glow_px(), rgb(style.color.unwrap_or(PORT_LINE)))));
    let (at, angle, anchor) = port.text_place_with(wire_end, look::TEXT_GAP);
    name_in(p, xf, &port.font.face, sch::LabelPlace { text: port.name.clone(), at, anchor: (anchor, 0.5), size: port.font.height(), angle, flipped: false }, rgb(port.text_color.unwrap_or(PORT_TEXT)));
}

/// Draw a net label.
pub fn net_label(p: &egui::Painter, xf: &Xf, l: &sch::Label) {
    net_label_in(p, xf, l, rgb(NET_LABEL), None);
}

/// A net label in colour `ink` (its own Color, when it has one), with the line under a
/// name on a bare pin when it has one.
fn net_label_in(p: &egui::Painter, xf: &Xf, l: &sch::Label, ink: Color32, line: Option<[Point; 2]>) {
    let (angle, anchor) = l.readable();
    glow_text(p, xf, || words::net_label_mark(l));
    // The default font is egui's here: the line is as long as the name it draws, which the estimate
    // the other renderers use is not.
    let px = xf.len(l.height());
    let drawn = || (l.font.is_stroke() && px >= 3.0).then(|| l.underline_of((f64::from(laid_out(p, &sch::parse_overbar(&l.text).0, px, ink).size().x / px) * l.height() as f64) as i64)).flatten();
    if let Some([a, b]) = line.and_then(|line| drawn().or(Some(line))) {
        p.line_segment([xf.p(a), xf.p(b)], xf.stroke(look::LINE_W / 2, 1.0, ink));
    }
    name_in(p, xf, &l.font, sch::LabelPlace { text: l.text.clone(), at: l.box_bottom(), anchor, size: l.height(), angle, flipped: false }, ink);
}

/// The free text `t` of a sheet, reading `words`.
pub(super) fn free_text(p: &egui::Painter, xf: &Xf, t: &sch::Text, words: &str, ink: Color32) {
    glow_text(p, xf, || tailed_box(&t.font, &sch::LabelPlace { text: words.to_string(), ..t.place() }));
    let (h, set) = (look::text_height(t.size), sch::justify_anchor(t.justify));
    let (angle, turned) = sch::upright(t.angle, set);
    // A TrueType face turns itself to read upright. The default font turns here, inside its box.
    let (at, set, angle) = if t.font.is_stroke() {
        let on = sch::text_baseline(t.at, set, h, t.angle);
        (on + (on - sch::text_baseline(on, turned, h, angle)), turned, angle)
    } else {
        (t.at, set, t.angle)
    };
    text_in(p, xf, &t.font, at, words, h, align(set), angle, ink);
}

/// The connection points to mark on the canvas: those of net labels that are selected (`ids`) or
/// that the netlist of `sheet` (at `index`) says touch nothing.
pub fn label_marks(sheet: &sch::Sheet, index: usize, nets: Option<&coppercraft_connect::Netlist>, ids: &[u64]) -> Vec<Point> {
    let loose = |id| nets.is_some_and(|n| n.loose_labels.contains(&(index, id)));
    sheet.items.iter().filter_map(|i| match &i.kind {
        sch::Kind::NetLabel(l) if ids.contains(&i.id.0) || loose(i.id) => Some(l.at),
        _ => None,
    }).collect()
}

/// The small hollow box on a net label's connection point, the same size at every zoom. Canvas only.
pub fn label_mark(p: &egui::Painter, xf: &Xf, at: Point) {
    p.rect_stroke(egui::Rect::from_center_size(xf.p(at), egui::Vec2::splat(7.0)), 0.0, Stroke::new(1.0, Color32::from_gray(0x60)), egui::StrokeKind::Middle);
}

/// Draw a sheet from a cache built from it; items whose box is outside the painter's clip
/// rectangle are skipped.
pub fn sheet_cached(p: &egui::Painter, xf: &Xf, cache: &SheetCache, sheet: &sch::Sheet) {
    for r in &cache.changed {
        p.rect_filled(egui::Rect::from_two_pos(xf.p(r.min), xf.p(r.max)).expand(2.0), 2.0, VARIANT.gamma_multiply(0.35));
    }
    let view = sheet_items(p, xf, cache, sheet, None);
    for q in cache.junctions.iter().filter(|q| view.contains(**q)) {
        let colour = cache.junction_colours.get(q).copied().unwrap_or_else(|| rgb(WIRE));
        p.circle_filled(xf.p(*q), xf.len(look::JUNCTION_R).max(2.5), colour);
    }
}

fn sheet_item_visible(cache: &SheetCache, item: &sch::Item, idx: usize, view: &coppercraft_model::geom::Rect, highlight_ids: Option<&[u64]>) -> bool {
    highlight_ids.is_none_or(|ids| ids.contains(&item.id.0))
        && cache.boxes.get(idx).copied().flatten().is_none_or(|b| b.intersects(view))
        && sch_shown(&item.kind)
}

/// No ERC crosses draw first, under the net names, so they never hide a first letter.
fn no_erc_items(p: &egui::Painter, xf: &Xf, cache: &SheetCache, sheet: &sch::Sheet, view: &coppercraft_model::geom::Rect, highlight_ids: Option<&[u64]>) {
    for (idx, item) in sheet.items.iter().enumerate() {
        if !sheet_item_visible(cache, item, idx, view, highlight_ids) || !matches!(item.kind, sch::Kind::NoErc { .. }) {
            continue;
        }
        let item = cache.built.get(&idx).unwrap_or(item);
        if let sch::Kind::NoErc { at, violation } = &item.kind {
            no_erc(p, xf.p(*at), xf.len(NO_ERC_R), violation.is_some(), xf.len(look::LINE_W).max(1.0));
        }
    }
}

pub(super) fn sheet_items(
    p: &egui::Painter, xf: &Xf, cache: &SheetCache, sheet: &sch::Sheet, highlight_ids: Option<&[u64]>,
) -> coppercraft_model::geom::Rect {
    let w = xf.stroke(254_000, 1.0, rgb(WIRE));
    // The minimum screen stroke size and junction radius remain visible at low zoom.
    let margin = xf.len(look::JUNCTION_R.max(1_270_000)).max(4.0) + glow_px();
    let clip = p.clip_rect().expand(margin);
    let view: coppercraft_model::geom::Rect = [xf.world(clip.left_top()), xf.world(clip.right_bottom())].into_iter().collect();
    let colors = if highlight_ids.is_none() { cache.colors.as_ref() } else { None };
    let scopes: [&[coppercraft_model::Param]; 2] = [&sheet.params, &cache.scope];
    no_erc_items(p, xf, cache, sheet, &view, highlight_ids);
    for idx in harness_look::draw_order(&sheet.items) {
        let item = &sheet.items[idx];
        if !sheet_item_visible(cache, item, idx, &view, highlight_ids) || matches!(item.kind, sch::Kind::NoErc { .. }) {
            continue;
        }
        let item = cache.built.get(&idx).unwrap_or(item);
        match &item.kind {
            sch::Kind::Wire { points, style } => {
                let w = colors.as_ref().and_then(|c| c[idx]).map_or(w, |c| xf.stroke(254_000, 1.0, c));
                let w = if style.is_default() { w } else { xf.stroke(style.width_nm(254_000), 1.0, style.color.map_or(w.color, rgb)) };
                sheet_line(p, points.iter().map(|q| xf.p(*q)), false, w);
            }
            sch::Kind::Bus { points, style } => {
                sheet_line(p, points.iter().map(|q| xf.p(*q)), false, xf.stroke(style.width_nm(look::BUS_W), 2.0, style.color.map_or(rgb(WIRE), rgb)));
            }
            sch::Kind::BusEntry { a, b } => {
                sheet_line(p, [xf.p(*a), xf.p(*b)], false, w);
            }
            sch::Kind::Junction { at } => {
                let colour = if highlight_ids.is_none() { cache.junction_colours.get(at).copied() } else { None };
                p.circle_filled(xf.p(*at), xf.len(look::JUNCTION_R).max(2.5), colour.unwrap_or_else(|| rgb(WIRE)));
            }
            sch::Kind::NoErc { at, violation } => no_erc(p, xf.p(*at), xf.len(NO_ERC_R), violation.is_some(), xf.len(look::LINE_W).max(1.0)),
            sch::Kind::NetLabel(l) => net_label_in(p, xf, l, rgb(item.style.color.unwrap_or(NET_LABEL)), cache.bare_pin_lines.get(&item.id).copied()),
            sch::Kind::PowerPort(pp) => power_port_in(p, xf, pp, rgb(item.style.color.unwrap_or(POWER))),
            sch::Kind::Port(port) => self::port_with(p, xf, port, &item.style, cache.port_wires.get(&item.id).copied()),
            sch::Kind::SheetSymbol(s) => {
                let r = egui::Rect::from_two_pos(xf.p(s.at), xf.p(s.at + coppercraft_model::geom::pt(s.size.x, -s.size.y)));
                p.rect(r, 0.0, fill_rgb(SHEET_FILL), Stroke::new(1.0 + glow_px(), rgb(SHEET_LINE)), egui::StrokeKind::Middle);
                text_in(p, xf, &s.name_font.face, s.at + coppercraft_model::geom::pt(0, look::TEXT_GAP), &s.name, s.name_font.height(), Align2::LEFT_BOTTOM, 0.0, rgb(SHEET_TEXT));
                text_in(p, xf, &s.file_font.face, s.at - coppercraft_model::geom::pt(0, s.size.y + look::TEXT_GAP), &s.file, s.file_font.height(), Align2::LEFT_TOP, 0.0, rgb(SHEET_TEXT));
                for e in &s.entries {
                    sheet_entry(p, xf, s, e, false);
                }
            }
            sch::Kind::SignalHarness { points, name, width } => {
                let line = xf.stroke(width.map_or(look::HARNESS_W, sch::LineWidth::nm), 2.0, rgb(item.style.color.unwrap_or(HARNESS)));
                sheet_line(p, points.iter().map(|q| xf.p(*q)), false, line);
                if let Some(q) = points.first() {
                    text(p, xf, *q, name, look::TEXT_H, Align2::LEFT_BOTTOM, 0.0, rgb(HARNESS_TEXT));
                }
            }
            sch::Kind::HarnessConnector(c) => harness_connector(p, xf, c, cache.harness.get(&item.id), &sheet.system_font),
            sch::Kind::Text(t) => free_text(p, xf, t, &coppercraft_model::params::special(&t.text, &scopes), rgb(item.style.color.unwrap_or(DESIGNATOR))),
            sch::Kind::Shape(s) => sheet_shape(p, xf, s, &scopes),
            sch::Kind::Component(c) => component_with(p, xf, c, cache.labels.get(idx).cloned().flatten().unwrap_or_else(|| sch::component_labels(c)), &sheet.system_font, &scopes),
            sch::Kind::TextFrame(f) => text_frame(p, xf, f),
            sch::Kind::Image(m) => picture(p, xf, m),
            sch::Kind::ParameterSet(ps) => {
                parameter_set(p, xf, ps, &sheet.system_font, super::find::diff_pair_value(item, &cache.diff_pairs).as_deref());
            }
            sch::Kind::Blanket(bl) => {
                // Altium's look: a fine dashed outline in the blanket's own colour, a triangle at
                // the top left, and the directive as an "i" circle on a stem with its name beside it.
                let c = rgb(item.style.color.unwrap_or(0xE01010));
                let w = xf.len(look::BLANKET_W).max(1.0) + glow_px();
                let dash = xf.len(look::BLANKET_DASH).max(2.0 * w);
                let mut ring: Vec<_> = bl.points.iter().map(|q| xf.p(*q)).collect();
                ring.extend(ring.first().copied());
                p.extend(Shape::dashed_line(&ring, Stroke::new(w, c), dash, dash));
                let value = super::find::diff_pair_value(item, &cache.diff_pairs);
                if let Some(m) = super::find::blanket_flag(bl, value.as_deref()) {
                    p.add(Shape::closed_line(m.triangle.iter().map(|q| xf.p(*q)).collect(), Stroke::new(1.0, c.gamma_multiply(0.8))));
                    if bl.is_diff_pair() {
                        let s = xf.stroke(look::DIFF_PAIR_W, 1.0, c);
                        for line in &m.lines {
                            sheet_line(p, line.iter().map(|q| xf.p(*q)), false, s);
                        }
                        if let Some((at, angle)) = m.diff_pair
                            && let Some(text) = value.as_deref().filter(|_| xf.len(look::DIFF_PAIR_TEXT_H) >= 3.0)
                        {
                            text_in(p, xf, &look::diff_pair_font(), look::diff_pair_text_at(at, angle), text, look::DIFF_PAIR_TEXT_H, Align2::CENTER_CENTER, angle, c);
                        }
                    } else {
                        for line in &m.lines {
                            p.add(Shape::line(line.iter().map(|q| xf.p(*q)).collect(), Stroke::new(1.5 + glow_px(), c)));
                        }
                    }
                    if let Some((at, radius)) = m.circle {
                        p.circle_stroke(xf.p(at), xf.len(radius), Stroke::new(1.5 + glow_px(), c));
                        text(p, xf, at, "i", look::TEXT_H, Align2::CENTER_CENTER, 0.0, c);
                    }
                    if let Some((at, anchor)) = m.label {
                        text(p, xf, at, &bl.name, look::TEXT_H, align(anchor), 0.0, c);
                    }
                }
            }
            sch::Kind::CompileMask { a, b } => {
                let r = egui::Rect::from_two_pos(xf.p(*a), xf.p(*b));
                p.rect(r, 0.0, Color32::from_rgba_unmultiplied(0xB0, 0xB0, 0xB0, 60), Stroke::new(1.0 + glow_px(), rgb(0x808080)), egui::StrokeKind::Middle);
            }
        }
    }
    for item in &sheet.items {
        if let sch::Kind::HarnessConnector(c) = &item.kind && highlight_ids.is_none_or(|ids| ids.contains(&item.id.0)) {
            harness_marks(p, xf, cache, c, item.id);
        }
    }
    view
}

/// Whether a line of a sheet object is rounded at its ends and corners: it is wide enough on
/// screen to show it, and solid. Ink that can be seen through (a highlight, a paste preview) is
/// left flat, where rounding would show as darker dots.
fn rounds(p: &egui::Painter, s: Stroke) -> bool {
    s.width >= 3.0 && s.color.is_opaque() && p.opacity() >= 1.0
}

fn round_at(p: &egui::Painter, at: Pos2, s: Stroke) {
    p.circle_filled(at, s.width * 0.5, s.color);
}

/// Whether a line through `pts` this wide is all outside the view, mitres included.
fn unseen(p: &egui::Painter, pts: &[Pos2], s: Stroke) -> bool {
    !p.clip_rect().expand(2.0 * s.width).intersects(egui::Rect::from_points(pts))
}

/// A line of a sheet object (wire, symbol, power port or drawing), in screen points. egui ends a
/// line flat and mitres its corners, which leaves notches where lines meet and long spikes at
/// sharp corners; here both ends and every marked corner are round.
pub(super) fn sheet_line(p: &egui::Painter, pts: impl IntoIterator<Item = Pos2>, closed: bool, s: Stroke) {
    let pts: Vec<Pos2> = pts.into_iter().collect();
    if unseen(p, &pts, s) {
        return;
    }
    let round = rounds(p, s);
    // Most wires: one segment, with no corner to look for.
    if !closed && pts.len() == 2 {
        if round {
            round_at(p, pts[0], s);
            round_at(p, pts[1], s);
        }
        p.add(Shape::line(pts, s));
        return;
    }
    // The cosine of about 25 degrees: a gentler corner, as along an arc, mitres cleanly.
    let (runs, looped) = pieces(pts, closed, if round { 0.9 } else { SHARP });
    if looped {
        p.extend(runs.into_iter().map(|run| Shape::closed_line(run, s)));
        return;
    }
    if round && let Some(&end) = runs.last().and_then(|run| run.last()) {
        round_at(p, end, s);
    }
    for run in runs {
        if round {
            round_at(p, run[0], s);
        }
        p.add(Shape::line(run, s));
    }
}

/// A pin from the body at `a` to its connection point `b`, round at the connection point only:
/// the other end lies on the body's outline.
pub(super) fn pin_line(p: &egui::Painter, a: Pos2, b: Pos2, s: Stroke) {
    if unseen(p, &[a, b], s) {
        return;
    }
    p.line_segment([a, b], s);
    if rounds(p, s) {
        round_at(p, b, s);
    }
}

/// A drawing shape placed on a sheet: blue outline, pale fill only when `filled` (a symbol's
/// shapes use the body colours instead, see [`shape`]). `=Name` text shows that one of `params`.
fn sheet_shape(p: &egui::Painter, xf: &Xf, s: &sch::Shape, scopes: &[&[coppercraft_model::Param]]) {
    let line = |w: Coord| xf.stroke(w, 1.0, rgb(DRAWING));
    let open = |pts: &[Point], w: Coord| sheet_line(p, pts.iter().map(|q| xf.p(*q)), false, line(w));
    let ring = |pts: Vec<Point>, w: Coord, filled: bool| {
        if filled {
            fill_ring(p, xf, &pts, rgb(DRAWING_FILL));
        }
        sheet_line(p, pts.into_iter().map(|q| xf.p(q)), true, line(w));
    };
    match s {
        sch::Shape::Line { a, b, width } => open(&[*a, *b], *width),
        sch::Shape::Polyline { points, width } => open(points, *width),
        sch::Shape::ArrowLine { points, width, start_arrow, end_arrow, head_size } => {
            open(points, *width);
            for head in look::line_arrows(points, *width, *head_size, *start_arrow, *end_arrow) {
                fill_ring(p, xf, &head, rgb(DRAWING));
            }
        }
        sch::Shape::Bezier { points, width } => open(&sch::bezier(points), *width),
        sch::Shape::Arc { arc, width } => open(&arc.flatten(25_400), *width),
        sch::Shape::Polygon { points, width, filled } => ring(points.clone(), *width, *filled),
        sch::Shape::Rect { a, b, width, filled } => ring(vec![*a, coppercraft_model::geom::pt(b.x, a.y), *b, coppercraft_model::geom::pt(a.x, b.y)], *width, *filled),
        sch::Shape::RoundRect { a, b, radius, width, filled } => ring(sch::round_rect(*a, *b, *radius), *width, *filled),
        sch::Shape::Ellipse { centre, radius, width, filled } => ring((0..48).map(|i| {
            let t = f64::from(i) / 48.0 * std::f64::consts::TAU;
            *centre + coppercraft_model::geom::pt((radius.x as f64 * t.cos()) as Coord, (radius.y as f64 * t.sin()) as Coord)
        }).collect(), *width, *filled),
        sch::Shape::Text(t) => {
            let t = sch::Text { text: coppercraft_model::params::special(&t.text, scopes), ..t.clone() };
            shape(p, xf, &sch::Shape::Text(t), sch::Style::default(), &|q| q, 0.0, "");
        }
    }
}

/// Upload any of the project's pictures not yet on the GPU (call before drawing sheets).
pub fn load_pictures(ctx: &egui::Context, images: &coppercraft_render::Images) {
    PICTURES.with(|t| {
        let mut t = t.borrow_mut();
        for (hash, png) in images {
            t.entry(hash.clone()).or_insert_with(|| {
                let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_rgba8();
                let size = [img.width() as usize, img.height() as usize];
                Some(ctx.load_texture(format!("pic-{hash}"), egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()), egui::TextureOptions::LINEAR))
            });
        }
    });
}

/// A picture: its texture in the box (fitted when `keep_aspect`), else just the outline.
pub(super) fn picture(p: &egui::Painter, xf: &Xf, m: &sch::Image) {
    let r = egui::Rect::from_two_pos(xf.p(m.a), xf.p(m.b));
    let tex = PICTURES.with(|t| t.borrow().get(&m.hash).and_then(|x| x.as_ref().map(|h| (h.id(), h.size_vec2()))));
    match tex {
        Some((id, size)) => {
            let mut at = r;
            if m.keep_aspect && size.x > 0.0 && size.y > 0.0 {
                let k = (r.width() / size.x).min(r.height() / size.y);
                at = egui::Rect::from_center_size(r.center(), size * k);
            }
            p.image(id, at, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            p.rect_stroke(r, 0.0, Stroke::new(1.0, rgb(DRAWING)), egui::StrokeKind::Middle);
        }
    }
    if m.border && tex.is_some() {
        p.rect_stroke(r, 0.0, Stroke::new(1.0, rgb(DRAWING)), egui::StrokeKind::Middle);
    }
}

/// A text frame (word-wrapped text in a box) or a note (yellow paper, folded corner, author).
pub(super) fn text_frame(p: &egui::Painter, xf: &Xf, f: &sch::TextFrame) {
    let (lo, hi) = f.corners();
    let (ring, fold) = f.outline();
    let ring: Vec<Pos2> = ring.into_iter().map(|q| xf.p(q)).collect();
    let (paper, ink) = f.box_colours((DRAWING_FILL, DRAWING));
    let (paper, ink) = (rgb(paper), rgb(ink));
    if f.note || f.fill {
        p.add(Shape::convex_polygon(ring.clone(), paper, Stroke::NONE));
    }
    if f.note || f.border {
        p.add(Shape::closed_line(ring, f.style.border_width.map_or(Stroke::new(1.0, ink), |w| xf.stroke(w.nm(), 1.0, ink))));
    }
    if let Some(fold) = fold {
        p.add(Shape::line(fold.map(|q| xf.p(q)).to_vec(), Stroke::new(1.0, ink)));
    }
    let lines = coppercraft_gerber::ttf::frame_lines(f, hi.x - lo.x - 2 * f.margin().0);
    for (line, (at, ax)) in lines.iter().zip(f.line_places(lines.len())) {
        text_in(p, xf, &f.font, at, line, f.size, align((ax, 1.0)), 0.0, rgb(f.color.unwrap_or(DESIGNATOR)));
        if f.style.underline {
            let ink = rgb(f.color.unwrap_or(DESIGNATOR));
            p.line_segment(underline(p, xf, f, line, at, ax), xf.stroke(look::LINE_W, 1.0, ink));
        }
    }
    // Altium keeps a note's author off the sheet (it is in the note's properties), so it is not drawn here.
}

/// Where the underline of a text frame's `line` goes: along the bottom of the words as [`text_in`]
/// draws them, which in the default font is egui's layout and not the font of the picture.
pub(super) fn underline(p: &egui::Painter, xf: &Xf, f: &sch::TextFrame, line: &str, at: Point, ax: f64) -> [Pos2; 2] {
    if matches!(f.font, coppercraft_model::pcb::TextFont::TrueType { .. }) {
        return coppercraft_gerber::ttf::underline(f, line, at, ax).map(|q| xf.p(q));
    }
    let (px, anchor) = (xf.len(f.size).max(1.0), align((ax, 1.0)));
    let size = laid_out(p, line, px, Color32::PLACEHOLDER).size();
    let r = anchor.anchor_size(xf.p(at) - vec2(0.0, words::rise(anchor) * px), size);
    [r.left_bottom(), r.right_bottom()]
}

/// A parameter set: the "i" circle on a stem, its name and visible parameters (as printed).
fn parameter_set(p: &egui::Painter, xf: &Xf, ps: &sch::ParameterSet, font: &sch::Font, value: Option<&str>) {
    if ps.is_diff_pair() {
        let ink = rgb(DIRECTIVE);
        let s = xf.stroke(look::DIFF_PAIR_W, 1.0, ink);
        for l in look::diff_pair_with(ps.at, ps.angle, value) {
            sheet_line(p, l.iter().map(|q| xf.p(*q)), false, s);
        }
        if let Some(text) = value.filter(|_| xf.len(look::DIFF_PAIR_TEXT_H) >= 3.0) {
            text_in(p, xf, &look::diff_pair_font(), look::diff_pair_text_at(ps.at, ps.angle), text, look::DIFF_PAIR_TEXT_H, Align2::CENTER_CENTER, ps.angle, ink);
        }
    } else {
        let l = look::directive(ps.at, ps.angle);
        let s = Stroke::new(1.0 + glow_px(), rgb(DIRECTIVE));
        p.line_segment(l.stem.map(|q| xf.p(q)), s);
        p.circle_stroke(xf.p(l.circle.0), xf.len(l.circle.1), s);
        text_in(p, xf, &font.face, l.circle.0, "i", font.height(), Align2::CENTER_CENTER, 0.0, rgb(DIRECTIVE));
    }
    for l in look::parameter_set_lines(ps, value, font.height(), SHOW_PARAMETERS.load(std::sync::atomic::Ordering::Relaxed)) {
        text_in(p, xf, &font.face, l.at, &l.text, l.size, align(l.anchor), 0.0, rgb(DIRECTIVE));
    }
}

/// A harness connector: a curly brace from the harness to the signal names, with a tick at each
/// entry. The box it takes up shows only while it is lit (hovered or selected).
fn harness_connector(p: &egui::Painter, xf: &Xf, c: &sch::HarnessConnector, info: Option<&harness_view::Connector>, font: &sch::Font) {
    let drawing = harness_look::connector(c, font);
    let colour = rgb(info.and_then(|i| i.color).unwrap_or(HARNESS));
    sheet_line(p, drawing.brace.iter().map(|q| xf.p(*q)), false, xf.stroke(harness_look::BRACE_W, 1.5, colour));
    for tick in drawing.ticks {
        p.line_segment(tick.map(|q| xf.p(q)), xf.stroke(look::LINE_W, 1.0, rgb(WIRE)));
    }
    for name in drawing.names {
        name_in(p, xf, &font.face, name, rgb(HARNESS_SIGNAL));
    }
    name_in(p, xf, &font.face, drawing.title, rgb(HARNESS_TEXT));
    if glow_px() > 0.0 {
        let r = egui::Rect::from_two_pos(xf.p(c.at), xf.p(c.at + coppercraft_model::geom::pt(c.size.x, -c.size.y)));
        p.rect_stroke(r, 0.0, Stroke::new(1.0, rgb(HARNESS_SIGNAL)), egui::StrokeKind::Middle);
    }
}

/// The direction marks of the harness entries, over the wires they sit on.
fn harness_marks(p: &egui::Painter, xf: &Xf, cache: &SheetCache, c: &sch::HarnessConnector, id: Id) {
    use coppercraft_connect::harness::{entry_point, entry_side};
    let info = cache.harness.get(&id);
    for (k, e) in c.entries.iter().enumerate() {
        let flow = info.map(|i| i.flow(k)).unwrap_or_default();
        match harness_look::mark(entry_point(c, e), entry_side(c), flow) {
            Mark::Arrows(arrows) => {
                for a in arrows {
                    p.add(Shape::convex_polygon(a.map(|q| xf.p(q)).to_vec(), rgb(WIRE), Stroke::NONE));
                }
            }
            Mark::Ring(at, r) => {
                p.circle(xf.p(at), xf.len(r).max(2.0), Color32::WHITE, xf.stroke(harness_look::RING_W, 1.0, rgb(WIRE)));
            }
        }
    }
}

pub(super) fn anchor(j: sch::Justify) -> Align2 {
    use sch::Justify::*;
    match j {
        BottomLeft => Align2::LEFT_BOTTOM,
        BottomCentre => Align2::CENTER_BOTTOM,
        BottomRight => Align2::RIGHT_BOTTOM,
        MiddleLeft => Align2::LEFT_CENTER,
        MiddleCentre => Align2::CENTER_CENTER,
        MiddleRight => Align2::RIGHT_CENTER,
        TopLeft => Align2::LEFT_TOP,
        TopCentre => Align2::CENTER_TOP,
        TopRight => Align2::RIGHT_TOP,
    }
}

/// `rot` turns symbol text with its part (texts are stored in the symbol's frame).
pub(super) fn shape(p: &egui::Painter, xf: &Xf, s: &sch::Shape, style: sch::Style, f: &dyn Fn(Point) -> Point, rot: f64, designator: &str) {
    // Lines, arcs and polygons are blue; rectangles keep the dark red body colours.
    let line = |w: Coord| xf.stroke(w, 1.0, rgb(SYMBOL_LINE));
    let edge = |w: Coord| xf.stroke(w, 1.0, rgb(BODY_LINE));
    let body_rect = |pts: Vec<Point>, filled: bool, width: Coord| {
        let body = if filled { rgb(BODY_LINE) } else { fill_rgb(BODY_FILL) };
        p.add(Shape::convex_polygon(pts.into_iter().map(|q| xf.p(f(q))).collect(), body, edge(width)));
    };
    match s {
        sch::Shape::Line { a, b, width } => {
            sheet_line(p, [xf.p(f(*a)), xf.p(f(*b))], false, line(*width));
        }
        sch::Shape::Polyline { points, width } => {
            sheet_line(p, points.iter().map(|q| xf.p(f(*q))), false, line(*width));
        }
        sch::Shape::Bezier { points, width } => {
            sheet_line(p, sch::bezier(points).into_iter().map(|q| xf.p(f(q))), false, line(*width));
        }
        sch::Shape::ArrowLine { points, width, start_arrow, end_arrow, head_size } => {
            let pts: Vec<Point> = points.iter().map(|q| f(*q)).collect();
            sheet_line(p, pts.iter().map(|q| xf.p(*q)), false, line(*width));
            for head in look::line_arrows(&pts, *width, *head_size, *start_arrow, *end_arrow) {
                fill_ring(p, xf, &head, rgb(SYMBOL_LINE));
            }
        }
        sch::Shape::Polygon { points, width, filled } => {
            let ring: Vec<Point> = points.iter().map(|q| f(*q)).collect();
            if !style.hollow {
                fill_ring(p, xf, &ring, if *filled { rgb(SYMBOL_LINE) } else { fill_rgb(style.fill.unwrap_or(BODY_FILL)) });
            }
            sheet_line(p, ring.iter().map(|q| xf.p(*q)), true, line(*width));
        }
        sch::Shape::Rect { a, b, width, filled } => {
            body_rect(vec![*a, coppercraft_model::geom::pt(b.x, a.y), *b, coppercraft_model::geom::pt(a.x, b.y)], *filled, *width);
        }
        sch::Shape::RoundRect { a, b, radius, width, filled } => {
            body_rect(sch::round_rect(*a, *b, *radius), *filled, *width);
        }
        sch::Shape::Arc { arc, width } => {
            sheet_line(p, arc.flatten(25_400).into_iter().map(|q| xf.p(f(q))), false, line(*width));
        }
        sch::Shape::Ellipse { centre, radius, width, filled } => {
            let pts: Vec<Pos2> = (0..32).map(|i| {
                let t = i as f64 / 32.0 * std::f64::consts::TAU;
                xf.p(f(*centre + coppercraft_model::geom::pt((radius.x as f64 * t.cos()) as Coord, (radius.y as f64 * t.sin()) as Coord)))
            }).collect();
            p.add(Shape::convex_polygon(pts, if *filled { fill_rgb(BODY_FILL) } else { Color32::TRANSPARENT }, edge(*width)));
        }
        sch::Shape::Text(t) => {
            let s = t.text.replace(".Designator", designator);
            // Text that would read upside down turns half a turn and keeps its anchor corner, as in Altium.
            let a = (t.angle + rot).rem_euclid(360.0);
            let (a, al) = if a > 90.5 && a <= 270.5 { (a - 180.0, anchor(t.justify).flipped_x().flipped_y()) } else { (a, anchor(t.justify)) };
            text_in(p, xf, &t.font, f(t.at), &s, look::text_height(t.size), al, a, rgb(DESIGNATOR));
        }
    }
}

/// `pins` is the sheet's system font, which pin names and numbers are drawn in.
pub(super) fn component(p: &egui::Painter, xf: &Xf, c: &sch::Component, labels: (sch::LabelPlace, Option<sch::LabelPlace>), pins: &sch::Font) {
    component_with(p, xf, c, labels, pins, &[]);
}

fn component_with(p: &egui::Painter, xf: &Xf, c: &sch::Component, labels: (sch::LabelPlace, Option<sch::LabelPlace>), pins: &sch::Font, scopes: &[&[coppercraft_model::Param]]) {
    let f = |q: Point| c.placement.apply(q);
    for (i, s) in c.symbol.shapes.iter().enumerate() {
        // The designator and comment are placed by `sch::component_labels`, clear of the pins.
        if matches!(s, sch::Shape::Text(t) if t.text.contains(".Designator")) {
            continue;
        }
        let resolved = match s {
            sch::Shape::Text(t) => {
                let mut all = vec![&c.params[..]];
                all.extend_from_slice(scopes);
                sch::Shape::Text(sch::Text { text: coppercraft_model::params::special(&t.text, &all), ..t.clone() })
            }
            other => other.clone(),
        };
        shape(p, xf, &resolved, c.symbol.style(i), &f, c.placement.rotation, &c.designator);
    }
    if c.symbol.pins.is_empty() && c.symbol.shapes.is_empty() {
        shape(p, xf, &sch::empty_symbol_shape(), sch::Style::default(), &f, c.placement.rotation, &c.designator);
    }
    let hidden_too = SHOW_HIDDEN_PINS.load(std::sync::atomic::Ordering::Relaxed);
    for pin in c.symbol.pins.iter().filter(|pin| (!pin.hidden || hidden_too) && (pin.part == 0 || pin.part == c.part)) {
        let (a, b) = (f(pin.at), f(pin.hot()));
        pin_line(p, xf.p(a), xf.p(b), xf.stroke(look::LINE_W, 1.0, rgb(PIN)));
        if !pin.hide_number && SHOW_PIN_NUMBERS.load(std::sync::atomic::Ordering::Relaxed) {
            pin_number(p, xf, pin, a, b, pins);
        }
        if SHOW_PIN_NAMES.load(std::sync::atomic::Ordering::Relaxed) {
            pin_name(p, xf, sch::pin_label(&c.symbol, pin, &c.placement), pin, pins);
        }
    }
    let (d, v) = labels;
    use coppercraft_model::part_text::{self, COMMENT_TEXT, DESIGNATOR_TEXT};
    let face = |name| part_text::drawn_font(c, name, &pins.face);
    name_in(p, xf, &face(DESIGNATOR_TEXT), d, rgb(DESIGNATOR));
    if let Some(v) = v {
        name_in(p, xf, &face(COMMENT_TEXT), v, rgb(PARAMETER));
    }
    // Visible parameters, each its own text as in Altium.
    let params = if SHOW_PARAMETERS.load(std::sync::atomic::Ordering::Relaxed) { coppercraft_model::params::component_params(c) } else { vec![] };
    for (name, l) in params {
        let face = coppercraft_model::params::shown_font(c, &name, &pins.face);
        name_in(p, xf, &face, l, rgb(PARAMETER));
    }
    if SHOW_HIDDEN_FIELDS.load(std::sync::atomic::Ordering::Relaxed) {
        // The parameters the part does not already draw, in grey under it.
        let bx = Some(component_box(c)).filter(|r| !r.is_empty()).unwrap_or_else(|| coppercraft_model::geom::Rect::new(c.placement.at, c.placement.at));
        let size = look::TEXT_H;
        let mut y = bx.min.y - size * 2;
        for q in c.params.iter().filter(|q| !q.value.is_empty() && !["designator", "comment"].contains(&q.name.to_ascii_lowercase().as_str()) && !c.shown.iter().flatten().any(|t| t.name.eq_ignore_ascii_case(&q.name))) {
            text(p, xf, coppercraft_model::geom::pt(bx.min.x, y), &format!("{}={}", q.name, q.value), size, Align2::LEFT_CENTER, 0.0, rgb(0x808080));
            y -= size * 3 / 2;
        }
    }
}

pub fn power_port(p: &egui::Painter, xf: &Xf, pp: &sch::PowerPort) {
    power_port_in(p, xf, pp, rgb(POWER));
}

/// A power port in colour `ink` (its own Color, when it has one).
fn power_port_in(p: &egui::Painter, xf: &Xf, pp: &sch::PowerPort, ink: Color32) {
    let s = xf.stroke(look::LINE_W, 1.0, ink);
    let l = look::power_port(pp);
    for [a, b] in &l.lines {
        sheet_line(p, [xf.p(*a), xf.p(*b)], false, s);
    }
    if let Some((c, r)) = l.ring {
        p.circle_stroke(xf.p(c), xf.len(r), s);
    }
    if pp.show_net {
        let name = words::power_name(pp, &l);
        glow_text(p, xf, || tailed_box(&pp.font.face, &sch::LabelPlace { text: sch::parse_overbar(&pp.net).0, ..name.clone() }));
        name_in(p, xf, &pp.font.face, name, ink);
    }
}

/// The egui alignment of a model anchor ((0, 0) bottom left, y up).
pub(super) fn align(a: (f64, f64)) -> Align2 {
    let at = |f: f64, lo, hi| if f < 0.25 { lo } else if f > 0.75 { hi } else { egui::Align::Center };
    Align2([at(a.0, egui::Align::Min, egui::Align::Max), at(a.1, egui::Align::Max, egui::Align::Min)])
}
