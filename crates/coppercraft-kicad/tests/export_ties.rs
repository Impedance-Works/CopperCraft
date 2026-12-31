//! A net tie of a new board is one in the KiCad files too: without its mark its copper is a short there.

mod common;

use common::{kicad_cli, out_text, run, temp_dir};
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::sexpr::Doc;
use coppercraft_model::geom::{BoardPlacement, Placement, Point, Polygon, mm, pt};
use coppercraft_model::pcb::{Board, COMPONENT_KIND, Component, Edge, Footprint, Item, Kind, Layer, LayerStack, Net, NetId, Pad, PadShape, RegionKind, StackKind, StackLayer};
use coppercraft_model::sch::PartType;
use coppercraft_model::{Id, Param, Project};
use std::path::Path;

/// Two pads on two nets with copper from one to the other.
fn joined() -> Footprint {
    let pad = |id: u64, name: &str, x: f64, net: u32| Item {
        id: Id(id), origin: None, net: None,
        kind: Kind::Pad(Pad { name: name.into(), at: pt(mm(x), 0), angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: pt(mm(0.6), mm(0.6)), bottom: None, mid: None, mid_layers: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }),
    };
    let (x, y) = (mm(1.0), mm(0.2));
    let polygon = Polygon { outline: vec![pt(-x, -y), pt(x, -y), pt(x, y), pt(-x, y)], holes: vec![] };
    let copper = Item { id: Id(33), origin: None, net: None, kind: Kind::Region { layer: Layer::Copper(0), polygon, kind: RegionKind::Copper } };
    Footprint { name: "Tie2".into(), items: vec![pad(31, "1", -1.0, 0), pad(32, "2", 1.0, 1), copper], ..Default::default() }
}

fn part(id: u64, designator: &str, at: Point, kind: PartType) -> Component {
    Component {
        part: Default::default(), id: Id(id), origin: None, designator: designator.into(),
        placement: BoardPlacement::from_xf(Placement { at, rotation: 0.0, mirror: false }),
        footprint: joined(), params: vec![Param { name: COMPONENT_KIND.into(), value: kind.label().into() }], unique_id: String::new(), locked: false,
    }
}

fn project(parts: Vec<Component>) -> Project {
    let layer = |n: u8, name: &str| StackLayer { layer: Some(Layer::Copper(n)), name: name.into(), kind: StackKind::Signal, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let at = [pt(0, 0), pt(mm(30.0), 0), pt(mm(30.0), mm(20.0)), pt(0, mm(20.0))];
    let mut p = Project::new("ties");
    p.boards = vec![Board {
        id: Id(1), name: "Main".into(), file: "Main.PcbDoc".into(),
        stack: LayerStack { layers: vec![layer(0, "Top"), layer(1, "Bottom")] },
        nets: ["A", "B"].map(|n| Net { name: n.into() }).to_vec(),
        outline: (0..4).map(|i| Edge::Line { a: at[i], b: at[(i + 1) % 4] }).collect(),
        components: parts.into_iter().map(Into::into).collect(),
        ..Default::default()
    }.into()];
    p
}

/// The violations KiCad finds that copper which touches another net's gives, and a part that is not as in its library.
fn faults(cli: &Path, board: &Path) -> Vec<String> {
    let to = board.with_extension("drc.json");
    let o = run(cli, &["pcb", "drc", "--severity-all", "--format", "json", "-o", to.to_str().unwrap(), board.to_str().unwrap()]);
    assert!(o.status.success(), "{}", out_text(&o));
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(to).unwrap()).unwrap();
    v["violations"].as_array().unwrap().iter().filter_map(|v| v["type"].as_str()).filter(|t| ["shorting_items", "clearance", "lib_footprint_mismatch"].contains(t)).map(String::from).collect()
}

#[test]
fn an_exported_net_tie_is_no_short() {
    let dir = temp_dir("export-tie");
    let files = coppercraft_kicad::write_project(&project(vec![part(10, "NT1", pt(mm(10.0), mm(10.0)), PartType::NetTie)]), &dir, "ties").unwrap();
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    let mark = Doc::parse(&text).unwrap().root().find("footprint").unwrap().find("net_tie_pad_groups").unwrap().raw().to_string();
    assert_eq!(mark, "(net_tie_pad_groups \"1, 2\")");
    assert!(import_project(&files.project).unwrap().project.boards[0].components[0].is_net_tie());
    if let Some(cli) = kicad_cli() {
        assert_eq!(faults(&cli, &files.boards[0]), [""; 0], "{text}");
        std::fs::write(&files.boards[0], text.replace(&mark, "")).unwrap();
        let bare = faults(&cli, &files.boards[0]);
        assert!(bare.iter().any(|t| t != "lib_footprint_mismatch"), "{bare:?}");
    } else {
        coppercraft_skips::skip("an_exported_net_tie_is_no_short", "kicad-cli");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A part with the same footprint that is no net tie has one of its own in the library, without the mark.
#[test]
fn the_library_has_the_mark_for_net_ties_only() {
    let dir = temp_dir("export-tie-lib");
    let parts = vec![part(10, "R1", pt(mm(10.0), mm(10.0)), PartType::Standard), part(11, "NT1", pt(mm(20.0), mm(10.0)), PartType::NetTie), part(12, "NT2", pt(mm(20.0), mm(5.0)), PartType::NetTieInBom)];
    let files = coppercraft_kicad::write_project(&project(parts), &dir, "ties").unwrap();
    let marked = |f: &Path| std::fs::read_to_string(f).unwrap().contains("net_tie_pad_groups");
    assert_eq!(files.footprints.iter().map(|f| marked(f)).collect::<Vec<_>>(), [false, true]);
    let text = std::fs::read_to_string(&files.boards[0]).unwrap();
    let doc = Doc::parse(&text).unwrap();
    let on_board: Vec<_> = doc.root().find_all("footprint").map(|f| (f.word(0).into_owned(), f.find("net_tie_pad_groups").is_some())).collect();
    assert_eq!(on_board.iter().map(|f| f.1).collect::<Vec<_>>(), [false, true, true]);
    assert!(on_board[0].0 != on_board[1].0 && on_board[1].0 == on_board[2].0, "{on_board:?}");
    std::fs::remove_dir_all(dir).unwrap();
}
