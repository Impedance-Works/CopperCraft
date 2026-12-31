//! Compressed copies of the Altium files a design was imported from, in the folder
//! `altium-originals` beside its `.ccprj`: export.altium patches those files, and whoever gets the
//! project may not have them.
//!
//! A stopgap: once an export needs no originals, this file and `altium_kept.rs` of the engine go.
//! Each copy is named by the hash the project's link has for its file, so the `.ccprj` lists them
//! as it always did, and a project without them opens the same. Copies are only ever added: one
//! that no project lists any more stays until someone deletes it by hand.

use coppercraft_altium::read_unpacked;
pub use coppercraft_altium::MAX_UNPACKED;
use coppercraft_model::AltiumLink;
use coppercraft_model::altium_link::{fingerprint, plain_path};
use coppercraft_model::file::write_atomic;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Error, Read, Result, Write};
use std::path::{Path, PathBuf};

pub mod others;

/// The folder of the copies, in the project's.
pub const DIR: &str = "altium-originals";

/// Whether `name` is one a copy can have. A `.ccprj` may come from anyone, and its hashes become
/// file names here.
fn is_hash(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn place(dir: &Path, hash: &str) -> Result<PathBuf> {
    if !is_hash(hash) {
        return Err(Error::other("the project has no proper hash for it"));
    }
    let file = dir.join(DIR).join(format!("{hash}.gz"));
    if linked(&dir.join(DIR)) || linked(&file) {
        return Err(Error::other(format!("{DIR} or a copy in it is a link, which is not followed: put the folder or file itself there")));
    }
    Ok(file)
}

/// Whether `path` is a link. The copies and records of a project, which may come from anyone, are
/// never read or written through one.
pub fn linked(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_symlink())
}

/// Whether the project folder `dir` has any copy, of whatever file.
fn has_any(dir: &Path) -> bool {
    let mut all = std::fs::read_dir(dir.join(DIR)).into_iter().flatten().flatten();
    all.any(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".gz")).is_some_and(is_hash))
}

/// What all the copies of a project may unpack to together: a small file can hold a lot, and a
/// project can list many.
fn limit() -> Cell<usize> {
    Cell::new(MAX_UNPACKED)
}

fn too_much() -> Error {
    Error::other(format!("the Altium files of the project are more than {} MB together", MAX_UNPACKED >> 20))
}

/// The file `name` from the copy in the project folder `dir` that has its `hash`. What it unpacks to, good
/// or not, is taken from `left`, and nothing past that is read.
fn read(dir: &Path, name: &str, hash: &str, left: &Cell<usize>) -> Result<Vec<u8>> {
    let file = place(dir, hash)?;
    let packed = std::io::BufReader::new(std::fs::File::open(&file).map_err(|e| Error::new(e.kind(), format!("no copy of {name} can be read ({e})")))?);
    let (max, all) = (left.get(), left.get() as u64 + 1);
    let mut packed = GzDecoder::new(packed).take(all);
    let bytes = read_unpacked(&mut packed, name, max);
    let took = usize::try_from(all - packed.limit()).unwrap_or(usize::MAX);
    left.set(max.saturating_sub(took));
    if took > max {
        return Err(too_much());
    }
    let bytes = bytes.map_err(|e| Error::other(format!("the copy of {name} is damaged ({e})")))?;
    if fingerprint(&bytes) == hash { Ok(bytes) } else { Err(Error::other(format!("the copy of {name} is damaged"))) }
}

/// Whether the project folder `dir` has a copy for every file of `link`, by name alone.
pub fn listed(link: &AltiumLink, dir: &Path) -> bool {
    !link.files.is_empty() && link.files.values().all(|h| place(dir, h).is_ok_and(|f| f.is_file()))
}

/// Whether the project folder `dir` has a copy for some file of `link`, by name alone: the project
/// had copies, whatever became of the others.
pub fn begun(link: &AltiumLink, dir: &Path) -> bool {
    link.files.values().any(|h| place(dir, h).is_ok_and(|f| f.is_file()))
}

/// Give the project folder `dir` a good copy of every file of `link`, and of the [`others`] its
/// project file lists: from the files themselves
/// while they are what was imported, from the copy in `store`, or from the project folder
/// `before`. The files there is no copy of, each with why; none when nothing was ever there to
/// copy, as in a project saved before there were copies whose originals are gone.
///
/// A document outside the folder of the Altium project cannot be written back, so nothing is kept
/// of a design with one: see [`all_inside`].
///
/// `looked` has the files whose copy in `dir` was found good earlier: those are not read again,
/// and what is good now is added.
pub fn keep(link: &AltiumLink, dir: &Path, before: Option<&Path>, store: Option<&Path>, looked: &mut BTreeMap<String, String>) -> Vec<String> {
    if !link.away.is_empty() {
        looked.clear();
        return vec![];
    }
    let others = others::wanted(link, dir, before, store);
    // Those of the design first, as all share one limit.
    let files: Vec<(&String, &String)> = link.files.iter().chain(others.iter().filter(|(_, hash)| !hash.is_empty())).collect();
    looked.retain(|name, hash| files.contains(&(name, hash)) && place(dir, hash).is_ok_and(|f| f.is_file()));
    let had = has_any(dir);
    let (here, there, mut all) = (limit(), limit(), 0);
    let stored = store.and_then(|s| link.copy_place(s));
    let find = |name: &str, hash: &str| {
        others::at(&link.path, name, hash).or_else(|| others::at(stored.as_deref()?, name, hash)).or_else(|| read(before?, name, hash, &there).ok())
    };
    let (mut without, mut failed) = (vec![], false);
    for &(name, hash) in &files {
        if looked.contains_key(name) {
            continue;
        }
        if let Ok(bytes) = read(dir, name, hash, &here) {
            all += bytes.len();
            looked.insert(name.clone(), hash.clone());
            continue;
        }
        let Some(bytes) = find(name, hash) else {
            without.push(format!("{name} (it is not there as it was at the import)"));
            continue;
        };
        all += bytes.len();
        let write = || {
            if all > MAX_UNPACKED {
                return Err(too_much());
            }
            // The best compression makes them hardly smaller, and the first save several times slower.
            let mut gz = GzEncoder::new(vec![], Compression::fast());
            gz.write_all(&bytes)?;
            let file = place(dir, hash)?;
            write_atomic(&file, &gz.finish()?).map_err(Error::other)?;
            // On the disk, and good, before the `.ccprj` that lists it.
            let _ = std::fs::OpenOptions::new().write(true).open(&file).and_then(|f| f.sync_all());
            read(dir, name, hash, &Cell::new(bytes.len())).map(drop)
        };
        match write() {
            Ok(()) => drop(looked.insert(name.clone(), hash.clone())),
            Err(e) => {
                failed = true;
                without.push(format!("{name} ({e})"));
            }
        }
    }
    // Their sizes count together, so those that are good are read again too.
    if all > MAX_UNPACKED {
        looked.clear();
    }
    others::share(link, dir, &others);
    if !had && !failed && without.len() == files.len() { vec![] } else { without }
}

/// Unpack the copies in the project folder `dir` into `store`, unless they are there already, and
/// give the imported file's place there. All of them or none: a mix is never given out.
pub fn unpack(link: &AltiumLink, dir: &Path, store: &Path) -> Result<PathBuf> {
    let left = limit();
    link.keep_from(store, true, |name, hash| read(dir, name, hash, &left))?;
    let main = link.kept(store).ok_or_else(|| Error::other("the copies could not be unpacked"))?;
    others::ready(link, &main, dir);
    Ok(main)
}

/// The documents the project file `main` lists, none for a file that is no project.
fn listed_by(main: &Path) -> Vec<String> {
    let project = main.extension().is_some_and(|e| e.eq_ignore_ascii_case("PrjPcb"));
    let text = std::fs::read(main).ok().filter(|_| project).unwrap_or_default();
    crate::prj::Prj::parse(&String::from_utf8_lossy(&text)).documents().iter().map(|d| d.replace('\\', "/")).collect()
}

/// That every sheet and board of `link` is in the folder of its copy at `main`, as the project
/// there lists it. One that was elsewhere has only a name here, so an export would leave it out.
pub fn all_inside(link: &AltiumLink, main: &Path) -> std::result::Result<(), String> {
    let listed: BTreeSet<String> = listed_by(main).iter().map(|d| plain_path(d)).collect();
    let design = |f: &str| [".schdoc", ".pcbdoc"].iter().any(|e| f.ends_with(e));
    let away: Vec<&str> = link.files.keys().filter(|f| Some(f.as_ref()) != main.file_name() && design(&f.to_lowercase()) && !listed.contains(&plain_path(f))).map(String::as_str).collect();
    if away.is_empty() { Ok(()) } else { Err(format!("a copy cannot stand in for them, as these documents were not in the Altium project's folder: {}", away.join(", "))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All copies of a project share one limit: small ones that unpack to more are given up on
    /// there, not read whole, and a damaged one counts too.
    #[test]
    fn the_copies_are_unpacked_up_to_one_limit() {
        let dir = std::env::temp_dir().join(format!("cc-kept-limit-{}", std::process::id()));
        let (altium, cc) = (dir.join("altium"), dir.join("cc"));
        std::fs::create_dir_all(&altium).unwrap();
        let files = ["Main.SchDoc", "Power.SchDoc", "Usb.SchDoc"].map(|f| altium.join(f));
        for (n, f) in files.iter().enumerate() {
            std::fs::write(f, vec![n as u8; 3 << 20]).unwrap();
        }
        let link = AltiumLink::now(&files[0], &files[1..]);
        assert!(keep(&link, &cc, None, None, &mut BTreeMap::new()).is_empty() && listed(&link, &cc));
        let get = |name: &str, left: &Cell<usize>| read(&cc, name, &link.files[name], left).map(|b| b.len()).map_err(|e| e.to_string());
        assert!(std::fs::metadata(place(&cc, &link.files["Main.SchDoc"]).unwrap()).unwrap().len() < 100_000);
        let left = Cell::new(7 << 20);
        assert_eq!((get("Main.SchDoc", &left), get("Power.SchDoc", &left), left.get()), (Ok(3 << 20), Ok(3 << 20), 1 << 20));
        for _ in 0..2 {
            assert!(get("Usb.SchDoc", &left).unwrap_err().contains("more than 1024 MB together"));
            assert_eq!(left.get(), 0);
        }
        // One whose contents are another file's, and one that stops halfway.
        let main = place(&cc, &link.files["Main.SchDoc"]).unwrap();
        std::fs::copy(place(&cc, &link.files["Usb.SchDoc"]).unwrap(), &main).unwrap();
        let left = Cell::new(7 << 20);
        assert!(get("Main.SchDoc", &left).unwrap_err().contains("the copy of Main.SchDoc is damaged"));
        assert_eq!(left.get(), 4 << 20);
        let whole = std::fs::read(&main).unwrap();
        std::fs::write(&main, &whole[..whole.len() - 8]).unwrap();
        assert!(get("Main.SchDoc", &left).unwrap_err().contains("damaged"));
        assert_eq!(left.get(), 1 << 20);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
