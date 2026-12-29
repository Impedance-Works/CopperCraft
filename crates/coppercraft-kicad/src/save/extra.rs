//! What a KiCad project has no place for, kept in `<project>.ccset` beside it: a header line, then
//! one canonical JSON line per setting, sorted by file, object and name, so the same settings always
//! give the same bytes.

use coppercraft_model::Project;
use coppercraft_model::file::write_atomic;
use coppercraft_model::impedance::ImpedanceProfile;
use coppercraft_model::pcb::Board;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const EXT: &str = "ccset";
pub const FORMAT: &str = "ccset 1";

/// One setting of the design that the KiCad files cannot hold.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The KiCad object's unique id, or `board`, `sheet` or `project`.
    pub on: String,
    /// The KiCad file the setting belongs to.
    pub file: String,
    /// The setting's name.
    pub what: String,
    pub value: Value,
}

/// The settings kept beside a KiCad project, and what was found wrong with their file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extra {
    entries: BTreeMap<(String, String, String), Entry>,
    pub warnings: Vec<String>,
}

impl Extra {
    /// The settings in the file at `path`: none when there is no file.
    pub fn read(path: &Path) -> Result<Extra, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Extra::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let text = String::from_utf8_lossy(&bytes);
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
        let Some((at, first)) = lines.next() else { return Err(format!("{name}: the file is empty; delete it or restore it from a backup")) };
        let head: Value = serde_json::from_str(first).map_err(|e| format!("{name}:{}: {e}", at + 1))?;
        let tag = head.get("format").and_then(Value::as_str).ok_or_else(|| format!("{name}: not a CopperCraft settings file (there is no format)"))?;
        check_format(tag, &name)?;
        let mut out = Extra::default();
        for (at, line) in lines {
            let value: Value = serde_json::from_str(line).map_err(|e| format!("{name}:{}: {e}", at + 1))?;
            let field = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{name}:{}: the line has no `{key}`", at + 1));
            let entry = Entry { on: field("on")?, file: field("file")?, what: field("what")?, value: value.get("value").cloned().ok_or_else(|| format!("{name}:{}: the line has no `value`", at + 1))? };
            let key = (entry.file.clone(), entry.on.clone(), entry.what.clone());
            if let Some(old) = out.entries.insert(key, entry) {
                out.warnings.push(format!("{name}: the setting `{}` of {} on {} is there twice; the last is kept", old.what, old.file, old.on));
            }
        }
        Ok(out)
    }

    /// Save the settings to `path`: no entries means no file, and an existing file is removed.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        if self.entries.is_empty() {
            return match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(format!("{}: {e}", path.display())),
            };
        }
        let mut text = format!("{{\"format\":\"{FORMAT}\"}}\n");
        for e in self.entries.values() {
            let line = format!(
                "{{\"on\":{},\"file\":{},\"what\":{},\"value\":{}}}\n",
                serde_json::to_string(&e.on).map_err(|e| format!("{}: {e}", path.display()))?,
                serde_json::to_string(&e.file).map_err(|e| format!("{}: {e}", path.display()))?,
                serde_json::to_string(&e.what).map_err(|e| format!("{}: {e}", path.display()))?,
                serde_json::to_string(&e.value).map_err(|e| format!("{}: {e}", path.display()))?,
            );
            text.push_str(&line);
        }
        write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
    }

    /// Put a setting in, replacing one with the same object, file and name.
    pub fn set(&mut self, on: &str, file: &str, what: &str, value: impl Into<Value>) {
        let key = (file.to_string(), on.to_string(), what.to_string());
        self.entries.insert(key, Entry { on: on.to_string(), file: file.to_string(), what: what.to_string(), value: value.into() });
    }

    /// A setting's value.
    pub fn get(&self, on: &str, file: &str, what: &str) -> Option<&Value> {
        self.entries.get(&(file.to_string(), on.to_string(), what.to_string())).map(|e| &e.value)
    }

    /// The settings whose KiCad object is not in `ids`. They are only listed, never deleted.
    pub fn unmatched(&self, ids: &BTreeSet<String>) -> Vec<&Entry> {
        self.entries.values().filter(|e| !ids.contains(&e.on)).collect()
    }

    /// The settings of `project` that the KiCad files cannot hold. For now that is the boards'
    /// impedance profiles.
    pub fn take_from(project: &Project) -> Extra {
        let mut out = Extra::default();
        for b in &project.boards {
            if b.impedance.is_empty() {
                continue;
            }
            if let Ok(value) = serde_json::to_value(&b.impedance) {
                out.set("board", &kicad_board_file(b), "impedance", value);
            }
        }
        out
    }

    /// Put the settings this file holds back into `project`.
    pub fn put_into(&self, project: &mut Project) {
        for i in 0..project.boards.len() {
            let file = kicad_board_file(&project.boards[i]);
            let Some(e) = self.entries.get(&(file, "board".to_string(), "impedance".to_string())) else { continue };
            if let Ok(profiles) = serde_json::from_value::<Vec<ImpedanceProfile>>(e.value.clone()) {
                project.boards[i].impedance = profiles;
            }
        }
    }
}

/// The KiCad board file a board is saved as.
fn kicad_board_file(board: &Board) -> String {
    let stem = Path::new(&board.file).file_stem().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or(&board.name);
    format!("{stem}.kicad_pcb")
}

/// Check a header's format tag, naming a newer version in plain words.
fn check_format(found: &str, path: &str) -> Result<(), String> {
    let (kind, ver) = found.split_once(' ').unwrap_or((found, ""));
    if kind != "ccset" {
        return Err(format!("{path}: format `{found}` is not `{FORMAT}`"));
    }
    match ver.parse::<u32>() {
        Ok(1) => Ok(()),
        Ok(v) if v > 1 => Err(format!("{path} was saved by a newer CopperCraft and holds settings this version would lose (format `{found}`, this build reads `{FORMAT}`): update CopperCraft to open it")),
        _ => Err(format!("{path}: format `{found}` is not `{FORMAT}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::Id;
    use coppercraft_model::impedance::ProfileLayer;
    use coppercraft_model::pcb::{Board, Layer};
    use serde_json::json;
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn dir(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("coppercraft-extra-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }

    fn profiles() -> Vec<ImpedanceProfile> {
        vec![
            ImpedanceProfile {
                name: "50R".into(),
                differential: false,
                target: 50.0,
                gap: None,
                gap_ratio: None,
                solder_mask: true,
                layers: vec![ProfileLayer { layer: Layer::Copper(0), off: false, top_ref: None, bottom_ref: Some(Layer::Copper(1)) }],
            },
            ImpedanceProfile { name: "90R USB".into(), differential: true, target: 90.0, gap: Some(150_000), gap_ratio: Some(1.5), solder_mask: false, layers: vec![] },
        ]
    }

    #[test]
    fn saved_in_order_and_the_same_bytes_each_time() {
        let d = dir("save");
        let file = d.0.join("Demo.ccset");
        let mut e = Extra::default();
        e.set("board", "b.kicad_pcb", "z", json!(2));
        e.set("u1", "a.kicad_sch", "color", json!("red"));
        e.set("u1", "a.kicad_sch", "alpha", json!(true));
        e.write(&file).unwrap();
        let first = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = first.lines().collect();
        assert_eq!(lines[0], r#"{"format":"ccset 1"}"#);
        assert_eq!(lines[1], r#"{"on":"u1","file":"a.kicad_sch","what":"alpha","value":true}"#);
        assert_eq!(lines[2], r#"{"on":"u1","file":"a.kicad_sch","what":"color","value":"red"}"#);
        assert_eq!(lines[3], r#"{"on":"board","file":"b.kicad_pcb","what":"z","value":2}"#);
        assert_eq!(lines.len(), 4);
        let back = Extra::read(&file).unwrap();
        assert_eq!(back.get("u1", "a.kicad_sch", "color"), Some(&json!("red")));
        back.write(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), first);
    }

    #[test]
    fn no_entries_means_no_file() {
        let d = dir("none");
        let file = d.0.join("Demo.ccset");
        Extra::default().write(&file).unwrap();
        assert!(!file.exists());
        std::fs::write(&file, "not ours\n").unwrap();
        Extra::default().write(&file).unwrap();
        assert!(!file.exists());
        assert_eq!(Extra::read(&file).unwrap(), Extra::default());
    }

    #[test]
    fn a_newer_file_is_refused_with_a_plain_message() {
        let d = dir("newer");
        let file = d.0.join("Demo.ccset");
        std::fs::write(&file, "{\"format\":\"ccset 2\"}\n").unwrap();
        let e = Extra::read(&file).unwrap_err();
        assert!(e.contains("newer CopperCraft") && e.contains("update CopperCraft") && e.contains("ccset 2"), "{e}");
    }

    #[test]
    fn an_unknown_setting_is_kept_and_written_again() {
        let d = dir("unknown");
        let file = d.0.join("Demo.ccset");
        let text = "{\"format\":\"ccset 1\"}\n{\"on\":\"u1\",\"file\":\"a.kicad_pcb\",\"what\":\"mystery\",\"value\":{\"x\":1,\"y\":[true,null]}}\n";
        std::fs::write(&file, text).unwrap();
        let e = Extra::read(&file).unwrap();
        assert_eq!(e.get("u1", "a.kicad_pcb", "mystery"), Some(&json!({"x": 1, "y": [true, null]})));
        e.write(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn one_key_twice_keeps_the_last_and_says_so() {
        let d = dir("twice");
        let file = d.0.join("Demo.ccset");
        std::fs::write(&file, "{\"format\":\"ccset 1\"}\n{\"on\":\"u1\",\"file\":\"a.kicad_pcb\",\"what\":\"w\",\"value\":1}\n{\"on\":\"u1\",\"file\":\"a.kicad_pcb\",\"what\":\"w\",\"value\":2}\n").unwrap();
        let e = Extra::read(&file).unwrap();
        assert_eq!(e.get("u1", "a.kicad_pcb", "w"), Some(&json!(2)));
        assert!(e.warnings.iter().any(|w| w.contains("twice") && w.contains("last is kept")), "{:?}", e.warnings);
    }

    #[test]
    fn settings_of_gone_objects_are_listed_and_kept() {
        let mut e = Extra::default();
        e.set("old", "a.kicad_pcb", "w", json!(1));
        e.set("here", "a.kicad_pcb", "w", json!(2));
        let ids: BTreeSet<String> = ["here".to_string()].into_iter().collect();
        let gone = e.unmatched(&ids);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].on, "old");
        assert_eq!(e.get("old", "a.kicad_pcb", "w"), Some(&json!(1)), "unmatched does not delete");
    }

    #[test]
    fn impedance_profiles_survive_the_file() {
        let d = dir("impedance");
        let file = d.0.join("Demo.ccset");
        let mut p = Project::new("Demo");
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        p.boards.push(b.into());
        let e = Extra::take_from(&p);
        e.write(&file).unwrap();
        let back = Extra::read(&file).unwrap();
        let mut q = Project::new("Demo");
        q.boards.push(Board::new(Id(1), "Main").into());
        back.put_into(&mut q);
        assert_eq!(q.boards[0].impedance, profiles());
        assert!(Extra::take_from(&Project::new("Empty")).get("board", "Main.kicad_pcb", "impedance").is_none());
    }
}
