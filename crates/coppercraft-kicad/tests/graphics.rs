//! Lines, arcs and circles drawn on the board itself. KiCad has tracks on copper only: it drops a
//! track on any other layer when it opens the board, and says nothing. So it is asked to open the
//! board and save it again, and what is left is counted.

mod common;
use common::*;
use coppercraft_kicad::sexpr::{self, Node};
use coppercraft_model::geom::{Arc, mm, pt};
use coppercraft_model::pcb::{self, Board, Edge, Kind, Layer, Net, NetId, StackKind, StackLayer};
use coppercraft_model::{Id, Project};
use std::collections::BTreeMap;

const DRAWN: [Layer; 9] = [Layer::TopOverlay, Layer::BottomOverlay, Layer::TopSolder, Layer::BottomPaste, Layer::Mechanical(2), Layer::COURTYARD, Layer::KeepOut, Layer::DrillGuide, Layer::DrillDrawing];

/// Two lines, an arc and a circle on each layer of [`DRAWN`] and on both copper layers.
fn project() -> Project {
    let layer = |i: u8| StackLayer { layer: Some(Layer::Copper(i)), name: format!("L{i}"), kind: StackKind::Signal, thickness: mm(0.035), material: String::new(), dielectric_constant: None, ply: None, altium: None };
    let mut b = Board { id: Id(50), name: "Main".into(), nets: vec![Net { name: "GND".into() }], ..Default::default() };
    b.stack.layers = (0..2).map(layer).collect();
    let corners = [(0.0, 0.0), (60.0, 0.0), (60.0, 60.0), (0.0, 60.0)].map(|(x, y)| pt(mm(x), mm(y)));
    b.outline = (0..4).map(|i| Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let copper = [Layer::Copper(0), Layer::Copper(1)];
    for (i, layer) in DRAWN.into_iter().chain(copper).enumerate() {
        let (y, width) = (3.0 + 5.0 * i as f64, mm(0.2));
        let line = |x: f64| Kind::Track { layer, a: pt(mm(x), mm(y)), b: pt(mm(x + 5.0), mm(y + 1.0)), width };
        let arc = |x: f64, sweep| Kind::Arc { layer, arc: Arc::from_angles(pt(mm(x), mm(y)), mm(1.5), 30.0, sweep), width };
        let kinds = [line(2.0), line(12.0), arc(25.0, 90.0), Kind::Arc { layer, arc: Arc { sweep: 360.0, ..Arc::from_angles(pt(mm(40.0), mm(y)), mm(1.5), 0.0, 90.0) }, width }];
        let net = copper.contains(&layer).then_some(NetId(0));
        b.items.extend(kinds.into_iter().enumerate().map(|(k, kind)| pcb::Item { id: Id(100 + (10 * i + k) as u64), origin: None, net, kind }.into()));
    }
    let mut p = Project::new("demo");
    p.boards = vec![b.into()];
    p
}

/// How many of each kind of drawing and track the board has on each layer.
fn count(board: &Node) -> BTreeMap<(String, String), usize> {
    let mut out = BTreeMap::new();
    for head in ["segment", "arc", "gr_line", "gr_arc", "gr_circle"] {
        for n in board.find_all(head) {
            let layer = n.find("layer").and_then(|l| l.arg(0)).unwrap_or_default();
            *out.entry((layer.to_string(), head.to_string())).or_default() += 1;
        }
    }
    out
}

#[test]
fn lines_and_arcs_off_copper_are_still_there_after_kicad_opens_the_board() {
    let dir = temp_dir("graphics");
    let files = coppercraft_kicad::write_project(&project(), &dir, "demo").unwrap();
    let read = || count(&sexpr::parse(&std::fs::read_to_string(&files.boards[0]).unwrap()).unwrap());
    let mut want = BTreeMap::from([(("Edge.Cuts".to_string(), "gr_line".to_string()), 4)]);
    for layer in ["F.SilkS", "B.SilkS", "F.Mask", "B.Paste", "User.2", "F.CrtYd", "Cmts.User", "Eco1.User", "Dwgs.User"] {
        want.extend([("gr_line", 2), ("gr_arc", 1), ("gr_circle", 1)].map(|(head, n)| ((layer.to_string(), head.to_string()), n)));
    }
    // On copper they stay tracks, where a circle is two arcs.
    for layer in ["F.Cu", "B.Cu"] {
        want.extend([("segment", 2), ("arc", 3)].map(|(head, n)| ((layer.to_string(), head.to_string()), n)));
    }
    // What KiCad opened comes first: it is what counts.
    let ours = read();
    if let Some(cli) = kicad_cli() {
        let o = run(&cli, &["pcb", "upgrade", "--force", files.boards[0].to_str().unwrap()]);
        assert!(o.status.success(), "{}", out_text(&o));
        assert_eq!(read(), want, "as KiCad opened it");
    } else {
        coppercraft_skips::skip("lines_and_arcs_off_copper_are_still_there_after_kicad_opens_the_board", "kicad-cli");
    }
    assert_eq!(ours, want, "as we wrote it");
    std::fs::remove_dir_all(&dir).ok();
}
