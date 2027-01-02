//! Ways in which an edit was lost without a word, each found by the random trips of [`super::wide`].

use super::*;
use super::rounds::{in_altium, relabel, revalue};
use coppercraft_model::{Id, sch};

const RELOAD: &str = "project.reload_altium";

/// The drawn design as it was imported, saved and opened, with a variant.
pub(super) fn begun(name: &str) -> (Session, PathBuf) {
    let (mut s, dir) = drawn(name);
    run(&mut s, "project.variant.add", json!({"name": "Lite"}));
    imported(&mut s, &dir);
    (opened(&dir), dir)
}

/// Send the design and put the files where Altium has them. Gives what the export warned of.
pub(super) fn send(s: &mut Session, dir: &std::path::Path) -> String {
    let warnings = sent_back(s, dir).1;
    over_the_originals(dir);
    warnings
}

/// The files changed in Altium by `change`, as far as our own writer does what Altium would.
pub(super) fn there(dir: &std::path::Path, change: impl FnOnce(&mut Session)) {
    let mut a = coppercraft_engine::session();
    run(&mut a, "project.import_altium", json!({"path": dir.join("altium/S.PrjPcb")}));
    change(&mut a);
    let out = dir.join("edited");
    _ = std::fs::remove_dir_all(&out);
    run(&mut a, "export.altium", json!({"dir": out}));
    for f in std::fs::read_dir(&out).unwrap().map(|f| f.unwrap().path()) {
        std::fs::copy(&f, dir.join("altium").join(f.file_name().unwrap())).unwrap();
    }
}

pub(super) fn find(s: &Session, is: impl Fn(&sch::Kind) -> bool) -> Id {
    s.project.sheets[0].items.iter().find(|i| is(&i.kind)).unwrap().id
}

pub(super) fn on_sheet(id: Id) -> Value {
    json!([{"in": "sheet", "sheet": 0, "id": id}])
}

/// A text placed here has no colour of its own and not a whole number of points. After a trip it
/// can still be turned, and an export where nothing was edited has nothing to say.
#[test]
fn a_text_that_came_back_can_be_edited() {
    let (mut s, dir) = begun("text-again");
    run(&mut s, "sch.place.text", json!({"sheet": 0, "at": ["5000mil", "5000mil"], "text": "Hello"}));
    run(&mut s, "sch.place.drawing_tools.rectangle", json!({"sheet": 0, "a": ["5800mil", "5000mil"], "b": ["6000mil", "5300mil"]}));
    super::label(&mut s, 0, 500, 6000, "MINE");
    send(&mut s, &dir);
    in_altium(&dir, |d| relabel(d, "SCK", "SCLK"));
    run(&mut s, RELOAD, json!({"keep": true}));
    let quiet = send(&mut s, &dir);
    assert!(!quiet.contains("colour") && !quiet.contains("text sizes") && !quiet.contains("label sizes"), "{quiet}");
    let text = |k: &sch::Kind| matches!(k, sch::Kind::Text(t) if t.text == "Hello");
    let id = find(&s, text);
    run(&mut s, "edit.rotate", json!({"angle": 90, "items": on_sheet(id)}));
    let (back, warnings) = sent_back(&mut s, &dir);
    let angle = |s: &Session| s.project.sheets[0].items.iter().find_map(|i| if let sch::Kind::Text(t) = &i.kind && t.text == "Hello" { Some(t.angle) } else { None });
    assert_eq!(angle(&back), angle(&s), "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// Which parameters of a part are shown goes into the file, with where, and is not lost in a load.
#[test]
fn a_shown_parameter_is_shown_in_the_file() {
    let (mut s, dir) = begun("shown");
    let shown = |s: &Session, d: &str| {
        let c = part(s, d).unwrap();
        let mut v: Vec<_> = c.shown.iter().flatten().map(|t| (t.name.clone(), t.at.x / 25_400, t.at.y / 25_400, t.angle, t.show_name)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "1%", "visible": true}));
    run(&mut s, "sch.component.set_param", json!({"designator": "R2", "name": "Value", "value": "10k", "visible": false}));
    let id = find(&s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R3"));
    run(&mut s, "edit.rotate", json!({"angle": 90, "items": on_sheet(id)}));
    run(&mut s, "sch.component.set_param", json!({"designator": "R3", "name": "Tolerance", "value": "5%", "visible": true}));
    let (back, warnings) = sent_back(&mut s, &dir);
    for d in ["R1", "R2", "R3"] {
        assert_eq!(shown(&back, d), shown(&s, d), "{d}: {warnings}");
    }
    assert!(shown(&back, "R1").iter().any(|t| t.0 == "Tolerance") && shown(&back, "R2").iter().all(|t| t.0 != "Value"));
    over_the_originals(&dir);
    // Hidden again.
    let mut s = opened(&dir);
    run(&mut s, "sch.component.set_param", json!({"designator": "R1", "name": "Tolerance", "value": "1%", "visible": false}));
    let (back, _) = sent_back(&mut s, &dir);
    assert!(shown(&back, "R1").iter().all(|t| t.0 != "Tolerance"));
    _ = std::fs::remove_dir_all(dir);
}

/// The new part did not have this value, so its text was shown and empty in the file. With another
/// value and not shown, it is hidden there too.
#[test]
fn a_parameter_of_a_replaced_part_can_be_hidden_again() {
    let (mut s, dir) = begun("shown-replaced");
    let set = |s: &mut Session, v: &str, shown: bool| _ = run(s, "sch.component.set_param", json!({"designator": "R2", "name": "Tolerance", "value": v, "visible": shown}));
    set(&mut s, "2%", true);
    replace(&mut s, "R2", "RES-0603");
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "7M"));
    run(&mut s, RELOAD, json!({"keep": true}));
    set(&mut s, "17%", false);
    let (back, warnings) = sent_back(&mut s, &dir);
    let shown = |s: &Session| part(s, "R2").unwrap().shown.iter().flatten().map(|t| t.name.clone()).collect::<Vec<_>>();
    assert_eq!(shown(&back).contains(&"Tolerance".to_string()), shown(&s).contains(&"Tolerance".to_string()), "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// A net given to a text on the board has no place in what is read back: the export says so.
#[test]
fn the_net_of_a_board_text_is_named() {
    let (mut s, dir) = begun("text-net");
    run(&mut s, "pcb.place.text", json!({"board": 0, "at": ["1200mil", "1200mil"], "height": "1mm", "layer": "top_silk", "text": "B3"}));
    // No command gives a text a net any more, and an older project can have one.
    let b = &mut s.project.boards[0];
    b.nets.push(pcb::Net { name: "ON_TEXT".into() });
    let net = Some(pcb::NetId(b.nets.len() as u32 - 1));
    b.items.iter_mut().find(|i| matches!(&i.kind, pcb::Kind::Text(t) if t.text == "B3")).unwrap().net = net;
    let warnings = send(&mut s, &dir);
    assert!(warnings.contains("the net of text \\\"B3\\\""), "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// What was removed in Altium after an export nobody said was put there is kept and named, and
/// goes once that is said.
#[test]
fn what_may_have_been_removed_there_is_named() {
    let (mut s, dir) = begun("removed-there");
    super::label(&mut s, 0, 500, 6000, "MINE");
    send(&mut s, &dir);
    in_altium(&dir, |d| {
        let k = d.objects().iter().position(|r| r.get_str("TEXT").as_deref() == Some("MINE")).unwrap();
        d.objects_mut()[k].set("TEXT", "SPARE");
        relabel(d, "SPARE", "CLK2");
        revalue(d, "R1", "25M");
    });
    let labels = |s: &Session| s.project.sheets[0].items.iter().filter(|i| matches!(&i.kind, sch::Kind::NetLabel(l) if l.text == "MINE")).count();
    let was = s.project.clone();
    let e = s.run(RELOAD, json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("from_export") && e.contains("MINE"), "{e}");
    assert!(s.project == was);
    run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
    assert_eq!(labels(&s), 0);
    _ = std::fs::remove_dir_all(dir);
}

/// A variant is in the project file. Changed here, sent and changed again in Altium, it is asked
/// about like a value on a sheet, and Altium's is taken once it is said.
#[test]
fn a_variant_sent_and_changed_again_there_is_asked_about() {
    let fit = |s: &mut Session, d: &str| run(s, "project.variant.fit", json!({"designators": [d], "fitted": false, "variant": "Lite"}));
    let (mut s, dir) = begun("variant-again");
    fit(&mut s, "R1");
    send(&mut s, &dir);
    there(&dir, |a| { fit(a, "R2"); });
    let was = s.project.clone();
    let e = s.run(RELOAD, json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("variant Lite") && e.contains("from_export") && s.project == was, "{e}");
    run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
    assert_eq!(s.project.variants.iter().find(|v| v.name == "Lite").unwrap().not_fitted.len(), 2);
    _ = std::fs::remove_dir_all(dir);
}

/// An outline drawn here is a hair off in the file. Changed in Altium after that, it is Altium's.
#[test]
fn an_outline_sent_and_changed_there_is_no_clash() {
    let (mut s, dir) = begun("outline-again");
    let wide = |s: &mut Session, x: &str| run(s, "pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": [x, "41mm"]}));
    wide(&mut s, "63mm");
    send(&mut s, &dir);
    run(&mut s, "project.altium_changes", json!({}));
    if run(&mut s, "project.altium_changes", json!({}))["state"] == "changed" {
        run(&mut s, RELOAD, json!({"keep": true}));
    }
    there(&dir, |a| { wide(a, "67mm"); });
    run(&mut s, RELOAD, json!({"keep": true}));
    let x = s.project.boards[0].outline.iter().map(|e| if let pcb::Edge::Line { a, .. } = e { a.x } else { 0 }).max().unwrap();
    assert!((x - 67_000_000).abs() < 1000, "{x}");
    _ = std::fs::remove_dir_all(dir);
}

/// Of a part that was deleted a variant still says something, which is no change of it.
#[test]
fn a_variant_that_speaks_of_a_deleted_part_is_no_clash() {
    let (mut s, dir) = begun("variant-gone");
    let fit = |s: &mut Session, d: &str| run(s, "project.variant.fit", json!({"designators": [d], "fitted": false, "variant": "Lite"}));
    fit(&mut s, "R1");
    fit(&mut s, "R2");
    send(&mut s, &dir);
    if run(&mut s, "project.altium_changes", json!({}))["state"] == "changed" {
        run(&mut s, RELOAD, json!({"keep": true}));
    }
    delete(&mut s, "R1");
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    there(&dir, |a| { fit(a, "R3"); });
    run(&mut s, RELOAD, json!({"keep": true}));
    let v = s.project.variants.iter().find(|v| v.name == "Lite").unwrap();
    assert!(v.not_fitted.len() >= 2, "{v:?}");
    _ = std::fs::remove_dir_all(dir);
}

/// Two saved copies of one import. What the first sent comes into the second as Altium's, beside
/// what is new there.
#[test]
fn another_copy_of_the_design_takes_what_the_first_sent() {
    let (mut one, dir) = begun("two-copies");
    let mut two = opened(&dir);
    run(&mut one, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["500mil", "1200mil"], ["600mil", "1200mil"]], "width": "10mil"}));
    res(&mut one, 0, "R9", 1000, 6000);
    run(&mut one, UPDATE, json!({}));
    send(&mut one, &dir);
    super::label(&mut two, 0, 500, 7000, "TWO");
    let tracks = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count();
    let had = tracks(&two);
    run(&mut two, RELOAD, json!({"keep": true}));
    assert_eq!(tracks(&two), had + 1);
    assert!(part(&two, "R9").is_some() && two.project.boards[0].components.iter().any(|c| c.designator == "R9"));
    assert!(two.project.sheets[0].items.iter().any(|i| matches!(&i.kind, sch::Kind::NetLabel(l) if l.text == "TWO")));
    _ = std::fs::remove_dir_all(dir);
}

/// Two projects of one import each make an object of one kind, under one id, and the first sends
/// its own. In the second it is new from Altium, beside the second's own, and both go back.
#[test]
fn what_one_project_adds_comes_in_beside_what_another_added() {
    for what in ["track", "arc", "via", "pour", "part", "wire"] {
        let (mut one, dir) = begun(&format!("both-add-{what}"));
        let mut two = opened(&dir);
        let on_sheet = |s: &Session, is: fn(&sch::Kind) -> bool| s.project.sheets[0].items.iter().filter(|i| is(&i.kind)).map(|i| i.id.0).collect::<Vec<_>>();
        let on_board = |s: &Session, is: fn(&pcb::Kind) -> bool| s.project.boards[0].items.iter().filter(|i| is(&i.kind)).map(|i| i.id.0).collect::<Vec<_>>();
        let has = |s: &Session| match what {
            "track" => on_board(s, |k| matches!(k, pcb::Kind::Track { .. })),
            "arc" => on_board(s, |k| matches!(k, pcb::Kind::Arc { .. })),
            "via" => on_board(s, |k| matches!(k, pcb::Kind::Via(_))),
            "pour" => on_board(s, |k| matches!(k, pcb::Kind::Pour(_))),
            "part" => on_sheet(s, |k| matches!(k, sch::Kind::Component(_))),
            _ => on_sheet(s, |k| matches!(k, sch::Kind::Wire { .. })),
        };
        let add = |s: &mut Session, name: &str, x: i64| {
            let was = has(s);
            match what {
                "track" => _ = run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mil(x), mil(1200)], [mil(x + 100), mil(1200)]], "width": "10mil"})),
                "arc" => _ = run(s, "pcb.place.arc.arc_any_angle", json!({"board": 0, "layer": 0, "centre": [mil(x), mil(1200)], "start": [mil(x + 50), mil(1200)], "end": [mil(x), mil(1250)], "width": "10mil"})),
                "via" => _ = run(s, "pcb.place.via", json!({"board": 0, "at": [mil(x), mil(1200)], "diameter": "24mil", "hole": "12mil"})),
                "pour" => _ = run(s, "pcb.pour.add", json!({"board": 0, "layer": "top", "points": [[mil(x), mil(1100)], [mil(x + 200), mil(1100)], [mil(x + 200), mil(1300)], [mil(x), mil(1300)]]})),
                "part" => {
                    res(s, 0, name, 5 * x, 6000);
                    run(s, UPDATE, json!({}));
                }
                _ => _ = run(s, "sch.place.wire", json!({"sheet": 0, "points": [[mil(5 * x), "7000mil"], [mil(5 * x + 300), "7000mil"]]})),
            }
            has(s).into_iter().filter(|i| !was.contains(i)).collect::<Vec<_>>()
        };
        let had = has(&one).len();
        let made = [add(&mut one, "R8", 500), add(&mut two, "R9", 1000)];
        assert_eq!((made[0].len(), &made[0]), (1, &made[1]), "{what}: one id for two objects is what this test is about");
        send(&mut one, &dir);
        if what == "part" {
            // Both wait on the board in one place, so it cannot be told that they are two: that is said.
            let was = two.project.clone();
            let e = two.run(RELOAD, json!({"keep": true})).unwrap_err().to_string();
            assert!(e.contains("R9 added to the board") && two.project == was, "{e}");
            run(&mut two, "pcb.component.place", json!({"board": 0, "designator": "R9", "at": ["30mm", "30mm"]}));
        }
        let r = run(&mut two, RELOAD, json!({"keep": true}));
        assert_eq!(has(&two).len(), had + 2, "{what}: {r:#}");
        assert!(has(&two).contains(&made[1][0]), "{what}: {r:#}");
        send(&mut two, &dir);
        run(&mut one, RELOAD, json!({"keep": true}));
        assert_eq!((has(&one).len(), has(&opened(&dir)).len()), (had + 2, had + 2), "{what}: on both sides");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// What was sent and then undone, or deleted on purpose, stays gone here and is named, also though
/// the undo gives the number of its id free again. What a close without a save took is not
/// something deleted: it comes in from Altium's files.
#[test]
fn what_was_undone_after_it_was_sent_stays_gone_and_what_was_not_saved_comes_in() {
    for how in ["undo", "delete", "close"] {
        let (mut s, dir) = begun(&format!("gone-{how}"));
        let file = dir.join("one/S.ccprj");
        std::fs::create_dir_all(dir.join("one")).unwrap();
        run(&mut s, "project.save", json!({"path": file}));
        let tracks = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count();
        let had = tracks(&s);
        run(&mut s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["500mil", "1200mil"], ["600mil", "1200mil"]], "width": "10mil"}));
        let id = s.project.boards[0].items.last().unwrap().id;
        send(&mut s, &dir);
        match how {
            "undo" => _ = run(&mut s, "edit.undo", json!({})),
            "delete" => _ = run(&mut s, "edit.delete", json!({"items": [{"in": "board", "board": 0, "id": id}]})),
            _ => {
                s = coppercraft_engine::session();
                s.altium_originals = Some(dir.join("kept"));
                run(&mut s, "project.open", json!({"path": file}));
            }
        }
        assert_eq!(tracks(&s), had, "{how}");
        let here = run(&mut s, "project.altium_changes", json!({}))["here"].to_string();
        assert_eq!(here.contains("removed"), how != "close", "{how}: {here}");
        run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!(tracks(&s), had + usize::from(how == "close"), "{how}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A refused export writes no file.
#[test]
fn a_refused_export_changes_no_file() {
    let (mut s, dir) = begun("refused");
    super::label(&mut s, 0, 500, 6000, "MINE");
    let read = |dir: &std::path::Path| {
        let mut v: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()).map(|f| (f.clone(), std::fs::read(f).unwrap())).collect();
        v.sort();
        v
    };
    let was = read(&dir.join("altium"));
    // Over the originals.
    s.run("export.altium", json!({"dir": dir.join("altium")})).unwrap_err();
    assert!(read(&dir.join("altium")) == was);
    // With an original that changed since.
    in_altium(&dir, |d| relabel(d, "SCK", "SCLK"));
    let was = read(&dir.join("altium"));
    let out = dir.join("fresh");
    s.run("export.altium", json!({"dir": out})).unwrap_err();
    assert!(!out.exists() || read(&out).is_empty());
    assert!(read(&dir.join("altium")) == was);
    _ = std::fs::remove_dir_all(dir);
}

/// A design saved elsewhere, or whose whole folder was copied or moved, still knows what it sent:
/// nothing comes in twice, and what Altium moved or deleted is.
#[test]
fn a_design_saved_elsewhere_knows_what_it_sent() {
    let (mut s, dir) = begun("elsewhere");
    let file = dir.join("one/S.ccprj");
    run(&mut s, "project.save", json!({"path": file}));
    let line = |s: &mut Session, y: &str| run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["500mil", y], ["600mil", y]], "width": "10mil"}));
    line(&mut s, "1200mil");
    res(&mut s, 0, "R9", 1000, 6000);
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    run(&mut s, "project.save", json!({}));
    // By hand, while the first is still there.
    std::fs::create_dir_all(dir.join("two")).unwrap();
    for f in std::fs::read_dir(dir.join("one")).unwrap().map(|f| f.unwrap().path()).filter(|f| f.is_file()) {
        std::fs::copy(&f, dir.join("two").join(f.file_name().unwrap())).unwrap();
    }
    run(&mut s, "project.save_as", json!({"path": dir.join("three/T.ccprj")}));
    let tracks = |s: &Session| s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).count();
    let had = tracks(&s);
    in_altium(&dir, |d| relabel(d, "SCK", "SCLK"));
    for at in ["one/S.ccprj", "two/S.ccprj", "three/T.ccprj"] {
        let mut s = coppercraft_engine::session();
        s.altium_originals = Some(dir.join("kept"));
        run(&mut s, "project.open", json!({"path": dir.join(at)}));
        if at.starts_with("two") {
            run(&mut s, "project.find_altium", json!({"source": dir.join("altium/S.PrjPcb")}));
        }
        run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!(tracks(&s), had, "{at}");
        let parts = |d: &str| s.project.sheets.iter().flat_map(|s| &s.items).filter(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == d)).count();
        assert_eq!((parts("R9"), parts("R1")), (1, 1), "{at}");
        assert_eq!(s.project.boards[0].components.iter().filter(|c| c.designator == "R9").count(), 1, "{at}");
    }
    _ = std::fs::remove_dir_all(dir);
}

/// A sheet that got another file name in Altium: what was edited on it here is on the sheet of the
/// new name after a load, or the load is refused and says so. Nothing changes then.
#[test]
fn an_edit_on_a_sheet_renamed_in_altium_is_not_lost() {
    for edited in [false, true] {
        let (mut s, dir) = begun("renamed-sheet");
        let file = s.project.sheets[0].file.clone();
        let altium = dir.join("altium");
        if edited {
            super::label(&mut s, 0, 500, 6000, "MINE");
            run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "33k"}));
        }
        std::fs::rename(altium.join(&file), altium.join("Power.SchDoc")).unwrap();
        let list = std::fs::read_to_string(altium.join("S.PrjPcb")).unwrap();
        assert!(list.contains(&file), "{file}");
        std::fs::write(altium.join("S.PrjPcb"), list.replace(&file, "Power.SchDoc")).unwrap();
        let was = s.project.clone();
        let mine = |s: &Session| {
            let label = s.project.sheets.iter().flat_map(|s| &s.items).any(|i| matches!(&i.kind, sch::Kind::NetLabel(l) if l.text == "MINE"));
            label && json!(part(s, "R1").unwrap().params).to_string().contains("33k")
        };
        match s.run(RELOAD, json!({"keep": true})) {
            Ok(r) => assert!(!edited || mine(&s), "{r:#}"),
            Err(e) => {
                assert!(edited, "{e}");
                assert!(e.to_string().contains(&s.project.sheets[0].name), "{e}");
                assert!(s.project == was);
            }
        }
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A note and a text frame placed here have no size of their own. After a trip they can still be edited.
#[test]
fn a_frame_that_came_back_can_be_edited() {
    let (mut s, dir) = begun("frame-again");
    for (command, x) in [("sch.place.drawing_tools.text_frame", 6100), ("sch.place.drawing_tools.note", 6600)] {
        run(&mut s, command, json!({"sheet": 0, "a": [mil(x), "5000mil"], "b": [mil(x + 400), "5300mil"], "text": "Old"}));
    }
    send(&mut s, &dir);
    in_altium(&dir, |d| relabel(d, "SCK", "SCLK"));
    run(&mut s, RELOAD, json!({"keep": true}));
    let frames = |s: &Session| s.project.sheets[0].items.iter().filter_map(|i| if let sch::Kind::TextFrame(t) = &i.kind { Some((i.id, t.text.clone())) } else { None }).collect::<Vec<_>>();
    for (id, _) in frames(&s) {
        run(&mut s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "text", "value": "New"}));
    }
    let (back, warnings) = sent_back(&mut s, &dir);
    assert_eq!(frames(&back).into_iter().map(|f| f.1).collect::<Vec<_>>(), ["New", "New"], "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// Two settings of one sheet, one changed here and the other in Altium, are both kept. One that
/// both changed is named.
#[test]
fn settings_of_a_sheet_are_put_together_one_by_one() {
    for same in [false, true] {
        let (mut s, dir) = begun("sheet-settings");
        run(&mut s, "sch.sheet.set", json!({"sheet": 0, "size": "A2"}));
        if same {
            run(&mut s, "sch.sheet.set", json!({"sheet": 0, "title": "Ours"}));
        }
        there(&dir, |a| _ = run(a, "sch.sheet.set", json!({"sheet": 0, "title": "Theirs"})));
        let was = s.project.clone();
        let r = s.run(RELOAD, json!({"keep": true}));
        if same {
            let e = r.unwrap_err().to_string();
            assert!(e.contains("parameter Title of sheet Main") && s.project == was, "{e}");
        } else {
            r.unwrap();
            let sheet = &s.project.sheets[0];
            assert_eq!((sheet.size, coppercraft_model::param(&sheet.params, "Title")), (was.sheets[0].size, Some("Theirs")));
        }
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A part of the board got a value here that was sent, and was then moved here: the value that
/// both have is no clash with the move.
#[test]
fn what_both_sides_have_is_no_clash() {
    let (mut s, dir) = begun("both-have");
    run(&mut s, "sch.component.set_param", json!({"designator": "R5", "name": "Tolerance", "value": "19%", "visible": false}));
    send(&mut s, &dir);
    run(&mut s, "pcb.component.set", json!({"board": 0, "designator": "R5A", "x": "200mil", "y": "1320mil", "rotation": 180}));
    let place = |s: &Session| s.project.boards[0].components.iter().find(|c| c.designator == "R5A").unwrap().placement;
    let was = place(&s);
    if let Err(e) = s.run(RELOAD, json!({"keep": true})) {
        panic!("{e}");
    }
    assert_eq!(place(&s), was);
    assert!(json!(part(&s, "R5").unwrap().params).to_string().contains("19%"));
    _ = std::fs::remove_dir_all(dir);
}

/// One side deleted a part, and the other says something of it in a variant. The rest of the
/// variant is kept, and nothing is called a fault.
#[test]
fn a_variant_of_a_part_the_other_side_deleted() {
    for here in [false, true] {
        let (mut s, dir) = begun("variant-deleted");
        let fit = |s: &mut Session, d: &str| _ = run(s, "project.variant.fit", json!({"designators": [d], "fitted": false, "variant": "Lite"}));
        let delete = |s: &mut Session| {
            let id = find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R4"));
            run(s, "edit.delete", json!({"items": on_sheet(id)}));
        };
        fit(&mut s, "R1");
        fit(&mut s, "R4");
        send(&mut s, &dir);
        run(&mut s, RELOAD, json!({"keep": true}));
        if here { delete(&mut s) } else { fit(&mut s, "R2") }
        there(&dir, |a| if here { fit(a, "R2") } else { delete(a) });
        let was = s.project.clone();
        match s.run(RELOAD, json!({"keep": true})) {
            Ok(_) => {
                let v = json!(s.project.variants).to_string();
                assert!(v.contains("R1") && v.contains("R2"), "{v}");
            }
            Err(e) => {
                let e = e.to_string();
                assert!(e.contains("variant Lite") && !e.contains("fault") && s.project == was, "{e}");
            }
        }
        _ = std::fs::remove_dir_all(dir);
    }
}

/// One side deleted a part, and the other said something new of it in a variant. Without the part
/// that would be gone, so it is asked about.
#[test]
fn a_variant_changed_for_a_part_the_other_side_deleted_is_asked_about() {
    for here in [false, true] {
        let (mut s, dir) = begun("variant-changed-deleted");
        let set = |s: &mut Session| _ = run(s, "project.variant.set_param", json!({"designator": "R4", "name": "Value", "value": "3R", "variant": "Lite"}));
        let delete = |s: &mut Session| {
            let id = find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R4"));
            run(s, "edit.delete", json!({"items": on_sheet(id)}));
        };
        if here { delete(&mut s) } else { set(&mut s) }
        there(&dir, |a| if here { set(a) } else { delete(a) });
        let was = s.project.clone();
        let e = s.run(RELOAD, json!({"keep": true})).unwrap_err().to_string();
        assert!(e.contains("R4") && e.contains("variant Lite") && !e.contains("fault") && s.project == was, "{e}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A part that was mirrored here has the corners of its outline the other way round. Put there
/// again in Altium it is the same part, so that it was deleted here is no clash.
#[test]
fn the_corners_of_a_mirrored_part_are_no_change() {
    let (mut s, dir) = begun("corners");
    let r2 = |s: &Session| find(s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R2"));
    let id = r2(&s);
    run(&mut s, "edit.mirror", json!({"axis": "x", "items": on_sheet(id)}));
    send(&mut s, &dir);
    there(&dir, |a| {
        run(a, "sch.component.replace", json!({"designator": "R2", "part": "RES-0603", "connections": "leave"}));
        run(a, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "9k"}));
    });
    let id = r2(&s);
    run(&mut s, "edit.delete", json!({"items": on_sheet(id)}));
    run(&mut s, RELOAD, json!({"keep": true}));
    assert!(s.project.sch_components().all(|c| c.1.designator != "R2"));
    _ = std::fs::remove_dir_all(dir);
}

/// A part that is not fitted, on a sheet used once, stays so when the sheet is used again in
/// Altium. That a sheet symbol was deleted here is no change of the board's parts, which are still
/// told by the way through it.
#[test]
fn not_fitted_on_a_sheet_that_is_used_again() {
    let (mut s, dir) = begun("used-again");
    let symbol = find(&s, |k| matches!(k, sch::Kind::SheetSymbol(_)));
    run(&mut s, "edit.delete", json!({"items": on_sheet(symbol)}));
    send(&mut s, &dir);
    run(&mut s, RELOAD, json!({"keep": true}));
    run(&mut s, "project.variant.fit", json!({"designators": ["R5"], "fitted": false, "variant": "Lite"}));
    there(&dir, |a| _ = run(a, "sch.place.sheet_symbol", json!({"sheet": 0, "at": ["9000mil", "9000mil"], "child_sheet": "Channel"})));
    run(&mut s, RELOAD, json!({"keep": true}));
    let (back, warnings) = sent_back(&mut s, &dir);
    let v = json!(back.project.variants).to_string();
    assert!(v.contains("R5A") && v.contains("R5B"), "{v} {warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// Where, how big and which way round a part's texts are goes into the file for a part however it
/// stands, also for one that was only turned here.
#[test]
fn the_look_of_a_shown_text_is_in_the_file() {
    use coppercraft_model::sch::Justify;
    let (mut s, dir) = begun("shown-look");
    for (d, angle, mirror) in [("R1", 0, false), ("R2", 90, false), ("R3", 180, true), ("R4", 270, true)] {
        let id = find(&s, |k| matches!(k, sch::Kind::Component(c) if c.designator == d));
        if angle > 0 {
            run(&mut s, "edit.rotate", json!({"angle": angle, "items": on_sheet(id)}));
        }
        if mirror {
            run(&mut s, "edit.mirror", json!({"axis": "x", "items": on_sheet(id)}));
        }
        let mut sheet = (*s.project.sheets[0]).clone();
        let mut item = (*sheet.items.iter().find(|i| i.id == id).unwrap()).clone();
        let sch::Kind::Component(c) = &mut std::ops::DerefMut::deref_mut(&mut item).kind else { panic!() };
        for (k, t) in c.shown.iter_mut().flatten().enumerate() {
            t.at = t.at + coppercraft_model::geom::pt(1_270_000 * (k as i64 + 1), 2_540_000);
            (t.size, t.angle, t.show_name) = (3_556_000, 90.0 * k as f64, k == 1);
            t.justify = [Justify::TopRight, Justify::MiddleCentre][k % 2];
        }
        assert!(c.shown.as_ref().is_some_and(|v| v.len() > 1), "{d}");
        *sheet.items.iter_mut().find(|i| i.id == id).unwrap() = item;
        s.project.sheets[0] = sheet.into();
    }
    let look = |s: &Session, d: &str| {
        let mut v: Vec<_> = part(s, d).unwrap().shown.iter().flatten().map(|t| (t.name.clone(), (t.at.x + 127) / 2540, (t.at.y + 127) / 2540, t.size, t.angle.rem_euclid(360.0) as i64, t.justify, t.show_name)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    };
    let (back, warnings) = sent_back(&mut s, &dir);
    for d in ["R1", "R2", "R3", "R4"] {
        assert_eq!(look(&back, d), look(&s, d), "{d}: {warnings}");
    }
    _ = std::fs::remove_dir_all(dir);
}

/// A part whose list of texts says "Comment", and which has only a value, shows its value: also in the file.
#[test]
fn a_new_part_shows_its_value_in_the_file() {
    let (mut s, dir) = begun("shown-value");
    run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "LED-0603", "at": ["2000mil", "8000mil"], "designator": "X1", "value": "10k"}));
    run(&mut s, "sch.component.set_param", json!({"designator": "X1", "name": "Tolerance", "value": "1%", "visible": false}));
    assert!(part(&s, "X1").unwrap().shown.iter().flatten().any(|t| t.name == "Comment"));
    let (back, warnings) = sent_back(&mut s, &dir);
    let shown: Vec<_> = part(&back, "X1").unwrap().shown.iter().flatten().map(|t| t.name.clone()).collect();
    assert_eq!(shown, ["Designator", "Value"], "{warnings}");
    _ = std::fs::remove_dir_all(dir);
}

/// A rule added here and another one added in Altium are both there after the load.
#[test]
fn rules_added_on_both_sides_are_both_kept() {
    let (mut s, dir) = begun("two-rules");
    let gap = |name: &str, gap: &str| json!({"board": 0, "kind": "Clearance", "name": name, "scope1": "InNet('GND')", "scope2": "All", "values": {"GAP": gap}});
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Value", "value": "4k7"}));
    send(&mut s, &dir);
    there(&dir, |a| _ = run(a, "rules.set", gap("There", "0.3mm")));
    run(&mut s, "rules.set", gap("Here", "0.4mm"));
    run(&mut s, RELOAD, json!({"keep": true}));
    let of = |s: &Session, name: &str| s.project.boards[0].rules.iter().find(|r| r.name() == name).and_then(|r| r.get("GAP")).map(str::to_string);
    assert!(of(&s, "There").is_some() && of(&s, "Here").is_some());
    assert_ne!(of(&s, "There"), of(&s, "Here"));
    // One rule changed on both sides is asked about.
    send(&mut s, &dir);
    there(&dir, |a| _ = run(a, "rules.set", gap("Here", "0.5mm")));
    run(&mut s, "rules.set", gap("Here", "0.6mm"));
    let said = s.run(RELOAD, json!({"keep": true})).unwrap_err().to_string();
    assert!(said.contains("Here") && !said.contains("This is a fault"), "{said}");
    _ = std::fs::remove_dir_all(dir);
}

/// The value of a part on a sheet that is used twice, sent and then changed in Altium, is only
/// Altium's change.
#[test]
fn a_value_on_a_sheet_used_twice_can_change_on_both_sides_in_turn() {
    let (mut s, dir) = begun("channel-value");
    let value = |s: &mut Session, v: &str| _ = run(s, "sch.set_param", json!({"designator": "R5", "name": "Value", "value": v}));
    value(&mut s, "19M");
    send(&mut s, &dir);
    there(&dir, |a| value(a, "20M"));
    run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
    assert_eq!(coppercraft_model::param(&part(&s, "R5").unwrap().params, "Value"), Some("20M"));
    let on_board = |d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).and_then(|c| coppercraft_model::param(&c.params, "Value"));
    assert_eq!([on_board("R5A"), on_board("R5B")], [Some("20M"); 2]);
    _ = std::fs::remove_dir_all(dir);
}

/// A part mirrored and locked here takes the symbol of the part Altium puts in its place.
#[test]
fn a_mirrored_part_can_be_replaced_there() {
    let (mut s, dir) = begun("mirror-replace");
    let k = s.project.sheets.iter().position(|x| x.items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R5"))).unwrap();
    let id = s.project.sheets[k].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R5")).unwrap().id;
    let item = json!([{"in": "sheet", "sheet": k, "id": id}]);
    run(&mut s, "edit.mirror", json!({"axis": "x", "items": item}));
    send(&mut s, &dir);
    in_altium(&dir, |d| relabel(d, "SCK", "SCLK"));
    run(&mut s, RELOAD, json!({"keep": true}));
    run(&mut s, "sch.set_property", json!({"sheet": k, "id": id, "name": "locked", "value": true}));
    send(&mut s, &dir);
    there(&dir, |a| _ = run(a, "sch.component.replace", json!({"designator": "R5", "part": "RES-0603", "connections": "leave"})));
    run(&mut s, RELOAD, json!({"keep": true}));
    let c = part(&s, "R5").unwrap();
    assert!(c.attrs.locked && c.placement.mirror, "{:?} {:?}", c.attrs, c.placement);
    _ = std::fs::remove_dir_all(dir);
}

/// A new part does not get the unique id of a deleted one that is still on the board: Altium would
/// take the two for one.
#[test]
fn a_new_part_is_not_linked_to_one_left_on_the_board() {
    let (mut s, dir) = begun("left-on-board");
    let first = |s: &mut Session| _ = run(s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "8000mil"], "designator": "X1"}));
    first(&mut s);
    run(&mut s, UPDATE, json!({}));
    send(&mut s, &dir);
    there(&dir, |a| delete(a, "X1"));
    run(&mut s, RELOAD, json!({"keep": false}));
    assert!(s.project.boards[0].components.iter().any(|c| c.designator == "X1") && part(&s, "X1").is_none());
    for k in 2..30 {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", mil(8000 + 300 * k)], "designator": format!("X{k}")}));
    }
    let (back, _) = sent_back(&mut s, &dir);
    let left = back.project.boards[0].components.iter().find(|c| c.designator == "X1").unwrap();
    assert!(left.part.is_empty(), "{}", left.part);
    _ = std::fs::remove_dir_all(dir);
}

/// Altium's sheets hold no lock of a part. Locked here and deleted there, the part is asked about.
#[test]
fn a_locked_part_deleted_there_is_named() {
    for sent in [false, true] {
        let (mut s, dir) = begun(if sent { "locked-sent" } else { "locked" });
        let id = find(&s, |k| matches!(k, sch::Kind::Component(c) if c.designator == "R1"));
        run(&mut s, "sch.set_property", json!({"sheet": 0, "id": id, "name": "locked", "value": true}));
        if sent {
            let said = send(&mut s, &dir);
            assert!(said.contains("lock"), "{said}");
        }
        there(&dir, |a| delete(a, "R1"));
        let was = s.project.clone();
        let said = match s.run(RELOAD, json!({"keep": true})) {
            Ok(r) => r.to_string(),
            Err(e) => {
                assert!(s.project == was);
                e.to_string()
            }
        };
        assert!(said.contains("R1"), "sent: {sent}: {said}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A new part of a sheet that is used twice knows here which of the two it is in a way of its own,
/// and an export writes a path for that. Moved here and on another net there, only that counts.
#[test]
fn a_new_part_of_a_repeated_sheet_can_change_on_both_sides() {
    let (mut s, dir) = begun("repeated-new");
    super::res(&mut s, 1, "R9", 2000, 6000);
    super::wire(&mut s, 1, (2200, 6000), (2800, 6000));
    super::label(&mut s, 1, 2500, 6000, "FAR");
    run(&mut s, UPDATE, json!({}));
    let of = |s: &Session, d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap_or_else(|| panic!("no {d}")).clone();
    assert!(of(&s, "R9A").unique_id.starts_with(coppercraft_connect::channels::LINK));
    send(&mut s, &dir);
    there(&dir, |a| {
        let label = a.project.sheets[1].items.iter().find(|i| matches!(&i.kind, sch::Kind::NetLabel(l) if l.text == "FAR")).unwrap().id;
        run(a, "sch.set_property", json!({"sheet": 1, "id": label, "name": "text", "value": "NEAR"}));
        run(a, UPDATE, json!({}));
    });
    run(&mut s, "pcb.component.place", json!({"board": 0, "designator": "R9B", "at": ["400mil", "1400mil"], "bottom": true}));
    super::rounds::set(&mut s, "R3", "Value", "47k");
    run(&mut s, RELOAD, json!({"keep": true}));
    let net = |d: &str| of(&s, d).footprint.items.iter().filter_map(|i| i.net).filter_map(|n| s.project.boards[0].net_name(n)).any(|n| n.contains("NEAR"));
    assert!(net("R9A") && net("R9B") && of(&s, "R9B").placement.mirror);
    _ = std::fs::remove_dir_all(dir);
}

/// Dimensions are read from the Altium files and not written back: each edit of one is named, and
/// no reload takes it away here.
#[test]
fn an_edit_of_a_dimension_is_named_and_kept() {
    use coppercraft_model::pcb::Kind;
    let (mut s, dir) = drawn("dimensions");
    let place = |s: &mut Session, y: &str| {
        run(s, "pcb.place.dimension", json!({"board": 0, "a": ["5mm", y], "b": ["25mm", y]}));
    };
    let ys = |s: &Session| {
        let mut ys: Vec<i64> = s.project.boards[0].items.iter().filter_map(|i| if let Kind::Dimension(d) = &i.kind { Some(d.points[0].y / 1_000_000) } else { None }).collect();
        ys.sort_unstable();
        ys
    };
    for y in ["10mm", "20mm", "30mm"] {
        place(&mut s, y);
    }
    imported(&mut s, &dir);
    for (edit, was, now) in [("moved", "SCK", "ONE"), ("deleted", "ONE", "TWO"), ("new", "TWO", "THREE")] {
        let mut s = opened(&dir);
        assert_eq!(ys(&s), [10, 20, 30]);
        let first = s.project.boards[0].items.iter().find(|i| matches!(&i.kind, Kind::Dimension(d) if d.points[0].y == 10_000_000)).unwrap().id;
        let want = match edit {
            "moved" => {
                for i in s.project.boards[0].items.iter_mut().filter(|i| i.id == first) {
                    if let Kind::Dimension(d) = &mut i.kind {
                        d.points.iter_mut().for_each(|p| p.y = 12_000_000);
                    }
                }
                vec![12, 20, 30]
            }
            "deleted" => {
                s.project.boards[0].items.retain(|i| i.id != first);
                vec![20, 30]
            }
            _ => {
                place(&mut s, "35mm");
                vec![10, 20, 30, 35]
            }
        };
        let said = send(&mut s, &dir).to_lowercase();
        assert!(said.contains("dimension"), "{edit}: {said}");
        assert_eq!(ys(&opened(&dir)), [10, 20, 30], "{edit}");
        super::rounds::in_altium(&dir, |d| super::rounds::relabel(d, was, now));
        let r = run(&mut s, "project.altium_changes", json!({}))["here"].to_string();
        assert!(!r.contains("the next export removes it"), "{edit}: {r}");
        let r = run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!(ys(&s), want, "{edit}: {r}");
        assert!(super::rounds::labels(&s).contains(&now.into()));
    }
    _ = std::fs::remove_dir_all(dir);
}

/// Each kind of object, deleted here: the list before a load says that the next export removes it in
/// Altium when the export does, and only then.
#[test]
fn what_the_next_export_removes_is_said_of_that_alone() {
    use coppercraft_vcs::{pcb_object, sch_object};
    let (mut s, dir) = drawn("removed-kinds");
    let (a, b) = (["1000mil", "7000mil"], ["2000mil", "6500mil"]);
    for (id, v) in [
        ("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["2mm", "30mm"], ["9mm", "30mm"]], "width": "0.3mm"})),
        ("pcb.place.via", json!({"board": 0, "at": ["12mm", "30mm"], "diameter": "0.6mm", "hole": "0.3mm"})),
        ("pcb.place.arc", json!({"board": 0, "centre": ["16mm", "30mm"], "radius": "2mm", "start": 0, "end": 180, "layer": "top_silk", "width": "0.2mm"})),
        ("pcb.place.pad", json!({"board": 0, "at": ["22mm", "30mm"], "name": "TP1", "size": ["1.6mm", "1.6mm"], "hole": "0.8mm", "shape": "round"})),
        ("pcb.place.fill", json!({"board": 0, "a": ["26mm", "29mm"], "b": ["29mm", "31mm"], "layer": "top"})),
        ("pcb.place.region", json!({"board": 0, "kind": "copper", "layer": "top", "points": [["32mm", "29mm"], ["35mm", "29mm"], ["35mm", "31mm"]]})),
        ("pcb.place.text", json!({"board": 0, "at": ["38mm", "30mm"], "text": "REV A", "layer": "top_silk", "height": "1mm"})),
        ("pcb.pour.add", json!({"board": 0, "layer": "bottom", "net": "CLK", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"]]})),
        ("pcb.place.dimension", json!({"board": 0, "a": ["5mm", "35mm"], "b": ["25mm", "35mm"]})),
        ("rules.set", json!({"board": 0, "kind": "Clearance", "name": "Mine", "scope1": "InNet('CLK')", "scope2": "All", "values": {"GAP": "0.3mm"}})),
        ("sch.place.text", json!({"sheet": 0, "at": a, "text": "WORDS"})),
        ("sch.place.drawing_tools.note", json!({"sheet": 0, "a": a, "b": b, "text": "A note"})),
        ("sch.place.drawing_tools.text_frame", json!({"sheet": 0, "a": a, "b": b, "text": "A frame"})),
        ("sch.place.drawing_tools.rectangle", json!({"sheet": 0, "a": a, "b": b})),
        ("sch.place.directives.parameter_set", json!({"sheet": 0, "at": a, "params": {"ClassName": "Power"}})),
        ("sch.place.directives.compile_mask", json!({"sheet": 0, "a": a, "b": b})),
        ("sch.place.directives.blanket", json!({"sheet": 0, "a": a, "b": b, "class": "Fast", "name": "Fast"})),
        ("sch.place.harness_connector", json!({"sheet": 0, "at": ["6000mil", "7000mil"], "side": "right", "type": "SPI", "entries": ["SCK", "MOSI"]})),
        ("sch.place.signal_harness", json!({"sheet": 0, "name": "SPI0", "points": [["7000mil", "7000mil"], ["8000mil", "7000mil"]]})),
        ("sch.place.bus", json!({"sheet": 0, "points": [["6000mil", "6000mil"], ["7000mil", "6000mil"]]})),
        ("sch.place.port", json!({"sheet": 0, "at": ["6000mil", "5500mil"], "name": "SIG", "io": "bidirectional"})),
    ] {
        run(&mut s, id, v);
    }
    imported(&mut s, &dir);
    let kinds = |s: &Session| {
        let mut all: std::collections::BTreeMap<&str, Vec<(bool, Id)>> = Default::default();
        s.project.boards[0].items.iter().for_each(|i| all.entry(pcb_object(&i.kind)).or_default().push((true, i.id)));
        s.project.sheets[0].items.iter().for_each(|i| all.entry(sch_object(&i.kind)).or_default().push((false, i.id)));
        all
    };
    let rules = |s: &Session| s.project.boards[0].rules.len();
    let (mut goes, mut stays) = (vec![], vec![]);
    let all: Vec<&str> = kinds(&opened(&dir)).into_keys().filter(|k| *k != "component" && *k != "sheet_symbol").chain(["rule"]).collect();
    for (k, kind) in all.into_iter().enumerate() {
        let mut s = opened(&dir);
        let count = |s: &Session| if kind == "rule" { rules(s) } else { kinds(s).get(kind).map_or(0, Vec::len) };
        let was = count(&s);
        if kind == "rule" {
            s.project.boards[0].rules.retain(|r| r.name() != "Mine");
        } else {
            let (on_board, id) = *kinds(&s)[kind].last().unwrap();
            if on_board { s.project.boards[0].items.retain(|i| i.id != id) } else { s.project.sheets[0].items.retain(|i| i.id != id) }
        }
        in_altium(&dir, |d| revalue(d, "R1", &format!("{}M", k + 20)));
        let r = run(&mut s, "project.altium_changes", json!({}))["here"].clone();
        let said = r.as_array().unwrap().iter().filter_map(Value::as_str).any(|h| h.contains("removed") && h.ends_with("(the next export removes it in Altium too)"));
        run(&mut s, RELOAD, json!({"keep": true}));
        let warnings = send(&mut s, &dir);
        assert_eq!(said, count(&opened(&dir)) < was, "{kind}: {r}, {warnings}");
        // What stays there is said with the export too.
        assert!(said || warnings.contains("still in the"), "{kind}: {warnings}");
        if said { goes.push(kind) } else { stays.push(kind) }
    }
    assert_eq!(stays, ["compile_mask", "dimension", "harness_connector", "pour", "signal_harness"], "and these go: {goes:?}");
}

/// An object that an export cannot delete for what its record is: the list before a load does not
/// say that it goes, and the export says that it is still there.
#[test]
fn what_cannot_be_deleted_in_the_file_is_not_said_to_go() {
    let (mut s, dir) = drawn("removed-stuck");
    run(&mut s, "sch.place.harness_connector", json!({"sheet": 0, "at": ["1000mil", "7000mil"], "type": "SPI", "entries": ["MOSI", "SCK"]}));
    for x in [1200, 1400] {
        run(&mut s, "pcb.place.region", json!({"board": 0, "kind": "copper", "layer": "top", "points": [[mil(x), "1100mil"], [mil(x + 100), "1100mil"], [mil(x + 100), "1200mil"]]}));
    }
    run(&mut s, "pcb.pour.add", json!({"board": 0, "layer": "bottom", "net": "CLK", "points": [[0, 0], ["25mm", 0], ["25mm", "15mm"]]}));
    run(&mut s, "pcb.tools.polygon_pours.shelve_all_polygons", json!({}));
    imported(&mut s, &dir);
    in_altium(&dir, harness_by_number);
    // The second record of the first region starts elsewhere.
    let board = dir.join("altium/Board.PcbDoc");
    let mut doc = coppercraft_altium::pcb::PcbDoc::read(&board).unwrap();
    assert_eq!((doc.regions().len(), doc.shape_regions().len()), (2, 2));
    assert!(doc.shape_regions_mut()[0].set_vertex(true, 0, 5e6, 5e6));
    doc.write(&board).unwrap();
    let region = |s: &Session, k: u32| s.project.boards[0].items.iter().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Regions6" && o.index == k)).unwrap().id;
    for (n, (what, goes)) in [("wire", false), ("region 0", false), ("region 1", true), ("shelved pour", false)].into_iter().enumerate() {
        let mut s = opened(&dir);
        match what {
            "wire" => {
                let id = find(&s, |k| matches!(k, sch::Kind::Wire { .. }));
                s.project.sheets[0].items.retain(|i| i.id != id);
            }
            "shelved pour" => assert_eq!(s.project.boards[0].shelved.drain(..).count(), 1),
            _ => {
                let id = region(&s, what.ends_with('1').into());
                s.project.boards[0].items.retain(|i| i.id != id);
            }
        }
        in_altium(&dir, |d| revalue(d, "R1", &format!("{}M", n + 20)));
        let r = run(&mut s, "project.altium_changes", json!({}))["here"].to_string();
        assert!(r.contains("removed") || r.contains("shelved pours of board Board changed"), "{what}: {r}");
        assert_eq!(r.contains("the next export removes it"), goes, "{what}: {r}");
        run(&mut s, RELOAD, json!({"keep": true}));
        let (_, warnings) = sent_back(&mut s, &dir);
        assert_eq!(warnings.contains("still in the") || warnings.contains("were not written back (deletions"), !goes, "{what}: {warnings}");
    }
}
