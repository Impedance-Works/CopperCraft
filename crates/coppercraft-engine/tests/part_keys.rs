//! Every board part says which schematic part it is (`Component::part`), whatever either is
//! called, so that what is said about a part can stay with it (#422).

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn place(s: &mut Session, sheet: usize, des: &str, x: i64) -> u64 {
    run(s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [format!("{x}mil"), "2000mil"], "designator": des, "value": "10k"}))["id"].as_u64().unwrap()
}

fn update(s: &mut Session) {
    if s.project.boards.is_empty() {
        run(s, "pcb.board.add", json!({"name": "B"}));
    }
    run(s, "pcb.update_from_schematic", json!({}));
}

fn keys(s: &Session) -> BTreeMap<String, String> {
    s.project.boards[0].components.iter().map(|c| (c.designator.clone(), c.part.clone())).collect()
}

fn map(of: &[(&str, String)]) -> BTreeMap<String, String> {
    of.iter().map(|(a, b)| (a.to_string(), b.clone())).collect()
}

/// R1 on the top sheet and R2 on a sheet used twice; the ids of R1, R2 and the two symbols.
fn repeated() -> (Session, u64, u64, [u64; 2]) {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Channel"}));
    let r1 = place(&mut s, 0, "R1", 1000);
    let r2 = place(&mut s, 1, "R2", 1000);
    let symbols = ["9000mil", "7000mil"].map(|y| run(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", y], "child_sheet": "Channel"}))["id"].as_u64().unwrap());
    (s, r1, r2, symbols)
}

#[test]
fn update_pcb_keys_every_part_by_its_sheet_symbols_and_id() {
    let (mut s, r1, r2, [a, b]) = repeated();
    update(&mut s);
    let want = [("R1", r1.to_string()), ("R2.1", format!("{a}/{r2}")), ("R2.2", format!("{b}/{r2}"))];
    assert_eq!(keys(&s), map(&want));
    // The key stays with the schematic part through a rename, and a second board gets the same.
    run(&mut s, "sch.set_param", json!({"designator": "R1", "name": "Designator", "value": "R7"}));
    run(&mut s, "sch.set_param", json!({"designator": "R2", "name": "Designator", "value": "R9"}));
    update(&mut s);
    let want = map(&[("R7", r1.to_string()), ("R9.1", format!("{a}/{r2}")), ("R9.2", format!("{b}/{r2}"))]);
    assert_eq!(keys(&s), want);
    run(&mut s, "pcb.board.add", json!({"name": "C"}));
    run(&mut s, "pcb.update_from_schematic", json!({"board": 1}));
    let second: BTreeMap<String, String> = s.project.boards[1].components.iter().map(|c| (c.designator.clone(), c.part.clone())).collect();
    assert_eq!(second, want);
    // Panel copies are the same parts.
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["50mm", "50mm"]}));
    let panel = run(&mut s, "pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 2}))["board"].as_u64().unwrap() as usize;
    let flat = coppercraft_model::panel::flatten_project(&s.project, panel).unwrap();
    for n in 1..=2 {
        assert!(flat.boards[panel].components.iter().any(|c| c.designator == format!("R7_{n}") && c.part == r1.to_string()));
    }
}

#[test]
fn a_board_part_without_a_key_gets_one_and_a_relink_changes_it() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    let (r1, r2) = (place(&mut s, 0, "R1", 1000), place(&mut s, 0, "R2", 2000));
    update(&mut s);
    // A board saved before parts had keys.
    s.project.boards[0].components.iter_mut().for_each(|c| c.part.clear());
    update(&mut s);
    assert_eq!(keys(&s), map(&[("R1", r1.to_string()), ("R2", r2.to_string())]));
    run(&mut s, "pcb.component_link.set", json!({"component": "R1", "schematic": "R2"}));
    assert_eq!(keys(&s)["R1"], r2.to_string());
    run(&mut s, "pcb.component_link.set", json!({"component": "R1"}));
    assert_eq!(keys(&s)["R1"], "");
}

/// A pasted footprint is not the part it was copied from.
#[test]
fn a_pasted_board_part_has_no_key() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    place(&mut s, 0, "R1", 1000);
    update(&mut s);
    let id = s.project.boards[0].components[0].id.0;
    let clip = run(&mut s, "edit.copy", json!({"items": [{"in": "board", "board": 0, "id": id}]}));
    run(&mut s, "edit.paste", json!({"clipboard": clip, "board": 0, "at": ["30mm", "30mm"]}));
    let parts: Vec<bool> = s.project.boards[0].components.iter().map(|c| c.part.is_empty()).collect();
    assert_eq!(parts, [false, true]);
}

/// The units of a part are one part, known by its first unit, and keys survive saving.
#[test]
fn units_share_a_key_and_keys_are_saved() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for x in ["3000mil", "1000mil"] {
        run(&mut s, "sch.place.part", json!({"sheet": 0, "part": "OPAMP-DUAL-SOIC8", "at": [x, "2000mil"], "designator": "U1"}));
    }
    let units: Vec<(u32, u64)> = s.project.sheets[0].items.iter().filter_map(|i| match &i.kind { sch::Kind::Component(c) => Some((c.part, i.id.0)), _ => None }).collect();
    assert_eq!(units.len(), 2);
    let first = units.iter().min().unwrap().1.to_string();
    let design = coppercraft_connect::channels::parts(&s.project);
    assert_eq!(coppercraft_connect::channels::part_keys(&design)["U1"], first);
    drop(design);
    update(&mut s);
    let dir = std::env::temp_dir().join(format!("coppercraft-part-keys-{}", std::process::id()));
    let path = dir.join("p.ccprj");
    std::fs::create_dir_all(&dir).unwrap();
    run(&mut s, "project.save", json!({"path": path}));
    let mut t = coppercraft_engine::session();
    run(&mut t, "project.open", json!({"path": path}));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(keys(&t), map(&[("U1", first)]));
}
