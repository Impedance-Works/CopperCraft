//! Edits of KiCad sheets that are unusual: changed since the import, with one id twice, copied from another
//! project, or with names that differ only by case.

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
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{self, Board};
use coppercraft_model::sch::{Kind, Sheet, SheetSymbol};
use coppercraft_model::Project;
use page::{Page, uuid};
use sheets::{Edited, edited, library, objects, part, project, put, take};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// A project of one sheet. `body` gets the page and its path.
fn one(dir: &Path, body: impl FnOnce(&mut Page, &str)) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let mut top = Page::new();
    let root = format!("/{}", top.id);
    body(&mut top, &root);
    top.save(&dir.join("p.kicad_sch"), &library());
    let pro = dir.join("p.kicad_pro");
    std::fs::write(&pro, "{}").unwrap();
    pro
}

/// R1, R2 and R3 on one sheet, each with a setting of its own.
fn three(dir: &Path) -> PathBuf {
    one(dir, |p, root| {
        for (i, more) in ["(fields_autoplaced yes)", "", "(in_pos_files no)"].iter().enumerate() {
            p.part("R", (10.0 + 10.0 * i as f64, 11.0), 1, more, &[(root, &format!("R{}", i + 1), "")]);
        }
    })
}

fn is(k: &Kind, name: &str) -> bool {
    matches!(k, Kind::Component(c) if c.designator == name)
}

fn designators(p: &Project) -> BTreeSet<&str> {
    p.sheets.iter().flat_map(|s| s.items.iter()).filter_map(|i| if let Kind::Component(c) = &i.kind { Some(c.designator.as_str()) } else { None }).collect()
}

fn sheet_text(e: &Edited) -> String {
    std::fs::read_to_string(e.pro.with_extension("kicad_sch")).unwrap()
}

/// The save is refused, because the design is not of the file, also where the caller says that it is.
#[track_caller]
fn refused(now: &Project, from: &Path, to: &Path) {
    let e = save_into(now, from, &import_project(from).unwrap().read, to).map(|s| s.unwritten).unwrap_err();
    assert!(e.contains("p.kicad_sch") && e.contains("changed since it was imported"), "{e}");
    assert!(!to.exists());
}

#[test]
fn a_sheet_that_gained_a_part_since_the_import_is_refused() {
    let dir = temp_dir("source-gained");
    let from = three(&dir.join("old"));
    let file = from.with_extension("kicad_sch");
    let old = std::fs::read_to_string(&file).unwrap();
    let mut new = Page::new();
    new.part("R", (60.0, 60.0), 1, "", &[("/x", "R9", "")]);
    for before in ["(symbol (lib_id", "(sheet_instances"] {
        std::fs::write(&file, &old).unwrap();
        let mut now = import_project(&from).unwrap().project;
        std::fs::write(&file, old.replacen(before, &format!("{}{before}", new.body), 1)).unwrap();
        refused(&now, &from, &dir.join("new"));
        part(&mut now, "R2").placement.at = pt(mm(50.8), mm(50.8));
        refused(&now, &from, &dir.join("new"));
        // The number of things is the same again.
        let Kind::Component(mut c) = now.sheets[0].items[0].kind.clone() else { panic!() };
        c.designator = "R7".into();
        put(&mut now, 0, Kind::Component(c));
        refused(&now, &from, &dir.join("new"));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sheet_that_lost_a_part_since_the_import_is_refused() {
    let dir = temp_dir("source-lost");
    let from = three(&dir.join("old"));
    let now = import_project(&from).unwrap().project;
    let file = from.with_extension("kicad_sch");
    let text = std::fs::read_to_string(&file).unwrap();
    let gone = objects(&text).into_iter().find(|o| o.contains("\"R1\"")).unwrap();
    std::fs::write(&file, text.replace(gone, "")).unwrap();
    refused(&now, &from, &dir.join("new"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// What is taken out here is no change of the source, whatever is put in.
#[test]
fn a_part_that_is_taken_out_here_is_no_change_of_the_source() {
    let dir = temp_dir("source-same");
    let from = three(&dir.join("old"));
    for more in 0..3 {
        let e = edited(&from, &dir.join("new"), |p| {
            take(p, 0, |k| is(k, "R3"));
            for n in 0..more {
                let Kind::Component(mut c) = p.sheets[0].items[0].kind.clone() else { panic!() };
                c.designator = format!("R{}", 7 + n);
                c.placement.at = pt(mm(50.8), mm(-50.8 * f64::from(n)));
                put(p, 0, Kind::Component(c));
            }
        }).unwrap();
        assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
        assert_eq!(designators(&import_project(&e.pro).unwrap().project), designators(&e.now));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Ids that are not those of a new import, as an importer that reads more would give.
#[test]
fn things_are_found_by_their_kicad_ids() {
    let dir = temp_dir("other-ids");
    let from = three(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| {
        let ids: Vec<_> = p.sheets[0].items.iter().map(|i| i.id).collect();
        for (i, id) in p.sheets[0].items.iter_mut().zip(ids.iter().cycle().skip(1)) { i.id = *id }
        part(p, "R2").params.iter_mut().filter(|q| q.name == "Value").for_each(|q| q.value = "10k".into());
    }).unwrap();
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    let [(_, old, new)] = &e.lines[..] else { panic!("{:?}", e.lines) };
    assert!(old.len() == 1 && new.len() == 1 && new[0].contains("\"R2\"") && new[0].contains("\"10k\""), "{:?}", e.lines);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_of_two_parts_with_the_same_uuid_goes() {
    let dir = temp_dir("same-uuid-part");
    let from = one(&dir.join("old"), |p, root| {
        let mut two = Page::new();
        two.part("R", (10.0, 11.0), 1, "", &[(root, "R1", "")]).part("R", (10.0, 21.0), 1, "", &[(root, "R2", "")]);
        let ids: Vec<&str> = two.body.match_indices("(uuid \"").map(|(i, _)| &two.body[i + 7..i + 43]).collect();
        p.add(&two.body.replace(ids[1], ids[0]));
    });
    for (gone, left) in [("R1", "R2"), ("R2", "R1")] {
        let e = edited(&from, &dir.join("new"), |p| take(p, 0, |k| is(k, gone))).unwrap();
        assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
        assert_eq!(designators(&import_project(&e.pro).unwrap().project), BTreeSet::from([left]));
    }
    // Each keeps what it is called when the other gets another name.
    for (name, other) in [("R1", "R2"), ("R2", "R1")] {
        let e = edited(&from, &dir.join("new"), |p| part(p, name).designator = "R8".into()).unwrap();
        assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
        assert_eq!(designators(&import_project(&e.pro).unwrap().project), BTreeSet::from([other, "R8"]));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_of_three_wires_with_the_same_uuid_goes() {
    let dir = temp_dir("same-uuid-wire");
    let id = uuid();
    let wire = |y: i32| format!("(wire (pts (xy 20.32 {y}) (xy 40.64 {y})) (stroke (width 0) (type default)) (uuid \"{id}\"))");
    let from = one(&dir.join("old"), |p, _| { p.add(&wire(50)).add(&wire(60)).add(&wire(70)); });
    for gone in 0..3 {
        let e = edited(&from, &dir.join("new"), |p| drop(p.sheets[0].items.remove(gone))).unwrap();
        assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
        let [(_, old, new)] = &e.lines[..] else { panic!("{:?}", e.lines) };
        assert_eq!((old, new.len()), (&vec![wire([50, 60, 70][gone])], 0));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_line_taken_out_of_a_vertical_text_goes() {
    let dir = temp_dir("vertical-lines");
    for side in ["left bottom", "left top", "left"] {
        let from = one(&dir.join("old"), |p, _| {
            p.add(&format!("(text \"first\\nsecond\\nthird\" (exclude_from_sim no) (at 50 120 90) (effects (font (size 1.27 1.27)) (justify {side})) (uuid \"{}\"))", uuid()));
        });
        assert_eq!(import_project(&from).unwrap().project.sheets[0].items.len(), 3);
        for (gone, word) in [(0, "first"), (1, "second"), (2, "third")] {
            for by in [0.0, 2.54] {
                let e = edited(&from, &dir.join("new"), |p| {
                    p.sheets[0].items.remove(gone);
                    for i in &mut p.sheets[0].items {
                        if let Kind::Text(t) = &mut i.kind { t.at = t.at + pt(mm(by), 0) }
                    }
                }).unwrap();
                assert!(e.saved.unwritten.is_empty(), "{side} {word}: {:?}", e.saved.unwritten);
                let text = sheet_text(&e);
                let left: Vec<&str> = ["first", "second", "third"].into_iter().filter(|w| text.contains(w)).collect();
                assert!(left.len() == 2 && !left.contains(&word), "{side} {word}: {left:?}");
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Put a sheet called `name` in the project, and a sheet symbol for it.
fn add_sheet(p: &mut Project, n: usize, name: &str) {
    let blank = Sheet { items: vec![], params: vec![], ..(*p.sheets[0]).clone() };
    let (id, file) = (p.new_id(), format!("{name}{n}.ccsch"));
    p.sheets.push(Sheet { id, name: name.into(), file: file.clone(), size: pt(mm(297.0), mm(210.0)), ..blank }.into());
    put(p, 0, Kind::SheetSymbol(SheetSymbol { at: pt(mm(152.4), mm(101.6 - 30.0 * n as f64)), size: pt(mm(20.32), mm(10.16)), name: name.into(), file, ..Default::default() }));
}

#[test]
fn new_sheets_have_names_that_differ_by_more_than_case() {
    let dir = temp_dir("sheet-case");
    let from = project(&dir.join("old"));
    // One that no sheet opens is there already.
    std::fs::write(dir.join("old/POWER_2.kicad_sch"), "").unwrap();
    let e = edited(&from, &dir.join("new"), |p| for (n, name) in ["Power", "power", "P"].into_iter().enumerate() { add_sheet(p, n, name) }).unwrap();
    let names: HashSet<String> = e.saved.changed.iter().map(|f| f.to_lowercase()).collect();
    assert_eq!(names, ["p.kicad_sch", "power.kicad_sch", "power_3.kicad_sch", "p_2.kicad_sch"].map(String::from).into());
    assert_eq!(names.len(), e.saved.changed.len(), "{:?}", e.saved.changed);
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn new_footprints_have_names_that_differ_by_more_than_case() {
    let dir = temp_dir("footprint-case");
    let from = three(&dir.join("old"));
    let e = edited(&from, &dir.join("new"), |p| {
        let mut board = Board::default();
        for (d, name) in [("R1", "Res"), ("R2", "res")] {
            part(p, d).footprints = vec![name.into()];
            let id = p.new_id();
            board.components.push(pcb::Component { id, origin: None, designator: d.into(), placement: Default::default(), footprint: pcb::Footprint { name: name.into(), ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into());
        }
        p.boards.push(board.into());
    }).unwrap();
    let names: Vec<String> = e.saved.files.iter().map(|f| f.to_string_lossy().to_lowercase()).filter(|f| f.ends_with(".kicad_mod")).collect();
    assert_eq!((names.len(), names.iter().collect::<HashSet<_>>().len()), (2, 2), "{names:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_field_with_spaces_around_its_name_is_written_once() {
    let dir = temp_dir("spaced-field");
    let from = one(&dir.join("old"), |p, root| { p.part("R", (10.0, 11.0), 1, "(property \" Spaced \" \"old\" (at 0 0 0) (hide yes) (effects (font (size 1.27 1.27))))", &[(root, "R1", "")]); });
    let e = edited(&from, &dir.join("new"), |p| part(p, "R1").params.iter_mut().filter(|q| q.name.trim() == "Spaced").for_each(|q| q.value = "new".into())).unwrap();
    let text = sheet_text(&e);
    assert!(text.matches("Spaced").count() == 1 && text.contains("\" Spaced \" \"new\""), "{text}");
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    let e = edited(&from, &dir.join("new"), |p| part(p, "R1").params.retain(|q| q.name.trim() != "Spaced")).unwrap();
    assert!(!sheet_text(&e).contains("Spaced") && e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A project copied from another keeps the other's names for its parts, by the same ids.
#[test]
fn a_part_of_a_copied_project_is_named_in_its_own_project() {
    let dir = temp_dir("copied-project");
    let cli = kicad_cli();
    if cli.is_none() {
        coppercraft_skips::skip("a_part_of_a_copied_project_is_named_in_its_own_project", "kicad-cli");
    }
    for own in ["", "before", "after"] {
        let from = one(&dir.join("old"), |p, root| { p.part("R", (10.0, 11.0), 1, "", &[(root, "R1", "")]); });
        let file = from.with_extension("kicad_sch");
        let text = std::fs::read_to_string(&file).unwrap();
        let mine = &text[text.find("(project \"p\"").unwrap()..text.rfind("))\n(sheet_instances").unwrap()];
        let other = mine.replace("\"p\"", "\"first\"").replace("\"R1\"", "\"R5\"");
        let both = match own { "" => other.clone(), "before" => format!("{mine} {other}"), _ => format!("{other} {mine}") };
        std::fs::write(&file, text.replace(mine, &both)).unwrap();
        let old = if own.is_empty() { "R5" } else { "R1" };
        let e = edited(&from, &dir.join("new"), |p| {
            part(p, old).designator = "R8".into();
            let Kind::Component(mut c) = p.sheets[0].items[0].kind.clone() else { panic!() };
            (c.designator, c.placement.at) = ("R9".into(), pt(mm(50.8), mm(50.8)));
            put(p, 0, Kind::Component(c));
        }).unwrap();
        let text = sheet_text(&e);
        assert!(text.contains(&other), "{own}: the other project's names are not as they were: {text}");
        assert!(e.saved.unwritten.is_empty(), "{own}: {:?}", e.saved.unwritten);
        assert_eq!(designators(&import_project(&e.pro).unwrap().project), BTreeSet::from(["R8", "R9"]));
        let Some(cli) = &cli else { continue };
        let out = dir.join("out.net");
        nets::kicad_nets(cli, &e.pro.with_extension("kicad_sch"), &out);
        let list = std::fs::read_to_string(out).unwrap();
        assert!(list.contains("(ref \"R8\")") && !list.contains("(ref \"R5\")"), "{own}: KiCad has another name");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sheet_with_no_list_of_symbols_takes_a_part() {
    let dir = temp_dir("no-symbols");
    let from = project(&dir.join("old"));
    let mut empty = Page::new();
    empty.wire((10.0, 40.0), (14.0, 40.0));
    let file = dir.join("old/sub/ch.kicad_sch");
    empty.save(&file, &[]);
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("(lib_symbols )\n", "")).unwrap();
    let e = edited(&from, &dir.join("new"), |p| {
        let Kind::Component(mut c) = p.sheets[0].items.iter().find(|i| is(&i.kind, "R1")).unwrap().kind.clone() else { panic!() };
        c.designator = "R7".into();
        put(p, 1, Kind::Component(c));
        p.sheets[1].params.push(coppercraft_model::Param { name: "Title".into(), value: "Named".into() });
    }).unwrap();
    let text = std::fs::read_to_string(dir.join("new/sub/ch.kicad_sch")).unwrap();
    assert!(text.contains("(symbol \"T:R\"") && text.contains("Named"), "{text}");
    assert!(e.saved.unwritten.is_empty(), "{:?}", e.saved.unwritten);
    std::fs::remove_dir_all(dir).unwrap();
}
