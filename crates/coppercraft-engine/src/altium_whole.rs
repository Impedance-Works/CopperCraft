//! The documents an export wrote, whole, as an import reads them and with the ids things have here.
//! What Altium makes of those files is compared with them: what was edited here before the export
//! is then no change on either side, and what is edited here after it is one here alone.

use crate::altium_merge::{Obj, board_pairs, match_up, renumber, sheet_pairs};
use crate::altium_net::marks;
use crate::altium_twins::find;
use coppercraft_altium_import::{pack, unpack};
use coppercraft_model::file::{sha256_hex, write_atomic};
use coppercraft_model::{AltiumLink, Id, Project, pcb, sch};
use coppercraft_vcs::{pcb_object, sch_object};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

type Files = BTreeMap<String, String>;

/// The format of what [`keep`] writes. Raise it whenever that data changes, which is also when what a
/// [`Project`] is written as does: betas of one version differ in it, and must not trust each
/// other's files without reading them.
const FORMAT: u32 = 1;

/// The length of a [`stamp`].
const STAMP: usize = 64;

fn place(dir: &Path, files: &Files) -> PathBuf {
    let all: String = files.iter().map(|(f, h)| format!("{f}\n{h}\n")).collect();
    dir.join(format!("export-{}.z", &sha256_hex(all.as_bytes())[..16]))
}

/// What goes before `packed` in its file: a hash of it, of [`FORMAT`] and of the version of
/// CopperCraft that made it, so that one kept by this version is known to be whole without
/// unpacking it.
fn stamp(packed: &[u8]) -> String {
    stamp_of(FORMAT, packed)
}

fn stamp_of(format: u32, packed: &[u8]) -> String {
    sha256_hex(&[format!("{format} {}\n", env!("CARGO_PKG_VERSION")).as_bytes(), packed].concat())
}

/// The id in `p` of each object of `there`, the files an export of it just wrote.
fn ids_here(p: &Project, there: &Project) -> HashMap<u64, u64> {
    let mut ids = HashMap::new();
    find(p, &Project::default(), there, &mut ids);
    // What could not be written as it is here is found by what is beside it.
    let used: HashSet<u64> = ids.values().copied().collect();
    let mine = |i: Id, kind| Obj { id: i, key: Some(i.0).filter(|i| used.contains(i)).map(|i| i.to_string()), same: 0, kind };
    let found = ids.clone();
    let its = |i: Id, kind| Obj { id: i, key: found.get(&i.0).map(u64::to_string), same: 1, kind };
    let all = |b: &pcb::Board, one: &dyn Fn(Id, &'static str) -> Obj| {
        let items = b.items.iter().chain(&b.shelved).map(|i| one(i.id, pcb_object(&i.kind))).collect::<Vec<_>>();
        [items, b.components.iter().map(|c| one(c.id, "component")).collect()]
    };
    for (i, j) in sheet_pairs(p, there) {
        let of = |s: &sch::Sheet, one: &dyn Fn(Id, &'static str) -> Obj| s.items.iter().map(|i| one(i.id, sch_object(&i.kind))).collect::<Vec<_>>();
        match_up(&of(&p.sheets[i], &mine), &of(&there.sheets[j], &its), true, &mut ids);
    }
    for (i, j) in board_pairs(p, there) {
        for (a, b) in all(&p.boards[i], &mine).iter().zip(&all(&there.boards[j], &its)) {
            match_up(a, b, true, &mut ids);
        }
    }
    ids
}

/// Keep `there`, which an export of `p` just wrote as `files`, in `dir`. New ids go from `next`.
pub(crate) fn keep(dir: &Path, files: &Files, p: &Project, mut there: Project, mut next: u64) -> Result<(), String> {
    let mut ids = ids_here(p, &there);
    let ours: Vec<u64> = ids.values().copied().collect();
    renumber(&mut there, &mut ids, &mut next);
    // The models are in the design here, by the same ids.
    (there.models, there.altium) = Default::default();
    let text = serde_json::to_vec(&(ours, there)).map_err(|e| e.to_string())?;
    let packed = pack(&text);
    write_atomic(&place(dir, files), &[stamp(&packed).as_bytes(), &packed].concat()).map_err(|e| e.to_string())
}

/// Remove what is kept in `dir` of other exports than those of `files`.
pub(crate) fn only<'a>(dir: &Path, files: impl Iterator<Item = &'a Files>) {
    let keep: HashSet<PathBuf> = files.map(|f| place(dir, f)).collect();
    let ours = |p: &Path| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("export-") && n.ends_with(".z"));
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| ours(p) && !keep.contains(p)) {
        _ = std::fs::remove_file(f);
    }
}

/// What [`keep`] kept of the export that wrote `files`, with new ids from `next` for what is not here.
pub(crate) fn read(dir: &Path, files: &Files, next: &mut u64) -> Option<Project> {
    let file = std::fs::read(place(dir, files)).ok()?;
    // Without a stamp, as the first ones were kept: packed data starts with an `x`, and a stamp is hex.
    let packed = if file.first() == Some(&b'x') { &file[..] } else { file.get(STAMP..)? };
    let (ours, mut p): (Vec<u64>, Project) = serde_json::from_slice(&unpack(packed)?).ok()?;
    *next = ours.iter().map(|i| i.saturating_add(1)).fold(*next, u64::max);
    renumber(&mut p, &mut ours.into_iter().map(|i| (i, i)).collect(), next);
    p.altium = Some(AltiumLink { files: files.clone(), ..Default::default() });
    Some(p)
}

/// The file that [`keep`] made of the export that wrote `files`, when it is gone or damaged.
pub(crate) fn damaged(dir: &Path, files: &Files) -> Option<PathBuf> {
    let file = place(dir, files);
    let stamped = std::fs::read(&file).is_ok_and(|b| b.split_at_checked(STAMP).is_some_and(|(s, packed)| s == stamp(packed).as_bytes()));
    (!stamped && read(dir, files, &mut 1).is_none()).then_some(file)
}

/// The document of `p` with this id.
fn has(p: &Project, id: Id) -> bool {
    p.sheets.iter().any(|s| s.id == id) || p.boards.iter().any(|b| b.id == id)
}

/// The documents of `whole`, by id, that those of `theirs` may have been made from and not from the
/// ones of `base`, as nothing of what the export replaced is there. True when that is certain: most
/// of what it put there is. What is gone does not make it so, as it can be gone from both.
pub(crate) fn seen_in(base: &Project, whole: &Project, theirs: &Project) -> HashMap<Id, bool> {
    let [b, w, t] = [base, whole, theirs].map(marks);
    let none = HashMap::new();
    let sheets = sheet_pairs(whole, theirs).into_iter().map(|(i, j)| (whole.sheets[i].id, theirs.sheets[j].id));
    let boards = board_pairs(whole, theirs).into_iter().map(|(i, j)| (whole.boards[i].id, theirs.boards[j].id));
    let of = |m: &HashMap<u64, usize>, h: &u64| m.get(h).copied().unwrap_or(0);
    sheets.chain(boards).filter(|(i, _)| has(base, *i)).filter_map(|(i, j)| {
        let (b, w, t) = (b.get(&i).unwrap_or(&none), w.get(&i).unwrap_or(&none), t.get(&j).unwrap_or(&none));
        let old: Vec<bool> = b.keys().filter(|h| of(b, h) > of(w, h)).map(|h| of(t, h) > of(w, h)).collect();
        let new: Vec<bool> = w.keys().filter(|h| of(w, h) > of(b, h)).map(|h| of(t, h) > of(b, h)).collect();
        let there = new.iter().filter(|n| **n).count();
        let certain = 2 * there > new.len();
        (!old.contains(&true) && (there > 0 || !old.is_empty())).then_some((i, certain))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_export_is_checked_by_its_stamp_and_unpacked_only_when_that_is_not_right() {
        let dir = std::env::temp_dir().join(format!("coppercraft-whole-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = Files::from([("A.PcbDoc".to_string(), "1".to_string())]);
        assert!(damaged(&dir, &files).is_some(), "it is not there");
        keep(&dir, &files, &Project::default(), Project::default(), 1).unwrap();
        let good = std::fs::read(place(&dir, &files)).unwrap();
        let says = |bytes: &[u8]| {
            std::fs::write(place(&dir, &files), bytes).unwrap();
            (damaged(&dir, &files).is_some(), read(&dir, &files, &mut 1).is_none())
        };
        assert_eq!(says(&good), (false, false));
        // One changed byte of what is packed, half of it, and nothing.
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        for b in [&bad[..], &good[..good.len() / 2], &[]] {
            assert_eq!(says(b), (true, true));
        }
        // Without a stamp, or with that of another format: it is read, and is whole when it can be.
        let packed = &good[STAMP..];
        assert_eq!(says(packed), (false, false));
        assert_eq!(says(&packed[..packed.len() / 2]), (true, true));
        assert_eq!(says(&[stamp_of(FORMAT + 1, packed).as_bytes(), packed].concat()), (false, false));
        // What has the stamp is not unpacked to be checked, and with that of another format it is:
        // this cannot be.
        assert_eq!(says(&[stamp(b"no").as_bytes(), b"no"].concat()), (false, true));
        assert_eq!(says(&[stamp_of(FORMAT + 1, b"no").as_bytes(), b"no"].concat()), (true, true));
        _ = std::fs::remove_dir_all(dir);
    }
}
