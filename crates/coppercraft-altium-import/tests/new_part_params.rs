//! New Altium files keep footprint parameters, pin parameters and special strings, and read
//! them back the same.

use coppercraft_altium::ole::Stream;
use coppercraft_altium::pcb::{Data, PcbDoc, PropRecord, Records};
use coppercraft_altium_import::library::harvest;
use coppercraft_altium_import::{import, writeback::export_new};
use coppercraft_model::geom::{BoardPlacement, Point, pt};
use coppercraft_model::pcb::{Board, Component as Placed, Footprint, Item as PcbItem, Kind as PcbKind, Layer, Text as PcbText};
use coppercraft_model::sch::{Component as SchComponent, Item as SchItem, Kind as SchKind, Shape, Sheet, Symbol, Text as SchText};
use coppercraft_model::{Id, Param, Project};
use std::path::PathBuf;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cc-new-part-params-{name}-{}", std::process::id()));
    _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn placed() -> Placed {
    let footprint = Footprint { name: "R0603".into(), ..Default::default() };
    Placed { id: Id(1), origin: None, designator: "R1".into(), placement: BoardPlacement { at: Point::ZERO, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false, part: String::new() }
}

#[test]
fn footprint_parameters_survive_new_files() {
    let dir = folder("footprint");
    let mut p = Project::new("P");
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), components: vec![placed().into()], ..Default::default() }.into());
    export_new(&p, &dir.join("base")).unwrap();
    let src = dir.join("base").join("B.PcbDoc");
    let doc = PcbDoc::read(&src).unwrap();
    let uid = doc.components()[0].get("UNIQUEID").unwrap();
    let items = vec![
        PropRecord::from_pairs(&[("PRIMITIVEID", uid.as_str()), ("ID", "Component#0"), ("VARIANTGUID", ""), ("COUNT", "2")]),
        PropRecord::from_pairs(&[("NAME", "Tolerance"), ("VALUE", "1%"), ("ISIMPORTED", "TRUE")]),
        PropRecord::from_pairs(&[("NAME", "MPN"), ("VALUE", "RC0603"), ("ISIMPORTED", "TRUE")]),
    ];
    let mut c = doc.to_compound();
    c.storages.push("/PrimitiveParameters".into());
    c.streams.push(Stream { path: "/PrimitiveParameters/Header".into(), data: 1u32.to_le_bytes().to_vec() });
    c.streams.push(Stream { path: "/PrimitiveParameters/Data".into(), data: Data::Props(Records { items, ..Default::default() }).encode() });
    c.write(&src).unwrap();

    let first = import(&src).unwrap().project;
    let want: Vec<(String, String)> = first.boards[0].components[0].params.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
    assert!(want.iter().any(|(n, v)| n == "Tolerance" && v == "1%"), "{want:?}");
    assert!(want.iter().any(|(n, v)| n == "MPN" && v == "RC0603"), "{want:?}");

    export_new(&first, &dir.join("again")).unwrap();
    let back = import(&dir.join("again").join("B.PcbDoc")).unwrap().project;
    let got: Vec<(String, String)> = back.boards[0].components[0].params.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
    assert_eq!(got, want);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn pin_parameters_survive_new_libraries() {
    let dir = folder("pin");
    let mut part = coppercraft_parts::generate::chip("R", "0603").unwrap();
    part.symbol.pins[0].hidden = true;
    part.symbol.pins[0].hidden_net = Some("VCC_SENSE".into());
    coppercraft_altium_import::writeback::export_library(std::slice::from_ref(&part), &Default::default(), "L", &dir).unwrap();
    let h = harvest(&[dir.join("L.SchLib"), dir.join("L.PcbLib")], &[]).unwrap();
    let got = &h.parts[0].symbol.pins[0];
    assert_eq!(got.hidden_net.as_deref(), Some("VCC_SENSE"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn board_special_strings_survive_new_files() {
    let dir = folder("board-special");
    let mut c = placed();
    let text = PcbText { layer: Layer::TopOverlay, at: pt(0, 1_000_000), text: ".Designator".into(), height: 1_000_000, width: None, stroke: 150_000, angle: 0.0, mirror: false, font: Default::default(), text_box: None, on_baseline: false };
    c.footprint.items.push(PcbItem { id: Id(2), origin: None, net: None, kind: PcbKind::Text(text) });
    c.params.push(Param { name: "Comment".into(), value: "=Value".into() });
    c.params.push(Param { name: "Value".into(), value: "10k".into() });
    let mut p = Project::new("P");
    p.boards.push(Board { name: "B".into(), file: "B.PcbDoc".into(), components: vec![c.into()], ..Default::default() }.into());
    export_new(&p, &dir).unwrap();
    let back = import(&dir.join("B.PcbDoc")).unwrap().project;
    let texts: Vec<String> = back.boards[0].components[0].footprint.items.iter().filter_map(|i| if let PcbKind::Text(t) = &i.kind { Some(t.text.clone()) } else { None }).collect();
    assert!(texts.iter().any(|t| t == ".Designator"), "{texts:?}");
    assert_eq!(coppercraft_model::param(&back.boards[0].components[0].params, "Comment"), Some("=Value"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn schematic_special_strings_survive_new_files() {
    let dir = folder("sch-special");
    let symbol = Symbol { shapes: vec![Shape::Text(SchText { at: pt(0, 0), text: "=Value".into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() })], ..Default::default() };
    let c = SchComponent { designator: "R1".into(), part: 1, part_count: 1, placement: Default::default(), symbol, lib_ref: "Res".into(), description: String::new(), params: vec![Param { name: "Value".into(), value: "10k".into() }], footprints: vec![], unique_id: String::new(), shown: None, attrs: Default::default() };
    let label = SchText { at: pt(0, 20_000_000), text: "=Value".into(), size: 2_540_000, angle: 0.0, justify: Default::default(), font: Default::default() };
    let sheet = Sheet { name: "Main".into(), file: "Main.SchDoc".into(), size: pt(279_400_000, 215_900_000), items: vec![SchItem { id: Id(1), origin: None, style: Default::default(), kind: SchKind::Component(c) }.into(), SchItem { id: Id(2), origin: None, style: Default::default(), kind: SchKind::Text(label) }.into()], params: vec![Param { name: "Value".into(), value: "10k".into() }], ..Default::default() };
    let mut p = Project::new("P");
    p.sheets.push(sheet.into());
    export_new(&p, &dir).unwrap();
    let back = import(&dir.join("P.PrjPcb")).unwrap().project;
    assert!(back.sheets[0].items.iter().any(|i| matches!(&i.kind, SchKind::Text(t) if t.text == "=Value")));
    assert!(back.sheets[0].items.iter().any(|i| matches!(&i.kind, SchKind::Component(c) if matches!(c.symbol.shapes.first(), Some(Shape::Text(t)) if t.text == "=Value"))));
    std::fs::remove_dir_all(&dir).ok();
}
