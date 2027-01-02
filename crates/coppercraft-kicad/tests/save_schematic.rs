//! Edits of the schematic arrive in a copy of its KiCad sheets, and nothing else there changes.

mod common;
#[path = "common/nets.rs"]
mod nets;
#[path = "common/page.rs"]
mod page;
#[path = "common/sheets.rs"]
mod sheets;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::save_into;
use coppercraft_model::Project;
use coppercraft_model::geom::{Point, mm, pt};
use coppercraft_model::sch::{Kind, PortIo, Shape};
use nets::{apart, kicad_nets, our_nets};
use sheets::{Edited, edited, find, part, project, put, take};

/// The sheet files, by our sheet.
const FILES: [&str; 2] = ["p.kicad_sch", "sub/ch.kicad_sch"];

fn by(p: &mut Point) {
    *p = *p + pt(mm(2.54), mm(2.54));
}

/// Move a thing by a step each way.
fn step(k: &mut Kind) {
    match k {
        Kind::Component(c) => by(&mut c.placement.at),
        Kind::Wire { points, .. } | Kind::Bus { points, .. } => points.iter_mut().for_each(by),
        Kind::BusEntry { a, b } => [a, b].into_iter().for_each(by),
        Kind::Junction { at } | Kind::NoErc { at, .. } => by(at),
        Kind::NetLabel(l) => by(&mut l.at),
        Kind::PowerPort(p) => by(&mut p.at),
        Kind::Port(p) => by(&mut p.at),
        Kind::SheetSymbol(s) => by(&mut s.at),
        Kind::Text(t) => by(&mut t.at),
        Kind::TextFrame(t) => [&mut t.a, &mut t.b].into_iter().for_each(by),
        Kind::Shape(Shape::Line { a, b, .. } | Shape::Rect { a, b, .. }) => [a, b].into_iter().for_each(by),
        Kind::Shape(Shape::Arc { arc, .. }) => by(&mut arc.centre),
        Kind::Shape(Shape::Ellipse { centre, .. }) => by(centre),
        Kind::Shape(Shape::Polyline { points, .. } | Shape::Polygon { points, .. }) => points.iter_mut().for_each(by),
        k => panic!("a {} here", k.title()),
    }
}

/// Check one edit of one object: that all of it is in the files, and that only that many objects of the file went and came.
fn check(what: &str, e: &Edited, file: &str, gone: usize, new: usize) {
    assert!(e.saved.unwritten.is_empty(), "{what}: {:?}", e.saved.unwritten);
    assert_eq!(e.saved.changed, [file], "{what}");
    let (_, a, b) = &e.lines[0];
    assert!((a.len(), b.len()) == (gone, new), "{what}: gone {a:#?} new {b:#?}");
    // What was saved is what is read, and saves again as it is.
    let again = import_project(&e.pro).unwrap();
    let twice = save_into(&again.project, &e.pro, &again.read, &e.pro.parent().unwrap().with_extension("twice")).unwrap();
    assert!(twice.changed.is_empty() && twice.unwritten.is_empty(), "{what}: {:?} {:?}", twice.changed, twice.unwritten);
    std::fs::remove_dir_all(e.pro.parent().unwrap().with_extension("twice")).unwrap();
    assert_eq!(apart(&our_nets(&e.now), &our_nets(&again.project)), (vec![], vec![]), "{what}");
}

fn lone(k: &Kind) -> bool {
    match k {
        Kind::NetLabel(l) => l.text == "ALONE",
        Kind::Port(p) => p.name == "EVERY",
        _ => true,
    }
}

type Is = fn(&Kind) -> bool;
const KINDS: [(&str, Is); 13] = [
    ("wire", |k| matches!(k, Kind::Wire { points, .. } if points[0].x == mm(25.4) && points[1].x == mm(35.56) && points[0].y < mm(130.0))),
    ("bus", |k| matches!(k, Kind::Bus { .. })),
    ("bus entry", |k| matches!(k, Kind::BusEntry { .. })),
    ("junction", |k| matches!(k, Kind::Junction { .. })),
    ("no connect", |k| matches!(k, Kind::NoErc { .. })),
    ("label", |k| matches!(k, Kind::NetLabel(_)) && lone(k)),
    ("global label", |k| matches!(k, Kind::Port(_)) && lone(k)),
    ("text", |k| matches!(k, Kind::Text(t) if t.text == "a note")),
    ("text box", |k| matches!(k, Kind::TextFrame(_))),
    ("polyline", |k| matches!(k, Kind::Shape(Shape::Polyline { .. }))),
    ("rectangle", |k| matches!(k, Kind::Shape(Shape::Rect { .. }))),
    ("arc", |k| matches!(k, Kind::Shape(Shape::Arc { .. }))),
    ("circle", |k| matches!(k, Kind::Shape(Shape::Ellipse { .. }))),
];

#[test]
fn a_moved_thing_changes_its_own_line() {
    let dir = temp_dir("sch-move");
    let from = project(&dir.join("old"));
    for (sheet, file) in FILES.into_iter().enumerate() {
        for (what, is) in KINDS {
            println!("{what}");
            let e = edited(&from, &dir.join("new"), |p| step(&mut find(p, sheet, is).kind)).unwrap_or_else(|e| panic!("{what}: {e}"));
            check(&format!("{what} on {file}"), &e, file, 1, 1);
        }
    }
}

#[test]
fn a_thing_that_is_taken_out_goes() {
    let dir = temp_dir("sch-gone");
    let from = project(&dir.join("old"));
    for (sheet, file) in FILES.into_iter().enumerate() {
        for (what, is) in KINDS {
            println!("{what}");
            let e = edited(&from, &dir.join("new"), |p| take(p, sheet, is)).unwrap_or_else(|e| panic!("{what}: {e}"));
            check(&format!("{what} on {file}"), &e, file, 1, 0);
        }
    }
}

#[test]
fn a_new_thing_comes_after_the_others() {
    let dir = temp_dir("sch-new");
    let from = project(&dir.join("old"));
    for (sheet, file) in FILES.into_iter().enumerate() {
        for (what, is) in KINDS {
            println!("{what}");
            let e = edited(&from, &dir.join("new"), |p| {
                let mut kind = find(p, sheet, is).kind.clone();
                step(&mut kind);
                put(p, sheet, kind);
            }).unwrap_or_else(|e| panic!("{what}: {e}"));
            check(&format!("{what} on {file}"), &e, file, 0, 1);
        }
    }
}

/// An edit of the top sheet or the repeated one, and how many objects of it go and come.
type Edit = (&'static str, usize, fn(&mut Project), usize, usize);

#[test]
fn an_edit_of_a_part_is_in_its_symbol() {
    let dir = temp_dir("sch-part");
    let from = project(&dir.join("old"));
    let edits: [Edit; 14] = [
        ("moved", 0, |p| by(&mut part(p, "U1").placement.at), 1, 1),
        ("turned", 0, |p| part(p, "U1").placement.rotation = 90.0, 1, 1),
        ("mirrored", 1, |p| {
            let c = part(p, "R11");
            c.placement.mirror = !c.placement.mirror;
            c.placement.rotation = 180.0;
        }, 1, 1),
        ("value", 1, |p| part(p, "R10").params.iter_mut().find(|q| q.name == "Value").unwrap().value = "4k7".into(), 1, 1),
        ("field", 0, |p| part(p, "R2").params.iter_mut().find(|q| q.name == "MPN").unwrap().value = "x\"y".into(), 1, 1),
        ("no field", 0, |p| part(p, "R2").params.retain(|q| q.name != "MPN"), 1, 1),
        ("new field", 1, |p| part(p, "R10").params.push(coppercraft_model::Param { name: "Maker".into(), value: "me".into() }), 1, 1),
        ("designator", 0, |p| part(p, "R1").designator = "R7".into(), 1, 1),
        ("description", 0, |p| part(p, "R1").description = "a part".into(), 1, 1),
        ("bom", 1, |p| part(p, "R10").attrs.kind = coppercraft_model::sch::PartType::StandardNoBom, 1, 1),
        ("lock", 0, |p| part(p, "R1").attrs.locked = true, 1, 1),
        ("power moved", 0, |p| step(&mut find(p, 0, |k| matches!(k, Kind::PowerPort(_))).kind), 1, 1),
        ("local power moved", 0, |p| step(&mut find(p, 0, |k| matches!(k, Kind::NetLabel(l) if l.text == "LOC")).kind), 1, 1),
        ("gone", 0, |p| take(p, 0, |k| matches!(k, Kind::Component(c) if c.designator == "U1")), 1, 0),
    ];
    for (what, sheet, change, gone, new) in edits {
        let e = edited(&from, &dir.join("new"), change).unwrap_or_else(|e| panic!("{what}: {e}"));
        check(what, &e, FILES[sheet], gone, new);
    }
}

#[test]
fn a_new_part_has_its_symbol_and_names() {
    let dir = temp_dir("sch-add");
    let from = project(&dir.join("old"));
    for (sheet, name) in [(0, "R1"), (1, "R10")] {
        let e = edited(&from, &dir.join("new"), |p| {
            let mut c = part(p, name).clone();
            c.designator = "R99".into();
            c.unique_id = String::new();
            c.attrs.channels.clear();
            c.placement.at = pt(mm(127.0), mm(50.8));
            put(p, sheet, Kind::Component(c));
        }).unwrap();
        // The sheet's library has its symbol.
        check(name, &e, FILES[sheet], 0, 1);
    }
    // One whose symbol no sheet has.
    let e = edited(&from, &dir.join("new"), |p| {
        let mut c = part(p, "R1").clone();
        c.designator = "X1".into();
        c.lib_ref = "Odd".into();
        c.unique_id = String::new();
        c.symbol.pins[1].number = "7".into();
        c.placement.at = pt(mm(127.0), mm(50.8));
        put(p, 0, Kind::Component(c));
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert!(e.lines[0].1.len() <= 1 && std::fs::read_to_string(dir.join("new/p.kicad_sch")).unwrap().contains("(symbol \"p:Odd\""));
}

#[test]
fn kicad_finds_the_nets_that_are_here() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("kicad_finds_the_nets_that_are_here", "kicad-cli");
        return;
    };
    let dir = temp_dir("sch-cli");
    let from = project(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| {
        let mut c = part(p, "R10").clone();
        c.designator = "R99".into();
        c.unique_id = String::new();
        c.attrs.channels.clear();
        by(&mut c.placement.at);
        c.placement.at.x = part(p, "R11").placement.at.x;
        let from = c.placement.at;
        put(p, 1, Kind::Component(c));
        let to = part(p, "R11").placement.at;
        put(p, 1, Kind::Wire { points: vec![from, to], style: Default::default() });
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    let ours = our_nets(&e.now);
    assert_eq!(apart(&kicad_nets(&cli, &dir.join("new/p.kicad_sch"), &dir.join("out.net")), &ours), (vec![], vec![]));
}

/// KiCad opens the saved sheets for the edits of a part and a wire, and reads the same nets.
#[test]
fn saved_schematic_edits_open_in_kicad() {
    let Some(cli) = kicad_cli() else {
        coppercraft_skips::skip("saved_schematic_edits_open_in_kicad", "kicad-cli");
        return;
    };
    let dir = temp_dir("sch-open");
    let from = project(&dir.join("old"));
    let edits: [Edit; 3] = [
        ("moved part", 0, |p| by(&mut part(p, "U1").placement.at), 1, 1),
        ("changed value", 1, |p| part(p, "R10").params.iter_mut().find(|q| q.name == "Value").unwrap().value = "4k7".into(), 1, 1),
        ("moved wire", 0, |p| step(&mut find(p, 0, |k| matches!(k, Kind::Wire { points, .. } if points[0].x == mm(25.4) && points[1].x == mm(35.56) && points[0].y < mm(130.0))).kind), 1, 1),
    ];
    for (what, sheet, change, gone, new) in edits {
        let e = edited(&from, &dir.join("new"), change).unwrap_or_else(|e| panic!("{what}: {e}"));
        check(what, &e, FILES[sheet], gone, new);
        let ours = our_nets(&e.now);
        let theirs = kicad_nets(&cli, &e.pro.with_extension("kicad_sch"), &dir.join("out.net"));
        assert_eq!(apart(&theirs, &ours), (vec![], vec![]), "{what}, by KiCad");
    }
}

/// A change of the first thing that takes it.
type Look = (&'static str, fn(&mut Kind) -> bool);

#[test]
fn a_thing_that_looks_another_way_changes_alone() {
    let dir = temp_dir("sch-look");
    let from = project(&dir.join("old"));
    let label = |k: &Kind| matches!(k, Kind::NetLabel(l) if l.text == "ALONE");
    let edits: [Look; 11] = [
        ("label renamed", |k| if let Kind::NetLabel(l) = k { l.text == "ALONE" && { l.text = "OTHER".into(); true } } else { false }),
        ("label larger", |k| if let Kind::NetLabel(l) = k { l.text == "ALONE" && { l.size = mm(2.54); true } } else { false }),
        ("label turned", |k| if let Kind::NetLabel(l) = k { l.text == "ALONE" && { l.angle = 90.0; true } } else { false }),
        ("port renamed", |k| if let Kind::Port(p) = k { p.name == "EVERY" && { p.name = "ALL".into(); true } } else { false }),
        ("port an output", |k| if let Kind::Port(p) = k { p.name == "EVERY" && { p.io = PortIo::Output; true } } else { false }),
        ("text", |k| if let Kind::Text(t) = k { t.text = "two \"lines\"\nof it".into(); true } else { false }),
        ("text larger and turned", |k| if let Kind::Text(t) = k { (t.size, t.angle) = (mm(3.0), 90.0); true } else { false }),
        ("text box", |k| if let Kind::TextFrame(t) = k { (t.text, t.b.x) = ("more".into(), t.b.x + mm(5.0)); true } else { false }),
        ("line width", |k| if let Kind::Shape(Shape::Polyline { width, .. }) = k { *width = mm(0.5); true } else { false }),
        ("rectangle size", |k| if let Kind::Shape(Shape::Rect { b, .. }) = k { b.x += mm(2.0); true } else { false }),
        ("circle size", |k| if let Kind::Shape(Shape::Ellipse { radius, .. }) = k { *radius = pt(mm(4.0), mm(4.0)); true } else { false }),
    ];
    for (sheet, file) in FILES.into_iter().enumerate() {
        for (what, change) in edits {
            let e = edited(&from, &dir.join("new"), |p| assert!(p.sheets[sheet].items.iter_mut().any(|i| change(&mut i.kind)), "{what}")).unwrap_or_else(|e| panic!("{what}: {e}"));
            check(&format!("{what} on {file}"), &e, file, 1, 1);
        }
        // KiCad has a line for each piece of a wire.
        let e = edited(&from, &dir.join("new"), |p| {
            let at = find(p, sheet, label);
            let Kind::NetLabel(l) = &at.kind else { unreachable!() };
            let at = l.at;
            let Kind::Wire { points, .. } = &mut find(p, sheet, |k| matches!(k, Kind::Wire { points, .. } if points.contains(&at))).kind else { unreachable!() };
            let end = *points.last().unwrap();
            points.push(end + pt(0, mm(5.08)));
        }).unwrap();
        check(&format!("wire with a corner on {file}"), &e, file, 0, 1);
    }
}

/// A label and a directive, each in two net classes: each edit changes its own line.
#[test]
fn every_net_class_of_a_label_and_of_a_directive_is_saved() {
    let dir = temp_dir("sch-classes");
    let from = project(&dir.join("old"));
    let sheet = dir.join("old/p.kicad_sch");
    let class = |name: &str, at: &str| format!("(property \"Netclass\" \"{name}\" (at {at} 0) {})", page::FONT);
    let both = |at: &str| format!("{} {}", class("Fast", at), class("Hot", at));
    let more = format!(
        "(label \"TWICE\" (at 10.16 152.4 0) {font} (uuid \"{}\") {})\n(directive_label \"\" (length 2.54) (shape round) (at 50.8 152.4 0) {font} (uuid \"{}\") {})\n)\n",
        page::uuid(), both("10.16 152.4"), page::uuid(), both("50.8 152.4"), font = page::FONT,
    );
    let text = std::fs::read_to_string(&sheet).unwrap();
    std::fs::write(&sheet, format!("{}{more}", text.trim_end().strip_suffix(')').unwrap())).unwrap();
    for which in [0, 1] {
        for (what, new) in [
            ("one renamed", &["Fast", "Warm"][..]), ("the first gone", &["Hot"]), ("one more", &["Fast", "Hot", "Warm"]),
            ("other order and name", &["Hot", "Warm"]), ("the same", &["Fast", "Hot"]),
        ] {
            println!("{which}: {what}");
            let set = |k: &Kind| if let Kind::ParameterSet(s) = k { Some(s.params.iter().map(|q| q.value.clone()).collect::<Vec<_>>()) } else { None };
            let e = edited(&from, &dir.join("new"), |p| {
                let on = p.sheets[0].items.iter_mut().filter_map(|i| if let Kind::ParameterSet(s) = &mut i.kind { Some(s) } else { None }).nth(which).unwrap();
                assert_eq!(on.params.len(), 2);
                let name = on.params[0].name.clone();
                on.params = new.iter().map(|v| coppercraft_model::Param { name: name.clone(), value: (*v).into() }).collect();
            }).unwrap();
            if new == ["Fast", "Hot"] {
                assert!(e.saved.changed.is_empty());
                continue;
            }
            check(what, &e, FILES[0], 1, 1);
            let back = import_project(&e.pro).unwrap().project;
            let got: Vec<_> = back.sheets[0].items.iter().filter_map(|i| set(&i.kind)).collect();
            let mut want = [vec!["Fast", "Hot"], vec!["Fast", "Hot"]];
            want[which] = new.to_vec();
            assert_eq!(got, want);
        }
    }
}
