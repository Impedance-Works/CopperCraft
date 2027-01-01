//! The other files an Altium project lists, as Output Jobs, annotation files and libraries. Nothing
//! here reads or edits them, so the project's link does not have them and a change in them stops no
//! export; an export only brings them along. Which there were at the import, each with its hash, is
//! in a list beside the copies, and their copies are named by it as those of the design are.

use super::{DIR, is_hash, limit, linked, listed_by, read};
use coppercraft_altium::MAX_UNPACKED;
use coppercraft_model::AltiumLink;
use coppercraft_model::altium_link::{EXPORTS, fingerprint, outside, plain_path};
use coppercraft_model::file::write_atomic;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Each file by its path from the project file's folder, with its hash; no hash for one that is
/// listed but was not there.
pub type Others = BTreeMap<String, String>;

/// The list beside the project file in an unpacked copy.
const LIST: &str = "listed.json";

/// The list in the project folder `dir`.
fn list_in(link: &AltiumLink, dir: &Path) -> PathBuf {
    dir.join(DIR).join(format!("listed-{}.json", link.folder(Path::new("")).display()))
}

/// Whether the unpacked copy can have a file `name` beside the design. A list may come from anyone:
/// none of its names leads out of the folder or to a file that is something else there.
fn fits(link: &AltiumLink, name: &str) -> bool {
    let plain = plain_path(name);
    // Windows leaves out dots and spaces at the end of a name.
    let step = |s: &str| !s.is_empty() && !s.ends_with(['.', ' ']);
    !outside(name) && !name.contains(['\\', ':']) && name.split('/').all(step) && ![LIST, EXPORTS, ".used"].contains(&plain.as_str()) && !link.files.keys().any(|f| plain_path(link.place(f)) == plain)
}

fn read_list(link: &AltiumLink, file: &Path) -> Option<Others> {
    let mut all: Others = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    all.retain(|name, hash| fits(link, name) && (hash.is_empty() || is_hash(hash)));
    Some(all)
}

/// Write `list` to `file`, unless that has it already.
fn write_list(list: &Others, file: &Path) {
    if let Ok(text) = serde_json::to_vec_pretty(list)
        && std::fs::read(file).ok().as_ref() != Some(&text)
    {
        // Without it an export names the files it has not.
        let _ = write_atomic(file, &text);
    }
}

/// The other files that the project file `main` lists in its folder, as they are now. One that a
/// link in the folder leads out of it to is not among them: it is not the project's to give away.
pub fn now(link: &AltiumLink, main: &Path) -> Others {
    let dir = main.with_file_name("");
    let Ok(real) = (if dir.as_os_str().is_empty() { Path::new(".") } else { &dir }).canonicalize() else { return Others::new() };
    listed_by(main).iter().filter(|d| !outside(d)).filter_map(|d| {
        let file = crate::document(&dir, d);
        let name = file.strip_prefix(&dir).unwrap_or(&file).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        if !fits(link, &name) {
            return None;
        }
        if !file.is_file() {
            return Some((name, String::new()));
        }
        let ours = file.canonicalize().is_ok_and(|f| f.starts_with(&real)) && file.metadata().is_ok_and(|m| m.len() <= MAX_UNPACKED as u64);
        Some((name, fingerprint(&std::fs::read(&file).ok().filter(|_| ours)?)))
    }).collect()
}

/// The file `name` beside `main`, when it holds what `hash` says.
pub(super) fn at(main: &Path, name: &str, hash: &str) -> Option<Vec<u8>> {
    std::fs::read(main.with_file_name("").join(name)).ok().filter(|b| fingerprint(b) == hash)
}

/// Make the files of `list` beside `main`, an unpacked copy, what the list says, with the bytes
/// from `find`. What was there under those names and is something else goes: it is not to be given
/// out as the project's.
fn put(main: &Path, list: &Others, find: impl Fn(&str, &str) -> Option<Vec<u8>>) {
    for (name, hash) in list {
        let to = main.with_file_name("").join(name);
        if at(main, name, hash).is_some() {
            continue;
        }
        let _ = std::fs::remove_file(&to);
        if let Some(bytes) = Some(hash).filter(|h| !h.is_empty()).and_then(|h| find(name, h)) {
            let _ = to.parent().map(std::fs::create_dir_all);
            let _ = write_atomic(&to, &bytes);
        }
    }
    if !list.is_empty() {
        write_list(list, &main.with_file_name(LIST));
    }
}

/// The place of the unpacked copy in `store`, when there is one.
fn unpacked(link: &AltiumLink, store: &Path) -> Option<PathBuf> {
    link.copy_place(store).filter(|main| link.away.is_empty() && main.is_file())
}

/// After an import: add the other files, as they are now, to the unpacked copy in `store`.
pub fn take(link: &AltiumLink, store: &Path) {
    if let Some(main) = unpacked(link, store) {
        put(&main, &now(link, &link.path), |name, hash| at(&link.path, name, hash));
    }
}

/// After a project in `dir` was opened: the list there may be of a later import than the one in
/// `store`, made by someone else.
pub fn follow(link: &AltiumLink, dir: &Path, store: &Path) {
    if let (Some(main), Some(list)) = (unpacked(link, store), read_list(link, &list_in(link, dir)))
        && read_list(link, &main.with_file_name(LIST)).as_ref() != Some(&list)
    {
        fill(&main, dir, &list);
    }
}

fn fill(main: &Path, dir: &Path, list: &Others) {
    let left = limit();
    put(main, list, |name, hash| read(dir, name, hash, &left).ok());
}

/// Before an export from the unpacked copy at `main`: see that its other files are there and good,
/// from the copies in the project folder `dir`.
pub fn ready(link: &AltiumLink, main: &Path, dir: &Path) {
    if let Some(list) = read_list(link, &main.with_file_name(LIST)).or_else(|| read_list(link, &list_in(link, dir))) {
        fill(main, dir, &list);
    }
}

/// The other files the project lists, with their bytes, from the copies in the project folder `dir`
/// or the unpacked copy in `store`, for an export that has no originals to read them from, and the
/// names of those without a good copy.
pub fn copied(link: &AltiumLink, dir: Option<&Path>, store: Option<&Path>) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let main = store.and_then(|s| unpacked(link, s));
    let list = dir.and_then(|d| read_list(link, &list_in(link, d))).or_else(|| main.as_deref().and_then(|m| read_list(link, &m.with_file_name(LIST)))).unwrap_or_default();
    let left = limit();
    let (mut out, mut without) = (vec![], vec![]);
    for (name, hash) in list.into_iter().filter(|(_, hash)| !hash.is_empty()) {
        match dir.and_then(|d| read(d, &name, &hash, &left).ok()).or_else(|| at(main.as_deref()?, &name, &hash)) {
            Some(bytes) => out.push((name, bytes)),
            None => without.push(name),
        }
    }
    (out, without)
}

/// The files a save into `dir` keeps copies of: those of the last import, or for a project saved
/// before these were kept, what is there now while the project file is the one imported.
pub(super) fn wanted(link: &AltiumLink, dir: &Path, before: Option<&Path>, store: Option<&Path>) -> Others {
    let stored = || read_list(link, &unpacked(link, store?)?.with_file_name(LIST));
    let same = || link.there() && link.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| link.read(&link.path, n).is_some());
    let kept = stored().or_else(|| read_list(link, &list_in(link, dir))).or_else(|| read_list(link, &list_in(link, before?)));
    kept.unwrap_or_else(|| if same() { now(link, &link.path) } else { Others::new() })
}

/// Put the list in the project folder `dir`, once the copies are there.
pub(super) fn share(link: &AltiumLink, dir: &Path, list: &Others) {
    if !list.is_empty() && !linked(&dir.join(DIR)) {
        write_list(list, &list_in(link, dir));
    }
}

/// The documents that the project file `main`, in an unpacked copy, lists in its folder and that
/// are not with it, but for those that were not there at the import either.
pub fn left_out(main: &Path) -> Vec<String> {
    let dir = main.with_file_name("");
    let list: Others = std::fs::read(main.with_file_name(LIST)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
    let never = |d: &str| list.iter().any(|(name, hash)| hash.is_empty() && plain_path(name) == plain_path(d));
    listed_by(main).into_iter().filter(|d| !outside(d) && !crate::document(&dir, d).exists() && !never(d)).collect()
}
