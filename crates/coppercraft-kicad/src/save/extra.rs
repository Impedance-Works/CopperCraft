//! What a KiCad project has no place for, kept in `<project>.ccset` beside it: a header line, then
//! one canonical JSON line per setting, sorted by file, object and name, so the same settings always
//! give the same bytes.

use coppercraft_model::impedance::ImpedanceProfile;
use coppercraft_model::pcb::Board;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

pub const EXT: &str = "ccset";
pub const FORMAT: &str = "ccset 1";

/// The settings file beside the KiCad project file, or board, `source`.
pub fn settings_of(source: &Path) -> std::path::PathBuf {
    source.with_extension(EXT)
}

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

    /// What the file is to hold; None when there is to be no file.
    pub fn text(&self) -> Option<String> {
        let quoted = |s: &str| Value::from(s).to_string();
        let line = |e: &Entry| format!("{{\"on\":{},\"file\":{},\"what\":{},\"value\":{}}}\n", quoted(&e.on), quoted(&e.file), quoted(&e.what), e.value);
        (!self.entries.is_empty()).then(|| format!("{{\"format\":\"{FORMAT}\"}}\n{}", self.entries.values().map(line).collect::<String>()))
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

    /// Take the settings of `board`, which is saved as `file`, that the KiCad files cannot hold:
    /// for now its impedance profiles. Returns what went in. Other entries stay as they are.
    pub fn take(&mut self, board: &Board, file: &str) -> Vec<String> {
        if board.impedance.is_empty() {
            let key = (file.to_string(), ON_BOARD.to_string(), IMPEDANCE.to_string());
            // One that could not be read is not one that was taken away here.
            if self.entries.get(&key).is_some_and(|e| serde_json::from_value::<Vec<ImpedanceProfile>>(e.value.clone()).is_ok()) {
                self.entries.remove(&key);
            }
            return vec![];
        }
        let Ok(value) = serde_json::to_value(&board.impedance) else { return vec![] };
        self.set(ON_BOARD, file, IMPEDANCE, value);
        let names: Vec<&str> = board.impedance.iter().map(|p| p.name.as_str()).collect();
        vec![format!("{file}: impedance profiles {}", names.join(", "))]
    }

    /// Put the settings back into `board`, which was read from `file`. Returns one line for each
    /// entry that was not used: they stay in the file.
    pub fn put_into(&self, board: &mut Board, file: &str) -> Vec<String> {
        let mut unused = vec![];
        for e in self.entries.values() {
            let why = if e.file != file || e.on != ON_BOARD {
                "matches nothing in the KiCad files"
            } else if e.what != IMPEDANCE {
                "is not one this version knows"
            } else {
                match serde_json::from_value::<Vec<ImpedanceProfile>>(e.value.clone()) {
                    Ok(profiles) => {
                        board.impedance = profiles;
                        continue;
                    }
                    Err(_) => "cannot be read",
                }
            };
            unused.push(format!("the setting `{}` of {} on {} {why}; it is kept in the file", e.what, e.file, e.on));
        }
        unused
    }
}

const ON_BOARD: &str = "board";
const IMPEDANCE: &str = "impedance";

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
    use coppercraft_model::pcb::Layer;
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

    fn save(e: &Extra, file: &std::path::Path) {
        std::fs::write(file, e.text().unwrap()).unwrap();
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
        save(&e, &file);
        let first = std::fs::read_to_string(&file).unwrap();
        let lines: Vec<&str> = first.lines().collect();
        assert_eq!(lines[0], r#"{"format":"ccset 1"}"#);
        assert_eq!(lines[1], r#"{"on":"u1","file":"a.kicad_sch","what":"alpha","value":true}"#);
        assert_eq!(lines[2], r#"{"on":"u1","file":"a.kicad_sch","what":"color","value":"red"}"#);
        assert_eq!(lines[3], r#"{"on":"board","file":"b.kicad_pcb","what":"z","value":2}"#);
        assert_eq!(lines.len(), 4);
        let back = Extra::read(&file).unwrap();
        assert_eq!(back.get("u1", "a.kicad_sch", "color"), Some(&json!("red")));
        save(&back, &file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), first);
    }

    #[test]
    fn no_entries_means_no_file() {
        assert_eq!(Extra::default().text(), None);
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
        save(&e, &file);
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
    fn what_cannot_be_put_back_is_listed() {
        let mut e = Extra::default();
        e.set("gone-uuid", "a.kicad_pcb", "w", json!(1));
        e.set("board", "a.kicad_pcb", "later", json!(2));
        e.set("board", "a.kicad_pcb", "impedance", json!("not profiles"));
        e.set("board", "other.kicad_pcb", "impedance", json!([]));
        let mut b = Board::new(Id(1), "Main");
        let said = e.put_into(&mut b, "a.kicad_pcb");
        assert_eq!(said.len(), 4, "{said:?}");
        assert!(said.iter().any(|l| l.contains("cannot be read")), "{said:?}");
        assert_eq!(e.get("gone-uuid", "a.kicad_pcb", "w"), Some(&json!(1)), "nothing is deleted");
    }

    #[test]
    fn impedance_profiles_survive_the_file() {
        let d = dir("impedance");
        let file = d.0.join("Demo.ccset");
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        let mut e = Extra::default();
        let said = e.take(&b, "Demo.kicad_pcb");
        assert!(said.len() == 1 && said[0].contains("50R, 90R USB"), "{said:?}");
        save(&e, &file);
        let mut q = Board::new(Id(1), "Main");
        assert_eq!(Extra::read(&file).unwrap().put_into(&mut q, "Demo.kicad_pcb"), Vec::<String>::new());
        assert_eq!(q.impedance, profiles());
        b.impedance.clear();
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty() && e.text().is_none());
    }
}
