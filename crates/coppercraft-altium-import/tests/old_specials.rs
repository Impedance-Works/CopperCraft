//! Special strings such as `=Company` and `.Designator` stay as typed. A project imported before
//! them had the words the old import filled in, which is no edit made here.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::sch::{RecordType as T, SchDoc};
use coppercraft_altium_import::writeback::{export_new, render};
use coppercraft_altium_import::{SPECIAL_REV, import};
use coppercraft_model::geom::{BoardPlacement, Point, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint, Item as PcbItem, Kind as PcbKind, Layer, Text as PcbText};
use coppercraft_model::sch::{Component, Item, Kind, Shape, Sheet, Symbol, Text};
use coppercraft_model::{Id, Param, Project};
use std::path::PathBuf;

fn param(name: &str, value: &str) -> Param {
    Param { name: name.into(), value: value.into() }
}

fn item(id: u64, kind: Kind) -> Item {
    Item { id: Id(id), origin: None, style: Default::default(), kind }
}

fn text(id: u64, s: &str, y: i64) -> Item {
    item(id, Kind::Text(Text { at: pt(0, y), text: s.into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() }))
}

/// A sheet with free texts `=Company` and `=ProjectName` and a part whose symbol has `=Plant`, as
/// an older import read it: the words the old import filled in, and an older sheet number.
fn old_sheet(name: &str) -> (Project, PathBuf, tempfile::TempDir) {
    let dir = tempfile::Builder::new().prefix(name).tempdir().unwrap();
    let symbol = Symbol { shapes: vec![Shape::Text(Text { at: pt(0, 10_000_000), text: "=Plant".into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() })], ..Default::default() };
    let part = Component { designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: "Res".into(), description: String::new(), params: vec![param("Value", "10k")], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    let mut p = Project::new("P");
    p.params.extend([param("Company", "Acme Ltd"), param("Plant", "North")]);
    p.sheets.push(Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: vec![item(1, Kind::Component(part)).into(), text(2, "=Company", 2_000_000).into(), text(3, "=ProjectName", 4_000_000).into()], ..Default::default() }.into());
    export_new(&p, dir.path()).unwrap();
    let prj = dir.path().join("P.PrjPcb");
    let mut old = import(&prj).unwrap().project;
    assert!(old.sheets[0].items.iter().any(|i| matches!(&i.kind, Kind::Text(t) if t.text == "=Company")));
    let sheet = &mut old.sheets[0];
    sheet.imported = SPECIAL_REV - 2;
    for it in &mut sheet.items {
        match &mut it.kind {
            Kind::Text(t) if t.text == "=Company" => t.text = "Acme Ltd".into(),
            Kind::Text(t) if t.text == "=ProjectName" => t.text = "P.PrjPcb".into(),
            Kind::Component(c) => {
                if let Some(Shape::Text(t)) = c.symbol.shapes.first_mut() {
                    assert_eq!(t.text, "=Plant");
                    t.text = "North".into();
                }
            }
            _ => {}
        }
    }
    (old, prj, dir)
}

#[test]
fn an_older_import_with_special_strings_is_no_edit() {
    let (old, src, _dir) = old_sheet("old-specials");
    for rev in [SPECIAL_REV - 2, SPECIAL_REV - 1] {
        let mut p = old.clone();
        p.sheets[0].imported = rev;
        assert_eq!(coppercraft_altium_import::sheet_read_otherwise(rev, &p), None);
        let (files, report) = render(&p, &src).unwrap();
        assert!(report.changed.is_empty() && report.added.is_empty() && report.deleted.is_empty() && report.warnings.is_empty(), "{rev}: {report:?}");
        for (name, bytes) in files.iter().filter(|f| f.0.ends_with(".SchDoc") || f.0.ends_with(".PcbDoc")) {
            assert!(bytes == &std::fs::read(src.parent().unwrap().join(name)).unwrap(), "{rev}: {name} changed");
        }
    }
}

#[test]
fn one_edited_special_text_of_an_older_import_is_the_only_one_written() {
    let (mut old, src, _dir) = old_sheet("old-specials-edit");
    for it in &mut old.sheets[0].items {
        if let Kind::Text(t) = &mut it.kind && t.text == "Acme Ltd" {
            t.text = "Our Lab".into();
        }
    }
    let (files, report) = render(&old, &src).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let (_, bytes) = files.iter().find(|f| f.0 == "Main.SchDoc").unwrap();
    let was = SchDoc::read(&src.parent().unwrap().join("Main.SchDoc")).unwrap();
    let now = SchDoc::from_compound(Compound::from_bytes(bytes).unwrap()).unwrap();
    assert_eq!(was.objects().len(), now.objects().len());
    let diff: Vec<usize> = was.objects().iter().zip(now.objects()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
    assert_eq!(diff.len(), 1, "{diff:?}");
    let r = &now.objects()[diff[0]];
    assert_eq!((r.kind(), r.get_str("TEXT").as_deref()), (Some(T::Label), Some("Our Lab")));
}

#[test]
fn an_older_board_keeps_its_designator_text_as_a_special_string() {
    let dir = tempfile::Builder::new().prefix("old-board-special").tempdir().unwrap();
    let mut c = Placed { id: Id(1), origin: None, designator: "R1".into(), placement: BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false }, footprint: Footprint { name: "R0603".into(), ..Default::default() }, params: vec![], unique_id: String::new(), locked: false, part: String::new() };
    let text = PcbText { layer: Layer::TopOverlay, at: pt(0, 1_000_000), text: ".Designator".into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    c.footprint.items.push(PcbItem { id: Id(2), origin: None, net: None, kind: PcbKind::Text(text) });
    let mut p = Project::new("P");
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), components: vec![c.into()], ..Default::default() }.into());
    export_new(&p, dir.path()).unwrap();
    let src = dir.path().join("B.PcbDoc");
    let mut old = import(&src).unwrap().project;
    assert!(old.boards[0].components[0].footprint.items.iter().any(|i| matches!(&i.kind, PcbKind::Text(t) if t.text == ".Designator")));
    old.boards[0].imported = coppercraft_altium_import::PART_PARAMS_REV - 1;
    let c = &mut old.boards[0].components[0];
    let designator = c.designator.clone();
    for i in &mut c.footprint.items {
        if let PcbKind::Text(t) = &mut i.kind && t.text == ".Designator" {
            t.text = designator.clone();
        }
    }
    let (files, report) = render(&old, &src).unwrap();
    assert!(report.changed.is_empty() && report.added.is_empty() && report.deleted.is_empty() && report.warnings.is_empty(), "{report:?}");
    let (_, bytes) = files.iter().find(|f| f.0 == "B.PcbDoc").unwrap();
    assert!(bytes == &std::fs::read(&src).unwrap(), "the board changed");
}
