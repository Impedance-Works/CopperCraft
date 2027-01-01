//! An edit reaches the Altium file as far as it can be written, in the file it belongs to, and a
//! refused export leaves what was there (#688). Hand-made projects.

use coppercraft_altium::pcb::PcbDoc;
use coppercraft_altium::sch::SchDoc;
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export, export_new};
use coppercraft_model::geom::{BoardPlacement, Point, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint};
use coppercraft_model::sch::{Component, Item, Kind, Sheet, SheetSymbol};
use coppercraft_model::{Id, Param, Project};
use std::path::{Path, PathBuf};

/// An empty folder for the test `name`.
fn folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

/// A project of a sheet with part R1 and a board with part R1, as read from new Altium files.
fn original(dir: &Path) -> (Project, PathBuf) {
    let param = |name: &str, value: &str| Param { name: name.into(), value: value.into() };
    let c = Component { designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: "Res".into(), description: "A resistor".into(), params: vec![param("Value", "10k"), param("Note", "none")], footprints: vec!["R0402".into()], unique_id: String::new(), shown: None, attrs: Default::default() };
    let part = Item { id: Id(2), origin: None, style: Default::default(), kind: Kind::Component(c) };
    let mut p = Project::new("P");
    p.sheets.push(Sheet { id: Id(1), name: "Top".into(), file: "Top.SchDoc".into(), size: Point { x: 279_400_000, y: 215_900_000 }, items: vec![part.into()], ..Default::default() }.into());
    let on_board = Placed { id: Id(3), origin: None, designator: "R1".into(), placement: BoardPlacement { at: pt(10_160_000, 10_160_000), rotation: 0.0, mirror: false }, footprint: Footprint { name: "R0402".into(), ..Default::default() }, params: vec![param("Description", "A resistor")], unique_id: String::new(), locked: false, part: String::new() };
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), components: vec![on_board.into()], ..Default::default() }.into());
    export_new(&p, dir).unwrap();
    let src = dir.join("P.PrjPcb");
    (import(&src).unwrap().project, src)
}

fn part(p: &mut Project, sheet: usize) -> &mut Component {
    p.sheets[sheet].items.iter_mut().find_map(|i| if let Kind::Component(c) = &mut i.kind { Some(c) } else { None }).unwrap()
}

fn value(c: &Component, name: &str) -> String {
    c.params.iter().find(|p| p.name == name).unwrap().value.clone()
}

fn set(c: &mut Component, name: &str, to: &str) {
    c.params.iter_mut().find(|p| p.name == name).unwrap().value = to.into();
}

#[test]
fn a_part_with_one_edit_that_cannot_be_written_still_gets_the_others() {
    let tmp = folder("part");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    let c = part(&mut p, 0);
    let at = c.placement.at + pt(25_400_000, 0);
    (c.placement.at, c.placement.rotation, c.designator) = (at, 90.0, "R7".into());
    c.attrs.locked = true;
    c.params.push(Param { name: "Extra".into(), value: "1".into() });
    set(c, "Value", "22k");
    set(c, "Note", "a|b");
    let r = export(&p, &src, &dir.join("out")).unwrap();
    let named: Vec<&String> = r.warnings.iter().filter(|w| w.contains("part R7")).collect();
    assert!(named.len() == 1 && ["locks", "a | or a line break"].iter().all(|w| named[0].contains(w)) && !named[0].contains("parameters"), "{:?}", r.warnings);
    assert!(!named[0].contains("no longer meet"), "it is where its wires are");
    let mut back = import(&dir.join("out/P.PrjPcb")).unwrap().project;
    let c = part(&mut back, 0);
    assert_eq!((c.placement.at, c.placement.rotation, c.designator.as_str(), value(c, "Value").as_str(), value(c, "Note").as_str(), value(c, "Extra").as_str()), (at, 90.0, "R7", "22k", "none", "1"));
}

#[test]
fn a_part_loses_a_parameter_gets_another_and_has_another_footprint() {
    let tmp = folder("records");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    let c = part(&mut p, 0);
    c.params.retain(|p| p.name != "Note");
    c.params.extend([("Rated", "50V"), ("Shelf", "A3"), ("_Footprint", "R0603")].map(|(n, v)| Param { name: n.into(), value: v.into() }));
    (c.footprints, c.description) = (vec!["R0603".into()], "A bigger one".into());
    let r = export(&p, &src, &dir.join("out")).unwrap();
    assert!(!r.warnings.iter().any(|w| w.contains("part R1")), "{:?}", r.warnings);
    let mut back = import(&dir.join("out/P.PrjPcb")).unwrap().project;
    let c = part(&mut back, 0);
    let mut names: Vec<_> = c.params.iter().filter(|p| !p.name.starts_with('_')).map(|p| (p.name.as_str(), p.value.as_str())).collect();
    names.sort_unstable();
    assert_eq!(names, [("Comment", "=Value"), ("Rated", "50V"), ("Shelf", "A3"), ("Value", "10k")], "with the Comment a new file gives a part");
    assert_eq!((c.footprints.as_slice(), c.description.as_str()), (["R0603".to_string()].as_slice(), "A bigger one"));
    // Only what was asked: every other record is there as it was, and every owner is a record before its own.
    let [was, now] = ["in", "out"].map(|d| SchDoc::read(&dir.join(d).join("Top.SchDoc")).unwrap());
    assert_eq!(now.objects().len(), was.objects().len() + 1);
    assert!(now.objects().iter().enumerate().all(|(k, r)| r.owner_index().is_none_or(|o| o < k)));
}

#[test]
fn texts_that_are_not_plain_ascii_are_written_and_a_bar_does_not_split_a_record() {
    let tmp = folder("texts");
    let dir = tmp.path().to_path_buf();
    let (mut p, mut src) = original(&dir.join("in"));
    // Each written over the one before: a value all of Windows-1252, one that is not, and plain again.
    for (k, text) in ["10 \u{b5}F \u{b1}5%", "4.7 k\u{3a9}", "33k"].into_iter().enumerate() {
        set(part(&mut p, 0), "Value", text);
        let d = p.boards[0].components[0].params.iter_mut().find(|p| p.name == "Description").unwrap();
        d.value = text.into();
        let to = dir.join(k.to_string());
        let r = export(&p, &src, &to).unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let raw = SchDoc::read(&to.join("Top.SchDoc")).unwrap();
        let rec = raw.objects().iter().find(|r| r.get_str("NAME").as_deref() == Some("Value")).unwrap();
        assert_eq!((rec.get("%UTF8%TEXT"), rec.get_str("TEXT").as_deref()), ((!text.is_ascii()).then_some(text.as_bytes()), Some(text)));
        src = to.join("P.PrjPcb");
        p = import(&src).unwrap().project;
        assert_eq!(value(part(&mut p, 0), "Value"), text);
        assert_eq!(coppercraft_model::param(&p.boards[0].components[0].params, "Description"), Some(text));
    }
    let count = |f: &Path| PcbDoc::read(f).unwrap().components()[0].pairs().len();
    let was = count(&src.with_file_name("B.PcbDoc"));
    p.boards[0].components[0].designator = "R|LOCKED=TRUE".into();
    let to = dir.join("bar");
    let r = export(&p, &src, &to).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("has a | in its")), "{:?}", r.warnings);
    assert_eq!(count(&to.join("B.PcbDoc")), was);
}

/// `original` with its two documents once in folder `A` and once in `B`.
fn twins(dir: &Path) -> (Project, PathBuf) {
    let (_, src) = original(&dir.join("one"));
    let to = dir.join("in");
    let mut prj = "[Design]\r\nVersion=1.0\r\n".to_string();
    for (k, (at, file)) in [("A", "Top.SchDoc"), ("A", "B.PcbDoc"), ("B", "Top.SchDoc"), ("B", "B.PcbDoc")].into_iter().enumerate() {
        std::fs::create_dir_all(to.join(at)).unwrap();
        std::fs::copy(src.with_file_name(file), to.join(at).join(file)).unwrap();
        prj += &format!("\r\n[Document{}]\r\nDocumentPath={at}\\{file}\r\n", k + 1);
    }
    let src = to.join("P.PrjPcb");
    std::fs::write(&src, prj).unwrap();
    (import(&src).unwrap().project, src)
}

#[test]
fn documents_of_one_name_in_two_folders_keep_to_their_own_edits() {
    let tmp = folder("twins");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = twins(&dir);
    assert_eq!(p.sheets.iter().map(|s| (s.name.as_str(), s.file.as_str())).collect::<Vec<_>>(), [("Top", "Top.SchDoc"), ("Top", "B/Top.SchDoc")]);
    set(part(&mut p, 1), "Value", "22k");
    p.boards[1].components[0].locked = true;
    let to = dir.join("out");
    let r = export(&p, &src, &to).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let same = |f: &str| std::fs::read(to.join(f)).unwrap() == std::fs::read(src.with_file_name(f)).unwrap();
    assert_eq!(["A/Top.SchDoc", "A/B.PcbDoc", "B/Top.SchDoc", "B/B.PcbDoc"].map(same), [true, true, false, false]);
    let mut back = import(&to.join("P.PrjPcb")).unwrap().project;
    assert_eq!([0, 1].map(|k| value(part(&mut back, k), "Value")), ["10k", "22k"]);
    assert_eq!([0, 1].map(|k| back.boards[k].components[0].locked), [false, true]);

    // The first one taken out of the design does not hand its file to the second.
    p.sheets.remove(0);
    let r = export(&p, &src, &dir.join("less")).unwrap();
    assert!(r.warnings.iter().any(|w| w.starts_with("Top.SchDoc: no longer in the design")), "{:?}", r.warnings);
    assert_eq!(value(part(&mut import(&dir.join("less/P.PrjPcb")).unwrap().project, 0), "Value"), "10k");

    // Imported before they were told apart: which is which is not known.
    p.sheets[0].imported = 2;
    p.sheets[0].file = "Top.SchDoc".into();
    let e = export(&p, &src, &dir.join("old")).unwrap_err().to_string();
    assert!(e.contains("more than one document called Top.SchDoc") && !dir.join("old").exists(), "{e}");
}

/// A sheet over the two sheets of one name: its symbols both say Top.SchDoc.
#[test]
fn symbols_for_two_sheets_of_one_file_name_are_said_and_can_be_told_apart() {
    let tmp = folder("twin-symbols");
    let dir = tmp.path().to_path_buf();
    let (_, src) = twins(&dir);
    let symbol = |id: u64, name: &str, y: i64| Item { id: Id(id), origin: None, style: Default::default(), kind: Kind::SheetSymbol(SheetSymbol { name: name.into(), file: "Top.SchDoc".into(), at: pt(25_400_000, y), size: pt(25_400_000, 25_400_000), ..Default::default() }) };
    let mut main = Project::new("M");
    main.sheets.push(Sheet { id: Id(1), name: "Main".into(), file: "Main.SchDoc".into(), size: Point { x: 279_400_000, y: 215_900_000 }, items: vec![symbol(2, "One", 50_800_000).into(), symbol(3, "Two", 101_600_000).into()], ..Default::default() }.into());
    export_new(&main, &dir.join("main")).unwrap();
    std::fs::copy(dir.join("main/Main.SchDoc"), src.with_file_name("Main.SchDoc")).unwrap();
    let prj = std::fs::read_to_string(&src).unwrap() + "\r\n[Document5]\r\nDocumentPath=Main.SchDoc\r\n";
    std::fs::write(&src, prj).unwrap();

    let below = |p: &Project| p.sheets.iter().find(|s| s.name == "Main").unwrap().items.iter().filter_map(|i| if let Kind::SheetSymbol(s) = &i.kind { coppercraft_connect::child_sheet(p, s) } else { None }).map(|c| p.sheets[c].file.clone()).collect::<Vec<_>>();
    let said = |w: &[String]| w.iter().filter(|w| w.contains("2 sheets of that name (Top.SchDoc, B/Top.SchDoc)")).count();
    let mut imp = import(&src).unwrap();
    assert_eq!((said(&imp.warnings), below(&imp.project)), (2, vec!["Top.SchDoc".to_string(), "Top.SchDoc".into()]), "{:?}", imp.warnings);

    let two = imp.project.sheets.iter_mut().flat_map(|s| s.items.iter_mut()).find_map(|i| if let Kind::SheetSymbol(s) = &mut i.kind { (s.name == "Two").then_some(s) } else { None }).unwrap();
    two.file = "B/Top.SchDoc".into();
    export(&imp.project, &src, &dir.join("out")).unwrap();
    let raw = SchDoc::read(&dir.join("out/Main.SchDoc")).unwrap();
    assert!(raw.objects().iter().any(|r| r.get_str("TEXT").as_deref() == Some("B\\Top.SchDoc")));
    let back = import(&dir.join("out/P.PrjPcb")).unwrap();
    let mut files = below(&back.project);
    files.sort();
    assert_eq!((said(&back.warnings), files), (0, vec!["B/Top.SchDoc".to_string(), "Top.SchDoc".into()]), "{:?}", back.warnings);
}

/// One beside the project file has no folder to be told apart by, so it is the one with the bare
/// name, wherever it is in the list.
#[test]
fn a_document_beside_the_project_keeps_the_bare_name() {
    let tmp = folder("beside");
    let dir = tmp.path().to_path_buf();
    let (_, src) = original(&dir);
    std::fs::create_dir_all(dir.join("A")).unwrap();
    std::fs::copy(src.with_file_name("Top.SchDoc"), dir.join("A/Top.SchDoc")).unwrap();
    std::fs::write(&src, "[Design]\r\nVersion=1.0\r\n\r\n[Document1]\r\nDocumentPath=A\\Top.SchDoc\r\n\r\n[Document2]\r\nDocumentPath=Top.SchDoc\r\n").unwrap();
    let mut p = import(&src).unwrap().project;
    assert_eq!(p.sheets.iter().map(|s| s.file.as_str()).collect::<Vec<_>>(), ["A/Top.SchDoc", "Top.SchDoc"]);
    set(part(&mut p, 0), "Value", "22k");
    export(&p, &src, &dir.join("out")).unwrap();
    let mut back = import(&dir.join("out").join(src.file_name().unwrap())).unwrap().project;
    assert_eq!([0, 1].map(|k| value(part(&mut back, k), "Value")), ["22k", "10k"]);
}

#[test]
fn a_refused_export_leaves_the_files_that_were_there() {
    let tmp = folder("whole");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    let to = dir.join("out");
    export(&p, &src, &to).unwrap();
    let was = std::fs::read(to.join("Top.SchDoc")).unwrap();
    set(part(&mut p, 0), "Value", "22k");
    std::fs::remove_file(to.join("B.PcbDoc")).unwrap();
    std::fs::create_dir(to.join("B.PcbDoc")).unwrap();
    let e = export(&p, &src, &to).unwrap_err().to_string();
    assert!(e.contains("folder is in the way"), "{e}");
    assert!(std::fs::read(to.join("Top.SchDoc")).unwrap() == was);
    std::fs::remove_dir(to.join("B.PcbDoc")).unwrap();

    // Only what differs is written, and nothing is left beside it.
    let time = |f: &str| std::fs::metadata(to.join(f)).unwrap().modified().unwrap();
    let before = time("P.PrjPcb");
    export(&p, &src, &to).unwrap();
    assert_eq!(time("P.PrjPcb"), before);
    assert!(std::fs::read(to.join("Top.SchDoc")).unwrap() != was);
    assert_eq!(std::fs::read_dir(&to).unwrap().count(), 3);
}

/// A part copied here from one that is moved, turned and renamed in the same export goes where it was put,
/// as it was put. It was written from the record as already edited, so it landed off by the same move.
#[test]
fn a_part_copied_from_one_edited_in_the_same_export_goes_where_it_was_put() {
    let tmp = folder("copied");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    let mut new = part(&mut p, 0).clone();
    let at = new.placement.at + pt(50_800_000, 25_400_000);
    (new.designator, new.placement.at) = ("R2".into(), at);
    new.unique_id.clear();
    let old = part(&mut p, 0);
    old.placement.at = old.placement.at + pt(25_400_000, 76_200_000);
    old.placement.rotation = 90.0;
    set(old, "Value", "22k");
    p.sheets[0].items.push(Item { id: Id(900), origin: None, style: Default::default(), kind: Kind::Component(new) }.into());
    export(&p, &src, &dir.join("out")).unwrap();
    let back = import(&dir.join("out/P.PrjPcb")).unwrap().project;
    let got: Vec<_> = back.sheets[0].items.iter().filter_map(|i| if let Kind::Component(c) = &i.kind { (c.designator == "R2").then(|| (c.placement.at, c.placement.rotation, value(c, "Value"))) } else { None }).collect();
    assert_eq!(got, [(at, 0.0, "10k".to_string())]);
}
