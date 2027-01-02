//! Drawing a sheet: colours, extent, line styles and part text.

use super::*;
use coppercraft_connect::harness_view;
use coppercraft_model::harness_look::{self, Mark};
use std::collections::HashMap;

/// Schematic colours, shared by the app canvas and the sheet pictures so the two never drift.
/// They are Altium's defaults for a new object of each kind.
pub mod sch_palette {
    pub const WIRE: u32 = 0x000080;
    /// A signal harness and the brace that ends it, where the file gives no colour: Altium's pale blue.
    pub const HARNESS: u32 = 0xADBCE7;
    /// A harness's name and a connector's type.
    pub const HARNESS_TEXT: u32 = 0x000080;
    /// The signal names of a connector.
    pub const HARNESS_SIGNAL: u32 = 0x003A70;
    /// A symbol's rectangle: dark red on pale yellow.
    pub const BODY_FILL: u32 = 0xFFFFB0;
    pub const BODY_LINE: u32 = 0x800000;
    /// A symbol's lines, arcs, polylines and polygons.
    pub const SYMBOL_LINE: u32 = 0x0000FF;
    pub const DRAWING: u32 = 0x0000FF;
    pub const DRAWING_FILL: u32 = 0xE8F0FF;
    pub const DIRECTIVE: u32 = 0xC00000;
    pub const PIN: u32 = 0x000000;
    pub const NET_LABEL: u32 = 0x800000;
    pub const POWER: u32 = 0x800000;
    pub const PORT_FILL: u32 = 0xFFFF80;
    pub const PORT_LINE: u32 = 0x800000;
    pub const PORT_TEXT: u32 = 0x800000;
    pub const SHEET_FILL: u32 = 0x80FF80;
    pub const SHEET_LINE: u32 = 0x800000;
    /// A sheet symbol's designator and file name.
    pub const SHEET_TEXT: u32 = 0x000080;
    pub const ENTRY_FILL: u32 = 0xFFFF80;
    pub const ENTRY_LINE: u32 = 0x800000;
    /// Designators, comments and other visible parameters, and free text.
    pub const DESIGNATOR: u32 = 0x000080;
    pub const PARAMETER: u32 = 0x000080;

    #[cfg(test)]
    mod tests {
        use super::*;
        /// Altium stores colours as B<<16 | G<<8 | R.
        fn altium(c: u32) -> u32 { (c & 0xFF) << 16 | (c & 0xFF00) | c >> 16 }

        #[test]
        fn defaults_match_altium() {
            assert_eq!(altium(8_388_608), WIRE);
            assert_eq!(altium(128), NET_LABEL);
            assert_eq!(altium(128), POWER);
            assert_eq!(altium(8_454_143), PORT_FILL);
            assert_eq!(altium(8_454_016), SHEET_FILL);
            assert_eq!(altium(11_599_871), BODY_FILL);
            assert_eq!(altium(16_711_680), SYMBOL_LINE);
            assert_eq!(altium(8_388_608), DESIGNATOR);
        }
    }
}
pub(super) const BLANKET_LINE: u32 = 0x1F5FA8;
const MASK: u32 = 0xB0B0B0;
const MASK_LINE: u32 = 0x808080;
/// The paper colour of a sheet picture.
pub const SHEET_BG: u32 = coppercraft_model::frame::PAPER;
/// The thinnest schematic line drawn.
pub(super) const THIN: Coord = look::LINE_W;

/// The area a sheet's objects cover.
pub fn sheet_extent(sheet: &sch::Sheet) -> Rect {
    let mut r = Rect::EMPTY;
    let words = |text: &str, at: Point, size: Coord, angle: f64, justify: sch::Justify| {
        let (angle, anchor) = sch::upright(angle, sch::justify_anchor(justify));
        sch::label_rect(&sch::LabelPlace { text: text.into(), at, anchor, size: look::text_height(size), angle, flipped: false })
    };
    for item in &sheet.items {
        match &item.kind {
            sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => points.iter().for_each(|q| r.add(*q)),
            sch::Kind::Component(c) => {
                r = r.union(sch::component_extent(c));
                if let Some(b) = sch::empty_symbol_box(c) {
                    r = r.union(b);
                }
                for s in &c.symbol.shapes {
                    if let sch::Shape::Text(t) = s && !t.text.is_empty() && !t.text.contains(".Designator") {
                        r = r.union(words(&t.text, c.placement.apply(t.at), t.size, t.angle + c.placement.rotation, t.justify));
                    }
                }
            }
            sch::Kind::NetLabel(l) => r.add(l.at),
            sch::Kind::PowerPort(p) => {
                r.add(p.at);
                r.add(Point::polar(p.at, 5_842_000, p.angle));
            }
            sch::Kind::Junction { at } | sch::Kind::NoErc { at, .. } => r.add(*at),
            sch::Kind::Port(p) => p.shape().into_iter().for_each(|q| r.add(q)),
            sch::Kind::SheetSymbol(s) => {
                r.add(s.at);
                r.add(s.at + pt(s.size.x, -s.size.y));
            }
            sch::Kind::HarnessConnector(c) => {
                r.add(c.at);
                r.add(c.at + pt(c.size.x, -c.size.y));
            }
            sch::Kind::Text(t) => r.add(t.at),
            sch::Kind::BusEntry { a, b } => {
                r.add(*a);
                r.add(*b);
            }
            sch::Kind::Shape(s) => {
                r = r.union(s.bbox());
                if let sch::Shape::Text(t) = s && !t.text.is_empty() {
                    let shown = coppercraft_model::params::special(&t.text, &[&sheet.params]);
                    r = r.union(words(&shown, t.at, t.size, t.angle, t.justify));
                }
            }
            sch::Kind::TextFrame(f) => {
                let (lo, hi) = f.shown_box();
                r = r.union(Rect::new(lo, hi));
            }
            sch::Kind::Image(m) => r = r.union(Rect::new(m.a, m.b)),
            sch::Kind::ParameterSet(p) => r.add(p.at),
            sch::Kind::CompileMask { a, b } => r = r.union(Rect::new(*a, *b)),
            sch::Kind::Blanket(b) => r = r.union(b.bbox()),
        }
    }
    // Text reaches past the points above: a long note or a part's value must not be cut off.
    for t in sch::sheet_texts(sheet) {
        r.add(t.rect.min);
        r.add(t.rect.max);
    }
    r
}

/// The impedance value of every differential pair mark on sheet `i`, by item id.
pub fn sheet_diff_pair_values(project: &coppercraft_model::Project, i: usize) -> std::collections::HashMap<u64, String> {
    let Some(sheet) = project.sheets.get(i) else { return Default::default() };
    let any = sheet.items.iter().any(|item| match &item.kind {
        sch::Kind::ParameterSet(p) => p.is_diff_pair(),
        sch::Kind::Blanket(b) => b.is_diff_pair(),
        _ => false,
    });
    if !any {
        return Default::default();
    }
    let netlist = coppercraft_connect::netlist(project);
    coppercraft_connect::directives::diff_pair_values(project, &netlist, i)
}

/// Sheet `i` of `project` as a PNG, pictures and port cross references included.
pub fn sheet_png(project: &coppercraft_model::Project, i: usize, size: u32) -> Result<Vec<u8>, String> {
    let sheet = project.sheets.get(i).ok_or_else(|| format!("no sheet {i}"))?;
    let images: &Images = &project.images;
    let extent = sheet_extent(sheet);
    if extent.is_empty() {
        return Err(format!("sheet `{}` is empty: place parts first (sch.place.part)", sheet.name));
    }
    let extent = extent.inflate(5_080_000);
    let mut pm = png_view(extent, size, coppercraft_model::frame::paper_color(sheet)).ok_or("picture too large")?;
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let mut v = View::fit(&mut pm, extent, (MARGIN_PX, MARGIN_PX, w - 2.0 * MARGIN_PX, h - 2.0 * MARGIN_PX), true, false).with_images(images);
    let values = sheet_diff_pair_values(project, i);
    draw_sheet_with_params(&mut v, sheet, &values, &coppercraft_model::params::project_scope(project, sheet));
    draw_port_xrefs(&mut v, project, i);
    encode(&pm)
}

/// The port cross references of sheet `i`, if it shows them ([`coppercraft_connect::xref`]).
pub fn draw_port_xrefs(v: &mut View, project: &coppercraft_model::Project, i: usize) {
    let thin = v.len(THIN).max(v.px(1.0));
    for x in coppercraft_connect::xref::port_xrefs(project, i) {
        v.text(&x.text, x.at, look::TEXT_H, 0.0, false, sch::justify_anchor(x.justify), thin, PORT_TEXT);
    }
}

/// The PDF layer an object is drawn on (what Altium's Smart PDF lists as layers).
fn pdf_layer(k: &sch::Kind) -> &'static str {
    match k {
        sch::Kind::Component(_) => "Components",
        sch::Kind::Wire { .. } | sch::Kind::Junction { .. } | sch::Kind::BusEntry { .. } => "Wires",
        sch::Kind::Bus { .. } => "Buses",
        sch::Kind::SignalHarness { .. } | sch::Kind::HarnessConnector(_) => "Harnesses",
        sch::Kind::NetLabel(_) => "Net Labels",
        sch::Kind::PowerPort(_) => "Power Ports",
        sch::Kind::Port(_) => "Ports",
        sch::Kind::SheetSymbol(_) => "Sheet Symbols",
        sch::Kind::Shape(_) | sch::Kind::Text(_) | sch::Kind::TextFrame(_) | sch::Kind::Image(_) => "Text and Shapes",
        sch::Kind::NoErc { .. } | sch::Kind::ParameterSet(_) | sch::Kind::Blanket(_) | sch::Kind::CompileMask { .. } => "Directives",
    }
}

/// What `draw_sheet` draws first, under the wires and names.
fn in_first_pass(kind: &sch::Kind) -> bool {
    matches!(kind, sch::Kind::Component(_) | sch::Kind::Shape(_) | sch::Kind::TextFrame(_) | sch::Kind::Blanket(_) | sch::Kind::CompileMask { .. } | sch::Kind::NoErc { .. })
}

/// Everything on a sheet, in Altium's default schematic colours (the paper is the caller's).
pub fn draw_sheet(v: &mut View, sheet: &sch::Sheet) {
    let values: std::collections::HashMap<u64, String> = sheet.items.iter().filter_map(|i| Some((i.id.0, look::direct_impedance(i)?))).collect();
    draw_sheet_with(v, sheet, &values);
}

/// [`draw_sheet`] with the impedance values of differential pair marks, by item id.
pub fn draw_sheet_with(v: &mut View, sheet: &sch::Sheet, diff_pairs: &std::collections::HashMap<u64, String>) {
    draw_sheet_with_params(v, sheet, diff_pairs, &[]);
}

/// [`draw_sheet_with`] with the project's parameters, so `=Name` text shows them too.
pub fn draw_sheet_with_params(v: &mut View, sheet: &sch::Sheet, diff_pairs: &std::collections::HashMap<u64, String>, project_params: &[coppercraft_model::Param]) {
    let scopes: [&[coppercraft_model::Param]; 2] = [&sheet.params, project_params];
    v.box_bottom = true;
    let thin = v.len(THIN).max(v.px(1.0));
    let room = sch::LabelRoom::new(sheet);
    let bare_pin_lines = coppercraft_model::contact::bare_pin_lines(sheet);
    let port_wires = coppercraft_model::contact::port_wire_ends(sheet);
    for item in &sheet.items {
        if in_first_pass(&item.kind) {
            v.canvas.layer(Some(pdf_layer(&item.kind)));
        }
        v.tint = item_tint(item);
        match &item.kind {
            sch::Kind::Component(c) => component(v, c, room.labels(c), &sheet.system_font, &scopes),
            sch::Kind::Shape(s) => sheet_shape(v, s, &scopes),
            sch::Kind::TextFrame(f) => text_frame(v, f),
            sch::Kind::Image(m) => image(v, m, thin),
            sch::Kind::Blanket(bl) => blanket(v, bl, thin, &sheet.system_font, diff_pairs.get(&item.id.0).map(String::as_str)),
            sch::Kind::CompileMask { a, b } => {
                let r = [*a, pt(b.x, a.y), *b, pt(a.x, b.y)];
                v.fill(&[&r], MASK, 60);
                v.polyline(&r, thin, MASK_LINE, 255, true);
            }
            sch::Kind::NoErc { at, violation } => {
                let d = look::NO_ERC_R;
                v.polyline(&[*at - pt(d, d), *at + pt(d, d)], thin, 0xFF0000, 255, false);
                v.polyline(&[*at - pt(d, -d), *at + pt(d, -d)], thin, 0xFF0000, 255, false);
                if violation.is_some() {
                    let corners = [*at + pt(-d, -d), *at + pt(-d, d), *at + pt(d, d), *at + pt(d, -d)];
                    v.polyline(&corners, thin, 0xFF0000, 255, true);
                }
            }
            _ => {}
        }
    }
    let harnesses = harness_view::connectors(sheet);
    for i in harness_look::draw_order(&sheet.items) {
        let item = &sheet.items[i];
        if !in_first_pass(&item.kind) {
            v.canvas.layer(Some(pdf_layer(&item.kind)));
        }
        v.tint = item_tint(item);
        match &item.kind {
            sch::Kind::Wire { points, style } => v.polyline(points, if style.width.is_some() { v.len(style.width_nm(THIN)).max(v.px(1.0)) } else { thin }, style.color.unwrap_or(WIRE), 255, false),
            sch::Kind::Bus { points, style } => v.polyline(points, v.len(style.width_nm(look::BUS_W)).max(v.px(2.0)), style.color.unwrap_or(WIRE), 255, false),
            sch::Kind::SignalHarness { points, name, width } => {
                v.polyline(points, v.len(width.map_or(look::HARNESS_W, sch::LineWidth::nm)).max(v.px(2.0)), item.style.color.unwrap_or(HARNESS), 255, false);
                if let Some(q) = points.first() {
                    v.text(name, *q + pt(0, 254_000), look::TEXT_H, 0.0, false, (0.0, 0.0), thin, HARNESS_TEXT);
                }
            }
            sch::Kind::HarnessConnector(c) => {
                let drawing = harness_look::connector(c, &sheet.system_font);
                let color = harnesses.get(&item.id).and_then(|h| h.color).unwrap_or(HARNESS);
                v.polyline(&drawing.brace, v.len(harness_look::BRACE_W).max(v.px(1.5)), color, 255, false);
                for tick in &drawing.ticks {
                    v.polyline(tick, thin, WIRE, 255, false);
                }
                for name in drawing.names {
                    v.name_in(&sheet.system_font.face, name, thin, HARNESS_SIGNAL);
                }
                v.name_in(&sheet.system_font.face, drawing.title, thin, HARNESS_TEXT);
            }
            sch::Kind::BusEntry { a, b } => v.polyline(&[*a, *b], thin, WIRE, 255, false),
            sch::Kind::Junction { at } => v.disc(*at, look::JUNCTION_R, v.px(2.5), WIRE, 255),
            sch::Kind::NoErc { .. } => {}
            sch::Kind::NetLabel(l) => {
                if let Some([a, b]) = bare_pin_lines.get(&item.id) {
                    v.segments(&[(*a, *b)], v.len(THIN / 2).max(v.px(0.5)), NET_LABEL);
                }
                // Upright, just off the hot spot, where the canvas draws it and `Label::rect` hits it.
                let (angle, anchor) = l.readable();
                v.name_in(&l.font, sch::LabelPlace { text: l.text.clone(), at: l.box_bottom(), anchor, size: l.height(), angle, flipped: false }, thin, NET_LABEL);
            }
            sch::Kind::PowerPort(pp) => power_port(v, pp, thin),
            sch::Kind::Port(p) => {
                let wire_end = port_wires.get(&item.id).copied();
                let r = p.shape_with(wire_end);
                v.fill(&[&r], PORT_FILL, 255);
                v.polyline(&r, thin, PORT_LINE, 255, true);
                let (at, angle, anchor) = p.text_place_with(wire_end, look::TEXT_GAP);
                // The item's colour is the outline's.
                v.tint.color = None;
                v.name_in(&p.font.face, sch::LabelPlace { text: p.name.clone(), at, anchor: (anchor, 0.5), size: p.font.height(), angle, flipped: false }, thin, p.text_color.unwrap_or(PORT_TEXT));
            }
            sch::Kind::SheetSymbol(s) => {
                let r = [s.at, s.at + pt(s.size.x, 0), s.at + pt(s.size.x, -s.size.y), s.at - pt(0, s.size.y)];
                v.fill(&[&r], SHEET_FILL, 255);
                v.polyline(&r, thin, SHEET_LINE, 255, true);
                v.tint.color = None;
                v.text_in(&s.name_font.face, &s.name, s.at + pt(0, look::TEXT_GAP), s.name_font.height(), 0.0, (0.0, 0.0), thin, SHEET_TEXT);
                v.text_in(&s.file_font.face, &s.file, s.at - pt(0, s.size.y + look::TEXT_GAP), s.file_font.height(), 0.0, (0.0, 1.0), thin, SHEET_TEXT);
                for e in &s.entries {
                    let h = e.font.height();
                    let el = sch::entry_look(s, e, h);
                    v.fill(&[el.outline()], ENTRY_FILL, 255);
                    v.polyline(el.outline(), thin, ENTRY_LINE, 255, true);
                    v.name_in(&e.font.face, sch::LabelPlace { text: e.name.clone(), at: el.text_at, anchor: el.anchor, size: h, angle: el.angle, flipped: false }, thin, ENTRY_LINE);
                }
            }
            sch::Kind::Text(t) => v.text_in(&t.font, &coppercraft_model::params::special(&t.text, &scopes), t.at, look::text_height(t.size), t.angle, sch::justify_anchor(t.justify), thin, DESIGNATOR),
            sch::Kind::ParameterSet(p) => parameter_set(v, p, thin, &sheet.system_font, diff_pairs.get(&item.id.0).map(String::as_str)),
            sch::Kind::Component(_) | sch::Kind::Shape(_) | sch::Kind::TextFrame(_) | sch::Kind::CompileMask { .. } | sch::Kind::Blanket(_) | sch::Kind::Image(_) => {}
        }
    }
    v.tint = sch::Style::default();
    v.canvas.layer(Some("Wires"));
    for q in sch::junction_points(sheet) {
        v.disc(q, look::JUNCTION_R, v.px(2.5), WIRE, 255);
    }
    v.canvas.layer(None);
    v.box_bottom = false;
    harness_marks(v, sheet, &harnesses);
}

/// The direction marks of the harness entries, over the wires they sit on.
fn harness_marks(v: &mut View, sheet: &sch::Sheet, harnesses: &HashMap<coppercraft_model::Id, harness_view::Connector>) {
    for item in &sheet.items {
        let sch::Kind::HarnessConnector(c) = &item.kind else { continue };
        v.canvas.layer(Some(pdf_layer(&item.kind)));
        v.tint = item_tint(item);
        for (k, e) in c.entries.iter().enumerate() {
            let flow = harnesses.get(&item.id).map(|h| h.flow(k)).unwrap_or_default();
            match harness_look::mark(coppercraft_connect::harness::entry_point(c, e), coppercraft_connect::harness::entry_side(c), flow) {
                Mark::Arrows(arrows) => arrows.iter().for_each(|a| v.fill(&[a], WIRE, 255)),
                Mark::Ring(at, r) => {
                    let w = harness_look::RING_W;
                    v.disc(at, r + w / 2, v.px(2.5), WIRE, 255);
                    v.disc(at, r - w / 2, v.px(1.0), 0xFFFFFF, 255);
                }
            }
        }
    }
}

/// What an item is drawn with: its own colours and line style (a part's symbol and a blanket's
/// edge are drawn by their own code).
fn item_tint(item: &sch::Item) -> sch::Style {
    match item.kind {
        sch::Kind::Component(_) => sch::Style::default(),
        _ => item.style,
    }
}

/// On and off lengths (canvas units) of a line style, for a line `width` wide; None for solid.
pub(super) fn dash_pattern(d: sch::Dash, width: f32) -> Option<Vec<f32>> {
    let u = width.max(0.01);
    match d {
        sch::Dash::Solid => None,
        // Measured from Altium's own PDF: a dash is 3.6 line widths, the gap 2.4 (a 10 mil line is 36 mil on, 24 off).
        sch::Dash::Dashed => Some(vec![3.6 * u, 2.4 * u]),
        sch::Dash::Dotted => Some(vec![u, 2.4 * u]),
        sch::Dash::DashDot => Some(vec![3.6 * u, 2.4 * u, u, 2.4 * u]),
    }
}

/// The dashes of a path: alternate on and off lengths from `pattern`, starting on at its start.
pub(super) fn dash_path(p: &[Xy], close: bool, pattern: &[f32]) -> Vec<Vec<Xy>> {
    let mut pts = p.to_vec();
    if close && let Some(&first) = p.first() {
        pts.push(first);
    }
    let (mut out, mut cur): (Vec<Vec<Xy>>, Vec<Xy>) = (vec![], vec![]);
    let (mut k, mut left) = (0, pattern[0]);
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let mut t = 0.0;
        while len - t > 1e-6 {
            let step = left.min(len - t);
            let at = |s: f32| (a.0 + (b.0 - a.0) * s / len, a.1 + (b.1 - a.1) * s / len);
            if k % 2 == 0 {
                if cur.is_empty() {
                    cur.push(at(t));
                }
                cur.push(at(t + step));
            }
            t += step;
            left -= step;
            if left <= 1e-6 {
                if k % 2 == 0 && !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                k = (k + 1) % pattern.len();
                left = pattern[k];
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// One of a part's texts; one Altium keeps upside down turns about the anchor it was set by.
pub(super) fn label(v: &mut View, font: &coppercraft_model::pcb::TextFont, l: &sch::LabelPlace, width: f32, rgb: u32) {
    let (angle, anchor) = if l.flipped { (l.angle + 180.0, (1.0 - l.anchor.0, 1.0 - l.anchor.1)) } else { (l.angle, l.anchor) };
    v.as_is = l.flipped;
    v.name_in(font, sch::LabelPlace { text: l.text.clone(), at: l.at, anchor, size: l.size, angle, flipped: false }, width, rgb);
    v.as_is = false;
}

#[cfg(test)]
mod extent_tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::geom::pt;

    fn sheet_of(kind: sch::Kind) -> sch::Sheet {
        sch::Sheet { items: vec![sch::Item { id: Id(1), origin: None, style: Default::default(), kind }.into()], ..Default::default() }
    }

    fn pin(hidden: bool, at: Point, length: i64, angle: f64) -> sch::Pin {
        sch::Pin {
            number: "1".into(), name: String::new(), at, length, angle, electrical: sch::PinType::Passive, hidden,
            hide_number: true, hide_name: true, part: 0, number_size: 0, name_size: 0, name_font: None, number_font: None, hidden_net: None, no_connect: false, own_name: None,
        }
    }

    fn component(placement: coppercraft_model::geom::Placement, pins: Vec<sch::Pin>, shapes: Vec<sch::Shape>) -> sch::Kind {
        sch::Kind::Component(sch::Component {
            designator: "U1".into(), part: 1, part_count: 1, placement, symbol: sch::Symbol { pins, shapes, ..Default::default() },
            lib_ref: "U".into(), description: String::new(), params: vec![], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default(),
        })
    }

    fn text(at: Point, text: &str, size: i64) -> sch::Shape {
        sch::Shape::Text(sch::Text { at, text: text.into(), size, angle: 0.0, justify: sch::Justify::BottomLeft, font: Default::default() })
    }

    /// The far corner of a single-line text set by its bottom left, from the font's own metrics.
    fn text_corner(at: Point, text: &str, size: i64) -> Point {
        let h = look::text_height(size);
        let descent = (h as f64 * sch::EM * sch::DESCENT).round() as i64;
        pt(at.x + (sch::text_ems(text) * sch::EM * h as f64) as i64, at.y + descent + (sch::CAP * sch::EM * h as f64) as i64)
    }

    #[test]
    fn sheet_extent_holds_parts_and_leaves_out_hidden_pins() {
        let body = sch::Shape::Rect { a: pt(-20_000_000, -10_000_000), b: pt(20_000_000, 10_000_000), width: 254_000, filled: false };
        let shape = vec![body];
        for placement in [coppercraft_model::geom::Placement::default(), coppercraft_model::geom::Placement { at: pt(100_000_000, 50_000_000), rotation: 90.0, mirror: true }] {
            let pins = vec![pin(false, pt(20_000_000, 0), 5_000_000, 0.0), pin(true, pt(1_000_000_000, 0), 0, 0.0)];
            let e = sheet_extent(&sheet_of(component(placement, pins, shape.clone())));
            let f = |q: coppercraft_model::geom::Point| placement.apply(q);
            for q in [pt(-20_000_000, -10_000_000), pt(20_000_000, 10_000_000), pt(20_000_000, -10_000_000), pt(-20_000_000, 10_000_000), pt(25_000_000, 0)] {
                assert!(e.contains(f(q)), "{e:?} misses the symbol at {:?}", f(q));
            }
            assert!(!e.contains(f(pt(1_000_000_000, 0))), "{e:?} includes a hidden pin");
        }
    }

    #[test]
    fn sheet_extent_measures_free_notes_as_drawn() {
        let at = pt(0, 0);
        let e = sheet_extent(&sheet_of(sch::Kind::Shape(text(at, "A long note on the sheet", 1_800_000))));
        assert_eq!((e.min, e.max), (at, text_corner(at, "A long note on the sheet", 1_800_000)));
        let mut sheet = sheet_of(sch::Kind::Shape(text(at, "=Title", 1_800_000)));
        sheet.params.push(coppercraft_model::Param { name: "Title".into(), value: "Power supply".into() });
        let e = sheet_extent(&sheet);
        assert_eq!((e.min, e.max), (at, text_corner(at, "Power supply", 1_800_000)));
    }

    #[test]
    fn sheet_extent_measures_symbol_text_and_skips_the_designator_placeholder() {
        let at = pt(30_000_000, 20_000_000);
        let c = component(Default::default(), vec![], vec![text(at, "OUT", 1_800_000), text(pt(500_000_000, 0), ".Designator", 1_800_000)]);
        let e = sheet_extent(&sheet_of(c));
        let corner = text_corner(at, "OUT", 1_800_000);
        assert!(e.contains(at) && e.contains(corner) && e.contains(pt(corner.x, at.y)) && e.contains(pt(at.x, corner.y)), "{e:?} misses the symbol text at {corner:?}");
        assert!(!e.contains(pt(500_000_000, 0)), "{e:?} includes the designator placeholder");
    }
}
