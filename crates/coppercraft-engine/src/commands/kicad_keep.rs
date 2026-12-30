//! Keeping the KiCad files of a project with its `.ccprj`, so an export can still start from them.

use crate::Session;
use coppercraft_kicad::project::Fingerprints;
use coppercraft_kicad::save::settings_of;
use coppercraft_model::KicadLink;
use coppercraft_model::altium_link::fingerprint;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn kept_path(s: &Session) -> Option<PathBuf> {
    s.path.as_deref().and_then(coppercraft_model::file::kept_kicad_path)
}

fn new_or_empty(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut held) => held.next().is_none(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn temp_dir() -> Option<PathBuf> {
    loop {
        let path = std::env::temp_dir().join(format!("coppercraft-kicad-originals-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        match std::fs::create_dir(&path) {
            Ok(()) => return Some(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
}

/// The originals an export starts from, unpacked into a temporary folder when they are kept.
pub(crate) struct Originals {
    pub(crate) source: PathBuf,
    pub(crate) read: Fingerprints,
    temp: Option<PathBuf>,
}

impl Drop for Originals {
    fn drop(&mut self) {
        if let Some(dir) = &self.temp {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// The name of the settings sidecar beside the project file of `link`.
fn sidecar(link: &KicadLink) -> Result<String, String> {
    settings_of(&link.path).file_name().and_then(|n| n.to_str()).map(str::to_string)
        .ok_or_else(|| format!("{} has no file name, so its settings file cannot be found", link.path.display()))
}

/// The fingerprints of the linked files and the settings sidecar as they were when the project
/// was read; the sidecar is there only when it was.
fn expected(link: &KicadLink) -> Result<Fingerprints, String> {
    let mut files = link.files.clone();
    if let Some(print) = &link.settings {
        files.insert(sidecar(link)?, print.clone());
    }
    Ok(files)
}

/// The fingerprints of the linked files and the settings sidecar as they are now, refused when
/// any linked file or the sidecar is not what the project was read with.
fn actual(link: &KicadLink) -> Result<Fingerprints, String> {
    let changed = link.differs(&link.path);
    let mut problems = Vec::new();
    if !changed.changed.is_empty() {
        problems.push(format!("{} changed", changed.changed.join(", ")));
    }
    if !changed.missing.is_empty() {
        problems.push(format!("{} not there", changed.missing.join(", ")));
    }
    let path = settings_of(&link.path);
    let name = sidecar(link)?;
    let now = match std::fs::read(&path) {
        Ok(bytes) => Some(fingerprint(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("the KiCad settings file {name} could not be read ({e}): check that you can read it, or import the project again (project.import_kicad)")),
    };
    if now != link.settings {
        let what = match (&link.settings, &now) {
            (Some(_), None) => "is gone",
            (None, Some(_)) => "is new",
            _ => "was changed",
        };
        problems.push(format!("{name} {what}"));
    }
    if !problems.is_empty() {
        return Err(format!("the KiCad files are not as they were when the project was read: {}; import the project again (project.import_kicad), or export.kicad will write new KiCad files", problems.join(", ")));
    }
    let mut files = link.files.clone();
    if let Some(print) = now {
        files.insert(name, print);
    }
    Ok(files)
}

/// The original files for an export into `dir`: unchanged originals, else the kept ones, when
/// `dir` is new or empty.
pub(crate) fn originals(s: &Session, dir: &Path) -> Result<Option<Originals>, String> {
    if !new_or_empty(dir) {
        return Ok(None);
    }
    let Some(link) = s.project.kicad.as_ref() else {
        return Ok(None);
    };
    let why = match actual(link) {
        Ok(_) => return Ok(Some(Originals { source: link.path.clone(), read: link.files.clone(), temp: None })),
        Err(why) => why,
    };
    let Some(kept) = kept_path(s).filter(|p| p.is_file()) else {
        return Err(format!("{why}; no kept KiCad files are beside the project to fall back on"));
    };
    if !holds(&kept, link) {
        return Err(format!("{why}; the kept KiCad files beside this project are out of date or damaged, so an export to KiCad will be written new"));
    }
    let temp = temp_dir().ok_or_else(|| "the kept KiCad files could not be unpacked: no temporary folder could be made".to_string())?;
    match coppercraft_kicad::save::unpack(&kept, &temp) {
        Ok(source) => Ok(Some(Originals { source, read: link.files.clone(), temp: Some(temp) })),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&temp);
            Err(e)
        }
    }
}

/// Whether an archived file that was not read into the link is a project file that has since gone:
/// a sheet or board outside a design block, or this project's `.kicad_dru` once its board is read.
fn stale_member(file: &str, link: &KicadLink, files: &Fingerprints) -> bool {
    if files.contains_key(file) {
        return false;
    }
    let path = Path::new(file);
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false; };
    let in_block = path.components().rev().skip(1).any(|part| part.as_os_str().to_string_lossy().to_ascii_lowercase().ends_with(".kicad_block"));
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let stem = link.path.file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty());
    match ext.as_str() {
        "kicad_sch" | "kicad_pcb" => !in_block,
        "kicad_dru" => stem.is_some_and(|s| {
            let board = format!("{s}.kicad_pcb");
            name == format!("{s}.kicad_dru") && link.files.keys().any(|f| Path::new(f.as_str()).file_name().and_then(|n| n.to_str()) == Some(board.as_str()))
        }),
        _ => false,
    }
}

fn holds(path: &Path, link: &KicadLink) -> bool {
    let Some(held) = coppercraft_kicad::save::kept_fingerprints(path) else { return false; };
    let Ok(files) = expected(link) else { return false; };
    let Ok(name) = sidecar(link) else { return false; };
    if !files.iter().all(|(file, print)| held.get(file) == Some(print))
        || (link.settings.is_none() && held.contains_key(&name))
        || held.keys().any(|file| stale_member(file, link, &files))
    {
        return false;
    }
    if !link.path.is_file() || link.path.parent().is_none_or(|p| !p.is_dir()) {
        return true;
    }
    if !link.differs(&link.path).is_empty() {
        return true;
    }
    coppercraft_kicad::save::manifest(&link.path, &files).is_ok_and(|source| source == held)
}

fn not_refreshed(to: &Path, why: String) -> String {
    if to.is_file() {
        format!("the kept KiCad files beside this project are out of date and could not be refreshed ({why}): the old copy is kept, and an export to KiCad will be written new; save again once the KiCad files can be read, or import the project again (project.import_kicad)")
    } else {
        format!("the KiCad files were not kept with this project ({why}): an export to KiCad will be written new")
    }
}

/// Keep the KiCad files beside the project's `.ccprj`, and say what was not kept when none could be.
pub(crate) fn keep(s: &Session) -> Option<String> {
    let to = kept_path(s)?;
    let link = s.project.kicad.as_ref()?;
    match actual(link) {
        Ok(files) => match coppercraft_kicad::save::pack_if_changed(&link.path, &files, &to) {
            Ok(_) => None,
            Err(why) => Some(not_refreshed(&to, why)),
        },
        Err(_) if holds(&to, link) => None,
        Err(why) => Some(not_refreshed(&to, why)),
    }
}

/// Keep or bring along the kept KiCad files after a save, and tell what could not be kept.
pub(crate) fn after_save(s: &Session, from: Option<&Path>, out: &mut Value) {
    if s.project.kicad.is_some() {
        if let Some((old, new)) = from
            .and_then(coppercraft_model::file::kept_kicad_path)
            .zip(s.path.as_deref().and_then(coppercraft_model::file::kept_kicad_path))
        {
            if old.is_file() && old != new && !new.exists() {
                let _ = std::fs::copy(&old, &new);
            }
        }
        if let Some(w) = keep(s) {
            match out["warnings"].as_array_mut() {
                Some(all) => all.push(Value::String(w)),
                None => out["warnings"] = Value::Array(vec![Value::String(w)]),
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../coppercraft-kicad/tests/common/small.rs"]
mod small;

#[cfg(test)]
mod tests {
    use super::small;
    use coppercraft_kicad::save::Extra;
    use coppercraft_model::KicadLink;
    use coppercraft_model::altium_link::fingerprint;
    use coppercraft_model::pcb::{Rule, RuleKind};
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const ORIGINAL_FILES: [&str; 7] = ["small.kicad_pcb", "small.kicad_sch", "sub/below.kicad_sch", "small.kicad_pro", "small.kicad_dru", "fp-lib-table", "own.pretty/one.kicad_mod"];

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Dir {
        let dir = Dir(std::env::temp_dir().join(format!("cc-kicad-keep-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&dir.0);
        dir
    }

    fn project_files(root: &Path) -> BTreeMap<String, Vec<u8>> {
        ORIGINAL_FILES.iter().map(|f| (f.to_string(), std::fs::read(root.join(f)).unwrap())).collect()
    }

    fn import(from: &Path) -> crate::Session {
        let mut s = crate::session();
        s.run("project.import_kicad", json!({"path": from})).unwrap();
        s
    }

    fn save_project(s: &mut crate::Session, dir: &Path) -> PathBuf {
        let file = dir.join("ours/Copper.ccprj");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        s.run("project.save", json!({"path": &file})).unwrap();
        file
    }

    fn remove_originals(root: &Path) {
        for f in ORIGINAL_FILES {
            std::fs::remove_file(root.join(f)).unwrap();
        }
    }

    fn r1_block(text: &str) -> (usize, usize) {
        let id = small::uid(100);
        let at = text.find(id.as_str()).unwrap();
        let start = text[..at].rfind("\t(footprint ").unwrap();
        let end = at + text[at..].find("\n\t)\n").unwrap() + "\n\t)\n".len();
        (start, end)
    }

    fn tall_rule() -> Rule {
        let mut tall = Rule::new(RuleKind::Height, "Tall", 1);
        tall.set("MAXHEIGHT", "5mm");
        tall
    }

    fn write_sidecar(path: &Path, tall: &Rule) {
        let item = json!({"at": 0, "rule": serde_json::to_value(tall).unwrap(), "future": {"keep": true}});
        let mut extra = Extra::default();
        extra.set("board", "small.kicad_pcb", "rules", json!([item]));
        extra.set("board", "small.kicad_pcb", "impedance", json!([{"name": "50R", "target": 50.0}]));
        extra.set("gone-uuid", "small.kicad_pcb", "mystery", json!({"keep": true}));
        std::fs::write(path, extra.text().unwrap()).unwrap();
    }

    #[test]
    fn a_gone_kicad_project_exports_its_kept_files_byte_for_byte() {
        let dir = scratch("gone");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let was = project_files(root);
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        assert!(ours.with_extension("cckicad").is_file(), "the KiCad files are kept beside the .ccprj");
        remove_originals(root);
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        for (f, bytes) in &was {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
    }

    #[test]
    fn unavailable_originals_keep_nested_libraries_and_original_fields_without_machine_paths() {
        let dir = scratch("nested");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        std::fs::create_dir_all(root.join("libs/nested.pretty/parts")).unwrap();
        std::fs::write(
            root.join("fp-lib-table"),
            "(fp_lib_table\n  (version 7)\n  (lib (name \"own\")(type \"KiCad\")(uri \"${KIPRJMOD}/own.pretty\")(options \"\")(descr \"\"))\n  (lib (name \"nested\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/nested.pretty\")(options \"\")(descr \"\"))\n  (lib (name \"linked\")(type \"KiCad\")(uri \"${KIPRJMOD}/linked/linked.pretty\")(options \"\")(descr \"\"))\n)\n",
        )
        .unwrap();
        std::fs::write(root.join("libs/nested.pretty/parts/part.kicad_mod"), b"(footprint \"part\" (layer \"F.Cu\"))\n").unwrap();
        std::fs::write(root.join("libs/nested.pretty/parts/notes.txt"), b"not kept\n").unwrap();
        let private = dir.0.join("private");
        std::fs::create_dir_all(private.join("linked.pretty/parts")).unwrap();
        std::fs::write(private.join("linked.pretty/parts/secret.kicad_mod"), b"(footprint \"secret\" (layer \"F.Cu\"))\n").unwrap();
        std::fs::write(private.join("secret.kicad_mod"), b"(footprint \"secret\" (layer \"F.Cu\"))\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&private, root.join("linked")).unwrap();
            symlink(private.join("secret.kicad_mod"), root.join("libs/nested.pretty/parts/secret.kicad_mod")).unwrap();
        }
        let pro = std::fs::read_to_string(root.join("small.kicad_pro")).unwrap();
        std::fs::write(root.join("small.kicad_pro"), pro.replace("\"unknown\":   [1, 2.50]", "\"unknown\": [1, 2.50],\n  \"original_field\": {\"kept\": true}")).unwrap();
        let files = ["small.kicad_pcb", "small.kicad_sch", "sub/below.kicad_sch", "small.kicad_pro", "small.kicad_dru", "fp-lib-table", "own.pretty/one.kicad_mod", "libs/nested.pretty/parts/part.kicad_mod"];
        let was: BTreeMap<String, Vec<u8>> = files.iter().map(|f| (f.to_string(), std::fs::read(root.join(f)).unwrap())).collect();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        assert!(kept.is_file(), "the KiCad files are kept beside the .ccprj");
        let root_text = root.to_string_lossy().replace('\\', "/");
        let ccprj = std::fs::read_to_string(&ours).unwrap();
        assert!(!ccprj.contains(&root_text), "the project file names the original folder: {ccprj}");
        assert!(!std::fs::read_to_string(&kept).unwrap().contains(&root_text), "the kept file names the original folder");
        std::fs::remove_dir_all(root).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        for (f, bytes) in &was {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
        assert!(std::fs::read_to_string(out.join("small.kicad_pro")).unwrap().contains("\"original_field\": {\"kept\": true}"));
        for f in files {
            if let Ok(text) = std::fs::read_to_string(out.join(f)) {
                assert!(!text.contains(&root_text), "{f} names the original folder: {text}");
                assert!(!text.contains("coppercraft-kicad-originals"), "{f} names the temporary folder: {text}");
            }
        }
        for f in ["libs/nested.pretty/parts/notes.txt", "libs/nested.pretty/parts/secret.kicad_mod", "linked/linked.pretty/parts/secret.kicad_mod"] {
            assert!(!out.join(f).exists(), "unrelated or linked files in the library are not kept: {f}");
        }
    }

    #[test]
    fn unknown_project_settings_and_unmatched_sidecar_settings_survive_offline_kept_export() {
        let dir = scratch("sidecar-offline");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let pro = std::fs::read_to_string(&from).unwrap();
        let pro = pro.replace("\"unknown\":   [1, 2.50]", "\"unknown\": [1, 2.50],\n  \"original_field\": {\"kept\": true}");
        std::fs::write(&from, &pro).unwrap();
        let setting = r#"{"on":"gone-uuid","file":"small.kicad_pcb","what":"mystery","value":{"x":1}}"#;
        let set = format!("{{\"format\":\"ccset 1\"}}\n{setting}\n");
        let sidecar = root.join("small.ccset");
        std::fs::write(&sidecar, &set).unwrap();
        let mut s = crate::session();
        let imp = s.run("project.import_kicad", json!({"path": &from})).unwrap();
        assert!(imp["warnings"].to_string().contains("matches nothing"), "{imp}");
        let ours = save_project(&mut s, &dir.0);
        assert!(ours.with_extension("cckicad").is_file(), "the KiCad files are kept beside the .ccprj");
        let moved = dir.0.join("moved-originals");
        std::fs::rename(root, &moved).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        assert_eq!(std::fs::read_to_string(out.join("small.kicad_pro")).unwrap(), pro, "an unknown project setting was lost");
        assert_eq!(std::fs::read_to_string(out.join("small.ccset")).unwrap_or_default(), set, "an unmatched sidecar setting was lost");
        let mut back = crate::session();
        let imp = back.run("project.import_kicad", json!({"path": out.join("small.kicad_pro")})).unwrap();
        assert!(imp["warnings"].to_string().contains("matches nothing"), "{imp}");
        assert_eq!(std::fs::read_to_string(out.join("small.ccset")).unwrap(), set);
    }

    #[test]
    fn edited_profile_and_rule_reach_kept_exports_online_and_offline() {
        let dir = scratch("sidecar-edited");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let sidecar = root.join("small.ccset");
        write_sidecar(&sidecar, &tall_rule());
        let original_sidecar = std::fs::read(&sidecar).unwrap();
        let original_files = project_files(root);
        let mut s = import(&from);
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 75})).unwrap();
        s.run("rules.set", json!({"board": 0, "name": "Tall", "values": {"MAXHEIGHT": "7mm"}})).unwrap();
        let wanted = serde_json::to_value(&s.project.boards[0].impedance).unwrap();
        let wanted_rule = serde_json::to_value(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap()).unwrap();

        let online = dir.0.join("online");
        let r = s.run("export.kicad", json!({"dir": &online})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let got = Extra::read(&online.join("small.ccset")).unwrap();
        assert_eq!(got.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
        assert_eq!(got.get("board", "small.kicad_pcb", "impedance"), Some(&wanted), "the online export lost the edited profile");
        let stored = got.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1, "{stored:?}");
        assert_eq!(stored[0].get("future"), Some(&json!({"keep": true})), "{stored:?}");
        assert_eq!(stored[0]["rule"], wanted_rule, "the online export lost the edited rule: {stored:?}");
        assert_eq!(std::fs::read(&sidecar).unwrap(), original_sidecar, "the online export changed the original sidecar");
        for (f, bytes) in &original_files {
            assert_eq!(&std::fs::read(root.join(f)).unwrap(), bytes, "{f} changed");
        }

        let ours = save_project(&mut s, &dir.0);
        let moved = dir.0.join("moved-originals");
        std::fs::rename(root, &moved).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let wanted = serde_json::to_value(&s.project.boards[0].impedance).unwrap();
        let wanted_rule = serde_json::to_value(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap()).unwrap();
        let offline = dir.0.join("offline");
        let r = s.run("export.kicad", json!({"dir": &offline})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let got = Extra::read(&offline.join("small.ccset")).unwrap();
        assert_eq!(got.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
        assert_eq!(got.get("board", "small.kicad_pcb", "impedance"), Some(&wanted), "the offline export lost the edited profile");
        let stored = got.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1, "{stored:?}");
        assert_eq!(stored[0].get("future"), Some(&json!({"keep": true})), "{stored:?}");
        assert_eq!(stored[0]["rule"], wanted_rule, "the offline export lost the edited rule: {stored:?}");
        assert_eq!(std::fs::read(moved.join("small.ccset")).unwrap(), original_sidecar, "the offline export changed the moved original sidecar");
    }

    #[test]
    fn new_sidecar_settings_reach_kept_exports_online_and_offline_without_one_before() {
        let dir = scratch("sidecar-new");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        assert!(!root.join("small.ccset").exists());
        let original_files = project_files(root);
        let mut s = import(&from);
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
        s.run("rules.set", json!({"board": 0, "name": "Tall", "kind": "Height", "values": {"MAXHEIGHT": "5mm"}})).unwrap();
        let wanted = serde_json::to_value(&s.project.boards[0].impedance).unwrap();
        let wanted_rule = serde_json::to_value(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap()).unwrap();

        let online = dir.0.join("online");
        let r = s.run("export.kicad", json!({"dir": &online})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let got = Extra::read(&online.join("small.ccset")).unwrap();
        assert_eq!(got.get("board", "small.kicad_pcb", "impedance"), Some(&wanted), "the online export wrote no edited profile");
        let stored = got.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1, "{stored:?}");
        assert_eq!(stored[0]["rule"], wanted_rule, "the online export wrote no new rule: {stored:?}");
        assert!(!root.join("small.ccset").exists(), "the online export wrote a sidecar beside the originals");
        for (f, bytes) in &original_files {
            assert_eq!(&std::fs::read(root.join(f)).unwrap(), bytes, "{f} changed");
        }

        let ours = save_project(&mut s, &dir.0);
        let moved = dir.0.join("moved-originals");
        std::fs::rename(root, &moved).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let wanted = serde_json::to_value(&s.project.boards[0].impedance).unwrap();
        let wanted_rule = serde_json::to_value(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap()).unwrap();
        let offline = dir.0.join("offline");
        let r = s.run("export.kicad", json!({"dir": &offline})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let got = Extra::read(&offline.join("small.ccset")).unwrap();
        assert_eq!(got.get("board", "small.kicad_pcb", "impedance"), Some(&wanted), "the offline export wrote no edited profile");
        let stored = got.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1, "{stored:?}");
        assert_eq!(stored[0]["rule"], wanted_rule, "the offline export wrote no new rule: {stored:?}");
        assert!(!moved.join("small.ccset").exists(), "the offline export wrote a sidecar into the moved originals");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_sidecar_exports_as_a_plain_copy_without_its_target_or_other_files() {
        let dir = scratch("sidecar-linked");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let shared = dir.0.join("shared");
        std::fs::create_dir_all(&shared).unwrap();
        let target = shared.join("elsewhere.ccset");
        write_sidecar(&target, &tall_rule());
        let target_before = std::fs::read(&target).unwrap();
        std::fs::write(shared.join("unrelated.txt"), "not part of the project").unwrap();
        let sidecar = root.join("small.ccset");
        std::os::unix::fs::symlink(&target, &sidecar).unwrap();
        let mut s = import(&from);
        s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 75})).unwrap();
        s.run("rules.set", json!({"board": 0, "name": "Tall", "values": {"MAXHEIGHT": "7mm"}})).unwrap();
        let wanted = serde_json::to_value(&s.project.boards[0].impedance).unwrap();
        let wanted_rule = serde_json::to_value(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap()).unwrap();

        let online = dir.0.join("online");
        let r = s.run("export.kicad", json!({"dir": &online})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let out_set = online.join("small.ccset");
        assert!(out_set.is_file() && !out_set.is_symlink(), "the online export did not write a plain sidecar file");
        let got = Extra::read(&out_set).unwrap();
        assert_eq!(got.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
        assert_eq!(got.get("board", "small.kicad_pcb", "impedance"), Some(&wanted));
        let stored = got.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1, "{stored:?}");
        assert_eq!(stored[0]["rule"], wanted_rule, "{stored:?}");
        assert!(!online.join("unrelated.txt").exists() && !online.join("shared").exists(), "an unrelated file beside the linked sidecar was copied");
        assert_eq!(std::fs::read(&target).unwrap(), target_before, "the online export changed the linked sidecar's target");
        assert!(sidecar.is_symlink(), "the online export replaced the original sidecar link");

        let ours = save_project(&mut s, &dir.0);
        let moved = dir.0.join("moved-originals");
        std::fs::rename(root, &moved).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let wanted = serde_json::to_value(&s.project.boards[0].impedance).unwrap();
        let wanted_rule = serde_json::to_value(s.project.boards[0].rules.iter().find(|r| r.name() == "Tall").unwrap()).unwrap();
        let offline = dir.0.join("offline");
        let r = s.run("export.kicad", json!({"dir": &offline})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let out_set = offline.join("small.ccset");
        assert!(out_set.is_file() && !out_set.is_symlink(), "the offline export did not write a plain sidecar file");
        let got = Extra::read(&out_set).unwrap();
        assert_eq!(got.get("gone-uuid", "small.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
        assert_eq!(got.get("board", "small.kicad_pcb", "impedance"), Some(&wanted));
        let stored = got.get("board", "small.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1, "{stored:?}");
        assert_eq!(stored[0]["rule"], wanted_rule, "{stored:?}");
        assert!(!offline.join("unrelated.txt").exists() && !offline.join("shared").exists(), "an unrelated file beside the linked sidecar was copied");
        assert_eq!(std::fs::read(&target).unwrap(), target_before, "the offline export changed the linked sidecar's target");
    }

    #[test]
    fn a_moved_part_exports_its_new_place_and_keeps_every_other_line() {
        let dir = scratch("moved");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let was = project_files(root);
        let mut s = import(&from);
        s.run("pcb.component.set", json!({"board": 0, "designator": "R1", "x": 111_000_000, "y": -105_000_000})).unwrap();
        save_project(&mut s, &dir.0);
        remove_originals(root);
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        let before = String::from_utf8(was.get("small.kicad_pcb").unwrap().clone()).unwrap();
        let after = std::fs::read_to_string(out.join("small.kicad_pcb")).unwrap();
        assert!(after.contains("(at 111 105"), "{after}");
        let (bs, be) = r1_block(&before);
        let (as_, ae) = r1_block(&after);
        assert_eq!(&after[..as_], &before[..bs]);
        assert_eq!(&after[ae..], &before[be..]);
        for (f, bytes) in was.iter().filter(|(f, _)| f.as_str() != "small.kicad_pcb") {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
    }

    #[test]
    fn an_edited_original_uses_the_kept_file() {
        let dir = scratch("edited");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let before = std::fs::read(root.join("small.kicad_pcb")).unwrap();
        let mut s = import(&from);
        save_project(&mut s, &dir.0);
        let board = root.join("small.kicad_pcb");
        let text = std::fs::read_to_string(&board).unwrap();
        assert!(text.contains("Rev  1"), "{text}");
        std::fs::write(&board, text.replace("Rev  1", "Rev  2")).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        let got = std::fs::read(out.join("small.kicad_pcb")).unwrap();
        assert_eq!(got, before);
        assert!(String::from_utf8_lossy(&got).contains("Rev  1"));
    }

    #[test]
    fn save_as_brings_the_kept_kicad_files_along() {
        let dir = scratch("save-as");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let was = project_files(root);
        let mut s = import(&from);
        save_project(&mut s, &dir.0);
        remove_originals(root);
        let two = dir.0.join("two/Two.ccprj");
        s.run("project.save_as", json!({"path": &two})).unwrap();
        assert!(two.with_extension("cckicad").is_file(), "the kept KiCad files came along");
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        for (f, bytes) in &was {
            assert_eq!(&std::fs::read(out.join(f)).unwrap(), bytes, "{f}");
        }
    }

    #[test]
    fn changed_sheet_fingerprints_and_outside_paths_make_an_archive_stale() {
        let dir = scratch("stale-archive");
        let root = dir.0.join("project");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let (pro, sheet): (&[u8], &[u8]) = (b"{}\n", b"(kicad_sch)\n");
        std::fs::write(root.join("p.kicad_pro"), pro).unwrap();
        std::fs::write(root.join("sub/sheet.kicad_sch"), sheet).unwrap();
        let mut files = BTreeMap::new();
        files.insert("p.kicad_pro".to_string(), fingerprint(pro));
        files.insert("sub/sheet.kicad_sch".to_string(), fingerprint(sheet));
        let kept = dir.0.join("kept");
        coppercraft_kicad::save::pack(&root.join("p.kicad_pro"), &files, &kept).unwrap();
        let link = KicadLink::now(&root.join("p.kicad_pro"), files.clone());
        assert!(super::holds(&kept, &link));

        let mut changed = files.clone();
        changed.insert("sub/sheet.kicad_sch".to_string(), fingerprint(b"(kicad_sch changed)\n"));
        assert!(!super::holds(&kept, &KicadLink::now(&root.join("p.kicad_pro"), changed)), "an old archive is stale once a sheet fingerprint changes");

        let mut outside = files.clone();
        outside.remove("sub/sheet.kicad_sch");
        let external = dir.0.join("shared/other.kicad_sch");
        outside.insert(external.to_string_lossy().into_owned(), fingerprint(sheet));
        assert!(!super::holds(&kept, &KicadLink::now(&root.join("p.kicad_pro"), outside)), "an old archive is stale for an outside-root path");
    }

    #[test]
    fn stale_bytes_with_the_same_names_are_not_current() {
        let dir = scratch("stale-bytes");
        let root = dir.0.join("project");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        let (pro, sheet): (&[u8], &[u8]) = (b"{}\n", b"(kicad_sch)\n");
        std::fs::write(root.join("p.kicad_pro"), pro).unwrap();
        std::fs::write(root.join("sub/sheet.kicad_sch"), sheet).unwrap();
        let files: BTreeMap<String, String> = [
            ("p.kicad_pro".to_string(), fingerprint(pro)),
            ("sub/sheet.kicad_sch".to_string(), fingerprint(sheet)),
        ]
        .into_iter()
        .collect();
        let kept = dir.0.join("kept");
        coppercraft_kicad::save::pack(&root.join("p.kicad_pro"), &files, &kept).unwrap();
        let link = KicadLink::now(&root.join("p.kicad_pro"), files.clone());
        assert!(super::holds(&kept, &link));

        let text = std::fs::read_to_string(&kept).unwrap();
        let stale: Vec<String> = text
            .lines()
            .map(|line| {
                let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
                if value.get("path").and_then(serde_json::Value::as_str) == Some("sub/sheet.kicad_sch") {
                    value["text"] = json!("(kicad_sch stale)\n");
                }
                value.to_string()
            })
            .collect();
        std::fs::write(&kept, format!("{}\n", stale.join("\n"))).unwrap();
        assert!(!super::holds(&kept, &link), "same names with changed contents are stale even when the fingerprint field is unchanged");
    }

    #[test]
    fn a_failed_refresh_reports_the_old_archive_and_keeps_its_bytes() {
        let dir = scratch("failed-refresh");
        let root = dir.0.join("project");
        std::fs::create_dir_all(&root).unwrap();
        let (old, new): (&[u8], &[u8]) = (b"{}\n", b"{\"changed\":true}\n");
        std::fs::write(root.join("p.kicad_pro"), old).unwrap();
        let before: BTreeMap<String, String> = [("p.kicad_pro".to_string(), fingerprint(old))].into_iter().collect();
        let ours = dir.0.join("ours.ccprj");
        let kept = ours.with_extension("cckicad");
        coppercraft_kicad::save::pack(&root.join("p.kicad_pro"), &before, &kept).unwrap();
        let was = std::fs::read(&kept).unwrap();
        let mut s = crate::session();
        s.path = Some(ours);
        let now: BTreeMap<String, String> = [("p.kicad_pro".to_string(), fingerprint(new))].into_iter().collect();
        let link = KicadLink::now(&root.join("p.kicad_pro"), now.clone());
        s.project.kicad = Some(link);
        assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()));

        let warning = super::keep(&s).expect("the stale kept archive is reported");
        assert!(warning.contains("out of date") && warning.contains("p.kicad_pro") && warning.contains("export to KiCad"), "{warning}");
        assert_eq!(std::fs::read(&kept).unwrap(), was, "the old archive bytes are kept");
        assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()), "the old archive is still not current after the failed refresh");
    }

    #[test]
    fn changed_settings_are_not_packed_or_refreshed_silently() {
        let one = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":1}\n";
        let two = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":2}\n";
        let three = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":3}\n";

        let dir = scratch("settings-first-pack");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let sidecar = root.join("small.ccset");
        std::fs::write(&sidecar, one).unwrap();
        let mut s = import(&from);
        std::fs::write(&sidecar, two).unwrap();
        let file = dir.0.join("ours/Copper.ccprj");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let r = s.run("project.save", json!({"path": &file})).unwrap();
        let kept = file.with_extension("cckicad");
        let warning = r["warnings"].to_string();
        assert!(!kept.exists(), "a changed settings file was packed: {warning}");
        assert!(warning.contains("small.ccset") && warning.contains("import the project again"), "{warning}");

        let dir = scratch("settings-refresh");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let sidecar = root.join("small.ccset");
        std::fs::write(&sidecar, one).unwrap();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        let was = std::fs::read(&kept).unwrap();
        assert!(super::holds(&kept, s.project.kicad.as_ref().unwrap()));
        std::fs::write(&sidecar, two).unwrap();
        s.project.kicad.as_mut().unwrap().settings = Some(fingerprint(two.as_bytes()));
        std::fs::write(&sidecar, three).unwrap();
        let r = s.run("project.save", json!({})).unwrap();
        let warning = r["warnings"].to_string();
        assert!(warning.contains("out of date") && warning.contains("small.ccset") && warning.contains("export to KiCad"), "{warning}");
        assert_eq!(std::fs::read(&kept).unwrap(), was, "the old archive bytes are kept");
        assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()));
    }

    #[test]
    fn a_stale_sidecar_in_the_kept_copy_is_not_used_without_the_originals() {
        fn set_archived(kept: &Path, name: &str, body: &str) {
            let text = std::fs::read_to_string(kept).unwrap();
            let lines: Vec<String> = text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|line| {
                    let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
                    if value.get("path").and_then(serde_json::Value::as_str) == Some(name) {
                        value["text"] = serde_json::json!(body);
                        value["fingerprint"] = serde_json::json!(fingerprint(body.as_bytes()));
                    }
                    value.to_string()
                })
                .collect();
            std::fs::write(kept, format!("{}\n", lines.join("\n"))).unwrap();
        }

        let dir = scratch("stale-sidecar-offline");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let one = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":1}\n";
        let two = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":2}\n";
        std::fs::write(root.join("small.ccset"), one).unwrap();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        set_archived(&kept, "small.ccset", two);
        std::fs::rename(root, dir.0.join("moved-originals")).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        let warning = r["warnings"].to_string();
        assert!(r.get("kept_original").is_none(), "a stale kept sidecar was used: {r}");
        assert!(warning.contains("out of date") && warning.contains("small.ccset") && warning.contains("export to KiCad"), "{warning}");
        let got = std::fs::read_to_string(out.join("small.ccset")).unwrap_or_default();
        assert_ne!(got, two, "the new export must not use the stale sidecar");
    }

    #[test]
    fn an_unchanged_sidecar_exports_from_the_kept_files_offline() {
        let dir = scratch("unchanged-sidecar-offline");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let set = "{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"small.kicad_pcb\",\"what\":\"mystery\",\"value\":1}\n";
        std::fs::write(root.join("small.ccset"), set).unwrap();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        assert!(ours.with_extension("cckicad").is_file());
        std::fs::rename(root, dir.0.join("moved-originals")).unwrap();
        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(std::fs::read_to_string(out.join("small.ccset")).unwrap(), set);
    }

    #[test]
    fn offline_export_keeps_tables_blocks_settings_and_unknowns_together() {
        let dir = scratch("tables-offline");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let pro = std::fs::read_to_string(&from).unwrap();
        let pro = pro.replace("\"unknown\":   [1, 2.50]", "\"unknown\": [1, 2.50],\n  \"original_field\": {\"kept\": true}");
        std::fs::write(&from, &pro).unwrap();
        let sym_table = "(sym_lib_table\n  (version 7)\n  (lib (name \"own\")(type \"KiCad\")(uri \"${KIPRJMOD}/own.kicad_sym\")(options \"\")(descr \"\")))\n";
        std::fs::write(root.join("sym-lib-table"), sym_table).unwrap();
        let symbol = "(kicad_symbol_lib\n  (version 20241209)\n  (generator \"kicad_symbol_editor\")\n  (symbol \"own:R\"\n    (property \"Reference\" \"R\")\n  )\n)\n";
        std::fs::write(root.join("own.kicad_sym"), symbol).unwrap();
        let blocks_table = "(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\")))\n";
        std::fs::write(root.join("design-block-lib-table"), blocks_table).unwrap();
        let put = |name: &str, body: &str| {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        put("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch", "(kicad_sch (version 20260306) (uuid \"block-sch\"))\n");
        put("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_pcb", "(kicad_pcb (version 20260206) (uuid \"block-pcb\"))\n");
        put("libs/blocks.kicad_blocks/amp.kicad_block/amp.json", "{\"description\":\"amp\"}\n");
        put("libs/blocks.kicad_blocks/amp.kicad_block/notes.txt", "not kept\n");
        let setting = r#"{"on":"gone-uuid","file":"small.kicad_pcb","what":"mystery","value":{"x":1}}"#;
        let set = format!("{{\"format\":\"ccset 1\"}}\n{setting}\n");
        std::fs::write(root.join("small.ccset"), &set).unwrap();

        let preserved = [
            "small.kicad_pcb",
            "small.kicad_sch",
            "sub/below.kicad_sch",
            "small.kicad_pro",
            "small.kicad_dru",
            "sym-lib-table",
            "own.kicad_sym",
            "fp-lib-table",
            "own.pretty/one.kicad_mod",
            "design-block-lib-table",
            "libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch",
            "libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_pcb",
            "libs/blocks.kicad_blocks/amp.kicad_block/amp.json",
            "small.ccset",
        ];

        let mut s = crate::session();
        let imp = s.run("project.import_kicad", json!({"path": &from})).unwrap();
        assert!(imp["warnings"].to_string().contains("matches nothing"), "{imp}");
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        assert!(kept.is_file(), "the KiCad files are kept beside the .ccprj");
        let reference = dir.0.join("moved-originals");
        std::fs::rename(root, &reference).unwrap();

        let mut s = crate::session();
        s.run("project.open", json!({"path": &ours})).unwrap();
        let out = dir.0.join("exported");
        let r = s.run("export.kicad", json!({"dir": &out})).unwrap();
        assert_eq!(r["kept_original"], json!(true), "{r}");
        assert_eq!(r["unwritten"], json!([]), "{r}");
        assert_eq!(r["warnings"], json!([]), "unexplained export warnings: {r}");
        let same = s.run("project.compare_kicad", json!({"a": &reference, "b": &out})).unwrap();
        assert_eq!(same, json!({"same": true, "count": 0, "changes": []}), "exported KiCad objects differ from the renamed reference");
        for f in preserved {
            assert_eq!(std::fs::read(out.join(f)).unwrap(), std::fs::read(reference.join(f)).unwrap(), "{f} differs from the renamed reference");
        }
        assert!(!out.join("libs/blocks.kicad_blocks/amp.kicad_block/notes.txt").exists(), "unrelated file in a block folder was kept");
        assert!(!out.join("notes.txt").exists(), "unrelated project file was kept");
    }


    #[test]
    fn an_unchanged_save_keeps_the_kept_archive_byte_for_byte() {
        let dir = scratch("unchanged-save");
        let from = small::project(&dir.0);
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        let was = std::fs::read(&kept).unwrap();
        #[cfg(unix)]
        let witness = {
            use std::os::unix::fs::MetadataExt;
            let witness = dir.0.join("witness.cckicad");
            std::fs::hard_link(&kept, &witness).unwrap();
            assert_eq!(std::fs::metadata(&kept).unwrap().ino(), std::fs::metadata(&witness).unwrap().ino());
            witness
        };
        let r = s.run("project.save", json!({})).unwrap();
        assert!(!r["warnings"].to_string().contains("KiCad"), "{r}");
        assert_eq!(std::fs::read(&kept).unwrap(), was, "unchanged kept bytes stay");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let now = std::fs::metadata(&kept).unwrap();
            assert_eq!(now.ino(), std::fs::metadata(&witness).unwrap().ino(), "the unchanged archive was replaced");
            assert_eq!(now.nlink(), 2, "the unchanged archive was replaced");
        }
    }

    #[test]
    fn an_added_library_file_refreshes_the_kept_archive() {
        let dir = scratch("library-added");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        let extra = root.join("own.pretty/two.kicad_mod");
        let bytes = b"(footprint \"two\" (version 20260206) (generator \"pcbnew\") (layer \"F.Cu\"))\n";
        std::fs::write(&extra, bytes).unwrap();
        let print = fingerprint(bytes);
        assert!(!std::fs::read_to_string(&kept).unwrap().contains("own.pretty/two.kicad_mod"));
        assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()), "a new library file makes the archive stale");
        let r = s.run("project.save", json!({})).unwrap();
        assert!(!r["warnings"].to_string().contains("out of date"), "{r}");
        let text = std::fs::read_to_string(&kept).unwrap();
        assert!(text.contains("own.pretty/two.kicad_mod") && text.contains(&print), "added library file was not kept");
        assert!(super::holds(&kept, s.project.kicad.as_ref().unwrap()));
    }

    #[test]
    fn changed_and_removed_library_files_refresh_the_kept_archive() {
        let dir = scratch("library-refresh");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        let lib = root.join("own.pretty/one.kicad_mod");
        let was = fingerprint(&std::fs::read(&lib).unwrap());
        let now_bytes = b"(footprint \"one\" (version 20260206) (generator \"pcbnew\") (layer \"B.Cu\"))\n";
        let now = fingerprint(now_bytes);
        assert!(std::fs::read_to_string(&kept).unwrap().contains(&was));

        std::fs::write(&lib, now_bytes).unwrap();
        assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()), "a changed library file makes the archive stale");
        let r = s.run("project.save", json!({})).unwrap();
        assert!(!r["warnings"].to_string().contains("out of date"), "{r}");
        let text = std::fs::read_to_string(&kept).unwrap();
        assert!(text.contains(&now) && !text.contains(&was), "changed library content was not refreshed");
        assert!(super::holds(&kept, s.project.kicad.as_ref().unwrap()));

        std::fs::remove_file(&lib).unwrap();
        assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()), "a removed library file makes the archive stale");
        let r = s.run("project.save", json!({})).unwrap();
        assert!(!r["warnings"].to_string().contains("out of date"), "{r}");
        let text = std::fs::read_to_string(&kept).unwrap();
        assert!(!text.contains("own.pretty/one.kicad_mod"), "removed library file was kept");
    }

    #[test]
    fn a_reimport_after_removing_kicad_dru_refreshes_the_kept_archive() {
        let dir = scratch("removed-dru");
        let from = small::project(&dir.0);
        let root = from.parent().unwrap();
        let mut s = import(&from);
        let ours = save_project(&mut s, &dir.0);
        let kept = ours.with_extension("cckicad");
        assert!(std::fs::read_to_string(&kept).unwrap().contains("small.kicad_dru"));

        std::fs::remove_file(root.join("small.kicad_dru")).unwrap();
        let mut again = import(&from);
        assert!(!super::holds(&kept, again.project.kicad.as_ref().unwrap()), "an archive with a removed .kicad_dru is stale");
        let r = again.run("project.save", json!({"path": &ours, "overwrite": true})).unwrap();
        assert!(!r["warnings"].to_string().contains("out of date"), "{r}");
        let text = std::fs::read_to_string(&kept).unwrap();
        assert!(!text.contains("small.kicad_dru"), "the removed .kicad_dru stayed in the archive");
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_table_refuses_a_refresh_without_replacing_the_valid_archive() {
        use std::os::unix::fs::symlink;
        for table in ["sym-lib-table", "fp-lib-table", "design-block-lib-table"] {
            let dir = scratch(&format!("linked-table-refresh-{table}"));
            let from = small::project(&dir.0);
            let root = from.parent().unwrap();
            let mut s = import(&from);
            let ours = save_project(&mut s, &dir.0);
            let kept = ours.with_extension("cckicad");
            let was = std::fs::read(&kept).unwrap();
            assert!(super::holds(&kept, s.project.kicad.as_ref().unwrap()), "{table}: the archive starts current");

            let extra = root.join("own.pretty/two.kicad_mod");
            let bytes = b"(footprint \"two\" (version 20260206) (generator \"pcbnew\") (layer \"F.Cu\"))\n";
            std::fs::write(&extra, bytes).unwrap();
            let at = root.join(table);
            let _ = std::fs::remove_file(&at);
            let outside = dir.0.join(format!("outside-{table}"));
            std::fs::write(&outside, b"(library_table)\n").unwrap();
            symlink(&outside, &at).unwrap();

            assert!(!super::holds(&kept, s.project.kicad.as_ref().unwrap()), "{table}: the added library file makes the archive stale");
            let r = s.run("project.save", json!({})).unwrap();
            let warning = r["warnings"].to_string();
            assert!(
                warning.contains("out of date") && warning.contains(table) && warning.contains("link") && warning.contains("old copy is kept"),
                "{table}: {warning}"
            );
            assert_eq!(std::fs::read(&kept).unwrap(), was, "{table}: the valid archive was replaced by an incomplete one");
        }
    }

    #[test]
    fn a_refresh_after_removing_the_board_or_a_sheet_keeps_design_blocks() {
        let blocks: [(&str, &[u8]); 3] = [
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_sch", b"(kicad_sch (version 20260306) (uuid \"block-sch\"))\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.kicad_pcb", b"(kicad_pcb (version 20260206) (uuid \"block-pcb\"))\n"),
            ("libs/blocks.kicad_blocks/amp.kicad_block/amp.json", b"{\"description\":\"amp\"}\n"),
        ];
        for removed in ["small.kicad_pcb", "sub/below.kicad_sch"] {
            let dir = scratch(&format!("removed-refresh-{}", removed.replace('/', "-")));
            let from = small::project(&dir.0);
            let root = from.parent().unwrap();
            std::fs::write(
                root.join("design-block-lib-table"),
                "(design_block_lib_table\n  (version 7)\n  (lib (name \"blocks\")(type \"KiCad\")(uri \"${KIPRJMOD}/libs/blocks.kicad_blocks\")(options \"\")(descr \"\")))\n",
            )
            .unwrap();
            for &(name, body) in &blocks {
                let at = root.join(name);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::write(at, body).unwrap();
            }
            let mut s = import(&from);
            let ours = save_project(&mut s, &dir.0);
            let kept = ours.with_extension("cckicad");
            let held = coppercraft_kicad::save::kept_fingerprints(&kept).unwrap();
            for &(name, body) in &blocks {
                assert_eq!(held.get(name).cloned(), Some(fingerprint(body)), "{removed}: design block {name} is not in the first archive");
            }

            std::fs::remove_file(root.join(removed)).unwrap();
            let mut again = import(&from);
            assert!(!super::holds(&kept, again.project.kicad.as_ref().unwrap()), "{removed}: an archive with the removed file is stale");
            let r = again.run("project.save", json!({"path": &ours, "overwrite": true})).unwrap();
            assert!(!r["warnings"].to_string().contains("out of date"), "{removed}: {r}");
            let held = coppercraft_kicad::save::kept_fingerprints(&kept).unwrap();
            assert!(!held.contains_key(removed), "{removed}: the removed file stayed in the archive");
            for &(name, body) in &blocks {
                assert_eq!(held.get(name).cloned(), Some(fingerprint(body)), "{removed}: design block {name} was lost or changed");
            }
            assert!(super::holds(&kept, again.project.kicad.as_ref().unwrap()), "{removed}: the refreshed archive is not current");
        }
    }

    #[test]
    fn a_project_not_from_kicad_keeps_no_kicad_file() {
        let dir = scratch("native");
        let file = dir.0.join("plain.ccprj");
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
        s.run("project.save", json!({"path": &file})).unwrap();
        assert!(!file.with_extension("cckicad").exists());
    }
}
