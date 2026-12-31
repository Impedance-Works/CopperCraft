//! Pads whose copper is off the pad's own place (Altium's Offset From Hole Center). Hand-made
//! files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{PcbDoc, Primitive, PropRecord, build, units_to_nm};
use coppercraft_altium_import::{Imported, board_read_otherwise, import, writeback};
use coppercraft_model::Project;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Kind, Layer};
use std::path::{Path, PathBuf};

/// Units of the file (1/10000 mil) as nanometres, rounded as the import does.
fn nm(x: i32, y: i32) -> Point {
    pt(units_to_nm(x), units_to_nm(y))
}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-offset-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Surface pads 1 and 2 of a top part turned 90 degrees and 3 of a bottom part, and free pad 4 with
/// a hole, each with its copper off its place by the same on every layer.
fn doc() -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    for (x, layer, turn) in [("100mil", "TOP", "90"), ("900mil", "BOTTOM", "0")] {
        doc.components_mut().push(PropRecord::from_pairs(&[("X", x), ("Y", "0mil"), ("LAYER", layer), ("ROTATION", turn), ("PATTERN", "HDR")]));
    }
    for (k, (part, layer, turn, off, hole)) in [(Some(0), 1, 270.0, (0, -374_016), 0), (Some(0), 1, 30.0, (100_000, 0), 0), (Some(1), 32, 90.0, (-98_425, 0), 0), (None, 74, 0.0, (50_000, 0), 300_000)].into_iter().enumerate() {
        let mut p = build::pad(&(k + 1).to_string());
        p.set_layer_id(layer);
        p.set_component(part);
        p.set_x(2_000_000 * (k as i32 + 1));
        p.set_y(1_000_000);
        p.set_shapes(1, 1, 1);
        for set in [coppercraft_altium::pcb::Pad::set_top_size_x, coppercraft_altium::pcb::Pad::set_top_size_y, coppercraft_altium::pcb::Pad::set_mid_size_x, coppercraft_altium::pcb::Pad::set_mid_size_y, coppercraft_altium::pcb::Pad::set_bottom_size_x, coppercraft_altium::pcb::Pad::set_bottom_size_y] {
            set(&mut p, 500_000);
        }
        p.set_rotation(turn);
        p.set_hole(hole);
        p.set_plated(true);
        for l in 0..32 {
            assert!(p.patch_size_shape(275 + 4 * l, &i32::to_le_bytes(off.0)) && p.patch_size_shape(403 + 4 * l, &i32::to_le_bytes(off.1)));
        }
        doc.pads_mut().push(p);
    }
    doc
}

fn written(dir: &Path) -> (PathBuf, Imported, Vec<u8>) {
    let src = dir.join("Board.PcbDoc");
    doc().to_compound().write(&src).unwrap();
    let (got, bytes) = (import(&src).unwrap(), std::fs::read(&src).unwrap());
    (src, got, bytes)
}

/// Where each pad's copper is on the board, by name.
fn places(b: &Board) -> Vec<(String, Point)> {
    let free = b.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), p.at)) } else { None });
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some((p.name.clone(), c.placement.xf().apply(p.at))) } else { None }));
    let mut v: Vec<_> = free.chain(parts).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn near(a: &[(String, Point)], b: &[(String, Point)]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && a.1.distance(b.1) < 300.0)
}

fn render(p: &Project, src: &Path) -> Vec<u8> {
    writeback::render(p, src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1
}

#[test]
fn a_pad_is_read_where_its_copper_is_and_an_untouched_board_is_unchanged() {
    let dir = dir("read");
    let (src, got, bytes) = written(&dir);
    // Turned with the pad: 270 degrees puts "down" to the left, and 90 "left" down.
    let want: Vec<_> = [nm(2_000_000 - 374_016, 1_000_000), nm(4_000_000 + 86_603, 1_050_000), nm(6_000_000, 1_000_000 - 98_425), nm(8_000_000, 1_000_000)].into_iter().zip(1..).map(|(p, n)| (n.to_string(), p)).collect();
    assert!(near(&places(&got.project.boards[0]), &want), "{:?}", places(&got.project.boards[0]));
    // Copper off a hole has no place of its own here, and that is said.
    let said: Vec<_> = got.warnings.iter().filter(|w| w.contains("not centred on the hole")).collect();
    assert!(said.len() == 1 && said[0].contains("1 pad ") && said[0].contains("(free pad 4 by 0.127 mm)") && said[0].contains("Do not make fab files"), "{:?}", got.warnings);
    assert!(render(&got.project, &src) == bytes, "an untouched board changed");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_moved_or_turned_part_keeps_the_offset_of_its_pads() {
    let dir = dir("move");
    let (src, got, _) = written(&dir);
    let before = doc();
    let out = dir.join("out.PcbDoc");
    for (by, turn, flip) in [(pt(2_540_000, 0), 0.0, false), (pt(0, 0), 90.0, false), (pt(1_270_000, -2_540_000), 45.0, false), (pt(0, 0), 0.0, true)] {
        let mut p = got.project.clone();
        for c in &mut p.boards[0].components {
            c.placement.at = c.placement.at + by;
            c.placement.rotation += turn;
            c.placement.mirror ^= flip;
        }
        std::fs::write(&out, render(&p, &src)).unwrap();
        let now = PcbDoc::read(&out).unwrap();
        for (a, b) in now.pads().iter().zip(before.pads()) {
            assert_eq!(a.prim().sub(5), b.prim().sub(5), "pad {} lost its offset", a.name());
        }
        if turn == 0.0 && !flip {
            assert_eq!((now.pads()[0].x(), now.pads()[0].y(), now.pads()[2].x()), (3_000_000, 1_000_000, 7_000_000));
        }
        let back = import(&out).unwrap().project;
        assert!(near(&places(&back.boards[0]), &places(&p.boards[0])), "{turn} {flip}: {:?} {:?}", places(&back.boards[0]), places(&p.boards[0]));
    }
    // A new Altium file has the copper in the same places.
    let p = got.project.clone();
    let new = writeback::render_new(&p).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    std::fs::write(&out, new).unwrap();
    assert!(near(&places(&import(&out).unwrap().project.boards[0]), &places(&p.boards[0])));
    std::fs::remove_dir_all(&dir).ok();
}

/// A board from before this was read has these pads at their own place: writing it back leaves them
/// there, and it is to be imported again. One without such pads is not.
#[test]
fn an_older_import_is_told_only_when_it_has_such_pads() {
    let dir = dir("older");
    let (src, got, bytes) = written(&dir);
    let mut old = got.project.clone();
    old.boards[0].imported = 12;
    for c in &mut old.boards[0].components {
        let pl = c.placement.xf();
        for i in &mut c.footprint.items {
            if let Kind::Pad(p) = &mut i.kind {
                p.at = pl.unapply(nm(2_000_000 * p.name.parse::<i32>().unwrap(), 1_000_000));
            }
        }
    }
    assert!(render(&old, &src) == bytes, "an older import moved the pads in the file");
    assert!(got.read_otherwise(&old).is_some_and(|w| w.contains("wrong place") && w.contains("import it again")));
    assert_eq!((got.read_otherwise(&got.project), board_read_otherwise(12, &got.project)), (None, None));

    let mut plain = doc();
    plain.pads_mut().iter_mut().for_each(|p| assert!(p.patch_size_shape(275, &[0; 256])));
    plain.to_compound().write(&src).unwrap();
    let plain = import(&src).unwrap();
    old = plain.project.clone();
    old.boards[0].imported = 12;
    assert_eq!((plain.read_otherwise(&old), board_read_otherwise(12, &old)), (None, None));
    std::fs::remove_dir_all(&dir).ok();
}

/// What has no place in the model is named, once and only where it is so.
#[test]
fn square_holes_and_vias_with_a_size_for_each_layer_are_named() {
    let dir = dir("held");
    let said = |square: bool, mode: u8, inner: i32| {
        let mut d = doc();
        d.board_records_mut()[0] = PropRecord::from_pairs(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "32"), ("LAYER32NEXT", "0"), ("ORIGINX", "100mil"), ("ORIGINY", "50mil")]);
        d.nets_mut().push(PropRecord::from_pairs(&[("NAME", "GND")]));
        d.pads_mut().iter_mut().for_each(|p| assert!(p.patch_size_shape(275, &[0; 256]) && p.patch_size_shape(262, &[u8::from(square && p.hole() > 0)])));
        let mut v = build::via();
        v.set_diameter(240_000);
        v.set_hole(120_000);
        v.set_layers(1, 32);
        v.set_net(Some(0));
        v.set_x(2_000_000);
        v.set_y(1_000_000);
        let main = v.prim_mut().sub_mut(0);
        assert!(main.len() >= 203, "{}", main.len());
        main[74] = mode;
        main[75..203].copy_from_slice(&240_000i32.to_le_bytes().repeat(32));
        // Layer 2 is on the board, layer 3 is not.
        main[79..83].copy_from_slice(&inner.to_le_bytes());
        main[83..87].copy_from_slice(&1i32.to_le_bytes());
        d.vias_mut().push(v);
        let src = dir.join("Board.PcbDoc");
        d.to_compound().write(&src).unwrap();
        import(&src).unwrap().warnings.into_iter().filter(|w| w.contains("Do not make fab files")).collect::<Vec<_>>()
    };
    assert_eq!((said(false, 2, 240_000), said(false, 0, 300_000)), (vec![], vec![]));
    let both = said(true, 2, 300_000);
    assert!(both.len() == 1 && both[0].contains("1 pad with a square hole (free pad 4)") && both[0].contains("1 via with different diameters on different layers (GND at 2.540, 1.270 mm)"), "{both:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Pads the import draws where an offset does not count: at its hole, on another layer, or on its
/// centre as its layers differ. An edit that makes the offset count leaves the copper in place.
#[test]
fn copper_stays_where_it_was_drawn_when_an_edit_makes_its_offset_count() {
    let dir = dir("counts");
    let (src, out) = (dir.join("Board.PcbDoc"), dir.join("Out.PcbDoc"));
    let mut d = doc();
    // Surface pad 1 has no offset on its own layer, the top, and one on the bottom.
    let set = |p: &mut coppercraft_altium::pcb::Pad, id: usize, x: i32, y: i32| assert!(p.patch_size_shape(271 + 4 * id, &x.to_le_bytes()) && p.patch_size_shape(399 + 4 * id, &y.to_le_bytes()));
    set(&mut d.pads_mut()[0], 1, 0, 0);
    // Free pad 5 has no hole and another offset on the bottom than on the other layers.
    let mut p = d.pads()[3].clone();
    p.set_name("5");
    p.set_x(10_000_000);
    p.set_hole(0);
    set(&mut p, 32, 0, 70_000);
    d.pads_mut().push(p);
    d.to_compound().write(&src).unwrap();
    let got = import(&src).unwrap();
    let write = |edit: &dyn Fn(&mut Board)| {
        let mut p = got.project.clone();
        edit(&mut p.boards[0]);
        let files = writeback::render(&p, &src).unwrap().0;
        std::fs::write(&out, &files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        (places(&p.boards[0]), places(&import(&out).unwrap().project.boards[0]), PcbDoc::read(&out).unwrap())
    };
    let free = |b: &mut Board, name: &str, edit: &dyn Fn(&mut coppercraft_model::pcb::Pad)| b.items.iter_mut().for_each(|i| if let Kind::Pad(q) = &mut i.kind && q.name == name { edit(q) });
    let mut wrong = vec![];
    let edits: [(&str, &dyn Fn(&mut Board)); 4] = [
        ("hole removed", &|b| free(b, "4", &|q| q.hole = None)),
        ("hole removed, to the top", &|b| free(b, "4", &|q| (q.hole, q.layer) = (None, Layer::Copper(0)))),
        ("part flipped", &|b| b.components[0].placement.mirror ^= true),
        ("to the top", &|b| free(b, "5", &|q| q.layer = Layer::Copper(0))),
    ];
    for (what, edit) in edits {
        let (want, back, _) = write(edit);
        if !near(&want, &back) { wrong.push(what) }
    }
    assert!(wrong.is_empty(), "moved: {wrong:?}");
    // A pad moved with its hole keeps the offset it has in the file.
    let (want, back, now) = write(&|b| free(b, "4", &|q| q.at.x += 1_000_000));
    assert!(near(&want, &back) && now.pads()[3].furthest_offset() == 50_000.0, "{want:?} {back:?}");
    std::fs::remove_dir_all(&dir).ok();
}
