//! A part made here with a Value only is written to Altium with the Value as its comment.

use super::*;

fn r4(s: &Session) -> coppercraft_model::Id {
    let is_r4 = |i: &&coppercraft_model::Shared<coppercraft_model::sch::Item>| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R4");
    s.project.sheets[0].items.iter().find(is_r4).unwrap().id
}

fn on_sheet(s: &mut Session, name: &str, value: &str) {
    let id = r4(s);
    s.run("sch.set_property", json!({"sheet": 0, "id": id, "name": name, "value": value})).unwrap();
}

/// The Comment of R4 on the sheet and on the board, where it has one that says something.
fn comments(s: &Session) -> Vec<String> {
    let sheet = s.project.sheets[0].items.iter().filter_map(|i| match &i.kind {
        coppercraft_model::sch::Kind::Component(c) if c.designator == "R4" => Some(&c.params),
        _ => None,
    });
    let board = s.project.boards[0].components.iter().filter(|c| c.designator == "R4").map(|c| &c.params);
    sheet.chain(board).filter_map(|p| coppercraft_model::param(p, "Comment")).filter(|v| !v.is_empty()).map(str::to_string).collect()
}

/// A design with R4 made here, written to Altium's files and kept.
fn made_here(name: &str, new_files: bool, blank: bool) -> (Bench, Session) {
    let b = Bench::new(&format!("comments-{name}-{new_files}-{blank}"));
    let mut s = b.open();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "1000mil"], "designator": "R4"})).unwrap();
    if blank {
        on_sheet(&mut s, "Comment", "");
    }
    s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "text": "Power input"})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    place(&mut s, "R4", "40mm", "10mm");
    b.to_altium(&mut s, new_files);
    (b, s)
}

/// What is listed under `key` for R4, without what the trip does to any part made here: its
/// designator on the board comes back a hair off.
fn said(r: &Value, key: &str) -> String {
    let lines = r[key].as_array().unwrap().iter().filter_map(Value::as_str).filter(|l| l.starts_with("R4"));
    lines.filter(|l| *l != "R4 moved 0.0 mm, footprint edited").collect::<Vec<_>>().join("; ")
}

#[test]
fn a_value_written_as_the_comment_is_no_change_here() {
    for (new_files, blank) in [(false, false), (false, true), (true, false), (true, true)] {
        let (b, mut s) = made_here("quiet", new_files, blank);
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!((said(&r, "here"), &r["both"]), (String::new(), &json!([])), "{new_files} {blank}: {r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(comments(&s), Vec::<String>::new(), "{new_files} {blank}");
        // A Value edited later has no old comment left beside it.
        on_sheet(&mut s, "Value", "22k");
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        assert_eq!(comments(&s), Vec::<String>::new(), "{new_files} {blank}");
    }
}

#[test]
fn a_comment_or_value_edited_after_the_trip_still_shows() {
    for new_files in [false, true] {
        let (b, mut s) = made_here("typed", new_files, false);
        on_sheet(&mut s, "Comment", "pull-up");
        s.run("pcb.component.set", json!({"board": 0, "designator": "R4", "comment": "pull-up"})).unwrap();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert!(said(&r, "here").contains("pull-up"), "{new_files}: {r:#}");

        let (b, mut s) = made_here("value", new_files, false);
        on_sheet(&mut s, "Value", "22k");
        s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert!(said(&r, "here").contains("22k"), "{new_files}: {r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(comments(&s), Vec::<String>::new(), "{new_files}: {r:#}");

        let (b, mut s) = made_here("there", new_files, false);
        // Loaded once: a part made here and changed in Altium before that is on both sides.
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        b.in_altium(|s| {
            on_sheet(s, "Comment", "4k7");
            s.run("pcb.component.set", json!({"board": 0, "designator": "R4", "comment": "4k7"})).unwrap();
        });
        let r = changes(&mut s);
        assert!(said(&r, "theirs").contains("4k7"), "{new_files}: {r:#}");
        assert_eq!((said(&r, "here"), &r["both"]), (String::new(), &json!([])), "{new_files}: {r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(comments(&s), ["4k7", "4k7"], "{new_files}: {r:#}");
    }
}

/// A Value changed in Altium updates its comment there too: that comment is still the Value, not
/// a comment made on the board.
#[test]
fn a_value_edited_in_altium_leaves_no_comment_behind() {
    for new_files in [false, true] {
        let (b, mut s) = made_here(&format!("value-there-{new_files}"), new_files, false);
        b.in_altium(|s| {
            on_sheet(s, "Value", "22k");
            s.run("pcb.component.set", json!({"board": 0, "designator": "R4", "comment": "22k"})).unwrap();
        });
        let r = changes(&mut s);
        assert!(said(&r, "theirs").contains("22k"), "{new_files}: {r:#}");
        assert_eq!((said(&r, "here"), &r["both"]), (String::new(), &json!([])), "{new_files}: {r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(comments(&s), Vec::<String>::new(), "{new_files}: {r:#}");
    }
}
