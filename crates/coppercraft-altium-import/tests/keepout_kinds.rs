//! A keepout for only some kinds of object keeps out the same ones in a new Altium file (#1085).
//! Hand-made boards, and the corpus when there is one.

use coppercraft_altium::ole::Compound;
use coppercraft_altium::pcb::{OutlineVertex, PcbDoc, Primitive, PropRecord, Record, Track, build};
use coppercraft_altium_import::import;
use coppercraft_altium_import::writeback::render_new;
use coppercraft_model::pcb::{Item, KeepOutKinds, KeepOutOwner, KeptOut, Kind};
use coppercraft_model::Project;
use std::path::Path;

const MIL: i32 = 10_000;

fn folder(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new().prefix(name).tempdir().unwrap()
}

fn read(dir: &Path, doc: &PcbDoc) -> Project {
    let src = dir.join("Board.PcbDoc");
    doc.to_compound().write(&src).unwrap();
    import(&src).unwrap().project
}

/// `p` as a new Altium file has its first board and the board read again.
fn there_and_back(name: &str, p: &Project) -> (PcbDoc, Project) {
    let (files, _) = render_new(p).unwrap();
    let doc = PcbDoc::from_bytes(&files.iter().find(|f| f.0.ends_with(".PcbDoc")).unwrap().1).unwrap();
    let back = read(folder(name).path(), &doc);
    (doc, back)
}

/// What each keepout of the file keeps out, by the kind of record.
fn kept_out(d: &PcbDoc) -> Vec<(&'static str, i64)> {
    fn of<P: Primitive>(out: &mut Vec<(&'static str, i64)>, name: &'static str, v: &[P], at: usize) {
        out.extend(v.iter().filter(|p| p.is_keepout()).map(|p| (name, p.main().get(at).map_or(31, |b| i64::from(*b)))));
    }
    let mut out = vec![];
    of(&mut out, "track", d.tracks(), 45);
    of(&mut out, "arc", d.arcs(), 56);
    of(&mut out, "fill", d.fills(), 46);
    out.extend(d.regions().iter().filter(|r| r.is_keepout()).map(|r| ("region", r.props().get_i64("KEEPOUTRESTRICTIONS").unwrap_or(31))));
    out.sort();
    out
}

/// One of each on the top and on the keepout layer, free and in a part on the bottom.
fn keepouts() -> PcbDoc {
    let mut doc = PcbDoc::from_compound(Compound::default());
    doc.board_records_mut().push(PropRecord::from_pairs(&[("LAYER1NEXT", "32"), ("LAYER32NEXT", "0")]));
    doc.components_mut().push(PropRecord::from_pairs(&[("X", "1000mil"), ("Y", "1000mil"), ("ROTATION", "90"), ("LAYER", "BOTTOM"), ("SOURCEDESIGNATOR", "U1")]));
    let mut kinds = (0..31u8).cycle();
    for (part, layer, name) in [(None, 1, "TOP"), (None, 56, "KEEPOUT"), (Some(0), 32, "BOTTOM"), (Some(0), 56, "KEEPOUT")] {
        let mut next = || kinds.next().unwrap();
        let x = 1000 * MIL + i32::from(layer) * 5 * MIL;
        let mut t = build::track();
        t.set_x1(x);
        t.set_x2(x + 40 * MIL);
        t.set_width(10 * MIL);
        let mut raw = t.raw().to_vec();
        raw.resize(5 + 49, 0);
        raw[1..5].copy_from_slice(&49u32.to_le_bytes());
        let mut t = Track::from_raw(raw);
        t.patch(45, &[next()]);
        let mut a = build::arc();
        a.set_cx(x);
        a.set_radius(20 * MIL);
        a.set_end_angle(90.0);
        a.set_width(4 * MIL);
        let mut raw = a.raw().to_vec();
        raw.resize(5 + 60, 0);
        raw[1..5].copy_from_slice(&60u32.to_le_bytes());
        let mut a = coppercraft_altium::pcb::Arc::from_raw(raw);
        a.patch(56, &[next()]);
        let mut f = build::fill();
        f.set_x1(x);
        f.set_x2(x + 60 * MIL);
        f.set_y2(20 * MIL);
        let mut raw = f.raw().to_vec();
        raw.resize(5 + 50, 0);
        raw[1..5].copy_from_slice(&50u32.to_le_bytes());
        let mut f = coppercraft_altium::pcb::Fill::from_raw(raw);
        f.patch(46, &[next()]);
        let ring: Vec<OutlineVertex> = [(0, 0), (40, 0), (40, 30)].iter().map(|(dx, dy)| OutlineVertex { x: x + dx * MIL, y: dy * MIL, arc: None }).collect();
        let mut r = build::region(layer, &PropRecord::from_pairs(&[("V7_LAYER", name), ("KIND", "0"), ("KEEPOUTRESTRICTIONS", &next().to_string())]), &ring, false);
        macro_rules! add {
            ($($p:ident $to:ident),*) => { $($p.set_layer_id(layer); $p.set_component(part); $p.set_keepout(true); doc.$to().push($p);)* };
        }
        add!(t tracks_mut, a arcs_mut, f fills_mut, r regions_mut);
    }
    doc
}

#[test]
fn a_keepout_keeps_out_the_same_kinds_of_object() {
    let doc = keepouts();
    let was = kept_out(&doc);
    assert_eq!((was.len(), was.iter().map(|k| k.1).collect::<std::collections::BTreeSet<_>>().len()), (16, 16), "each its own kinds");
    let p = read(folder("keepouts").path(), &doc);
    let (now, back) = there_and_back("keepouts-back", &p);
    assert_eq!(kept_out(&now), was);
    assert_eq!(kept_out(&there_and_back("keepouts-twice", &back).0), was);
}

/// On real boards: what the keepouts keep out is the same after a new file as before it.
#[test]
fn corpus_keepouts_come_back() {
    let files = coppercraft_altium::corpus_files(&["PcbDoc"]);
    if files.is_empty() {
        coppercraft_skips::skip("corpus_keepouts_come_back", "COPPERCRAFT_CORPUS");
        return;
    }
    for (n, src) in files.into_iter().enumerate() {
        let p = import(&src).unwrap().project;
        // A record on the keepout layer is one with or without the flag, and is written with it.
        let kinds = |d: &PcbDoc| kept_out(d).into_iter().filter(|k| k.1 != 31).collect::<Vec<_>>();
        let (was, now) = (kinds(&PcbDoc::read(&src).unwrap()), kinds(&there_and_back(&format!("corpus{n}"), &p).0));
        println!("  board {n}: keepouts for some kinds of object {} and {}", was.len(), now.len());
        assert!(was == now, "the keepouts of board {n} differ");
    }
}

/// A footprint keeps its library's item ids, so a part's keepout can have the id of a free one.
#[test]
fn a_part_and_a_board_keepout_with_one_id_keep_their_own_kinds() {
    let mut p = read(folder("shared-id").path(), &keepouts());
    let b = &mut p.boards[0];
    // Keepouts drawn as regions in the file; tracks, arcs and fills import as areas too.
    let region = |i: &Item| matches!(i.kind, Kind::Region { .. }) && i.origin.as_ref().is_some_and(|o| o.stream == "Regions6");
    let free = b.items.iter().find(|i| region(i)).unwrap().id;
    let part = &mut b.components[0].footprint.items;
    part.iter_mut().find(|i| region(i)).unwrap().id = free;
    b.keepout_kinds = vec![KeepOutKinds { id: free, kinds: vec![KeptOut::Via], owner: KeepOutOwner::Board }];
    let regions = |d: &PcbDoc| kept_out(d).into_iter().filter(|k| k.0 == "region").map(|k| k.1).collect::<Vec<_>>();
    // The free one keeps out vias only; the part's, and the other two, everything.
    assert_eq!(regions(&there_and_back("shared-id-back", &p).0), [1, 31, 31, 31]);
}
