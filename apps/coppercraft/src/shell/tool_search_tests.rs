use super::*;
use crate::shell::focus::tests::Rig;
use crate::shell::presets::{Preset, builtin};
use crate::shell::tools::Tool;
use crate::shell::{DocKind, outline};
use egui::Key;

fn first(rig: &Rig, query: &str) -> Vec<String> {
    let s = rig.s.tool_search.as_ref().expect("the box is open");
    matches(&s.tools, &s.recent, query).iter().map(|e| e.title.clone()).collect()
}

#[test]
fn via_is_first_and_other_names_and_help_are_found() {
    let mut rig = Rig::new(DocKind::Pcb);
    rig.press(Key::S);
    let found = first(&rig, "via");
    assert_eq!(found[0], "Via", "{found:?}");
    assert!(found.contains(&"Add Stitching to Net".to_string()), "{found:?}");
    assert!(first(&rig, "ratsnest").contains(&"Show All".to_string()));
    assert!(first(&rig, "copper zone")[0].contains("Polygon Pour"));
    assert!(first(&rig, "xyzzy").is_empty());
}

#[test]
fn s_opens_in_each_editor_and_closes_an_empty_box() {
    for kind in [DocKind::Schematic, DocKind::Pcb] {
        let mut rig = Rig::new(kind);
        rig.press(Key::S);
        let s = rig.s.tool_search.as_ref().expect("S opens the box at once");
        assert_eq!(s.query, "", "the s that opened it is not typed");
        rig.press(Key::S);
        assert!(rig.s.tool_search.is_none(), "S on an empty box closes it");
    }
}

#[test]
fn typing_s_after_other_letters_searches_and_enter_runs_the_row() {
    let mut rig = Rig::new(DocKind::Pcb);
    rig.press(Key::S);
    rig.frame(vec![egui::Event::Text("vias".into())]);
    rig.press(Key::Backspace);
    rig.press(Key::Enter);
    assert!(rig.s.tool_search.is_none());
    assert!(matches!(rig.s.tool, Tool::Via), "Enter ran the Via tool");
    assert_eq!(prefs::get().recent_tools[0], "pcb.place.via");
    // The next time it is listed first, without typing.
    rig.press(Key::S);
    assert_eq!(first(&rig, "")[0], "Via");
    rig.press(Key::Escape);
    assert!(rig.s.tool_search.is_none());
}

#[test]
fn a_click_outside_closes_the_box() {
    let mut rig = Rig::new(DocKind::Pcb);
    let at = rig.empty_canvas();
    rig.press(Key::S);
    rig.frame(vec![]);
    rig.click(at - egui::vec2(250.0, 0.0));
    assert!(rig.s.tool_search.is_none());
}

#[test]
fn a_text_field_keeps_its_s() {
    let mut rig = Rig::new(DocKind::Schematic);
    rig.s.session.selection.clear();
    rig.s.dispatch("view.panel.properties");
    rig.frame(vec![]);
    rig.edit("s");
    rig.press(Key::S);
    assert!(rig.s.tool_search.is_none());
}

#[test]
fn not_built_is_never_listed() {
    let _release = soon::release_view::set();
    let mut rig = Rig::new(DocKind::Pcb);
    rig.press(Key::S);
    let s = rig.s.tool_search.as_ref().unwrap();
    assert!(s.tools.iter().any(|e| e.command == "pcb.place.via"), "the built Via tool is listed");
    assert!(s.tools.iter().all(|e| soon::is_built_in(&e.command, Context::Pcb)));
    let mut commands: Vec<_> = s.tools.iter().map(|e| &e.command).collect();
    commands.sort();
    commands.dedup();
    assert_eq!(commands.len(), s.tools.len(), "one row a command");
}

#[test]
fn every_other_name_is_for_a_built_command_of_the_menus() {
    let ui = outline::Ui::load();
    let commands = ui.commands();
    for line in NAMES.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let (c, _) = line.split_once(" = ").expect("command = words");
        assert!(commands.contains(&c) && soon::is_built(c), "{c}");
    }
}

#[test]
fn the_keys_of_both_presets() {
    for (preset, key, not) in [(Preset::Altium, "S", "/"), (Preset::KiCad, "/", "S")] {
        let mut keys = crate::shell::keys::Keys::new(builtin(preset));
        for context in [Context::Schematic, Context::Pcb] {
            assert_eq!(keys.press_text(key, context, false).as_deref(), Some(OPEN), "{key}");
            assert_ne!(keys.press_text(not, context, false).as_deref(), Some(OPEN), "{not}");
        }
    }
    assert!(!crate::shell::keys::ALTIUM.contains("S,Y"));
}
