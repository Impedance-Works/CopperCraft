//! Locked tracks, arcs, vias and zones in KiCad files: read, written in export and in save.

mod common;
#[path = "common/case.rs"]
mod case;
#[path = "common/small.rs"]
mod small;

use case::Case;
use coppercraft_kicad::project::import_project;
use coppercraft_kicad::save::save_into;
use coppercraft_model::pcb::{Board, Kind};
use common::temp_dir;

fn locked_text() -> String {
    let mut text = small::board();
    for head in ["segment", "arc", "via", "zone"] {
        let needle = format!("\t({head}\n");
        assert!(text.contains(&needle), "{head}");
        text = text.replacen(&needle, &format!("\t({head}\n\t\t(locked yes)\n"), 1);
    }
    text
}

fn locked_count(b: &Board, kind: fn(&Kind) -> bool) -> usize {
    b.items.iter().filter(|i| kind(&i.kind) && b.is_locked(i.id)).count()
}

#[test]
fn locked_kicad_objects_import_export_and_save() {
    let text = locked_text();
    let c = Case::of(&text);
    let kinds: [fn(&Kind) -> bool; 4] = [fn_track, fn_arc, fn_via, fn_zone];
    for kind in kinds {
        assert_eq!(locked_count(&c.p.boards[0], kind), 1);
    }

    // Export writes the lock.
    let out = temp_dir("lock-export");
    let files = coppercraft_kicad::write_project(&c.p, &out, "lock").unwrap();
    let exported = std::fs::read_to_string(&files.boards[0]).unwrap();
    assert_eq!(exported.matches("(locked yes)").count(), 4, "{exported}");
    let back = import_project(&files.project).unwrap().project;
    assert_eq!(back.boards[0].locked.len(), 4, "{:?}", back.boards[0].locked);
    let mut again = Case::of(&text);
    for kind in [fn_track, fn_via, fn_zone] {
        let id = again.p.boards[0].items.iter().find(|i| kind(&i.kind)).unwrap().id;
        again.p.boards[0].set_locked(id, false);
    }
    let to = temp_dir("lock-save");
    let saved = save_into(&again.p, &again.from, &again.read, &to).unwrap();
    assert!(saved.changed.iter().any(|f| f.ends_with("small.kicad_pcb")), "{:?}", saved.changed);
    let saved_text = std::fs::read_to_string(to.join("small.kicad_pcb")).unwrap();
    assert_eq!(saved_text.matches("(locked yes)").count(), 1, "{saved_text}");
    let reread = import_project(&to.join("small.kicad_pro")).unwrap().project;
    assert_eq!(locked_count(&reread.boards[0], fn_arc), 1, "the arc stays locked");
    assert_eq!(locked_count(&reread.boards[0], fn_track), 0, "unlocking a track was not saved");
    assert_eq!(locked_count(&reread.boards[0], fn_via), 0, "unlocking a via was not saved");
    assert_eq!(locked_count(&reread.boards[0], fn_zone), 0, "unlocking a zone was not saved");
    std::fs::remove_dir_all(&out).ok();
    std::fs::remove_dir_all(&to).ok();
}

fn fn_track(k: &Kind) -> bool { matches!(k, Kind::Track { .. }) }
fn fn_arc(k: &Kind) -> bool { matches!(k, Kind::Arc { .. }) }
fn fn_via(k: &Kind) -> bool { matches!(k, Kind::Via(_)) }
fn fn_zone(k: &Kind) -> bool { matches!(k, Kind::Pour(_)) }

#[test]
fn a_locked_fill_and_copper_shape_keep_their_lock_in_kicad() {
    use coppercraft_model::geom::{Polygon, pt};
    use coppercraft_model::pcb::{Item, Layer, RegionKind};
    let mut c = Case::of(&small::board());
    let polygon = Polygon::new(vec![pt(40_000_000, 0), pt(42_000_000, 0), pt(42_000_000, 2_000_000)]);
    for kind in [Kind::Fill { layer: Layer::Copper(0), a: pt(30_000_000, 0), b: pt(32_000_000, 1_000_000), angle: 0.0 }, Kind::Region { layer: Layer::Copper(0), polygon, kind: RegionKind::Copper }] {
        let id = c.p.new_id();
        c.p.boards[0].items.push(Item { id, origin: None, net: None, kind }.into());
        c.p.boards[0].set_locked(id, true);
    }
    let out = temp_dir("lock-shapes");
    let files = coppercraft_kicad::write_project(&c.p, &out, "lock").unwrap();
    let back = import_project(&files.project).unwrap().project;
    let b = &back.boards[0];
    assert_eq!(locked_count(b, |k| matches!(k, Kind::Region { .. })), 2, "{:?}", b.locked);
    std::fs::remove_dir_all(&out).ok();
}
