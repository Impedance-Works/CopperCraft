//! export.altium says what it did not write back, and nothing for an untouched project.

use coppercraft_engine::Session;
use coppercraft_model::sch::Kind;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn export(s: &mut Session, dir: &Path, source: Option<&Path>) -> Vec<String> {
    let mut a = json!({"dir": dir});
    if let Some(p) = source {
        a["source"] = json!(p);
    }
    let r: Value = s.run("export.altium", a).unwrap();
    r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

/// An Altium project on disk with sheets Main and Spare (a port and a part on Main) and a board.
fn original(dir: &Path) -> PathBuf {
    let mut s = coppercraft_engine::session();
    for (id, params) in [
        ("project.new", json!({"name": "W"})),
        ("sch.sheet.add", json!({"name": "Main"})),
        ("sch.sheet.add", json!({"name": "Spare"})),
        ("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1"})),
        ("sch.place.port", json!({"sheet": 0, "at": ["2000mil", "2000mil"], "name": "SIG"})),
        ("pcb.board.add", json!({"name": "Main"})),
    ] {
        s.run(id, params).unwrap();
    }
    export(&mut s, dir, None);
    dir.join("W.PrjPcb")
}

#[test]
fn what_is_not_written_back_is_warned_about() {
    let root = std::env::temp_dir().join(format!("cc-writeback-warnings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let prj = original(&root.join("in"));
    let mut s = coppercraft_engine::session();
    s.run("project.import_altium", json!({"path": prj})).unwrap();
    assert!(s.came_from_altium());
    // Unedited: no warnings.
    assert_eq!(export(&mut s, &root.join("same"), Some(&prj)), Vec::<String>::new());

    // Variants are written, and an alternate part with its symbol, so nothing is left to do.
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.alternate", json!({"designator": "R1", "part": "CAP-0603"})).unwrap();
    assert_eq!(export(&mut s, &root.join("variants"), Some(&prj)), Vec::<String>::new());
    s.project.altium = None;
    assert!(!export(&mut s, &root.join("variants-new"), None).iter().any(|w| w.contains("alternate")));
    for dir in ["variants", "variants-new"] {
        let back = coppercraft_altium_import::import(&root.join(dir).join("W.PrjPcb")).unwrap().project;
        let v = coppercraft_connect::variants::view(&back, Some("Lite"), None).unwrap();
        assert!(v.alternate("R1").is_some(), "{dir}: {v:?}");
        assert!(root.join(dir).join("W.PrjPcbVariants").is_file(), "{dir}");
    }
    s.project.variants.clear();

    // A sheet and a board added, another sheet removed.
    s.run("sch.sheet.add", json!({"name": "Extra"})).unwrap();
    s.run("pcb.board.add", json!({"name": "Daughter"})).unwrap();
    let spare = s.project.sheets.iter().position(|x| x.name == "Spare").unwrap();
    s.project.sheets.remove(spare);
    let w = export(&mut s, &root.join("docs"), Some(&prj));
    assert!(w.len() == 1 && w[0].contains("Spare.SchDoc"), "{w:?}");
    assert!(root.join("docs/Extra.SchDoc").is_file() && root.join("docs/Daughter.PcbDoc").is_file());
    // A lone sheet as the source says nothing about boards.
    let w = export(&mut s, &root.join("lone"), Some(&prj.with_file_name("Main.SchDoc")));
    assert!(w.iter().any(|w| w.contains("Extra.ccsch")) && !w.iter().any(|w| w.contains("PcbDoc")), "{w:?}");

    // Sheet settings, a port's font, an off-sheet connector and a new copy of a part.
    let main = &mut s.project.sheets[0];
    main.size = main.size + main.size;
    main.system_font.size = 5_080_000;
    main.params.push(coppercraft_model::Param { name: "Rev".into(), value: "B".into() });
    let mut part = None;
    for it in &mut main.items {
        match &mut it.kind {
            Kind::Port(p) => p.font.size = 5_080_000,
            Kind::Component(_) => part = Some(it.clone()),
            _ => {}
        }
    }
    let mut part = part.unwrap();
    part.origin = None;
    part.id = s.project.new_id();
    let Kind::Component(c) = &mut part.kind else { unreachable!() };
    (c.designator, c.unique_id) = ("R2".into(), "ABCDEFGH".into());
    c.placement.at.x += 5_080_000;
    s.project.sheets[0].items.push(part);
    s.run("sch.place.off_sheet_connector", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "name": "FAR"})).unwrap();
    let w = export(&mut s, &root.join("sheet"), Some(&prj)).join("\n");
    for what in ["off-sheet connector", "FAR"] {
        assert!(w.contains(what), "{what}: {w}");
    }
    // The new part keeps its unique id, which is what the board links it by.
    let back = coppercraft_altium_import::import(&root.join("sheet/Main.SchDoc")).unwrap().project;
    let ids: Vec<String> = back.sheets[0].items.iter().filter_map(|i| match &i.kind {
        Kind::Component(c) if c.designator == "R2" => Some(c.unique_id.clone()),
        _ => None,
    }).collect();
    assert_eq!(ids, ["ABCDEFGH"]);

    // From scratch: off-sheet connectors, panels and the types of parameters are warned about too.
    s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [0, 0], "params": {"MaxCurrent": 3}, "types": {"MaxCurrent": "Integer"}})).unwrap();
    let child = s.project.boards[0].name.clone();
    s.run("pcb.board.add", json!({"name": "Panel"})).unwrap();
    let id = s.project.new_id();
    let at = Default::default();
    s.project.boards.last_mut().unwrap().arrays.push(coppercraft_model::pcb::EmbeddedBoard { id, child, at, rows: 2, cols: 2, spacing: at, rotation: 0.0, mirror: false });
    s.project.altium = None;
    let w = export(&mut s, &root.join("new"), None).join("\n");
    assert!(w.contains("`source`"), "{w}");
    assert!(w.contains("FAR") && w.contains("panel") && w.contains("Panel"), "{w}");
    assert!(w.contains("parameter MaxCurrent is written without its type"), "{w}");

    // An import from before revisions were recorded is still known to be one.
    s.project.sheets.iter_mut().for_each(|x| x.imported = 0);
    s.project.boards.iter_mut().for_each(|x| x.imported = 0);
    assert!(s.came_from_altium());
    let mut new = coppercraft_engine::session();
    new.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    new.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": [0, 0]})).unwrap();
    assert!(!new.came_from_altium());
    std::fs::remove_dir_all(&root).ok();
}

/// #584: a part left open from the old project is closed by the import, as project.new and
/// project.open close it, so it cannot be saved into the imported project's library.
#[test]
fn importing_closes_the_parts_left_open() {
    let root = std::env::temp_dir().join(format!("cc-import-closes-parts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let prj = original(&root.join("in"));
    let mut s = coppercraft_engine::session();
    s.run("part.open", json!({"part": "RES-0603", "as": "MINE"})).unwrap();
    let out = s.run("project.import_altium", json!({"path": prj})).unwrap();
    assert_eq!(out["parts_closed"], json!(["MINE"]), "{out}");
    assert!(s.editing.is_empty());
    assert!(s.run("part.save", json!({"part": "MINE"})).is_err(), "nothing of the old project is left to save into this one");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn check_levels_go_into_the_project_file_and_come_back() {
    let root = std::env::temp_dir().join(format!("cc-writeback-levels-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let prj = original(&root.join("in"));
    let mut s = coppercraft_engine::session();
    s.run("project.import_altium", json!({"path": prj})).unwrap();
    // A port and no sheet symbols: the file says the Global we used, not an Automatic that Altium reads as Flat.
    assert_eq!(s.project.params.iter().map(|p| (p.name.as_str(), p.value.as_str())).collect::<Vec<_>>(), [("NetIdentifierScope", "Global")]);
    s.run("sch.erc.set_level", json!({"kind": "net_short", "level": "Fatal Error"})).unwrap();
    s.run("sch.erc.set_matrix", json!({"a": "Passive", "b": "Unconnected", "level": "Error"})).unwrap();
    assert_eq!(export(&mut s, &root.join("out"), Some(&prj)), Vec::<String>::new());
    let (was, now) = (std::fs::read_to_string(&prj).unwrap(), std::fs::read_to_string(root.join("out/W.PrjPcb")).unwrap());
    let changed: Vec<&str> = now.lines().zip(was.lines()).filter(|(a, b)| a != b).map(|(a, _)| a).collect();
    assert_eq!(changed, ["Type14=3", "L5=NNNNNNNNNNNNNNNNE", "L17=WNNNENNWWNNNWWWWN"]);
    let mut again = coppercraft_engine::session();
    again.run("project.import_altium", json!({"path": root.join("out/W.PrjPcb")})).unwrap();
    assert_eq!(again.project.params, s.project.params);
    // A check Altium does not have stays with us, and the export says so.
    s.run("sch.erc.set_level", json!({"kind": "overlapping_text", "level": "Warning"})).unwrap();
    let w = export(&mut s, &root.join("ours"), Some(&prj));
    assert!(w.len() == 1 && w[0].contains("overlapping_text") && w[0].contains(".ccprj"), "{w:?}");
    std::fs::remove_dir_all(&root).ok();
}

/// Tracks from 200 to 400 to 800 mil on net A, in an Altium board where the first has a solder mask
/// opening of its own if `opening`, and a branch at the joint. The branch is deleted here and the
/// board exported over the file: the length in mil of each track then, and the warnings.
fn without_the_branch(root: &Path, opening: bool, older: bool) -> (Vec<i32>, Vec<String>) {
    use coppercraft_altium::ole::{Compound, Stream};
    use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord, Records, build};
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", "A")]));
    for (a, b) in [((200, 200), (400, 200)), ((400, 200), (800, 200)), ((400, 200), (400, 500))] {
        let mut t = build::track();
        t.set_layer_id(1);
        t.set_net(Some(0));
        t.set_x1(a.0 * 10_000); t.set_y1(a.1 * 10_000); t.set_x2(b.0 * 10_000); t.set_y2(b.1 * 10_000); t.set_width(100_000);
        doc.tracks_mut().push(t);
    }
    let mut file = doc.to_compound();
    if opening {
        let rec = PropRecord::from_pairs(&[("PRIMITIVEINDEX", "0"), ("PRIMITIVEOBJECTID", "Track"), ("TYPE", "Mask"), ("PASTEMASKEXPANSIONMODE", "None"), ("SOLDERMASKEXPANSIONMODE", "Manual"), ("SOLDERMASKEXPANSION_MANUAL", "4mil")]);
        for (name, data) in [("Header", vec![1, 0, 0, 0]), ("Data", Records { items: vec![rec], tail: vec![] }.encode())] {
            file.streams.push(Stream { path: format!("/ExtendedPrimitiveInformation/{name}"), data });
        }
    }
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root).unwrap();
    let src = root.join("Board.PcbDoc");
    file.write(&src).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("project.import_altium", json!({"path": src})).unwrap();
    let b = &mut s.project.boards[0];
    if older {
        b.own_settings.clear();
        b.imported = coppercraft_altium_import::OWN_REV - 1;
    }
    let branch = b.items.iter().find(|i| i.origin.as_ref().is_some_and(|o| o.stream == "Tracks6" && o.index == 2)).unwrap().id.0;
    s.run("edit.delete", json!({"items": [{"in": "board", "board": 0, "id": branch}]})).unwrap();
    let warnings = export(&mut s, &root.join("out"), Some(&src));
    let out = PcbDoc::read(&root.join("out/Board.PcbDoc")).unwrap();
    let records = out.compound.stream("/ExtendedPrimitiveInformation/Data");
    if opening && !older {
        assert_eq!(records, file.stream("/ExtendedPrimitiveInformation/Data"), "the opening is as it was");
    }
    (out.tracks().iter().map(|t| (t.x2() - t.x1()).abs() / 10_000).collect(), warnings)
}

#[test]
fn a_track_with_an_opening_of_its_own_is_not_joined() {
    let root = std::env::temp_dir().join(format!("cc-own-opening-{}", std::process::id()));
    assert_eq!(without_the_branch(&root, true, false), (vec![200, 400], vec![]));
    assert_eq!(without_the_branch(&root, false, false), (vec![600], vec![]), "plain ones are");
    // An import from before these were noted joins them, and the export says so.
    let (left, said) = without_the_branch(&root, true, true);
    assert!(left == [600] && said.iter().any(|w| w.contains("1 track(s) that have a solder mask or paste opening")), "{left:?} {said:?}");
    assert_eq!(without_the_branch(&root, false, true), (vec![600], vec![]));
    std::fs::remove_dir_all(&root).ok();
}
