//! Sheets that are placed, changed, added and taken out here, in a copy of their KiCad project.

mod common;
#[path = "common/nets.rs"]
mod nets;
#[path = "common/page.rs"]
mod page;
#[path = "common/sheets.rs"]
mod sheets;
#[path = "common/small.rs"]
#[allow(dead_code)]
mod small;

use common::*;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::save_into;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::sch::{Component, Kind, Port, PortIo, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_model::{Param, Project};
use nets::{apart, kicad_nets, our_nets};
use sheets::{Edited, edited, find, part, project, put, take};
use page::Page;
use serde_json::json;
use std::path::{Path, PathBuf};

type Edit = (&'static str, fn(&mut Project));
/// An edit, and what is named when it is not all written.
type Named<'a> = (&'a str, &'a str, &'a dyn Fn(&mut Project));

fn symbol<'a>(p: &'a mut Project, name: &str) -> &'a mut SheetSymbol {
    let i = p.sheets.iter_mut().flat_map(|s| s.items.iter_mut()).find(|i| matches!(&i.kind, Kind::SheetSymbol(s) if s.name == name)).unwrap();
    let Kind::SheetSymbol(s) = &mut i.kind else { unreachable!() };
    s
}

/// The nets of the copy are the ones here, in our reading and in KiCad's when it is installed.
fn same_nets(what: &str, e: &Edited) {
    let ours = our_nets(&e.now);
    assert_eq!(apart(&our_nets(&import_project(&e.pro).unwrap().project), &ours), (vec![], vec![]), "{what}");
    if let Some(cli) = kicad_cli() {
        assert_eq!(apart(&kicad_nets(&cli, &e.pro.with_extension("kicad_sch"), &e.pro.with_extension("net")), &ours), (vec![], vec![]), "{what}, by KiCad");
    } else {
        coppercraft_skips::skip("save_sheets: KiCad reads the same nets", "kicad-cli");
    }
}

fn at(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn an_edited_sheet_symbol_changes_alone() {
    let dir = temp_dir("sym-edit");
    let from = project(&dir.join("old"));
    let edits: [Edit; 6] = [
        ("size", |p| symbol(p, "One").size.y += mm(5.08)),
        ("name", |p| symbol(p, "One").name = "First".into()),
        ("new pin", |p| symbol(p, "One").entries.push(SheetEntry { name: "MORE".into(), side: Side::Right, offset: mm(5.08), io: PortIo::Output, ..Default::default() })),
        ("no pin", |p| symbol(p, "Two").entries.clear()),
        ("pin moved", |p| symbol(p, "Two").entries[0].offset += mm(2.54)),
        ("pin kind", |p| symbol(p, "Two").entries[0].io = PortIo::Bidirectional),
    ];
    for (what, change) in edits {
        let e = edited(&from, &dir.join("new"), change).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(e.saved.unwritten.is_empty(), "{what}: {:?}", e.saved.unwritten);
        assert_eq!(e.saved.changed, ["p.kicad_sch"], "{what}");
        assert_eq!((e.lines[0].1.len(), e.lines[0].2.len()), (1, 1), "{what}");
        same_nets(what, &e);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sheet_pin_sides_and_port_orientation_round_trip() {
    let dir = temp_dir("sheet-orient");
    let from = project(&dir.join("old"));
    for (n, side) in [Side::Right, Side::Top, Side::Bottom].into_iter().enumerate() {
        let offset = mm(5.08);
        let e = edited(&from, &dir.join(format!("side{n}")), |p| {
            let entry = &mut symbol(p, "One").entries[0];
            entry.side = side;
            entry.offset = offset;
        }).unwrap_or_else(|e| panic!("{side:?}: {e}"));
        assert!(e.saved.unwritten.is_empty(), "{side:?}: {:?}", e.saved.unwritten);
        let back = import_project(&e.pro).unwrap().project;
        let got = back.sheets.iter().flat_map(|s| s.items.iter()).find_map(|i| if let Kind::SheetSymbol(s) = &i.kind && s.name == "One" { s.entries.first().cloned() } else { None }).unwrap();
        assert_eq!((got.side, got.offset, got.name.as_str()), (side, offset, "IN"), "{side:?}");
        same_nets(&format!("{side:?}"), &e);
    }
    let e = edited(&from, &dir.join("port"), |p| {
        let Kind::Port(port) = &mut find(p, 1, |k| matches!(k, Kind::Port(_))).kind else { unreachable!() };
        port.at = port.at + pt(mm(2.54), 0);
        port.vertical = true;
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    let edited_port = e.now.sheets.iter().flat_map(|s| s.items.iter()).find_map(|i| if let Kind::Port(p) = &i.kind { Some((p.at, p.vertical)) } else { None }).unwrap();
    let back = import_project(&e.pro).unwrap().project;
    let got = back.sheets.iter().flat_map(|s| s.items.iter()).find_map(|i| if let Kind::Port(p) = &i.kind { Some((p.at, p.vertical)) } else { None }).unwrap();
    assert_eq!(got, edited_port);
    same_nets("port orientation", &e);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_designator_is_written_for_its_channel() {
    let dir = temp_dir("channel");
    let from = project(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| {
        let of = &mut part(p, "R10").attrs.channels;
        of.values_mut().find(|c| c.designator == "R20").unwrap().designator = "R77".into();
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    let [(file, gone, new)] = &e.lines[..] else { panic!() };
    assert_eq!((file.as_str(), gone.len(), new.len()), ("sub/ch.kicad_sch", 1, 1));
    assert_eq!(gone[0].replace("\"R20\"", "\"R77\""), new[0]);
    same_nets("channel", &e);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_third_use_of_a_sheet_names_its_parts() {
    let dir = temp_dir("third");
    let from = project(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| {
        let mut s = symbol(p, "Two").clone();
        s.name = "Three".into();
        s.at.y -= mm(25.4);
        put(p, 0, Kind::SheetSymbol(s));
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert_eq!(e.saved.changed.len(), 2);
    same_nets("third", &e);
    std::fs::remove_dir_all(dir).unwrap();
}

fn below(p: &mut Project) {
    let blank = Sheet { items: vec![], params: vec![], ..(*p.sheets[0]).clone() };
    let id = p.new_id();
    p.sheets.push(Sheet { id, name: "Filter".into(), file: "Filter.ccsch".into(), size: pt(mm(297.0), mm(210.0)), ..blank }.into());
}

#[test]
fn a_new_sheet_is_a_new_file() {
    let dir = temp_dir("sheet-new");
    let from = project(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| {
        below(p);
        let k = p.sheets.len() - 1;
        let mut c: Component = part(p, "R1").clone();
        c.designator = "R50".into();
        c.unique_id = String::new();
        c.placement.at = pt(mm(50.8), mm(101.6));
        put(p, k, Kind::Component(c));
        put(p, k, Kind::Wire { points: vec![pt(mm(25.4), mm(101.6)), pt(mm(50.8), mm(101.6))], style: Default::default() });
        put(p, k, Kind::Port(Port { at: pt(mm(20.32), mm(101.6)), name: "SIG".into(), io: PortIo::Input, width: mm(5.08), height: mm(2.54), ..Default::default() }));
        let entries = vec![SheetEntry { name: "SIG".into(), offset: mm(2.54), io: PortIo::Input, ..Default::default() }];
        put(p, 0, Kind::SheetSymbol(SheetSymbol { at: pt(mm(152.4), mm(101.6)), size: pt(mm(20.32), mm(10.16)), name: "Filter".into(), file: "Filter.ccsch".into(), entries, ..Default::default() }));
        put(p, 0, Kind::Wire { points: vec![pt(mm(25.4), mm(182.88)), pt(mm(25.4), mm(99.06)), pt(mm(152.4), mm(99.06))], style: Default::default() });
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert!(dir.join("new/Filter.kicad_sch").exists() && !dir.join("old/Filter.kicad_sch").exists());
    same_nets("new sheet", &e);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sheet_that_is_taken_out_is_not_in_the_copy() {
    let dir = temp_dir("sheet-gone");
    let from = project(&dir.join("old"));
    let is = |k: &Kind| matches!(k, Kind::SheetSymbol(_));
    let e = edited(&from, &dir.join("new"), |p| {
        take(p, 0, is);
        take(p, 0, is);
        p.sheets.remove(1);
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert!(!dir.join("new/sub/ch.kicad_sch").exists());
    same_nets("gone", &e);
    // One that is still here and that nothing opens stays in the folder, and is told of.
    let e = edited(&from, &dir.join("new"), |p| {
        take(p, 0, is);
        take(p, 0, is);
    }).unwrap();
    assert_eq!(e.saved.unwritten.len(), 1, "{:?}", e.saved.unwritten);
    assert!(dir.join("new/sub/ch.kicad_sch").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_part_that_is_not_fitted_says_so() {
    use coppercraft_model::variant::{PartRef, StoredVariant};
    let dir = temp_dir("dnp");
    let from = project(&dir.join("old"));
    let off = |names: &'static [&'static str]| move |p: &mut Project| {
        p.variants.push(StoredVariant { name: "KiCad".into(), not_fitted: names.iter().map(|n| PartRef::Legacy(n.to_string())).collect(), overrides: vec![], active: true, ..Default::default() });
        coppercraft_connect::variants::resolve(p, &Default::default());
    };
    let e = edited(&from, &dir.join("new"), off(&["R1"])).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert_eq!((e.lines.len(), e.lines[0].1.len()), (1, 1));
    assert!(e.lines[0].2[0].contains("(dnp yes)"));
    let e = edited(&from, &dir.join("new"), off(&["R10", "R20"])).unwrap();
    assert!(e.saved.unwritten.is_empty() && e.lines[0].2[0].contains("(dnp yes)"), "{:?}", e.saved.unwritten);
    // One use of two cannot be.
    let e = edited(&from, &dir.join("new"), off(&["R20"])).unwrap();
    assert_eq!(e.saved.unwritten.iter().map(|u| u.object.as_str()).collect::<Vec<_>>(), ["R20"]);
    assert!(e.saved.unwritten[0].what.contains("one setting for all uses of a sheet"), "{:?}", e.saved.unwritten);
    // Only the footprint says it, and that is gone: the symbol has to.
    std::fs::write(dir.join("old/p.kicad_pcb"), small::board().replacen("(attr smd)", "(attr smd dnp)", 1)).unwrap();
    let e = edited(&from, &dir.join("new"), |p| p.boards[0].components.retain(|c| c.designator != "R1")).unwrap();
    assert_eq!(e.saved.unwritten.iter().map(|u| format!("{}: {}", u.object, u.what)).collect::<Vec<_>>(), ["R1: it is not fitted here, and fitted in the KiCad file: set Do not populate on its symbol in KiCad too"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_title_and_a_size_are_told_or_written() {
    let dir = temp_dir("title");
    let from = project(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| p.sheets[1].params.push(Param { name: "Title".into(), value: "Two \"ch\"".into() })).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert_eq!((e.lines[0].1.len(), e.lines[0].2.len()), (0, 1));
    let e = edited(&from, &dir.join("new"), |p| p.sheets[0].size.x += mm(10.0)).unwrap();
    assert_eq!(e.saved.unwritten.len(), 1, "{:?}", e.saved.unwritten);
    assert!(e.saved.changed.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_kicad_cannot_hold_is_named() {
    let dir = temp_dir("named");
    let from = project(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| put(p, 0, Kind::CompileMask { a: pt(0, 0), b: pt(mm(5.0), mm(5.0)) })).unwrap();
    assert_eq!(e.saved.unwritten.iter().map(|u| u.what.as_str()).collect::<Vec<_>>(), ["is not in the KiCad file"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_older_sheet_is_not_changed() {
    let dir = temp_dir("sch-old");
    let from = project(&dir.join("old"));
    let ch = dir.join("old/sub/ch.kicad_sch");
    std::fs::write(&ch, at(&ch).replace("20260306", "20250114").replace("\"10.0\"", "\"9.0\"")).unwrap();
    let e = edited(&from, &dir.join("new"), |p| part(p, "R1").designator = "R3".into()).unwrap();
    assert_eq!(e.saved.changed, ["p.kicad_sch"]);
    let e = edited(&from, &dir.join("new"), |p| part(p, "R10").description = "x".into()).err().unwrap();
    assert!(e.contains("ch.kicad_sch is a KiCad 9 file") && !dir.join("new").exists(), "{e}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_board_and_its_sheets_are_saved_at_once() {
    let dir = temp_dir("both");
    let from = project(&dir.join("old"));
    std::fs::write(dir.join("old/p.kicad_pcb"), small::board()).unwrap();
    let e = edited(&from, &dir.join("new"), |p| {
        part(p, "R1").placement.at.x -= mm(2.54);
        let c = p.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
        c.placement.at.x += mm(1.0);
        // A new part of the board has its symbol by KiCad's path.
        let mut c = part(p, "R2").clone();
        c.designator = "R60".into();
        c.unique_id = "NEWPART1".into();
        c.placement.at = pt(mm(127.0), mm(50.8));
        put(p, 0, Kind::Component(c));
        let id = p.new_id();
        let mut c = (*p.boards[0].components[0]).clone();
        (c.id, c.origin, c.designator, c.unique_id) = (id, None, "R60".into(), "NEWPART1".into());
        c.placement.at.y += mm(8.0);
        for i in &mut c.footprint.items {
            i.origin = None;
        }
        p.boards[0].components.push(c.into());
    }).unwrap();
    let mut changed = e.saved.changed.clone();
    changed.sort();
    assert_eq!(changed, ["p.kicad_pcb", "p.kicad_sch"]);
    let new = e.lines.iter().find(|l| l.0 == "p.kicad_sch").unwrap().2.iter().find(|o| o.contains("\"R60\"")).unwrap();
    let id = new.split("(uuid \"").nth(1).unwrap().split('"').next().unwrap();
    assert!(at(&dir.join("new/p.kicad_pcb")).contains(&format!("(path \"/{id}\")")));
    let again = import_project(&e.pro).unwrap();
    let twice = save_into(&again.project, &e.pro, &again.read, &dir.join("twice")).unwrap();
    assert!(twice.changed.is_empty() && twice.unwritten.is_empty());
    assert!(find(&mut again.project.clone(), 0, |k| matches!(k, Kind::Component(c) if c.designator == "R60")).origin.is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A sheet used twice whose part is unit A in one use and B in the other: two sheets here and one file there.
fn split(dir: &Path) -> PathBuf {
    let (mut top, mut ch) = (Page::new(), Page::new());
    let [one, two] = [("One", 10.0), ("Two", 20.0)].map(|(n, y)| format!("/{}/{}", top.id.clone(), top.sheet(n, "ch.kicad_sch", (30.0, y), "", &["IN"])));
    ch.part("TWO", (10.0, 11.0), 1, "", &[(&one, "U1", ""), (&two, "U2", "")]).wire((6.0, 11.0), (10.0, 11.0)).label("hierarchical_label", "IN", (6.0, 11.0), 180);
    ch.label("label", "ALONE", (10.0, 40.0), 0).wire((10.0, 40.0), (14.0, 40.0));
    ch.body = ch.body.replace("(reference \"U2\") (unit 1)", "(reference \"U2\") (unit 2)");
    std::fs::create_dir_all(dir).unwrap();
    top.save(&dir.join("p.kicad_sch"), &sheets::library());
    ch.save(&dir.join("ch.kicad_sch"), &sheets::library());
    std::fs::write(dir.join("p.kicad_pro"), "{}").unwrap();
    dir.join("p.kicad_pro")
}

#[test]
fn an_edit_of_one_use_of_a_file_is_named() {
    let dir = temp_dir("split");
    let from = split(&dir.join("old"));
    let rename = |p: &mut Project, k: usize| {
        let Kind::NetLabel(l) = &mut find(p, k, |k| matches!(k, Kind::NetLabel(_))).kind else { unreachable!() };
        l.size = mm(2.54);
    };
    let e = edited(&from, &dir.join("new"), |p| {
        assert_eq!(p.sheets.len(), 3);
        (1..3).for_each(|k| rename(p, k));
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    assert_eq!((e.saved.changed.as_slice(), e.lines[0].1.len(), e.lines[0].2.len()), (["ch.kicad_sch".to_string()].as_slice(), 1, 1));
    for k in 1..3 {
        let edits: [Named; 3] = [
            ("changed", "ALONE", &|p| rename(p, k)),
            ("gone", "ALONE", &|p| take(p, k, |k| matches!(k, Kind::NetLabel(_)))),
            ("new", "junction", &|p| put(p, k, Kind::Junction { at: pt(mm(127.0), mm(50.8)) })),
        ];
        for (what, object, change) in edits {
            let e = edited(&from, &dir.join("new"), change).unwrap();
            assert!(e.saved.unwritten.iter().any(|u| u.object.contains(object)), "{what} on {k}: {:?}", e.saved.unwritten);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_part_of_our_library_brings_its_symbol_and_footprint() {
    let dir = temp_dir("own");
    let from = project(&dir.join("old"));
    std::fs::write(dir.join("old/p.kicad_pcb"), small::board()).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("project.import_kicad", json!({ "path": from })).unwrap();
    s.run("sch.place.part", json!({ "sheet": 0, "part": "RES-0603", "at": ["127mm", "50.8mm"], "value": "1k" })).unwrap();
    s.run("sch.tools.annotate", json!({})).unwrap();
    // Only the new part goes to the board: the update puts in others for the parts that are on it.
    let mut now = s.project.clone();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    let new = s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().clone();
    now.boards[0].components.push(new);
    let saved = save_into(&now, &from, &import_project(&from).unwrap().read, &dir.join("new")).unwrap();
    let sch = at(&dir.join("new/p.kicad_sch"));
    assert!(sch.contains("(symbol \"p:"), "{:?}", saved.changed);
    let table = at(&dir.join("new/fp-lib-table"));
    assert!(table.contains("${KIPRJMOD}/p.pretty"), "{table}");
    assert_eq!(std::fs::read_dir(dir.join("new/p.pretty")).unwrap().count(), 1);
    let lost: Vec<_> = saved.unwritten.iter().filter(|u| u.file.ends_with(".kicad_sch")).collect();
    assert!(lost.is_empty(), "{lost:?}");
    let again = import_project(&dir.join("new/p.kicad_pro")).unwrap().project;
    assert_eq!(apart(&our_nets(&again), &our_nets(&now)), (vec![], vec![]));
    std::fs::remove_dir_all(dir).unwrap();
}
