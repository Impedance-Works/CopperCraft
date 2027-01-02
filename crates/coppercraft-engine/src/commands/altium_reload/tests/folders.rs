//! Documents of one file name in different folders of the Altium project. The import calls the
//! first of them by its file name alone, so a new one before it takes that name over.

use super::*;
use coppercraft_model::sch;

/// Write a sheet `Top` with part `r` and a text, and a board `Board` with that part, in `folder`.
fn documents(dir: &Path, folder: &str, r: &str) {
    let mut s = crate::session();
    s.run("project.new", json!({"name": "L"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": r})).unwrap();
    for i in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut i.kind {
            c.unique_id = format!("PARTNO{r}");
        }
    }
    text(&mut s, 0, &format!("sheet in {folder}"));
    // At pin 1.
    s.run("sch.place.port", json!({"sheet": 0, "at": ["800mil", "1000mil"], "name": "SIG"})).unwrap();
    s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [0, 0], "b": ["60mm", "40mm"]})).unwrap();
    s.run("pcb.update_from_schematic", json!({"board": 0})).unwrap();
    place(&mut s, r, "10mm", "10mm");
    let out = dir.join("made");
    s.run("export.altium", json!({"dir": out})).unwrap();
    std::fs::create_dir_all(dir.join("altium").join(folder)).unwrap();
    for f in ["Top.SchDoc", "Board.PcbDoc"] {
        std::fs::copy(out.join(f), dir.join("altium").join(folder).join(f)).unwrap();
    }
    std::fs::remove_dir_all(out).unwrap();
}

fn text(s: &mut Session, sheet: usize, words: &str) {
    s.run("sch.place.text", json!({"sheet": sheet, "at": ["1000mil", format!("{}mil", 3000 + 500 * s.project.sheets[sheet].items.len())], "text": words})).unwrap();
}

/// The project file with the documents in these folders, in this order; nets follow the hierarchy.
fn list(b: &Bench, folders: &[&str]) {
    let docs = folders.iter().flat_map(|f| ["Top.SchDoc", "Board.PcbDoc"].map(|d| format!("{f}\\{d}").trim_start_matches('\\').to_string()));
    let docs: String = docs.enumerate().map(|(k, d)| format!("\r\n[Document{}]\r\nDocumentPath={d}\r\n", k + 1)).collect();
    std::fs::write(&b.prj, format!("[Design]\r\nVersion=1.0\r\nHierarchyMode=2\r\n{docs}")).unwrap();
}

/// A project with these folders, each with a sheet `Top` and a board `Board`: R1 in the first.
fn bench(name: &str, folders: &[&str]) -> Bench {
    let root = std::env::temp_dir().join(format!("coppercraft-altium-folders-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let b = Bench { prj: root.join("altium/L.PrjPcb"), root };
    for (k, f) in folders.iter().enumerate() {
        documents(&b.root, f, &format!("R{}", k + 1));
    }
    list(&b, folders);
    b
}

/// The parts and texts of each sheet, and the parts and vias of each board, by the part first there.
fn held(p: &coppercraft_model::Project) -> Vec<String> {
    let mut out: Vec<String> = p.sheets.iter().map(|s| {
        let words = s.items.iter().filter_map(|i| match &i.kind { sch::Kind::Component(c) => Some(c.designator.clone()), sch::Kind::Text(t) => Some(t.text.clone()), _ => None });
        format!("{}: {}", s.name, words.collect::<Vec<_>>().join(", "))
    }).collect();
    out.extend(p.boards.iter().map(|b| format!("{}: {}, {} vias", b.name, b.components.iter().map(|c| c.designator.clone()).collect::<Vec<_>>().join(", "), b.items.iter().filter(|i| matches!(i.kind, Kind::Via(_))).count())));
    out.sort();
    out
}

fn put_via(s: &mut Session, board: usize) {
    s.run("pcb.place.via", json!({"board": board, "at": ["30mm", "30mm"], "diameter": "0.6mm", "hole": "0.3mm"})).unwrap();
}

impl Bench {
    /// Change the documents in `folder` as Altium would.
    fn in_altium_at(&self, folder: &str, edit: impl FnOnce(&mut Session)) {
        let mut s = crate::session();
        s.run("project.import_altium", json!({"path": self.prj})).unwrap();
        edit(&mut s);
        let out = self.root.join("edited");
        s.run("export.altium", json!({"dir": out})).unwrap();
        for f in ["Top.SchDoc", "Board.PcbDoc"] {
            std::fs::copy(out.join(folder).join(f), self.prj.with_file_name(folder).join(f)).unwrap();
        }
        std::fs::remove_dir_all(out).unwrap();
    }
}

/// Import the files of folder `folder` alone, as Altium has them.
fn alone(dir: &Path, folder: &str) -> Vec<String> {
    let mut out = vec![];
    for f in ["Top.SchDoc", "Board.PcbDoc"] {
        out.extend(held(&coppercraft_altium_import::import(&dir.join(folder).join(f)).unwrap().project));
    }
    out.sort();
    out
}

#[test]
fn a_new_document_before_one_of_its_name_does_not_take_its_place() {
    let b = bench("before", &["A"]);
    let mut s = b.open();
    text(&mut s, 0, "mine on A");
    put_via(&mut s, 0);
    documents(&b.root, "B", "R2");
    list(&b, &["B", "A"]);

    let r = changes(&mut s);
    assert_eq!((&r["can_keep"], &r["both"]), (&json!(true), &json!([])), "{r:#}");
    let said = |v: &Value| v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(said(&r["theirs"]).iter().any(|x| x.contains("sheet Top (B/Top.SchDoc) added")), "{r:#}");
    assert!(!said(&r["theirs"]).iter().any(|x| x.contains("R1") || x.contains("renamed") || x.contains("sheet in A")), "{r:#}");

    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let want = ["Board: R1, 1 vias", "Board: R2, 0 vias", "Top: R1, sheet in A, mine on A", "Top: R2, sheet in B"];
    assert_eq!(held(&s.project), want);
    assert_eq!(changes(&mut s)["state"], "same");

    // Written back, each goes to its own file, and another round starts from there.
    let out = b.root.join("out");
    s.run("export.altium", json!({"dir": out})).unwrap();
    assert_eq!(alone(&out, "A"), [want[0], want[2]]);
    assert_eq!(alone(&out, "B"), [want[1], want[3]]);
    list(&b, &["A", "B"]);
    let r = changes(&mut s);
    assert!(r["theirs"].as_array().unwrap().is_empty() && r["can_keep"] == true, "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(held(&s.project), want);
    s.run("export.altium", json!({"dir": b.root.join("again")})).unwrap();
    assert_eq!(alone(&b.root.join("again"), "A"), [want[0], want[2]]);
}

#[test]
fn dropping_the_changes_here_names_the_new_documents_alone() {
    let b = bench("drop", &["A"]);
    let mut s = b.open();
    text(&mut s, 0, "mine on A");
    documents(&b.root, "B", "R2");
    list(&b, &["B", "A"]);
    let r = s.run("project.reload_altium", json!({"keep": false})).unwrap();
    assert!(!r["loaded"].to_string().contains("renamed") && !r["loaded"].to_string().contains("sheet in A"), "{r:#}");
    assert!(r["dropped"].to_string().contains("mine on A"), "{r:#}");
    assert_eq!(held(&s.project), ["Board: R1, 0 vias", "Board: R2, 0 vias", "Top: R1, sheet in A", "Top: R2, sheet in B"]);
}

/// Taken out of the project in Altium, a document with changes here is not mixed with the other of
/// its name, and nothing is loaded.
#[test]
fn a_removed_document_does_not_leave_its_changes_to_another() {
    let b = bench("removed", &["A", "B"]);
    let mut s = b.open();
    text(&mut s, 0, "mine on A");
    list(&b, &["B"]);
    let was = s.project.clone();
    let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("sheet Top (A/Top.SchDoc) was changed here and removed in Altium"), "{e}");
    assert_eq!(s.project, was);
    // An unrelated one in a third folder is no other place of it either.
    documents(&b.root, "C", "R3");
    list(&b, &["C", "B"]);
    let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("sheet Top (A/Top.SchDoc) was changed here and removed in Altium"), "{e}");
    assert_eq!(s.project, was);
}

/// Moved to another folder it is still the same document; with two copies which one is not known.
#[test]
fn a_moved_document_is_followed_and_two_copies_are_refused() {
    let b = bench("moved", &["A"]);
    let mut s = b.open();
    text(&mut s, 0, "mine on A");
    let altium = b.root.join("altium");
    std::fs::rename(altium.join("A"), altium.join("New")).unwrap();
    list(&b, &["New"]);
    std::fs::create_dir_all(altium.join("Copy")).unwrap();
    for f in ["Top.SchDoc", "Board.PcbDoc"] {
        std::fs::copy(altium.join("New").join(f), altium.join("Copy").join(f)).unwrap();
    }
    list(&b, &["Copy", "New"]);
    let was = s.project.clone();
    let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
    assert!(["A/Top.SchDoc", "Copy/Top.SchDoc", "New/Top.SchDoc"].iter().all(|f| e.contains(f)), "{e}");
    assert_eq!(s.project, was);
    list(&b, &["New"]);
    let there = s.run("project.altium_changes", json!({})).unwrap()["theirs"].to_string();
    assert!(["Top.SchDoc", "Board.PcbDoc"].iter().all(|f| there.contains(&format!("A/{f} is now New/{f}"))), "{there}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(held(&s.project), ["Board: R1, 0 vias", "Top: R1, sheet in A, mine on A"]);
}

/// A sheet made here is not one that Altium has in a folder under the same file name.
#[test]
fn a_sheet_made_here_is_not_one_of_its_name_in_a_folder() {
    let b = bench("made-here", &["A"]);
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    text(&mut s, 1, "mine");
    documents(&b.root, "B", "R2");
    let altium = b.root.join("altium");
    std::fs::rename(altium.join("B/Top.SchDoc"), altium.join("B/Power.SchDoc")).unwrap();
    list(&b, &["A"]);
    let prj = std::fs::read_to_string(&b.prj).unwrap() + "\r\n[Document3]\r\nDocumentPath=B\\Power.SchDoc\r\n";
    std::fs::write(&b.prj, prj).unwrap();
    let was = s.project.clone();
    let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("Power") && e.contains("B/Power.SchDoc"), "{e}");
    assert_eq!(s.project, was);
}

/// What an export took to Altium is found again under the name its document has then.
#[test]
fn an_exported_object_moved_in_altium_stays_on_its_document() {
    let b = bench("exported", &["A"]);
    let mut s = b.open();
    put_via(&mut s, 0);
    let out = b.root.join("out");
    s.run("export.altium", json!({"dir": out})).unwrap();
    for f in ["Top.SchDoc", "Board.PcbDoc"] {
        std::fs::copy(out.join("A").join(f), b.root.join("altium/A").join(f)).unwrap();
    }
    changes(&mut s);
    b.in_altium_at("A", |s| match &mut s.project.boards[0].items.iter_mut().find(|i| matches!(i.kind, Kind::Via(_))).unwrap().kind {
        Kind::Via(v) => v.at.x += 3_000_000,
        k => panic!("{k:?}"),
    });
    documents(&b.root, "B", "R2");
    list(&b, &["B", "A"]);
    let r = changes(&mut s);
    assert_eq!(r["can_keep"], true, "{r:#}");
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(held(&s.project), ["Board: R1, 1 vias", "Board: R2, 0 vias", "Top: R1, sheet in A", "Top: R2, sheet in B"]);
}

/// The top sheet set here stays the top when its name goes to another one.
#[test]
fn the_top_sheet_stays_the_top() {
    let b = bench("top", &["A"]);
    let mut s = b.open();
    s.run("sch.set_top_sheet", json!({"sheet": 0})).unwrap();
    documents(&b.root, "B", "R2");
    list(&b, &["B", "A"]);
    s.run("project.reload_altium", json!({"keep": true})).unwrap();
    let top = coppercraft_connect::top::top_sheet(&s.project).unwrap();
    assert!(s.project.sheets[top].items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1")), "{:?}", s.project.params);
}

/// A sheet `Main` beside the project, with a symbol for each file; its entry is on the net FROM0, FROM1.
fn main_sheet(b: &Bench, files: [&str; 2]) {
    let mut s = crate::session();
    s.run("project.new", json!({"name": "L"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    for (k, file) in files.iter().enumerate() {
        let y = 3000 + 2000 * k;
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", format!("{y}mil")], "size": ["1000mil", "1000mil"], "name": format!("U{k}"), "file": file, "entries": [{"name": "SIG", "offset": "500mil"}]})).unwrap();
        let y = format!("{}mil", y - 500);
        s.run("sch.place.wire", json!({"sheet": 0, "points": [["2000mil", y], ["3000mil", y]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": ["2500mil", y], "text": format!("FROM{k}")})).unwrap();
    }
    let out = b.root.join("made");
    s.run("export.altium", json!({"dir": out})).unwrap();
    std::fs::copy(out.join("Main.SchDoc"), b.prj.with_file_name("Main.SchDoc")).unwrap();
    std::fs::remove_dir_all(out).unwrap();
}

fn list_with_main(b: &Bench, folders: &[&str]) {
    list(b, folders);
    let prj = std::fs::read_to_string(&b.prj).unwrap() + "\r\n[Document9]\r\nDocumentPath=Main.SchDoc\r\n";
    std::fs::write(&b.prj, prj).unwrap();
}

/// Each symbol's net goes to the sheet in the folder it names, whatever the order of the list.
#[test]
fn a_symbol_with_its_folder_keeps_its_sheet() {
    let b = bench("symbols", &["A", "B"]);
    main_sheet(&b, ["A\\Top.SchDoc", "B\\Top.SchDoc"]);
    list_with_main(&b, &["A", "B"]);
    let mut s = b.open();
    let on = |s: &Session| {
        let nets = coppercraft_connect::netlist(&s.project);
        ["FROM0", "FROM1"].map(|n| nets.get(n).map(|n| n.pins.iter().map(|p| p.designator.clone()).collect::<Vec<_>>().join(",")).unwrap_or_default())
    };
    assert_eq!(on(&s), ["R1", "R2"]);
    text(&mut s, 0, "mine on A");
    list_with_main(&b, &["B", "A"]);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert!(!r["warnings"].to_string().contains("sheet symbol"), "{r:#}");
    assert_eq!(on(&s), ["R1", "R2"]);
}

/// One that says only the file name, or a folder that has no such sheet, fits both.
#[test]
fn a_symbol_that_fits_two_sheets_is_said_with_both() {
    for (name, file) in [("bare", "Top.SchDoc"), ("elsewhere", "C\\Top.SchDoc")] {
        let b = bench(name, &["A", "B"]);
        main_sheet(&b, [file, file]);
        list_with_main(&b, &["A", "B"]);
        let mut s = b.session();
        let r = s.run("project.import_altium", json!({"path": b.prj})).unwrap();
        let said = r["warnings"].as_array().unwrap().iter().filter(|w| w.as_str().is_some_and(|w| w.contains("Top.SchDoc") && w.contains("B/Top.SchDoc") && w.contains("2 sheets"))).count();
        assert_eq!(said, 2, "{file}: {r:#}");
    }
}

/// The top sheet stays the top when it takes its bare file name back.
#[test]
fn the_top_sheet_stays_the_top_there_and_back() {
    let b = bench("topback", &["A"]);
    let mut s = b.open();
    s.run("sch.set_top_sheet", json!({"sheet": 0})).unwrap();
    documents(&b.root, "B", "R2");
    for order in [["B", "A"], ["A", "B"]] {
        list(&b, &order);
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        let top = coppercraft_connect::top::top_sheet(&s.project).map(|t| s.project.sheets[t].file.clone());
        let r1 = s.project.sheets.iter().find(|x| x.items.iter().any(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R1"))).map(|x| x.file.clone());
        assert!(top.is_some() && top == r1, "{order:?}: {top:?} {:?}", s.project.params);
    }
}

/// Unrelated circuits drawn on one company frame are not one document that was moved.
#[test]
fn a_shared_frame_does_not_make_two_circuits_one() {
    let b = bench("frame", &["A"]);
    documents(&b.root, "C", "R3");
    for f in ["A", "C"] {
        list(&b, &[f]);
        b.in_altium_at(f, |s| for n in 0..12 {
            s.run("sch.place.text", json!({"sheet": 0, "at": [format!("{}mil", 200 * n), "200mil"], "text": format!("frame {n}")})).unwrap();
        });
    }
    list(&b, &["A"]);
    let mut s = b.open();
    text(&mut s, 0, "mine on A");
    list(&b, &["C"]);
    let was = held(&s.project);
    let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("A/Top.SchDoc") && e.contains("C/Top.SchDoc"), "{e}");
    assert_eq!(held(&s.project), was);
}

/// A sheet made here keeps its file name when an imported one of that name gives it up, and is not
/// taken for the one Altium has there.
#[test]
fn a_sheet_made_here_is_not_the_new_one_beside_the_project() {
    let b = bench("beside", &["A"]);
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    text(&mut s, 1, "second");
    documents(&b.root, "", "R2");
    list(&b, &["A", ""]);
    let was = held(&s.project);
    let e = s.run("project.reload_altium", json!({"keep": true})).unwrap_err().to_string();
    assert!(e.contains("was made here"), "{e}");
    assert_eq!(held(&s.project), was);
}

/// A top sheet that Altium's project has no more is said, as the netlist then has every sheet.
#[test]
fn a_top_sheet_that_is_gone_is_said() {
    let b = bench("topgone", &["A", "B"]);
    let mut s = b.open();
    s.run("sch.set_top_sheet", json!({"sheet": 0})).unwrap();
    list(&b, &["B"]);
    let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
    assert_eq!(coppercraft_connect::top::top_sheet(&s.project), None);
    assert!(r["warnings"].to_string().contains("Top was the top sheet and is not any more"), "{r:#}");
}

/// A sheet and a board made here under the names of imported ones are exported under free names,
/// which the export says, and are the same ones when they come back.
#[test]
fn documents_made_here_under_a_name_that_is_taken_are_exported_and_come_back() {
    for (name, folder) in [("free1", "A"), ("free2", "")] {
        let b = bench(name, &[folder]);
        let mut s = b.open();
        s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
        s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R77"})).unwrap();
        text(&mut s, 1, "second");
        s.run("pcb.board.add", json!({"name": "Board"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 1, "a": [0, 0], "b": ["60mm", "40mm"]})).unwrap();
        put_via(&mut s, 1);
        let out = b.root.join("out");
        let r = s.run("export.altium", json!({"dir": out})).unwrap();
        for f in ["Top_2.SchDoc", "Board_2.PcbDoc"] {
            assert!(r["files"].to_string().contains(f) && r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().starts_with(&format!("{f}: this is the"))), "{r:#}");
        }
        assert_eq!(r["unwritten"], json!([]));
        for f in r["files"].as_array().unwrap() {
            std::fs::copy(out.join(f.as_str().unwrap()), b.root.join("altium").join(f.as_str().unwrap())).unwrap();
        }
        s.run("project.reload_altium", json!({"keep": true})).unwrap();
        let now = held(&s.project);
        assert_eq!((s.project.sheets.len(), s.project.boards.len()), (2, 2), "{now:?}");
        assert!(now.contains(&"Top_2: R77, second".to_string()) && now.contains(&"Board_2: , 1 vias".to_string()), "{now:?}");
    }
}

/// An export of one document names each sheet and board that it did not write.
#[test]
fn an_export_of_one_document_names_what_it_leaves_out() {
    let b = bench("lone", &[""]);
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Power"})).unwrap();
    let r = s.run("export.altium", json!({"dir": b.root.join("out"), "source": b.root.join("altium/Top.SchDoc")})).unwrap();
    let left: Vec<&str> = r["unwritten"].as_array().unwrap().iter().map(|u| u["object"].as_str().unwrap()).collect();
    assert_eq!(left, ["sheet Top", "sheet Power", "board Board"], "{r:#}");
    assert_eq!(r["files"], json!(["Top.SchDoc"]));
}

/// Put a sheet `Top_2` drawn in Altium, with the parts and 12 frame texts, beside the project.
fn foreign_top_2(b: &Bench, parts: &[(&str, i32)]) {
    let mut a = crate::session();
    a.run("project.new", json!({"name": "L"})).unwrap();
    a.run("sch.sheet.add", json!({"name": "Top_2"})).unwrap();
    framed(&mut a, 0, parts, "theirs");
    // Altium gives its own ids; an export makes them from the file and the part.
    for i in &mut a.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut i.kind {
            c.unique_id = format!("ALTIUM{}", c.designator);
        }
    }
    a.run("export.altium", json!({"dir": b.root.join("foreign")})).unwrap();
    std::fs::copy(b.root.join("foreign/Top_2.SchDoc"), b.root.join("altium/Top_2.SchDoc")).unwrap();
    let prj = std::fs::read_to_string(&b.prj).unwrap();
    std::fs::write(&b.prj, prj + "\r\n[Document3]\r\nDocumentPath=Top_2.SchDoc\r\n").unwrap();
}

fn framed(s: &mut Session, sheet: usize, parts: &[(&str, i32)], words: &str) {
    for (r, x) in parts {
        s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [format!("{x}mil"), "1000mil"], "designator": r})).unwrap();
    }
    for n in 0..12 {
        s.run("sch.place.text", json!({"sheet": sheet, "at": [format!("{}mil", 200 * n), "200mil"], "text": format!("frame {n}")})).unwrap();
    }
    s.run("sch.place.text", json!({"sheet": sheet, "at": ["1000mil", "5000mil"], "text": words})).unwrap();
}

/// A `Top_2` that was drawn in Altium is not the sheet `Top` made here, however alike: that one was
/// never exported, so both are kept; once exported, it cannot be told, and keeping mine still keeps
/// both, with Altium's as another.
#[test]
fn another_top_2_in_altium_is_not_the_sheet_made_here() {
    type Parts = &'static [(&'static str, i32)];
    let cases: [(Parts, Parts); 4] = [(&[("R77", 1000)], &[]), (&[], &[("R5", 2000)]), (&[], &[]), (&[("R7", 1000)], &[("R7", 1000), ("R8", 3000), ("R9", 5000)])];
    for (n, (mine, theirs)) in cases.into_iter().enumerate() {
        for exported in [false, true] {
            let b = bench(&format!("foreign{n}{exported}"), &["A"]);
            let mut s = b.open();
            s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
            framed(&mut s, 1, mine, "mine");
            if exported {
                s.run("export.altium", json!({"dir": b.root.join("out")})).unwrap();
            }
            foreign_top_2(&b, theirs);
            if exported {
                let r = changes(&mut s);
                assert_eq!(r["can_keep"], true, "{n}: {r:#}");
                let next = r["next"].as_str().unwrap();
                assert!(next.contains("\"keep\": true") && next.contains("\"keep\": false"), "{n}: {next}");
                let said = r["warnings"].to_string();
                assert!(said.contains("Top.SchDoc made here was exported as Top_2.SchDoc") && said.contains("keeps both"), "{n}: {said}");
                let e = s.run("project.reload_altium", json!({})).unwrap_err().to_string();
                assert!(e.contains("\"keep\": true") && e.contains("\"keep\": false"), "{n}: {e}");
            }
            let r = s.run("project.reload_altium", json!({"keep": true})).unwrap();
            assert_eq!(r["warnings"].to_string().contains("Both are in the design now"), exported, "{n}: {r:#}");
            let kept = r["kept"].to_string();
            assert!(kept.contains("Top (made here)") && !kept.contains("A/Top.SchDoc"), "{n}: {kept}");
            let now = held(&s.project);
            assert!(s.project.sheets.len() == 3 && !now.iter().any(|x| x.contains("mine") && x.contains("theirs")), "{n}: {now:?}");
        }
    }
}

/// Files that came from an export keep a sheet made here beside a same-named export in them too.
#[test]
fn an_ambiguous_sheet_is_kept_beside_altiums_when_the_files_come_from_the_export() {
    let b = bench("aside-export", &["A"]);
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    framed(&mut s, 1, &[("R77", 1000)], "mine");
    s.run("export.altium", json!({"dir": b.root.join("out")})).unwrap();
    foreign_top_2(&b, &[("R5", 2000)]);
    let r = changes(&mut s);
    assert_eq!(r["can_keep"], true, "{r:#}");
    let r = s.run("project.reload_altium", json!({"keep": true, "from_export": true})).unwrap();
    let now = held(&s.project);
    assert_eq!(s.project.sheets.len(), 3, "{r:#} {now:?}");
    assert!(now.iter().any(|x| x.contains("R77") && x.contains("mine")), "{now:?}");
    assert!(now.iter().any(|x| x.contains("R5") && x.contains("theirs")), "{now:?}");
}

/// When an exported sheet may be another in Altium, taking Altium's drops the one made here.
#[test]
fn taking_altiums_sheet_drops_the_one_made_here() {
    let b = bench("take-theirs", &["A"]);
    let mut s = b.open();
    s.run("sch.sheet.add", json!({"name": "Top"})).unwrap();
    framed(&mut s, 1, &[("R77", 1000)], "mine");
    s.run("export.altium", json!({"dir": b.root.join("out")})).unwrap();
    foreign_top_2(&b, &[("R5", 2000)]);
    let r = changes(&mut s);
    assert_eq!(r["can_keep"], true, "{r:#}");
    let r = s.run("project.reload_altium", json!({"keep": false})).unwrap();
    let now = held(&s.project);
    assert!(s.project.sheets.len() == 2 && now.iter().any(|x| x.contains("theirs")) && !now.iter().any(|x| x.contains("mine")), "{r:#} {now:?}");
    assert_eq!(changes(&mut s)["state"], "same");
}
