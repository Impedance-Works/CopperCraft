//! Text on the exported schematic is where our own sheet has it, and clear of the wires.

mod common;
use common::*;
use coppercraft_kicad::sexpr::{self, Node};
use coppercraft_model::geom::{Placement, Rect, mm, pt};
use coppercraft_model::sch::{self, Kind, Sheet, component_labels_in, label_rect};
use coppercraft_model::{Id, Project};
use std::path::Path;

const HEIGHT: f64 = 210.0;

fn one_sheet(items: Vec<sch::Item>) -> Project {
    let mut p = Project::new("demo");
    let items = items.into_iter().map(Into::into).collect();
    p.sheets = vec![Sheet { id: Id(1), name: "A".into(), size: pt(mm(297.0), mm(HEIGHT)), items, ..Default::default() }.into()];
    p
}

fn write(p: &Project, tag: &str) -> (TempDir, Node) {
    let dir = temp_dir(tag);
    let files = coppercraft_kicad::write_project(p, &dir, "demo").unwrap();
    let text = std::fs::read_to_string(&files.root_sheet).unwrap();
    (dir, sexpr::parse(&text).unwrap())
}

/// The box of the text `name` in KiCad's drawing of the sheet, in our coordinates.
fn drawn(svg: &str, name: &str) -> Option<Rect> {
    let from = svg.split_once(&format!("<desc>{name}</desc>"))?.1;
    let group = &from[..from.find("</g>")?];
    let mut r = Rect::EMPTY;
    for path in group.split(" d=\"").skip(1) {
        let numbers: Vec<f64> = path[..path.find('"')?].split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).filter_map(|n| n.parse().ok()).collect();
        numbers.chunks_exact(2).for_each(|p| r.add(pt(mm(p[0]), mm(HEIGHT - p[1]))));
    }
    (!r.is_empty()).then_some(r)
}

fn svg(cli: &Path, dir: &Path) -> String {
    let o = run(cli, &["sch", "export", "svg", "-e", "-o", dir.to_str().unwrap(), dir.join("demo.kicad_sch").to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    std::fs::read_to_string(dir.join("demo.svg")).unwrap()
}

/// Whether a property is hidden: KiCad 10 writes `(hide yes)` on it, older files in its effects.
fn hidden_property(p: &Node) -> bool {
    p.find("hide").is_some() || p.find("effects").is_some_and(|e| e.find("hide").is_some())
}

/// Parts at every rotation, mirrored or not, a small one and a chip-like one with text at its corner.
fn turned() -> Project {
    let mut items = vec![];
    for k in 0..16u64 {
        let at = pt(mm(30.0 + 30.0 * (k % 8) as f64), mm(150.0 - 50.0 * (k / 8) as f64));
        let mut c = resistor(&format!("R{}", 10 + k), &format!("V{}", 10 + k), at, &format!("u{k}"));
        c.placement = Placement { at, rotation: 90.0 * (k % 4) as f64, mirror: k % 8 >= 4 };
        if k >= 8 {
            // Text set by hand in the symbol's own frame, by its corners.
            let text = |name: &str, x: f64, y: f64, angle: f64, justify| coppercraft_model::params::ParamText { name: name.into(), at: pt(mm(x), mm(y)), angle, justify, size: 0, show_name: false, font: None };
            c.shown = Some(vec![text("Designator", -2.0, 3.0, 0.0, sch::Justify::BottomLeft), text("Comment", 4.0, -3.0, 90.0, sch::Justify::TopRight)]);
        }
        items.push(item(k + 1, Kind::Component(c)));
    }
    one_sheet(items)
}

#[test]
fn kicad_shows_part_text_where_our_sheet_does_at_every_turn() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("kicad_shows_part_text_where_our_sheet_does_at_every_turn", "kicad-cli");
        return;
    };
    let p = turned();
    let (dir, _) = write(&p, "turned");
    let svg = svg(&cli, &dir);
    let mut wrong = String::new();
    for i in &p.sheets[0].items {
        let Kind::Component(c) = &i.kind else { continue };
        let (name, value) = component_labels_in(&p.sheets[0], c);
        for l in [name, value.unwrap()] {
            let Some(theirs) = drawn(&svg, &l.text) else {
                wrong += &format!("{} is not drawn\n", l.text);
                continue;
            };
            let ours = label_rect(&l);
            // Their letters are a little larger than ours, so the box is ours but for that.
            let off = [ours.min - theirs.min, ours.max - theirs.max].into_iter().flat_map(|d| [d.x.abs(), d.y.abs()]).max().unwrap();
            if off > mm(1.0) || (ours.width() > ours.height()) != (theirs.width() > theirs.height()) {
                wrong += &format!("{} at {} mirror {}: ours {ours:?}, KiCad's {theirs:?}\n", l.text, c.placement.rotation, c.placement.mirror);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The (kind, x, y, angle, justify) of the labels called `name`, our Y up.
fn labels(sheet: &Node, name: &str) -> Vec<(&'static str, f64, f64, f64, String)> {
    ["label", "global_label"].into_iter().flat_map(|kind| {
        sheet.find_all(kind).filter(|n| n.arg(0) == Some(name)).map(move |n| {
            let at: Vec<f64> = (0..3).map(|k| n.find("at").unwrap().arg(k).unwrap().parse().unwrap()).collect();
            let justify = n.find("effects").and_then(|e| e.find("justify")).map(|j| (0..2).filter_map(|k| j.arg(k)).collect::<Vec<_>>().join(" "));
            (kind, at[0], HEIGHT - at[1], at[2], justify.unwrap_or_default())
        })
    }).collect()
}

#[test]
fn plain_labels_have_no_box_and_global_ones_are_off_the_wire() {
    let at = |x: f64, y: f64| pt(mm(x), mm(y));
    let two = |id: u64, y: f64| [item(id, Kind::Component(resistor(&format!("R{id}"), "1k", at(50.0, y), ""))), item(id + 1, Kind::Component(resistor(&format!("R{}", id + 1), "1k", at(100.0, y), "")))];
    let mut items = vec![];
    // BUSY: on the middle of a wire between two parts, and at the free end of another wire.
    items.extend(two(1, 150.0));
    items.extend([wire(3, at(55.08, 150.0), at(94.92, 150.0)), label(4, at(65.0, 150.0), "BUSY")]);
    items.extend([wire(5, at(105.08, 150.0), at(120.0, 150.0)), label(6, at(110.0, 150.0), "BUSY")]);
    // ALONE: only on the middle of a wire with a part at each end.
    items.extend(two(11, 120.0));
    items.extend([wire(13, at(55.08, 120.0), at(94.92, 120.0)), label(14, at(65.0, 120.0), "ALONE")]);
    // UP: on the middle of an upright wire, where the box is clear of it as it stands.
    items.extend([wire(21, at(150.0, 100.0), at(150.0, 130.0)), label(22, at(150.0, 115.0), "UP")]);
    // VIN: a power port of the name is on the sheet, so no box is needed.
    items.push(item(31, Kind::PowerPort(sch::PowerPort { at: at(94.92, 90.0), net: "VIN".into(), show_net: true, angle: 90.0, ..Default::default() })));
    items.extend(two(32, 90.0));
    items.extend([wire(34, at(55.08, 90.0), at(80.0, 90.0)), label(35, at(65.0, 90.0), "VIN")]);
    // TWO and NAMES on one net: both stay global.
    items.extend([wire(41, at(200.0, 100.0), at(230.0, 100.0)), label(42, at(200.0, 100.0), "TWO"), label(43, at(230.0, 100.0), "NAMES")]);
    // ROW1 and ROW2 each name one net on the sheet, so both are plain.
    for (id, x, y) in [(51, 200.0, 60.0), (54, 240.0, 60.0), (57, 240.0, 57.46), (60, 200.0, 57.46)] {
        items.extend([wire(id, at(x, y), at(x + 15.0, y)), label(id + 1, at(x + 15.0, y), if y == 60.0 { "ROW1" } else { "ROW2" })]);
    }
    // A global label on a sloped wire stays where it was or goes to an end, never along the slope.
    items.extend([wire(71, at(200.0, 20.0), at(231.0, 27.0)), label(72, at(215.5, 23.5), "SLOPE"), label(73, at(231.0, 27.0), "OTHER")]);
    let (_dir, sheet) = write(&one_sheet(items), "one-global");
    let found = |name| labels(&sheet, name).into_iter().map(|(k, x, y, a, j)| (k, x.round(), y.round(), a, j)).collect::<Vec<_>>();
    assert_eq!(found("BUSY"), [("label", 65.0, 150.0, 0.0, "left bottom".to_string()), ("label", 110.0, 150.0, 0.0, "left bottom".to_string())]);
    assert_eq!(found("ALONE"), [("label", 65.0, 120.0, 0.0, "left bottom".to_string())]);
    assert_eq!(found("UP"), [("label", 150.0, 115.0, 0.0, "left bottom".to_string())]);
    assert_eq!(found("VIN"), [("label", 65.0, 90.0, 0.0, "left bottom".to_string())]);
    assert_eq!(found("TWO"), [("global_label", 200.0, 100.0, 180.0, "right".to_string())]);
    assert_eq!(found("NAMES"), [("global_label", 230.0, 100.0, 0.0, "left".to_string())]);
    let slope = labels(&sheet, "SLOPE").into_iter().map(|l| (l.0, l.1, l.2)).collect::<Vec<_>>();
    assert!(matches!(slope[..], [("global_label", x, y)] if [(200.0, 20.0), (215.5, 23.5), (231.0, 27.0)].iter().any(|p| (p.0 - x).abs() < 0.001 && (p.1 - y).abs() < 0.001)), "{slope:?}");
    let boxed = |name: &'static str| found(name).into_iter().filter(|l| l.0 == "global_label").map(|l| l.1).collect::<Vec<_>>();
    assert_eq!((boxed("ROW1"), boxed("ROW2")), (Vec::<f64>::new(), Vec::<f64>::new()));
}

#[test]
fn hidden_part_text_and_pin_text_stay_hidden() {
    let mut c = resistor("R1", "10k", pt(mm(50.0), mm(50.0)), "");
    c.shown = Some(vec![]);
    let symbol = |c: &sch::Component| {
        let (_dir, sheet) = write(&one_sheet(vec![item(1, Kind::Component(c.clone()))]), "hidden");
        sheet
    };
    let hidden = |s: &Node, name: &str| {
        let p = s.find("symbol").unwrap().find_all("property").find(|p| p.arg(0) == Some(name)).unwrap();
        hidden_property(p)
    };
    let pins = |s: &Node, head: &str| s.find("lib_symbols").unwrap().find("symbol").unwrap().find(head).is_some_and(|n| n.find("hide").is_some());
    let s = symbol(&c);
    assert!(hidden(&s, "Reference") && hidden(&s, "Value"));
    // The numbers show, and the names, which only repeat them, do not.
    assert!(!pins(&s, "pin_numbers") && pins(&s, "pin_names"));
    c.shown = None;
    c.symbol.pins.iter_mut().for_each(|p| (p.hide_number, p.name) = (true, format!("IN{}", p.number)));
    let s = symbol(&c);
    assert!(!hidden(&s, "Reference") && !hidden(&s, "Value"));
    assert!(pins(&s, "pin_numbers") && !pins(&s, "pin_names"));
}

#[test]
fn the_value_shows_what_our_sheet_shows() {
    use coppercraft_model::Param;
    use coppercraft_model::params::ParamText;
    // What each part shows as its comment, by the parameters it has: the one property that is seen
    // besides the designator, and its text.
    let shown = |params: &[(&str, &str)], show_name: bool| {
        let mut c = resistor("R1", "1k", pt(mm(50.0), mm(50.0)), "");
        c.params = params.iter().map(|(n, v)| Param { name: (*n).into(), value: (*v).into() }).collect();
        if show_name {
            c.shown = Some(vec![ParamText { name: "Comment".into(), at: pt(0, mm(-3.0)), angle: 0.0, justify: sch::Justify::BottomLeft, size: 0, show_name, font: None }]);
        }
        let p = one_sheet(vec![item(1, Kind::Component(c.clone()))]);
        let ours = component_labels_in(&p.sheets[0], &c).1.unwrap().text;
        let (_dir, sheet) = write(&p, "shown");
        let part = sheet.find("symbol").unwrap();
        let word = |n: &Node, k| n.arg(k).unwrap().to_string();
        let all: Vec<(String, String)> = part.find_all("property").map(|p| (word(p, 0), word(p, 1))).collect();
        assert_eq!(all.iter().map(|p| p.0.to_lowercase()).collect::<std::collections::BTreeSet<_>>().len(), all.len(), "each property once: {all:?}");
        let seen: Vec<_> = part.find_all("property").filter(|p| !hidden_property(p) && p.arg(0) != Some("Reference")).map(|p| (word(p, 0), word(p, 1))).collect();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].1, ours);
        (seen[0].0.clone(), seen[0].1.clone(), all)
    };
    let is = |params: &[(&str, &str)], show_name, name: &str, text: &str| {
        let (n, t, all) = shown(params, show_name);
        assert_eq!((n.as_str(), t.as_str()), (name, text), "{params:?}");
        all
    };
    is(&[("Value", "1k")], false, "Value", "1k");
    is(&[("Value", "1k"), ("Comment", "=Value")], false, "Value", "1k");
    is(&[("Value", "1k"), ("Comment", "RES 1k")], false, "Comment", "RES 1k");
    let all = is(&[("Value", "1k"), ("Comment", "=Tolerance"), ("Tolerance", "1%")], false, "Tolerance", "1%");
    assert!(all.contains(&("Comment".into(), "=Tolerance".into())), "the link stays: {all:?}");
    is(&[("Value", "1k"), ("Comment", "=Description")], false, "Comment", "Resistor");
    is(&[("Value", "1k"), ("Comment", "=Nothing")], false, "Comment", "*");
    let all = is(&[("Value", "1k")], true, "Comment", "Comment: 1k");
    assert!(all.contains(&("Value".into(), "1k".into())), "{all:?}");
}

/// The look of a symbol's shapes comes back from KiCad's files: colours of lines and insides, dashes,
/// and rounded corners.
#[test]
fn a_symbol_keeps_its_colours_and_rounded_corners() {
    use coppercraft_model::sch::{Dash, Shape, Style};
    let (a, b) = (pt(mm(-5.08), mm(5.08)), pt(mm(5.08), mm(-5.08)));
    let ring = vec![a, pt(b.x, a.y), b, pt(0, mm(-7.62))];
    let looks = [
        (Shape::RoundRect { a, b, radius: pt(mm(2.54), mm(2.54)), width: mm(0.254), filled: false }, Style { color: Some(0x80_0000), fill: Some(0xFF_FFB0), ..Default::default() }),
        (Shape::Polygon { points: ring, width: mm(0.254), filled: false }, Style { color: Some(0x00_6400), fill: Some(0xE0_FFE0), ..Default::default() }),
        (Shape::Polyline { points: vec![a, b], width: mm(0.1) }, Style { color: Some(0x12_3456), dash: Dash::Dashed, ..Default::default() }),
        (Shape::Rect { a, b, width: mm(0.1), filled: false }, Style { hollow: true, ..Default::default() }),
        (Shape::Rect { a, b, width: mm(0.1), filled: false }, Style::default()),
    ];
    let mut c = resistor("R1", "10k", pt(mm(100.0), mm(100.0)), "u1");
    (c.symbol.shapes, c.symbol.styles) = looks.iter().cloned().unzip();
    let of = |p: &Project| p.sheets.iter().flat_map(|s| &s.items).find_map(|i| if let Kind::Component(c) = &i.kind { Some(c.symbol.clone()) } else { None }).unwrap();
    let p = one_sheet(vec![item(2, Kind::Component(c))]);
    let (dir, _) = write(&p, "symbol-look");
    let library = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|x| x == "kicad_sym")).unwrap();
    let library = sexpr::parse(&std::fs::read_to_string(library).unwrap()).unwrap();
    assert_eq!(library.find("version").and_then(|v| v.arg(0)), Some("20250829"), "the version that has rounded rectangles");
    let back = of(&coppercraft_kicad::project::import_project(&dir.join("demo.kicad_pro")).unwrap().project);
    for (i, (shape, style)) in looks.iter().enumerate() {
        assert_eq!((&back.shapes[i], back.style(i)), (shape, *style), "shape {i}");
    }
}
