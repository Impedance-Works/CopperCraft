//! The layers of a blind via in a part on the bottom: the board's in an Altium file, the
//! footprint's here. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord, build};
use coppercraft_altium_import::{import, writeback::export};
use coppercraft_model::geom::Point;
use coppercraft_model::pcb::{Kind, Layer};

/// Top, a signal layer, an internal plane, Bottom, and a part on the bottom with a through via,
/// one from the plane to the bottom and one from the top to the signal layer.
#[test]
fn blind_vias_in_a_bottom_part_keep_their_layers_both_ways() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    std::fs::create_dir_all(dir.join("in")).unwrap();
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "39"), ("LAYER39NEXT", "32"), ("LAYER32NEXT", "0")]));
    doc.components_mut().push(PropRecord::from_pairs(&[("X", "1000mil"), ("Y", "1000mil"), ("ROTATION", "0"), ("LAYER", "BOTTOM"), ("SOURCEDESIGNATOR", "U1")]));
    let ends = [(1, 32), (39, 32), (1, 2)];
    for (k, (from, to)) in ends.into_iter().enumerate() {
        let mut v = build::via();
        v.set_x(10_000_000 + 1_000_000 * k as i32);
        v.set_y(10_000_000);
        v.set_diameter(200_000);
        v.set_hole(100_000);
        v.set_layers(from, to);
        v.set_component(Some(0));
        doc.vias_mut().push(v);
    }
    let src = dir.join("in/Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    let mut p = import(&src).unwrap().project;
    let part = &p.boards[0].components[0];
    assert!(part.bottom());
    let layers: Vec<_> = part.footprint.items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some((v.from, v.to)) } else { None }).collect();
    let cu = Layer::Copper;
    assert_eq!(layers, [(cu(0), cu(3)), (cu(0), cu(1)), (cu(2), cu(3))]);
    let spans: Vec<_> = coppercraft_gerber::drills(&p.boards[0]).iter().map(|d| d.span).collect();
    assert_eq!(spans, [None, Some((2, 3)), Some((0, 1))]);

    // Nothing to write back; a moved part's vias keep their layers.
    let same = export(&p, &src, &dir.join("same")).unwrap();
    assert!(same.changed.is_empty() && same.warnings.is_empty(), "{:?} {:?}", same.changed, same.warnings);
    p.boards[0].components[0].placement.at = Point { x: 30_000_000, y: 30_000_000 };
    export(&p, &src, &dir.join("moved")).unwrap();
    let now = PcbDoc::read(&dir.join("moved/Board.PcbDoc")).unwrap();
    assert_eq!(now.vias().iter().map(|v| (v.from_layer_id(), v.to_layer_id())).collect::<Vec<_>>(), ends);
    assert!(now.vias()[0].x() != doc.vias()[0].x());

    // On the other side they run from the other side.
    p.boards[0].components[0].placement.mirror = false;
    export(&p, &src, &dir.join("flipped")).unwrap();
    let now = PcbDoc::read(&dir.join("flipped/Board.PcbDoc")).unwrap();
    assert_eq!(now.vias().iter().map(|v| (v.from_layer_id(), v.to_layer_id())).collect::<Vec<_>>(), [(1, 32), (1, 2), (39, 32)]);

    // A board read before that has them the other way round: refused.
    p.boards[0].imported = 6;
    let err = export(&p, &src, &dir.join("old")).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("bottom-side parts") && err.contains("import it again first"), "{err}");
}
