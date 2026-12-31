//! The silkscreen layers are shown as "Top Silkscreen" and "Bottom Silkscreen". Design files keep
//! "Top Overlay", and commands and rules take both names.

use coppercraft_engine::Session;
use coppercraft_model::file::{read_board, write_board};
use coppercraft_model::layer_name::stored_in;
use coppercraft_model::pcb::{Kind, Layer, StackKind, StackLayer};
use serde_json::{Value, json};

const SAVED: &str = include_str!("saved/usb-4layer-0.1.3.ccpcb");

fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "20mm"]})).unwrap();
    s
}

fn silk_row(name: &str) -> StackLayer {
    StackLayer { layer: Some(Layer::TopOverlay), name: name.into(), kind: StackKind::Overlay, thickness: 0, material: String::new(), dielectric_constant: None, ply: None, altium: None }
}

#[test]
fn an_old_board_saves_to_the_same_bytes() {
    let b = read_board(SAVED).unwrap();
    assert!(SAVED.contains("\"top_overlay\""));
    assert!(write_board(&b).unwrap() == SAVED, "an old board changed when it was saved");
    // One with its silkscreen in the stack, as an Altium import has it.
    let mut b = b;
    b.stack.layers.insert(0, silk_row("Top Overlay"));
    let text = write_board(&b).unwrap();
    assert!(text.contains("\"Top Overlay\"") && !text.contains("Silkscreen"));
    assert!(write_board(&read_board(&text).unwrap()).unwrap() == text);
}

#[test]
fn commands_take_the_old_and_the_new_name() {
    let mut s = session();
    for (name, layer) in [("Top Overlay", Layer::TopOverlay), ("Top Silkscreen", Layer::TopOverlay), ("top_overlay", Layer::TopOverlay), ("bottom_silkscreen", Layer::BottomOverlay), ("BottomOverlay", Layer::BottomOverlay)] {
        s.run("pcb.place.text", json!({"board": 0, "text": "A", "at": ["5mm", "5mm"], "layer": name})).unwrap();
        let on = match &s.project.boards[0].items.last().unwrap().kind {
            Kind::Text(t) => t.layer,
            _ => panic!("a text"),
        };
        assert_eq!(on, layer, "{name}");
    }
    let e = s.run("pcb.place.pad", json!({"board": 0, "at": ["5mm", "5mm"], "layer": "Top Overlay"})).unwrap_err().to_string();
    assert!(e.contains("Top Silkscreen") && !e.contains("Overlay"), "{e}");
}

#[test]
fn a_stack_row_goes_by_both_names_and_keeps_the_one_it_is_saved_with() {
    let mut s = session();
    s.project.boards[0].stack.layers.insert(0, silk_row("Top Overlay"));
    for name in ["Top Overlay", "top silkscreen"] {
        s.run("pcb.stackup.layer", json!({"board": 0, "layer": name, "material": "White"})).unwrap();
    }
    assert_eq!(s.project.boards[0].stack.layers[0].name, "Top Overlay");
    let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Nope"})).unwrap_err().to_string();
    assert!(e.contains("Top Silkscreen"), "{e}");
    s.project.boards[0].stack.layers[0].name = "White ink".into();
    let e = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Nope"})).unwrap_err().to_string();
    assert!(e.contains("White ink") && !e.contains("Silkscreen"), "a name the user gave stays: {e}");
}

/// A waiver is held to its violation by the message, which names the layer.
#[test]
fn a_waiver_saved_with_the_old_name_still_holds() {
    let mut s = session();
    s.run("pcb.place.text", json!({"board": 0, "text": "OFF THE BOARD", "at": ["38mm", "10mm"], "layer": "top_silk"})).unwrap();
    s.run("pcb.place.pad", json!({"board": 0, "at": ["10mm", "10mm"]})).unwrap();
    s.run("pcb.place.text", json!({"board": 0, "text": "OVER", "at": ["9mm", "10mm"], "layer": "top_silk"})).unwrap();
    let r = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let hit: Value = r["violations"].as_array().unwrap().iter().find(|v| v["message"].as_str().unwrap().contains("Top Silkscreen")).unwrap_or_else(|| panic!("no silkscreen violation: {r}")).clone();
    assert!(!r.to_string().contains("Top Overlay"), "{r}");
    s.run("pcb.drc.waive", json!({"violation": hit, "reason": "Fab trims it"})).unwrap();
    // As a version before this one saved it.
    let w = &mut s.project.boards[0].options.as_mut().unwrap().waivers[0];
    w.message = w.message.replace("Silkscreen", "Overlay");
    let old = w.message.clone();
    let r = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert!(r["waived"].as_array().is_some_and(|w| w.len() == 1) && r["lapsed_waivers"].as_array().is_none_or(Vec::is_empty), "{r}");
    assert_eq!(s.project.boards[0].options.as_ref().unwrap().waivers[0].message, old, "a check does not rewrite the waiver");
    // Waiving it again changes the reason of the same waiver, and it can be taken back.
    assert_eq!(s.run("pcb.drc.waive", json!({"violation": hit, "reason": "Again"})).unwrap()["waivers"], 1);
    assert_eq!(s.run("pcb.drc.unwaive", json!({"board": 0, "violation": hit})).unwrap()["removed"], 1);
}

/// A rule scoped with the old name, as 0.2.2 saved it, stays as written and checks as it does with the
/// new one, and only on that side of the board.
#[test]
fn a_rule_saved_with_the_old_name_gives_the_same_check() {
    let found = |scope: &str| {
        let mut s = session();
        for at in ["10mm", "10.2mm"] {
            s.run("pcb.place.text", json!({"board": 0, "text": "INK", "at": [at, "5mm"], "layer": "top_silk"})).unwrap();
        }
        s.run("rules.set", json!({"name": "Ink", "kind": "SilkToSilkClearance", "scope1": scope, "scope2": "All", "values": {"SILKTOSILKCLEARANCE": "1mm"}})).unwrap();
        let saved = write_board(&s.project.boards[0]).unwrap();
        s.project.boards[0] = read_board(&saved).unwrap().into();
        let stored = stored_in(scope);
        assert!(write_board(&s.project.boards[0]).unwrap() == saved && saved.contains(stored.split('\'').nth(1).unwrap()), "{scope} -> {stored}");
        s.run("pcb.drc", json!({"board": 0})).unwrap()["violations"].clone()
    };
    let old = found("OnLayer('Top Overlay')");
    assert_eq!(old, found("OnLayer('Top Silkscreen')"));
    assert_eq!(old, found("OnLayer('TopOverlay')"));
    assert!(old.to_string().contains("Ink"), "{old}");
    for other in ["OnLayer('Bottom Silkscreen')", "OnLayer('Bottom Overlay')", "OnLayer('Top Layer')"] {
        assert!(!found(other).to_string().contains("Ink"), "{other}");
    }
}

/// A scope typed with the new silkscreen name is saved with the old one.
#[test]
fn a_scope_typed_with_the_new_name_is_saved_with_the_old_one() {
    let mut s = session();
    let r = s.run("rules.set", json!({"name": "Ink", "kind": "SilkToSilkClearance", "scope1": "OnLayer('Bottom Silkscreen')", "scope2": "All", "values": {"SILKTOSILKCLEARANCE": "1mm"}})).unwrap();
    assert_eq!(r["rule"]["scope1"], "OnLayer('Bottom Overlay')");
    assert_eq!(s.project.boards[0].rules.iter().find(|r| r.name() == "Ink").unwrap().scope1(), "OnLayer('Bottom Overlay')");
    let listed = s.run("rules.list", json!({"board": 0})).unwrap();
    assert_eq!(listed["rules"].as_array().unwrap().iter().find(|r| r["name"] == "Ink").unwrap()["scope1"], "OnLayer('Bottom Overlay')");
}

/// Altium's files keep Altium's name.
#[test]
fn an_altium_export_still_says_top_overlay() {
    let mut s = session();
    s.project.boards[0].stack.layers.insert(0, silk_row("Top Overlay"));
    let dir = std::env::temp_dir().join(format!("coppercraft-silk-{}", std::process::id()));
    s.run("export.altium", json!({"dir": dir})).unwrap();
    let doc = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("PcbDoc"))).expect("a PcbDoc");
    let bytes = std::fs::read(doc).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let says = |word: &str| bytes.windows(word.len()).any(|w| w == word.as_bytes());
    assert!(says("Top Overlay") && !says("Silkscreen"));
}
