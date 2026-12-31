//! Keyboard presets: Altium (the default), KiCad, and a User preset kept as TOML in the app data
//! folder. The User preset starts as a copy of whichever preset was chosen when it was first made.

use coppercraft_keymap::Keymap;
#[cfg(test)]
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const ALTIUM: &str = include_str!("../../keymap/altium.toml");
pub const KICAD: &str = include_str!("../../keymap/kicad.toml");

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Preset {
    #[default]
    Altium,
    KiCad,
    User,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Altium, Preset::KiCad, Preset::User];

    pub fn id(self) -> &'static str {
        match self {
            Preset::Altium => "altium",
            Preset::KiCad => "kicad",
            Preset::User => "user",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Preset::Altium => "Altium (default)",
            Preset::KiCad => "KiCad",
            Preset::User => "User",
        }
    }

    pub fn from_id(id: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|p| p.id() == id.trim().to_lowercase())
    }
}

/// A shipped preset. Panics only if a shipped file is broken, which the tests catch.
pub fn builtin(p: Preset) -> Keymap {
    let src = if p == Preset::KiCad { KICAD } else { ALTIUM };
    Keymap::from_toml(src).expect("the shipped keymaps parse (tested)")
}

pub fn user_file() -> Option<PathBuf> {
    eframe::storage_dir("Coppercraft").map(|d| d.join("user_keymap.toml"))
}

pub fn read_user_from(path: &Path) -> Option<Keymap> {
    Keymap::from_toml(&std::fs::read_to_string(path).ok()?).ok()
}

pub fn write_user_to(path: &Path, map: &Keymap) -> Result<(), String> {
    let text = format!("# CopperCraft User keyboard preset. Edited in Preferences > Keyboard Shortcuts.\n\n{}", map.to_toml());
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).and_then(|_| std::fs::write(path, text)).map_err(|e| format!("could not save the User keymap: {e}"))
}

pub fn user_exists() -> bool {
    user_file().is_some_and(|f| f.exists())
}

/// The keymap a preset means right now. A missing or broken User file falls back to Altium.
pub fn load(p: Preset) -> Keymap {
    match p {
        Preset::User => user_file().and_then(|f| read_user_from(&f)).unwrap_or_else(|| builtin(Preset::Altium)),
        other => builtin(other),
    }
}

/// Save the User preset (dev and screenshot runs never write it).
pub fn save_user(map: &Keymap) -> Result<(), String> {
    if std::env::vars_os().any(|(k, _)| k.to_string_lossy().starts_with("COPPERCRAFT_SHOT")) {
        return Ok(());
    }
    let Some(f) = user_file() else { return Err("no app data folder to save the User keymap in".into()) };
    write_user_to(&f, map)
}

/// Every command id the app knows: built ones, menu items and Tool Bar items.
#[cfg(test)]
pub fn known_commands() -> HashSet<String> {
    let mut known: HashSet<String> = super::soon::BUILT.iter().map(|s| s.to_string()).collect();
    known.insert("place.backspace".into());
    known.insert("place.enter".into());
    for src in [include_str!("../../ui/menus/schematic.txt"), include_str!("../../ui/menus/pcb.txt"), include_str!("../../ui/activebar/schematic.txt"), include_str!("../../ui/activebar/pcb.txt")] {
        for line in src.lines().filter(|l| !l.trim_start().starts_with('#')) {
            if let Some(id) = line.split_whitespace().last() {
                known.insert(id.to_string());
            }
        }
    }
    known
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_keymap::Context;

    #[test]
    fn every_binding_in_every_preset_resolves_to_a_registered_command() {
        let known = known_commands();
        for p in [Preset::Altium, Preset::KiCad] {
            let unknown: Vec<_> = builtin(p).bindings.iter().filter(|b| !known.contains(&b.command)).map(|b| b.command.clone()).collect();
            assert!(unknown.is_empty(), "{}: unknown command ids {unknown:?}", p.id());
        }
    }

    #[test]
    fn no_duplicate_or_shadowed_bindings_in_a_context() {
        for p in [Preset::Altium, Preset::KiCad] {
            let b = builtin(p).bindings;
            for (i, x) in b.iter().enumerate() {
                for y in &b[i + 1..] {
                    assert!(x.context != y.context || !x.when.overlaps(y.when) || x.keys != y.keys, "{}: {:?} bound twice in {:?}", p.id(), coppercraft_keymap::chord_text(&x.keys), x.context);
                    // A chord that starts another in an overlapping context would swallow it.
                    if x.context.overlaps(y.context) && x.when.overlaps(y.when) && x.keys != y.keys {
                        assert!(!y.keys.starts_with(&x.keys) && !x.keys.starts_with(&y.keys), "{}: {:?} / {:?} clash", p.id(), coppercraft_keymap::chord_text(&x.keys), coppercraft_keymap::chord_text(&y.keys));
                    }
                    // The same keys in Any and a specific context: the specific one wins, but say so is not needed.
                    let _ = Context::Any;
                }
            }
        }
    }

    #[test]
    fn user_preset_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("coppercraft-keymap-test-{}", std::process::id()));
        let file = dir.join("user_keymap.toml");
        let mut map = builtin(Preset::KiCad);
        // An edit: rebind one command, drop another, add a chord.
        map.bindings.retain(|b| b.command != "edit.undo");
        map.bindings.push(coppercraft_keymap::Binding { keys: coppercraft_keymap::parse_chord("Ctrl+Alt+K,Ctrl+,").unwrap(), command: "edit.undo".into(), context: Context::Pcb, when: Default::default() });
        write_user_to(&file, &map).unwrap();
        let back = read_user_from(&file).unwrap();
        assert_eq!(back.bindings, map.bindings);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn preset_ids_round_trip() {
        for p in Preset::ALL {
            assert_eq!(Preset::from_id(p.id()), Some(p));
        }
        assert_eq!(Preset::from_id("nope"), None);
    }
}
