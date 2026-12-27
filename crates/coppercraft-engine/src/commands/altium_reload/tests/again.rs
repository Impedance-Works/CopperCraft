//! What is made here, taken to Altium, changed there and loaded again.

use super::*;

fn via(s: &mut Session, x: &str) {
    s.run("pcb.place.via", json!({"board": 0, "at": [x, "20.000001mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
}

/// How many objects of each kind the board and the sheet have.
fn count(s: &Session) -> std::collections::BTreeMap<&'static str, usize> {
    let mut n = std::collections::BTreeMap::new();
    s.project.boards[0].items.iter().for_each(|i| *n.entry(coppercraft_vcs::pcb_object(&i.kind)).or_insert(0) += 1);
    s.project.sheets[0].items.iter().for_each(|i| *n.entry(coppercraft_vcs::sch_object(&i.kind)).or_insert(0) += 1);
    n
}

/// Move the last object of the board that `is` one, as a drag in Altium does.
fn drag(s: &mut Session, is: fn(&Kind) -> bool) {
    let i = s.project.boards[0].items.iter_mut().rfind(|i| is(&i.kind)).unwrap();
    match &mut i.kind {
        Kind::Via(v) => v.at.x += 3_000_000,
        Kind::Track { a, b, .. } => { a.y += 3_000_000; b.y += 3_000_000; }
        Kind::Text(t) => t.at.x += 3_000_000,
        k => panic!("{k:?}"),
    }
}

/// A via, a track and a text made here and moved in Altium are still one each.
#[test]
fn what_altium_moved_is_not_doubled() {
    let b = Bench::new("again-moved");
    let mut s = b.open();
    via(&mut s, "50.123456mm");
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["40mm", "20mm"], ["45mm", "20mm"]], "width": "0.2mm"})).unwrap();
    s.run("pcb.place.text", json!({"board": 0, "at": ["2mm", "2mm"], "text": "REV A", "layer": "top_silk", "height": "1mm"})).unwrap();
    let was = count(&s);
    b.to_altium(&mut s, false);
    // The app sees the files as they were put there; Altium saves later.
    changes(&mut s);
    b.in_altium(|s| {
        drag(s, |k| matches!(k, Kind::Via(_)));
        drag(s, |k| matches!(k, Kind::Track { .. }));
        drag(s, |k| matches!(k, Kind::Text(_)));
    });
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(count(&s), was, "{r:#}");
    assert!(s.project.boards[0].items.iter().any(|i| matches!(&i.kind, Kind::Via(v) if (v.at.x - 53_123_456).abs() < 10)));
}

/// After a new sheet was kept, the next change in Altium loads like any other.
#[test]
fn a_new_sheet_that_was_kept_is_no_other_version() {
    let b = Bench::new("again-sheet");
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R9"})).unwrap();
    b.to_altium(&mut s, true);
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(s.project.sheets.len(), 2);
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["why"]), (&json!(true), &Value::Null), "{r:#}");
}

/// With nothing edited since the last load, nothing was changed here.
#[test]
fn what_the_trip_moved_is_no_change_here() {
    for new_files in [false, true] {
        let b = Bench::new(if new_files { "again-quiet-new" } else { "again-quiet" });
        let mut s = b.open();
        via(&mut s, "50.123456mm");
        // One covered on both sides, one on the bottom only: Altium has each with a mask of its own.
        via(&mut s, "52.123456mm");
        if let Kind::Via(v) = &mut s.project.boards[0].items.last_mut().unwrap().kind {
            v.mask.open.top = true;
        }
        s.run("pcb.place.footprint", json!({"board": 0, "part": "CAP-0805", "at": ["40.123456mm", "35.000001mm"], "designator": "C9", "rotation": 37.3, "bottom": true})).unwrap();
        if new_files {
            // Not written into a sheet that has no text to copy the look of, as the export says.
            s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "text": "Power input"})).unwrap();
        }
        b.to_altium(&mut s, new_files);
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let r = changes(&mut s);
        assert_eq!(r["here"], json!([]), "new files: {new_files}: {r:#}");
        s.run("project.reload_altium", json!({})).unwrap();
    }
}

/// A sheet taken out of the project in Altium is named, before and after the load.
#[test]
fn a_sheet_removed_in_altium_is_named() {
    let b = Bench::new("again-gone");
    let mut s = crate::session();
    s.run("project.import_altium", json!({"path": b.prj})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R9"})).unwrap();
    b.to_altium(&mut s, true);
    let mut s = b.open();
    assert_eq!(s.project.sheets.len(), 2);
    let text = std::fs::read_to_string(&b.prj).unwrap();
    let parts: Vec<&str> = text.split_inclusive('\n').collect();
    let at = parts.iter().position(|l| l.contains("DocumentPath=Power.SchDoc")).unwrap();
    let from = (0..=at).rev().find(|k| parts[*k].starts_with('[')).unwrap();
    let to = (at..parts.len()).find(|k| parts[*k].starts_with('[')).unwrap_or(parts.len());
    std::fs::write(&b.prj, [&parts[..from], &parts[to..]].concat().concat()).unwrap();
    std::fs::remove_file(b.prj.with_file_name("Power.SchDoc")).unwrap();
    let named = |v: &Value| v.as_array().unwrap().iter().any(|x| x.as_str().unwrap().contains("sheet Power removed"));
    let r = changes(&mut s);
    assert!(named(&r["theirs"]), "{r:#}");
    let r = s.run("project.reload_altium", json!({"keep": false})).unwrap();
    assert!(named(&r["loaded"]) && s.project.sheets.len() == 1, "{r:#}");
}

/// A file that is only gone from its folder is refused by name while the project still lists it,
/// however the project file itself has changed, and nothing here is lost.
#[test]
fn a_missing_file_the_project_still_lists_is_refused() {
    for (k, (gone, listed)) in [("Board.PcbDoc", "Board.PcbDoc"), ("Main.SchDoc", "Main.SchDoc"), ("Main.SchDoc", ".\\MAIN.SCHDOC")].into_iter().enumerate() {
        let b = Bench::new(&format!("again-lost{k}"));
        let mut s = b.open();
        let was = s.project.clone();
        b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        let text = std::fs::read_to_string(&b.prj).unwrap();
        assert!(text.contains(&format!("DocumentPath={gone}")), "{text}");
        std::fs::write(&b.prj, text.replace(&format!("DocumentPath={gone}"), &format!("DocumentPath={listed}")) + "\r\n[Parameter1]\r\nName=Rev\r\nValue=B\r\n").unwrap();
        std::fs::remove_file(b.prj.with_file_name(gone)).unwrap();
        let r = changes(&mut s);
        let why = r["why"].as_str().unwrap_or_default();
        assert!(r["state"] == "missing" && why.contains(gone) && why.contains("put it back"), "{r:#}");
        for a in [json!({}), json!({"keep": true}), json!({"keep": false})] {
            let e = s.run("project.reload_altium", a).unwrap_err().to_string();
            assert!(e.contains(gone) && e.contains("put it back"), "{e}");
        }
        assert!(s.project == was, "{gone}: something changed");
    }
}

/// What Altium removed is removed, and what was only exported to a folder stays.
#[test]
fn an_export_counts_only_when_altium_got_it() {
    for taken in [true, false] {
        let b = Bench::new(if taken { "again-taken" } else { "again-left" });
        let mut s = b.open();
        let was = count(&s);
        via(&mut s, "50.123456mm");
        let with = count(&s);
        if taken {
            b.to_altium(&mut s, false);
            changes(&mut s);
            b.in_altium(|s| {
                let k = s.project.boards[0].items.iter().rposition(|i| matches!(i.kind, Kind::Via(_))).unwrap();
                s.project.boards[0].items.remove(k);
            });
        } else {
            s.run("export.altium", json!({"dir": b.root.join("elsewhere")})).unwrap();
            b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
        }
        let r = changes(&mut s);
        assert_eq!(r["can_keep"], true, "{r:#}");
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        assert_eq!(count(&s), if taken { was } else { with }, "{r:#}");
    }
}

/// A via like the exported one, elsewhere, in files that nobody saw arrive: it is asked, not guessed.
#[test]
fn a_via_that_may_have_been_moved_is_asked_about() {
    for (from, vias) in [(true, 1), (false, 2)] {
        let b = Bench::new(if from { "again-asked-yes" } else { "again-asked-no" });
        let mut s = b.open();
        let was = count(&s).get("via").copied().unwrap_or(0);
        via(&mut s, "50.123456mm");
        b.to_altium(&mut s, false);
        b.in_altium(|s| drag(s, |k| matches!(k, Kind::Via(_))));
        let r = changes(&mut s);
        assert!(r["can_keep"] == false && r["next"].as_str().unwrap().contains("from_export"), "{r:#}");
        let asks = r["asks"].as_array().unwrap();
        assert_eq!(asks.len(), 1, "{r:#}");
        assert_eq!(asks[0]["object"], "Via", "{r:#}");
        assert_eq!(asks[0]["here"], "(50.1235, 20.0) mm", "{r:#}");
        assert_eq!(asks[0]["there"], "(53.1235, 20.0) mm", "{r:#}");
        let before = s.project.clone();
        let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
        assert!(e.contains("from_export") && e.contains("via at (50.1235, 20.0) mm"), "{e}");
        assert_eq!(s.project, before);
        s.run("project.reload_altium", json!({"keep": true, "from_export": from})).unwrap();
        assert_eq!(count(&s)["via"], was + vias);
    }
}

/// The change orders made here are history: loading Altium's version, with or without the changes
/// made here, keeps them.
#[test]
fn change_orders_stay_when_altium_is_loaded() {
    let b = Bench::new("again-orders");
    let mut s = b.open();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["4000mil", "1000mil"], "designator": "R4"})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    let was = s.project.change_orders.clone();
    assert_eq!(was.len(), 1);
    b.in_altium(|s| place(s, "R2", "25mm", "10mm"));
    for keep in [true, false] {
        s.run("project.reload_altium", json!({"keep": keep})).unwrap();
        assert_eq!(s.project.change_orders, was, "keep: {keep}");
        s.run("edit.undo", json!({})).unwrap();
    }
}
