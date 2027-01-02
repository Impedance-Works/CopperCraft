//! Writing back the locks of tracks, arcs, vias, fills and pours.

use super::pour_records::as_written;
use super::Report;
use coppercraft_altium::pcb::{PcbDoc, Primitive};
use coppercraft_model::geom::Placement;
use coppercraft_model::pcb::{Board, Item};
use std::collections::BTreeMap;

/// The objects of a board by the record each came from, with the placement of its component.
type ByOrigin<'a> = BTreeMap<(String, u32), (&'a Item, Option<Placement>)>;

/// Write the locks that were made or taken off here. A board imported before locks were read
/// lacks the file's, so only a lock made here is written for it.
pub(super) fn write_locks(board: &Board, reference: &Board, (cur, old): (&ByOrigin, &ByOrigin), doc: &mut PcbDoc, report: &mut Report) {
    let (locked, was_locked) = (board.locked_ids(), reference.locked_ids());
    for (key, &(it, pl)) in cur {
        let Some(&(was, wpl)) = old.get(key) else { continue };
        let (lock, i) = (locked.contains(&it.id), key.1 as usize);
        if lock == was_locked.contains(&was.id) || !(lock || board.imported >= crate::pcb::LOCK_REV) {
            continue;
        }
        match key.0.as_str() {
            "Tracks6" => doc.tracks_mut()[i].set_locked(lock),
            "Arcs6" => doc.arcs_mut()[i].set_locked(lock),
            "Vias6" => doc.vias_mut()[i].set_locked(lock),
            "Fills6" => doc.fills_mut()[i].set_locked(lock),
            "Polygons6" => doc.polygons_mut()[i].set("LOCKED", if lock { "TRUE" } else { "FALSE" }),
            _ => continue,
        }
        // One edited besides is counted where the edit is written.
        if as_written(&it.kind) == as_written(&was.kind) && it.net == was.net && pl == wpl {
            *report.changed.entry(key.0.clone()).or_default() += 1;
        }
    }
}
