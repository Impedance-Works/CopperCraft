//! Component classes read from Classes6 and written back. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, PropRecord};
use coppercraft_model::Project;
use coppercraft_model::pcb::{ComponentClass, PadClass, PairClass, PolygonClass};
use std::path::{Path, PathBuf};

fn class(name: &str, parts: &[&str]) -> ComponentClass {
    ComponentClass { name: name.into(), components: parts.iter().map(|p| p.to_string()).collect() }
}

/// A board file with Altium's superclasses, a net class and two component classes, one of them
/// carrying a field the model does not hold.
fn hand_made(dir: &Path) -> (PathBuf, PcbDoc) {
    let src = dir.join("Board.PcbDoc");
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    for net in ["GND", "VCC"] {
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", net)]));
    }
    let c = doc.classes_mut();
    c.push(PropRecord::from_pairs(&[("NAME", "All Nets"), ("KIND", "0"), ("SUPERCLASS", "TRUE")]));
    c.push(PropRecord::from_pairs(&[("NAME", "All Components"), ("KIND", "1"), ("SUPERCLASS", "TRUE")]));
    c.push(PropRecord::from_pairs(&[("NAME", "Power"), ("KIND", "0"), ("SUPERCLASS", "FALSE"), ("M0", "GND"), ("M1", "VCC")]));
    c.push(PropRecord::from_pairs(&[("NAME", "Supply"), ("KIND", "1"), ("SUPERCLASS", "FALSE"), ("M0", "U1"), ("M1", "C1"), ("UNIQUEID", "ABCDEFGH")]));
    c.push(PropRecord::from_pairs(&[("NAME", "All Pads"), ("KIND", "3"), ("SUPERCLASS", "TRUE")]));
    c.push(PropRecord::from_pairs(&[("NAME", "Radio"), ("KIND", "1"), ("SUPERCLASS", "FALSE"), ("M0", "U2")]));
    doc.to_compound().write(&src).unwrap();
    (src, doc)
}

fn scratch(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

fn render(q: &Project, src: &Path) -> Vec<u8> {
    coppercraft_altium_import::writeback::render(q, src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1
}

/// Name, kind and members of every record of the file's Classes6, in order.
fn records(doc: &PcbDoc) -> Vec<(String, i64, Vec<String>)> {
    let members = |r: &PropRecord| (0..).map_while(|n| r.get(&format!("M{n}"))).collect();
    doc.classes().iter().map(|r| (r.get("NAME").unwrap_or_default(), r.get_i64("KIND").unwrap_or(-1), members(r))).collect()
}

#[test]
fn component_classes_come_in_and_an_untouched_file_goes_back_byte_for_byte() {
    let tmp = scratch("same");
    let dir = tmp.path().to_path_buf();
    let (src, _) = hand_made(&dir);
    let original = std::fs::read(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let b = &p.boards[0];
    assert_eq!(b.component_classes, [class("Supply", &["U1", "C1"]), class("Radio", &["U2"])]);
    assert_eq!(b.classes.iter().map(|c| (c.name.as_str(), c.nets.len())).collect::<Vec<_>>(), [("Power", 2)]);
    assert!(render(&p, &src) == original, "an untouched board changed");
}

#[test]
fn an_edited_made_and_deleted_component_class_is_written_and_read_back() {
    let tmp = scratch("edit");
    let dir = tmp.path().to_path_buf();
    let (src, doc) = hand_made(&dir);
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    // Supply loses C1 and gains two parts, Radio goes, Sensors is new.
    let mut q = p.clone();
    q.boards[0].component_classes = vec![class("Supply", &["U1", "L1", "C7"]), class("Sensors", &["U5", "U6"])];
    let (files, report) = coppercraft_altium_import::writeback::render(&q, &src).unwrap();
    assert_eq!((report.changed.get("Classes6"), report.added.get("Classes6"), report.deleted.get("Classes6")), (Some(&1), Some(&1), Some(&1)), "{report:?}");
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, &files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let now = PcbDoc::read(&out).unwrap();
    let supply = vec!["U1".to_string(), "L1".into(), "C7".into()];
    let want = [
        ("All Nets".to_string(), 0, vec![]),
        ("All Components".into(), 1, vec![]),
        ("Power".into(), 0, vec!["GND".into(), "VCC".into()]),
        ("Supply".into(), 1, supply),
        ("Sensors".into(), 1, vec!["U5".into(), "U6".into()]),
        ("All Pads".into(), 3, vec![]),
    ];
    assert_eq!(records(&now), want);
    // The class that stayed keeps its record: its unique id is the file's own. The records of
    // other kinds are the same ones.
    assert_eq!(now.classes()[3].get("UNIQUEID").as_deref(), Some("ABCDEFGH"));
    assert!(now.classes()[..3] == doc.classes()[..3] && now.classes()[5] == doc.classes()[4], "other class records changed");
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    assert_eq!(back.boards[0].component_classes, q.boards[0].component_classes);
    assert_eq!(back.boards[0].classes, p.boards[0].classes);
    // What was read back writes the same bytes again.
    assert!(render(&back, &out) == std::fs::read(&out).unwrap(), "the written file does not round trip");
}

/// The same for net classes: Power loses a net, and Slow is new.
#[test]
fn an_edited_and_made_net_class_is_written_and_read_back() {
    let tmp = scratch("nets");
    let dir = tmp.path().to_path_buf();
    let (src, _) = hand_made(&dir);
    let mut q = coppercraft_altium_import::import(&src).unwrap().project;
    let slow = coppercraft_model::pcb::NetClass { name: "Slow".into(), nets: vec!["GND".into()] };
    q.boards[0].classes[0].nets.pop();
    q.boards[0].classes.push(slow);
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, render(&q, &src)).unwrap();
    assert_eq!(coppercraft_altium_import::import(&out).unwrap().project.boards[0].classes, q.boards[0].classes);
}

/// A board read before component classes were (import revision 3) holds none of the file's.
#[test]
fn an_older_import_keeps_the_files_component_classes_or_is_refused() {
    let tmp = scratch("old");
    let dir = tmp.path().to_path_buf();
    let (src, _) = hand_made(&dir);
    let original = std::fs::read(&src).unwrap();
    let mut q = coppercraft_altium_import::import(&src).unwrap().project;
    (q.boards[0].imported, q.boards[0].component_classes) = (3, vec![]);
    assert!(render(&q, &src) == original, "the file's component classes were deleted");
    // One made here since cannot be told from the file's being deleted: refused, with the fix.
    q.boards[0].component_classes = vec![class("Sensors", &["U5"])];
    let err = coppercraft_altium_import::writeback::render(&q, &src).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("component classes") && err.contains("import it again first") && err.contains("pcb.component_class.delete"), "{err}");
    // With no component class of its own in the file, that board's class is written, and the
    // file can be written again: file and board agree.
    let bare = dir.join("bare").join("Board.PcbDoc");
    std::fs::create_dir_all(bare.parent().unwrap()).unwrap();
    let mut doc = PcbDoc::read(&src).unwrap();
    doc.classes_mut().retain(|r| r.get_i64("KIND") != Some(1) || r.get_bool("SUPERCLASS") == Some(true));
    doc.to_compound().write(&bare).unwrap();
    let first = render(&q, &bare);
    std::fs::write(&bare, &first).unwrap();
    assert!(render(&q, &bare) == first, "the second export changed the file");
    assert_eq!(coppercraft_altium_import::import(&bare).unwrap().project.boards[0].component_classes, q.boards[0].component_classes);
    // And an edit to it then goes out.
    q.boards[0].component_classes[0].components.push("U6".into());
    std::fs::write(&bare, render(&q, &bare)).unwrap();
    assert_eq!(coppercraft_altium_import::import(&bare).unwrap().project.boards[0].component_classes, q.boards[0].component_classes);
}

/// Text that is not plain ASCII goes out with its `%UTF8%` twin, as Altium writes it, in a
/// changed class and a new one.
#[test]
fn names_that_are_not_ascii_get_their_utf8_twin() {
    let tmp = scratch("utf8");
    let dir = tmp.path().to_path_buf();
    let (src, _) = hand_made(&dir);
    let mut q = coppercraft_altium_import::import(&src).unwrap().project;
    q.boards[0].component_classes = vec![class("Supply", &["U1", "\u{b5}C_RST"]), class("Radio", &["U2"]), class("\u{3a9} parts", &["R\u{e9}1"])];
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, render(&q, &src)).unwrap();
    let now = PcbDoc::read(&out).unwrap();
    let raw = |r: &PropRecord, k: &str| r.pairs().into_iter().find(|p| p.0 == k).map(|p| p.1);
    let supply = now.classes().iter().find(|r| r.get("NAME").as_deref() == Some("Supply")).unwrap();
    assert_eq!((raw(supply, "M1").as_deref(), raw(supply, "%UTF8%M1").as_deref(), raw(supply, "%UTF8%M0")), (Some("?C_RST"), Some("\u{b5}C_RST"), None));
    let made = now.classes().iter().find(|r| r.get("NAME").as_deref() == Some("\u{3a9} parts")).unwrap();
    assert_eq!((raw(made, "NAME").as_deref(), raw(made, "M0").as_deref(), raw(made, "%UTF8%M0").as_deref()), (Some("? parts"), Some("R?1"), Some("R\u{e9}1")));
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    assert_eq!(back.boards[0].component_classes, q.boards[0].component_classes);
    assert!(render(&back, &out) == std::fs::read(&out).unwrap(), "the written file does not round trip");
    // Back to plain text: the twin goes or follows, so the two never disagree.
    let mut plain = back.clone();
    plain.boards[0].component_classes[0].components[1] = "C1".into();
    std::fs::write(&out, render(&plain, &out)).unwrap();
    assert_eq!(coppercraft_altium_import::import(&out).unwrap().project.boards[0].component_classes, plain.boards[0].component_classes);
}

/// A board made here exports its component classes to a new file, and they read back.
#[test]
fn a_new_file_gets_the_boards_component_classes() {
    let tmp = scratch("new");
    let dir = tmp.path().to_path_buf();
    let (src, _) = hand_made(&dir);
    let mut q = coppercraft_altium_import::import(&src).unwrap().project;
    q.boards[0].component_classes.push(class("Sensors", &["U5"]));
    let fresh = dir.join("fresh");
    let report = coppercraft_altium_import::writeback::export_new(&q, &fresh).unwrap();
    let pcb = report.files.iter().map(PathBuf::from).find(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("PcbDoc"))).unwrap();
    let pcb = if pcb.is_absolute() { pcb } else { fresh.join(pcb) };
    let back = coppercraft_altium_import::import(&pcb).unwrap().project;
    assert_eq!(back.boards[0].component_classes, q.boards[0].component_classes);
}

/// Differential pair classes come in with their pairs' names, stay in the file as they were, and
/// go into a new file.
#[test]
fn differential_pair_classes_come_in_and_go_back() {
    let tmp = scratch("pairs");
    let dir = tmp.path().to_path_buf();
    let (src, mut doc) = hand_made(&dir);
    doc.classes_mut().push(PropRecord::from_pairs(&[("NAME", "All Differential Pairs"), ("KIND", "6"), ("SUPERCLASS", "TRUE")]));
    doc.classes_mut().push(PropRecord::from_pairs(&[("NAME", "MGT"), ("KIND", "6"), ("SUPERCLASS", "FALSE"), ("M0", "RX0"), ("M1", "TX0")]));
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let want = [PairClass { name: "MGT".into(), pairs: vec!["RX0".into(), "TX0".into()] }];
    assert_eq!(p.boards[0].pair_classes, want);
    assert!(render(&p, &src) == original, "an untouched board changed");
    let fresh = dir.join("fresh");
    let report = coppercraft_altium_import::writeback::export_new(&p, &fresh).unwrap();
    let pcb = report.files.iter().find(|f| f.to_ascii_lowercase().ends_with(".pcbdoc")).unwrap();
    assert_eq!(coppercraft_altium_import::import(&fresh.join(pcb)).unwrap().project.boards[0].pair_classes, want);
}

#[test]
fn pad_and_polygon_classes_come_in_and_go_back() {
    let tmp = scratch("pads");
    let dir = tmp.path().to_path_buf();
    let (src, mut doc) = hand_made(&dir);
    doc.classes_mut().push(PropRecord::from_pairs(&[("NAME", "Hot"), ("KIND", "3"), ("SUPERCLASS", "FALSE"), ("M0", "U1-3"), ("M1", "U2-1")]));
    doc.classes_mut().push(PropRecord::from_pairs(&[("NAME", "All Polygons"), ("KIND", "7"), ("SUPERCLASS", "TRUE")]));
    // A name twice, as Altium writes it when two polygons share one.
    doc.classes_mut().push(PropRecord::from_pairs(&[("NAME", "ToEdge"), ("KIND", "7"), ("SUPERCLASS", "FALSE"), ("M0", "edge_1"), ("M1", "edge_1")]));
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let pads = [PadClass { name: "Hot".into(), pads: vec!["U1-3".into(), "U2-1".into()] }];
    let polygons = [PolygonClass { name: "ToEdge".into(), polygons: vec!["edge_1".into(), "edge_1".into()] }];
    assert_eq!((&p.boards[0].pad_classes[..], &p.boards[0].polygon_classes[..]), (&pads[..], &polygons[..]));
    assert!(render(&p, &src) == original, "an untouched board changed");
    // A board imported before these were read holds none, and the file keeps its own.
    let mut old = p.clone();
    (old.boards[0].pad_classes, old.boards[0].polygon_classes) = (vec![], vec![]);
    assert!(render(&old, &src) == original, "the file's classes were deleted");
    // Members that followed a rename go out.
    let mut q = p.clone();
    q.boards[0].pad_classes[0].pads[0] = "U7-3".into();
    q.boards[0].polygon_classes[0].polygons = vec!["rim".into()];
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, render(&q, &src)).unwrap();
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    assert_eq!((&back.boards[0].pad_classes, &back.boards[0].polygon_classes), (&q.boards[0].pad_classes, &q.boards[0].polygon_classes));
    // And into a file made from nothing.
    let fresh = dir.join("fresh");
    let report = coppercraft_altium_import::writeback::export_new(&p, &fresh).unwrap();
    let pcb = report.files.iter().find(|f| f.to_ascii_lowercase().ends_with(".pcbdoc")).unwrap();
    let new = coppercraft_altium_import::import(&fresh.join(pcb)).unwrap().project;
    assert_eq!((&new.boards[0].pad_classes[..], &new.boards[0].polygon_classes[..]), (&pads[..], &polygons[..]));
}
