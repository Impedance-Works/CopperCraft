//! Slotted holes turned inside their pad. Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord, build};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Kind};

/// Each pad's angle, size and slot (width, length), in board order.
fn pads(b: &Board) -> Vec<(f64, Point, Option<(i64, Option<i64>)>)> {
    let pad = |i: &coppercraft_model::pcb::Item| match &i.kind {
        Kind::Pad(p) => Some((p.angle, p.size, p.hole.as_ref().map(|h| (h.diameter, h.slot)))),
        _ => None,
    };
    b.items.iter().filter_map(|i| pad(i)).collect()
}

#[test]
fn a_slot_along_the_pads_y_turns_the_pad_and_writes_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let src = dir.join("Board.PcbDoc");
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    // Four 40 by 80 mil pads turned 30 degrees, each with a 20 by 60 mil slot: along the pad's
    // X, along its Y (both ways round), and askew.
    for (k, turn) in [0.0, 270.0, 90.0, 45.0].into_iter().enumerate() {
        let mut p = build::pad(&(k + 1).to_string());
        p.set_layer_id(74);
        p.set_x(1_000_000 * (k as i32 + 1));
        p.set_rotation(30.0);
        (p.set_top_size_x(400_000), p.set_mid_size_x(400_000), p.set_bottom_size_x(400_000));
        (p.set_top_size_y(800_000), p.set_mid_size_y(800_000), p.set_bottom_size_y(800_000));
        p.set_hole(200_000);
        p.set_plated(true);
        build::set_pad_slot(&mut p, 600_000, turn);
        doc.pads_mut().push(p);
    }
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let imp = coppercraft_altium_import::import(&src).unwrap();
    let p = imp.project;
    // The slot runs along the model pad's X, so a pad with it along Y comes in turned a quarter
    // with its sizes swapped. The askew one cannot be said, and is named.
    let slot = Some((508_000, Some(1_524_000)));
    let (upright, turned) = (pt(1_016_000, 2_032_000), pt(2_032_000, 1_016_000));
    assert_eq!(pads(&p.boards[0]), [(30.0, upright, slot), (120.0, turned, slot), (120.0, turned, slot), (30.0, upright, slot)]);
    let askew: Vec<_> = imp.warnings.iter().filter(|w| w.contains("slotted hole")).collect();
    assert!(askew.len() == 1 && askew[0].contains("1 slotted hole(s)"), "{:?}", imp.warnings);

    let render = |q: &coppercraft_model::Project| coppercraft_altium_import::writeback::render(q, &src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    assert!(render(&p) == original, "an untouched board changed");

    // Turn the second pad another quarter and lengthen it: the record gets the pad's own
    // rotation and the length on its Y, and keeps its slot.
    let mut q = p.clone();
    let mut it = (*q.boards[0].items[1]).clone();
    let Kind::Pad(pad) = &mut it.kind else { panic!("not a pad") };
    (pad.angle, pad.size.x) = (210.0, 2_540_000);
    q.boards[0].items[1] = it.into();
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, render(&q)).unwrap();
    let now = PcbDoc::read(&out).unwrap();
    let r = &now.pads()[1];
    assert_eq!((r.rotation(), r.top_size_x(), r.top_size_y(), r.mid_size_y(), r.slot_angle()), (120.0, 400_000, 1_000_000, 1_000_000, Some(90.0)));
    assert!(now.pads()[0] == doc.pads()[0] && now.pads()[2..] == doc.pads()[2..], "untouched pad records changed");
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    assert_eq!(pads(&back.boards[0]), pads(&q.boards[0]));

    // A board read before slots were turned has those pads the other way round: refused.
    q.boards[0].imported = 2;
    let err = coppercraft_altium_import::writeback::render(&q, &src).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("slotted holes") && err.contains("import it again first"), "{err}");
}
