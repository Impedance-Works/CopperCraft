//! Keeping the text of a KiCad project's files in one file, so an export can still compare with
//! the originals when the KiCad files are gone.

use super::done_since;
use super::extra;
use super::files::{design_block_file, design_block_member, kicad_block_dir, kicad_blocks_library, library_file, named, write_files};
use crate::project::Fingerprints;
use coppercraft_model::altium_link::fingerprint;
use coppercraft_model::file::write_atomic;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const FORMAT: &str = "cckicad 1";

/// `path` as kept in the file: relative, with `/` between folders, no way out of the folder, and
/// UTF-8 text that names the same file.
fn relative(path: &Path) -> Result<String, String> {
    let shown = path.display();
    let Some(path) = path.to_str() else {
        return Err(format!("nothing was written: `{shown}` has a name that is not UTF-8 text; rename it to UTF-8 so the kept KiCad project can tell its files apart"));
    };
    let path = path.replace('\\', "/");
    let bytes = path.as_bytes();
    let drive = bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let bad = path.is_empty() || path.starts_with('/') || drive || path.split('/').any(|c| c.is_empty() || c == ".." || c == ".");
    if bad {
        return Err(format!("nothing was written: `{shown}` is not a path within the project's folder; only relative paths with no `..` or `.` are kept"));
    }
    Ok(path)
}

/// The folder of the KiCad project `source`, and its project file.
fn root_of(source: &Path) -> Result<(PathBuf, PathBuf), String> {
    let (pcb, pro, ..) = crate::project::files(source)?;
    Ok((std::path::absolute(&pcb).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default(), pro))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

const TABLES: [&str; 3] = ["sym-lib-table", "fp-lib-table", "design-block-lib-table"];

fn linked_table(root: &Path, name: &str) -> String {
    format!("nothing was written: {} is a link, and links are not followed, so the kept KiCad files cannot include it; copy the table itself into the project's folder and save again", root.join(name).display())
}

/// Add the project's own files that are directly in `root`.
fn beside(root: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    const EXTENSIONS: [&str; 4] = ["kicad_pro", "kicad_dru", "kicad_wks", "kicad_prl"];
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("nothing was written: {}: {e}", root.display())),
    };
    let mut entries: Vec<_> = entries.collect::<Result<_, _>>().map_err(|e| format!("nothing was written: {}: {e}", root.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let name = Path::new(&name);
        let kind = entry.file_type().map_err(|e| format!("nothing was written: {}: {e}", entry.path().display()))?;
        let table = TABLES.iter().find(|k| name == Path::new(**k)).copied();
        if kind.is_symlink() {
            if let Some(table) = table {
                return Err(linked_table(root, table));
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let extension = name.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|k| e.eq_ignore_ascii_case(k)));
        if extension || table.is_some() {
            held.insert(relative(name)?);
        }
    }
    Ok(())
}

/// The path of `at` under `root` and what is there, or None when a part of it is a link or it is not within the folder.
fn no_links(root: &Path, at: &Path) -> Result<Option<(PathBuf, std::fs::FileType)>, String> {
    if !at.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
        return Ok(None);
    }
    let mut from = root.to_path_buf();
    let mut last = None;
    for part in at.components() {
        from.push(part.as_os_str());
        let kind = std::fs::symlink_metadata(&from).map_err(|e| format!("nothing was written: {}: {e}", from.display()))?.file_type();
        if kind.is_symlink() {
            return Ok(None);
        }
        last = Some(kind);
    }
    Ok(last.map(|kind| (from, kind)))
}

/// Add the symbol and footprint files at `at`, or under it when it is a folder, to `held`.
fn library_files(root: &Path, at: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    let Some((from, kind)) = no_links(root, at)? else {
        return Ok(());
    };
    if !kind.is_dir() {
        if kind.is_file() && library_file(at) {
            held.insert(relative(at)?);
        }
        return Ok(());
    }
    let entries = std::fs::read_dir(&from).map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    let mut entries: Vec<_> = entries.collect::<Result<_, _>>().map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = at.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| format!("nothing was written: {}: {e}", entry.path().display()))?;
        if kind.is_symlink() {
            continue;
        } else if kind.is_dir() {
            library_files(root, &path, held)?;
        } else if kind.is_file() && library_file(&path) {
            held.insert(relative(&path)?);
        }
    }
    Ok(())
}

/// Add the design block files directly in the block folder `at`.
fn design_block(root: &Path, at: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    let Some((from, kind)) = no_links(root, at)? else {
        return Ok(());
    };
    if !kind.is_dir() {
        return Ok(());
    }
    let entries = std::fs::read_dir(&from).map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    let mut entries: Vec<_> = entries.collect::<Result<_, _>>().map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = at.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| format!("nothing was written: {}: {e}", entry.path().display()))?;
        if kind.is_file() && design_block_member(at, &path) {
            held.insert(relative(&path)?);
        }
    }
    Ok(())
}

/// Add the design blocks at `at`, which is a KiCad block library folder, a block folder, or a
/// file within a block folder.
fn design_blocks(root: &Path, at: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    let Some((from, kind)) = no_links(root, at)? else {
        return Ok(());
    };
    if kind.is_file() {
        if design_block_file(at) {
            held.insert(relative(at)?);
        }
        return Ok(());
    }
    if !kind.is_dir() {
        return Ok(());
    }
    if kicad_block_dir(at) {
        return design_block(root, at, held);
    }
    if !kicad_blocks_library(at) {
        return Ok(());
    }
    let entries = std::fs::read_dir(&from).map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    let mut entries: Vec<_> = entries.collect::<Result<_, _>>().map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = at.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| format!("nothing was written: {}: {e}", entry.path().display()))?;
        if kind.is_dir() && kicad_block_dir(&path) {
            design_block(root, &path, held)?;
        }
    }
    Ok(())
}

/// Add the libraries within `root` that the project's library tables name.
fn libraries(root: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    let table = |name: &str| -> Result<Option<String>, String> {
        let path = root.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(kind) if kind.file_type().is_symlink() => Err(linked_table(root, name)),
            Ok(kind) if kind.file_type().is_file() => std::fs::read(&path)
                .map(|b| Some(String::from_utf8_lossy(&b).into_owned()))
                .map_err(|e| format!("nothing was written: {}: {e}", path.display())),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("nothing was written: {}: {e}", path.display())),
        }
    };
    let mut tables: Vec<String> = vec![];
    for name in ["sym-lib-table", "fp-lib-table"] {
        if let Some(text) = table(name)? {
            tables.push(text);
        }
    }
    for lib in named(&tables, root).0 {
        library_files(root, &lib, held)?;
    }
    if let Some(blocks) = table("design-block-lib-table")? {
        for lib in named(&[blocks], root).0 {
            design_blocks(root, &lib, held)?;
        }
    }
    Ok(())
}

/// The files of the KiCad project `source` that are kept, with their fingerprints: the same
/// complete membership and hashes `pack` writes, derived from the source through the same safe
/// enumerator. Nothing is written.
pub fn manifest(source: &Path, read: &Fingerprints) -> Result<Fingerprints, String> {
    Ok(collect(source, read, None)?.into_iter().map(|(path, (hash, _))| (path, hash)).collect())
}

/// Keep the files of the KiCad project `source`, as `read` has them, in the one file `to`.
pub fn pack(source: &Path, read: &Fingerprints, to: &Path) -> Result<(), String> {
    let files = collect(source, read, Some(to))?;
    write_packed(&files, to)
}

/// Keep the files of the KiCad project `source`, as `read` has them, in `to`, writing it only when
/// its files differ from the source's complete manifest. True when `to` was written; false when
/// the archive already held exactly those files, so it is kept byte for byte without replacement.
pub fn pack_if_changed(source: &Path, read: &Fingerprints, to: &Path) -> Result<bool, String> {
    let files = collect(source, read, Some(to))?;
    let held: Fingerprints = files.iter().map(|(path, (hash, _))| (path.clone(), hash.clone())).collect();
    if kept_fingerprints(to).as_ref() == Some(&held) {
        return Ok(false);
    }
    write_packed(&files, to)?;
    Ok(true)
}

fn collect(source: &Path, read: &Fingerprints, skip: Option<&Path>) -> Result<BTreeMap<String, (String, Vec<u8>)>, String> {
    let (root, pro) = root_of(source)?;
    let mut expected: BTreeMap<String, String> = BTreeMap::new();
    for (path, hash) in read {
        let name = relative(Path::new(path))?;
        if expected.insert(name, hash.clone()).is_some() {
            return Err(format!("nothing was written: `{path}` names a file twice"));
        }
    }
    let mut paths: BTreeSet<String> = expected.keys().cloned().collect();
    beside(&root, &mut paths)?;
    let sidecar = extra::settings_of(&pro).file_name().map(|n| relative(Path::new(n))).transpose()?;
    if let Some(name) = &sidecar
        && std::fs::symlink_metadata(root.join(name)).is_ok_and(|m| m.is_file())
    {
        paths.insert(name.clone());
    }
    libraries(&root, &mut paths)?;
    let skip_abs = skip.and_then(|to| std::path::absolute(to).ok());
    let mut files: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let (mut changed, mut gone, mut new) = (vec![], vec![], vec![]);
    for path in paths {
        let from = root.join(&path);
        if skip_abs.as_ref().is_some_and(|t| std::path::absolute(&from).ok().as_ref() == Some(t)) {
            continue;
        }
        let bytes = match std::fs::read(&from) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if expected.contains_key(&path) {
                    gone.push(path);
                }
                continue;
            }
            Err(e) => return Err(format!("nothing was written: {}: {e}", from.display())),
        };
        let hash = fingerprint(&bytes);
        if sidecar.as_ref() == Some(&path) && !expected.contains_key(&path) {
            new.push(path);
            continue;
        }
        if let Some(want) = expected.get(&path) && want != &hash {
            changed.push(path);
            continue;
        }
        files.insert(path, (hash, bytes));
    }
    if !changed.is_empty() || !gone.is_empty() || !new.is_empty() {
        return Err(done_since(&changed, &gone, &new));
    }
    Ok(files)
}

fn write_packed(files: &BTreeMap<String, (String, Vec<u8>)>, to: &Path) -> Result<(), String> {
    let mut text = format!("{{\"format\":\"{FORMAT}\"}}\n");
    for (path, (hash, bytes)) in files {
        let line = match std::str::from_utf8(bytes) {
            Ok(body) => json!({ "path": path, "fingerprint": hash, "text": body }),
            Err(_) => json!({ "path": path, "fingerprint": hash, "hex": true, "text": hex(bytes) }),
        };
        text.push_str(&serde_json::to_string(&line).map_err(|e| format!("nothing was written: {e}"))?);
        text.push('\n');
    }
    write_atomic(to, text.as_bytes()).map_err(|e| format!("nothing was written: {}: {e}", to.display()))
}

/// The files kept in `from`, when it is a kept KiCad project and every file is what its
/// fingerprint says.
fn read_files(from: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let text = std::fs::read_to_string(from).map_err(|e| format!("nothing was written: {}: {e}", from.display()))?;
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let (_, first) = lines.next().ok_or_else(|| format!("{} is empty; not a kept KiCad project", from.display()))?;
    let head: Value = serde_json::from_str(first).map_err(|e| format!("{} is not a kept KiCad project ({e})", from.display()))?;
    let tag = head.get("format").and_then(Value::as_str).ok_or_else(|| format!("{} is not a kept KiCad project (no format)", from.display()))?;
    if tag != FORMAT {
        let newer = tag.strip_prefix("cckicad ").and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v > 1);
        if newer {
            return Err(format!("{} was kept by a newer CopperCraft (format `{tag}`, this version reads `{FORMAT}`): update CopperCraft", from.display()));
        }
        return Err(format!("{} is not a kept KiCad project (format `{tag}`, expected `{FORMAT}`)", from.display()));
    }
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (n, line) in lines {
        let at = |what: &str| format!("nothing was written: {}:{}: not a kept KiCad project (no {what})", from.display(), n + 1);
        let line: Value = serde_json::from_str(line).map_err(|e| format!("nothing was written: {}:{}: {e}", from.display(), n + 1))?;
        let path = line.get("path").and_then(Value::as_str).ok_or_else(|| at("path"))?;
        let path = relative(Path::new(path))?;
        let want = line.get("fingerprint").and_then(Value::as_str).ok_or_else(|| at("fingerprint"))?;
        let body = line.get("text").and_then(Value::as_str).ok_or_else(|| at("text"))?;
        let bytes = if line.get("hex").and_then(Value::as_bool).unwrap_or(false) {
            unhex(body).ok_or_else(|| format!("nothing was written: {path} is said to be hex, but it is not"))?
        } else {
            body.as_bytes().to_vec()
        };
        if fingerprint(&bytes) != want {
            return Err(format!("nothing was written: {path} is not what its fingerprint says; the kept KiCad files are damaged"));
        }
        if files.insert(path.clone(), bytes).is_some() {
            return Err(format!("nothing was written: {path} is kept twice"));
        }
    }
    Ok(files)
}

/// The fingerprints of the files kept in `from`, by file, when it is a kept KiCad project whose
/// files are what their fingerprints say; None when it is not one or its files are damaged.
pub fn kept_fingerprints(from: &Path) -> Option<Fingerprints> {
    let files = read_files(from).ok()?;
    Some(files.into_iter().map(|(path, bytes)| (path, fingerprint(&bytes))).collect())
}

/// Write the files kept in `from` into the new or empty folder `dir`, and give the path of its
/// `.kicad_pro`, or its board when it has no project file.
pub fn unpack(from: &Path, dir: &Path) -> Result<PathBuf, String> {
    let files = read_files(from)?;
    let main = files.keys().find(|p| Path::new(p).extension().is_some_and(|e| e.eq_ignore_ascii_case("kicad_pro")))
        .or_else(|| files.keys().find(|p| Path::new(p).extension().is_some_and(|e| e.eq_ignore_ascii_case("kicad_pcb"))))
        .ok_or_else(|| format!("nothing was written: {} holds no .kicad_pro or .kicad_pcb file", from.display()))?
        .clone();
    match std::fs::read_dir(dir) {
        Ok(mut held) => {
            if held.next().is_some() {
                return Err(format!("nothing was written: {} has files in it; give a new or empty folder", dir.display()));
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("nothing was written: {}: {e}", dir.display())),
    }
    let files: Vec<(PathBuf, Vec<u8>)> = files.into_iter().map(|(p, b)| (PathBuf::from(p), b)).collect();
    write_files(dir, &files)?;
    Ok(dir.join(main))
}

#[cfg(test)]
#[path = "../../tests/common/small.rs"]
mod small;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::import_project;
    use crate::save::save_into;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("coppercraft-kicad-keep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn read_all(dir: &Path) -> BTreeMap<String, Vec<u8>> {
        let (mut open, mut out) = (vec![dir.to_path_buf()], BTreeMap::new());
        while let Some(d) = open.pop() {
            for p in std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() {
                    open.push(p);
                } else {
                    out.insert(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&p).unwrap());
                }
            }
        }
        out
    }

    #[test]
    fn a_packed_project_comes_back_as_it_was() {
        let dir = temp("roundtrip");
        let src = dir.join("project");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        let texts: [(&str, &[u8]); 3] = [
            ("p.kicad_pro", b"{\"meta\":{}}\n"),
            ("sub/note.kicad_sch", b"(kicad_sch)\n"),
            ("blob.bin", &[0xff, 0x00, b'a', 0x80]),
        ];
        let mut read = BTreeMap::new();
        for (name, bytes) in texts {
            std::fs::write(src.join(name), bytes).unwrap();
            read.insert(name.to_string(), fingerprint(bytes));
        }
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        pack(&from, &read, &kept).unwrap();
        let first = std::fs::read(&kept).unwrap();
        let out = dir.join("out");
        let source = unpack(&kept, &out).unwrap();
        assert_eq!(source, out.join("p.kicad_pro"));
        for (name, bytes) in texts {
            assert_eq!(std::fs::read(out.join(name)).unwrap(), bytes);
        }
        let again = dir.join("again");
        pack(&source, &read, &again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), first);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn changed_and_missing_sources_are_refused() {
        let dir = temp("refuse");
        let src = dir.join("project");
        std::fs::create_dir_all(&src).unwrap();
        let (a, b) = (src.join("a.txt"), src.join("b.txt"));
        std::fs::write(&a, "one").unwrap();
        std::fs::write(&b, "two").unwrap();
        let mut read = BTreeMap::new();
        read.insert("a.txt".into(), fingerprint(b"one"));
        read.insert("b.txt".into(), fingerprint(b"two"));
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        std::fs::write(&a, "changed").unwrap();
        let e = pack(&from, &read, &kept).unwrap_err();
        assert!(e.contains("a.txt") && !kept.exists(), "{e}");
        std::fs::write(&a, "one").unwrap();
        std::fs::remove_file(&b).unwrap();
        let e = pack(&from, &read, &kept).unwrap_err();
        assert!(e.contains("b.txt") && !kept.exists(), "{e}");
        std::fs::write(&b, "two").unwrap();
        pack(&from, &read, &kept).unwrap();
        let bad = std::fs::read_to_string(&kept).unwrap().replace(&fingerprint(b"one"), &fingerprint(b"bad"));
        std::fs::write(&kept, bad).unwrap();
        let out = dir.join("out");
        let e = unpack(&kept, &out).unwrap_err();
        assert!(e.contains("a.txt") && !out.exists(), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn changed_sheet_fingerprints_update_the_archive_and_outside_paths_are_refused() {
        let dir = temp("sheet-fingerprints");
        let src = dir.join("project");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        let (pro, sheet): (&[u8], &[u8]) = (b"{\"meta\":{}}\n", b"(kicad_sch)\n");
        std::fs::write(src.join("p.kicad_pro"), pro).unwrap();
        std::fs::write(src.join("sub/sheet.kicad_sch"), sheet).unwrap();
        let mut read = BTreeMap::new();
        read.insert("p.kicad_pro".into(), fingerprint(pro));
        read.insert("sub/sheet.kicad_sch".into(), fingerprint(sheet));
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        pack(&from, &read, &kept).unwrap();
        let first = std::fs::read(&kept).unwrap();
        let first_text = String::from_utf8(first.clone()).unwrap();
        assert!(first_text.contains("sub/sheet.kicad_sch") && first_text.contains(&fingerprint(sheet)), "{first_text}");

        let changed: &[u8] = b"(kicad_sch changed)\n";
        std::fs::write(src.join("sub/sheet.kicad_sch"), changed).unwrap();
        let mut now = read.clone();
        now.insert("sub/sheet.kicad_sch".into(), fingerprint(changed));
        pack(&from, &now, &kept).unwrap();
        let second = std::fs::read(&kept).unwrap();
        let second_text = String::from_utf8(second.clone()).unwrap();
        assert_ne!(first, second);
        assert!(second_text.contains(&fingerprint(changed)) && !second_text.contains(&fingerprint(sheet)), "{second_text}");
        let out = dir.join("out");
        unpack(&kept, &out).unwrap();
        assert_eq!(std::fs::read(out.join("sub/sheet.kicad_sch")).unwrap(), changed);

        let e = pack(&from, &read, &kept).unwrap_err();
        assert!(e.contains("sub/sheet.kicad_sch") && e.contains("nothing was written"), "{e}");
        assert_eq!(std::fs::read(&kept).unwrap(), second, "a refused pack keeps the old archive");

        let external = dir.join("shared/other.kicad_sch");
        std::fs::create_dir_all(external.parent().unwrap()).unwrap();
        let outside: &[u8] = b"(kicad_sch outside)\n";
        std::fs::write(&external, outside).unwrap();
        let mut with_outside = now.clone();
        with_outside.remove("sub/sheet.kicad_sch");
        with_outside.insert(external.to_string_lossy().into_owned(), fingerprint(outside));
        let e = pack(&from, &with_outside, &kept).unwrap_err();
        assert!(e.contains("not a path within the project's folder"), "{e}");
        assert_eq!(std::fs::read(&kept).unwrap(), second, "an outside path keeps the old archive");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_changed_or_added_settings_file_is_refused() {
        let dir = temp("settings");
        let src = dir.join("project");
        std::fs::create_dir_all(&src).unwrap();
        let pro = src.join("p.kicad_pro");
        let set = src.join("p.ccset");
        let pro_bytes = b"{}\n";
        let one = b"{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"p.kicad_pcb\",\"what\":\"mystery\",\"value\":1}\n";
        let two = b"{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"p.kicad_pcb\",\"what\":\"mystery\",\"value\":2}\n";
        std::fs::write(&pro, pro_bytes).unwrap();
        std::fs::write(&set, one).unwrap();
        let mut read = BTreeMap::new();
        read.insert("p.kicad_pro".to_string(), fingerprint(pro_bytes));
        read.insert("p.ccset".to_string(), fingerprint(one));
        let kept = dir.join("kept");
        std::fs::write(&set, two).unwrap();
        let e = pack(&pro, &read, &kept).unwrap_err();
        assert!(e.contains("p.ccset") && !kept.exists(), "{e}");
        std::fs::remove_file(&set).unwrap();
        let e = pack(&pro, &read, &kept).unwrap_err();
        assert!(e.contains("p.ccset") && !kept.exists(), "{e}");
        std::fs::write(&set, one).unwrap();
        pack(&pro, &read, &kept).unwrap();
        let mut bare = BTreeMap::new();
        bare.insert("p.kicad_pro".to_string(), fingerprint(pro_bytes));
        let added = dir.join("added");
        let e = pack(&pro, &bare, &added).unwrap_err();
        assert!(e.contains("p.ccset") && !added.exists(), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paths_outside_the_folder_are_refused() {
        let dir = temp("paths");
        let src = dir.join("project");
        std::fs::create_dir_all(&src).unwrap();
        let from = src.join("p.kicad_pro");
        for name in ["../x", "/abs", "C:\\x", "."] {
            let mut read = BTreeMap::new();
            read.insert(name.to_string(), fingerprint(b"x"));
            let kept = dir.join("kept");
            let e = pack(&from, &read, &kept).unwrap_err();
            assert!(e.contains(name) && !kept.exists(), "{e}");
            let line = serde_json::json!({ "path": name, "fingerprint": fingerprint(b"x"), "text": "x" });
            let text = format!("{{\"format\":\"cckicad 1\"}}\n{}\n", serde_json::to_string(&line).unwrap());
            std::fs::write(&kept, text).unwrap();
            let out = dir.join("out");
            let e = unpack(&kept, &out).unwrap_err();
            assert!(e.contains(name) && !out.exists(), "{e}");
            std::fs::remove_file(&kept).unwrap();
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_projects_own_files_are_kept() {
        let dir = temp("own");
        let src = dir.join("project");
        for inner in [".git", "gerbers", "sheets"] {
            std::fs::create_dir_all(src.join(inner)).unwrap();
        }
        std::fs::write(src.join(".git/config"), "git").unwrap();
        std::fs::write(src.join("gerbers/a.gbr"), "gerber").unwrap();
        std::fs::write(src.join("model.step"), vec![b'x'; 1 << 20]).unwrap();
        let texts: [(&str, &[u8]); 4] = [
            ("p.kicad_pro", b"{\"meta\":{}}\n"),
            ("sheets/note.kicad_sch", b"(kicad_sch)\n"),
            ("p.kicad_dru", b"(drc)\n"),
            ("sym-lib-table", b"(sym_lib_table)\n"),
        ];
        let mut read = BTreeMap::new();
        for (name, bytes) in texts {
            std::fs::write(src.join(name), bytes).unwrap();
            read.insert(name.to_string(), fingerprint(bytes));
        }
        std::fs::write(src.join("p.kicad_prl"), "{}").unwrap();
        std::fs::write(src.join("fp-lib-table"), "()").unwrap();
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        pack(&from, &read, &kept).unwrap();
        let out = dir.join("out");
        unpack(&kept, &out).unwrap();
        let kept_bytes = read_all(&out);
        let names: BTreeSet<&str> = kept_bytes.keys().map(String::as_str).collect();
        let want: BTreeSet<&str> = ["fp-lib-table", "p.kicad_dru", "p.kicad_prl", "p.kicad_pro", "sheets/note.kicad_sch", "sym-lib-table"].into_iter().collect();
        assert_eq!(names, want);
        for (name, bytes) in texts {
            assert_eq!(kept_bytes[name], bytes);
        }
        let again = dir.join("again");
        pack(&from, &read, &again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&kept).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nested_local_libraries_are_kept() {
        let dir = temp("nested-libs");
        let src = dir.join("project");
        std::fs::create_dir_all(src.join("libs/nested.pretty/parts")).unwrap();
        std::fs::create_dir_all(src.join("libs/symbols")).unwrap();
        let texts: [(&str, &[u8]); 5] = [
            ("p.kicad_pro", b"{}\n"),
            ("fp-lib-table", b"(fp_lib_table\n  (version 7)\n  (lib (name \"nested\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/nested.pretty\")(options \"\")(descr \"\"))\n  (lib (name \"linked\")(type \"KiCad\")(uri \"${KIPRJMOD}/linked/linked.pretty\")(options \"\")(descr \"\"))\n)\n"),
            ("sym-lib-table", b"(sym_lib_table\n  (version 7)\n  (lib (name \"nested\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/symbols/nested.kicad_sym\")(options \"\")(descr \"\"))\n)\n"),
            ("libs/nested.pretty/parts/part.kicad_mod", b"(footprint \"part\" (layer \"F.Cu\"))\n"),
            ("libs/symbols/nested.kicad_sym", b"(kicad_symbol_lib)\n"),
        ];
        let mut read = BTreeMap::new();
        for (name, bytes) in texts {
            std::fs::write(src.join(name), bytes).unwrap();
            if matches!(name, "p.kicad_pro" | "fp-lib-table" | "sym-lib-table") {
                read.insert(name.to_string(), fingerprint(bytes));
            }
        }
        std::fs::write(src.join("libs/nested.pretty/parts/notes.txt"), "not a part\n").unwrap();
        std::fs::write(src.join("libs/symbols/notes.txt"), "not a symbol\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = dir.join("outside");
            std::fs::create_dir_all(outside.join("linked.pretty/parts")).unwrap();
            std::fs::write(outside.join("hidden.kicad_mod"), "private\n").unwrap();
            std::fs::write(outside.join("linked.pretty/parts/other.kicad_mod"), "private\n").unwrap();
            symlink(&outside, src.join("linked")).unwrap();
            symlink(outside.join("hidden.kicad_mod"), src.join("libs/nested.pretty/parts/link.kicad_mod")).unwrap();
            symlink(outside.join("linked.pretty/parts"), src.join("libs/nested.pretty/parts/linked")).unwrap();
        }
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        pack(&from, &read, &kept).unwrap();
        let out = dir.join("out");
        unpack(&kept, &out).unwrap();
        let got = read_all(&out);
        let names: BTreeSet<&str> = got.keys().map(String::as_str).collect();
        let want: BTreeSet<&str> = texts.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, want);
        for (name, bytes) in texts {
            assert_eq!(got.get(name).map(Vec::as_slice), Some(bytes), "{name}");
        }
        let again = dir.join("again");
        pack(&from, &read, &again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&kept).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn linked_tables_refuse_an_incomplete_archive() {
        use std::os::unix::fs::symlink;
        for table in ["sym-lib-table", "fp-lib-table", "design-block-lib-table"] {
            let dir = temp(&format!("linked-table-{table}"));
            let src = dir.join("project");
            std::fs::create_dir_all(&src).unwrap();
            let (pro, table_text): (&[u8], &[u8]) = (b"{}\n", b"(library_table)\n");
            std::fs::write(src.join("p.kicad_pro"), pro).unwrap();
            let outside = dir.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let real = outside.join(table);
            std::fs::write(&real, table_text).unwrap();
            symlink(&real, src.join(table)).unwrap();
            let mut read = BTreeMap::new();
            read.insert("p.kicad_pro".to_string(), fingerprint(pro));
            let kept = dir.join("kept");
            std::fs::write(&kept, b"old\n").unwrap();
            let e = pack(&src.join("p.kicad_pro"), &read, &kept).unwrap_err();
            assert!(e.starts_with("nothing was written") && e.contains(table) && e.contains("link"), "{table}: {e}");
            assert_eq!(std::fs::read(&kept).unwrap(), b"old\n", "{table}: an incomplete archive was written");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn local_design_blocks_are_kept() {
        let dir = temp("design-blocks");
        let src = dir.join("project");
        std::fs::create_dir_all(src.join("libs/blocks.kicad_blocks/amp.kicad_block")).unwrap();
        std::fs::create_dir_all(src.join("libs/blocks.kicad_blocks/sym.kicad_block")).unwrap();
        std::fs::create_dir_all(src.join("libs/other.kicad_blocks/other.kicad_block")).unwrap();
        std::fs::create_dir_all(dir.join("outside.kicad_blocks/far.kicad_block")).unwrap();
        let texts: [(&str, &[u8]); 6] = [
            ("p.kicad_pro", b"{}\n"),
            ("design-block-lib-table", b"(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\"))\n  (lib (name \"linked\")(type \"KiCad\")(uri \"${KIPRJMOD}/linked/linked.kicad_blocks\")(options \"\")(descr \"\"))\n  (lib (name \"outside\")(type \"KiCad\")(uri \"${KIPRJMOD}/../outside.kicad_blocks\")(options \"\")(descr \"\"))\n)\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch", b"(kicad_sch)\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_pcb", b"(kicad_pcb)\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.json", b"{}\n"),
            ("libs/blocks.kicad_blocks/sym.kicad_block/sym.kicad_sch", b"(kicad_sch sym)\n"),
        ];
        let mut read = BTreeMap::new();
        for (name, bytes) in texts {
            std::fs::write(src.join(name), bytes).unwrap();
            if matches!(name, "p.kicad_pro" | "design-block-lib-table") {
                read.insert(name.to_string(), fingerprint(bytes));
            }
        }
        std::fs::write(src.join("libs/blocks.kicad_blocks/notes.txt"), "not a block\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/adjacent.json"), "unrelated\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/adjacent.kicad_sch"), "unrelated\n").unwrap();
        std::fs::create_dir_all(src.join("libs/blocks.kicad_blocks/sibling")).unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/sibling/notes.json"), "unrelated\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/amp.kicad_block/notes.txt"), "not a block\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/amp.kicad_block/notes.json"), "private notes\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/amp.kicad_block/amp.private.json"), "private notes\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/amp.kicad_block/other.kicad_sch"), "unrelated\n").unwrap();
        std::fs::write(src.join("libs/blocks.kicad_blocks/amp.kicad_block/other.kicad_pcb"), "unrelated\n").unwrap();
        std::fs::write(src.join("libs/other.kicad_blocks/other.kicad_block/other.kicad_sch"), "unreferenced\n").unwrap();
        std::fs::write(dir.join("outside.kicad_blocks/far.kicad_block/far.kicad_sch"), "outside\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let hidden = dir.join("hidden");
            std::fs::create_dir_all(hidden.join("linked.kicad_blocks/linked.kicad_block")).unwrap();
            std::fs::write(hidden.join("linked.kicad_blocks/linked.kicad_block/linked.kicad_sch"), "private\n").unwrap();
            std::fs::write(hidden.join("private.json"), "private\n").unwrap();
            std::fs::write(hidden.join("private.kicad_pcb"), "private\n").unwrap();
            symlink(hidden.join("private.json"), src.join("libs/blocks.kicad_blocks/sym.kicad_block/sym.json")).unwrap();
            symlink(hidden.join("private.kicad_pcb"), src.join("libs/blocks.kicad_blocks/sym.kicad_block/sym.kicad_pcb")).unwrap();
            symlink(&hidden, src.join("linked")).unwrap();
            symlink(hidden.join("linked.kicad_blocks/linked.kicad_block"), src.join("libs/blocks.kicad_blocks/alias.kicad_block")).unwrap();
            symlink(hidden.join("linked.kicad_blocks/linked.kicad_block/linked.kicad_sch"), src.join("libs/blocks.kicad_blocks/amp.kicad_block/link.kicad_sch")).unwrap();
            symlink(hidden.join("missing.kicad_sch"), src.join("libs/blocks.kicad_blocks/amp.kicad_block/broken.kicad_sch")).unwrap();
            symlink(hidden.join("missing.kicad_block"), src.join("libs/blocks.kicad_blocks/broken.kicad_block")).unwrap();
        }
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        pack(&from, &read, &kept).unwrap();
        let out = dir.join("out");
        unpack(&kept, &out).unwrap();
        let got = read_all(&out);
        let names: BTreeSet<&str> = got.keys().map(String::as_str).collect();
        let want: BTreeSet<&str> = texts.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, want);
        for (name, bytes) in texts {
            assert_eq!(got.get(name).map(Vec::as_slice), Some(bytes), "{name}");
        }
        let again = dir.join("again");
        pack(&from, &read, &again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&kept).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn design_block_copy_and_pack_roundtrip_skip_unrelated_files() {
        let dir = temp("design-block-roundtrip");
        let from = super::small::project(&dir);
        let root = from.parent().unwrap();
        let table = b"(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\"))\n  (lib (name \"sub\")(type \"KiCad\")(uri \"${KIPRJMOD}/private\")(options \"\")(descr \"\"))\n)\n";
        std::fs::write(root.join("design-block-lib-table"), table).unwrap();
        let put = |name: &str, bytes: &[u8]| {
            let at = root.join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        };
        let texts: [(&str, &[u8]); 4] = [
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch", b"(kicad_sch)\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_pcb", b"(kicad_pcb)\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.json", b"{\"description\":\"amp\"}\n"),
            ("libs/blocks.kicad_blocks/sym.kicad_block/sym.kicad_sch", b"(kicad_sch sym)\n"),
        ];
        for (name, bytes) in texts {
            put(name, bytes);
        }
        let unrelated: [(&str, &[u8]); 8] = [
            ("libs/blocks.kicad_blocks/notes.txt", b"not a block\n"),
            ("libs/blocks.kicad_blocks/adjacent.json", b"{}\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/notes.json", b"private notes\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.private.json", b"private notes\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/other.kicad_sch", b"(kicad_sch other)\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/other.kicad_pcb", b"(kicad_pcb other)\n"),
            ("private/notes.json", b"private\n"),
            ("private/amp.kicad_block/amp.kicad_sch", b"not in a block library\n"),
        ];
        for (name, bytes) in unrelated {
            put(name, bytes);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = dir.join("outside");
            std::fs::create_dir_all(outside.join("linked.kicad_block")).unwrap();
            std::fs::write(outside.join("private.json"), "private\n").unwrap();
            std::fs::write(outside.join("private.kicad_pcb"), "private\n").unwrap();
            std::fs::write(outside.join("linked.kicad_block/linked.kicad_sch"), "private\n").unwrap();
            symlink(outside.join("private.json"), root.join("libs/blocks.kicad_blocks/sym.kicad_block/sym.json")).unwrap();
            symlink(outside.join("private.kicad_pcb"), root.join("libs/blocks.kicad_blocks/sym.kicad_block/sym.kicad_pcb")).unwrap();
            symlink(outside.join("linked.kicad_block"), root.join("libs/blocks.kicad_blocks/alias.kicad_block")).unwrap();
            symlink(outside.join("linked.kicad_block/linked.kicad_sch"), root.join("libs/blocks.kicad_blocks/amp.kicad_block/link.kicad_sch")).unwrap();
        }
        let expected: BTreeSet<&str> = [
            "fp-lib-table",
            "own.pretty/one.kicad_mod",
            "small.kicad_dru",
            "small.kicad_pcb",
            "small.kicad_pro",
            "small.kicad_sch",
            "sub/below.kicad_sch",
            "design-block-lib-table",
            "libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch",
            "libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_pcb",
            "libs/blocks.kicad_blocks/amp.kicad_block/amp.json",
            "libs/blocks.kicad_blocks/sym.kicad_block/sym.kicad_sch",
        ]
        .into_iter()
        .collect();
        let bytes: BTreeMap<&str, Vec<u8>> = expected.iter().map(|name| (*name, std::fs::read(root.join(*name)).unwrap())).collect();
        let i = import_project(&from).unwrap();
        let one = dir.join("one");
        save_into(&i.project, &from, &i.read, &one).unwrap();
        let copied = read_all(&one);
        assert_eq!(copied.keys().map(String::as_str).collect::<BTreeSet<_>>(), expected);
        for (name, want) in &bytes {
            assert_eq!(copied.get(*name), Some(want), "{name}");
        }
        let kept = dir.join("kept");
        pack(&from, &i.read, &kept).unwrap();
        let unpacked = dir.join("unpacked");
        let source = unpack(&kept, &unpacked).unwrap();
        let got = read_all(&unpacked);
        assert_eq!(got.keys().map(String::as_str).collect::<BTreeSet<_>>(), expected);
        for (name, want) in &bytes {
            assert_eq!(got.get(*name), Some(want), "{name}");
        }
        let two = dir.join("two");
        save_into(&i.project, &source, &i.read, &two).unwrap();
        assert_eq!(read_all(&two), copied);
        let again = dir.join("again.cckicad");
        pack(&source, &i.read, &again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&kept).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unrelated_files_and_project_folder_uris_are_not_design_blocks() {
        let dir = temp("design-block-unrelated");
        let src = dir.join("project");
        std::fs::create_dir_all(src.join("root.kicad_block")).unwrap();
        std::fs::create_dir_all(src.join("sub/amp.kicad_block")).unwrap();
        let texts: [(&str, &[u8]); 2] = [
            ("p.kicad_pro", b"{}\n"),
            ("design-block-lib-table", b"(design_block_lib_table\n  (version 7)\n  (lib (name \"project\")(type \"KiCad\")(uri \"${KIPRJMOD}\")(options \"\")(descr \"\"))\n  (lib (name \"sub\")(type \"KiCad\")(uri \"${KIPRJMOD}/sub\")(options \"\")(descr \"\"))\n)\n"),
        ];
        let mut read = BTreeMap::new();
        for (name, bytes) in texts {
            std::fs::write(src.join(name), bytes).unwrap();
            read.insert(name.to_string(), fingerprint(bytes));
        }
        std::fs::write(src.join("unrelated.json"), "{}\n").unwrap();
        std::fs::write(src.join("unrelated.kicad_sch"), "(kicad_sch)\n").unwrap();
        std::fs::write(src.join("unrelated.kicad_pcb"), "(kicad_pcb)\n").unwrap();
        std::fs::write(src.join("root.kicad_block/root.kicad_sch"), "unrelated\n").unwrap();
        std::fs::write(src.join("sub/notes.json"), "{}\n").unwrap();
        std::fs::write(src.join("sub/notes.kicad_sch"), "(kicad_sch)\n").unwrap();
        std::fs::write(src.join("sub/amp.kicad_block/amp.kicad_sch"), "unrelated\n").unwrap();
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        pack(&from, &read, &kept).unwrap();
        let out = dir.join("out");
        unpack(&kept, &out).unwrap();
        let got = read_all(&out);
        let names: BTreeSet<&str> = got.keys().map(String::as_str).collect();
        let want: BTreeSet<&str> = texts.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, want);
        for (name, bytes) in texts {
            assert_eq!(got.get(name).map(Vec::as_slice), Some(bytes), "{name}");
        }
        let again = dir.join("again");
        pack(&from, &read, &again).unwrap();
        assert_eq!(std::fs::read(&again).unwrap(), std::fs::read(&kept).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn non_utf8_paths_are_refused_as_kept_paths() {
        #[cfg(unix)]
        let name = {
            use std::ffi::OsString;
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(vec![b'p', 0xff])
        };
        #[cfg(windows)]
        let name = {
            use std::ffi::OsString;
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0xD800])
        };
        let path = Path::new(&name);
        assert!(path.to_str().is_none());
        let e = relative(path).unwrap_err();
        assert!(e.starts_with("nothing was written") && e.contains("not UTF-8") && e.contains("rename it"), "{e}");
    }

    #[cfg(unix)]
    #[test]
    fn colliding_lossy_library_filenames_are_refused_or_kept_faithfully() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let dir = temp("lossy-library");
        let src = dir.join("project");
        let lib = src.join("libs/nonutf8.pretty");
        let first_name = OsString::from_vec(b"part\xff.kicad_mod".to_vec());
        let second_name = OsString::from_vec(b"part\xfe.kicad_mod".to_vec());
        let first_bytes = b"(footprint \"first\")\n";
        let second_bytes = b"(footprint \"second\")\n";
        let setup = std::fs::create_dir_all(&lib)
            .and_then(|()| std::fs::write(lib.join(&first_name), first_bytes))
            .and_then(|()| std::fs::write(lib.join(&second_name), second_bytes));
        if let Err(e) = setup {
            // APFS on macOS refuses names that are not UTF-8 text with EILSEQ; Linux filesystems accept them.
            #[cfg(target_vendor = "apple")]
            if e.raw_os_error() == Some(libc::EILSEQ) {
                let _ = std::fs::remove_dir_all(&dir);
                coppercraft_skips::skip("colliding_lossy_library_filenames_are_refused_or_kept_faithfully", "a filesystem that accepts non-UTF-8 file names");
                return;
            }
            panic!("creating non-UTF-8 library fixture in {}: {e}", lib.display());
        }
        let table = b"(fp_lib_table\n  (version 7)\n  (lib (name \"nonutf8\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/nonutf8.pretty\")(options \"\")(descr \"\"))\n)\n";
        let pro = b"{}\n";
        std::fs::write(src.join("p.kicad_pro"), pro).unwrap();
        std::fs::write(src.join("fp-lib-table"), table).unwrap();
        let mut read = BTreeMap::new();
        read.insert("p.kicad_pro".into(), fingerprint(pro));
        read.insert("fp-lib-table".into(), fingerprint(table));
        let from = src.join("p.kicad_pro");
        let kept = dir.join("kept");
        let out = dir.join("out");
        match pack(&from, &read, &kept) {
            Err(e) => {
                assert!(e.starts_with("nothing was written"), "{e}");
                assert!(!kept.exists());
                std::fs::write(&kept, b"old\n").unwrap();
                let e = pack(&from, &read, &kept).unwrap_err();
                assert!(e.starts_with("nothing was written"), "{e}");
                assert_eq!(std::fs::read(&kept).unwrap(), b"old\n");
            }
            Ok(()) => {
                unpack(&kept, &out).unwrap();
                let mut payloads = Vec::new();
                let mut open = vec![out.clone()];
                while let Some(d) = open.pop() {
                    for entry in std::fs::read_dir(&d).unwrap() {
                        let p = entry.unwrap().path();
                        if p.is_dir() {
                            open.push(p);
                        } else {
                            payloads.push(std::fs::read(&p).unwrap());
                        }
                    }
                }
                assert!(payloads.iter().any(|b| b.as_slice() == first_bytes), "first library file was lost: {payloads:?}");
                assert!(payloads.iter().any(|b| b.as_slice() == second_bytes), "second library file was lost: {payloads:?}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_design_block_names_copy_exactly_and_are_refused_by_pack() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let dir = temp("lossy-design-block");
        let from = super::small::project(&dir);
        let src = from.parent().unwrap();
        let table = b"(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\"))\n)\n";
        std::fs::write(src.join("design-block-lib-table"), table).unwrap();
        let lib = src.join("libs/blocks.kicad_blocks");
        let mut made = BTreeMap::new();
        for (slug, body) in [(b"part\xff".to_vec(), &b"(kicad_sch first)\n"[..]), (b"part\xfe".to_vec(), &b"(kicad_sch second)\n"[..])] {
            let slug = OsString::from_vec(slug);
            let block = lib.join(Path::new(&slug).with_extension("kicad_block"));
            let file = block.join(Path::new(&slug).with_extension("kicad_sch"));
            let setup = std::fs::create_dir_all(&block).and_then(|()| std::fs::write(&file, body));
            if let Err(e) = setup {
                // APFS on macOS refuses names that are not UTF-8 text with EILSEQ; Linux filesystems accept them.
                #[cfg(target_vendor = "apple")]
                if e.raw_os_error() == Some(libc::EILSEQ) {
                    let _ = std::fs::remove_dir_all(&dir);
                    coppercraft_skips::skip("non_utf8_design_block_names_copy_exactly_and_are_refused_by_pack", "a filesystem that accepts non-UTF-8 file names");
                    return;
                }
                panic!("creating non-UTF-8 design block fixture in {}: {e}", lib.display());
            }
            made.insert(file, body.to_vec());
        }
        let i = import_project(&from).unwrap();
        let out = dir.join("out");
        save_into(&i.project, &from, &i.read, &out).unwrap();
        for (file, body) in &made {
            let rel = file.strip_prefix(src).unwrap();
            assert_eq!(std::fs::read(out.join(rel)).unwrap(), body.as_slice());
        }
        let kept = dir.join("kept");
        std::fs::write(&kept, b"old\n").unwrap();
        let e = pack(&from, &i.read, &kept).unwrap_err();
        assert!(e.starts_with("nothing was written") && e.contains("not UTF-8"), "{e}");
        assert_eq!(std::fs::read(&kept).unwrap(), b"old\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_unpack_leaves_nothing_behind() {
        let dir = temp("part");
        std::fs::create_dir_all(&dir).unwrap();
        let kept = dir.join("kept");
        let files: [(&str, &[u8]); 3] = [("a", b"one"), ("a/b", b"two"), ("p.kicad_pro", b"{}\n")];
        let mut text = format!("{{\"format\":\"{FORMAT}\"}}\n");
        for (path, bytes) in files {
            let line = json!({ "path": path, "fingerprint": fingerprint(bytes), "text": std::str::from_utf8(bytes).unwrap() });
            text.push_str(&serde_json::to_string(&line).unwrap());
            text.push('\n');
        }
        std::fs::write(&kept, text).unwrap();
        let out = dir.join("out");
        let e = unpack(&kept, &out).unwrap_err();
        assert!(e.contains("nothing was written"), "{e}");
        assert!(!out.exists());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, [std::ffi::OsString::from("kept")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_newer_format_is_refused() {
        let dir = temp("newer");
        std::fs::create_dir_all(&dir).unwrap();
        let kept = dir.join("kept");
        std::fs::write(&kept, "{\"format\":\"cckicad 2\"}\n").unwrap();
        let out = dir.join("out");
        let e = unpack(&kept, &out).unwrap_err();
        assert!(e.contains("newer") && e.contains("cckicad 2") && !out.exists(), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn packing_twice_gives_the_same_bytes() {
        let dir = temp("same");
        let src = dir.join("project");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), "one\n").unwrap();
        std::fs::write(src.join("b.bin"), [0, 1, 2]).unwrap();
        let mut read = BTreeMap::new();
        read.insert("b.bin".into(), fingerprint(&[0, 1, 2]));
        read.insert("a.txt".into(), fingerprint(b"one\n"));
        let from = src.join("p.kicad_pro");
        let (one, two) = (dir.join("one.cckicad"), dir.join("two.cckicad"));
        pack(&from, &read, &one).unwrap();
        pack(&from, &read, &two).unwrap();
        assert_eq!(std::fs::read(&one).unwrap(), std::fs::read(&two).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_unpacked_project_is_the_same() {
        let dir = temp("save");
        let from = super::small::project(&dir);
        let i = import_project(&from).unwrap();
        let kept = dir.join("kept");
        pack(&from, &i.read, &kept).unwrap();
        let source = unpack(&kept, &dir.join("unpacked")).unwrap();
        let one = dir.join("one");
        let two = dir.join("two");
        save_into(&i.project, &from, &i.read, &one).unwrap();
        save_into(&i.project, &source, &i.read, &two).unwrap();
        assert_eq!(read_all(&one), read_all(&two));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
