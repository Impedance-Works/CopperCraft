//! The Altium files a project was imported from, remembered in its `.ccprj`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

mod place;
pub use place::{Lost, document, document_names, folders, free_name, outside, plain_symbols};
pub(crate) use place::{full, local, name, read, shared};

/// Where the originals are, and what they held at the import: export.altium patches them record by
/// record, so a file that has changed since must not be patched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AltiumLink {
    /// The file that was imported. In the `.ccprj` it is relative to the project's folder, with `/`
    /// between folders, and only its name when it is outside that folder: see [`AltiumLink::found`].
    pub path: PathBuf,
    /// Those files are not in the project's folder, so `path` is a name and does not say where.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub elsewhere: bool,
    /// The SHA-256 of that file and of each document it lists, by path from its folder. One outside
    /// that folder is here by the name [`document_names`] gives it.
    pub files: BTreeMap<String, String>,
    /// Where the documents outside that folder are, by their name in `files`. Not in the `.ccprj`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub away: BTreeMap<String, String>,
    /// Set when this computer does not know where the originals are; `path` is then no place.
    #[serde(skip)]
    pub lost: Option<Lost>,
}

/// The folder of the same store that holds what saves into KiCad files replaced. It is not tidied.
pub const KICAD_BACKUPS: &str = "kicad-backups";
/// The folder in the store of the files an Altium export replaced, kept like those of KiCad.
pub const ALTIUM_BACKUPS: &str = "altium-backups";

/// How many imports [`AltiumLink::keep`] keeps the files of, and how many bytes they may take
/// together. A copy in use may pass both: see [`IN_USE`].
pub const KEPT: usize = 10;
pub const KEPT_BYTES: u64 = 500_000_000;
/// A copy used this short a time ago is not removed: another copy of the app may have its design
/// open. The app says every ten minutes that the copy of its design is in use.
const IN_USE: Duration = Duration::from_secs(3600);
/// What a copy holds besides the files: the last exports, which a copy made again keeps.
pub const EXPORTS: &str = "exports.json";

/// What no longer is as it was at the import, by path from the imported file's folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Differs {
    pub changed: Vec<String>,
    pub missing: Vec<String>,
}

impl Differs {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.missing.is_empty()
    }
}

/// The hash of a file's contents.
pub(crate) fn hash(file: &Path) -> Option<String> {
    Some(fingerprint(&std::fs::read(file).ok()?))
}

/// The hash of the contents of a design file of another tool. Git can write a text file (a .PrjPcb)
/// with other line endings, which changes nothing in the design: a text is hashed with those Altium
/// writes.
pub fn fingerprint(bytes: &[u8]) -> String {
    if bytes.contains(&0) || !bytes.contains(&b'\n') {
        return crate::file::sha256_hex(bytes);
    }
    let mut text = Vec::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        match line.strip_suffix(b"\n") {
            Some(l) => text.extend_from_slice(&[l.strip_suffix(b"\r").unwrap_or(l), b"\r\n"].concat()),
            None => text.extend_from_slice(line),
        }
    }
    crate::file::sha256_hex(&text)
}

/// What a folder and all in it take on the disk.
fn size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| match e.metadata() {
        Ok(m) if m.is_dir() => size(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    }).sum()
}

/// Remove the copies in `store` used longest ago, down to [`KEPT`] and `bytes`, but none that is in use.
fn tidy(store: &Path, bytes: u64, now: SystemTime) {
    let mut all: Vec<_> = std::fs::read_dir(store).into_iter().flatten().flatten().filter(|e| e.path().is_dir() && e.file_name() != KICAD_BACKUPS && e.file_name() != ALTIUM_BACKUPS).map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(now), e.path())).collect();
    all.sort();
    let mut total = 0;
    for (n, (used, dir)) in all.iter().rev().enumerate() {
        total += size(dir);
        if (n >= KEPT || total > bytes) && now.duration_since(*used).is_ok_and(|d| d > IN_USE) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The file name in `file`, which may have folders before it.
pub fn base_name(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

/// A file as a sheet symbol, a sheet or a link names it, to compare: small letters, `/` between
/// folders, and no step that goes nowhere.
pub fn plain_path(file: &str) -> String {
    let file = file.to_lowercase().replace('\\', "/");
    let kept: Vec<&str> = file.split('/').enumerate().filter(|(k, s)| *s != "." && (*k == 0 || !s.is_empty())).map(|x| x.1).collect();
    kept.join("/")
}

fn slashed(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// `p` in full, links followed as far as its folders exist.
pub(crate) fn real(p: &Path) -> PathBuf {
    let full = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut rest: Vec<OsString> = vec![];
    let mut at = full.as_path();
    loop {
        if let Ok(found) = at.canonicalize() {
            let mut out = found;
            // Windows writes a full path as `\\?\C:\...`, which nobody types.
            if let Some(plain) = out.to_str().and_then(|s| s.strip_prefix(r"\\?\")).filter(|s| s.as_bytes().get(1) == Some(&b':')) {
                out = PathBuf::from(plain);
            }
            for r in rest.iter().rev() {
                if r == ".." { out.pop(); } else { out.push(r); }
            }
            return out;
        }
        let Some(last) = at.components().next_back() else { return full };
        rest.push(last.as_os_str().into());
        let Some(up) = at.parent() else { return full };
        at = up;
    }
}

impl crate::Project {
    /// The path, from the folder of the Altium project, of the document this design calls `file`.
    /// An import leaves the folders out of the first document of a name: it is the one of them that
    /// no other sheet or board here is. `None` when that does not tell.
    pub fn altium_path(&self, file: &str) -> Option<&str> {
        Some(self.altium.as_ref()?.place(self.altium_key(file)?))
    }

    /// The name in [`AltiumLink::files`] of the document this design calls `file`.
    pub fn altium_key(&self, file: &str) -> Option<&str> {
        let (link, name) = (self.altium.as_ref()?, plain_path(file));
        let known = |f: &&String| base_name(&plain_path(f)) == base_name(&name);
        if let Some(f) = link.files.keys().find(|f| plain_path(f) == name) {
            return Some(f);
        }
        let named: Vec<String> = self.sheets.iter().map(|s| &s.file).chain(self.boards.iter().map(|b| &b.file)).map(|f| plain_path(f)).collect();
        let mut left = link.files.keys().filter(known).filter(|f| !named.contains(&plain_path(f)));
        left.next().filter(|_| !name.contains('/') && left.next().is_none()).map(String::as_str)
    }
}

impl AltiumLink {
    /// A link to `source` and the `documents` it lists, as they are on disk now.
    pub fn now(source: &Path, documents: &[PathBuf]) -> AltiumLink {
        let dir = source.parent().unwrap_or(Path::new(""));
        let all: Vec<&Path> = std::iter::once(source).chain(documents.iter().map(PathBuf::as_path)).collect();
        let paths: Vec<String> = all.iter().map(|f| slashed(f.strip_prefix(dir).unwrap_or(f))).collect();
        let mut link = AltiumLink { path: real(source), ..Default::default() };
        for ((file, path), name) in all.iter().zip(&paths).zip(document_names(&paths)) {
            let Some(hash) = hash(file) else { continue };
            if outside(path) {
                link.away.insert(name.clone(), path.clone());
                link.files.insert(name, hash);
            } else {
                link.files.insert(path.clone(), hash);
            }
        }
        link
    }

    /// The same files, now at `source`.
    pub fn moved_to(&self, source: &Path) -> AltiumLink {
        AltiumLink { path: real(source), elsewhere: false, lost: None, ..self.clone() }
    }

    /// A name for these contents, wherever the files are.
    fn key(&self) -> String {
        let all: String = self.files.iter().map(|(f, h)| format!("{f}\n{h}\n")).collect();
        crate::file::sha256_hex(all.as_bytes())[..24].into()
    }

    /// The folder of `store` for the copy of these files.
    pub fn folder(&self, store: &Path) -> PathBuf {
        store.join(self.key())
    }

    /// Where the imported file is in its copy: as many folders down as its documents go up out of
    /// its own, so that `../Shared/A.SchDoc` is in the copy too. `None` when one is given by a full
    /// path, as the copy would then name the original.
    fn main(&self) -> Option<PathBuf> {
        let mut deepest = 0;
        for f in self.files.keys().map(|f| self.place(f)) {
            let mut up = 0i32;
            for c in Path::new(f).components() {
                up += match c {
                    Component::Normal(_) => -1,
                    Component::ParentDir => 1,
                    _ => return None,
                };
                deepest = deepest.max(up);
            }
        }
        let mut at: PathBuf = (0..deepest).map(|_| "in").collect();
        at.push(self.path.file_name()?);
        Some(at)
    }

    /// Copy the originals into a folder of `store`, for telling later what changed in them. True
    /// once the copy is there and is what was imported; the error says why it could not be made.
    /// The last ones used are kept: [`KEPT`] of them, in [`KEPT_BYTES`].
    pub fn keep(&self, store: &Path) -> std::io::Result<bool> {
        let from = self.path.with_file_name("");
        self.keep_from(store, self.lost.is_none(), |f, _| std::fs::read(from.join(self.place(f))))
    }

    /// [`AltiumLink::keep`] with the bytes of each file from `read`, given its name and its hash.
    /// Without `may` nothing is read, and only a copy that is there already counts.
    pub fn keep_from(&self, store: &Path, may: bool, read: impl Fn(&str, &str) -> std::io::Result<Vec<u8>>) -> std::io::Result<bool> {
        if self.kept(store).is_some() {
            self.used(store);
            return Ok(true);
        }
        if self.files.is_empty() || !may {
            return Ok(false);
        }
        let Some(main) = self.main() else {
            return Err(std::io::Error::other("the Altium project names a document by its full path, on another disk"));
        };
        // Made beside its place and then put there, as another copy of the app can be at the same.
        let (dir, new) = (self.folder(store), store.join(format!("{}.{}", self.key(), std::process::id())));
        let copy = |(f, hash): (&String, &String)| {
            let to = new.join(&main).with_file_name("").join(self.place(f));
            // The system goes up through folders that are there.
            std::fs::create_dir_all(to.parent().unwrap_or(&new)).and_then(|()| std::fs::write(to, read(f, hash)?))
        };
        let copied = self.files.iter().try_for_each(copy);
        let whole = copied.is_ok() && self.whole(&new.join(&main));
        if whole {
            // With what is kept of each export beside it.
            let kept = |n: &std::ffi::OsStr| n == EXPORTS || n.to_str().is_some_and(|n| n.starts_with("export-") && n.ends_with(".z"));
            for f in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(|f| kept(&f.file_name())) {
                let _ = std::fs::rename(f.path(), new.join(f.file_name()));
            }
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::rename(&new, &dir);
        }
        let _ = std::fs::remove_dir_all(&new);
        copied?;
        if self.kept(store).is_none() {
            return if whole { Err(std::io::Error::other("the copy could not be put in its place")) } else { Ok(false) };
        }
        self.used(store);
        tidy(store, KEPT_BYTES, SystemTime::now());
        Ok(true)
    }

    /// Whether the files at `main` are what was imported.
    fn whole(&self, main: &Path) -> bool {
        self.moved_to(main).differs(main).is_empty()
    }

    /// Make the copy in `store`, if there is one, the last used, so that others are removed first.
    pub fn used(&self, store: &Path) {
        // A folder's time is that of the last file made or removed in it, on every system.
        let mark = self.folder(store).join(".used");
        let _ = std::fs::write(&mark, "");
        let _ = std::fs::remove_file(&mark);
    }

    /// The copy [`AltiumLink::keep`] made in `store`, if it is there and whole.
    pub fn kept(&self, store: &Path) -> Option<PathBuf> {
        let file = self.copy_place(store)?;
        self.whole(&file).then_some(file)
    }

    /// Where the imported file is in its copy in `store`, whether or not there is one.
    pub fn copy_place(&self, store: &Path) -> Option<PathBuf> {
        Some(self.folder(store).join(self.main()?))
    }

    /// The bytes of the file `name` of the design whose imported file is at `main`, when they are
    /// what was imported.
    pub fn read(&self, main: &Path, name: &str) -> Option<Vec<u8>> {
        std::fs::read(main.with_file_name("").join(self.place(name))).ok().filter(|b| self.is(name, b))
    }

    /// Whether `bytes` are what the file `name` held at the import.
    pub fn is(&self, name: &str, bytes: &[u8]) -> bool {
        self.files.get(name).is_some_and(|h| *h == fingerprint(bytes))
    }

    /// The document of the import that `source` is, when it is one rather than the imported file:
    /// the one of its name, and of its folders where two have that name.
    fn document(&self, source: &Path) -> Option<&String> {
        let (file_name, main) = (name(source), name(&self.path));
        let alike = |f: &str| Path::new(f).components().rev().zip(source.components().rev()).take_while(|(a, b)| a == b).count();
        self.files.keys().filter(|f| file_name != main && name(Path::new(self.place(f))) == file_name).max_by_key(|f| alike(self.place(f)))
    }

    /// How the originals at `source` differ from what was imported: the imported file itself, here
    /// or moved with its documents, or one document of it, which is then looked at alone.
    pub fn differs(&self, source: &Path) -> Differs {
        let mut out = Differs::default();
        let mut look = |file: &Path, name: String, was: Option<&String>| match hash(file) {
            None => out.missing.push(name),
            Some(h) if Some(&h) != was => out.changed.push(name),
            Some(_) => {}
        };
        if let Some(document) = self.document(source) {
            look(source, document.clone(), self.files.get(document));
            return out;
        }
        let (file_name, main) = (name(source), name(&self.path));
        look(source, file_name, self.files.get(&main));
        let dir = source.parent().unwrap_or(Path::new(""));
        for (f, was) in self.files.iter().filter(|(f, _)| **f != main) {
            look(&dir.join(self.place(f)), f.clone(), Some(was));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The copy is what was imported, also after the originals changed, and one that is not whole
    /// or no longer what was imported is not given out.
    #[test]
    fn the_copy_of_the_originals_is_what_was_imported() {
        let root = std::env::temp_dir().join(format!("cc-altium-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, store) = (root.join("altium"), root.join("store"));
        std::fs::create_dir_all(from.join("sub")).unwrap();
        let (main, doc) = (from.join("P.PrjPcb"), from.join("sub/A.SchDoc"));
        std::fs::write(&main, "[Design]\r\n").unwrap();
        std::fs::write(&doc, b"one\0").unwrap();
        let link = AltiumLink::now(&main, std::slice::from_ref(&doc));
        assert_eq!(link.kept(&store), None);
        assert!(link.keep(&store).unwrap());
        std::fs::write(&doc, b"two\0").unwrap();
        let kept = link.kept(&store).unwrap();
        assert_eq!(std::fs::read(kept.with_file_name("sub").join("A.SchDoc")).unwrap(), b"one\0");
        assert!(link.keep(&store).unwrap());

        std::fs::write(kept.with_file_name("sub").join("A.SchDoc"), b"bad\0").unwrap();
        assert_eq!(link.kept(&store), None);
        // The originals are not what was imported either, so there is nothing to copy.
        assert!(!link.keep(&store).unwrap());

        // Only the last imports are kept, but none that a copy of the app may have open.
        let later = |hours: u64| SystemTime::now() + Duration::from_secs(3600 * hours);
        let count = || std::fs::read_dir(&store).unwrap().count();
        let new = |i: usize| {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(&doc, format!("{i}\0")).unwrap();
            let link = AltiumLink::now(&main, std::slice::from_ref(&doc));
            assert!(link.keep(&store).unwrap());
            link
        };
        std::fs::remove_dir_all(&store).unwrap();
        let first = new(0);
        (1..KEPT + 3).for_each(|i| drop(new(i)));
        assert_eq!(count(), KEPT + 3);
        first.used(&store);
        tidy(&store, KEPT_BYTES, later(0));
        assert_eq!(count(), KEPT + 3);
        // The one used last outlives those imported after it.
        tidy(&store, KEPT_BYTES, later(2));
        assert!(count() == KEPT && first.kept(&store).is_some());
        // By size too, down to what fits.
        let one = size(&first.folder(&store));
        tidy(&store, 3 * one, later(0));
        assert_eq!(count(), KEPT);
        tidy(&store, 3 * one, later(2));
        assert!((2..=3).contains(&count()) && first.kept(&store).is_some());
        // Backups are not copies: they stay.
        let backups = store.join(ALTIUM_BACKUPS);
        std::fs::create_dir_all(&backups).unwrap();
        tidy(&store, 0, later(2));
        assert!(backups.is_dir());
        let link = new(KEPT + 9);

        // One that cannot be written says why.
        let full = root.join("full");
        std::fs::write(&full, "").unwrap();
        assert!(link.keep(&full).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A document that is not under the project's folder is in the copy as well.
    #[test]
    fn documents_outside_the_folder_are_copied() {
        let root = std::env::temp_dir().join(format!("cc-altium-outside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (from, store) = (root.join("work/altium"), root.join("store"));
        for d in ["work/altium/sub", "work/shared", "lib"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let docs: Vec<PathBuf> = ["sub/A.SchDoc", "../shared/B.SchDoc", "../../lib/C.SchDoc"].iter().map(|f| from.join(f)).collect();
        docs.iter().enumerate().for_each(|(k, d)| std::fs::write(d, [k as u8, 0]).unwrap());
        let main = from.join("P.PrjPcb");
        std::fs::write(&main, "[Design]\r\n").unwrap();
        let link = AltiumLink::now(&main, &docs);
        assert!(link.keep(&store).unwrap());
        docs.iter().for_each(|d| std::fs::write(d, "new\0").unwrap());
        let kept = link.kept(&store).unwrap();
        assert!(kept.canonicalize().unwrap().starts_with(link.folder(&store).canonicalize().unwrap()));
        assert_eq!(std::fs::read(kept.with_file_name("").join("../../lib/C.SchDoc")).unwrap(), [2, 0]);

        // By a full path the copy would name the original: that is said, and nothing is left.
        let full = AltiumLink { files: [(docs[0].to_string_lossy().into_owned(), String::new())].into(), ..link.clone() };
        assert!(full.keep(&store).is_err());
        assert_eq!(std::fs::read_dir(&store).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
