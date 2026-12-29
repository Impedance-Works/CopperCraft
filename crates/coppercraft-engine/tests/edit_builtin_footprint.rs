//! Editing a built-in part's footprint from the board: the copy that is saved reaches the parts it
//! is given to (pads and Gerber copper), only those, and is never replaced by a fresh copy.

use coppercraft_engine::Session;
use coppercraft_engine::commands::libupdate::saved_users;
use coppercraft_model::pcb::Kind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("cc-edit-builtin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// R1 and R2 from the sheet, R7 placed on the board only, all RES-0603, saved in `dir`.
fn design(dir: &Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (d, x) in [("R1", "0mil"), ("R2", "1000mil")] {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [x, 0], "designator": d})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    s.run("pcb.place.footprint", json!({"part": "RES-0603", "at": ["30mm", "10mm"], "designator": "R7"})).unwrap();
    for (d, x) in [("R1", "10mm"), ("R2", "20mm")] {
        s.run("pcb.component.place", json!({"board": 0, "designator": d, "at": [x, "10mm"]})).unwrap();
    }
    s.run("project.save", json!({"path": dir.join("d.ccprj")})).unwrap();
    s
}

/// Pad 1's width on the board, in nm.
fn width(s: &Session, d: &str) -> i64 {
    let c = s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap();
    c.footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { (p.name == "1").then_some(p.size.x) } else { None }).unwrap()
}

/// The net name of pad `pad` on component `d` of board 0.
fn pad_net(s: &Session, d: &str, pad: &str) -> Option<String> {
    let b = &s.project.boards[0];
    let c = b.components.iter().find(|c| c.designator == d).unwrap();
    c.footprint.items.iter().find_map(|i| match &i.kind {
        Kind::Pad(p) if p.name == pad => Some(p.net.and_then(|n| b.net_name(n)).map(str::to_string)),
        _ => None,
    }).unwrap_or_else(|| panic!("no pad {pad}"))
}

/// Open RES-0603 for editing, make pad 1 `size` wide, save and close it. Returns part.open's answer.
fn edit(s: &mut Session, size: &str) -> Value {
    let o = s.run("part.open", json!({"part": "RES-0603"})).unwrap();
    let id = o["part"].as_str().unwrap().to_string();
    s.run("part.pad.set", json!({"part": id, "pad": "1", "size": [size, "1mm"]})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("part.close", json!({"part": id})).unwrap();
    o
}

fn copper(s: &mut Session, dir: &Path) -> String {
    let _ = std::fs::remove_dir_all(dir);
    s.run("export.gerbers", json!({"dir": dir})).unwrap();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();
    files.iter().map(|f| std::fs::read_to_string(f).unwrap()).filter(|t| t.contains("TF.FileFunction,Copper,L1,")).collect()
}

fn give(s: &mut Session, ds: &[&str]) -> Value {
    let placed: Vec<Value> = ds.iter().map(|d| json!({"board": 0, "designator": d})).collect();
    s.run("pcb.tools.update_footprint_from_library", json!({"part": "RES-0603-EDIT", "placed": placed})).unwrap()
}

#[test]
fn a_saved_copy_reaches_the_parts_it_is_given_to_and_the_gerbers() {
    let dir = dir("gerber");
    let mut s = design(&dir);
    let (old, before) = (width(&s, "R1"), copper(&mut s, &dir.join("g1")));
    assert!(!before.is_empty(), "a top copper file");
    edit(&mut s, "1.7mm");
    let users: Vec<String> = saved_users(&s, "RES-0603-EDIT").into_iter().map(|(_, d)| d).collect();
    assert_eq!(users, ["R1", "R2", "R7"]);

    let last = s.can_undo().map(str::to_string);
    let r = give(&mut s, &["R1", "R7"]);
    assert_eq!(r["updated"], json!(["R1", "R7"]), "{r}");
    assert_eq!(["R1", "R2", "R7"].map(|d| width(&s, d)), [1_700_000, old, 1_700_000]);
    let after = copper(&mut s, &dir.join("g2"));
    assert!(before != after && !before.contains("1.7") && after.contains("1.7"), "the copper has the new pads");

    // One undo step, which takes the sheet's choice back too.
    s.undo();
    assert_eq!(["R1", "R2", "R7"].map(|d| width(&s, d)), [old; 3]);
    assert_eq!(s.can_undo().map(str::to_string), last);
    s.redo();
    assert_eq!(["R1", "R2", "R7"].map(|d| width(&s, d)), [1_700_000, old, 1_700_000]);

    // Saved and opened again: R2 is still the built-in, and later updates keep each part's own.
    s.run("project.save", json!({})).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": dir.join("d.ccprj")})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"designators": ["R1", "R2"]})).unwrap();
    assert_eq!(["R1", "R2", "R7"].map(|d| width(&s, d)), [1_700_000, old, 1_700_000]);
    // The sheet's update keeps them too (it takes R7, which has no symbol, off the board).
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    assert_eq!(["R1", "R2"].map(|d| width(&s, d)), [1_700_000, old]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editing_the_builtin_again_keeps_the_first_edit() {
    let dir = dir("again");
    let mut s = design(&dir);
    assert_eq!(edit(&mut s, "1.7mm")["copy"], true);
    let kept = |s: &mut Session| {
        let o = s.run("part.open", json!({"part": "RES-0603"})).unwrap();
        assert_eq!((o["part"].as_str(), o["existing_copy_of"].as_str(), o["copy"].as_bool()), (Some("RES-0603-EDIT"), Some("RES-0603"), Some(false)), "{o}");
        let w = s.editing[0].footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { (p.name == "1").then_some(p.size.x) } else { None });
        s.run("part.close", json!({"part": "RES-0603-EDIT"})).unwrap();
        w
    };
    assert_eq!(kept(&mut s), Some(1_700_000));
    // Opened again without saving the project, then after saving it.
    for save in [false, true] {
        if save {
            s.run("project.save", json!({})).unwrap();
        }
        s = coppercraft_engine::session();
        s.run("project.open", json!({"path": dir.join("d.ccprj")})).unwrap();
        assert_eq!(s.part_source("RES-0603"), "Built-in", "the copy's save leaves the built-in alone");
        assert_eq!(kept(&mut s), Some(1_700_000));
    }
    // The second edit reaches a part that has the first, and one still on the built-in.
    give(&mut s, &["R1"]);
    edit(&mut s, "1.9mm");
    assert_eq!(saved_users(&s, "RES-0603-EDIT").len(), 3);
    give(&mut s, &["R1", "R2"]);
    assert_eq!((width(&s, "R1"), width(&s, "R2")), (1_900_000, 1_900_000));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_channel_of_a_repeated_sheet_takes_the_copy_and_other_parts_are_not_offered_it() {
    let dir = dir("channels");
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Channel"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
    // Another part with the same footprint name, which is not RES-0603.
    let mut other = s.library.get("RES-0603").unwrap().clone();
    other.id = "OTHER-R".into();
    s.library.add([other]);
    s.run("sch.place.part", json!({"sheet": 0, "part": "OTHER-R", "at": ["1000mil", "1000mil"], "designator": "R5"})).unwrap();
    for y in ["5000mil", "3000mil"] {
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", y], "child_sheet": "Channel"})).unwrap();
    }
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.update_from_schematic", json!({})).unwrap();
    s.run("project.save", json!({"path": dir.join("d.ccprj")})).unwrap();
    edit(&mut s, "1.7mm");
    let users: Vec<String> = saved_users(&s, "RES-0603-EDIT").into_iter().map(|(_, d)| d).collect();
    assert_eq!(users, ["R1.1", "R1.2"]);
    // The channels share one drawn part, so giving it to one gives it to both.
    let r = give(&mut s, &["R1.1"]);
    assert_eq!(r["updated"], json!(["R1.1", "R1.2"]), "{r}");
    assert_eq!((width(&s, "R1.1"), width(&s, "R1.2")), (1_700_000, 1_700_000));
    assert_ne!(width(&s, "R5"), 1_700_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_renamed_copy_is_still_offered_to_the_parts_it_was_opened_for() {
    let dir = dir("renamed");
    let mut s = design(&dir);
    s.run("part.open", json!({"part": "RES-0603"})).unwrap();
    s.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "size": ["1.7mm", "1mm"]})).unwrap();
    s.run("part.set", json!({"part": "RES-0603-EDIT", "id": "MY-R", "footprint": "MY_R"})).unwrap();
    s.run("part.save", json!({"part": "MY-R"})).unwrap();
    // R7 is on the board only: nothing says it is RES-0603, and its footprint name is another one now.
    let users: Vec<String> = saved_users(&s, "MY-R").into_iter().map(|(_, d)| d).collect();
    assert_eq!(users, ["R1", "R2"]);
    s.run("pcb.tools.update_footprint_from_library", json!({"part": "MY-R", "designators": ["R1"]})).unwrap();
    assert_eq!(width(&s, "R1"), 1_700_000);
    assert!(s.run("pcb.tools.update_footprint_from_library", json!({"part": "NOPE", "designators": ["R1"]})).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unambiguous_pad_rename_keeps_the_pad_net() {
    let dir = dir("pad-rename-net");
    let mut s = design(&dir);
    s.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["IN", "OUT"], "pads": {"R1.1": "IN", "R1.2": "OUT"}})).unwrap();
    let id = s.run("part.open", json!({"part": "RES-0603"})).unwrap()["part"].as_str().unwrap().to_string();
    s.run("part.pad.set", json!({"part": id, "pad": "1", "name": "A"})).unwrap();
    s.run("part.pin.set", json!({"part": id, "pin": "1", "number": "A"})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("part.close", json!({"part": id})).unwrap();
    s.run("sch.component.replace", json!({"designators": ["R1"], "part": id, "pins": {"1": "A"}})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1"], "part": id})).unwrap();
    assert_eq!((pad_net(&s, "R1", "A"), pad_net(&s, "R1", "2")), (Some("IN".to_string()), Some("OUT".to_string())));
    s.undo();
    assert_eq!((pad_net(&s, "R1", "1"), pad_net(&s, "R1", "2")), (Some("IN".to_string()), Some("OUT".to_string())));
    s.redo();
    assert_eq!((pad_net(&s, "R1", "A"), pad_net(&s, "R1", "2")), (Some("IN".to_string()), Some("OUT".to_string())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_ambiguous_pad_rename_does_not_guess_the_net() {
    let dir = dir("pad-rename-ambiguous");
    let mut s = design(&dir);
    s.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["IN", "OUT"], "pads": {"R1.1": "IN", "R1.2": "OUT"}})).unwrap();
    let (at, size) = {
        let c = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
        c.footprint.items.iter().find_map(|i| match &i.kind {
            Kind::Pad(p) if p.name == "1" => Some((p.at, p.size)),
            _ => None,
        }).unwrap()
    };
    let id = s.run("part.open", json!({"part": "RES-0603"})).unwrap()["part"].as_str().unwrap().to_string();
    s.run("part.pad.remove", json!({"part": id, "pad": "1"})).unwrap();
    // Two new pads in the old pad 1's place match it equally, so neither is proved to be its rename.
    for name in ["A", "B"] {
        s.run("part.pad.add", json!({"part": id, "name": name, "at": [at.x, at.y], "size": [size.x, size.y]})).unwrap();
    }
    s.run("part.pin.set", json!({"part": id, "pin": "1", "number": "A"})).unwrap();
    s.run("part.pin.add", json!({"part": id, "at": [0, 0], "side": "right", "number": "B"})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("part.close", json!({"part": id})).unwrap();
    s.run("sch.component.replace", json!({"designators": ["R1"], "part": id, "pins": {"1": "A"}})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1"], "part": id})).unwrap();
    assert_eq!((pad_net(&s, "R1", "A"), pad_net(&s, "R1", "B"), pad_net(&s, "R1", "2")), (None, None, Some("OUT".to_string())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_reused_pad_id_with_new_geometry_does_not_carry_the_net() {
    let dir = dir("pad-rename-geometry");
    let mut s = design(&dir);
    s.run("pcb.design.netlist.edit_nets", json!({"board": 0, "add": ["IN", "OUT"], "pads": {"R1.1": "IN", "R1.2": "OUT"}})).unwrap();
    let id = s.run("part.open", json!({"part": "RES-0603"})).unwrap()["part"].as_str().unwrap().to_string();
    // The same footprint item id, renamed and with another size: the net must not follow by id alone.
    s.run("part.pad.set", json!({"part": id, "pad": "1", "name": "A", "size": ["1.7mm", "1.2mm"]})).unwrap();
    s.run("part.pin.set", json!({"part": id, "pin": "1", "number": "A"})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("part.close", json!({"part": id})).unwrap();
    s.run("sch.component.replace", json!({"designators": ["R1"], "part": id, "pins": {"1": "A"}})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1"], "part": id})).unwrap();
    assert_eq!((pad_net(&s, "R1", "A"), pad_net(&s, "R1", "2")), (None, Some("OUT".to_string())));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn board_updates_never_pass_over_an_edited_copy_in_silence() {
    let dir = dir("silent");
    let mut s = design(&dir);
    let old = width(&s, "R1");
    let warned = |v: &Value, words: &[&str]| v["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str()).any(|w| words.iter().all(|x| w.contains(x)));
    let quiet = s.run("pcb.tools.update_from_pcb_libraries", json!({})).unwrap();
    assert_eq!(quiet["warnings"], json!([]));
    edit(&mut s, "1.7mm");
    // Nobody gave R1 and R2 the copy, so they stay, and every way of updating says how to give it.
    for (id, p) in [("pcb.update_from_schematic", json!({})), ("pcb.tools.update_from_library", json!({"apply": true})), ("pcb.tools.update_from_pcb_libraries", json!({}))] {
        let r = s.run(id, p).unwrap();
        assert!(warned(&r, &["R1, R2", "RES-0603-EDIT", "update_footprint_from_library"]), "{id}: {r}");
        assert_eq!(["R1", "R2"].map(|d| width(&s, d)), [old; 2], "{id}");
    }
    // By `designators`, as the warning says.
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1", "R2"], "part": "RES-0603-EDIT"})).unwrap();
    assert_eq!(["R1", "R2"].map(|d| width(&s, d)), [1_700_000; 2]);
    // From now on a new edit arrives with Update From PCB Libraries; Update PCB says so.
    edit(&mut s, "1.9mm");
    let r = s.run("pcb.update_from_schematic", json!({})).unwrap();
    assert!(warned(&r, &["R1, R2", "update_from_pcb_libraries"]), "{r}");
    let r = s.run("pcb.tools.update_from_pcb_libraries", json!({})).unwrap();
    assert_eq!((&r["updated"], &r["warnings"]), (&json!(["R1", "R2"]), &json!([])));
    assert_eq!(["R1", "R2"].map(|d| width(&s, d)), [1_900_000; 2]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pad 1's width in library file `lib`'s RES-0603-EDIT.
fn saved_width(lib: &Path) -> i64 {
    let parts = coppercraft_parts::cclib::load(lib).unwrap();
    let p = parts.iter().find(|p| p.id == "RES-0603-EDIT").expect("the copy is in the library");
    p.footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { (p.name == "1").then_some(p.size.x) } else { None }).unwrap()
}

#[test]
fn a_part_saved_after_save_as_goes_to_the_new_projects_library() {
    for (command, name) in [("project.save_as", "saveas"), ("project.save", "savepath")] {
        let dir = dir(name);
        std::fs::create_dir_all(dir.join("v2")).unwrap();
        let mut s = design(&dir);
        edit(&mut s, "1.7mm");
        s.run("project.save", json!({})).unwrap();
        // Left open across Save As, as a tab in the app is.
        s.run("part.open", json!({"part": "RES-0603-EDIT"})).unwrap();
        s.run(command, json!({"path": dir.join("v2/d.ccprj")})).unwrap();
        let v1 = std::fs::read(dir.join("d.cclib")).unwrap();
        s.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "size": ["1.9mm", "1mm"]})).unwrap();
        s.run("part.save", json!({"part": "RES-0603-EDIT"})).unwrap();
        assert!(std::fs::read(dir.join("d.cclib")).unwrap() == v1, "{command}: the first project's library is untouched");
        assert_eq!(saved_width(&dir.join("v2/d.cclib")), 1_900_000, "{command}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_part_saved_after_opening_another_project_goes_to_that_projects_library() {
    let (a, b) = (dir("open-a"), dir("open-b"));
    edit(&mut design(&b), "1.5mm");
    let mut s = design(&a);
    edit(&mut s, "1.7mm");
    // A part of the first project kept in a file of its own: the second has one with the same id.
    let own = a.join("own.cclib");
    s.run("part.open", json!({"part": "CAP-0603", "as": "RES-0603-B"})).unwrap();
    s.run("part.save", json!({"part": "RES-0603-B", "path": own})).unwrap();
    s.run("part.close", json!({"part": "RES-0603-B"})).unwrap();
    // A copy with an id of its own: the second project's part of that id is no copy of RES-0603.
    s.run("part.open", json!({"part": "RES-0603", "as": "MYRES"})).unwrap();
    s.run("part.close", json!({"part": "MYRES"})).unwrap();
    let before = [a.join("d.cclib"), own.clone()].map(|f| std::fs::read(f).unwrap());

    s.run("project.open", json!({"path": b.join("d.ccprj")})).unwrap();
    edit(&mut s, "1.9mm");
    for (from, id) in [("CAP-0603", "RES-0603-B"), ("CAP-0603", "MYRES")] {
        s.run("part.open", json!({"part": from, "as": id})).unwrap();
        s.run("part.save", json!({"part": id})).unwrap();
    }
    assert!([a.join("d.cclib"), own].map(|f| std::fs::read(f).unwrap()) == before, "the first project's libraries are untouched");
    assert_eq!(saved_width(&b.join("d.cclib")), 1_900_000);
    let ids: Vec<String> = coppercraft_parts::cclib::load(&b.join("d.cclib")).unwrap().into_iter().map(|p| p.id).collect();
    assert!(["RES-0603-B", "MYRES"].iter().all(|id| ids.iter().any(|i| i == id)), "{ids:?}");
    assert_eq!(saved_users(&s, "MYRES"), [], "a capacitor is not offered to the resistors");
    let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&b));
}

#[test]
fn a_part_opened_from_another_library_file_still_saves_back_there() {
    // Outside the project folder: Save As copies a library inside it, and the part follows (save_as.rs).
    let (dir, team) = (dir("outside"), dir("outside-team"));
    let mut s = design(&dir);
    let file = team.join("team.cclib");
    s.run("part.open", json!({"part": "RES-0603", "as": "TEAM-R"})).unwrap();
    s.run("part.save", json!({"part": "TEAM-R", "path": file})).unwrap();
    s.run("part.close", json!({"part": "TEAM-R"})).unwrap();
    s.run("part.open", json!({"path": file, "part": "TEAM-R"})).unwrap();
    s.run("part.set", json!({"part": "TEAM-R", "value": "47k"})).unwrap();
    std::fs::create_dir_all(dir.join("v2")).unwrap();
    s.run("project.save_as", json!({"path": dir.join("v2/d.ccprj")})).unwrap();
    let r = s.run("part.save", json!({"part": "TEAM-R"})).unwrap();
    assert_eq!(r["path"], json!(file));
    let _ = (std::fs::remove_dir_all(&dir), std::fs::remove_dir_all(&team));
}

#[test]
fn a_part_left_open_does_not_follow_into_the_next_project() {
    let (a, b) = (dir("left-a"), dir("left-b"));
    edit(&mut design(&b), "1.5mm");
    let mut s = design(&a);
    // Saved but not closed, as part.save leaves it.
    s.run("part.open", json!({"part": "RES-0603"})).unwrap();
    s.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "size": ["1.7mm", "1mm"]})).unwrap();
    s.run("part.save", json!({"part": "RES-0603-EDIT"})).unwrap();
    let before = std::fs::read(a.join("d.cclib")).unwrap();

    // An open that fails closes nothing.
    assert!(s.run("project.open", json!({"path": b.join("none.ccprj")})).is_err());
    assert_eq!(s.editing.len(), 1);
    let r = s.run("project.open", json!({"path": b.join("d.ccprj")})).unwrap();
    assert_eq!(r["parts_closed"], json!(["RES-0603-EDIT"]), "{r}");
    s.run("part.open", json!({"part": "RES-0603"})).unwrap();
    let open = s.editing[0].footprint.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { (p.name == "1").then_some(p.size.x) } else { None });
    assert_eq!(open, Some(1_500_000), "the second project's own copy");
    s.run("part.pad.set", json!({"part": "RES-0603-EDIT", "pad": "1", "size": ["1.9mm", "1mm"]})).unwrap();
    s.run("part.save", json!({"part": "RES-0603-EDIT"})).unwrap();
    assert_eq!(saved_width(&b.join("d.cclib")), 1_900_000);
    assert!(std::fs::read(a.join("d.cclib")).unwrap() == before, "the first project's library is untouched");

    let r = s.run("project.new", json!({"name": "Next"})).unwrap();
    assert_eq!((s.editing.len(), &r["parts_closed"]), (0, &json!(["RES-0603-EDIT"])), "{r}");
    let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&b));
}
