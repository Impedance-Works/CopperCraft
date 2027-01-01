//! What an export that was never saved, a deletion, a net with another name and a damaged copy do
//! to the next load from Altium.

use super::*;
use super::named::{begun, find, on_sheet, send, there};
use super::chains::Random;
use super::rounds::{in_altium, labels, relabel, revalue, set, value};
use coppercraft_model::sch;

const RELOAD: &str = "project.reload_altium";
const CHANGES: &str = "project.altium_changes";
const EDIT_NETS: &str = "pcb.design.netlist.edit_nets";

fn open_file(dir: &std::path::Path) -> Session {
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(dir.join("kept"));
    run(&mut s, "project.open", json!({"path": dir.join("one/S.ccprj")}));
    s
}

fn line(s: &mut Session, y: &str, net: Option<&str>) {
    run(s, "pcb.place.line", json!({"board": 0, "layer": 0, "points": [["500mil", y], ["600mil", y]], "width": "10mil"}));
    if let Some(net) = net {
        let id = s.project.boards[0].items.last().unwrap().id;
        run(s, "pcb.set_net", json!({"items": [{"in": "board", "board": 0, "id": id}], "net": net}));
    }
}

/// The nets of the tracks, by how high each is in mil.
fn tracks(s: &Session) -> Vec<(i64, Option<String>)> {
    let b = &s.project.boards[0];
    let mut out: Vec<_> = b.items.iter().filter_map(|i| if let pcb::Kind::Track { a, .. } = &i.kind { Some(((a.y as f64 / 25_400.0).round() as i64, i.net.and_then(|n| b.net_name(n)).map(str::to_string))) } else { None }).collect();
    out.sort();
    out
}

/// Exported and then lost here, as the design was closed without a save: Altium's files have the
/// only copy of that work, so it comes in as Altium's and stays in the next export.
#[test]
fn work_that_was_sent_and_never_saved_here_is_not_deleted() {
    for (name, again) in [("lost", false), ("lost-same-session", true)] {
        for told in [false, true] {
            let (mut s, dir) = begun(name);
            super::label(&mut s, 0, 500, 7000, "SAVED");
            run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
            super::label(&mut s, 0, 500, 6000, "MINE");
            res(&mut s, 0, "R9", 1000, 6000);
            set(&mut s, "R2", "Value", "22k");
            run(&mut s, UPDATE, json!({}));
            line(&mut s, "1200mil", None);
            send(&mut s, &dir);
            // Closed, and "do not save".
            if again {
                run(&mut s, "project.open", json!({"path": dir.join("one/S.ccprj")}));
            } else {
                s = open_file(&dir);
            }
            assert!(part(&s, "R9").is_none());
            in_altium(&dir, |d| revalue(d, "R1", "25M"));
            let mut p = json!({"keep": true});
            if told { p["from_export"] = json!(true); }
            let r = run(&mut s, RELOAD, p);
            assert!(r["loaded"].to_string().contains("R9"), "{name}: {r}");
            send(&mut s, &dir);
            let back = opened(&dir);
            for s in [&s, &back] {
                assert!(part(s, "R9").is_some() && s.project.boards[0].components.iter().any(|c| c.designator == "R9"), "{name}");
                assert_eq!((labels(s).iter().filter(|l| *l == "MINE").count(), labels(s).iter().filter(|l| *l == "SAVED").count(), tracks(s).len()), (1, 1, 1), "{name}");
                assert_eq!((value(s, "R1").as_str(), value(s, "R2").as_str()), ("25M", "22k"), "{name}");
            }
            _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Saved after the export, what is deleted here stays deleted: also when the save came from another
/// session that got the work back.
#[test]
fn work_that_was_saved_after_it_was_sent_can_be_deleted() {
    for recovered in [false, true] {
        let (mut s, dir) = begun("sent-saved");
        run(&mut s, "project.save", json!({"path": dir.join("one/S.ccprj")}));
        super::label(&mut s, 0, 500, 6000, "MINE");
        send(&mut s, &dir);
        if recovered {
            let had = s.project.clone();
            s = open_file(&dir);
            s.project = had;
            s.dirty = true;
        }
        run(&mut s, "project.save", json!({}));
        let mut s = open_file(&dir);
        let mine = find(&s, |k| matches!(k, sch::Kind::NetLabel(l) if l.text == "MINE"));
        run(&mut s, "edit.delete", json!({"items": on_sheet(mine)}));
        run(&mut s, "project.save", json!({}));
        in_altium(&dir, |d| revalue(d, "R1", "25M"));
        run(&mut s, RELOAD, json!({"keep": true}));
        assert_eq!((labels(&s).contains(&"MINE".into()), value(&s, "R1").as_str()), (false, "25M"), "recovered: {recovered}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// An export that only deleted things says nothing by what is not in Altium's files: what was
/// deleted here and changed there is asked about, and is not back without a word.
#[test]
fn what_was_deleted_here_and_changed_there_is_asked_about() {
    let (mut s, dir) = begun("only-deleted");
    let gone = find(&s, |k| matches!(k, sch::Kind::NetLabel(l) if l.text == "SCK"));
    run(&mut s, "edit.delete", json!({"items": on_sheet(gone)}));
    // Not put with Altium's files.
    sent_back(&mut s, &dir);
    in_altium(&dir, |d| relabel(d, "SCK", "SCLK"));
    let was = s.project.clone();
    let e = s.run(RELOAD, json!({"keep": true})).map(|r| panic!("{r}")).unwrap_err().to_string();
    assert!(e.contains("SC") && s.project == was, "{e}");
    let e = s.run(RELOAD, json!({"keep": true, "from_export": false})).unwrap_err().to_string();
    assert!(!e.contains("fault in CopperCraft") && s.project == was, "{e}");
    _ = std::fs::remove_dir_all(dir);
}

/// A net that got another name on one side, while the other put copper on it.
#[test]
fn a_net_renamed_on_one_side_is_followed() {
    let rename = |s: &mut Session| { run(s, EDIT_NETS, json!({"rename": {"SIG": "DATA"}})); };
    let onto = |s: &mut Session| {
        let id = s.project.boards[0].items.iter().find(|i| matches!(&i.kind, pcb::Kind::Track { a, .. } if (a.y as f64 / 25_400.0).round() as i64 == 1300)).unwrap().id;
        run(s, "pcb.set_net", json!({"items": [{"in": "board", "board": 0, "id": id}], "net": "SIG"}));
        line(s, "1400mil", Some("SIG"));
    };
    for here in [false, true] {
        let (mut s, dir) = drawn("net-name");
        run(&mut s, EDIT_NETS, json!({"add": ["SIG", "OTHER"]}));
        line(&mut s, "1200mil", Some("SIG"));
        line(&mut s, "1300mil", Some("OTHER"));
        imported(&mut s, &dir);
        let mut s = opened(&dir);
        if here { rename(&mut s) } else { onto(&mut s) }
        there(&dir, |a| if here { onto(a) } else { rename(a) });
        run(&mut s, RELOAD, json!({"keep": true}));
        let on = |y| (y, Some("DATA".to_string()));
        assert_eq!(tracks(&s), [on(1200), on(1300), on(1400)], "renamed here: {here}");
        _ = std::fs::remove_dir_all(dir);
    }
}

/// A net deleted on one side while the other put copper on it is a clash that names the net.
#[test]
fn a_net_deleted_on_one_side_and_used_on_the_other_is_a_clash() {
    let delete = |s: &mut Session| { run(s, EDIT_NETS, json!({"delete": ["SIG"]})); };
    for here in [false, true] {
        for new in [false, true] {
            let (mut s, dir) = drawn("net-gone");
            run(&mut s, EDIT_NETS, json!({"add": ["SIG", "OTHER"]}));
            line(&mut s, "1200mil", Some("SIG"));
            line(&mut s, "1300mil", Some("OTHER"));
            imported(&mut s, &dir);
            let mut s = opened(&dir);
            let onto = |s: &mut Session| if new { line(s, "1400mil", Some("SIG")) } else {
                let id = s.project.boards[0].items.iter().find(|i| i.net == s.project.boards[0].net("OTHER")).unwrap().id;
                run(s, "pcb.set_net", json!({"items": [{"in": "board", "board": 0, "id": id}], "net": "SIG"}));
            };
            if here { delete(&mut s) } else { onto(&mut s) }
            there(&dir, |a| if here { onto(a) } else { delete(a) });
            let was = s.project.clone();
            let e = s.run(RELOAD, json!({"keep": true})).map(|r| panic!("here {here} new {new}: {r}, {:?}", tracks(&s))).unwrap_err().to_string();
            assert!(e.contains("net SIG") && !e.contains("fault in CopperCraft") && s.project == was, "here {here} new {new}: {e}");
            _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// What is kept of an export is damaged, or gone: that is said, before a load and with one.
#[test]
fn a_damaged_copy_of_an_export_is_said() {
    let (mut s, dir) = begun("damaged");
    super::label(&mut s, 0, 500, 6000, "MINE");
    send(&mut s, &dir);
    in_altium(&dir, |d| revalue(d, "R1", "25M"));
    let said = |s: &mut Session| run(s, CHANGES, json!({}))["warnings"].to_string();
    assert!(!said(&mut s).contains("damaged"));
    let mut kept = vec![];
    for d in std::fs::read_dir(dir.join("kept")).unwrap().map(|d| d.unwrap().path()).filter(|d| d.is_dir()) {
        kept.extend(std::fs::read_dir(d).unwrap().map(|f| f.unwrap().path()).filter(|f| f.file_name().unwrap().to_str().unwrap().starts_with("export")));
    }
    assert_eq!(kept.len(), 2, "{kept:?}");
    for f in &kept {
        let was = std::fs::read(f).unwrap();
        for spoil in [&b"spoiled"[..], &was[..was.len() / 2]] {
            std::fs::write(f, spoil).unwrap();
            assert!(said(&mut s).contains("damaged"), "{f:?}");
            let r = run(&mut s, RELOAD, json!({"keep": true}));
            assert!(r["warnings"].to_string().contains("damaged"), "{f:?}: {r}");
            run(&mut s, "edit.undo", json!({}));
        }
        std::fs::write(f, &was).unwrap();
    }
    std::fs::remove_file(kept.iter().find(|f| f.extension().unwrap() == "z").unwrap()).unwrap();
    assert!(said(&mut s).contains("damaged"));
    _ = std::fs::remove_dir_all(dir);
}

/// What was removed in Altium, if its files come from the last export, is named before a load that
/// keeps it and with one: the load has not done all that was done there.
#[test]
fn what_is_not_loaded_is_named() {
    let (mut s, dir) = begun("not-loaded");
    super::label(&mut s, 0, 500, 6000, "MINE");
    send(&mut s, &dir);
    there(&dir, |a| {
        let mine = find(a, |k| matches!(k, sch::Kind::NetLabel(l) if l.text == "MINE"));
        run(a, "edit.delete", json!({"items": on_sheet(mine)}));
        set(a, "R1", "Value", "25M");
    });
    let said = |r: &Value| r["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).find(|w| w.contains("from_export")).unwrap_or_else(|| panic!("{r}")).to_string();
    let w = said(&run(&mut s, CHANGES, json!({})));
    assert!(w.contains("this was done there and is not loaded") && w.contains("MINE") && w.contains("stays as it is here"), "{w}");
    let w = said(&run(&mut s, RELOAD, json!({"keep": true})));
    assert!(w.contains("this was done there and is not loaded") && w.contains("MINE") && w.contains("was kept as it is here"), "{w}");
    assert_eq!((labels(&s).contains(&"MINE".into()), value(&s, "R1").as_str()), (true, "25M"));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, RELOAD, json!({"keep": true, "from_export": true}));
    assert!(!labels(&s).contains(&"MINE".into()));
    _ = std::fs::remove_dir_all(dir);
}

/// Nets renamed, deleted, added and used on both sides at random: the two are put together with
/// all that was drawn, or the load is refused with a clash, and never as a fault of ours.
#[test]
fn nets_edited_on_both_sides_are_put_together_or_a_clash() {
    const NETS: [&str; 4] = ["SIG", "OTHER", "THIRD", "LAST"];
    let (mut loaded, mut refused) = (0, 0);
    for seed in 1..=24u64 {
        let (mut s, dir) = drawn("net-random");
        run(&mut s, EDIT_NETS, json!({"add": NETS}));
        for (k, net) in NETS.iter().enumerate() {
            line(&mut s, &mil(1200 + 20 * k as i64), Some(net));
        }
        imported(&mut s, &dir);
        let mut s = opened(&dir);
        let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut log = vec![];
        let mut edit = |s: &mut Session, side: i64| {
            let mut new = vec![];
            for k in 0..1 + r.below(3) as i64 {
                let nets: Vec<String> = s.project.boards[0].nets.iter().map(|n| n.name.clone()).filter(|n| NETS.contains(&n.as_str()) || n.starts_with("NEW")).collect();
                let Some(net) = r.one(&nets) else { continue };
                let what = r.below(4);
                log.push(format!("{side}: {what} {net}"));
                match what {
                    0 => _ = run(s, EDIT_NETS, json!({"rename": {net: format!("NEW{side}{k}")}})),
                    1 => _ = run(s, EDIT_NETS, json!({"delete": [net]})),
                    2 => {
                        new.push(1400 + 100 * side + 20 * k);
                        line(s, &mil(new[new.len() - 1]), Some(&net));
                    }
                    _ => {
                        let tracks: Vec<_> = s.project.boards[0].items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).map(|i| i.id).collect();
                        let id = r.one(&tracks).unwrap();
                        run(s, "pcb.set_net", json!({"items": [{"in": "board", "board": 0, "id": id}], "net": net}));
                    }
                }
            }
            new
        };
        let mut new = edit(&mut s, 1);
        there(&dir, |a| new.extend(edit(a, 2)));
        match s.run(RELOAD, json!({"keep": true})) {
            Ok(_) => {
                loaded += 1;
                let has = tracks(&s);
                assert!(has.len() == 4 + new.len() && new.iter().all(|y| has.iter().any(|t| t.0 == *y)), "{seed}: {has:?} {log:?}");
            }
            Err(e) => {
                refused += 1;
                assert!(!e.to_string().contains("fault in CopperCraft"), "{seed}: {e} {log:?}");
            }
        }
        _ = std::fs::remove_dir_all(dir);
    }
    assert!(loaded > 5 && refused > 2, "{loaded} loaded, {refused} refused");
}

/// Two projects of one import both draw a via, under one id. The one that is put with Altium's
/// files is new in the other project, not that project's own via moved: before and after it is opened
/// again, and whichever was sent last. Two projects in one folder are refused by the save.
#[test]
fn two_projects_of_one_import_do_not_mix_up_what_they_sent() {
    let vias = |s: &Session| {
        let mut out: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some((v.at.x / 25_400, v.at.y / 25_400)) } else { None }).collect();
        out.sort();
        out
    };
    let other = "two/S.ccprj";
    for (again, first_last) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut one, dir) = begun("two-projects");
        let mut two = opened(&dir);
        let mut made = vec![];
        for (s, file, x) in [(&mut one, "one/S.ccprj", 500), (&mut two, other, 900)] {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            run(s, "project.save", json!({"path": dir.join(file)}));
            run(s, "pcb.place.via", json!({"board": 0, "at": [mil(x), mil(1200)], "diameter": "24mil", "hole": "12mil"}));
            made.push(s.project.boards[0].items.last().unwrap().id);
            run(s, "project.save", json!({}));
        }
        let e = two.run("project.save", json!({"path": dir.join("one/T.ccprj")})).unwrap_err().to_string();
        assert!(e.contains("two projects in one folder"), "{e}");
        assert_eq!(made[0], made[1], "one id for two vias is what this test is about");
        let send = |s: &mut Session, out: &str| run(s, "export.altium", json!({"dir": dir.join(out)}));
        if first_last {
            send(&mut two, "sent-two");
            send(&mut one, "out");
        } else {
            send(&mut one, "out");
            send(&mut two, "sent-two");
        }
        run(&mut two, "project.save", json!({}));
        if again {
            two = coppercraft_engine::session();
            two.altium_originals = Some(dir.join("kept"));
            run(&mut two, "project.open", json!({"path": dir.join(other)}));
        }
        super::over_the_originals(&dir);
        let r = run(&mut two, RELOAD, json!({"keep": true}));
        assert_eq!(vias(&two), [(500, 1200), (900, 1200)], "{again} {first_last}: {r}");
        assert!(r["loaded"].to_string().to_lowercase().contains("via"), "{r}");
        // Both are in the next export too.
        run(&mut two, "export.altium", json!({"dir": dir.join("out")}));
        super::over_the_originals(&dir);
        assert_eq!(vias(&opened(&dir)), [(500, 1200), (900, 1200)], "{again} {first_last}");
        _ = std::fs::remove_dir_all(dir);
    }
}
