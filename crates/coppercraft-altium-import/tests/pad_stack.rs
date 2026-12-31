//! Pads with their own size on the inner copper layers (Altium's Top-Middle-Bottom stack).
//! Hand-made files only.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{Pad as Pcb, PcbDoc, Primitive, PropRecord, build};
use coppercraft_model::Project;
use coppercraft_model::geom::pt;
use coppercraft_model::pcb::{Board, Kind, Pad, PadShape};

fn pads(b: &Board) -> Vec<Pad> {
    b.items.iter().filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.clone()) } else { None }).collect()
}

fn edit(q: &mut Project, i: usize, change: impl Fn(&mut Pad)) {
    let mut it = (*q.boards[0].items[i]).clone();
    let Kind::Pad(p) = &mut it.kind else { panic!("not a pad") };
    change(p);
    q.boards[0].items[i] = it.into();
}

#[test]
fn a_pads_inner_size_is_read_from_its_stack_and_written_back() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-stack-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    // Three round 80 mil pads whose middle size field says 60 mil: one simple (the field is
    // stale), one a top, middle, bottom stack, and one simple with the same size everywhere.
    for (k, (mid, mode)) in [(600_000, 0), (600_000, 1), (800_000, 0)].into_iter().enumerate() {
        let mut p = build::pad(&(k + 1).to_string());
        p.set_layer_id(74);
        p.set_x(1_000_000 * (k as i32 + 1));
        p.set_shapes(1, 1, 1);
        (p.set_top_size_x(800_000), p.set_mid_size_x(mid), p.set_bottom_size_x(800_000));
        (p.set_top_size_y(800_000), p.set_mid_size_y(mid), p.set_bottom_size_y(800_000));
        p.set_hole(300_000);
        p.set_plated(true);
        build::set_pad_mode(&mut p, mode);
        doc.pads_mut().push(p);
    }
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let p = coppercraft_altium_import::import(&src).unwrap().project;
    let small = (PadShape::Round, pt(1_524_000, 1_524_000));
    assert_eq!(pads(&p.boards[0]).iter().map(|p| p.mid).collect::<Vec<_>>(), [None, Some(small), None]);

    let render = |q: &Project| coppercraft_altium_import::writeback::render(q, &src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    assert!(render(&p) == original, "an untouched board changed");
    // A board read before inner sizes were (import revision 4) leaves the file's alone.
    let mut old = p.clone();
    old.boards[0].imported = 4;
    edit(&mut old, 1, |p| p.mid = None);
    assert!(render(&old) == original, "an older import flattened the file's stack");

    // A larger top leaves the inner size where it is; a new inner size makes a simple pad a stack.
    let mut q = p.clone();
    edit(&mut q, 1, |p| p.size = pt(2_540_000, 2_540_000));
    edit(&mut q, 2, |p| p.mid = Some((PadShape::Rect, pt(1_016_000, 1_270_000))));
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, render(&q)).unwrap();
    let now = PcbDoc::read(&out).unwrap();
    let of = |i: usize| (now.pads()[i].stack_mode(), now.pads()[i].top_size_x(), now.pads()[i].mid_size_x(), now.pads()[i].mid_size_y(), now.pads()[i].mid_shape());
    assert_eq!((of(1), of(2)), ((1, 1_000_000, 600_000, 600_000, 1), (1, 800_000, 400_000, 500_000, 2)));
    assert!(now.pads()[0] == doc.pads()[0], "an untouched pad record changed");
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    assert_eq!(pads(&back.boards[0]), pads(&q.boards[0]));
    std::fs::remove_dir_all(&dir).ok();
}

/// On a bottom part the two sides are the other way up, which an older import already allowed for.
#[test]
fn a_bottom_parts_sizes_for_each_layer_survive_an_older_import() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-layers-bottom-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let mut doc = full_stack(&[&|_| 600_000, &|k| 500_000 + k as i32]);
    doc.components_mut().push(PropRecord::from_pairs(&[("X", "100mil"), ("Y", "0mil"), ("LAYER", "BOTTOM"), ("ROTATION", "0"), ("PATTERN", "HDR")]));
    for p in doc.pads_mut() {
        p.set_component(Some(0));
        p.set_bottom_size_x(900_000);
        p.set_bottom_size_y(900_000);
    }
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let imported = coppercraft_altium_import::import(&src).unwrap();
    assert!(imported.warnings.iter().all(|w| !w.contains("inner layers")), "{:?}", imported.warnings);
    let mut p = imported.project;
    let render = |q: &Project| coppercraft_altium_import::writeback::render(q, &src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    assert!(render(&p) == original, "an untouched board changed");
    p.boards[0].imported = 5;
    {
        let Kind::Pad(pad) = &p.boards[0].components[0].footprint.items[0].kind else { panic!("not a pad") };
        assert_eq!((pad.size.x, pad.mid, pad.bottom.map(|b| b.1.x)), (2_286_000, Some((PadShape::Round, pt(1_524_000, 1_524_000))), Some(2_032_000)));
    }
    // As revision 5 read these pads: the board's top stood in for the inner layers.
    for it in &mut p.boards[0].components[0].footprint.items {
        if let Kind::Pad(pad) = &mut it.kind {
            pad.mid = pad.bottom.filter(|b| *b != (pad.shape, pad.size));
            pad.mid_layers = None;
        }
    }
    assert!(render(&p) == original, "an older import flattened the file's stack");

    let found = coppercraft_altium_import::library::harvest(&[src], &[]).unwrap();
    assert!(found.warnings.iter().all(|w| !w.contains("inner layers")), "{:?}", found.warnings);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn swapping_a_pads_sides_keeps_its_inner_copper() {
    let (a, b, c) = ((PadShape::Rect, pt(3, 3)), (PadShape::Round, pt(2, 2)), (PadShape::Round, pt(1, 1)));
    let pad = |bottom, mid| Pad { name: "1".into(), at: pt(0, 0), angle: 0.0, layer: coppercraft_model::pcb::Layer::MultiLayer, shape: a.0, size: a.1, bottom, mid, mid_layers: None, expansion: Default::default(), hole: None, net: None };
    // Each stack as (top, inner, bottom), before and after.
    for (bottom, mid, top_now, mid_now) in [(None, Some(c), a, Some(c)), (Some(b), None, b, Some(a)), (Some(b), Some(b), b, None), (Some(b), Some(c), b, Some(c))] {
        let mut p = pad(bottom, mid);
        p.swap_sides();
        assert_eq!(((p.shape, p.size), p.mid, p.bottom), (top_now, mid_now, bottom.map(|_| a)));
        p.swap_sides();
        assert_eq!((p.bottom, p.mid.unwrap_or(a)), (bottom, mid.unwrap_or(a)), "twice is no change");
    }
}

/// Round pads on a four layer board, each layer its own size: 80 mil on top and at the bottom, and
/// `inner(k)` (10 000ths of a mil) on inner layer `k`.
fn full_stack(inner: &[&dyn Fn(usize) -> i32]) -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")]));
    for (n, size) in inner.iter().enumerate() {
        let mut p = build::pad(&(n + 1).to_string());
        p.set_layer_id(74);
        p.set_x(1_000_000 * (n as i32 + 1));
        p.set_shapes(1, 1, 1);
        // The middle size is Mid-Layer 1's, and entry `k` of the block is Mid-Layer `k + 2`'s.
        p.set_top_size_x(800_000);
        p.set_mid_size_x(size(0));
        p.set_bottom_size_x(800_000);
        p.set_top_size_y(800_000);
        p.set_mid_size_y(size(0));
        p.set_bottom_size_y(800_000);
        p.set_hole(300_000);
        p.set_plated(true);
        for k in 0..29 {
            p.patch_size_shape(4 * k, &size(k + 1).to_le_bytes());
            p.patch_size_shape(116 + 4 * k, &size(k + 1).to_le_bytes());
            p.patch_size_shape(232 + k, &[1]);
        }
        build::set_pad_mode(&mut p, 2);
        doc.pads_mut().push(p);
    }
    doc
}

#[test]
fn a_size_for_each_layer_is_read_where_the_inner_ones_agree_and_named_where_not() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-layers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let doc = full_stack(&[&|_| 600_000, &|k| if k == 0 { 500_000 } else { 600_000 }, &|_| 800_000]);
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();
    let imported = coppercraft_altium_import::import(&src).unwrap();
    let p = imported.project;
    let round = |nm: i64| (PadShape::Round, pt(nm, nm));
    let ps = pads(&p.boards[0]);
    assert_eq!((ps[0].mid, &ps[0].mid_layers), (Some(round(1_524_000)), &None));
    assert_eq!((ps[1].mid, &ps[1].mid_layers), (Some(round(1_524_000)), &Some(vec![round(1_270_000), round(1_524_000)])));
    assert_eq!((ps[2].mid, &ps[2].mid_layers), (None, &None));
    assert!(imported.warnings.iter().all(|w| !w.contains("inner layers")), "{:?}", imported.warnings);

    let render = |q: &Project| coppercraft_altium_import::writeback::render(q, &src).unwrap();
    let file = |q: &Project| render(q).0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    let reread = |q: &Project| {
        let out = dir.join("out.PcbDoc");
        std::fs::write(&out, file(q)).unwrap();
        (PcbDoc::read(&out).unwrap(), coppercraft_altium_import::import(&out).unwrap().project)
    };
    let inner = |d: &PcbDoc, i: usize| (0..29).map(|k| d.pads()[i].size_and_shape().unwrap().size_x(k)).collect::<Vec<_>>();
    assert!(file(&p) == original, "an untouched board changed");

    // Read before these sizes were (import revision 5): the file's stay, whatever else is edited.
    let mut old = p.clone();
    old.boards[0].imported = 5;
    (0..3).for_each(|i| edit(&mut old, i, |p| (p.mid, p.mid_layers) = (None, None)));
    assert!(file(&old) == original, "an older import flattened the file's stack");
    edit(&mut old, 0, |p| p.size = pt(2_540_000, 2_540_000));
    let (now, _) = reread(&old);
    assert_eq!((now.pads()[0].top_size_x(), inner(&now, 0)), (1_000_000, inner(&doc, 0)));

    // A new inner size goes to every inner layer; a new top leaves sizes that were not read alone.
    let mut q = p.clone();
    edit(&mut q, 0, |p| p.mid = Some((PadShape::Rect, pt(1_016_000, 1_270_000))));
    edit(&mut q, 1, |p| p.size = pt(2_540_000, 2_540_000));
    let (now, back) = reread(&q);
    assert_eq!(pads(&back.boards[0]), pads(&q.boards[0]));
    assert_eq!((now.pads()[1].top_size_x(), inner(&now, 1)), (1_000_000, inner(&doc, 1)));
    assert_eq!((now.pads()[0].mid_size_x(), now.pads()[0].mid_shape()), (400_000, 2), "Mid-Layer 1 too");

    // One size for inner layers that differ in the file goes to every inner layer, and writes back.
    let mut q = p.clone();
    edit(&mut q, 1, |p| (p.mid, p.mid_layers) = (Some((PadShape::Round, pt(1_016_000, 1_016_000))), None));
    let (_, report) = render(&q);
    assert!(report.warnings.iter().all(|w| !w.contains("inner layers")), "{:?}", report.warnings);
    assert_eq!(inner(&reread(&q).0, 1), vec![400_000; 29]);
    std::fs::remove_dir_all(&dir).ok();
}

/// A board with many pads that each have their own inner sizes reads every one, with nothing held back.
#[test]
fn many_pads_with_their_own_inner_sizes_are_all_read() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-uneven-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let uneven = |k: usize| 500_000 + k as i32;
    let import = |n: usize| {
        full_stack(&vec![&uneven as &dyn Fn(usize) -> i32; n]).to_compound().write(&src).unwrap();
        let got = coppercraft_altium_import::import(&src).unwrap();
        let layered = pads(&got.project.boards[0]).into_iter().filter(|p| p.mid_layers.as_ref().is_some_and(|v| v.len() == 2 && v[0] != v[1])).count();
        (layered, got.warnings)
    };
    let (few, warn_few) = import(8);
    let (many, warn_many) = import(11);
    assert_eq!((few, many), (8, 11));
    assert!(warn_few.iter().chain(&warn_many).all(|w| !w.contains("inner layers")), "{warn_few:?} {warn_many:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Mid-Layer 1 is not among the block's 29: a pad that differs there alone has its own size there,
/// where the board has that layer, and uses the record's middle size where it has not.
#[test]
fn a_pad_that_differs_on_the_first_inner_layer_alone_is_read_where_the_board_has_it() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-first-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let round = |nm: i64| (PadShape::Round, pt(nm, nm));
    let said = |stack: &[(&str, &str)]| {
        let mut d = full_stack(&[&|_| 600_000, &|_| 600_000]);
        d.pads_mut()[1].set_mid_size_x(800_000);
        d.pads_mut()[1].set_mid_size_y(800_000);
        *d.board_records_mut() = vec![PropRecord::from_pairs(stack)];
        d.to_compound().write(&src).unwrap();
        let imported = coppercraft_altium_import::import(&src).unwrap();
        let p = pads(&imported.project.boards[0])[1].clone();
        assert!(imported.warnings.iter().all(|w| !w.contains("inner layers")), "{:?}", imported.warnings);
        (p.mid, p.mid_layers)
    };
    let got = said(&[("LAYER1NEXT", "2"), ("LAYER2NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")]);
    assert_eq!(got, (Some(round(1_524_000)), Some(vec![round(2_032_000), round(1_524_000)])));
    let got = said(&[("LAYER1NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")]);
    assert_eq!(got, (Some(round(1_524_000)), None));
    std::fs::remove_dir_all(&dir).ok();
}

/// Its inner sizes stay in the file when the pad is edited here, and a new inner size is refused, but
/// not on a board without that layer, where the odd size is not used.
#[test]
fn a_pad_that_differs_on_the_first_inner_layer_alone_keeps_its_inner_sizes() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-first-back-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let edited = |has_first: bool, change: &dyn Fn(&mut Pad)| {
        let mut d = full_stack(&[&|_| 800_000]);
        d.pads_mut()[0].set_mid_size_x(500_000);
        d.pads_mut()[0].set_mid_size_y(500_000);
        if !has_first {
            *d.board_records_mut() = vec![PropRecord::from_pairs(&[("LAYER1NEXT", "3"), ("LAYER3NEXT", "32"), ("LAYER32NEXT", "0")])];
        }
        d.to_compound().write(&src).unwrap();
        let mut q = coppercraft_altium_import::import(&src).unwrap().project;
        edit(&mut q, 0, change);
        let (files, report) = coppercraft_altium_import::writeback::render(&q, &src).unwrap();
        let d = PcbDoc::from_bytes(&files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
        let (a, s) = (&d.pads()[0], d.pads()[0].size_and_shape().unwrap());
        ((a.top_size_x(), a.mid_size_x(), a.mid_size_y(), s.size_x(0), s.size_x(28)), report.warnings.iter().any(|w| w.contains("inner size of pad 1 was not written back")))
    };
    let top = |p: &mut Pad| p.size = pt(2_540_000, 2_540_000);
    let inner = |p: &mut Pad| (p.mid, p.mid_layers) = (Some((PadShape::Round, pt(1_016_000, 1_016_000))), None);
    let got = [edited(true, &top), edited(true, &inner), edited(false, &inner)];
    assert_eq!(got, [((1_000_000, 500_000, 500_000, 800_000, 800_000), false), ((800_000, 400_000, 400_000, 400_000, 400_000), false), ((800_000, 400_000, 400_000, 400_000, 400_000), false)]);
    std::fs::remove_dir_all(&dir).ok();
}

/// Four through pads in top, middle, bottom stacks, 2.4 x 2.0 mm: round over a 25 % corner, 10 % over
/// 40 %, 25 % over round, and 30 % on every layer. `part` puts them in a part on the bottom.
fn rounded(part: bool) -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    if part {
        doc.components_mut().push(PropRecord::from_pairs(&[("X", "0mil"), ("Y", "0mil"), ("LAYER", "BOTTOM"), ("ROTATION", "0"), ("PATTERN", "HDR"), ("SOURCEDESIGNATOR", "J1")]));
    }
    for (k, sides) in SIDES.into_iter().enumerate() {
        let mut p = build::pad(&(k + 1).to_string());
        p.set_layer_id(74);
        p.set_x(1_500_000 * (k as i32 + 1));
        p.set_shapes(1, 1, 1);
        [Pcb::set_top_size_x, Pcb::set_mid_size_x, Pcb::set_bottom_size_x].iter().for_each(|set| set(&mut p, 944_880));
        [Pcb::set_top_size_y, Pcb::set_mid_size_y, Pcb::set_bottom_size_y].iter().for_each(|set| set(&mut p, 787_400));
        p.set_hole(393_700);
        p.set_plated(true);
        p.set_component(part.then_some(0));
        for (slots, r) in [(0..31, sides.0), (31..32, sides.1)] {
            for slot in slots {
                p.patch_size_shape(532 + slot, &[if r == 0 { 1 } else { 9 }]);
                p.patch_size_shape(564 + slot, &[r]);
            }
        }
        build::set_pad_mode(&mut p, 1);
        doc.pads_mut().push(p);
    }
    doc
}

/// The corner percent of each pad of [`rounded`] on top and at the bottom of the board; 0 is round.
const SIDES: [(u8, u8); 4] = [(0, 25), (10, 40), (25, 0), (30, 30)];

/// The real shape and the corner percent a pad record has on `slot` (0 top, 1 to 30 inner, 31 bottom).
fn slot(d: &PcbDoc, i: usize, slot: usize) -> (u8, u8) {
    let raw = d.pads()[i].prim().sub(5);
    (raw[532 + slot], raw[564 + slot])
}

fn curve(r: u8) -> PadShape {
    if r == 0 { PadShape::Round } else { PadShape::RoundRect(r) }
}

/// Each pad's shape on the top and the bottom of its footprint.
fn sides(b: &Board) -> Vec<(PadShape, PadShape)> {
    let own = b.components.iter().flat_map(|c| &c.footprint.items).filter_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.clone()) } else { None });
    pads(b).into_iter().chain(own).map(|p| (p.shape, p.bottom.map_or(p.shape, |b| b.0))).collect()
}

/// An export over a file: the new file and the warnings.
type Over = (Vec<u8>, Vec<String>);

/// Writes `d`, imports it, and gives the project with a way to export it over the file.
fn over(dir: &std::path::Path, d: &PcbDoc) -> (Vec<u8>, Project, impl Fn(&Project) -> Over + use<>) {
    std::fs::create_dir_all(dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    d.to_compound().write(&src).unwrap();
    let project = coppercraft_altium_import::import(&src).unwrap().project;
    let original = std::fs::read(&src).unwrap();
    (original, project, move |q: &Project| {
        let (files, report) = coppercraft_altium_import::writeback::render(q, &src).unwrap();
        (files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1, report.warnings)
    })
}

#[test]
fn the_bottom_has_its_own_corner_radius_in_an_import_and_in_edits_over_the_file() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-{}", std::process::id()));
    // As a top, middle, bottom stack, and with a size for each layer.
    for mode in [1, 2] {
        let mut d = rounded(false);
        for p in d.pads_mut() {
            p.patch_size_shape(0, &944_880i32.to_le_bytes().repeat(29));
            p.patch_size_shape(116, &787_400i32.to_le_bytes().repeat(29));
            p.patch_size_shape(232, &[1; 29]);
            build::set_pad_mode(p, mode);
        }
        let (original, p, render) = over(&dir, &d);
        assert_eq!(sides(&p.boards[0]), SIDES.map(|(t, b)| (curve(t), curve(b))));
        assert_eq!(pads(&p.boards[0])[3].bottom, None, "the same on every layer");
        assert!(render(&p).0 == original, "an untouched board changed");

        // One side's radius leaves the other's, and the inner layers', alone.
        let mut q = p.clone();
        edit(&mut q, 0, |p| p.bottom.as_mut().unwrap().0 = PadShape::RoundRect(35));
        edit(&mut q, 1, |p| p.shape = PadShape::RoundRect(15));
        edit(&mut q, 2, |p| p.bottom.as_mut().unwrap().0 = PadShape::RoundRect(45));
        edit(&mut q, 3, |p| p.shape = PadShape::RoundRect(20));
        let (bytes, warnings) = render(&q);
        assert!(warnings.is_empty(), "{warnings:?}");
        let now = PcbDoc::from_bytes(&bytes).unwrap();
        assert_eq!([0, 1, 2, 3].map(|i| (slot(&now, i, 0), slot(&now, i, 31))), [((1, 0), (9, 35)), ((9, 15), (9, 40)), ((9, 25), (9, 45)), ((9, 20), (9, 20))]);
        let back = over(&dir.join("back"), &now).1;
        assert_eq!(pads(&back.boards[0]), pads(&q.boards[0]));
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_simple_pad_given_another_corner_radius_at_the_bottom_gets_a_stack() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-simple-{}", std::process::id()));
    let mut d = rounded(false);
    // Simple pads use their top on every layer, whatever the file holds for the others.
    d.pads_mut().iter_mut().for_each(|p| build::set_pad_mode(p, 0));
    let (original, p, render) = over(&dir, &d);
    assert_eq!(sides(&p.boards[0]), SIDES.map(|(t, _)| (curve(t), curve(t))));
    assert!(render(&p).0 == original, "an untouched board changed");
    let mut q = p.clone();
    edit(&mut q, 1, |p| p.bottom = Some((PadShape::RoundRect(50), p.size)));
    edit(&mut q, 2, |p| p.bottom = Some((p.shape, pt(3_000_000, 3_000_000))));
    let now = PcbDoc::from_bytes(&render(&q).0).unwrap();
    assert_eq!([1, 2].map(|i| (now.pads()[i].stack_mode(), slot(&now, i, 0), slot(&now, i, 30), slot(&now, i, 31))), [(1, (9, 10), (9, 10), (9, 50)), (1, (9, 25), (9, 25), (9, 25))]);
    assert!(now.pads()[0] == d.pads()[0] && now.pads()[3] == d.pads()[3], "an untouched pad record changed");
    std::fs::remove_dir_all(&dir).ok();
}

/// A part on the bottom has the board's bottom as its own top; turned over, its sides swap in the file.
#[test]
fn a_flipped_parts_pads_keep_the_corner_radius_of_each_side() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-flip-{}", std::process::id()));
    let (original, p, render) = over(&dir, &rounded(true));
    assert_eq!(sides(&p.boards[0]), SIDES.map(|(t, b)| (curve(b), curve(t))));
    assert!(render(&p).0 == original, "an untouched board changed");
    let mut q = p.clone();
    q.boards[0].components[0].placement.mirror = false;
    let (bytes, warnings) = render(&q);
    assert!(warnings.is_empty(), "{warnings:?}");
    let now = PcbDoc::from_bytes(&bytes).unwrap();
    let code = |r: u8| (if r == 0 { 1 } else { 9 }, r);
    assert_eq!([0, 1, 2, 3].map(|i| (slot(&now, i, 0), slot(&now, i, 31))), SIDES.map(|(t, b)| (code(b), code(t))));
    std::fs::remove_dir_all(&dir).ok();
}

/// A project saved before the bottom's radius was read has a round bottom, or the top's: neither is an
/// edit, on a part on the bottom too, and the export says what the file keeps.
#[test]
fn an_older_import_leaves_the_bottoms_corner_radius_in_the_file() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-old-{}", std::process::id()));
    let older = |p: &mut Pad, bottom_part: bool| {
        if bottom_part {
            p.swap_sides();
        }
        // As it was read: without the per-layer block these pads are round on both sides.
        p.bottom = None;
        if bottom_part {
            p.swap_sides();
        }
    };
    for part in [false, true] {
        let (original, mut p, render) = over(&dir, &rounded(part));
        if part {
            for it in &mut p.boards[0].components[0].footprint.items {
                if let Kind::Pad(p) = &mut it.kind {
                    older(p, true);
                }
            }
        } else {
            (0..4).for_each(|i| edit(&mut p, i, |p| older(p, false)));
        }
        let (bytes, warnings) = render(&p);
        assert!(bytes == original, "an older import changed the file");
        let name = if part { "J1.1, J1.2, J1.3." } else { "free pad 1, free pad 2, free pad 3." };
        assert!(warnings.len() == 1 && warnings[0].contains("3 pads keep") && warnings[0].contains(name), "{warnings:?}");
        if part {
            // Turned over since: each side takes its own radius along.
            p.boards[0].components[0].placement.mirror = false;
            let now = PcbDoc::from_bytes(&render(&p).0).unwrap();
            assert_eq!([0, 1, 2, 3].map(|i| (slot(&now, i, 0).1, slot(&now, i, 31).1)), SIDES.map(|(t, b)| (b, t)));
        }
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// New files, from footprints on both sides of the board: read back, every copper, mask and paste layer
/// is drawn as before.
#[test]
fn new_files_have_each_sides_corner_radius_on_copper_and_mask() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-new-{}", std::process::id()));
    let plots = |q: &Project| {
        let files = coppercraft_gerber::render(&q.boards[0], &coppercraft_gerber::Options::default());
        files.into_iter().filter(|(n, _)| ["Copper", "Mask", "_Cu", "GTL", "GBL", "GTS", "GBS"].iter().any(|k| n.contains(k))).map(|(n, t)| (n, t.lines().filter(|l| l.starts_with(['X', 'D', '%']) && !l.starts_with("%TF")).map(str::to_owned).collect::<Vec<_>>())).collect::<Vec<_>>()
    };
    for (k, part) in [false, true].into_iter().enumerate() {
        let (_, p, _) = over(&dir, &rounded(part));
        let files = coppercraft_altium_import::writeback::render_new(&p).unwrap().0;
        let bytes = &files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
        let now = PcbDoc::from_bytes(bytes).unwrap();
        assert_eq!([0, 1, 2, 3].map(|i| (slot(&now, i, 0).1, slot(&now, i, 31).1, now.pads()[i].stack_mode())), SIDES.map(|(t, b)| (t, b, u8::from(t != b))));
        let back = over(&dir.join(k.to_string()), &now).1;
        assert_eq!(sides(&back.boards[0]), sides(&p.boards[0]));
        let (was, is) = (plots(&p), plots(&back));
        assert!(was.len() >= 4 && was == is, "{} layers", was.len());
        // The mask opening grows from the copper, so its two sides differ as the copper does.
        assert!(was.iter().all(|a| was.iter().filter(|b| a.1 == b.1).count() == 1), "two layers are the same");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The inner layers have a radius of their own too: read, written in a new file, and changed over one.
#[test]
fn inner_layers_have_their_own_corner_radius() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-inner-{}", std::process::id()));
    let (_, mut p, _) = over(&dir, &rounded(false));
    // Round with 25 % inside; 50 % with 10 % inside; 60 % over 10 % with 35 % inside.
    let stacks = [(0, 25, 0), (50, 10, 50), (60, 35, 10)];
    for (i, (top, inner, bottom)) in stacks.into_iter().enumerate() {
        edit(&mut p, i, |p| (p.shape, p.mid, p.bottom) = (curve(top), Some((curve(inner), p.size)), (top != bottom).then_some((curve(bottom), p.size))));
    }
    let slots = |d: &PcbDoc, i: usize| [0, 1, 15, 30, 31].map(|k| slot(d, i, k).1);
    let files = coppercraft_altium_import::writeback::render_new(&p).unwrap().0;
    let new = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    assert_eq!([0, 1, 2].map(|i| slots(&new, i)), stacks.map(|(t, m, b)| [t, m, m, m, b]));
    let (original, mut q, render) = over(&dir.join("back"), &new);
    assert_eq!(pads(&q.boards[0]), pads(&p.boards[0]));
    assert!(render(&q).0 == original, "an untouched board changed");

    edit(&mut q, 0, |p| p.mid.as_mut().unwrap().0 = PadShape::RoundRect(45));
    edit(&mut q, 1, |p| p.shape = PadShape::RoundRect(20));
    let now = PcbDoc::from_bytes(&render(&q).0).unwrap();
    assert_eq!([0, 1, 2].map(|i| slots(&now, i)), [[0, 45, 45, 45, 0], [20, 10, 10, 10, 20], [60, 35, 35, 35, 10]]);
    std::fs::remove_dir_all(&dir).ok();
}

/// Before inner sizes were read (import revision 5, or 6 with a size for each layer) a part on the bottom had none at all: the file's
/// inner copper stays when the bottom's corner radius does.
#[test]
fn an_import_from_before_inner_sizes_leaves_a_bottom_parts_inner_copper_in_the_file() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-corner-older-{}", std::process::id()));
    for (mode, rev) in [(1, 1), (1, 4), (2, 1), (2, 4), (2, 5)] {
        let mut d = rounded(true);
        for p in d.pads_mut() {
            build::set_pad_mode(p, mode);
            p.set_inner_layers((866_140, 708_660), 9, 40);
        }
        let (original, mut p, render) = over(&dir, &d);
        p.boards[0].imported = rev;
        for it in &mut p.boards[0].components[0].footprint.items {
            // These pads look the same on both sides without the per-layer block: the board's top.
            if let Kind::Pad(p) = &mut it.kind {
                (p.shape, p.size) = p.bottom.unwrap_or((p.shape, p.size));
                (p.bottom, p.mid, p.mid_layers) = (None, None, None);
            }
        }
        let (bytes, warnings) = render(&p);
        assert!(bytes == original, "mode {mode}, import revision {rev}: an older import changed the file");
        assert!(warnings.iter().any(|w| w.contains("3 pads keep")), "{warnings:?}");
        // One without a revision is refused, whatever its pads.
        p.boards[0].imported = 0;
        assert!(coppercraft_altium_import::writeback::render(&p, &dir.join("Board.PcbDoc")).is_err());
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A synthetic pad whose three inner layers each have a different size: it is read, drawn on
/// every inner layer, checked, poured around, plotted and written back that way.
#[test]
fn a_pad_with_a_different_size_on_each_of_three_inner_layers() {
    let dir = std::env::temp_dir().join(format!("coppercraft-pad-three-inner-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Board.PcbDoc");
    let nm = |u: i32| i64::from(u) * 254 / 100;
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[
        ("LAYER1NEXT", "2"), ("LAYER2NEXT", "3"), ("LAYER3NEXT", "4"), ("LAYER4NEXT", "32"), ("LAYER32NEXT", "0"),
    ]));
    for name in ["A", "B"] {
        doc.nets_mut().push(PropRecord::from_pairs(&[("NAME", name)]));
    }
    let mut p = build::pad("1");
    p.set_layer_id(74);
    p.set_x(1_000_000);
    p.set_y(1_000_000);
    p.set_shapes(1, 1, 1);
    p.set_top_size_x(800_000);
    p.set_top_size_y(800_000);
    p.set_mid_size_x(600_000);
    p.set_mid_size_y(600_000);
    p.set_bottom_size_x(800_000);
    p.set_bottom_size_y(800_000);
    p.set_hole(100_000);
    p.set_plated(true);
    p.set_net(Some(0));
    for (m, size) in [(1u8, 600_000), (2, 400_000), (3, 200_000)] {
        assert!(p.set_inner_layer(m, (size, size), 1, 0));
    }
    build::set_pad_mode(&mut p, 2);
    doc.pads_mut().push(p);
    doc.to_compound().write(&src).unwrap();
    let original = std::fs::read(&src).unwrap();

    let imported = coppercraft_altium_import::import(&src).unwrap();
    assert!(imported.warnings.iter().all(|w| !w.contains("inner layers")), "{:?}", imported.warnings);
    let project = imported.project;
    let board = (*project.boards[0]).clone();
    let pad = board.items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { Some(p.clone()) } else { None }).unwrap();
    let round = |units: i32| (PadShape::Round, pt(nm(units), nm(units)));
    let want = [round(600_000), round(400_000), round(200_000)];
    assert_eq!(pad.mid_layers.as_deref(), Some(&want[..]));

    let at = pt(nm(1_000_000), nm(1_000_000));
    let copper = coppercraft_shapes::Copper::of(&board);
    let sizes: Vec<(usize, i64)> = copper.pad(&pad, coppercraft_shapes::Place::FREE).map(|o| (o.at, o.size.x)).collect();
    assert_eq!(sizes, [(0, nm(800_000)), (1, nm(600_000)), (2, nm(400_000)), (3, nm(200_000)), (4, nm(800_000))]);

    // Each inner copper Gerber has the pad at that layer's size, not one size on every layer.
    let files = coppercraft_gerber::render(&board, &coppercraft_gerber::Options::default());
    let dark = |layer: &str, offset: i64| {
        let suffix = format!("{layer}_cu.gbr");
        let (name, text) = files.iter().find(|(n, _)| n.to_lowercase().ends_with(&suffix)).unwrap_or_else(|| panic!("no {suffix} in {:?}", files.iter().map(|f| &f.0).collect::<Vec<_>>()));
        coppercraft_gerber::read::read_text(name, text).dark_at(at + pt(offset, 0))
    };
    assert!(dark("in1", 600_000));
    assert!(dark("in2", 400_000) && !dark("in2", 600_000));
    assert!(dark("in3", 200_000) && !dark("in3", 400_000));

    // DRC sees the pad's own size on each inner layer: a track of another net shorted it on the
    // first, where the pad reaches 0.762 mm, and not on the third, where it reaches only 0.254 mm.
    let mut drc = board.clone();
    drc.rules.clear();
    drc.nets = vec![coppercraft_model::pcb::Net { name: "A".into() }, coppercraft_model::pcb::Net { name: "B".into() }];
    for it in &mut drc.items {
        it.net = Some(coppercraft_model::pcb::NetId(0));
        if let Kind::Pad(p) = &mut it.kind {
            p.net = Some(coppercraft_model::pcb::NetId(0));
        }
    }
    let clashes = |layer: coppercraft_model::pcb::Layer| {
        let mut b = drc.clone();
        let kind = Kind::Track { layer, a: pt(at.x + 600_000, at.y - 1_000_000), b: pt(at.x + 600_000, at.y + 1_000_000), width: 100_000 };
        b.items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(900), origin: None, net: Some(coppercraft_model::pcb::NetId(1)), kind }.into());
        coppercraft_drc::check(&b).into_iter().filter(|v| matches!(v.kind, coppercraft_drc::Kind::Short | coppercraft_drc::Kind::Clearance)).count()
    };
    assert!(clashes(coppercraft_model::pcb::Layer::Copper(1)) > 0);
    assert!(clashes(coppercraft_model::pcb::Layer::Copper(2)) > 0);
    assert_eq!(clashes(coppercraft_model::pcb::Layer::Copper(3)), 0);

    // A pour on the third inner layer reaches the pad's actual edge there.
    let mm = coppercraft_model::geom::mm;
    let mut poured = drc.clone();
    let r = [pt(mm(0.0), mm(0.0)), pt(mm(6.0), mm(0.0)), pt(mm(6.0), mm(6.0)), pt(mm(0.0), mm(6.0))];
    poured.outline = (0..4).map(|i| coppercraft_model::pcb::Edge::Line { a: r[i], b: r[(i + 1) % 4] }).collect();
    let pour = coppercraft_model::pcb::Pour {
        name: "P".into(), layer: coppercraft_model::pcb::Layer::Copper(3), outline: r.to_vec(), net: Some(coppercraft_model::pcb::NetId(1)), order: 0,
        remove_islands: false, settings: Default::default(), fill: Default::default(), poured: 0,
    };
    poured.items.push(coppercraft_model::pcb::Item { id: coppercraft_model::Id(901), origin: None, net: Some(coppercraft_model::pcb::NetId(1)), kind: Kind::Pour(pour) }.into());
    coppercraft_pour::repour_all(&mut poured).unwrap();
    let fill = poured.items.iter().find_map(|i| if let Kind::Pour(p) = &i.kind { Some(&p.fill) } else { None }).unwrap();
    assert!(fill.iter().any(|g| g.contains(pt(at.x + 600_000, at.y))), "the pour reaches the smaller pad's edge");

    // Writing over the original and to new Altium files keeps each inner layer its own size.
    let render = |q: &Project| coppercraft_altium_import::writeback::render(q, &src).unwrap().0.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    assert!(render(&project) == original, "an untouched board changed");
    let mut q = project.clone();
    let mut it = (*q.boards[0].items[0]).clone();
    let Kind::Pad(pad) = &mut it.kind else { panic!("not a pad") };
    pad.mid_layers.as_mut().unwrap()[2] = round(500_000);
    q.boards[0].items[0] = it.into();
    let out = dir.join("out.PcbDoc");
    std::fs::write(&out, render(&q)).unwrap();
    let now = PcbDoc::read(&out).unwrap();
    assert_eq!(now.pads()[0].stack_mode(), 2);
    assert_eq!([1, 2, 3].map(|m| now.pads()[0].inner_layer(m).unwrap().0), [600_000, 400_000, 500_000]);
    let back = coppercraft_altium_import::import(&out).unwrap().project;
    let got = back.boards[0].items.iter().find_map(|i| if let Kind::Pad(p) = &i.kind { p.mid_layers.clone() } else { None }).unwrap();
    assert_eq!(got, [round(600_000), round(400_000), round(500_000)]);

    let files = coppercraft_altium_import::writeback::render_new(&project).unwrap().0;
    let bytes = files.into_iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1;
    let doc = PcbDoc::from_bytes(&bytes).unwrap();
    assert_eq!(doc.pads()[0].stack_mode(), 2);
    assert_eq!([1, 2, 3].map(|m| doc.pads()[0].inner_layer(m).unwrap().0), [600_000, 400_000, 200_000]);
    std::fs::remove_dir_all(&dir).ok();
}
