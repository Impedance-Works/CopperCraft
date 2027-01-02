//! A changed choice of what a keepout keeps out, written into its record of the original file.

use super::outline::twin;
use super::Report;
use crate::keepout::{self, ALL, ARC, FILL, RESTRICTIONS, TRACK};
use coppercraft_altium::pcb::{PcbDoc, Primitive, Region};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Item};
use std::collections::HashMap;

/// The keepouts of `b` read from `file`, by their record, each with what it keeps out.
fn said(b: &Board, file: &str) -> impl Iterator<Item = ((String, u32), Option<u8>)> {
    let parts = b.components.iter().flat_map(|c| c.footprint.items.iter().map(|i| (Some(c.id), i)));
    let free = b.items.iter().chain(&b.shelved).map(|i| (None::<Id>, &**i));
    parts.chain(free).filter(|(_, i): &(_, &Item)| i.is_keepout()).filter_map(move |(part, i)| {
        let o = i.origin.as_ref().filter(|o| o.file == file)?;
        Some(((o.stream.clone(), o.index), b.kept_out(part, i.id).map(keepout::bits)))
    })
}

/// A keepout with no choice keeps out everything, but an import before [`crate::pcb::PADS_REV`]
/// may not have read the file's choice: its record then stays as it is.
pub(super) fn sync(board: &Board, reference: &Board, doc: &mut PcbDoc, file: &str, report: &mut Report) {
    let was: HashMap<_, _> = said(reference, file).collect();
    let read_all = board.imported >= crate::pcb::PADS_REV;
    for ((stream, index), bits) in said(board, file) {
        let Some(bits) = bits.or(read_all.then_some(ALL as u8)) else { continue };
        if bits == was.get(&(stream.clone(), index)).copied().flatten().unwrap_or(ALL as u8) {
            continue;
        }
        if write(doc, &stream, index as usize, bits) {
            *report.changed.entry(stream).or_default() += 1;
        }
    }
}

fn write(doc: &mut PcbDoc, stream: &str, i: usize, bits: u8) -> bool {
    let region = |r: &mut Region| {
        r.set_keepout(true);
        let mut props = r.props();
        props.set(RESTRICTIONS, &bits.to_string());
        r.set_props(&props);
    };
    match stream {
        "Tracks6" => doc.tracks_mut().get_mut(i).map(|p| keepout::set(p, true, TRACK, bits)),
        "Arcs6" => doc.arcs_mut().get_mut(i).map(|p| keepout::set(p, true, ARC, bits)),
        "Fills6" => doc.fills_mut().get_mut(i).map(|p| keepout::set(p, true, FILL, bits)),
        "Regions6" => {
            let other = twin(doc, i);
            if let Some(r) = other.and_then(|k| doc.shape_regions_mut().get_mut(k)) {
                region(r);
            }
            doc.regions_mut().get_mut(i).map(region)
        }
        "ShapeBasedRegions6" => doc.shape_regions_mut().get_mut(i).map(region),
        _ => None,
    }
    .is_some()
}
