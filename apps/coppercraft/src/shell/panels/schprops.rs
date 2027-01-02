//! The rows Properties shows of each kind of schematic object. Their names are those of
//! sch.set_property.

use super::len_text;
use super::netprops::value_label;
use crate::shell::props::{Ed, Field, Of};
use crate::view::rgb;
use coppercraft_engine::commands::NO_ERC_RULES;
use coppercraft_model::pcb::TextFont;
use coppercraft_model::sch;
use coppercraft_model::Project;
use coppercraft_render::sch_palette as palette;
use egui::Ui;
use serde_json::{Value, json};

/// Whole quarter turns, as buttons.
pub(super) const ROTATIONS: &[(&str, &str, &str)] = &[("0", "0", ""), ("90", "90", ""), ("180", "180", ""), ("270", "270", "")];
const PORT_STYLE: &[(&str, &str)] = &[("Automatic", "\"auto\""), ("None", "\"none\""), ("Left", "\"left\""), ("Right", "\"right\""), ("Left & Right", "\"left_right\"")];
const PORT_ALIGN: &[(&str, &str)] = &[("Left", "\"left\""), ("Center", "\"center\""), ("Right", "\"right\"")];
const PORT_IO: &[(&str, &str)] = &[("Unspecified", "\"unspecified\""), ("Output", "\"output\""), ("Input", "\"input\""), ("Bidirectional", "\"bidirectional\""), ("Off Sheet", "\"off_sheet\"")];
const POWER_STYLES: &[(&str, &str)] = &[
    ("Circle", "\"circle\""),
    ("Arrow", "\"arrow\""),
    ("Bar", "\"bar\""),
    ("Wave", "\"wave\""),
    ("Power Ground", "\"power_ground\""),
    ("Signal Ground", "\"signal_ground\""),
    ("Earth", "\"earth\""),
    ("GOST Arrow (approximate)", "\"gost_arrow\""),
    ("GOST Power Ground (approximate)", "\"gost_power_ground\""),
    ("GOST Earth (approximate)", "\"gost_earth\""),
    ("GOST Bar (approximate)", "\"gost_bar\""),
];
const PART_TYPES: &[(&str, &str)] = &[
    ("Standard", "\"Standard\""),
    ("Mechanical", "\"Mechanical\""),
    ("Graphical", "\"Graphical\""),
    ("Net Tie (in BOM)", "\"Net Tie (in BOM)\""),
    ("Net Tie", "\"Net Tie\""),
    ("Standard (No BOM)", "\"Standard (No BOM)\""),
    ("Jumper", "\"Jumper\""),
];
const LINE_WIDTHS: &[(&str, &str)] = &[("Smallest", "\"Smallest\""), ("Small", "\"Small\""), ("Medium", "\"Medium\""), ("Large", "\"Large\"")];
const FRAME_ALIGN: &[(&str, &str)] = &[("Left", "\"left\""), ("Centre", "\"centre\""), ("Right", "\"right\"")];
const SIDES: &[(&str, &str)] = &[("Left", "\"left\""), ("Right", "\"right\""), ("Top", "\"top\""), ("Bottom", "\"bottom\"")];
const JUSTIFY: &[(&str, &str)] = &[
    ("Bottom Left", "\"bottom_left\""),
    ("Bottom Centre", "\"bottom_centre\""),
    ("Bottom Right", "\"bottom_right\""),
    ("Middle Left", "\"middle_left\""),
    ("Middle Centre", "\"middle_centre\""),
    ("Middle Right", "\"middle_right\""),
    ("Top Left", "\"top_left\""),
    ("Top Centre", "\"top_centre\""),
    ("Top Right", "\"top_right\""),
];

/// A Justification list for a tool's options.
pub(in crate::shell) fn justify_pick(ui: &mut Ui, now: &mut sch::Justify) {
    let is = lit(json!(*now));
    let shown = JUSTIFY.iter().find(|o| o.1 == is).map_or("", |o| o.0);
    let choices = JUSTIFY.iter().filter_map(|(label, v)| Some((*label, *v == is, serde_json::from_str(v).ok()?)));
    if let Some(j) = crate::shell::props::choose(ui, ui.available_width(), shown, choices) {
        *now = j;
    }
}

/// The font of a text-like item, for the font picker.
fn font_of(k: &sch::Kind) -> Option<&TextFont> {
    match k {
        sch::Kind::NetLabel(l) => Some(&l.font),
        sch::Kind::PowerPort(p) => Some(&p.font.face),
        sch::Kind::Port(p) => Some(&p.font.face),
        sch::Kind::Text(t) => Some(&t.font),
        sch::Kind::TextFrame(f) => Some(&f.font),
        _ => None,
    }
}

fn angle(a: f64) -> String {
    let r = (a.rem_euclid(360.0) * 1000.0).round() / 1000.0;
    format!("{r}")
}

/// A JSON literal for a serde enum value (`"input"`).
fn lit(v: Value) -> String {
    v.to_string()
}

/// A colour as the panel shows it: #RRGGBB, or empty for the usual one.
fn hex(c: Option<u32>) -> String {
    c.map_or(String::new(), |c| format!("#{c:06X}"))
}

/// A color row's editor, with the color the sheet draws when the field is empty.
fn color(hex: u32) -> Ed {
    Ed::Color(rgb(hex))
}

/// Whether a part shows its text `name` on the sheet, and with its name.
pub(in crate::shell) fn shown(c: &sch::Component, name: &str) -> Option<bool> {
    match &c.shown {
        Some(l) => l.iter().find(|t| t.name.eq_ignore_ascii_case(name)).map(|t| t.show_name),
        None => (name == "Designator" || (name == "Comment" && coppercraft_model::params::comment(c).is_some_and(|v| !v.is_empty()))).then_some(false),
    }
}

/// The text that draws a part's value on the sheet: its Comment while that only repeats the value.
pub(in crate::shell) fn value_text(c: &sch::Component) -> &'static str {
    let repeats = match coppercraft_model::param(&c.params, "Comment") {
        Some(v) => coppercraft_model::params::reference_name(v).is_some_and(|n| n.eq_ignore_ascii_case("Value")),
        None => true,
    };
    if repeats && shown(c, "Value").is_none() { "Comment" } else { "Value" }
}

const EVERY_VIOLATION: &str = "Every violation here";

/// What a No ERC marker can be set to waive: everything, or one kind.
pub(in crate::shell) fn waived() -> Vec<(String, Value)> {
    std::iter::once(("", EVERY_VIOLATION)).chain(NO_ERC_RULES.iter().copied()).map(|(id, name)| (name.into(), json!(id))).collect()
}

/// Harness types the app offers: the project's own first, then the built-in ones it lacks.
pub(in crate::shell) fn harness_types(project: &Project) -> Vec<(String, Vec<String>)> {
    types_with(Some(project))
}

fn types_with(project: Option<&Project>) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = project.map(|p| p.harness_types.iter().map(|t| (t.name.clone(), t.signals.clone())).collect()).unwrap_or_default();
    for b in coppercraft_engine::commands::harness::standard::TYPES {
        if !out.iter().any(|(n, _)| n.eq_ignore_ascii_case(b.name)) {
            out.push((b.name.to_string(), b.signals()));
        }
    }
    out
}

/// The type row and the entry rows of a harness connector. `one` when it is the only one selected.
fn harness_fields(project: Option<&Project>, x: &sch::HarnessConnector, one: bool) -> Vec<Field> {
    let g = "General";
    let type_choices = types_with(project).into_iter().map(|(n, _)| n).collect();
    let mut out = vec![Field { section: g, label: "Harness Type".into(), prop: "type".into(), ed: Ed::Combo, now: x.type_name.clone(), choices: type_choices }];
    if one {
        let signals = types_with(project).into_iter().find(|(n, _)| n.eq_ignore_ascii_case(&x.type_name)).map_or_else(Vec::new, |(_, s)| s);
        let same = coppercraft_connect::spelling::same;
        for (i, e) in x.entries.iter().enumerate() {
            let mut choices: Vec<String> = signals.clone();
            if !choices.iter().any(|c| same(c, &e.name)) {
                choices.push(e.name.clone());
            }
            out.push(Field { section: g, label: format!("Entry {}", i + 1), prop: format!("entry:{i}"), ed: Ed::Combo, now: e.name.clone(), choices });
        }
    }
    out
}

/// The rows for one item, in Altium's order, with the project's harness types and signals to offer.
/// `one` when it is the only one selected.
pub(in crate::shell) fn fields_in(project: &Project, item: &sch::Item, mm: bool, one: bool) -> Vec<Field> {
    rows_of(Some(project), item, mm, one)
}

fn rows_of(project: Option<&Project>, item: &sch::Item, mm: bool, one: bool) -> Vec<Field> {
    let len = |v: i64| len_text(v, mm);
    let mut out = vec![];
    let mut f = |section: &'static str, label: &str, prop: &str, ed: Ed, now: String| out.push(Field { section, label: label.into(), prop: prop.into(), ed, now, choices: vec![] });
    let g = "General";
    let at = coppercraft_engine::commands::sch_anchor(item);
    let located = !matches!(item.kind, sch::Kind::Wire { .. } | sch::Kind::Bus { .. } | sch::Kind::Blanket(_));
    let mut turn: Option<(String, &str)> = None;
    let mut harness = vec![];
    match &item.kind {
        sch::Kind::Component(c) => {
            let eyed = |name| if one { Ed::Eyed(shown(c, name).is_some()) } else { Ed::Text };
            f(g, "Designator", "designator", eyed("Designator"), c.designator.clone());
            f(g, "Value", "value", eyed(value_text(c)), coppercraft_model::param(&c.params, "Value").unwrap_or_default().to_string());
            if let Some((generic, choice)) = coppercraft_parts::generics::of_part(&c.lib_ref) {
                let (package, pinout) = super::generic_props::shown(generic, choice);
                f(g, "Package", "package", Ed::From(Of::Package), package);
                if let Some(pinout) = pinout {
                    f(g, "Pinout", "pinout", Ed::From(Of::Pinout), pinout);
                }
            }
            f(g, "MPN", "mpn", Ed::Mpn, coppercraft_model::order::order_value(&c.params, "MPN").unwrap_or_default().to_string());
            f(g, "Description", "description", Ed::Text, c.description.clone());
            f(g, "Type", "type", Ed::Pick(PART_TYPES), lit(json!(c.attrs.kind.label())));
            f("Library", "Footprint", "footprint", if one { Ed::Opener } else { Ed::Text }, c.footprints.first().cloned().unwrap_or_default());
            f("Library", "Library Reference", "", Ed::Info, c.lib_ref.clone());
            f("Library", "Design Item ID", "design_item_id", Ed::Text, c.design_item_id().to_string());
            if one {
                f("Library", "Part", "verified", Ed::Trust, coppercraft_model::param(&c.params, "Verified").unwrap_or_default().to_string());
            }
            turn = Some((angle(c.placement.rotation), "rotation"));
        }
        sch::Kind::Wire { points, .. } | sch::Kind::Bus { points, .. } | sch::Kind::SignalHarness { points, .. } => {
            if let sch::Kind::SignalHarness { name, .. } = &item.kind {
                f(g, "Name", "name", Ed::Text, name.clone());
            }
            if let sch::Kind::Wire { style, .. } | sch::Kind::Bus { style, .. } = &item.kind {
                let default = if matches!(item.kind, sch::Kind::Bus { .. }) { sch::LineWidth::Large } else { sch::LineWidth::Small };
                f(g, "Width", "width", Ed::Pick(LINE_WIDTHS), lit(json!(style.width.unwrap_or(default).label())));
                f(g, "Color", "colour", color(palette::WIRE), hex(style.color));
            }
            let length: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
            f(g, "Vertices", "", Ed::Info, points.len().to_string());
            f(g, "Length", "", Ed::Info, len(length.round() as i64));
        }
        sch::Kind::NetLabel(l) => {
            f(g, "Net Name", "text", Ed::Text, l.text.clone());
            f(g, "Color", "colour", color(palette::NET_LABEL), hex(item.style.color));
            f(g, "Justification", "justify", Ed::Pick(JUSTIFY), lit(json!(l.justify)));
            turn = Some((angle(l.angle), "angle"));
        }
        sch::Kind::PowerPort(p) => {
            f(g, "Net", "net", Ed::Text, p.net.clone());
            f(g, "Style", "style", Ed::Pick(POWER_STYLES), lit(json!(p.style)));
            f(g, "Show Net Name", "show_net", Ed::Check, p.show_net.to_string());
            f(g, "Font Size", "font_size", Ed::Len, len(p.font.height()));
            f(g, "Color", "colour", color(palette::POWER), hex(item.style.color));
            turn = Some((angle(p.angle), "angle"));
        }
        sch::Kind::Port(p) => {
            f(g, "Name", "name", Ed::Text, p.name.clone());
            f(g, "I/O Type", "io", Ed::Pick(PORT_IO), lit(json!(p.io)));
            f(g, "Width", "width", Ed::Len, len(p.width));
            f(g, "Height", "height", Ed::Len, len(p.height));
            f(g, "Vertical", "vertical", Ed::Check, p.vertical.to_string());
            f(g, "Style", "style", Ed::Pick(PORT_STYLE), lit(json!(p.style)));
            f(g, "Alignment", "align", Ed::Pick(PORT_ALIGN), lit(json!(p.align)));
            f(g, "Font Size", "font_size", Ed::Len, len(p.font.height()));
            f(g, "Border Color", "border_colour", color(palette::PORT_LINE), hex(item.style.color));
            f(g, "Fill Color", "fill_colour", color(palette::PORT_FILL), hex(item.style.fill));
            f(g, "Text Color", "text_colour", color(palette::PORT_TEXT), hex(p.text_color));
        }
        sch::Kind::SheetSymbol(x) => {
            f(g, "Designator", "name", Ed::Text, x.name.clone());
            f(g, "File Name", "file", Ed::Text, x.file.clone());
            f(g, "Width", "width", Ed::Len, len(x.size.x));
            f(g, "Height", "height", Ed::Len, len(x.size.y));
            f(g, "Sheet Entries", "", Ed::Info, x.entries.len().to_string());
        }
        sch::Kind::HarnessConnector(x) => {
            f(g, "Side", "side", Ed::Pick(SIDES), lit(json!(x.side)));
            f(g, "Width", "width", Ed::Len, len(x.size.x));
            f(g, "Height", "height", Ed::Len, len(x.size.y));
            f(g, "Entries", "", Ed::Info, x.entries.len().to_string());
            harness = harness_fields(project, x, one);
        }
        sch::Kind::Text(t) => {
            f(g, "Text", "text", Ed::Text, t.text.clone());
            f(g, "Size", "size", Ed::Len, len(t.size));
            f(g, "Justification", "justify", Ed::Pick(JUSTIFY), lit(json!(t.justify)));
            turn = Some((angle(t.angle), "angle"));
        }
        sch::Kind::TextFrame(t) => {
            f(g, "Text", "text", Ed::Lines, t.text.clone());
            f(g, "Size", "size", Ed::Len, len(t.size));
            if t.note {
                f(g, "Author", "author", Ed::Text, t.author.clone());
            }
            f(g, "Alignment", "align", Ed::Pick(FRAME_ALIGN), lit(json!(t.style.align)));
            f(g, "Underline", "underline", Ed::Check, t.style.underline.to_string());
            f(g, "Word Wrap", "word_wrap", Ed::Check, (!t.style.no_wrap).to_string());
            f("Text Frame", "Show Border", "border", Ed::Check, t.border.to_string());
            f("Text Frame", "Border Width", "border_width", Ed::Pick(LINE_WIDTHS), lit(json!(t.style.border_width.unwrap_or(sch::LineWidth::Small).label())));
            f("Text Frame", "Clip To Area", "clip", Ed::Check, t.style.clip.to_string());
            let (fill, border) = t.box_colours((palette::DRAWING_FILL, palette::DRAWING));
            f("Text Frame", "Border Color", "border_color", color(border), hex(t.style.border_color));
            f("Text Frame", "Fill", "fill", Ed::Check, t.fill.to_string());
            f("Text Frame", "Fill Color", "fill_color", color(fill), hex(t.style.fill_color));
            f("Text Frame", "Note", "note", Ed::Check, t.note.to_string());
            if t.note {
                f("Text Frame", "Collapsed", "collapsed", Ed::Check, t.style.collapsed.to_string());
            }
            f("Corners", "X1", "x1", Ed::Len, len(t.a.x));
            f("Corners", "Y1", "y1", Ed::Len, len(t.a.y));
            f("Corners", "X2", "x2", Ed::Len, len(t.b.x));
            f("Corners", "Y2", "y2", Ed::Len, len(t.b.y));
        }
        sch::Kind::Image(m) => {
            f("Image", "Keep Aspect", "keep_aspect", Ed::Check, m.keep_aspect.to_string());
            f("Image", "Show Border", "border", Ed::Check, m.border.to_string());
        }
        sch::Kind::ParameterSet(p) => {
            f(g, "Name", "name", Ed::Text, p.name.clone());
            for q in &p.params {
                f("Parameters", value_label(&q.name), &q.name, Ed::Text, q.value.clone());
            }
            turn = Some((angle(p.angle), "angle"));
        }
        sch::Kind::Blanket(b) => {
            f(g, "Name", "name", Ed::Text, b.name.clone());
            for q in &b.params {
                f("Parameters", value_label(&q.name), &q.name, Ed::Text, q.value.clone());
            }
        }
        sch::Kind::Shape(sh) => {
            let (width, filled) = match sh {
                sch::Shape::Line { width, .. } | sch::Shape::Polyline { width, .. } | sch::Shape::ArrowLine { width, .. } | sch::Shape::Arc { width, .. } | sch::Shape::Bezier { width, .. } => (Some(*width), None),
                sch::Shape::Polygon { width, filled, .. } | sch::Shape::Rect { width, filled, .. } | sch::Shape::RoundRect { width, filled, .. } | sch::Shape::Ellipse { width, filled, .. } => (Some(*width), Some(*filled)),
                sch::Shape::Text(_) => (None, None),
            };
            if let Some(w) = width {
                f(g, "Line Width", "width", Ed::Len, len(w));
            }
            if let Some(v) = filled {
                f(g, "Filled", "filled", Ed::Check, v.to_string());
            }
        }
        sch::Kind::NoErc { violation, .. } => {
            let rule = violation.as_deref().map_or(EVERY_VIOLATION.to_string(), |kinds| {
                let label = |kind| NO_ERC_RULES.iter().find(|(id, _)| *id == kind).map_or(kind, |(_, label)| *label);
                kinds.split(',').map(|k| label(k.trim())).collect::<Vec<_>>().join(", ")
            });
            f(g, "Violation", "violation", Ed::From(Of::Waived), rule);
        }
        sch::Kind::CompileMask { a, b } => {
            let ed = if one { Ed::Len } else { Ed::Info };
            f(g, "Width", "width", ed, len((b.x - a.x).abs()));
            f(g, "Height", "height", ed, len((b.y - a.y).abs()));
        }
        sch::Kind::BusEntry { .. } | sch::Kind::Junction { .. } => {}
    }
    if located {
        f("Location", "X", "x", Ed::Len, len(at.x));
        f("Location", "Y", "y", Ed::Len, len(at.y));
    }
    if let Some((now, prop)) = turn {
        f("Location", "Rotation", prop, Ed::Seg(ROTATIONS), now);
    }
    if let sch::Kind::Component(c) = &item.kind {
        f("Location", "Mirrored", "mirror", Ed::Check, c.placement.mirror.to_string());
        f("Location", "Locked", "locked", Ed::Check, c.attrs.locked.to_string());
    }
    // The type comes first, the entries after the other General rows.
    if !harness.is_empty() {
        let entries = harness.split_off(1);
        let general = out.iter().take_while(|f| f.section == g).count();
        out.splice(general..general, entries);
        out.splice(0..0, harness);
    }
    if let Some(font) = font_of(&item.kind) {
        let row = Field { section: g, label: "Font".into(), prop: "font".into(), ed: Ed::Font("Default"), now: json!(font).to_string(), choices: vec![] };
        out.insert(out.iter().take_while(|f| f.section == g).count(), row);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::props::{MIXED, merged};
    use coppercraft_model::Id;
    use coppercraft_model::geom::{mil, pt};

    fn label(id: u64, x: f64, text: &str) -> sch::Item {
        sch::Item { id: Id(id), origin: None, style: Default::default(), kind: sch::Kind::NetLabel(sch::Label { at: pt(mil(x), mil(100.0)), text: text.into(), angle: 0.0, size: 0, justify: Default::default(), font: TextFont::Stroke }) }
    }

    fn fields(item: &sch::Item, mm: bool, one: bool) -> Vec<Field> {
        rows_of(None, item, mm, one)
    }

    fn shared(items: &[&sch::Item], mm: bool) -> Vec<Field> {
        merged(items.iter().map(|i| fields(i, mm, items.len() == 1)))
    }

    #[test]
    fn shared_fields_mark_what_differs() {
        let (a, b) = (label(1, 100.0, "SDA"), label(2, 200.0, "SDA"));
        let rows = shared(&[&a, &b], false);
        let get = |l: &str| rows.iter().find(|r| r.label == l).unwrap().now.clone();
        assert_eq!(get("Net Name"), "SDA");
        assert_eq!(get("X"), MIXED);
        assert_eq!(get("Y"), "100mil");
        assert_eq!(get("Rotation"), "0");
    }

    #[test]
    fn a_part_placed_at_2700mil_says_2700mil_and_new_rows_show_their_values() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2700mil", "1300mil"], "designator": "R1"})).unwrap();
        let port = s.run("sch.place.port", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "name": "A"})).unwrap()["id"].clone();
        s.run("sch.set_property", json!({"sheet": 0, "id": port, "name": "text_color", "value": "#112233"})).unwrap();
        let get = |i: &sch::Item, l: &str| shared(&[i], false).iter().find(|r| r.label == l).unwrap_or_else(|| panic!("no {l} row")).now.clone();
        let items = &s.project.sheets[0].items;
        assert_eq!((get(&items[0], "X"), get(&items[0], "Y")), ("2700mil".into(), "1300mil".into()));
        assert_eq!(get(&items[1], "Text Color"), "#112233");
        let mut l = label(1, 0.0, "SDA");
        if let sch::Kind::NetLabel(l) = &mut l.kind {
            l.justify = sch::Justify::TopRight;
        }
        assert_eq!(get(&l, "Justification"), "\"top_right\"");
    }

    #[test]
    fn a_no_erc_marker_can_be_set_to_any_violation_in_its_list() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        let id = s.run("sch.place.no_erc", json!({"sheet": 0, "at": ["1000mil", "1000mil"]})).unwrap()["id"].clone();
        for (name, value) in waived().into_iter().rev() {
            s.run("sch.set_property", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}], "props": {"violation": value}})).unwrap();
            let row = fields(&s.project.sheets[0].items[0], false, true).into_iter().find(|f| f.prop == "violation").unwrap();
            assert_eq!((row.ed, row.now), (Ed::From(Of::Waived), name));
        }
    }

    #[test]
    fn an_empty_color_field_shows_its_default_hint() {
        let l = label(1, 0.0, "SDA");
        let rows = fields(&l, false, true);
        let row = rows.iter().find(|r| r.prop == "colour").unwrap();
        assert_eq!((row.ed, row.now.as_str()), (color(palette::NET_LABEL), ""));
        let lists = crate::shell::props::Lists::default();
        let look = crate::shell::props::Look { group: 0, id: "test", lists: &lists, mm: false, note: None, notes: &[] };
        let mut cells: std::collections::HashMap<String, String> = Default::default();
        let mut sets = vec![];
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 200.0))), ..Default::default() };
        let mut frame = egui::Context::default().run_ui(input, |ui| look.lines(ui, &mut cells, &[row], &mut sets));
        frame.textures_delta.clear();
        fn texts(s: &egui::Shape, out: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let mut words = vec![];
        frame.shapes.iter().for_each(|s| texts(&s.shape, &mut words));
        assert!(words.iter().any(|w| w == "Default"), "{words:?}");
    }

    #[test]
    fn a_compile_mask_shows_its_position_and_size() {
        let item = sch::Item {
            id: Id(1),
            origin: None,
            style: Default::default(),
            kind: sch::Kind::CompileMask { a: pt(mil(100.0), mil(200.0)), b: pt(mil(300.0), mil(500.0)) },
        };
        let rows = fields(&item, false, true);
        let get = |p: &str| rows.iter().find(|f| f.prop == p).unwrap_or_else(|| panic!("no {p} row"));
        assert_eq!((get("x").now.as_str(), get("y").now.as_str()), ("100mil", "200mil"));
        assert_eq!((get("width").now.as_str(), get("height").now.as_str()), ("200mil", "300mil"));
        assert_eq!((get("width").ed, get("height").ed), (Ed::Len, Ed::Len));
    }

    #[test]
    fn a_blanket_labels_its_net_class() {
        let item = sch::Item {
            id: Id(1),
            origin: None,
            style: Default::default(),
            kind: sch::Kind::Blanket(sch::Blanket {
                params: vec![coppercraft_model::Param { name: "ClassName".into(), value: "Power".into() }],
                ..Default::default()
            }),
        };
        let rows = fields(&item, false, true);
        assert_eq!(rows.iter().find(|r| r.prop == "ClassName").unwrap().label, "Net Class");
    }

    #[test]
    fn a_harness_lists_its_type_first_and_its_entries_before_the_location() {
        let entries = vec![sch::HarnessEntry { name: "SDA".into(), offset: 0 }];
        let x = sch::HarnessConnector { at: pt(0, 0), size: pt(mil(600.0), mil(400.0)), type_name: "I2C".into(), side: sch::Side::Right, entries, exit: None };
        let item = sch::Item { id: Id(1), origin: None, style: Default::default(), kind: sch::Kind::HarnessConnector(x) };
        let rows = fields(&item, false, true);
        let at = |l: &str| rows.iter().position(|r| r.label == l).unwrap_or_else(|| panic!("no {l} row"));
        assert_eq!((at("Harness Type"), at("Entry 1")), (0, at("Entries") + 1));
        assert!(at("Entry 1") < at("X"));
        assert!(fields(&item, false, false).iter().all(|r| !r.prop.starts_with("entry:")));
    }

    fn properties_frame(ctx: &egui::Context, s: &mut crate::shell::Shell, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
        crate::shell::popout::fake::pass(ctx, events, |ui| {
            s.properties(ui);
        }).0
    }

    fn properties_shown(ctx: &egui::Context, s: &mut crate::shell::Shell) -> Vec<(String, egui::Rect)> {
        let mut out = vec![];
        for _ in 0..3 {
            out = properties_frame(ctx, s, vec![]);
        }
        out
    }

    fn click_properties(ctx: &egui::Context, s: &mut crate::shell::Shell, at: egui::Pos2) {
        for events in crate::shell::popout::fake::click(at) {
            let _ = properties_frame(ctx, s, events);
        }
    }

    fn press_properties(ctx: &egui::Context, s: &mut crate::shell::Shell, key: egui::Key, modifiers: egui::Modifiers) {
        let _ = properties_frame(ctx, s, vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
        let _ = properties_frame(ctx, s, vec![]);
    }

    #[test]
    fn picking_hdmi_gives_the_hdmi_entries_and_one_undo_takes_it_back() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = crate::shell::Shell::new(&ctx, None);
        s.active = s.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        let id = s.session.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI"})).unwrap()["id"].as_u64().unwrap();
        s.session.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
        let before = s.session.project.clone();
        let undo_before = s.session.undo.len();
        let words = properties_shown(&ctx, &mut s);
        let at = words.iter().find(|t| t.0 == "SPI").unwrap_or_else(|| panic!("no SPI in {:?}", words.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        click_properties(&ctx, &mut s, at);
        let words = properties_shown(&ctx, &mut s);
        let at = words.iter().find(|t| t.0 == "HDMI").unwrap_or_else(|| panic!("no HDMI in {:?}", words.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        click_properties(&ctx, &mut s, at);
        let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::HarnessConnector(c) = &item.kind else { panic!("not a harness connector") };
        assert_eq!(c.type_name, "HDMI");
        let hdmi: Vec<String> = coppercraft_engine::commands::harness::standard::find("HDMI").unwrap().signals();
        assert_eq!(c.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>(), hdmi);
        assert!(s.session.project.harness_types.iter().any(|t| t.name == "HDMI"), "picking HDMI adds the type");
        assert_eq!(s.session.undo.len(), undo_before + 1, "one undo step");
        s.session.run("edit.undo", json!({})).unwrap();
        assert_eq!(s.session.project, before, "one undo takes it back");
    }

    #[test]
    fn a_harness_entry_drop_down_offers_every_signal_of_the_type() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "S"})).unwrap();
        s.run("sch.harness.type", json!({"name": "SPI"})).unwrap();
        let id = s.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI", "entries": ["SCK", "MOSI"]})).unwrap()["id"].as_u64().unwrap();
        let item = s.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let rows = fields_in(&s.project, item, false, true);
        let entry = |i: usize| rows.iter().find(|r| r.prop == format!("entry:{i}")).unwrap();
        assert_eq!((entry(0).ed, entry(0).now.as_str()), (Ed::Combo, "SCK"));
        assert_eq!(entry(0).choices, ["SCK", "MOSI", "MISO", "~{CS}"]);
        assert_eq!(entry(1).choices, entry(0).choices);
        let types = rows.iter().find(|r| r.prop == "type").unwrap();
        assert_eq!(types.ed, Ed::Combo);
        assert_eq!(types.choices.first().map(String::as_str), Some("SPI"), "the project's type comes first");
        assert!(types.choices.iter().any(|c| c == "HDMI"), "built-in types follow");
    }

    #[test]
    fn choosing_a_signal_another_entry_has_swaps_the_two() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = crate::shell::Shell::new(&ctx, None);
        s.active = s.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        s.session.run("sch.harness.type", json!({"name": "SPI"})).unwrap();
        let id = s.session.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI", "entries": ["SCK", "MOSI", "MISO"]})).unwrap()["id"].as_u64().unwrap();
        s.session.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
        let undo_before = s.session.undo.len();
        let at = properties_shown(&ctx, &mut s).iter().find(|t| t.0 == "SCK").expect("SCK is shown").1.center();
        click_properties(&ctx, &mut s, at);
        press_properties(&ctx, &mut s, egui::Key::A, egui::Modifiers::COMMAND);
        let _ = properties_frame(&ctx, &mut s, vec![egui::Event::Text("miso".into())]);
        press_properties(&ctx, &mut s, egui::Key::Enter, egui::Modifiers::NONE);
        let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::HarnessConnector(c) = &item.kind else { panic!("not a harness connector") };
        assert_eq!(c.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["MISO", "MOSI", "SCK"]);
        assert_eq!(s.session.undo.len(), undo_before + 1, "one undo step");
    }

    #[test]
    fn a_harness_entry_name_outside_the_type_is_kept_and_shown_and_can_be_typed() {
        let ctx = crate::shell::popout::fake::context();
        let mut s = crate::shell::Shell::new(&ctx, None);
        s.active = s.docs.iter().position(|doc| doc.sheet().is_some()).unwrap();
        s.session.run("sch.harness.type", json!({"name": "SPI"})).unwrap();
        let id = s.session.run("sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "2000mil"], "type": "SPI", "entries": ["SCK", "IRQ"]})).unwrap()["id"].as_u64().unwrap();
        let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let rows = fields_in(&s.session.project, item, false, true);
        let row = rows.iter().find(|r| r.prop == "entry:1").unwrap();
        assert_eq!(row.now, "IRQ", "a name outside the type stays shown as it is");
        assert!(row.choices.iter().any(|c| c == "IRQ"), "the current name is one of its choices");
        s.session.run("edit.select", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
        let words = properties_shown(&ctx, &mut s);
        let at = words.iter().find(|t| t.0 == "IRQ").unwrap_or_else(|| panic!("no IRQ in {:?}", words.iter().map(|t| &t.0).collect::<Vec<_>>())).1.center();
        click_properties(&ctx, &mut s, at);
        press_properties(&ctx, &mut s, egui::Key::A, egui::Modifiers::COMMAND);
        let _ = properties_frame(&ctx, &mut s, vec![egui::Event::Text("CUSTOM".into())]);
        press_properties(&ctx, &mut s, egui::Key::Enter, egui::Modifiers::NONE);
        let item = s.session.project.sheets[0].items.iter().find(|i| i.id.0 == id).unwrap();
        let sch::Kind::HarnessConnector(c) = &item.kind else { panic!("not a harness connector") };
        assert_eq!(c.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["SCK", "CUSTOM"], "typing another name renames the entry");
    }
}
