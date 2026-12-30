//! The files of a KiCad project, copied into another folder: all of them or none.

use super::Saved;
use crate::project::plain;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

fn failed(p: &Path, e: &std::io::Error) -> String {
    format!("nothing was written: {}: {e}; check that there is room and that you can write there", p.display())
}

/// `p` as KiCad writes it, with `/` on Windows too.
fn slashed(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// `p` with its links followed, as far as it is there.
fn real(p: &Path) -> Result<PathBuf, String> {
    let (mut at, mut rest) = (p, vec![]);
    loop {
        if let Ok(found) = at.canonicalize() {
            return Ok(rest.iter().rev().fold(found, |to, name| to.join(name)));
        }
        let (Some(name), Some(above)) = (at.file_name(), at.parent()) else {
            return Err(format!("nothing was written: {} is not a folder that can be made; give the full path of a new folder", p.display()));
        };
        rest.push(name);
        at = above;
    }
}

/// The folder `dir` to save the project in `root` into: a new or empty one that is apart from it, so
/// that no file which is there already is written over.
pub(super) fn target(root: &Path, dir: &Path) -> Result<PathBuf, String> {
    let (root, to) = (real(root)?, real(&std::path::absolute(dir).map_err(|e| failed(dir, &e))?)?);
    if to.starts_with(&root) || root.starts_with(&to) {
        return Err(format!("nothing was written: {} is the folder of the original KiCad project, or one inside or around it; give another folder, as the originals are not written over", dir.display()));
    }
    match std::fs::read_dir(&to).map(|mut held| held.next().is_none()) {
        Ok(true) => Ok(to),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(to),
        Ok(false) => Err(format!("nothing was written: {} has files in it; give a new or empty folder", dir.display())),
        Err(e) => Err(failed(dir, &e)),
    }
}

/// What a project is made of: the files that were read, some with other bytes than on the disk, and new ones.
pub(super) struct Copy<'a> {
    pub root: &'a Path,
    pub files: &'a [PathBuf],
    pub changed: &'a [(PathBuf, Vec<u8>)],
    /// Those that are left out.
    pub gone: &'a [PathBuf],
}

fn has_extension(path: &Path, want: &str) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some(want)
}

/// Whether `path` is a KiCad symbol or footprint library file.
pub(super) fn library_file(path: &Path) -> bool {
    has_extension(path, "kicad_mod") || has_extension(path, "kicad_sym")
}

/// Whether `path` names a KiCad design block folder, `<name>.kicad_block`.
pub(super) fn kicad_block_dir(path: &Path) -> bool {
    has_extension(path, "kicad_block")
}

/// Whether `path` names a KiCad design block library folder, `<name>.kicad_blocks`.
pub(super) fn kicad_blocks_library(path: &Path) -> bool {
    has_extension(path, "kicad_blocks")
}

/// Whether `file` is a member directly in the design block folder `block`: its schematic, its
/// optional board or its metadata, all named after the block.
pub(super) fn design_block_member(block: &Path, file: &Path) -> bool {
    let Some(stem) = block.file_stem() else { return false; };
    kicad_block_dir(block)
        && file.parent() == Some(block)
        && file.file_stem() == Some(stem)
        && ["kicad_sch", "kicad_pcb", "json"].iter().any(|e| has_extension(file, e))
}

/// Whether `path` is a file within a design block folder and a member of that block.
pub(super) fn design_block_file(path: &Path) -> bool {
    path.parent().filter(|p| kicad_block_dir(p)).is_some_and(|block| design_block_member(block, path))
}

/// The files and folders that `texts`, files of the project, name by a path from its folder.
/// Returns those in it, and those outside it, which a copy cannot hold.
pub(super) fn named(texts: &[String], root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    const HERE: [&str; 2] = ["${KIPRJMOD}/", "$(KIPRJMOD)/"];
    const MODEL: &str = "(model \"";
    let after = |t: &'_ str, what: &'static str| t.match_indices(what).filter_map(|(i, _)| t[i + what.len()..].split(['"', '\n', '|']).next()).map(String::from).collect::<Vec<_>>();
    // A 3D model can be named by a path from the project's folder alone.
    let whole = |p: &String| p.starts_with(['$', '/', '\\']) || p.contains(':');
    let all = texts.iter().flat_map(|t| HERE.into_iter().flat_map(|h| after(t, h)).chain(after(t, MODEL).into_iter().filter(|p| !whole(p))).collect::<Vec<_>>());
    let mut all: Vec<PathBuf> = all.map(|p| plain(Path::new(&p.replace('\\', "/")))).filter(|p| !p.as_os_str().is_empty() && root.join(p).exists()).collect();
    all.sort();
    all.dedup();
    all.into_iter().partition(|p| p.components().all(|c| matches!(c, Component::Normal(_))))
}

impl Copy<'_> {
    /// Where each of the project's files goes in its folder, and what is in it.
    fn contents(&self, out: &mut Saved) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
        let root = plain(self.root);
        let mut read: Vec<(PathBuf, Vec<u8>)> = vec![];
        let mut away = vec![];
        for from in self.files.iter().filter(|f| !self.gone.contains(f)).chain(self.changed.iter().map(|(p, _)| p)) {
            let from = plain(from);
            let file = from.file_name().unwrap_or_default().to_string_lossy();
            let Ok(to) = from.strip_prefix(&root) else {
                if from.extension().is_some_and(|x| x == "kicad_sch") {
                    return Err(format!("nothing was written: the sheet {file} is outside the project's folder; move it into that folder in KiCad, and import the project again"));
                }
                away.push(PathBuf::from(&*file));
                continue;
            };
            if read.iter().any(|(p, _)| p == to) {
                continue;
            }
            let bytes = match self.changed.iter().find(|(p, _)| plain(p) == from) {
                Some((_, bytes)) => {
                    out.changed.push(slashed(to));
                    bytes.clone()
                }
                None => std::fs::read(&from).map_err(|e| failed(&from, &e))?,
            };
            read.push((to.to_path_buf(), bytes));
        }
        for table in ["sym-lib-table", "fp-lib-table", "design-block-lib-table"] {
            if read.iter().any(|(p, _)| p == Path::new(table)) {
                continue;
            }
            let at = root.join(table);
            match std::fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() => link_warning(&root, Path::new(table), out),
                Ok(m) if m.file_type().is_file() => match std::fs::read(&at) {
                    Ok(bytes) => read.push((table.into(), bytes)),
                    Err(e) => return Err(failed(&at, &e)),
                },
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(failed(&at, &e)),
            }
        }
        let table = |name: &str| read.iter().find(|(p, _)| p == Path::new(name)).map(|(_, b)| String::from_utf8_lossy(b).into_owned());
        let (sym, fp, blocks) = (table("sym-lib-table"), table("fp-lib-table"), table("design-block-lib-table"));
        let is_table = |p: &Path| ["sym-lib-table", "fp-lib-table", "design-block-lib-table"].iter().any(|t| p == Path::new(t));
        let texts: Vec<String> = read.iter().filter(|(p, _)| !is_table(p)).map(|(_, b)| String::from_utf8_lossy(b).into_owned()).collect();
        let (inside, outside) = named(&texts, &root);
        for p in inside {
            gather(&root, &p, &mut read, out)?;
        }
        away.extend(outside);
        for text in [sym, fp].into_iter().flatten() {
            let (inside, outside) = named(&[text], &root);
            for p in inside {
                library_copy(&root, &p, &mut read, out)?;
            }
            away.extend(outside);
        }
        if let Some(text) = blocks {
            let (inside, outside) = named(&[text], &root);
            for p in inside {
                design_blocks_copy(&root, &p, &mut read, out)?;
            }
            away.extend(outside);
        }
        if !away.is_empty() {
            let some: Vec<String> = away.iter().take(3).map(|p| slashed(p)).collect();
            let more = if away.len() > 3 { format!(" and {} more", away.len() - 3) } else { String::new() };
            out.warnings.push(format!("the project uses files outside its folder, which are not in the copy: {}{more}; put them in the project's folder, or copy them too", some.join(", ")));
        }
        Ok(read)
    }

    /// Write the project into `dir`, which [`target`] gave. Everything goes into a folder beside it
    /// first, so that a write that fails leaves nothing.
    pub fn write(&self, dir: &Path, out: &mut Saved) -> Result<(), String> {
        let files = self.contents(out)?;
        let done = write_files(dir, &files);
        out.files = files.into_iter().map(|(p, _)| dir.join(p)).collect();
        done
    }
}

/// Write `files` into the new or empty folder `dir`, through a folder beside it, so that a failure
/// leaves nothing.
pub(super) fn write_files(dir: &Path, files: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    let above = dir.parent().unwrap_or(dir);
    std::fs::create_dir_all(above).map_err(|e| failed(above, &e))?;
    let part = part_folder(above, dir)?;
    let done = fill(&part, files).and_then(|()| {
        match std::fs::remove_dir(dir) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(failed(dir, &e)),
            _ => {}
        }
        std::fs::rename(&part, dir).map_err(|e| failed(dir, &e))
    });
    if done.is_err() {
        // The first error is the one to tell of.
        let _ = std::fs::remove_dir_all(&part);
    }
    done
}

/// Whether a part of `p` under `root` is a link.
fn linked(root: &Path, p: &Path) -> bool {
    let mut at = root.to_path_buf();
    for part in p.components() {
        at.push(part.as_os_str());
        match std::fs::symlink_metadata(&at) {
            Ok(kind) if kind.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

/// Read the file `p` of the project in `root`, unless it is there already.
fn add_file(root: &Path, p: &Path, read: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<(), String> {
    if !read.iter().any(|(q, _)| q == p) {
        let from = root.join(p);
        read.push((p.to_path_buf(), std::fs::read(&from).map_err(|e| failed(&from, &e))?));
    }
    Ok(())
}

fn link_warning(root: &Path, inner: &Path, out: &mut Saved) {
    let said = match std::fs::metadata(root.join(inner)) {
        Ok(m) if m.is_dir() => format!("{} is a link to a folder, so it is not in the copy; copy it too if the project needs it", slashed(inner)),
        Ok(_) => format!("{} is a link to a file, so it is not in the copy; copy the file itself into the project's folder if the project needs it", slashed(inner)),
        Err(_) => format!("{} is a link, so it is not in the copy; copy the file or folder itself into the project's folder if the project needs it", slashed(inner)),
    };
    out.warnings.push(said);
}

/// Add the files under `root/p` that `keep` accepts, skipping links.
fn collect_dir(root: &Path, p: &Path, keep: &dyn Fn(&Path) -> bool, read: &mut Vec<(PathBuf, Vec<u8>)>, out: &mut Saved) -> Result<(), String> {
    let from = root.join(p);
    let mut held: Vec<_> = std::fs::read_dir(&from).and_then(Iterator::collect::<Result<_, _>>).map_err(|e| failed(&from, &e))?;
    held.sort_by_key(std::fs::DirEntry::file_name);
    for f in held {
        let inner = p.join(f.file_name());
        let kind = f.file_type().map_err(|e| failed(&f.path(), &e))?;
        if kind.is_symlink() {
            // A link to a folder can lead back to where it is.
            if f.path().is_dir() || keep(&inner) {
                link_warning(root, &inner, out);
            }
        } else if kind.is_dir() {
            collect_dir(root, &inner, keep, read, out)?;
        } else if kind.is_file() && keep(&inner) {
            add_file(root, &inner, read)?;
        }
    }
    Ok(())
}

/// Read the file `p` of the project in `root`, or what is in that folder.
fn gather(root: &Path, p: &Path, read: &mut Vec<(PathBuf, Vec<u8>)>, out: &mut Saved) -> Result<(), String> {
    if linked(root, p) {
        link_warning(root, p, out);
        return Ok(());
    }
    let from = root.join(p);
    let kind = std::fs::symlink_metadata(&from).map_err(|e| failed(&from, &e))?.file_type();
    if kind.is_file() {
        add_file(root, p, read)?;
    } else if kind.is_dir() {
        collect_dir(root, p, &|_| true, read, out)?;
    }
    Ok(())
}

/// Read the library files that a symbol or footprint table names at `p`.
fn library_copy(root: &Path, p: &Path, read: &mut Vec<(PathBuf, Vec<u8>)>, out: &mut Saved) -> Result<(), String> {
    if linked(root, p) {
        link_warning(root, p, out);
        return Ok(());
    }
    let from = root.join(p);
    let kind = std::fs::symlink_metadata(&from).map_err(|e| failed(&from, &e))?.file_type();
    if kind.is_file() && library_file(p) {
        add_file(root, p, read)?;
    } else if kind.is_dir() {
        collect_dir(root, p, &|q| library_file(q), read, out)?;
    }
    Ok(())
}

/// Read the design block files directly in the block folder `p`.
fn design_block_copy(root: &Path, p: &Path, read: &mut Vec<(PathBuf, Vec<u8>)>, out: &mut Saved) -> Result<(), String> {
    let from = root.join(p);
    let mut held: Vec<_> = std::fs::read_dir(&from).and_then(Iterator::collect::<Result<_, _>>).map_err(|e| failed(&from, &e))?;
    held.sort_by_key(std::fs::DirEntry::file_name);
    for f in held {
        let inner = p.join(f.file_name());
        let kind = f.file_type().map_err(|e| failed(&f.path(), &e))?;
        if kind.is_symlink() {
            if f.path().is_dir() || design_block_member(p, &inner) {
                link_warning(root, &inner, out);
            }
        } else if kind.is_file() && design_block_member(p, &inner) {
            add_file(root, &inner, read)?;
        }
    }
    Ok(())
}

/// Read the design block files at `p`: a block library folder, a block folder, or a member file.
fn design_blocks_copy(root: &Path, p: &Path, read: &mut Vec<(PathBuf, Vec<u8>)>, out: &mut Saved) -> Result<(), String> {
    if linked(root, p) {
        link_warning(root, p, out);
        return Ok(());
    }
    let from = root.join(p);
    let kind = std::fs::symlink_metadata(&from).map_err(|e| failed(&from, &e))?.file_type();
    if kind.is_file() {
        if design_block_file(p) {
            add_file(root, p, read)?;
        }
        return Ok(());
    }
    if !kind.is_dir() {
        return Ok(());
    }
    if kicad_block_dir(p) {
        return design_block_copy(root, p, read, out);
    }
    if !kicad_blocks_library(p) {
        return Ok(());
    }
    let mut held: Vec<_> = std::fs::read_dir(&from).and_then(Iterator::collect::<Result<_, _>>).map_err(|e| failed(&from, &e))?;
    held.sort_by_key(std::fs::DirEntry::file_name);
    for f in held {
        let inner = p.join(f.file_name());
        let kind = f.file_type().map_err(|e| failed(&f.path(), &e))?;
        if kind.is_symlink() {
            if f.path().is_dir() || kicad_block_dir(&inner) {
                link_warning(root, &inner, out);
            }
        } else if kind.is_dir() && kicad_block_dir(&inner) {
            design_block_copy(root, &inner, read, out)?;
        }
    }
    Ok(())
}

/// A new folder in `above` to build `dir` in.
fn part_folder(above: &Path, dir: &Path) -> Result<PathBuf, String> {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    for k in 0..100 {
        let part = above.join(format!(".{name}.{}-{k}.part", std::process::id()));
        match std::fs::create_dir(&part) {
            Ok(()) => return Ok(part),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(above, &e)),
        }
    }
    Err(format!("nothing was written: {} holds the remains of many saves; delete its folders that end in .part", above.display()))
}

fn fill(part: &Path, files: &[(PathBuf, Vec<u8>)]) -> Result<(), String> {
    for (p, bytes) in files {
        let to = part.join(p);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder).map_err(|e| failed(folder, &e))?;
        }
        // The folder is new, so what is there already is a file whose name differs only in case.
        std::fs::File::create_new(&to).and_then(|mut f| f.write_all(bytes)).map_err(|e| failed(&to, &e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn design_block_members_are_named_after_their_block() {
        let block = Path::new("amp.kicad_block");
        assert!(design_block_member(block, Path::new("amp.kicad_block/amp.kicad_sch")));
        assert!(design_block_member(block, Path::new("amp.kicad_block/amp.kicad_pcb")));
        assert!(design_block_member(block, Path::new("amp.kicad_block/amp.json")));
        assert!(!design_block_member(block, Path::new("amp.kicad_block/notes.json")));
        assert!(!design_block_member(block, Path::new("amp.kicad_block/amp.private.json")));
        assert!(!design_block_member(block, Path::new("amp.kicad_block/other.kicad_sch")));
        assert!(!design_block_member(block, Path::new("amp.kicad_block/sub/amp.kicad_sch")));
        assert!(design_block_file(Path::new("libs/b.kicad_blocks/amp.kicad_block/amp.json")));
        assert!(!design_block_file(Path::new("libs/b.kicad_blocks/amp.json")));
    }

    #[test]
    fn no_file_is_written_over_another() {
        let dir = std::env::temp_dir().join(format!("coppercraft-fill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, text: &str| (PathBuf::from(name), text.as_bytes().to_vec());
        assert!(fill(&dir, &[file("a/b", "one"), file("a/c", "two")]).is_ok());
        assert!(fill(&dir, &[file("d", "one"), file("d", "two")]).unwrap_err().contains("nothing was written"));
        assert_eq!(std::fs::read_to_string(dir.join("d")).unwrap(), "one");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
