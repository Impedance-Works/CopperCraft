//! Saved, edited further, sent, and closed without a save: the design is what was saved, and what
//! was sent over it is Altium's then.

use super::*;
use super::named::{begun, find, on_sheet, send};
use super::rounds::{in_altium, labels, revalue, set, value};
use coppercraft_model::{pcb, sch};

const RELOAD: &str = "project.reload_altium";

fn open_file(dir: &std::path::Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(dir.join("kept"));
    run(&mut s, "project.open", json!({"path": dir.join("one/S.ccprj")}));
    s
}

/// The design with only what `saved` did, after what `sent` did went to Altium too. There somebody
/// gave R1 another value.
fn lost(name: &str, saved: impl FnOnce(&mut Session), sent: impl FnOnce(&mut Session)) -> (Session, PathBuf) {
    let (mut s, dir) = begun(name);
    saved(&mut s);
    run(&mut s, UPDATE, json!({}));
    run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
    sent(&mut s);
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    (open_file(&dir), dir)
}

/// Load it, and look at it with `is`: here, and in what the next export writes.
fn loaded(mut s: Session, dir: &std::path::Path, is: impl Fn(&Session, &str)) {
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!(value(&s, "R1"), "25M");
    is(&s, "here");
    send(&mut s, dir);
    is(&opened(dir), "in the next export");
    _ = std::fs::remove_dir_all(dir);
}

fn replace(s: &mut Session, des: &str, part: &str) {
    run(s, "sch.component.replace", json!({"designator": des, "part": part, "connections": "leave"}));
}

fn footprints(s: &Session, des: &str) -> [String; 2] {
    let sheet = part(s, des).unwrap().footprints[0].clone();
    [sheet, s.project.boards[0].components.iter().find(|c| c.designator == des).unwrap().footprint.name.clone()]
}

#[test]
fn a_part_replaced_again_is_the_one_that_was_sent() {
    let (s, dir) = lost("again", |s| replace(s, "R2", "RES-0805"), |s| replace(s, "R2", "RES-1206"));
    assert!(footprints(&s, "R2")[0].contains("0805"));
    loaded(s, &dir, |s, at| assert!(footprints(s, "R2").iter().all(|f| f.contains("1206")), "{at}: {:?}", footprints(s, "R2")));
}

#[test]
fn a_new_part_and_track_are_as_they_were_sent() {
    let tracks = |s: &Session| s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Track { a, .. } = &i.kind { Some(((a.x as f64 / 25_400.0).round() as i64, (a.y as f64 / 25_400.0).round() as i64)) } else { None }).collect::<Vec<_>>();
    let (s, dir) = lost("new-changed", |s| {
        res(s, 0, "R9", 1000, 6000);
        run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["500mil", "1200mil"], ["600mil", "1200mil"]], "width": "10mil"}));
    }, |s| {
        set(s, "R9", "Value", "33k");
        let id = s.project.boards[0].items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { .. })).unwrap().id;
        run(s, "edit.move", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": "100mil", "dy": 0}));
    });
    assert_eq!((value(&s, "R9").as_str(), tracks(&s)), ("10k", vec![(500, 1200)]));
    loaded(s, &dir, |s, at| assert_eq!((value(s, "R9").as_str(), tracks(s)), ("33k", vec![(600, 1200)]), "{at}"));
}

/// Back at what the import had: that is what was sent last, and not a change made here after it.
/// When nothing else was sent, the files do not say that they come from the export: then what was
/// saved stays, that is said, and the answer is taken.
#[test]
fn what_was_put_back_before_it_was_sent_is_back() {
    let sck = |s: &Session| labels(s).iter().filter(|l| *l == "SCK").count();
    for more in [true, false] {
        let (mut s, dir) = lost("put-back", |s| {
            set(s, "R2", "Value", "22k");
            let id = find(s, |k| matches!(k, sch::Kind::NetLabel(l) if l.text == "SCK"));
            run(s, "edit.delete", json!({"items": on_sheet(id)}));
        }, |s| {
            set(s, "R2", "Value", "10k");
            super::label(s, 0, 1300, 1000, "SCK");
            if more { super::label(s, 0, 500, 6000, "MINE") }
        });
        assert_eq!((value(&s, "R2").as_str(), sck(&s)), ("22k", 0));
        if !more {
            let r = run(&mut s, RELOAD, json!({"keep": true}));
            assert!(r["warnings"].to_string().contains("from_export"), "{r}");
            assert_eq!((value(&s, "R2").as_str(), sck(&s), value(&s, "R1").as_str()), ("22k", 0, "25M"));
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
            assert_eq!((value(&s, "R2").as_str(), sck(&s), value(&s, "R1").as_str()), ("10k", 1, "25M"));
            _ = std::fs::remove_dir_all(dir);
            continue;
        }
        loaded(s, &dir, |s, at| assert_eq!((value(s, "R2").as_str(), sck(s)), ("10k", 1), "{at}"));
    }
}

/// Altium's sheets hold no lock, so neither a part that was sent otherwise nor one that was
/// replaced is unlocked by a load.
#[test]
fn a_saved_lock_stays() {
    for replaced in [false, true] {
        let lock = |s: &mut Session| {
            if replaced { replace(s, "R2", "RES-0805") }
            let id = find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R2"));
            run(s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "locked", "value": true}));
        };
        let (s, dir) = lost("lock", lock, |s| { run(s, "sch.component.set_pin", json!({"designator": "R2", "pin": "1", "hidden": true})); });
        let hidden = |s: &Session| part(s, "R2").unwrap().symbol.pins.iter().filter(|p| p.hidden).count();
        assert_eq!(hidden(&s), 0);
        let mut s = s;
        run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!((part(&s, "R2").unwrap().attrs.locked, hidden(&s)), (true, 1), "replaced: {replaced}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// Saved locked and unlocked before it was sent: Altium's sheets hold no lock, so the saved lock stays.
#[test]
fn a_saved_lock_stays_when_the_part_was_unlocked_before_it_was_sent() {
    let lock = |s: &mut Session, yes: bool| {
        let id = find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R2"));
        run(s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "locked", "value": yes}));
    };
    let (mut s, dir) = lost("unlock-sent", |s| lock(s, true), |s| lock(s, false));
    assert!(part(&s, "R2").unwrap().attrs.locked);
    run(&mut s, RELOAD, json!({"keep": true}));
    assert!(part(&s, "R2").unwrap().attrs.locked, "{:?}", part(&s, "R2"));
    _ = std::fs::remove_dir_all(dir);
}

/// A part that was replaced has its pads before its lines here, and after them in the file. Its pads
/// were on other nets when it was sent.
#[test]
fn the_nets_of_a_replaced_part_are_found_whatever_the_order() {
    let pads = |s: &Session| {
        let b = &s.project.boards[0];
        let c = b.components.iter().find(|c| c.designator == "R3").unwrap();
        let mut out: Vec<_> = c.footprint.items.iter().filter(|i| i.net.is_some() || matches!(i.kind, pcb::Kind::Pad(_))).map(|i| (matches!(i.kind, pcb::Kind::Pad(_)), i.net.and_then(|n| b.net_name(n)).map(str::to_string))).collect();
        out.sort();
        out
    };
    let mut was = vec![];
    let (s, dir) = lost("pad-order", |s| replace(s, "R3", "RES-0805"), |s| {
        was = pads(s);
        let id = s.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::Wire { .. })).nth(1).unwrap().id;
        run(s, "edit.delete", json!({"items": on_sheet(id)}));
        run(s, "pcb.component.place", json!({"board": 0, "designator": "R3", "at": ["400mil", "1400mil"], "bottom": true}));
    });
    assert_eq!(pads(&s), was);
    loaded(s, &dir, |s, at| {
        assert!(pads(s) != was && pads(s).len() == 2 && pads(s).iter().all(|p| p.0), "{at}: {:?}", pads(s));
        assert!(s.project.boards[0].components.iter().find(|c| c.designator == "R3").unwrap().placement.mirror, "{at}");
    });
}

/// What is changed again after it was opened is a change here, and the other one is Altium's.
#[test]
fn what_is_changed_again_after_that_is_a_clash() {
    let (mut s, dir) = lost("changed-again", |s| set(s, "R2", "Value", "22k"), |s| set(s, "R2", "Value", "33k"));
    set(&mut s, "R2", "Value", "47k");
    let was = s.project.clone();
    let e = s.run(RELOAD, json!({"keep": true})).map(|r| panic!("{r}")).unwrap_err().to_string();
    assert!(e.contains("R2") && !e.contains("fault in CopperCraft") && s.project == was, "{e}");
    _ = std::fs::remove_dir_all(dir);
}

/// Saved and changed here after it was sent, and again in Altium: what was sent is known, so only
/// what both changed is a clash.
#[test]
fn what_was_saved_sent_and_changed_there_comes_in() {
    let (mut s, dir) = begun("saved-sent");
    run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
    set(&mut s, "R2", "Value", "22k");
    send(&mut s, &dir);
    run(&mut s, "project.save", json!({}));
    let mut s = open_file(&dir);
    set(&mut s, "R3", "Value", "47k");
    in_altium(&dir, |d| revalue(d, "R2", "25M"));
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!((value(&s, "R2").as_str(), value(&s, "R3").as_str()), ("25M", "47k"));
    _ = std::fs::remove_dir_all(dir);
}

/// A rectangle that was turned, a fill that was mirrored and a part that was mirrored have their
/// corners the other way round here and not in the files. They are still the ones that were saved.
#[test]
fn what_was_turned_before_it_was_sent_is_turned() {
    let on_board = |s: &Session| s.project.boards[0].items.iter().rev().find(|i| matches!(i.kind, pcb::Kind::Fill { .. })).unwrap().id;
    let rect = |s: &Session| s.project.sheets[0].items.iter().rev().find_map(|i| if let sch::Kind::Shape(sch::Shape::Rect { a, b, .. }) = &i.kind { Some((i.id, (a.x - b.x).abs(), (a.y - b.y).abs())) } else { None }).unwrap();
    let part = |s: &Session| find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R3"));
    let (s, dir) = lost("turned", |s| {
        run(s, "sch.place.drawing_tools.rectangle", json!({"sheet": 0, "a": ["5800mil", "5300mil"], "b": ["6000mil", "5600mil"]}));
        run(s, "pcb.place.fill", json!({"board": 0, "layer": "top", "a": ["1500mil", "2360mil"], "b": ["1600mil", "2390mil"]}));
        run(s, "sch.place.directives.compile_mask", json!({"sheet": 0, "a": ["7800mil", "6800mil"], "b": ["8000mil", "7100mil"]}));
        replace(s, "R3", "RES-0805");
    }, |s| {
        let mask = find(s, |k| matches!(k, sch::Kind::CompileMask { .. }));
        run(s, "edit.rotate", json!({"angle": 90, "items": on_sheet(mask)}));
        run(s, "edit.rotate", json!({"angle": 90, "items": on_sheet(rect(s).0)}));
        run(s, "edit.mirror", json!({"axis": "x", "items": [{"in": "board", "board": 0, "id": on_board(s)}]}));
        run(s, "edit.mirror", json!({"axis": "x", "items": on_sheet(part(s))}));
    });
    assert!(rect(&s).1 < rect(&s).2);
    let (items, mirrored) = ((s.project.sheets[0].items.len(), s.project.boards[0].items.len()), |s: &Session| s.project.sch_components().find(|c| c.1.designator == "R3").unwrap().1.placement.mirror);
    assert!(!mirrored(&s));
    loaded(s, &dir, |s, at| {
        assert!(rect(s).1 > rect(s).2 && mirrored(s), "{at}");
        assert!(s.project.sheets[0].items.iter().any(|i| matches!(i.kind, sch::Kind::CompileMask { a, b } if (a.x - b.x).abs() > (a.y - b.y).abs())), "{at}");
        assert_eq!((s.project.sheets[0].items.len(), s.project.boards[0].items.len()), items, "{at}: nothing is there twice");
    });
}

/// Altium's sheets keep a compile mask that was deleted here, and the export says so. It is still
/// there, so the saved design keeps it too.
#[test]
fn what_the_export_left_in_the_files_is_not_gone() {
    let masks = |s: &Session| s.project.sheets[0].items.iter().filter(|i| matches!(i.kind, sch::Kind::CompileMask { .. })).map(|i| i.id).collect::<Vec<_>>();
    let (mut s, dir) = begun("mask");
    run(&mut s, "sch.place.directives.compile_mask", json!({"sheet": 0, "a": ["7800mil", "6800mil"], "b": ["8000mil", "7100mil"]}));
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R2", "7M"));
    run(&mut s, RELOAD, json!({"keep": true}));
    run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
    let was = masks(&s);
    run(&mut s, "edit.delete", json!({"items": on_sheet(was[0])}));
    set(&mut s, "R3", "Value", "8M");
    assert!(send(&mut s, &dir).contains("compile masks"));
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    let s = open_file(&dir);
    assert_eq!(masks(&s), was);
    loaded(s, &dir, |s, at| assert_eq!((value(s, "R3").as_str(), masks(s).len()), ("8M", 1), "{at}"));
}

/// A part that was deleted and sent, but not saved, is deleted in Altium. What the saved design has
/// a variant say of it is no edit made here, also when the project file was edited there.
#[test]
fn what_a_variant_said_of_a_lost_part_is_no_clash() {
    let (s, dir) = lost("variant-lost", |s| {
        run(s, "project.variant.set_param", json!({"designator": "R3", "name": "Value", "value": "3R", "variant": "Lite"}));
        run(s, "project.variant.fit", json!({"designators": ["R3"], "fitted": false, "variant": "Lite"}));
    }, |s| {
        let id = find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R3"));
        run(s, "edit.delete", json!({"items": on_sheet(id)}));
        for x in [1400, 1500] {
            label(s, 0, x, 1000, "SCK");
        }
    });
    super::named::there(&dir, |a| _ = run(a, "project.variant.set_param", json!({"designator": "R1", "name": "Value", "value": "2R", "variant": "Lite"})));
    loaded(s, &dir, |s, at| assert!(part(s, "R3").is_none(), "{at}"));
}

/// A value on a sheet that is used twice, sent and not saved, and then taken away in Altium: the
/// parts on the board have it from the sheet, and their file does not hold it.
#[test]
fn a_lost_value_on_a_sheet_used_twice_is_no_clash() {
    let set = |s: &mut Session, v: &str| _ = run(s, "sch.component.set_param", json!({"designator": "R6", "name": "Tolerance", "value": v, "visible": false}));
    let (mut s, dir) = begun("channel-lost");
    set(&mut s, "7%");
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "24M"));
    run(&mut s, RELOAD, json!({"keep": true}));
    run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
    set(&mut s, "11%");
    for x in [2600, 2700, 2750] {
        label(&mut s, 1, x, 2000, "MID_P");
    }
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    super::named::there(&dir, |a| _ = run(a, "sch.component.remove_param", json!({"designator": "R6", "name": "Tolerance"})));
    loaded(open_file(&dir), &dir, |s, at| assert_eq!(coppercraft_model::param(&part(s, "R6").unwrap().params, "Tolerance"), None, "{at}"));
}

/// A part placed here, saved, replaced and only then sent.
#[test]
fn a_new_part_that_was_replaced_before_it_was_sent_is_no_clash() {
    let (s, dir) = lost("new-replaced", |s| _ = run(s, "sch.place.part", json!({"at": ["2000mil", "8300mil"], "designator": "X11", "part": "LED-0603", "sheet": 0, "value": "11k"})), |s| replace(s, "X11", "RES-0805"));
    loaded(s, &dir, |s, at| assert_eq!(footprints(s, "X11"), ["R_0805_2012Metric"; 2], "{at}"));
}

/// Altium's file holds no thickness of a paste layer. The one that was saved is not gone when
/// another was sent.
#[test]
fn a_saved_value_that_the_file_does_not_hold_stays() {
    let set = |s: &mut Session, t: &str| _ = run(s, "pcb.stackup.layer", json!({"board": 0, "layer": 1, "thickness": t}));
    let (mut s, dir) = lost("paste", |s| set(s, "1.3mm"), |s| {
        set(s, "1.2mm");
        // Enough for its file to be known as the one that was sent.
        for y in ["1200mil", "1300mil"] {
            run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["500mil", y], ["600mil", y]], "width": "10mil"}));
        }
    });
    let was = s.project.boards[0].stack.clone();
    run(&mut s, RELOAD, json!({"keep": true}));
    assert_eq!(s.project.boards[0].stack, was);
    _ = std::fs::remove_dir_all(dir);
}

/// The file's list of what a part shows is one of all its texts, so one that was sent for the first
/// time comes with it, shown or not.
#[test]
fn a_new_parameter_of_a_part_is_shown_as_it_was_sent() {
    for shown in [true, false] {
        let (s, dir) = lost("shown-part", |s| res(s, 0, "X18", 2000, 8400), |s| _ = run(s, "sch.component.set_param", json!({"designator": "X18", "name": "Tolerance", "value": "23%", "visible": shown})));
        loaded(s, &dir, |s, at| {
            let p = part(s, "X18").unwrap();
            assert_eq!(coppercraft_model::param(&p.params, "Tolerance"), Some("23%"), "{at}");
            assert_eq!(p.shown.as_ref().is_some_and(|l| l.iter().any(|t| t.name == "Tolerance")), shown, "{at}: {:?}", p.shown);
        });
    }
}
