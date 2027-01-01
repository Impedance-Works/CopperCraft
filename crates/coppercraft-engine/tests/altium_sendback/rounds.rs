//! A design that goes to Altium, comes back, is worked on and goes again: nothing done on either
//! side is lost on the way.

use super::*;
use coppercraft_model::{Id, sch};
use std::collections::BTreeSet;

/// Every id in the design.
fn ids(s: &Session) -> Vec<Id> {
    let p = &s.project;
    let mut out: Vec<Id> = p.sheets.iter().flat_map(|s| std::iter::once(s.id).chain(s.items.iter().map(|i| i.id))).chain(p.models.iter().map(|m| m.id)).collect();
    for b in &p.boards {
        out.push(b.id);
        out.extend(b.items.iter().chain(&b.shelved).map(|i| i.id));
        out.extend(b.components.iter().flat_map(|c| std::iter::once(c.id).chain(c.footprint.items.iter().map(|i| i.id))));
        out.extend(b.arrays.iter().map(|a| a.id).chain(b.tables.iter().map(|t| t.id)).chain(b.unions.iter().map(|u| u.id)));
    }
    out
}

pub(super) fn no_id_twice(s: &Session, what: &str) {
    let mut seen = BTreeSet::new();
    let twice: Vec<Id> = ids(s).into_iter().filter(|i| !seen.insert(*i)).collect();
    assert_eq!(twice, [], "{what}: ids of two things");
}

/// The parts of a design, on its sheets and on its board.
fn parts(s: &Session) -> [Vec<String>; 2] {
    let mut out = [s.project.sch_components().map(|c| c.1.designator.clone()).collect::<Vec<_>>(), s.project.boards[0].components.iter().map(|c| c.designator.clone()).collect()];
    out.iter_mut().for_each(|v| v.sort());
    out
}

/// The board follows, the design is exported, the files take the place of the originals and are
/// loaded again. All parts are in the files and still here.
fn round(s: &mut Session, dir: &std::path::Path, what: &str) {
    run(s, UPDATE, json!({}));
    no_id_twice(s, what);
    let had = parts(s);
    let (back, warnings) = sent_back(s, dir);
    assert_eq!(parts(&back), had, "{what}: in the files; {warnings}");
    assert_eq!(doubled(&dir.join("out")), [""; 0], "{what}");
    over_the_originals(dir);
    // Nothing is new in them after an export of what they had already.
    if run(s, "project.altium_changes", json!({}))["state"] == "changed" {
        run(s, "project.reload_altium", json!({"keep": true}));
    }
    assert_eq!(parts(s), had, "{what}: loaded again");
    no_id_twice(s, what);
}

fn begun(name: &str) -> (Session, PathBuf) {
    let (mut s, dir) = drawn(name);
    imported(&mut s, &dir);
    (opened(&dir), dir)
}

/// Whatever was replaced and added at the first export is in the files of the second.
#[test]
fn a_replaced_part_is_still_there_after_the_second_export() {
    type Step = fn(&mut Session);
    let cases: [(&str, Step, Step); 4] = [
        ("r2", |s| { replace(s, "R2", "RES-1206"); res(s, 0, "R9", 1000, 6000) }, |_| ()),
        ("r3", |s| { replace(s, "R3", "RES-1206"); res(s, 0, "R9", 1000, 6000) }, |_| ()),
        ("two", |s| { replace(s, "R2", "RES-1206"); res(s, 0, "R9", 1000, 6000); res(s, 0, "R10", 1000, 7000) }, |_| ()),
        ("gone", |s| { replace(s, "R2", "RES-1206"); res(s, 0, "R9", 1000, 6000) }, |s| delete(s, "R9")),
    ];
    for (name, first, second) in cases {
        let (mut s, dir) = begun(name);
        first(&mut s);
        round(&mut s, &dir, name);
        let theirs = records(&dir.join("altium"));
        second(&mut s);
        round(&mut s, &dir, name);
        if name != "gone" {
            assert_eq!(records(&dir.join("altium")), theirs, "{name}: nothing was edited");
        }
        _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_long_chain_of_edits_loses_no_part() {
    let (mut s, dir) = begun("chain");
    let number = |s: &mut Session, from: &str, to: &str| _ = run(s, "sch.set_param", json!({"designator": from, "name": "Designator", "value": to}));
    replace(&mut s, "R2", "RES-1206");
    res(&mut s, 0, "R9", 1000, 6000);
    round(&mut s, &dir, "replace and add");
    delete(&mut s, "R4");
    number(&mut s, "R1", "R20");
    round(&mut s, &dir, "delete and rename");
    replace(&mut s, "R20", "RES-0805");
    run(&mut s, "sch.set_param", json!({"designator": "R9", "name": "Value", "value": "1M"}));
    round(&mut s, &dir, "replace the renamed one");
    res(&mut s, 0, "R4", 1000, 7000);
    number(&mut s, "R9", "R1");
    round(&mut s, &dir, "add and rename");
    round(&mut s, &dir, "nothing");
    let value = |d: &str| (part(&s, d).unwrap().lib_ref.clone(), coppercraft_model::param(&part(&s, d).unwrap().params, "Value").unwrap().to_string());
    assert_eq!((value("R20"), value("R1")), (("RES-0805".into(), "4k7".into()), ("RES-0603".into(), "1M".into())));
    _ = std::fs::remove_dir_all(dir);
}

/// Change the SchDoc of Main as Altium would.
pub(super) fn in_altium(dir: &std::path::Path, change: impl FnOnce(&mut SchDoc)) {
    let file = dir.join("altium/Main.SchDoc");
    let mut doc = SchDoc::read(&file).unwrap();
    change(&mut doc);
    doc.write(&file).unwrap();
}

/// Give the net label `from` another text.
pub(super) fn relabel(doc: &mut SchDoc, from: &str, to: &str) {
    let label = doc.objects_mut().iter_mut().find(|r| r.get_str("RECORD").as_deref() == Some("25") && r.get_str("TEXT").as_deref() == Some(from)).unwrap();
    label.set("TEXT", to);
}

pub(super) fn change_part(s: &mut Session, d: &str, change: impl Fn(&mut sch::Component)) {
    for i in s.project.sheets.iter_mut().flat_map(|s| s.items.iter_mut()) {
        if matches!(&i.kind, sch::Kind::Component(c) if c.designator == d) && let sch::Kind::Component(c) = &mut i.kind {
            change(c);
        }
    }
}

/// What an Altium file has no place for, or what no export writes there, is still an edit made here.
#[test]
fn a_reload_keeps_every_edit_made_here() {
    type Change = fn(&mut sch::Component);
    let edits: [(&str, Change); 7] = [
        ("locked", |c| c.attrs.locked = true),
        ("colour", |c| c.symbol.styles = vec![sch::Style { color: Some(0xff_0000), ..Default::default() }; c.symbol.shapes.len()]),
        ("fill", |c| c.symbol.styles = vec![sch::Style { fill: Some(0x00_ff00), ..Default::default() }; c.symbol.shapes.len()]),
        ("no connection", |c| c.symbol.pins[0].no_connect = true),
        ("own name", |c| c.symbol.pins[0].own_name = Some("PA0".into())),
        ("unit", |c| c.symbol.pins[0].part = 1 - c.symbol.pins[0].part),
        ("pin", |c| c.symbol.pins[0].hidden = true),
    ];
    for (name, change) in edits {
        // A part the files came with, and a new one, changed after an export and before one.
        for (d, before) in [("R1", false), ("R9", false), ("R9", true), ("R2", true), ("R2", false)] {
            let (mut s, dir) = begun("lock");
            replace(&mut s, "R2", "RES-1206");
            res(&mut s, 0, "R9", 1000, 6000);
            if before {
                change_part(&mut s, d, change);
            }
            run(&mut s, UPDATE, json!({}));
            sent_back(&mut s, &dir);
            over_the_originals(&dir);
            if !before {
                change_part(&mut s, d, change);
            }
            let ours = part(&s, d).unwrap().clone();
            in_altium(&dir, |doc| relabel(doc, "SCK", "SCLK"));
            run(&mut s, "project.reload_altium", json!({"keep": true}));
            assert!(s.project.sheets[0].items.iter().any(|i| matches!(&i.kind, sch::Kind::NetLabel(l) if l.text == "SCLK")));
            let now = part(&s, d).unwrap();
            // Only what was changed: the files spell out colours and units that were left open.
            let shown = |c: &sch::Component| {
                let pin = &c.symbol.pins[0];
                let styles = |of: fn(&sch::Style) -> Option<u32>| c.symbol.shapes.iter().enumerate().map(|(k, _)| c.symbol.styles.get(k).and_then(of)).collect::<Vec<_>>();
                match name {
                    "colour" => format!("{:?}", styles(|s| s.color)),
                    "fill" => format!("{:?}", styles(|s| s.fill)),
                    "unit" => pin.part.to_string(),
                    _ => format!("{:?}", (c.attrs.locked, pin.no_connect, &pin.own_name, pin.hidden)),
                }
            };
            assert_eq!(shown(now), shown(&ours), "{name} of {d}, before the export: {before}");
            _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Once Altium's file has the new part it is a part like the others: an edit here leaves alone what
/// was done to it there.
#[test]
fn a_replaced_part_that_came_back_is_edited_and_not_drawn_again() {
    let (mut s, dir) = begun("settled");
    replace(&mut s, "R2", "RES-1206");
    run(&mut s, UPDATE, json!({}));
    sent_back(&mut s, &dir);
    over_the_originals(&dir);
    in_altium(&dir, |doc| {
        let at = doc.objects().iter().position(|r| r.get_str("LIBREFERENCE").as_deref() == Some("RES-1206")).unwrap();
        doc.objects_mut()[at].set("SOURCELIBRARYNAME", "Company.DbLib");
        doc.objects_mut()[at].set("DATABASETABLENAME", "Resistors");
    });
    run(&mut s, "project.reload_altium", json!({"keep": true}));
    let theirs = records(&dir.join("altium"));
    run(&mut s, "sch.component.set_pin", json!({"designator": "R2", "pin": "1", "hidden": true}));
    let (back, _) = sent_back(&mut s, &dir);
    let ours = records(&dir.join("out"));
    let (gone, new) = (minus(&theirs, &ours), minus(&ours, &theirs));
    assert!(gone.len() <= 1 && new.len() <= 1, "{gone:#?} {new:#?}");
    assert!(ours.iter().any(|r| r.contains("Company.DbLib") && r.contains("Resistors")));
    assert!(part(&back, "R2").is_some());

    // Replaced once more, it is drawn once more.
    replace(&mut s, "R2", "RES-0805");
    run(&mut s, UPDATE, json!({}));
    let (back, _) = sent_back(&mut s, &dir);
    assert_eq!(part(&back, "R2").unwrap().lib_ref, "RES-0805");
    _ = std::fs::remove_dir_all(dir);
}

pub(super) fn set(s: &mut Session, d: &str, name: &str, value: &str) {
    run(s, "sch.set_param", json!({"designator": d, "name": name, "value": value}));
}

fn hide(s: &mut Session, d: &str, hidden: bool) {
    run(s, "sch.component.set_pin", json!({"designator": d, "pin": "1", "hidden": hidden}));
}

fn hidden(s: &Session, d: &str) -> bool {
    part(s, d).unwrap().symbol.pins.iter().find(|p| p.number == "1").unwrap().hidden
}

pub(super) fn value(s: &Session, d: &str) -> String {
    coppercraft_model::param(&part(s, d).unwrap().params, "Value").unwrap().to_string()
}

pub(super) fn labels(s: &Session) -> Vec<String> {
    s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::NetLabel(l) = &i.kind { Some(l.text.clone()) } else { None }).collect()
}

/// Give a part another value, as Altium would.
pub(super) fn revalue(doc: &mut SchDoc, d: &str, value: &str) {
    let owner = doc.objects().iter().find(|r| r.get_str("RECORD").as_deref() == Some("34") && r.get_str("TEXT").as_deref() == Some(d)).unwrap().get_str("OWNERINDEX");
    doc.objects_mut().iter_mut().find(|r| r.get_str("NAME").as_deref() == Some("Value") && r.get_str("OWNERINDEX") == owner).unwrap().set("TEXT", value);
}

/// A design with `here` done in it, sent to Altium.
fn sent(name: &str, here: impl FnOnce(&mut Session)) -> (Session, PathBuf) {
    let (mut s, dir) = begun(name);
    here(&mut s);
    run(&mut s, UPDATE, json!({}));
    sent_back(&mut s, &dir);
    (s, dir)
}

/// A pin hidden or shown here is so in the file, and a part drawn like another there has its own.
#[test]
fn hidden_pins_go_into_the_file() {
    let (mut s, dir) = begun("hidden");
    hide(&mut s, "R1", true);
    res(&mut s, 0, "R9", 1000, 6000);
    let (back, warnings) = sent_back(&mut s, &dir);
    assert_eq!((hidden(&back, "R1"), hidden(&back, "R9"), hidden(&back, "R3")), (true, false, false), "{warnings}");
    assert!(!warnings.contains("R1"), "{warnings}");
    over_the_originals(&dir);
    let mut s = opened(&dir);
    hide(&mut s, "R1", false);
    let (back, _) = sent_back(&mut s, &dir);
    assert!(!hidden(&back, "R1"));
    _ = std::fs::remove_dir_all(dir);
}

/// What was changed here, sent, and changed again in Altium is Altium's, once it is known that the
/// files come from that export; until then it is asked and nothing is loaded.
#[test]
fn what_was_sent_and_changed_again_there_is_altiums() {
    type Here = fn(&mut Session);
    type There = fn(&mut SchDoc);
    type Is = fn(&Session) -> bool;
    let cases: [(&str, Here, There, Here, Is); 4] = [
        ("label", |s| super::label(s, 0, 500, 6000, "MINE"), |d| relabel(d, "MINE", "THEIRS"), |_| (), |s| { let l = labels(s); l.contains(&"THEIRS".into()) && !l.contains(&"MINE".into()) }),
        ("value", |s| set(s, "R1", "Value", "22k"), |d| revalue(d, "R1", "25M"), |_| (), |s| value(s, "R1") == "25M"),
        ("new", |s| { res(s, 0, "R9", 1000, 6000); replace(s, "R9", "RES-1206") }, |d| revalue(d, "R9", "25M"), |_| (), |s| value(s, "R9") == "25M" && part(s, "R9").unwrap().lib_ref == "RES-1206"),
        // Shown again here after it was sent hidden: not hidden by Altium.
        ("pin", |s| { hide(s, "R1", true); ["R2", "R3", "R4"].iter().for_each(|d| set(s, d, "Value", "22k")) }, |d| ["R2", "R3", "R4"].iter().for_each(|r| revalue(d, r, "25M")), |s| hide(s, "R1", false), |s| !hidden(s, "R1") && value(s, "R3") == "25M"),
    ];
    for (name, here, there, after, is) in cases {
        for seen in [false, true] {
            let (mut s, dir) = sent(name, here);
            over_the_originals(&dir);
            if seen {
                assert_eq!(run(&mut s, "project.altium_changes", json!({}))["state"], "changed", "{name}");
            }
            in_altium(&dir, there);
            after(&mut s);
            let was = s.project.clone();
            let known = s.run("project.reload_altium", json!({"keep": true}));
            if let Err(e) = &known {
                assert!(!seen && e.to_string().contains("from_export") && s.project == was, "{name}: {e}");
                run(&mut s, "project.reload_altium", json!({"keep": true, "from_export": true}));
            }
            assert!(is(&s), "{name}, seen: {seen}, asked: {}", known.is_err());
            no_id_twice(&s, name);
            _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Only the sheet was put with Altium's files: what is new on the board was not deleted there.
#[test]
fn what_was_not_put_there_is_not_gone() {
    let (mut s, dir) = sent("half", |s| {
        super::label(s, 0, 500, 6000, "MINE");
        run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["100mil", "1200mil"], ["200mil", "1200mil"]], "width": "10mil"}));
    });
    let tracks = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count();
    let was = tracks(&s);
    std::fs::copy(dir.join("out/Main.SchDoc"), dir.join("altium/Main.SchDoc")).unwrap();
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    run(&mut s, "project.reload_altium", json!({"keep": true}));
    assert_eq!((tracks(&s), value(&s, "R1"), labels(&s).iter().filter(|l| *l == "MINE").count()), (was, "25M".into(), 1));
    _ = std::fs::remove_dir_all(dir);
}
