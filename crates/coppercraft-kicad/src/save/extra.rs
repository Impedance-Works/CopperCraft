//! What a KiCad project has no place for, kept in `<project>.ccset` beside it: a header line, then
//! one canonical JSON line per setting, sorted by file, object and name, so the same settings always
//! give the same bytes. An unchanged file keeps every byte it was read with, including keys this
//! version does not know, and a file this version cannot read is kept verbatim with a warning.

use super::custom;
use super::form;
use super::own::is_own;
use super::rules::copper;
use super::settings;
use coppercraft_model::impedance::ImpedanceProfile;
use coppercraft_model::pcb::{Board, Rule, RuleKind};
use coppercraft_model::rules::RuleSet;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

pub const EXT: &str = "ccset";
pub const FORMAT: &str = "ccset 1";

/// The settings file beside the KiCad project file, or board, `source`.
pub fn settings_of(source: &Path) -> std::path::PathBuf {
    source.with_extension(EXT)
}

/// The rules of each board in the KiCad project at `source`, before any `.ccset` rules are put
/// back into it.
pub fn native_rules(source: &Path) -> Result<Vec<Vec<Rule>>, String> {
    let imported = crate::project::import_project(source)?;
    Ok(imported.project.boards.iter().map(|b| b.rules.clone()).collect())
}

/// What taking a board's settings did: descriptions of the settings kept, and warnings for rules
/// that failed, were invalid, or conflict.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Taken {
    /// One line for each setting taken or kept in the sidecar.
    pub held: Vec<String>,
    /// The same settings by the names [`super::Unwritten::object`] has for them.
    pub objects: Vec<String>,
    /// One warning for each rule that failed, was invalid, or conflicts, once each.
    pub warnings: Vec<String>,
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
    /// Keys on the line that this version does not know, kept when the file is written again.
    extra: BTreeMap<String, Value>,
}

/// Where a rule kept in the sidecar last came from when it was put into a board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The KiCad files already had a rule of that name: the sidecar one is unused.
    Native,
    /// The rule was put back from the sidecar and is the board's own.
    Sidecar,
}

/// The settings kept beside a KiCad project, and what was found wrong with their file.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    entries: BTreeMap<(String, String, String), Entry>,
    pub warnings: Vec<String>,
    /// What `put_into` saw of the board's own rules, by file, object, setting and rule.
    origins: RefCell<BTreeMap<(String, String, String, String), Origin>>,
    /// The bytes the file had when it was read, so an unchanged file keeps every byte.
    original: Option<Vec<u8>>,
    /// The entries and header keys as they were read, to tell whether anything changed.
    entries_before: BTreeMap<(String, String, String), Entry>,
    header: BTreeMap<String, Value>,
    header_before: BTreeMap<String, Value>,
    /// The file could not be read, so it is kept verbatim and settings are not merged into it.
    verbatim: bool,
}

impl PartialEq for Extra {
    fn eq(&self, other: &Extra) -> bool {
        self.entries == other.entries && self.warnings == other.warnings
    }
}

impl Extra {
    /// The settings in the file at `path`, refusing a link before anything is written. A file this
    /// version cannot read is kept verbatim with a warning.
    pub fn read_checked(path: &Path) -> Result<Extra, String> {
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_symlink() => return Err(format!("nothing was written: {} is a link to a file elsewhere; put the file itself there, or write a copy with export.kicad", path.display())),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("nothing was written: {}: {e}", path.display())),
        }
        Extra::read(path).map_err(|e| format!("nothing was written: {e}"))
    }

    /// The settings in the file at `path`: none when there is no file. A file this version cannot
    /// read is kept verbatim with a warning, so nothing in it is lost.
    pub fn read(path: &Path) -> Result<Extra, String> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Extra::default()),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let mut out = Extra { original: Some(bytes.clone()), ..Extra::default() };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return Ok(out.unreadable(format!("{name}: the file is not text")));
        };
        match parse(text, &name) {
            Ok((header, entries, warnings)) => {
                out.header_before = header.clone();
                out.header = header;
                out.entries_before = entries.clone();
                out.entries = entries;
                out.warnings = warnings;
                Ok(out)
            }
            Err(why) => Ok(out.unreadable(why)),
        }
    }

    /// Keep the file as it was when it cannot be read, and say why merging into it was not done.
    fn unreadable(mut self, why: String) -> Extra {
        self.entries.clear();
        self.entries_before.clear();
        self.header.clear();
        self.header_before.clear();
        self.verbatim = true;
        let line = format!("{why}; the settings file is kept verbatim and new settings cannot be merged into it");
        say_once(&mut self.warnings, line);
        self
    }

    /// Whether the entries and header are as they were read.
    fn untouched(&self) -> bool {
        self.original.is_some() && self.entries == self.entries_before && self.header == self.header_before
    }

    /// The header line as it is written, with any keys this version does not know.
    fn header_text(&self) -> String {
        let quoted = |s: &str| Value::from(s).to_string();
        let mut line = format!("{{\"format\":\"{FORMAT}\"");
        for (key, value) in &self.header {
            line.push(',');
            line.push_str(&quoted(key));
            line.push(':');
            line.push_str(&value.to_string());
        }
        line.push_str("}\n");
        line
    }

    /// The bytes the file is to hold; None when there is to be no file.
    pub fn bytes(&self) -> Option<Vec<u8>> {
        if self.verbatim {
            return self.original.clone();
        }
        let bare_header = self.header_text().into_bytes();
        // A file holding only the canonical header is empty, so it goes too; a header-only file
        // with unknown keys or its own formatting is kept as it was.
        let empty = self.entries.is_empty() && self.header.is_empty();
        if self.untouched() {
            if empty && self.original.as_deref() == Some(bare_header.as_slice()) {
                return None;
            }
            return self.original.clone();
        }
        if self.entries.is_empty() {
            // A file that had settings before and now has none is removed, unless it holds keys
            // this version does not know: then its header is kept rather than losing them.
            if self.original.is_some() && !self.header.is_empty() {
                return Some(bare_header);
            }
            return None;
        }
        let quoted = |s: &str| Value::from(s).to_string();
        let line = |e: &Entry| {
            let mut line = format!("{{\"on\":{},\"file\":{},\"what\":{},\"value\":{}", quoted(&e.on), quoted(&e.file), quoted(&e.what), e.value);
            for (key, value) in &e.extra {
                line.push(',');
                line.push_str(&quoted(key));
                line.push(':');
                line.push_str(&value.to_string());
            }
            line.push_str("}\n");
            line
        };
        Some(format!("{}{}", self.header_text(), self.entries.values().map(line).collect::<String>()).into_bytes())
    }

    /// What the file is to hold when it is text; None when there is to be no file or it holds
    /// bytes that are not UTF-8. Use [`Extra::bytes`] to write it unchanged.
    pub fn text(&self) -> Option<String> {
        self.bytes().and_then(|bytes| String::from_utf8(bytes).ok())
    }

    /// Put a setting in, replacing one with the same object, file and name.
    pub fn set(&mut self, on: &str, file: &str, what: &str, value: impl Into<Value>) {
        let key = (file.to_string(), on.to_string(), what.to_string());
        let extra = self.entries.get(&key).map(|e| e.extra.clone()).unwrap_or_default();
        self.entries.insert(key, Entry { on: on.to_string(), file: file.to_string(), what: what.to_string(), value: value.into(), extra });
    }

    /// A setting's value.
    pub fn get(&self, on: &str, file: &str, what: &str) -> Option<&Value> {
        self.entries.get(&(file.to_string(), on.to_string(), what.to_string())).map(|e| &e.value)
    }

    /// Whether taking `board` as `file` needs the rules the KiCad files held before the `.ccset`
    /// was put back, to tell a conflicting rule from one that is used and was edited here.
    pub fn baseline_needed(&self, board: &Board, file: &str) -> bool {
        let key = (file.to_string(), ON_BOARD.to_string(), RULES.to_string());
        let Some(entry) = self.entries.get(&key) else { return false };
        let Ok(stored) = stored_items(&entry.value) else { return false };
        stored.iter().filter(|item| !item.dormant()).any(|item| {
            let matches: Vec<usize> = board.rules.iter().enumerate().filter(|(_, r)| same_rule(r, &item.rule)).map(|(i, _)| i).collect();
            matches.is_empty() || !matches.iter().any(|&i| board.rules[i] == item.rule)
        })
    }

    /// Take the settings of `board`, which is saved as `file`, that the KiCad files cannot hold:
    /// its impedance profiles and the rules newly authored here that KiCad cannot express. Returns
    /// what went in. Other entries stay as they are.
    pub fn take(&mut self, board: &Board, file: &str) -> Vec<String> {
        self.take_lines(board, file, None)
    }

    /// Take the settings of `board` as [`Extra::take`] does, keeping the descriptions of settings
    /// from the warnings for rules that failed, were invalid, or conflict.
    pub fn take_outcome(&mut self, board: &Board, file: &str) -> Taken {
        self.take_against(board, file, None)
    }

    /// [`Extra::take`], with `native` the rules each board of the KiCad project held before the
    /// `.ccset` rules were put back into it. A `.ccset` rule of the same name as a native rule
    /// with another definition was never used; deleting the native rule must not take it away.
    pub fn take_with_native(&mut self, board: &Board, file: &str, native: &[Rule]) -> Vec<String> {
        self.take_lines(board, file, Some(native))
    }

    /// [`Extra::take_outcome`], with the rules each board of the KiCad project held before the
    /// `.ccset` rules were put back into it.
    pub fn take_with_native_outcome(&mut self, board: &Board, file: &str, native: &[Rule]) -> Taken {
        self.take_against(board, file, Some(native))
    }

    /// Merge `board`, saved as `file`, into these settings as a save does. `native` gives the rules
    /// the KiCad files held before any `.ccset` rules were put back; it is only called when they
    /// are needed to tell an unused sidecar rule from one edited here.
    pub fn take_for_save<F>(&mut self, board: &Board, file: &str, native: F) -> Result<Taken, String>
    where
        F: FnOnce() -> Result<Vec<Rule>, String>,
    {
        if self.baseline_needed(board, file) {
            let rules = native()?;
            Ok(self.take_with_native_outcome(board, file, &rules))
        } else {
            Ok(self.take_outcome(board, file))
        }
    }

    fn take_lines(&mut self, board: &Board, file: &str, native: Option<&[Rule]>) -> Vec<String> {
        let taken = self.take_against(board, file, native);
        taken.held.into_iter().chain(taken.warnings).collect()
    }

    fn take_against(&mut self, board: &Board, file: &str, native: Option<&[Rule]>) -> Taken {
        if self.verbatim {
            return Taken::default();
        }
        let mut held = vec![];
        let mut objects = vec![];
        let mut warnings = vec![];
        if board.impedance.is_empty() {
            let key = (file.to_string(), ON_BOARD.to_string(), IMPEDANCE.to_string());
            // One that could not be read is not one that was taken away here.
            if self.entries.get(&key).is_some_and(|e| serde_json::from_value::<Vec<ImpedanceProfile>>(e.value.clone()).is_ok()) {
                self.entries.remove(&key);
            }
        } else if let Ok(value) = serde_json::to_value(&board.impedance) {
            self.set(ON_BOARD, file, IMPEDANCE, value);
            let names: Vec<&str> = board.impedance.iter().map(|p| p.name.as_str()).collect();
            held.push(format!("{file}: impedance profiles {}", names.join(", ")));
            objects.push(format!("{ON_BOARD} {IMPEDANCE}"));
        }
        let rules = unsupported(board);
        let key = (file.to_string(), ON_BOARD.to_string(), RULES.to_string());
        let prior = self.entries.get(&key).map(|e| e.value.clone());
        let stored = match &prior {
            Some(value) => match stored_items(value) {
                Ok(stored) => Some(stored),
                Err(()) => {
                    for (_, r) in &rules {
                        let name = rule_name(r);
                        say_once(&mut warnings, format!("{file}: rule {name} ({}) was not saved in the .ccset file: the rules already there cannot be read, so they are left as they are", r.kind()));
                    }
                    None
                }
            },
            None => Some(vec![]),
        };
        if let Some(stored) = stored {
            let mut board_taken = vec![false; board.rules.len()];
            let mut kept: Vec<(usize, Value)> = vec![];
            let mut origins_after: Vec<(String, Origin)> = vec![];
            let mut dropped = false;
            let mut edited = false;
            let mut conflicts: Vec<(usize, Rule)> = vec![];
            for entry in &stored {
                let matches: Vec<usize> = board.rules.iter().enumerate().filter(|(_, r)| same_rule(r, &entry.rule)).map(|(i, _)| i).collect();
                let native_conflict = native.is_some_and(|was| was.iter().any(|r| same_rule(r, &entry.rule) && *r != entry.rule));
                let origin = self.origins.borrow().get(&(file.to_string(), ON_BOARD.to_string(), RULES.to_string(), rule_key(&entry.rule))).copied();
                if matches.is_empty() {
                    let dormant = entry.dormant();
                    let name = rule_name(&entry.rule);
                    if dormant || origin == Some(Origin::Native) || native_conflict || (native.is_none() && origin.is_none()) {
                        // Keep the .ccset entry as it was, or make it dormant, so that deleting a
                        // native rule cannot put its old conflicting definition into the board.
                        let value = if dormant { entry.item() } else { entry.dormant_item() };
                        kept.push((entry.at, value));
                        origins_after.push((rule_key(&entry.rule), Origin::Native));
                        if !dormant {
                            edited = true;
                        }
                        if dormant {
                            say_once(&mut warnings, format!("{file}: rule {name} ({}) is kept dormant in the .ccset file and is not put back into the board; add it again where it is wanted, or remove it from the .ccset file", entry.rule.kind()));
                        } else if native.is_none() && origin.is_none() && !native_conflict {
                            say_once(&mut warnings, format!("{file}: rule {name} ({}) is kept dormant in the .ccset file: the KiCad files could not be checked to tell whether it is still used", entry.rule.kind()));
                        } else {
                            say_once(&mut warnings, format!("{file}: rule {name} ({}) is kept dormant in the .ccset file: the KiCad rule of that name was deleted here, and its .ccset definition was not put into the board", entry.rule.kind()));
                        }
                        continue;
                    }
                    // A rule that is no longer in the board was taken away here.
                    dropped = true;
                    continue;
                }
                matches.iter().for_each(|&i| board_taken[i] = true);
                if matches.iter().any(|&i| board.rules[i] == entry.rule) {
                    // It is in the board as it was saved. Keep it only while KiCad cannot express it.
                    if !matches.iter().any(|&i| board.rules[i] == entry.rule && rules.iter().any(|(at, _)| *at == i)) {
                        dropped = true;
                        continue;
                    }
                    let value = if entry.dormant() { entry.item_without_dormant() } else { entry.item() };
                    if entry.dormant() {
                        edited = true;
                    }
                    kept.push((entry.at, value));
                    origins_after.push((rule_key(&entry.rule), Origin::Sidecar));
                    continue;
                }
                if entry.dormant() {
                    // It stays dormant while the KiCad files have another definition of its name.
                    conflicts.extend(matches.iter().map(|&i| (i, entry.rule.clone())));
                    kept.push((entry.at, entry.item()));
                    origins_after.push((rule_key(&entry.rule), Origin::Native));
                    continue;
                }
                let local = match origin {
                    Some(origin) => origin == Origin::Sidecar,
                    None if native_conflict => false,
                    None if native.is_some() => true,
                    // A rule KiCad can express is the KiCad files' own; one it cannot only came from here.
                    None => matches.iter().all(|&i| rules.iter().any(|(at, _)| *at == i)),
                };
                if local {
                    if let Some(at) = matches.iter().copied().find(|&i| rules.iter().any(|(other, _)| *other == i)) {
                        // KiCad still cannot express it: the rule's new values are saved here.
                        let rule = &board.rules[at];
                        match entry.with_rule(at, rule) {
                            Some(value) => {
                                kept.push((at, value));
                                origins_after.push((rule_key(rule), Origin::Sidecar));
                                edited = true;
                            }
                            None => {
                                let name = rule_name(&entry.rule);
                                say_once(&mut warnings, format!("{file}: rule {name} ({}) was not saved in the .ccset file: it could not be written there", entry.rule.kind()));
                                kept.push((entry.at, entry.item()));
                                origins_after.push((rule_key(&entry.rule), Origin::Sidecar));
                            }
                        }
                    } else {
                        // KiCad can write it itself now, so it no longer needs the .ccset.
                        dropped = true;
                    }
                } else {
                    // The KiCad files have another definition of this name: the saved one stays unused.
                    conflicts.extend(matches.iter().map(|&i| (i, entry.rule.clone())));
                    kept.push((entry.at, entry.item()));
                    origins_after.push((rule_key(&entry.rule), Origin::Native));
                }
            }
            let mut added = false;
            for (at, rule) in &rules {
                if board_taken[*at] {
                    continue;
                }
                match serde_json::to_value(rule) {
                    Ok(rule_value) => {
                        kept.push((*at, serde_json::json!({"at": at, "rule": rule_value})));
                        origins_after.push((rule_key(rule), Origin::Sidecar));
                        added = true;
                    }
                    Err(_) => {
                        let name = rule_name(rule);
                        say_once(&mut warnings, format!("{file}: rule {name} ({}) was not saved in the .ccset file: it could not be written there", rule.kind()));
                    }
                }
            }
            for (at, rule) in &rules {
                if conflicts.iter().any(|(i, _)| i == at) {
                    continue;
                }
                let name = rule_name(rule);
                held.push(format!("{file}: rule {name} ({}) is kept in the .ccset file, as KiCad cannot express it", rule.kind()));
                objects.push(format!("rule {name}"));
            }
            for (_, stored_rule) in &conflicts {
                let name = rule_name(stored_rule);
                let line = format!("{file}: rule {name} ({}) is also in the KiCad files with another definition; the KiCad one is kept and the one in the .ccset file stays as it is", stored_rule.kind());
                say_once(&mut warnings, line);
            }
            if kept.is_empty() {
                if prior.is_some() {
                    self.entries.remove(&key);
                }
            } else if added || dropped || edited {
                kept.sort_by_key(|(at, _)| *at);
                self.set(ON_BOARD, file, RULES, Value::Array(kept.into_iter().map(|(_, value)| value).collect()));
            }
            let mut origins = self.origins.borrow_mut();
            origins.retain(|k, _| !(k.0.as_str() == file && k.1.as_str() == ON_BOARD && k.2.as_str() == RULES));
            for (rule, origin) in origins_after {
                origins.insert((file.to_string(), ON_BOARD.to_string(), RULES.to_string(), rule), origin);
            }
        }
        Taken { held, objects, warnings }
    }

    /// Put the settings back into `board`, which was read from `file`. Returns one line for each
    /// entry that was not used: they stay in the file.
    pub fn put_into(&self, board: &mut Board, file: &str) -> Vec<String> {
        let mut unused = vec![];
        for e in self.entries.values() {
            if e.file == file && e.on == ON_BOARD && e.what == RULES {
                let rules = match stored_items(&e.value) {
                    Ok(rules) => rules,
                    Err(()) => {
                        unused.push(format!("the setting `{}` of {} on {} cannot be read; it is kept in the file", e.what, e.file, e.on));
                        continue;
                    }
                };
                for item in rules {
                    let dormant = item.dormant();
                    let (at, rule) = (item.at, item.rule);
                    let name = if rule.name().is_empty() { rule.kind().to_string() } else { rule.name().to_string() };
                    let origin = (e.file.clone(), e.on.clone(), e.what.clone(), rule_key(&rule));
                    if dormant {
                        if let Some(i) = board.rules.iter().position(|r| same_rule(r, &rule)) {
                            if board.rules[i] != rule {
                                self.origins.borrow_mut().insert(origin, Origin::Native);
                                unused.push(format!("the rule {name} of {} on {} is also in the KiCad files with another definition; the KiCad one is kept and the one in the .ccset file is not put back", e.file, e.on));
                            } else {
                                self.origins.borrow_mut().insert(origin, Origin::Sidecar);
                            }
                        } else {
                            self.origins.borrow_mut().insert(origin, Origin::Native);
                            unused.push(format!("the rule {name} of {} on {} is dormant in the .ccset file and is not put back into the board; add it again where it is wanted, or remove it from the .ccset file", e.file, e.on));
                        }
                        continue;
                    }
                    if let Some(i) = board.rules.iter().position(|r| same_rule(r, &rule)) {
                        if board.rules[i] != rule {
                            self.origins.borrow_mut().insert(origin, Origin::Native);
                            unused.push(format!("the rule {name} of {} on {} is also in the KiCad files with another definition; the KiCad one is kept and the one in the .ccset file is not put back", e.file, e.on));
                        } else {
                            self.origins.borrow_mut().insert(origin, Origin::Sidecar);
                        }
                        continue;
                    }
                    self.origins.borrow_mut().insert(origin, Origin::Sidecar);
                    // The place it had among the board's rules, as far as the rules the KiCad files
                    // hold leave room for it.
                    let at = at.min(board.rules.len());
                    board.rules.insert(at, rule);
                }
                continue;
            }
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
const RULES: &str = "rules";
const DORMANT: &str = "dormant";

fn say_once(lines: &mut Vec<String>, line: String) {
    if !lines.contains(&line) {
        lines.push(line);
    }
}

/// The rules of `board` that KiCad cannot express and that were not just a new board's defaults.
fn unsupported(board: &Board) -> Vec<(usize, Rule)> {
    let names = form::Names { copper: copper(board), renamed: vec![] };
    board.rules.iter().enumerate()
        .filter(|(_, r)| !is_own(r, &[board]) && !is_default(r))
        .filter(|(_, r)| !kicad_can_say(r, board, &names))
        .map(|(at, r)| (at, r.clone()))
        .collect()
}

/// Whether `r` is one of the rules a new board starts with, left as it was but for the place that
/// rules added above or below it gave it.
fn is_default(r: &Rule) -> bool {
    let mine: Vec<(&str, &str)> = r.props().iter().filter(|(k, _)| !k.eq_ignore_ascii_case("PRIORITY") && !k.eq_ignore_ascii_case("UNIQUEID")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
    [RuleSet::starter(), RuleSet::altium_defaults()].iter().any(|set| set.rules.iter().any(|d| {
        let theirs: Vec<(&str, &str)> = d.props().iter().filter(|(k, _)| !k.eq_ignore_ascii_case("PRIORITY") && !k.eq_ignore_ascii_case("UNIQUEID")).map(|(k, v)| (k.as_str(), v.as_str())).collect();
        theirs == mine
    }))
}

/// Whether one of the checks the project settings turn on and off is the rule of `kind`.
fn is_check(kind: &RuleKind) -> bool {
    crate::project::rules::CHECKS.iter().any(|(_, kinds)| kinds.contains(kind))
}

/// Whether the KiCad files have a place for `r`: the settings, the board setup, or a custom rule.
fn kicad_can_say(r: &Rule, board: &Board, names: &form::Names) -> bool {
    if is_own(r, &[board]) {
        return true;
    }
    let entries = form::entries(std::iter::once(r), names);
    if entries.is_empty() {
        return true;
    }
    let whole = entries.iter().any(|e| e.scopes[0].is_empty() && e.scopes[1].is_empty());
    if whole && (is_check(&r.kind()) || matches!(r.kind(), RuleKind::ShortCircuit | RuleKind::UnRoutedNet | RuleKind::ModifiedPolygon | RuleKind::PolygonConnect)) {
        return true;
    }
    if entries.iter().any(|e| settings::fits(e)) {
        return true;
    }
    custom::written(&entries, names, &|n| n.to_string(), None).is_ok()
}

/// One rule as the rules entry holds it, with the value to write back as it was.
struct StoredItem {
    at: usize,
    rule: Rule,
    shape: Shape,
}

enum Shape {
    /// A rule from a plain list written by an older file.
    Plain(Value),
    /// The item as it was in the file, with any keys this version does not know.
    Item(Value),
}

impl StoredItem {
    fn item(&self) -> Value {
        match &self.shape {
            Shape::Plain(rule) => serde_json::json!({"at": self.at, "rule": rule}),
            Shape::Item(item) => item.clone(),
        }
    }

    /// Whether the item is kept beside the KiCad files without being put back into the board.
    fn dormant(&self) -> bool {
        matches!(&self.shape, Shape::Item(item) if item.get(DORMANT).and_then(Value::as_bool) == Some(true))
    }

    fn dormant_item(&self) -> Value {
        match &self.shape {
            Shape::Plain(rule) => serde_json::json!({"at": self.at, "rule": rule, DORMANT: true}),
            Shape::Item(item) => {
                let mut item = item.clone();
                if let Some(map) = item.as_object_mut() {
                    map.insert(DORMANT.into(), Value::Bool(true));
                }
                item
            }
        }
    }

    fn item_without_dormant(&self) -> Value {
        match &self.shape {
            Shape::Plain(rule) => serde_json::json!({"at": self.at, "rule": rule}),
            Shape::Item(item) => {
                let mut item = item.clone();
                if let Some(map) = item.as_object_mut() {
                    map.remove(DORMANT);
                }
                item
            }
        }
    }

    /// This item with another rule, keeping any keys this version does not know.
    fn with_rule(&self, at: usize, rule: &Rule) -> Option<Value> {
        let rule = serde_json::to_value(rule).ok()?;
        match &self.shape {
            Shape::Plain(_) => Some(serde_json::json!({"at": at, "rule": rule})),
            Shape::Item(item) => {
                let mut item = item.clone();
                let map = item.as_object_mut()?;
                map.insert("at".into(), Value::from(at));
                map.insert("rule".into(), rule);
                Some(item)
            }
        }
    }
}

/// The items an entry holds, or why it cannot be read. A plain list of rules from an older file is
/// read too.
fn stored_items(v: &Value) -> Result<Vec<StoredItem>, ()> {
    let list = v.as_array().ok_or(())?;
    if let Ok(rules) = list.iter().map(|item| serde_json::from_value::<Rule>(item.clone())).collect::<Result<Vec<Rule>, _>>() {
        return Ok(list.iter().zip(rules).enumerate().map(|(at, (raw, rule))| StoredItem { at, rule, shape: Shape::Plain(raw.clone()) }).collect());
    }
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let at = item.get("at").and_then(Value::as_u64).ok_or(())? as usize;
        let rule = serde_json::from_value::<Rule>(item.get("rule").cloned().ok_or(())?).map_err(|_| ())?;
        out.push(StoredItem { at, rule, shape: Shape::Item(item.clone()) });
    }
    Ok(out)
}

/// A rule's name for a message: its own, or its kind when it has none.
fn rule_name(r: &Rule) -> String {
    if r.name().is_empty() { r.kind().to_string() } else { r.name().to_string() }
}

/// A rule's own identity across edits, for telling where a sidecar rule went.
fn rule_key(r: &Rule) -> String {
    format!("{}\0{}", r.name().to_ascii_lowercase(), r.unique_id().to_ascii_lowercase())
}

/// Whether a rule the KiCad files hold is the one `r`: by its name, or its id when it has no name.
fn same_rule(a: &Rule, b: &Rule) -> bool {
    let (an, bn) = (a.name(), b.name());
    if !an.is_empty() && !bn.is_empty() {
        return an.eq_ignore_ascii_case(bn);
    }
    !a.unique_id().is_empty() && a.unique_id().eq_ignore_ascii_case(b.unique_id())
}

/// The header keys beyond `format`, the entries and any warnings of a settings file.
fn parse(text: &str, name: &str) -> Result<(BTreeMap<String, Value>, BTreeMap<(String, String, String), Entry>, Vec<String>), String> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let Some((at, first)) = lines.next() else { return Err(format!("{name}: the file is empty; delete it or restore it from a backup")) };
    let head: Value = serde_json::from_str(first).map_err(|e| format!("{name}:{}: {e}", at + 1))?;
    let obj = head.as_object().ok_or_else(|| format!("{name}:{}: the header is not a JSON object", at + 1))?;
    let tag = obj.get("format").and_then(Value::as_str).ok_or_else(|| format!("{name}: not a CopperCraft settings file (there is no format)"))?;
    check_format(tag, name)?;
    let header: BTreeMap<String, Value> = obj.iter().filter(|(k, _)| k.as_str() != "format").map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut entries: BTreeMap<(String, String, String), Entry> = BTreeMap::new();
    let mut warnings = vec![];
    for (at, line) in lines {
        let value: Value = serde_json::from_str(line).map_err(|e| format!("{name}:{}: {e}", at + 1))?;
        let field = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{name}:{}: the line has no `{key}`", at + 1));
        let extra: BTreeMap<String, Value> = value.as_object().map(|map| map.iter().filter(|(k, _)| !matches!(k.as_str(), "on" | "file" | "what" | "value")).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        let entry = Entry {
            on: field("on")?,
            file: field("file")?,
            what: field("what")?,
            value: value.get("value").cloned().ok_or_else(|| format!("{name}:{}: the line has no `value`", at + 1))?,
            extra,
        };
        let key = (entry.file.clone(), entry.on.clone(), entry.what.clone());
        if let Some(old) = entries.insert(key, entry) {
            warnings.push(format!("{name}: the setting `{}` of {} on {} is there twice; the last is kept", old.what, old.file, old.on));
        }
    }
    Ok((header, entries, warnings))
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
    fn a_newer_file_is_kept_verbatim_with_a_warning() {
        let d = dir("newer");
        let file = d.0.join("Demo.ccset");
        let text = "{\"format\":\"ccset 2\"}\n{\"on\":\"board\",\"file\":\"Demo.kicad_pcb\",\"what\":\"future\",\"value\":{\"keep\":true}}\n";
        std::fs::write(&file, text).unwrap();
        let mut e = Extra::read(&file).unwrap();
        assert!(e.warnings.iter().any(|w| w.contains("newer CopperCraft") && w.contains("update CopperCraft") && w.contains("ccset 2") && w.contains("cannot be merged") && w.contains("kept verbatim")), "{:?}", e.warnings);
        assert_eq!(e.text().as_deref(), Some(text));
        assert_eq!(e.get("board", "Demo.kicad_pcb", "future"), None);
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(e.text().as_deref(), Some(text), "the kept sidecar changed");
    }

    #[test]
    fn unchanged_files_keep_every_byte_and_only_a_bare_canonical_header_is_dropped() {
        let d = dir("bytes");
        let file = d.0.join("Bare.ccset");
        let bare = "{\"format\":\"ccset 1\"}\n";
        std::fs::write(&file, bare).unwrap();
        let mut e = Extra::read(&file).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        let mut b = Board::new(Id(1), "Main");
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(e.text(), None, "a bare canonical header-only file stayed");

        let file = d.0.join("Formatting.ccset");
        let formatting_only = "{\"format\": \"ccset 1\"}\n\n";
        std::fs::write(&file, formatting_only).unwrap();
        let mut e = Extra::read(&file).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(e.text().as_deref(), Some(formatting_only), "formatting-only header file changed");

        let file = d.0.join("Header.ccset");
        let header_only = "{\"format\": \"ccset 1\", \"future\": {\"keep\": true}}\n\n";
        std::fs::write(&file, header_only).unwrap();
        let mut e = Extra::read(&file).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!(e.text().as_deref(), Some(header_only), "header-only file or formatting changed");
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(e.text().as_deref(), Some(header_only));

        let file = d.0.join("Format.ccset");
        let text = "{\"format\":\"ccset 1\",\"future\":1}\n\n{\"on\":\"gone-uuid\",\"file\":\"Demo.kicad_pcb\",\"what\":\"mystery\",\"value\":{\"x\":1},\"note\":\"keep\"}\n";
        std::fs::write(&file, text).unwrap();
        let mut e = Extra::read(&file).unwrap();
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
        assert_eq!(e.text().as_deref(), Some(text));
        b.impedance = profiles();
        let said = e.take(&b, "Demo.kicad_pcb");
        assert!(said.len() == 1, "{said:?}");
        let written = e.text().unwrap();
        let head: Value = serde_json::from_str(written.lines().next().unwrap()).unwrap();
        assert_eq!(head.get("format"), Some(&json!("ccset 1")));
        assert_eq!(head.get("future"), Some(&json!(1)), "unknown header key lost");
        let mystery = written.lines().find(|l| l.contains("\"mystery\"")).unwrap();
        let line: Value = serde_json::from_str(mystery).unwrap();
        assert_eq!(line.get("note"), Some(&json!("keep")), "unknown entry key lost: {mystery}");
        assert_eq!(line.get("value"), Some(&json!({"x": 1})));
        save(&e, &file);
        let back = Extra::read(&file).unwrap();
        assert_eq!(back.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"x": 1})));
        assert_eq!(back.get("board", "Demo.kicad_pcb", "impedance"), Some(&serde_json::to_value(&b.impedance).unwrap()));

        let mut edited = Extra::read(&file).unwrap();
        edited.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!({"x": 2}));
        let written = edited.text().unwrap();
        let line: Value = serde_json::from_str(written.lines().find(|l| l.contains("\"mystery\"")).unwrap()).unwrap();
        assert_eq!(line.get("note"), Some(&json!("keep")), "unknown entry key lost when editing the entry: {written}");
        assert_eq!(line.get("value"), Some(&json!({"x": 2})));
    }

    #[test]
    fn malformed_and_empty_files_are_kept_verbatim_with_a_warning() {
        let d = dir("malformed");
        for (name, text) in [("Bad.ccset", "{\"format\":\"ccset 1\"}\n{\"on\":\"u1\",\"file\":\"a\",\"what\":\"w\",\"value\":}\n"), ("Empty.ccset", "")] {
            let file = d.0.join(name);
            std::fs::write(&file, text).unwrap();
            let mut e = Extra::read(&file).unwrap();
            assert!(e.warnings.iter().any(|w| w.contains("kept verbatim") && w.contains("cannot be merged")), "{name}: {:?}", e.warnings);
            let mut b = Board::new(Id(1), "Main");
            b.impedance = profiles();
            e.take(&b, "a.kicad_pcb");
            assert_eq!(e.text().as_deref(), Some(text), "{name} changed");
        }
    }

    #[test]
    fn invalid_utf8_is_kept_verbatim_and_text_is_none() {
        let d = dir("invalid");
        let file = d.0.join("Bad.ccset");
        let bytes: &[u8] = b"{\"format\":\"ccset 1\"}\n{\"on\":\"board\",\"file\":\"Demo.kicad_pcb\",\"what\":\"mystery\",\"value\":\"\xff\"}\n";
        std::fs::write(&file, bytes).unwrap();
        let mut e = Extra::read(&file).unwrap();
        assert!(e.warnings.iter().any(|w| w.contains("not text") && w.contains("kept verbatim") && w.contains("cannot be merged")), "{:?}", e.warnings);
        assert_eq!(e.bytes().as_deref(), Some(bytes));
        assert_eq!(e.text(), None);
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        e.take(&b, "Demo.kicad_pcb");
        assert_eq!(e.bytes().as_deref(), Some(bytes), "the invalid UTF-8 file changed");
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

    #[test]
    fn editing_in_both_tools_keeps_unknown_and_unmatched_entries() {
        let d = dir("both-tools");
        let file = d.0.join("Demo.ccset");
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        let mut e = Extra::default();
        e.take(&b, "Demo.kicad_pcb");
        e.set("board", "Demo.kicad_pcb", "board-only", json!({"keep": true}));
        e.set("gone-uuid", "Demo.kicad_pcb", "impedance", json!([{"name": "old"}]));
        e.set("dead-sheet", "Demo.kicad_sch", "color", json!("blue"));
        e.set("board", "Other.kicad_pcb", "impedance", json!([]));
        save(&e, &file);

        let mut reopened = Extra::read(&file).unwrap();
        let mut q = Board::new(Id(1), "Main");
        let warned = reopened.put_into(&mut q, "Demo.kicad_pcb");
        assert_eq!(q.impedance, profiles());
        assert_eq!(warned.len(), 4, "{warned:?}");
        assert!(warned.iter().any(|l| l.contains("board-only") && l.contains("not one this version knows")), "{warned:?}");
        assert!(warned.iter().any(|l| l.contains("gone-uuid") && l.contains("matches nothing")), "{warned:?}");

        q.impedance = profiles()[..1].to_vec();
        let held = reopened.take(&q, "Demo.kicad_pcb");
        assert_eq!(held.len(), 1, "{held:?}");
        let kept = |x: &Extra| {
            assert_eq!(x.get("board", "Demo.kicad_pcb", "board-only"), Some(&json!({"keep": true})));
            assert_eq!(x.get("gone-uuid", "Demo.kicad_pcb", "impedance"), Some(&json!([{"name": "old"}])));
            assert_eq!(x.get("dead-sheet", "Demo.kicad_sch", "color"), Some(&json!("blue")));
            assert_eq!(x.get("board", "Other.kicad_pcb", "impedance"), Some(&json!([])));
        };
        kept(&reopened);
        save(&reopened, &file);

        let again = Extra::read(&file).unwrap();
        assert_eq!(again.warnings, Vec::<String>::new());
        assert_eq!(again.get("board", "Demo.kicad_pcb", "impedance"), Some(&serde_json::to_value(&q.impedance).unwrap()));
        kept(&again);
        let mut r = Board::new(Id(1), "Main");
        let still = again.put_into(&mut r, "Demo.kicad_pcb");
        assert_eq!(r.impedance, q.impedance);
        assert_eq!(still.len(), 4, "{still:?}");
        save(&again, &file);
        assert_eq!(Extra::read(&file).unwrap(), again);
    }

    #[test]
    fn adding_profiles_keeps_entries_this_version_does_not_know() {
        let d = dir("add");
        let file = d.0.join("Demo.ccset");
        std::fs::write(&file, "{\"format\":\"ccset 1\"}\n{\"on\":\"gone-uuid\",\"file\":\"Demo.kicad_pcb\",\"what\":\"mystery\",\"value\":{\"a\":[1,2]}}\n").unwrap();
        let mut e = Extra::read(&file).unwrap();
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        let said = e.take(&b, "Demo.kicad_pcb");
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(e.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"a": [1, 2]})));
        save(&e, &file);
        let back = Extra::read(&file).unwrap();
        assert_eq!(back.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"a": [1, 2]})));
        assert_eq!(back.get("board", "Demo.kicad_pcb", "impedance"), Some(&serde_json::to_value(&b.impedance).unwrap()));
    }

    #[test]
    fn clearing_profiles_keeps_other_entries_and_unreadable_ones() {
        let d = dir("clear");
        let file = d.0.join("Demo.ccset");
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        let mut e = Extra::default();
        e.take(&b, "Demo.kicad_pcb");
        e.set("keep-uuid", "Demo.kicad_pcb", "mystery", json!(0));
        e.set("board", "Unreadable.kicad_pcb", "impedance", json!("not profiles"));
        save(&e, &file);

        let mut cleared = Extra::read(&file).unwrap();
        b.impedance.clear();
        assert!(cleared.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(cleared.get("board", "Demo.kicad_pcb", "impedance"), None);
        assert_eq!(cleared.get("keep-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!(0)));
        assert_eq!(cleared.get("board", "Unreadable.kicad_pcb", "impedance"), Some(&json!("not profiles")));
        save(&cleared, &file);
        let reopened = Extra::read(&file).unwrap();
        assert_eq!(reopened.get("keep-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!(0)));
        assert_eq!(reopened.get("board", "Unreadable.kicad_pcb", "impedance"), Some(&json!("not profiles")));

        let mut odd = Extra::default();
        odd.set("board", "Demo.kicad_pcb", "impedance", json!("cannot read"));
        odd.set("keep-uuid", "Demo.kicad_pcb", "mystery", json!(0));
        assert!(odd.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(odd.get("board", "Demo.kicad_pcb", "impedance"), Some(&json!("cannot read")));
        assert_eq!(odd.get("keep-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!(0)));
    }

    fn unsupported() -> Rule {
        let mut r = Rule::new(RuleKind::Height, "Tall", 1);
        r.set("MAXHEIGHT", "5mm");
        r
    }

    #[test]
    fn unsupported_rules_round_trip_with_unknown_settings_kept() {
        let d = dir("rules");
        let file = d.0.join("Demo.ccset");
        let mut b = Board::new(Id(1), "Main");
        let tall = unsupported();
        b.rules.push(tall.clone());
        let mut e = Extra::default();
        e.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!({"keep": true}));
        let said = e.take(&b, "Demo.kicad_pcb");
        assert!(said.len() == 1 && said[0].contains("Tall") && said[0].contains("kept"), "{said:?}");
        assert_eq!(e.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
        save(&e, &file);
        let first = std::fs::read_to_string(&file).unwrap();

        let mut reopened = Extra::read(&file).unwrap();
        let mut q = Board::new(Id(2), "Main");
        let warned = reopened.put_into(&mut q, "Demo.kicad_pcb");
        assert!(warned.iter().any(|w| w.contains("mystery") && w.contains("matches nothing")), "{warned:?}");
        assert_eq!(q.rules.iter().filter(|r| r.name() == "Tall").count(), 1);
        assert_eq!(q.rules.iter().find(|r| r.name() == "Tall"), Some(&tall));
        let again = reopened.put_into(&mut q, "Demo.kicad_pcb");
        assert_eq!(q.rules.iter().filter(|r| r.name() == "Tall").count(), 1, "no duplicate: {again:?}");
        assert_eq!(reopened.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"keep": true})));

        let said = reopened.take(&q, "Demo.kicad_pcb");
        assert!(said.len() == 1 && said[0].contains("Tall"), "{said:?}");
        save(&reopened, &file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), first, "save twice changes nothing");
    }

    #[test]
    fn supported_rules_are_not_put_in_the_ccset() {
        let mut b = Board::new(Id(1), "Main");
        let mut r = Rule::new(RuleKind::Clearance, "Supply", 1);
        r.set_scope1("InNetClass('Power')");
        r.set_gap("0.3mm");
        b.rules.push(r);
        let mut e = Extra::default();
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(e.text(), None, "a board of defaults and supported rules needs no settings file");
    }

    #[test]
    fn a_rule_changed_in_kicad_is_not_overwritten() {
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.take(&b, "Demo.kicad_pcb");

        let mut q = Board::new(Id(2), "Main");
        let mut native = Rule::new(RuleKind::Height, "Tall", 1);
        native.set("MAXHEIGHT", "9mm");
        q.rules.push(native.clone());
        let warned = e.put_into(&mut q, "Demo.kicad_pcb");
        assert!(warned.iter().any(|w| w.contains("Tall") && w.contains("another definition")), "{warned:?}");
        assert_eq!(q.rules.iter().filter(|r| r.name() == "Tall").count(), 1);
        assert_eq!(q.rules.iter().find(|r| r.name() == "Tall"), Some(&native));
    }

    #[test]
    fn a_rule_put_back_from_the_sidecar_keeps_its_new_value() {
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.take(&b, file);

        let mut q = Board::new(Id(2), "Main");
        assert!(e.put_into(&mut q, file).is_empty());
        let changed = q.rules.iter_mut().find(|r| r.name() == "Tall").unwrap();
        changed.set("MAXHEIGHT", "7mm");
        let expected = changed.clone();
        let held = e.take(&q, file);
        assert!(held.iter().any(|h| h.contains("Tall") && h.contains("kept")), "{held:?}");
        assert!(!held.iter().any(|h| h.contains("Tall") && h.contains("another definition")), "{held:?}");
        let item = e.get("board", file, "rules").unwrap().as_array().unwrap()[0].clone();
        assert_eq!(item.get("rule"), Some(&serde_json::to_value(&expected).unwrap()));
    }

    #[test]
    fn a_conflicting_rule_stays_while_a_new_rule_is_added() {
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.take(&b, file);
        let old = e.get("board", file, "rules").unwrap().clone();
        let old_item = old.as_array().unwrap()[0].clone();

        let mut q = Board::new(Id(2), "Main");
        let mut native = Rule::new(RuleKind::Clearance, "Tall", 1);
        native.set_gap("0.9mm");
        q.rules.push(native.clone());
        let warned = e.put_into(&mut q, file);
        assert!(warned.iter().any(|w| w.contains("Tall") && w.contains("another definition")), "{warned:?}");
        assert_eq!(q.rules.iter().filter(|r| r.name() == "Tall").count(), 1);
        assert_eq!(q.rules.iter().find(|r| r.name() == "Tall"), Some(&native));
        let held = e.take(&q, file);
        assert!(held.iter().any(|h| h.contains("Tall") && h.contains("another definition")), "{held:?}");
        assert_eq!(e.get("board", file, "rules"), Some(&old), "the conflicting rule stays as it was");

        let mut capped = Rule::new(RuleKind::Height, "Capped", 2);
        capped.set("MAXHEIGHT", "3mm");
        q.rules.push(capped);
        let held = e.take(&q, file);
        assert!(held.iter().any(|h| h.contains("Capped") && h.contains("kept")), "{held:?}");
        let rules = e.get("board", file, "rules").unwrap().as_array().unwrap();
        assert_eq!(rules.len(), 2, "{rules:?}");
        assert!(rules.contains(&old_item), "the conflicting item was changed: {rules:?}");
        assert!(rules.iter().any(|i| i.to_string().contains("Capped")), "{rules:?}");
    }

    #[test]
    fn deleting_a_conflicting_native_rule_keeps_the_unused_sidecar_rule_dormant() {
        let d = dir("conflict-delete");
        let on_disk = d.0.join("Demo.ccset");
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.set("gone-uuid", file, "mystery", json!({"keep": true}));
        e.take(&b, file);
        let mut old = e.get("board", file, "rules").unwrap().clone();
        old.as_array_mut().unwrap()[0].as_object_mut().unwrap().insert("future".into(), json!({"keep": true}));
        e.set("board", file, "rules", old.clone());
        save(&e, &on_disk);

        let mut q = Board::new(Id(2), "Main");
        let mut native = Rule::new(RuleKind::Height, "Tall", 1);
        native.set("MAXHEIGHT", "9mm");
        q.rules.push(native.clone());
        let warned = e.put_into(&mut q, file);
        assert!(warned.iter().any(|w| w.contains("Tall") && w.contains("another definition")), "{warned:?}");
        assert_eq!(q.rules.iter().find(|r| r.name() == "Tall"), Some(&native));

        q.rules.clear();
        let taken = e.take_outcome(&q, file);
        assert!(taken.warnings.iter().any(|h| h.contains("Tall") && h.contains("kept") && h.contains("dormant")), "{taken:?}");
        let stored = e.get("board", file, "rules").unwrap().as_array().unwrap();
        assert_eq!(stored.len(), 1);
        let item = &stored[0];
        assert_eq!(item.get("dormant"), Some(&json!(true)), "{item}");
        assert_eq!(item.get("future"), Some(&json!({"keep": true})), "{item}");
        assert_eq!(item.pointer("/rule/name"), old.pointer("/rule/name"), "the unused rule changed: {item}");
        assert_eq!(e.get("gone-uuid", file, "mystery"), Some(&json!({"keep": true})));

        let mut fresh = Extra::read(&on_disk).unwrap();
        let taken = fresh.take_with_native_outcome(&q, file, &[native]);
        assert!(taken.warnings.iter().any(|h| h.contains("Tall") && h.contains("kept") && h.contains("dormant")), "{taken:?}");
        let dormant = fresh.get("board", file, "rules").unwrap().clone();
        assert_eq!(dormant.as_array().unwrap()[0].get("dormant"), Some(&json!(true)), "{dormant}");
        assert!(dormant.to_string().contains("\"future\""), "{dormant}");
        assert_eq!(fresh.get("gone-uuid", file, "mystery"), Some(&json!({"keep": true})));
        save(&fresh, &on_disk);
        let first = std::fs::read_to_string(&on_disk).unwrap();
        assert!(first.contains("\"future\"") && first.contains("\"mystery\"") && first.contains("\"dormant\":true"), "{first}");
        save(&fresh, &on_disk);
        assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), first, "saving again changes the .ccset");

        let mut reopened = Extra::read(&on_disk).unwrap();
        let mut r = Board::new(Id(3), "Main");
        let warned = reopened.put_into(&mut r, file);
        assert!(warned.iter().any(|w| w.contains("Tall") && w.contains("dormant") && w.contains("not put back")), "{warned:?}");
        assert!(r.rules.iter().all(|r| r.name() != "Tall"), "the dormant rule became active silently: {:?}", r.rules);
        let held = reopened.take_with_native(&r, file, &[]);
        assert!(held.iter().any(|h| h.contains("Tall") && h.contains("kept") && h.contains("dormant")), "{held:?}");
        assert_eq!(reopened.get("board", file, "rules"), Some(&dormant), "the dormant item or its unknown keys changed");
        save(&reopened, &on_disk);
        assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), first, "saving again changes the .ccset");
    }

    #[test]
    fn unknown_baseline_keeps_an_unused_rule_dormant_and_warns() {
        let d = dir("unknown-baseline");
        let on_disk = d.0.join("Demo.ccset");
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.take(&b, file);
        save(&e, &on_disk);
        let mut fresh = Extra::read(&on_disk).unwrap();
        let mut q = Board::new(Id(2), "Main");
        q.rules.clear();
        let taken = fresh.take_outcome(&q, file);
        assert!(taken.warnings.iter().any(|w| w.contains("Tall") && w.contains("dormant") && w.contains("could not be checked")), "{taken:?}");
        let stored = fresh.get("board", file, "rules").unwrap().as_array().unwrap();
        assert_eq!(stored[0].get("dormant"), Some(&json!(true)), "{stored:?}");
        assert!(!fresh.baseline_needed(&q, file), "a dormant rule no longer needs the KiCad baseline");
    }

    #[test]
    fn deleting_an_imported_sidecar_rule_removes_it_but_keeps_unknown_data() {
        let d = dir("sidecar-delete");
        let on_disk = d.0.join("Demo.ccset");
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.set("gone-uuid", file, "mystery", json!({"keep": true}));
        e.take(&b, file);
        save(&e, &on_disk);

        let mut q = Board::new(Id(2), "Main");
        let loaded = Extra::read(&on_disk).unwrap();
        let warned = loaded.put_into(&mut q, file);
        assert!(warned.iter().any(|w| w.contains("mystery")), "{warned:?}");
        assert_eq!(q.rules.iter().find(|r| r.name() == "Tall"), Some(&unsupported()));
        q.rules.clear();

        let mut fresh = Extra::read(&on_disk).unwrap();
        let held = fresh.take_with_native(&q, file, &[]);
        assert!(!held.iter().any(|h| h.contains("Tall")), "{held:?}");
        assert_eq!(fresh.get("board", file, "rules"), None, "the deleted sidecar rule stayed");
        assert_eq!(fresh.get("gone-uuid", file, "mystery"), Some(&json!({"keep": true})));
        save(&fresh, &on_disk);
        let first = std::fs::read_to_string(&on_disk).unwrap();

        let mut again = Extra::read(&on_disk).unwrap();
        let mut r = Board::new(Id(3), "Main");
        let warned = again.put_into(&mut r, file);
        assert!(r.rules.iter().all(|r| r.name() != "Tall"));
        assert!(warned.iter().any(|w| w.contains("mystery")), "{warned:?}");
        assert!(again.take_with_native(&r, file, &[]).is_empty());
        save(&again, &on_disk);
        assert_eq!(std::fs::read_to_string(&on_disk).unwrap(), first, "saving again changes the .ccset");
        assert_eq!(again.get("gone-uuid", file, "mystery"), Some(&json!({"keep": true})));
    }

    #[test]
    fn unknown_keys_in_a_rule_item_survive_merging_another_rule() {
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut e = Extra::default();
        e.take(&b, file);
        let mut value = e.get("board", file, "rules").unwrap().clone();
        value.as_array_mut().unwrap()[0].as_object_mut().unwrap().insert("future".into(), json!({"keep": true}));
        e.set("board", file, "rules", value.clone());
        let item = value.as_array().unwrap()[0].clone();

        let mut capped = Rule::new(RuleKind::Height, "Capped", 2);
        capped.set("MAXHEIGHT", "3mm");
        b.rules.push(capped);
        e.take(&b, file);
        let rules = e.get("board", file, "rules").unwrap().as_array().unwrap();
        assert_eq!(rules.len(), 2, "{rules:?}");
        assert!(rules.contains(&item), "the item with an unknown key changed: {rules:?}");
        assert!(rules.iter().any(|i| i.get("future") == Some(&json!({"keep": true}))), "{rules:?}");
    }

    #[test]
    fn unreadable_rules_are_retained_and_new_rules_are_not_saved() {
        let d = dir("unreadable-rules");
        let file = d.0.join("Demo.ccset");
        let old = json!([{"at": 0, "rule": ["bad"], "future": {"keep": true}}]);
        let mut e = Extra::default();
        e.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!({"keep": true}));
        e.set("board", "Demo.kicad_pcb", "rules", old.clone());
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let said = e.take(&b, "Demo.kicad_pcb");
        assert!(said.iter().any(|l| l.contains("Tall") && l.contains("not saved")), "{said:?}");
        assert!(!said.iter().any(|l| l.contains("is kept in the .ccset file")), "{said:?}");
        assert_eq!(e.get("board", "Demo.kicad_pcb", "rules"), Some(&old));
        assert_eq!(e.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!({"keep": true})));
        save(&e, &file);
        let mut reopened = Extra::read(&file).unwrap();
        assert_eq!(reopened.get("board", "Demo.kicad_pcb", "rules"), Some(&old));
        let said = reopened.take(&b, "Demo.kicad_pcb");
        assert!(said.iter().any(|l| l.contains("Tall") && l.contains("not saved")), "{said:?}");
        assert_eq!(reopened.get("board", "Demo.kicad_pcb", "rules"), Some(&old));
        let mut q = Board::new(Id(2), "Main");
        let warned = reopened.put_into(&mut q, "Demo.kicad_pcb");
        assert!(warned.iter().any(|w| w.contains("`rules`") && w.contains("cannot be read")), "{warned:?}");
        assert!(warned.iter().any(|w| w.contains("mystery") && w.contains("matches nothing")), "{warned:?}");
    }

    #[test]
    fn a_setting_named_not_saved_is_not_a_warning() {
        let file = "Demo.kicad_pcb";
        let mut b = Board::new(Id(1), "Main");
        b.impedance = profiles();
        b.impedance[0].name = "not saved".into();
        let mut r = Rule::new(RuleKind::Height, "not saved", 1);
        r.set("MAXHEIGHT", "5mm");
        b.rules.push(r);
        let mut e = Extra::default();
        let taken = e.take_outcome(&b, file);
        assert!(taken.warnings.is_empty(), "{:?}", taken.warnings);
        assert!(taken.held.iter().any(|l| l.contains("impedance profiles not saved")), "{:?}", taken.held);
        assert!(taken.held.iter().any(|l| l.contains("rule not saved") && l.contains("kept")), "{:?}", taken.held);
    }

    #[test]
    fn unreadable_rules_report_a_new_rule_once() {
        let file = "Demo.kicad_pcb";
        let old = json!([{"at": 0, "rule": ["bad"], "future": {"keep": true}}]);
        let mut e = Extra::default();
        e.set("board", file, "rules", old);
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let taken = e.take_outcome(&b, file);
        assert_eq!(taken.warnings.len(), 1, "{:?}", taken.warnings);
        assert!(taken.warnings[0].contains("Tall") && taken.warnings[0].contains("not saved"), "{:?}", taken.warnings);
        assert!(taken.held.is_empty(), "{:?}", taken.held);
    }

    #[test]
    fn removed_rules_are_deleted() {
        let mut b = Board::new(Id(1), "Main");
        b.rules.push(unsupported());
        let mut capped = Rule::new(RuleKind::Height, "Capped", 2);
        capped.set("MAXHEIGHT", "3mm");
        b.rules.push(capped);
        let mut e = Extra::default();
        e.set("gone-uuid", "Demo.kicad_pcb", "mystery", json!(0));
        e.take(&b, "Demo.kicad_pcb");
        b.rules.retain(|r| r.name() != "Tall");
        let said = e.take(&b, "Demo.kicad_pcb");
        assert!(said.iter().any(|l| l.contains("Capped")), "{said:?}");
        let rules = e.get("board", "Demo.kicad_pcb", "rules").unwrap().as_array().unwrap();
        assert!(rules.len() == 1 && rules[0].to_string().contains("Capped"), "{rules:?}");
        b.rules.retain(|r| r.name() != "Capped");
        assert!(e.take(&b, "Demo.kicad_pcb").is_empty());
        assert_eq!(e.get("board", "Demo.kicad_pcb", "rules"), None);
        assert_eq!(e.get("gone-uuid", "Demo.kicad_pcb", "mystery"), Some(&json!(0)));
    }
}
