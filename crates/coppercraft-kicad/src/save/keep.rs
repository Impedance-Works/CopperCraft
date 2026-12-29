//! Keeping the text of a KiCad project's files in one file, so an export can still compare with
//! the originals when the KiCad files are gone.

use super::done_since;
use super::files::{named, write_files};
use crate::project::Fingerprints;
use coppercraft_model::altium_link::fingerprint;
use coppercraft_model::file::write_atomic;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const FORMAT: &str = "cckicad 1";

/// `path` as kept in the file: relative, with `/` between folders, and no way out of the folder.
fn relative(path: &str) -> Result<String, String> {
    let shown = path;
    let path = path.replace('\\', "/");
    let bytes = path.as_bytes();
    let drive = bytes.len() > 1 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let bad = path.is_empty() || path.starts_with('/') || drive || path.split('/').any(|c| c.is_empty() || c == ".." || c == ".");
    if bad {
        return Err(format!("nothing was written: `{shown}` is not a path within the project's folder; only relative paths with no `..` or `.` are kept"));
    }
    Ok(path)
}

/// The folder of the KiCad project `source`.
fn root_of(source: &Path) -> Result<PathBuf, String> {
    let (pcb, ..) = crate::project::files(source)?;
    Ok(std::path::absolute(&pcb).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default())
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

/// Add the project's own files that are directly in `root`.
fn beside(root: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    const EXTENSIONS: [&str; 4] = ["kicad_pro", "kicad_dru", "kicad_wks", "kicad_prl"];
    const NAMES: [&str; 2] = ["sym-lib-table", "fp-lib-table"];
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("nothing was written: {}: {e}", root.display())),
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().map_err(|e| format!("nothing was written: {}: {e}", entry.path().display()))?;
        if !(kind.is_file() || (kind.is_symlink() && entry.path().is_file())) {
            continue;
        }
        let extension = Path::new(&name).extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|k| e.eq_ignore_ascii_case(k)));
        if extension || NAMES.iter().any(|k| name.as_str() == *k) {
            held.insert(relative(&name)?);
        }
    }
    Ok(())
}

/// Add the symbol and footprint libraries within `root` that the project's library tables name.
fn libraries(root: &Path, held: &mut BTreeSet<String>) -> Result<(), String> {
    let tables: Vec<String> = ["sym-lib-table", "fp-lib-table"].iter().filter_map(|t| std::fs::read(root.join(t)).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).collect();
    for lib in named(&tables, root).0 {
        let mut files = vec![lib.clone()];
        if root.join(&lib).is_dir() {
            let entries = std::fs::read_dir(root.join(&lib)).map_err(|e| format!("nothing was written: {}: {e}", root.join(&lib).display()))?;
            files = entries.flatten().map(|f| lib.join(f.file_name())).collect();
        }
        for f in files.iter().filter(|f| f.extension().is_some_and(|e| e == "kicad_mod" || e == "kicad_sym") && root.join(f).is_file()) {
            held.insert(relative(&f.to_string_lossy())?);
        }
    }
    Ok(())
}

/// Keep the files of the KiCad project `source`, as `read` has them, in the one file `to`.
pub fn pack(source: &Path, read: &Fingerprints, to: &Path) -> Result<(), String> {
    let root = root_of(source)?;
    let mut expected: BTreeMap<String, String> = BTreeMap::new();
    for (path, hash) in read {
        let name = relative(path)?;
        if expected.insert(name, hash.clone()).is_some() {
            return Err(format!("nothing was written: `{path}` names a file twice"));
        }
    }
    let mut paths: BTreeSet<String> = expected.keys().cloned().collect();
    beside(&root, &mut paths)?;
    libraries(&root, &mut paths)?;
    let to_abs = std::path::absolute(to).ok();
    let mut files: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let (mut changed, mut gone) = (vec![], vec![]);
    for path in paths {
        let from = root.join(&path);
        if to_abs.as_ref().is_some_and(|t| std::path::absolute(&from).ok().as_ref() == Some(t)) {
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
        if let Some(want) = expected.get(&path) && want != &hash {
            changed.push(path);
            continue;
        }
        files.insert(path, (hash, bytes));
    }
    if !changed.is_empty() || !gone.is_empty() {
        return Err(done_since(&changed, &gone, &[]));
    }
    let mut text = format!("{{\"format\":\"{FORMAT}\"}}\n");
    for (path, (hash, bytes)) in &files {
        let line = match std::str::from_utf8(bytes) {
            Ok(body) => json!({ "path": path, "fingerprint": hash, "text": body }),
            Err(_) => json!({ "path": path, "fingerprint": hash, "hex": true, "text": hex(bytes) }),
        };
        text.push_str(&serde_json::to_string(&line).map_err(|e| format!("nothing was written: {e}"))?);
        text.push('\n');
    }
    write_atomic(to, text.as_bytes()).map_err(|e| format!("nothing was written: {}: {e}", to.display()))
}

/// Write the files kept in `from` into the new or empty folder `dir`, and give the path of its
/// `.kicad_pro`, or its board when it has no project file.
pub fn unpack(from: &Path, dir: &Path) -> Result<PathBuf, String> {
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
        let path = relative(path)?;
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
