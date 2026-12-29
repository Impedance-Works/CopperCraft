//! Altium's records of length tuning patterns whose copper or settings were changed here. Changed
//! patterns are not written as records yet, so theirs go and their tracks are plain ones there: a
//! record left behind would draw its old copper again when somebody touches the pattern in Altium.

use super::*;
use crate::tuning::{STREAM, lanes_of, union_of};
use coppercraft_model::Id;
use coppercraft_model::tuning::{Straight, Tuning, TuningSettings};

type Items<'a> = BTreeMap<(String, u32), (&'a Item, Option<Placement>)>;
type Look<'a> = (&'a TuningSettings, Vec<(&'a [Straight], Vec<Option<(&'a str, u32)>>)>);

/// What a pattern is, whatever ids its tracks have.
fn look<'a>(t: &'a Tuning, origins: &BTreeMap<Id, (&'a str, u32)>) -> Look<'a> {
    (&t.settings, t.lanes.iter().map(|l| (&l.base[..], l.members.iter().map(|m| origins.get(m).copied()).collect())).collect())
}

fn looks(b: &Board) -> Vec<(&Tuning, Look<'_>)> {
    let origins = b.items.iter().filter_map(|i| Some((i.id, i.origin.as_ref().map(|o| (o.stream.as_str(), o.index))?))).collect();
    b.tunings.iter().map(|t| (t, look(t, &origins))).collect()
}

/// Take the changed patterns off `doc`, while its tracks and arcs are where the import found them.
/// `cur` and `old` are the board's and the original's items by record.
pub(super) fn drop_changed(board: &Board, reference: &Board, doc: &mut PcbDoc, (cur, old): (&Items, &Items), file: &str, report: &mut Report) {
    let unions: BTreeSet<u32> = doc.smart_unions().iter().filter(|r| lanes_of(r) > 0).filter_map(union_of).collect();
    if unions.is_empty() {
        return;
    }
    let mut stale = BTreeSet::new();
    let tracks = doc.tracks().iter().enumerate().map(|(i, t)| ("Tracks6", i, t.union_index()));
    let arcs = doc.arcs().iter().enumerate().map(|(i, t)| ("Arcs6", i, t.union_index()));
    for (stream, i, union) in tracks.chain(arcs).filter(|t| unions.contains(&t.2)) {
        let key = (stream.to_string(), i as u32);
        let same = match (cur.get(&key), old.get(&key)) {
            (Some((a, pa)), Some((b, pb))) => as_written(&a.kind) == as_written(&b.kind) && a.net == b.net && pa == pb,
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            stale.insert(union);
        }
    }
    // The same copper with other settings, or made plain tracks. An older import read no patterns.
    if board.imported >= crate::TUNING_REV {
        let ours = looks(board);
        let gone = looks(reference).into_iter().filter(|(_, l)| !ours.iter().any(|(_, o)| o == l));
        stale.extend(gone.filter_map(|(t, _)| union_of(doc.smart_unions().get(t.origin.as_ref()?.index as usize)?)));
    }
    if stale.is_empty() {
        return;
    }
    let is_stale = |r: &PropRecord| lanes_of(r) > 0 && union_of(r).is_some_and(|u| stale.contains(&u));
    let nets: BTreeSet<String> = doc.smart_unions().iter().filter(|r| is_stale(r)).filter_map(|r| r.get("NETNAME").or_else(|| r.get("TUNEDOBJECT"))).collect();
    let before = doc.smart_unions().len();
    doc.smart_unions_mut().retain(|r| !is_stale(r));
    *report.deleted.entry(STREAM.into()).or_default() += before - doc.smart_unions().len();
    if !doc.union_names().is_empty() && let Some(names) = doc.union_names_mut() {
        names.retain(|n| !stale.contains(&n.0));
    }
    doc.tracks_mut().iter_mut().filter(|t| t.union().is_some_and(|u| stale.contains(&u))).for_each(|t| _ = t.set_union_index(0));
    doc.arcs_mut().iter_mut().filter(|t| t.union().is_some_and(|u| stale.contains(&u))).for_each(|t| _ = t.set_union_index(0));
    let names: Vec<&str> = nets.iter().map(String::as_str).take(8).collect();
    let more = if nets.len() > 8 { format!(" and {} more", nets.len() - 8) } else { String::new() };
    report.warnings.push(format!("{file}: the length tuning patterns changed here are plain tracks in the Altium file, on {}{more}: the copper is the same as here, but Altium cannot change its bumps as a pattern", names.join(", ")));
}
