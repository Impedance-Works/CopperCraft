//! Sheets and boards added here go into the Altium project they came from (#621), and so does an
//! object unlike any that is on its sheet. Hand-made projects, and public ones when
//! `COPPERCRAFT_CORPUS` names their folder.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::PcbDoc;
use coppercraft_altium::sch::SchDoc;
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::{export, export_new};
use coppercraft_model::geom::{BoardPlacement, Point, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint};
use coppercraft_model::sch::{Component, Item, Kind, Label, Sheet, SheetEntry, SheetSymbol, Side};
use coppercraft_model::{Id, Param, Project};
use std::path::{Path, PathBuf};

const MM: i64 = 1_000_000;

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, style: Default::default(), kind }
}

fn wire(id: u64, y: i64) -> Item {
    item(id, Kind::Wire { points: vec![pt(25_400_000, y), pt(50_800_000, y)], style: Default::default() })
}

fn part(id: u64, designator: &str) -> Item {
    let c = Component { designator: designator.into(), part: 1, part_count: 1, placement: Default::default(), symbol: Default::default(), lib_ref: "Res".into(), description: "A resistor".into(), params: vec![Param { name: "Value".into(), value: "10k".into() }], footprints: vec!["R0402".into()], unique_id: String::new(), shown: None, attrs: Default::default() };
    item(id, Kind::Component(c))
}

fn sheet(id: u64, name: &str, items: Vec<Item>) -> Sheet {
    Sheet { id: Id(id), name: name.into(), file: format!("{name}.SchDoc"), size: Point { x: 279_400_000, y: 215_900_000 }, items: items.into_iter().map(Into::into).collect(), ..Default::default() }
}

/// An empty folder for the test `name`.
fn folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

/// A project of one sheet with a wire, and a board, as read from new Altium files.
fn original(dir: &Path) -> (Project, PathBuf) {
    let mut p = Project::new("P");
    p.sheets.push(sheet(1, "Top", vec![wire(2, 25_400_000)]).into());
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), ..Default::default() }.into());
    export_new(&p, dir).unwrap();
    let src = dir.join("P.PrjPcb");
    (import(&src).unwrap().project, src)
}

/// `p` with a sheet `Child` of a wire and part R1, reached by a sheet symbol on the top sheet.
fn with_child(p: &mut Project) {
    let id = p.sheets.iter().flat_map(|s| &s.items).map(|i| i.id.0).max().unwrap_or(0) + 1000;
    p.sheets.push(sheet(id, "Child", vec![wire(id + 1, 50_800_000), part(id + 2, "R901")]).into());
    let entry = SheetEntry { name: "OUT".into(), offset: 2_540_000, side: Side::Right, ..Default::default() };
    let symbol = SheetSymbol { name: "The child".into(), file: "Child.SchDoc".into(), at: pt(100 * 254_000, 500 * 254_000), size: pt(100 * 254_000, 50 * 254_000), entries: vec![entry], ..Default::default() };
    p.sheets[0].items.push(item(id + 3, Kind::SheetSymbol(symbol)).into());
}

#[test]
fn a_new_sheet_is_written_and_listed_and_reached() {
    let tmp = folder("sheet");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    with_child(&mut p);
    let to = dir.join("out");
    let r = export(&p, &src, &to).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.files, ["P.PrjPcb", "Top.SchDoc", "B.PcbDoc", "Child.SchDoc"]);
    // The project file has its own lines still, and one document more.
    let (was, now) = (std::fs::read_to_string(&src).unwrap(), std::fs::read_to_string(to.join("P.PrjPcb")).unwrap());
    let kept: Vec<&str> = now.lines().filter(|l| !l.contains("Document3") && !l.contains("Child.SchDoc")).filter(|l| !l.is_empty()).collect();
    assert_eq!(kept.len(), was.lines().filter(|l| !l.is_empty()).count() + 1, "{now}");
    assert!(now.contains("[Document3]\r\nDocumentPath=Child.SchDoc\r\n"), "{now}");
    let back = import(&to.join("P.PrjPcb")).unwrap().project;
    assert_eq!(back.sheets.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Top", "Child"]);
    let symbol = back.sheets[0].items.iter().find_map(|i| if let Kind::SheetSymbol(s) = &i.kind { Some(s) } else { None }).unwrap();
    assert_eq!((symbol.name.as_str(), symbol.file.as_str(), symbol.entries.len(), symbol.entries[0].side), ("The child", "Child.SchDoc", 1, Side::Right));
    assert!(back.sheets[1].items.iter().any(|i| matches!(&i.kind, Kind::Component(c) if c.designator == "R901")));
    // Exported over those files, nothing is new any more.
    let again = export(&back, &to.join("P.PrjPcb"), &dir.join("again")).unwrap();
    assert!(again.added.is_empty() && again.changed.is_empty(), "{:?} {:?}", again.added, again.changed);
}

#[test]
fn a_part_on_a_new_sheet_is_linked_to_its_board_part() {
    let tmp = folder("linked");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    with_child(&mut p);
    p.boards[0].components.push(Placed { id: Id(1 << 30), origin: None, designator: "R901".into(), placement: BoardPlacement { at: pt(10 * MM, 10 * MM), rotation: 0.0, mirror: false }, footprint: Footprint { name: "R0402".into(), ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() }.into());
    let to = dir.join("out");
    export(&p, &src, &to).unwrap();
    let read = |f: &str| SchDoc::from_compound(Compound::from_bytes(&std::fs::read(to.join(f)).unwrap()).unwrap()).unwrap();
    let id = |d: &SchDoc, key: &str| d.objects().iter().find(|r| r.get(key).is_some()).and_then(|r| r.get_str("UNIQUEID")).unwrap();
    let path = format!("\\{}\\{}", id(&read("Top.SchDoc"), "XSIZE"), id(&read("Child.SchDoc"), "LIBREFERENCE"));
    assert_eq!(PcbDoc::read(&to.join("B.PcbDoc")).unwrap().components()[0].get("SOURCEUNIQUEID"), Some(path));

    // Deleted and placed again, on the sheet and on the board: linked to the new part.
    let mut p = import(&to.join("P.PrjPcb")).unwrap().project;
    p.sheets[1].items.retain(|i| !matches!(i.kind, Kind::Component(_)));
    p.sheets[1].items.push(part(1 << 31, "R901").into());
    let c = &mut p.boards[0].components[0];
    (c.origin, c.id, c.part, c.unique_id) = (None, Id(1 << 32), String::new(), String::new());
    let again = dir.join("again");
    let r = export(&p, &to.join("P.PrjPcb"), &again).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let new = SchDoc::read(&again.join("Child.SchDoc")).unwrap();
    let board = PcbDoc::read(&again.join("B.PcbDoc")).unwrap();
    let link = board.components()[0].get("SOURCEUNIQUEID").unwrap();
    assert_eq!((board.components().len(), link.rsplit('\\').next()), (1, Some(id(&new, "LIBREFERENCE").as_str())));
}

#[test]
fn a_new_board_is_written_and_listed() {
    let tmp = folder("board");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    p.boards.push(Board { name: "Second".into(), ..Default::default() }.into());
    let to = dir.join("out");
    let r = export(&p, &src, &to).unwrap();
    assert!(r.files.contains(&"Second.PcbDoc".to_string()), "{:?} {:?}", r.files, r.warnings);
    assert_eq!(import(&to.join("P.PrjPcb")).unwrap().project.boards.len(), 2);
}

#[test]
fn an_object_unlike_all_on_its_sheet_is_written() {
    let tmp = folder("unlike");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    p.sheets[0].items.push(part(500, "R7").into());
    let label = Label { at: pt(25_400_000, 25_400_000), text: "OUT".into(), angle: 0.0, size: 0, font: Default::default(), justify: Default::default() };
    p.sheets[0].items.push(item(501, Kind::NetLabel(label)).into());
    let to = dir.join("out");
    let r = export(&p, &src, &to).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let back = import(&to.join("P.PrjPcb")).unwrap().project;
    let items = &back.sheets[0].items;
    let c = items.iter().find_map(|i| if let Kind::Component(c) = &i.kind { Some(c) } else { None }).unwrap();
    assert_eq!((c.designator.as_str(), c.lib_ref.as_str(), c.footprints.as_slice()), ("R7", "Res", ["R0402".to_string()].as_slice()));
    assert!(c.params.iter().any(|p| p.name == "Value" && p.value == "10k"));
    assert!(items.iter().any(|i| matches!(&i.kind, Kind::NetLabel(l) if l.text == "OUT")));
}

/// A part from Altium with a Value and no Comment is left as it is when nothing was edited.
#[test]
fn an_unchanged_value_only_part_keeps_the_file_it_came_from() {
    use coppercraft_altium::ole::Stream;
    use coppercraft_altium::sch::{Record as R, RecordStream};
    let tmp = folder("value-only");
    let dir = tmp.path().to_path_buf();
    let rec = |s: &str| R::from_payload(0, format!("{s}\0").into_bytes());
    let records = [
        "|HEADER=Protel for Windows - Schematic Capture Binary File Version 5.0|",
        "|RECORD=31|FONTIDCOUNT=1|SIZE1=10|FONTNAME1=Arial|",
        "|RECORD=1|LIBREFERENCE=X|PARTCOUNT=2|CURRENTPARTID=1|LOCATION.X=500|LOCATION.Y=100|",
        "|RECORD=34|OWNERINDEX=1|NAME=Designator|TEXT=R1|",
        "|RECORD=41|OWNERINDEX=1|OWNERPARTID=-1|NAME=Value|TEXT=10k|",
    ].map(rec).to_vec();
    let bytes = Compound { streams: vec![Stream { path: "/FileHeader".into(), data: RecordStream { records, trailing: vec![] }.encode().unwrap() }], ..Compound::default() }
        .to_bytes()
        .unwrap();
    let path = dir.join("Main.SchDoc");
    std::fs::write(&path, &bytes).unwrap();
    let p = import(&path).unwrap().project;
    let (files, report) = coppercraft_altium_import::writeback::render(&p, &path).unwrap();
    assert!(report.changed.is_empty() && report.added.is_empty() && report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(files.is_empty() || files[0].1 == bytes, "an untouched part changes no record");
}

/// A part placed beside one from Altium that has no Comment gets one, though the record it could
/// be copied from has none.
#[test]
fn a_part_added_beside_one_with_no_comment_gets_the_value_as_comment() {
    let tmp = folder("added-value");
    let dir = tmp.path().to_path_buf();
    let (mut p, src) = original(&dir.join("in"));
    p.sheets[0].items.push(part(500, "R1").into());
    let first = dir.join("first");
    export(&p, &src, &first).unwrap();
    let path = first.join("Top.SchDoc");
    let mut doc = SchDoc::read(&path).unwrap();
    let at = doc.objects().iter().position(|r| r.get_str("NAME").is_some_and(|n| n == "Comment")).unwrap();
    doc.header.records.remove(at + 1);
    for r in doc.objects_mut() {
        if let Some(owner) = r.owner_index().filter(|&o| o > at) {
            r.set("OWNERINDEX", (owner - 1).to_string());
        }
    }
    doc.write(&path).unwrap();

    let src = first.join("P.PrjPcb");
    let mut p = import(&src).unwrap().project;
    // A copy of R1, as copy and paste makes it, moved aside.
    let copy = p.sheets[0].items.iter().find(|i| matches!(i.kind, Kind::Component(_))).unwrap();
    let mut copy = (**copy).clone();
    (copy.id, copy.origin) = (Id(1 << 31), None);
    if let Kind::Component(c) = &mut copy.kind {
        c.designator = "R2".into();
        c.unique_id = String::new();
        c.placement.at = pt(100 * MM, 100 * MM);
    }
    p.sheets[0].items.push(copy.into());
    let to = dir.join("out");
    export(&p, &src, &to).unwrap();
    let back = import(&to.join("P.PrjPcb")).unwrap().project;
    let comment = |d: &str| back.sheets[0].items.iter().find_map(|i| match &i.kind {
        Kind::Component(c) if c.designator == d => Some(coppercraft_model::param(&c.params, "Comment").map(str::to_string)),
        _ => None,
    });
    assert_eq!(comment("R1"), Some(None), "the part that was there is left as it was");
    assert_eq!(comment("R2"), Some(Some("=Value".into())));
}

/// Each public project with a new sheet: its other files change only by the new sheet symbol.
/// Only counts are printed.
#[test]
fn corpus_projects_take_a_new_sheet() {
    let files = coppercraft_altium::corpus_files(&["PrjPcb"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_projects_take_a_new_sheet", "COPPERCRAFT_CORPUS");
        return;
    }
    for prj in files {
        let tmp = folder("corpus");
    let dir = tmp.path().to_path_buf();
        let mut p = import(&prj).unwrap().project;
        let n = p.sheets.len();
        if n == 0 {
            continue;
        }
        let plain = export(&p, &prj, &dir.join("plain")).unwrap();
        with_child(&mut p);
        let to = dir.join("out");
        let r = export(&p, &prj, &to).unwrap();
        let top = &p.sheets[0].file;
        for f in plain.files.iter().filter(|f| !f.to_ascii_lowercase().ends_with(".prjpcb") && !f.ends_with(top.as_str())) {
            assert!(std::fs::read(dir.join("plain").join(f)).unwrap() == std::fs::read(to.join(f)).unwrap(), "another {:?} changed", Path::new(f).extension());
        }
        let back = import(&to.join(prj.file_name().unwrap())).unwrap().project;
        assert_eq!((back.sheets.len(), back.sheets[0].items.len()), (n + 1, p.sheets[0].items.len()));
        println!("{n} sheets and a new one, {} records added, {} warnings and {} without it", r.added.values().sum::<usize>(), r.warnings.len(), plain.warnings.len());
    }
}

/// Every unique id in the sheet files `names` of `dir`, in the order they are in.
fn ids(dir: &Path, names: &[&str]) -> Vec<String> {
    names.iter().flat_map(|n| SchDoc::read(&dir.join(n)).unwrap().objects().iter().filter_map(|r| r.get_str("UNIQUEID")).collect::<Vec<_>>()).collect()
}

/// Sheets Top and Other from new Altium files, Top with a part of the id `held`, then a part added to
/// `onto` and exported over them.
fn parts_added(name: &str, held: &str, onto: &[usize]) -> (tempfile::TempDir, PathBuf) {
    let dir = folder(name);
    let mut p = Project::new("P");
    let mut first = part(1, "R1");
    let Kind::Component(c) = &mut first.kind else { unreachable!() };
    c.unique_id = held.into();
    p.sheets.push(sheet(2, "Top", vec![first]).into());
    p.sheets.push(sheet(3, "Other", vec![wire(4, 25_400_000)]).into());
    export_new(&p, &dir.path().join("in")).unwrap();
    let src = dir.path().join("in/P.PrjPcb");
    let mut p = import(&src).unwrap().project;
    for &s in onto {
        p.sheets[s].items.push(part(9000 + s as u64, &format!("R9{s}")).into());
    }
    export(&p, &src, &dir.path().join("out")).unwrap();
    let out = dir.path().join("out");
    (dir, out)
}

#[test]
fn parts_added_to_two_sheets_at_once_get_ids_of_their_own() {
    let (_dir, out) = parts_added("two-sheets", "", &[0, 1]);
    let all = ids(&out, &["Top.SchDoc", "Other.SchDoc"]);
    assert_eq!(all.iter().collect::<std::collections::BTreeSet<_>>().len(), all.len(), "{all:?}");
}

/// A part moved in Altium to another sheet keeps its id, which may be the one the next new part
/// would have got where it came from.
#[test]
fn a_new_part_does_not_get_the_id_of_a_part_on_another_sheet() {
    let added = |out: &Path| {
        let doc = SchDoc::read(&out.join("Other.SchDoc")).unwrap();
        doc.objects().iter().find(|r| r.kind() == Some(coppercraft_altium::sch::RecordType::Component)).and_then(|r| r.get_str("UNIQUEID")).unwrap()
    };
    let (_first, first) = parts_added("moved-first", "", &[1]);
    let id = added(&first);
    let (_dir, out) = parts_added("moved-second", &id, &[1]);
    assert_ne!(added(&out), id);
}

/// So does one made like a part that is on its sheet, and a wire: any object of another sheet file
/// keeps its id to itself.
#[test]
fn a_copied_part_does_not_get_the_id_of_an_object_on_another_sheet() {
    // A copy of R1 as it was imported is made like it, with its record to copy.
    let copied = |p: &mut Project| {
        let mut copy = (**p.sheets[0].items.iter().find(|i| matches!(i.kind, Kind::Component(_))).unwrap()).clone();
        (copy.id, copy.origin) = (Id(9000), None);
        let Kind::Component(c) = &mut copy.kind else { unreachable!() };
        (c.designator, c.unique_id) = ("R90".into(), String::new());
        p.sheets[0].items.push(copy.into());
    };
    let added = |out: &Path| {
        let doc = SchDoc::read(&out.join("Top.SchDoc")).unwrap();
        let parts = doc.objects().iter().filter(|r| r.kind() == Some(coppercraft_altium::sch::RecordType::Component));
        parts.filter_map(|r| r.get_str("UNIQUEID")).nth(1).unwrap()
    };
    let (_first_dir, first) = parts_added("copy-first", "", &[]);
    let src = first.with_file_name("in").join("P.PrjPcb");
    let mut p = import(&src).unwrap().project;
    copied(&mut p);
    export(&p, &src, &first).unwrap();
    let id = added(&first);
    for on_wire in [false, true] {
        let (_out_dir, out) = parts_added("copy-second", "", &[]);
        let other = out.with_file_name("in").join("Other.SchDoc");
        let bytes = std::fs::read(&other).unwrap();
        let mut doc = SchDoc::read(&other).unwrap();
        let kind = if on_wire { coppercraft_altium::sch::RecordType::Wire } else { coppercraft_altium::sch::RecordType::Sheet };
        doc.objects_mut().iter_mut().find(|r| r.kind() == Some(kind)).unwrap().set("UNIQUEID", id.as_str());
        std::fs::write(&other, coppercraft_altium::patch::sch_doc(&doc, &bytes).unwrap()).unwrap();
        let src = out.with_file_name("in").join("P.PrjPcb");
        let mut p = import(&src).unwrap().project;
        copied(&mut p);
        export(&p, &src, &out).unwrap();
        assert_ne!(added(&out), id, "on_wire {on_wire}");
    }
}
