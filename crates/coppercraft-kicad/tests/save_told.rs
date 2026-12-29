//! What a save says it could not write, by kind.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/small.rs"]
mod small;

use case::Case;
use common::temp_dir;
use coppercraft_kicad::save::{Group, grouped, save_into};
use coppercraft_model::pcb::Kind;
use small::uid;

const TOP: u32 = 100;

/// Save, and give what is not written.
fn told(c: &Case) -> Vec<Group> {
    let to = temp_dir("told");
    let s = save_into(&c.p, &c.from, &c.read, &to.join("out")).unwrap();
    std::fs::remove_dir_all(to).unwrap();
    std::fs::remove_dir_all(&c.dir).unwrap();
    grouped(&s.unwritten)
}

/// A pad whose copper is drawn is a pad and two regions here, and one object in KiCad.
#[test]
fn the_pieces_of_one_pad_count_once() {
    let custom = "(pad \"1\" smd custom\n\t\t\t(at -0.9125 0)\n\t\t\t(size 1 0.8)\n\t\t\t(layers \"F.Cu\" \"F.Mask\")\n\t\t\t(options (clearance outline) (anchor rect))\n\t\t\t(primitives (gr_poly (pts (xy -0.6 -0.6) (xy 0.6 -0.6) (xy 0 0.9)) (width 0) (fill yes)) (gr_poly (pts (xy 0.6 0.9) (xy 0.9 0.9) (xy 0.9 1.2)) (width 0) (fill yes)))";
    let mut c = Case::with("(pad \"1\" smd roundrect\n\t\t\t(at -0.9125 0 0)\n\t\t\t(size 1 1.45)\n\t\t\t(layers \"F.Cu\" \"F.Mask\" \"F.Paste\")\n\t\t\t(roundrect_rratio 0.25)", custom);
    let items = &mut c.part(TOP).footprint.items;
    let of = |i: &coppercraft_model::pcb::Item| i.origin.as_ref().is_some_and(|o| o.stream == uid(TOP + 7));
    let regions = |items: &[coppercraft_model::pcb::Item]| items.iter().filter(|i| of(i) && matches!(i.kind, Kind::Region { .. })).count();
    assert!(regions(items) > 1);
    items.retain(|i| !(of(i) && matches!(i.kind, Kind::Region { .. })));
    let [g] = &told(&c)[..] else { panic!("one kind") };
    assert_eq!((g.kind, g.count, &*g.files), ("A piece of an object was deleted here, and KiCad still has the whole object", 1, &["small.kicad_pcb".to_string()][..]));
    assert!(g.examples[0].starts_with("R1: region at"), "{:?}", g.examples);
}
