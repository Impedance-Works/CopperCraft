use super::super::popout::fake;
use super::*;
use std::time::Instant;

fn found(here: Value, both: Value, can_keep: bool) -> Value {
    json!({"state": "changed", "files": ["L.PrjPcb", "sub/USB Hub.PcbDoc"], "theirs": ["U3 moved", "C12 added"], "here": here, "both": both, "can_keep": can_keep, "why": "no copy"})
}

#[test]
fn the_message_says_what_can_be_kept() {
    let w = words(&found(json!(["R5 moved"]), json!([]), true), false, true);
    assert_eq!(w.title, "USB Hub.PcbDoc and L.PrjPcb were changed in Altium");
    assert_eq!(w.text, "They were saved outside CopperCraft while you had it open. You also have changes here that are not saved.");
    assert_eq!(w.rows.clone().map(|r| r.1), ["U3 moved, C12 added", "R5 moved", "Nothing, so both sets of changes can be kept"]);
    // Nothing changed here: not saved yet is no change to lose.
    let w = words(&found(json!([]), json!([]), true), false, true);
    assert!(!w.mine && !w.text.contains("not saved") && w.rows[2].1 == "Nothing");
    let w = words(&found(json!(["R5 moved 1 mm, locked", "U1 moved"]), json!([]), true), false, true);
    assert_eq!(w.rows[1].1, "R5 moved 1 mm, locked; U1 moved");
    let w = words(&found(json!(["R5 moved"]), json!(["R5 was changed on both sides"]), false), true, false);
    assert!(w.mine && !w.can_keep && w.text.contains("after this design was imported"));
    assert_eq!(w.rows[2].1, "R5 was changed on both sides");
    // Without a copy of the originals nothing is said to be safe.
    let w = words(&found(Value::Null, json!([]), false), false, false);
    assert!(w.mine && !w.can_keep && w.rows[2].1.contains("no copy"), "{w:?}");
}

/// Save is only said to write over Altium's files when the export command does so.
#[test]
fn the_foot_goes_by_the_switch_for_saving_over_the_originals() {
    assert!(foot(true).contains("Save asks again") && !foot(true).contains("not available"));
    assert!(foot(false).contains("not available yet: your changes stay in the CopperCraft project.") && !foot(false).contains("Save asks"));
}

/// A project that does not know where its originals are asks for them: a wrong file is refused in
/// the same message, and what changed in the right ones is asked about as ever.
#[test]
fn originals_that_were_not_found_are_asked_for() {
    let root = std::env::temp_dir().join(format!("cc-altium-find-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut made = coppercraft_engine::session();
    for (dir, x) in [("altium", "10mm"), ("edited", "20mm")] {
        if dir == "altium" {
            made.run("project.new", json!({"name": "L"})).unwrap();
            made.run("pcb.board.add", json!({"name": "Board"})).unwrap();
            made.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]})).unwrap();
        }
        made.run("pcb.place.via", json!({"board": 0, "at": [x, "30mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
        made.run("export.altium", json!({"dir": root.join(dir)})).unwrap();
    }
    let ctx = fake::context();
    let mut s = Shell::new(&ctx, None);
    s.session.altium_originals = Some(root.join("store"));
    s.engine("project.import_altium", json!({"path": root.join("altium/L.PrjPcb")})).unwrap();
    s.engine_now("project.save", json!({"path": root.join("cc/L.ccprj")})).unwrap();
    assert!(!s.altium_differs());
    std::fs::rename(root.join("cc"), root.join("new")).unwrap();
    std::fs::copy(root.join("edited/Board.PcbDoc"), root.join("altium/Board.PcbDoc")).unwrap();
    s.engine("project.open", json!({"path": root.join("new/L.ccprj")})).unwrap();
    assert!(s.altium_differs());

    let frame = |s: &mut Shell| fake::pass(&ctx, vec![], |ui| s.altium_window(ui.ctx())).0;
    let until = |s: &mut Shell, text: &str| {
        let start = Instant::now();
        while !frame(s).iter().any(|t| t.0.contains(text)) {
            assert!(start.elapsed() < Duration::from_secs(60), "waited too long for {text}: {:?}", s.altium.ask);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    frame(&mut s);
    s.altium_ask();
    until(&mut s, "CopperCraft can't find L.PrjPcb on this computer.");
    until(&mut s, "Find Originals...");
    s.altium_found_at(&root.join("none/L.PrjPcb"));
    until(&mut s, "is not the Altium original");
    until(&mut s, "Find Originals...");
    s.altium_found_at(&root.join("altium/L.PrjPcb"));
    until(&mut s, "Board.PcbDoc was changed in Altium");
    // The files are followed from now on, and the first look at them leaves the message.
    let start = Instant::now();
    while s.pn.marks.outside().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(60), "waited too long for the mark");
        frame(&mut s);
        std::thread::sleep(Duration::from_millis(20));
    }
    until(&mut s, "Board.PcbDoc was changed in Altium");
    assert!(!s.session.dirty);
    let _ = std::fs::remove_dir_all(&root);
}

/// A change in Altium while the design is open is marked, asked about, and loaded with the changes
/// made here; closing the message leaves the mark.
#[test]
fn a_change_in_altium_is_marked_asked_about_and_loaded() {
    let root = std::env::temp_dir().join(format!("cc-altium-watch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let prj = root.join("altium/L.PrjPcb");
    let mut made = coppercraft_engine::session();
    let run = |s: &mut coppercraft_engine::Session, id: &str, v: Value| s.run(id, v).unwrap();
    run(&mut made, "project.new", json!({"name": "L"}));
    run(&mut made, "pcb.board.add", json!({"name": "Board"}));
    run(&mut made, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]}));
    let via = |s: &mut coppercraft_engine::Session, x: &str| drop(s.run("pcb.place.via", json!({"board": 0, "at": [x, "30mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap());
    via(&mut made, "10mm");
    run(&mut made, "export.altium", json!({"dir": root.join("altium")}));

    let ctx = fake::context();
    let mut s = Shell::new(&ctx, None);
    s.session.altium_originals = Some(root.join("store"));
    s.engine("project.import_altium", json!({"path": prj})).unwrap();
    let vias = |s: &Shell| s.session.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))).count();
    let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.altium_window(ui.ctx())).0;
    let until = |s: &mut Shell, what: &str, ok: &dyn Fn(&Shell) -> bool| {
        let start = Instant::now();
        while !ok(s) {
            assert!(start.elapsed() < Duration::from_secs(60), "waited too long: {what}. Changed {:?}, due {}, looking {}, messages {:?}", s.altium.changed, s.altium.due, s.altium.look.is_some(), s.messages.items.iter().map(|m| &m.text).collect::<Vec<_>>());
            frame(s, vec![]);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let press = |s: &mut Shell, text: &str| {
        frame(s, vec![]);
        let at = frame(s, vec![]).iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
        for events in fake::click(at) {
            let down = !events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: false, .. })) && s.altium.ask.is_some();
            let seen = frame(s, events);
            assert!(!down || seen.iter().any(|t| t.0 == text), "the message went away under the mouse");
        }
    };
    // What the first look finds changed before the design was opened, and is only marked.
    until(&mut s, "the first look", &|s| s.altium.before);
    assert_eq!(std::fs::read_dir(root.join("store")).unwrap().count(), 1);
    assert!(s.pn.marks.outside().is_empty());
    via(&mut s.session, "20mm");

    let mut other = coppercraft_engine::session();
    run(&mut other, "project.import_altium", json!({"path": prj}));
    via(&mut other, "30mm");
    run(&mut other, "export.altium", json!({"dir": root.join("edited")}));
    std::fs::copy(root.join("edited/Board.PcbDoc"), root.join("altium/Board.PcbDoc")).unwrap();

    until(&mut s, "the message", &|s| s.altium.ask.is_some());
    assert_eq!(s.pn.marks.outside(), ["Board.PcbDoc"]);
    let text = frame(&mut s, vec![]);
    assert!(text.iter().any(|t| t.0 == "Board.PcbDoc was changed in Altium"), "{text:?}");
    let foot = foot(OVER_ORIGINALS).lines().last().unwrap();
    assert!(text.iter().any(|t| t.0.contains(foot)), "{text:?}");
    frame(&mut s, vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert!(s.altium.ask.is_none() && !s.pn.marks.outside().is_empty() && vias(&s) == 2, "closed: nothing loaded, still marked");
    s.altium_ask();
    press(&mut s, "Load And Keep My Changes");
    until(&mut s, "the load", &|s| vias(s) == 3);
    until(&mut s, "the mark to go", &|s| s.pn.marks.outside().is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// A design with a via made here, exported to Altium's files and moved there, and what
/// project.altium_changes says of it.
fn ask_state(root: &Path) -> (coppercraft_engine::Session, Value) {
    let prj = root.join("altium/L.PrjPcb");
    let run = |s: &mut coppercraft_engine::Session, id: &str, v: Value| -> Value { s.run(id, v).unwrap() };
    let mut made = coppercraft_engine::session();
    run(&mut made, "project.new", json!({"name": "L"}));
    run(&mut made, "pcb.board.add", json!({"name": "Board"}));
    run(&mut made, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]}));
    run(&mut made, "pcb.place.via", json!({"board": 0, "at": ["10mm", "30mm"], "diameter": "0.6mm", "hole": "0.3mm"}));
    run(&mut made, "export.altium", json!({"dir": root.join("altium")}));
    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(root.join("store"));
    run(&mut s, "project.import_altium", json!({"path": prj}));
    run(&mut s, "pcb.place.via", json!({"board": 0, "at": ["20mm", "30mm"], "diameter": "0.6mm", "hole": "0.3mm"}));
    let out = root.join("out");
    run(&mut s, "export.altium", json!({"dir": &out}));
    for f in std::fs::read_dir(&out).unwrap().flatten() {
        std::fs::copy(f.path(), prj.with_file_name(f.file_name())).unwrap();
    }
    std::fs::remove_dir_all(&out).unwrap();
    let mut other = coppercraft_engine::session();
    run(&mut other, "project.import_altium", json!({"path": prj}));
    if let coppercraft_model::pcb::Kind::Via(v) = &mut other.project.boards[0].items.iter_mut().rfind(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))).unwrap().kind {
        v.at.x += 3_000_000;
    }
    let edited = root.join("edited");
    run(&mut other, "export.altium", json!({"dir": &edited}));
    for f in std::fs::read_dir(&edited).unwrap().flatten() {
        std::fs::copy(f.path(), prj.with_file_name(f.file_name())).unwrap();
    }
    std::fs::remove_dir_all(&edited).unwrap();
    let v = run(&mut s, "project.altium_changes", json!({}));
    (s, v)
}

/// Objects made here that may have moved in Altium show where they are here and there; each answer
/// loads the way it says, and Cancel goes back to the first window without changing anything.
#[test]
fn objects_that_may_have_moved_offer_both_answers_and_each_loads_that_way() {
    let root = std::env::temp_dir().join(format!("cc-altium-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (session, v) = ask_state(&root);
    assert_eq!(v["state"], "changed", "{v:#}");
    assert_eq!(v["asks"].as_array().map(Vec::len), Some(1), "{v:#}");
    let ctx = fake::context();
    let vias = |s: &Shell| s.session.project.boards[0].items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Via(_))).count();
    let at = |s: &Shell, x: i64| s.session.project.boards[0].items.iter().any(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Via(v) if (v.at.x - x).abs() < 10_000));
    let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.altium_window(ui.ctx())).0;
    // A popup draws nothing in its first frame.
    let shown = |s: &mut Shell| {
        frame(s, vec![]);
        frame(s, vec![])
    };
    let until = |s: &mut Shell, what: &str, ok: &dyn Fn(&Shell) -> bool| {
        let start = Instant::now();
        while !ok(s) {
            assert!(start.elapsed() < Duration::from_secs(60), "waited too long for {what}");
            frame(s, vec![]);
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let press = |s: &mut Shell, text: &str| {
        frame(s, vec![]);
        let at = frame(s, vec![]).iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
        let mut released = false;
        for events in fake::click(at) {
            released |= events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: false, .. }));
            let seen = frame(s, events);
            assert!(released || seen.iter().any(|t| t.0 == text), "the message went away under the mouse");
        }
    };
    let open = |session: &coppercraft_engine::Session| {
        let mut s = Shell::new(&ctx, None);
        s.session = session.clone();
        s.altium.link = s.session.project.altium.clone();
        s.altium.ask = Some(v.clone());
        s
    };
    let mut s = open(&session);
    let text = shown(&mut s);
    assert!(text.iter().any(|t| t.0 == "Load And Keep My Changes"), "{text:?}");
    press(&mut s, "Load And Keep My Changes");
    until(&mut s, "the question", &|s| s.altium.moved);
    let text = shown(&mut s);
    for wanted in [
        "Load Changes From Altium", "Keeping the changes made here", "Was your last export copied over the Altium files before they were changed there?",
        "This object was made here and is in a different place in Altium's files.", "Object", "Here", "In Altium", "Via", "(20.0, 30.0) mm",
        "(23.0, 30.0) mm", "Yes, They Moved", "No, Keep Both", "Cancel", "Undo takes the whole load back.",
    ] {
        assert!(text.iter().any(|t| t.0.contains(wanted)), "no `{wanted}` in {text:?}");
    }
    press(&mut s, "Cancel");
    until(&mut s, "the first window", &|s| !s.altium.moved && s.altium.ask.is_some());
    let text = shown(&mut s);
    assert!(text.iter().any(|t| t.0 == "Load And Keep My Changes"), "{text:?}");
    assert!(vias(&s) == 2 && at(&s, 20_000_000), "nothing loaded");
    for (answer, want, keeps_mine) in [("Yes, They Moved", 2, false), ("No, Keep Both", 3, true)] {
        let mut s = open(&session);
        press(&mut s, "Load And Keep My Changes");
        until(&mut s, "the question", &|s| s.altium.moved);
        press(&mut s, answer);
        until(&mut s, "the load", &|s| !s.job_running() && s.altium.ask.is_none() && vias(s) == want && at(s, 23_000_000));
        assert_eq!((vias(&s), at(&s, 20_000_000)), (want, keeps_mine), "{answer}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A sheet that may be Altium's offers to keep mine or take Altium's.
#[test]
fn a_sheet_that_may_be_altiums_offers_both_answers() {
    let root = std::env::temp_dir().join(format!("cc-altium-sheet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let run = |s: &mut coppercraft_engine::Session, id: &str, v: Value| -> Value { s.run(id, v).unwrap() };
    let mut made = coppercraft_engine::session();
    run(&mut made, "project.new", json!({"name": "L"}));
    run(&mut made, "sch.sheet.add", json!({"name": "Top"}));
    run(&mut made, "sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"}));
    run(&mut made, "sch.place.text", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "text": "sheet in A"}));
    run(&mut made, "pcb.board.add", json!({"name": "Board"}));
    run(&mut made, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]}));
    run(&mut made, "pcb.update_from_schematic", json!({"board": 0}));
    run(&mut made, "pcb.component.place", json!({"board": 0, "designator": "R1", "at": ["10mm", "10mm"]}));
    run(&mut made, "export.altium", json!({"dir": root.join("made")}));
    let prj = root.join("altium/L.PrjPcb");
    std::fs::create_dir_all(root.join("altium/A")).unwrap();
    for f in ["Top.SchDoc", "Board.PcbDoc"] {
        std::fs::copy(root.join("made").join(f), root.join("altium/A").join(f)).unwrap();
    }
    std::fs::write(&prj, "[Design]\r\nVersion=1.0\r\nHierarchyMode=2\r\n\r\n[Document1]\r\nDocumentPath=A\\Top.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=A\\Board.PcbDoc\r\n").unwrap();

    let mut s = coppercraft_engine::session();
    s.altium_originals = Some(root.join("store"));
    run(&mut s, "project.import_altium", json!({"path": prj}));
    run(&mut s, "sch.sheet.add", json!({"name": "Top"}));
    run(&mut s, "sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R77"}));
    for n in 0..12 {
        run(&mut s, "sch.place.text", json!({"sheet": 1, "at": [format!("{}mil", 200 * n), "200mil"], "text": format!("frame {n}")}));
    }
    run(&mut s, "sch.place.text", json!({"sheet": 1, "at": ["1000mil", "5000mil"], "text": "mine"}));
    run(&mut s, "export.altium", json!({"dir": root.join("out")}));

    let mut a = coppercraft_engine::session();
    run(&mut a, "project.new", json!({"name": "L"}));
    run(&mut a, "sch.sheet.add", json!({"name": "Top_2"}));
    for n in 0..12 {
        run(&mut a, "sch.place.text", json!({"sheet": 0, "at": [format!("{}mil", 200 * n), "200mil"], "text": format!("frame {n}")}));
    }
    run(&mut a, "sch.place.text", json!({"sheet": 0, "at": ["1000mil", "5000mil"], "text": "theirs"}));
    run(&mut a, "export.altium", json!({"dir": root.join("foreign")}));
    std::fs::copy(root.join("foreign/Top_2.SchDoc"), root.join("altium/Top_2.SchDoc")).unwrap();
    let text = std::fs::read_to_string(&prj).unwrap();
    std::fs::write(&prj, text + "\r\n[Document3]\r\nDocumentPath=Top_2.SchDoc\r\n").unwrap();

    let v = run(&mut s, "project.altium_changes", json!({}));
    assert_eq!(v["can_keep"], true, "{v:#}");
    let ctx = fake::context();
    let mut sh = Shell::new(&ctx, None);
    sh.session = s;
    sh.altium.link = sh.session.project.altium.clone();
    sh.altium.ask = Some(v);
    let frame = |s: &mut Shell| fake::pass(&ctx, vec![], |ui| s.altium_window(ui.ctx())).0;
    frame(&mut sh);
    let text = frame(&mut sh);
    for wanted in ["Load And Keep My Changes", "Load Altium's, Drop Mine"] {
        assert!(text.iter().any(|t| t.0 == wanted), "no `{wanted}` in {text:?}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// The question explains each answer, and can be closed without the note about saving over Altium.
#[test]
fn the_question_explains_both_answers_without_the_old_foot() {
    let ctx = fake::context();
    let mut s = Shell::new(&ctx, None);
    s.altium.link = s.session.project.altium.clone();
    s.altium.ask = Some(json!({"state": "changed", "asks": [{"object": "Via", "here": "(20.0, 30.0) mm", "there": "(23.0, 30.0) mm"}]}));
    s.altium.moved = true;
    let frame = |s: &mut Shell| fake::pass(&ctx, vec![], |ui| s.altium_window(ui.ctx())).0;
    frame(&mut s);
    let text = frame(&mut s);
    for wanted in [
        "Yes, I copied it over", "Altium's place is taken. The object is there once.",
        "No, I did not", "Both are kept: the one made here and the one in Altium's files.",
    ] {
        assert!(text.iter().any(|t| t.0.contains(wanted)), "no `{wanted}` in {text:?}");
    }
    assert!(!text.iter().any(|t| t.0.contains("not available yet")), "{text:?}");
}

/// File > Export > Altium Project with the originals gone starts from the project's copies and asks
/// for no file; with changed ones the question offers the copies beside new files.
#[test]
fn an_export_without_the_originals_uses_the_copies() {
    let root = std::env::temp_dir().join(format!("cc-altium-copies-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let run = |s: &mut coppercraft_engine::Session, id: &str, v: Value| s.run(id, v).unwrap();
    let mut made = coppercraft_engine::session();
    run(&mut made, "project.new", json!({"name": "L"}));
    run(&mut made, "pcb.board.add", json!({"name": "Board"}));
    run(&mut made, "pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]}));
    run(&mut made, "export.altium", json!({"dir": root.join("altium")}));

    let ctx = fake::context();
    let mut s = Shell::new(&ctx, None);
    s.engine("project.import_altium", json!({"path": root.join("altium/L.PrjPcb")})).unwrap();
    run(&mut s.session, "project.save", json!({"path": root.join("cc/L.ccprj")}));
    let board = root.join("altium/Board.PcbDoc");
    let was = std::fs::read(&board).unwrap();
    // The folder the export was written to, from what the dialogs asked.
    let export = |s: &mut Shell, asked: &mut Vec<String>| {
        *asked = super::super::dialog::take_log();
        s.dispatch("app.export.altium");
        *asked = super::super::dialog::take_log();
        asked.iter().find_map(|l| Some(PathBuf::from(l.strip_prefix("folder: ")?.split_once(" -> ")?.1))).expect("a folder was asked for")
    };
    let mut asked = vec![];

    std::fs::write(&board, [&was[..], b" "].concat()).unwrap();
    let out = export(&mut s, &mut asked);
    assert_eq!((s.asking(), out.join("Board.PcbDoc").exists()), (Some("The Altium Files Have Changed"), false));
    let frame = |s: &mut Shell, events| fake::pass(&ctx, events, |ui| s.confirm_window(ui.ctx())).0;
    frame(&mut s, vec![]);
    let text = frame(&mut s, vec![]);
    let at = text.iter().find(|t| t.0 == "Use The Copies").expect("the button").1.center();
    for events in fake::click(at) {
        frame(&mut s, events);
    }
    assert!(s.asking().is_none() && std::fs::read(out.join("Board.PcbDoc")).unwrap() == was);

    std::fs::rename(root.join("altium"), root.join("away")).unwrap();
    let out = export(&mut s, &mut asked);
    assert!(!asked.iter().any(|l| l.starts_with("open")), "{asked:?}");
    assert!(std::fs::read(out.join("Board.PcbDoc")).unwrap() == was);
    let _ = std::fs::remove_dir_all(&root);
}
