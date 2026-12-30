//! Which sheet and which thing of the KiCad files each one of the design is, and what shows that the files
//! are not those the design was imported from.

use super::compare::describe;
use super::{same_look, stem, stream};
use crate::project::Imported;
use crate::save::board::{Key, key};
use coppercraft_model::sch::{Item, Kind, Sheet};
use coppercraft_model::{Id, Project};
use std::collections::{HashMap, HashSet};
use std::path::Path;

fn keys(s: &Sheet) -> impl Iterator<Item = Key> + '_ {
    s.items.iter().filter_map(|i| key(&i.origin))
}

/// Which sheet of `was` each one of `now` is. Ids are given in the order things are read, so one is no proof.
/// With `ours` a save from here wrote `was`, and a sheet that was new then is found by what is on it or by its name.
pub(super) fn sheet_twins(was: &Project, now: &Project, ours: bool) -> Vec<Option<usize>> {
    let mut left: Vec<usize> = (0..was.sheets.len()).collect();
    let mut out = vec![None; now.sheets.len()];
    let shares = |s: &Sheet, w: &Sheet| {
        let mine: HashSet<Key> = keys(s).collect();
        keys(w).any(|k| mine.contains(&k))
    };
    // The surest first.
    for step in 0..if ours { 5 } else { 3 } {
        let same = |s: &Sheet, w: &Sheet| match step {
            0 => s.id == w.id && s.file == w.file,
            1 => s.file == w.file,
            2 => s.id == w.id && (w.items.is_empty() || shares(s, w)),
            3 => shares(s, w),
            _ => w.file.rsplit('/').next().and_then(|f| f.strip_suffix(".kicad_sch")).is_some_and(|f| f.to_lowercase().starts_with(&stem(s).to_lowercase())),
        };
        for (s, twin) in now.sheets.iter().zip(&mut out).filter(|t| t.1.is_none()) {
            *twin = left.iter().position(|&i| same(s, &was.sheets[i])).map(|at| left.remove(at));
        }
    }
    out
}

/// The things of the sheet `was` that things of `now` are: the same pieces of the same KiCad objects.
pub(super) fn pair<'a>(was: &'a Sheet, now: &Sheet, out: &mut HashMap<Id, &'a Item>) {
    let mut left: HashMap<Key, Vec<&Item>> = HashMap::new();
    was.items.iter().filter_map(|i| Some((key(&i.origin)?, &**i))).for_each(|(k, i)| left.entry(k).or_default().push(i));
    let mut moved = false;
    for i in &now.items {
        let Some(w) = key(&i.origin).and_then(|k| left.get_mut(&k)?.pop()) else { continue };
        moved |= w.id != i.id;
        out.insert(i.id, w);
    }
    // The drawn fields of labels and sheets have no KiCad ids.
    let mut left: Vec<&Item> = was.items.iter().map(|i| &**i).filter(|i| stream(i).is_none()).collect();
    for i in now.items.iter().filter(|i| i.origin.is_some() && stream(i).is_none()) {
        if let Some(at) = left.iter().position(|w| if moved { same_look(w, i) } else { w.id == i.id }) {
            out.insert(i.id, left.remove(at));
        }
    }
}

/// Every id that the design has given, but for those in footprints, with the thing of a sheet that has it.
fn given(now: &Project) -> HashMap<Id, Option<&Item>> {
    let items = now.sheets.iter().flat_map(|s| s.items.iter()).map(|i| (i.id, Some(&**i)));
    let boards = now.boards.iter().flat_map(|b| b.items.iter().map(|i| i.id).chain(b.components.iter().map(|c| c.id)));
    now.sheets.iter().map(|s| s.id).chain(boards).map(|id| (id, None)).chain(items).collect()
}

/// Refuse when the sheets can be told to have changed since the design was imported: what is not in the
/// design would be taken out of them. `twins` and `pairs` are those of the design.
pub(super) fn unchanged(was: &Imported, now: &Project, twins: &[Option<usize>], pairs: &HashMap<Id, &Item>) -> Result<(), String> {
    let refuse = |file: &Path, i: &Item, what: &str| {
        let file = file.file_name().unwrap_or_default().to_string_lossy();
        Err(format!("nothing was written: the KiCad file {file} changed since it was imported ({} {what}); import the KiCad project again and make your changes there, or export the design as new KiCad files", describe(i)))
    };
    let there: HashSet<Key> = was.project.sheets.iter().flat_map(|s| keys(s)).collect();
    for (s, twin) in now.sheets.iter().zip(twins) {
        let Some(k) = *twin else { continue };
        if let Some(i) = s.items.iter().find(|i| !pairs.contains_key(&i.id) && key(&i.origin).is_some_and(|k| !there.contains(&k))) {
            return refuse(&was.sheets[k].path, i, "is not in it any more");
        }
    }
    let here: HashSet<Key> = now.sheets.iter().flat_map(|s| keys(s)).collect();
    let given = given(now);
    let line = |i: &Item| (matches!(i.kind, Kind::Wire { .. }), matches!(i.kind, Kind::Bus { .. }));
    // A thing that was taken out here had its id to itself. A wire that was broken in two is a new one with the old id.
    let new = |w: &Item| was.project.next_id > now.next_id || given.get(&w.id).is_some_and(|i| i.is_none_or(|i| i.origin.is_some() || line(i) != line(w) || line(i) == (false, false)));
    for (s, file) in was.project.sheets.iter().zip(&was.sheets) {
        if let Some(w) = s.items.iter().find(|w| key(&w.origin).is_some_and(|k| !here.contains(&k)) && new(w)) {
            return refuse(&file.path, w, "is new in it");
        }
    }
    Ok(())
}
