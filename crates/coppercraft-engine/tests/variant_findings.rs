//! One test for each way a variant used to lose its part (#422: R148 to R150, R154 to R159).
//! Physical parts are told apart by where they sit on the board, and every output must leave off
//! the same ones, before and after Update PCB.

use coppercraft_engine::Session;
use coppercraft_model::sch;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.run(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn place(s: &mut Session, sheet: usize, des: &str, x: i64) {
    run(s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [format!("{x}mil"), "2000mil"], "designator": des, "value": "10k"}));
}

fn rename(s: &mut Session, from: &str, to: &str) {
    run(s, "sch.set_param", json!({"designator": from, "name": "Designator", "value": to}));
}

fn swap(s: &mut Session, a: &str, b: &str) {
    run(s, "sch.back_annotate", json!({"mapping": [{"from": a, "to": b}, {"from": b, "to": a}]}));
}

fn leave_off(s: &mut Session, des: &str) {
    run(s, "project.variant.fit", json!({"designators": [des], "fitted": false}));
}

fn add_board(s: &mut Session) -> usize {
    let n = s.project.boards.len();
    run(s, "pcb.board.add", json!({"name": format!("B{n}")}));
    run(s, "pcb.outline.rect", json!({"board": n, "a": [0, 0], "b": ["200mm", "200mm"]}));
    n
}

fn update(s: &mut Session, board: usize) {
    run(s, "pcb.update_from_schematic", json!({"board": board}));
}

/// Put each named part at its own x, in mm, so that it can be known later.
fn put(s: &mut Session, board: usize, at: &[(&str, i64)]) {
    for (d, x) in at {
        run(s, "pcb.component.place", json!({"board": board, "designator": d, "at": [format!("{x}mm"), "50mm"]}));
    }
}

fn delete(s: &mut Session, sheet: usize, id: u64) {
    run(s, "edit.delete", json!({"items": [{"in": "sheet", "sheet": sheet, "id": id}]}));
}

fn id_of(s: &Session, sheet: usize, des: &str) -> u64 {
    s.project.sheets[sheet].items.iter().find(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == des)).unwrap().id.0
}

/// R1 and R2 on a board at 10 and 20 mm, with Lite leaving off R1.
fn flat() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    place(&mut s, 0, "R1", 2000);
    place(&mut s, 0, "R2", 3000);
    run(&mut s, "project.variant.add", json!({"name": "Lite", "active": true}));
    add_board(&mut s);
    update(&mut s, 0);
    put(&mut s, 0, &[("R1", 10), ("R2", 20)]);
    leave_off(&mut s, "R1");
    s
}

fn add_channel(s: &mut Session, y: &str) -> u64 {
    run(s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", y], "child_sheet": "Channel"}))["id"].as_u64().unwrap()
}

/// Sheet Channel with R1 and R2 used three times, R1 of channel n at 10n mm, R2 at 100 + 10n,
/// and Lite leaving off R1.2. Returns the sheet symbols' ids.
fn three() -> (Session, Vec<u64>) {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Channel"}));
    place(&mut s, 1, "R1", 2000);
    place(&mut s, 1, "R2", 3000);
    let ids = ["9000mil", "7000mil", "5000mil"].iter().map(|y| add_channel(&mut s, y)).collect();
    run(&mut s, "project.variant.add", json!({"name": "Lite", "active": true}));
    add_board(&mut s);
    update(&mut s, 0);
    put(&mut s, 0, &[("R1.1", 10), ("R1.2", 20), ("R1.3", 30), ("R2.1", 110), ("R2.2", 120), ("R2.3", 130)]);
    leave_off(&mut s, "R1.2");
    (s, ids)
}

/// Where the parts Lite leaves off a board are, in mm, which the BOM, the pick and place,
/// IPC-2581, STEP and the assembly drawing must all agree on. No output says the variant applies to none of them.
fn off_at(s: &mut Session, board: usize) -> Vec<i64> {
    let parts: Vec<(String, i64)> = s.project.boards[board].components.iter().map(|c| (c.designator.clone(), c.placement.at.x / 1_000_000)).collect();
    let missing = |listed: &BTreeSet<String>| -> BTreeSet<i64> { parts.iter().filter(|(d, _)| !listed.contains(d)).map(|(_, x)| *x).collect() };
    let tokens = |t: &str| -> BTreeSet<String> { t.split(|c: char| !c.is_alphanumeric() && c != '.' && c != '?').map(str::to_string).collect() };

    let bom = run(s, "reports.bill_of_materials", json!({"board": board, "columns": ["Designator"], "group": false}));
    let by_bom = missing(&bom["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap().to_string()).collect());
    let pnp = run(s, "reports.pick_place", json!({"board": board}));
    let by_pnp = missing(&pnp["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap().to_string()).collect());

    let mut warnings = vec![];
    let ipc = coppercraft_outjob::ipc2581::write(&s.project, board, Some("Lite"), "2026-12-23T00:00:00", &mut warnings).unwrap();
    let by_ipc = missing(&parts.iter().map(|p| p.0.clone()).filter(|d| !ipc.split("<RefDes ").skip(1).map(|r| &r[..r.find('>').unwrap_or(r.len())]).any(|r| r.starts_with(&format!("name=\"{d}\"")) && r.contains("populate=\"false\""))).collect());
    let (mut step, models) = (vec![], coppercraft_models::StepModels::new(&s.project));
    coppercraft_outjob::step::write_to(&s.project, board, Some("Lite"), "2026-12-23T00:00:00", &mut warnings, &models, &mut step).unwrap();
    let step = String::from_utf8(step).unwrap();
    let by_step = missing(&parts.iter().map(|p| p.0.clone()).filter(|d| step.contains(&format!("'{d}'"))).collect());
    let pdf = coppercraft_outjob::pdfs::assembly(&s.project, board, Some("Lite"), "2026-12-23", &mut warnings).unwrap();
    let by_pdf = missing(&tokens(&coppercraft_render::pdf::text(&pdf)));

    assert_eq!((&by_pnp, &by_ipc, &by_step, &by_pdf), (&by_bom, &by_bom, &by_bom, &by_bom), "pick and place, IPC-2581, STEP, assembly PDF against the BOM");
    let asks: Vec<&String> = warnings.iter().filter(|w| w.contains("applies to none of")).collect();
    assert!(asks.is_empty(), "{asks:?}");
    by_bom.into_iter().collect()
}

type Step = fn(&mut Session, u64);

/// R148: a rename or swap and a deleted channel, in either order, then Update PCB.
#[test]
fn r148_renaming_and_deleting_a_channel_keeps_the_physical_part() {
    let renamed: Step = |s, _| rename(s, "R1", "R5");
    let swapped: Step = |s, _| swap(s, "R1", "R2");
    let deleted: Step = |s, id| delete(s, 0, id);
    for (case, steps) in [("rename, delete", [renamed, deleted]), ("delete, rename", [deleted, renamed]), ("swap, delete", [swapped, deleted]), ("delete, swap", [deleted, swapped])] {
        let (mut s, ids) = three();
        assert_eq!(off_at(&mut s, 0), [20], "{case}");
        steps[0](&mut s, ids[0]);
        steps[1](&mut s, ids[0]);
        assert_eq!(off_at(&mut s, 0), [20], "{case}, before Update PCB");
        update(&mut s, 0);
        assert_eq!(off_at(&mut s, 0), [20], "{case}, after Update PCB");
    }
}

/// R149: between a rename and Update PCB the board has the old name.
#[test]
fn r149_a_board_behind_a_rename_still_leaves_the_part_off() {
    for swapped in [false, true] {
        let mut s = flat();
        // The schematic part now at 10 mm, and the one at 20.
        let names = if swapped { swap(&mut s, "R1", "R2"); ["R2", "R1"] } else { rename(&mut s, "R1", "R5"); ["R5", "R2"] };
        assert_eq!(off_at(&mut s, 0), [10], "{swapped}");
        update(&mut s, 0);
        // Update PCB goes by name for a flat sheet, so put each part back where it was.
        put(&mut s, 0, &[(names[0], 10), (names[1], 20)]);
        assert_eq!(off_at(&mut s, 0), [10], "{swapped}");
    }
}

/// R150: a part only on the board keeps its entry when a schematic part takes its name.
#[test]
fn r150_an_entry_for_a_board_only_part_stays_with_it() {
    let mut s = flat();
    let mut c = s.project.boards[0].components[0].clone();
    (c.designator, c.id, c.part, c.unique_id) = ("R9".into(), s.project.new_id(), String::new(), String::new());
    c.placement.at.x = 90_000_000;
    let mut b = (*s.project.boards[0]).clone();
    b.components.push(c);
    s.project.boards[0] = b.into();
    leave_off(&mut s, "R9");
    assert_eq!(off_at(&mut s, 0), [10, 90]);
    rename(&mut s, "R2", "R9");
    assert_eq!(off_at(&mut s, 0), [10, 90]);
}

/// An edit that leaves the sheets alone still says when it takes a board-only part's entry away.
#[test]
fn removing_a_board_only_part_warns_of_its_entry() {
    let mut s = flat();
    run(&mut s, "pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["90mm", "10mm"], "designator": "R9"}));
    leave_off(&mut s, "R9");
    let r = run(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(s.project.boards[0].components.iter().all(|c| c.designator != "R9"), "{r}");
    assert!(r["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("has an entry for R9")))), "{r}");
}

/// R154: a channel added after one is deleted is not the deleted one.
#[test]
fn r154_a_new_channel_does_not_inherit_a_deleted_ones_entry() {
    let (mut s, ids) = three();
    delete(&mut s, 0, ids[1]);
    add_channel(&mut s, "3000mil");
    rename(&mut s, "R1", "R5");
    // The board still has the deleted channel's part, which stays left off.
    assert_eq!(off_at(&mut s, 0), [20]);
    update(&mut s, 0);
    assert!(off_at(&mut s, 0).is_empty(), "the new channel is fitted");
}

/// R155: commands on a new name while the board has the old one are not lost.
#[test]
fn r155_a_new_name_works_before_update_pcb() {
    let (mut s, _) = three();
    rename(&mut s, "R1", "R5");
    leave_off(&mut s, "R5.3");
    assert_eq!(off_at(&mut s, 0), [20, 30]);
    run(&mut s, "project.variant.fit", json!({"designators": ["R5.2"], "fitted": true}));
    assert_eq!(off_at(&mut s, 0), [30]);
    run(&mut s, "project.variant.set_param", json!({"designator": "R5.1", "name": "Value", "value": "4k7"}));
    let bom = run(&mut s, "reports.bill_of_materials", json!({"columns": ["Designator", "Value"], "group": false}));
    assert!(bom["rows"].as_array().unwrap().contains(&json!(["R1.1", "4k7"])), "{bom}");
    run(&mut s, "project.variant.exclude", json!({"designators": ["R5.3"]}));
    update(&mut s, 0);
    assert!(off_at(&mut s, 0).is_empty());
}

/// R156: a panel of the board still knows its parts after a rename, and leaves off the
/// same part in every copy.
#[test]
fn r156_a_panel_needs_no_warning() {
    let mut s = flat();
    let panel = run(&mut s, "pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 2}))["board"].as_u64().unwrap() as usize;
    rename(&mut s, "R1", "R5");
    let r = run(&mut s, "reports.bill_of_materials", json!({"board": panel, "columns": ["Designator"], "group": false}));
    let listed: Vec<&str> = r["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap()).collect();
    assert!(listed.len() == 2 && listed.iter().all(|d| d.starts_with("R2")), "{listed:?}");
    assert!(!r["warnings"].to_string().contains("applies to none of"), "{r}");
}

/// R157: a second board added and updated before the first one.
#[test]
fn r157_a_second_board_agrees_with_the_first() {
    let renumbered: Step = |s, id| delete(s, 0, id);
    let swapped: Step = |s, _| swap(s, "R1", "R2");
    for (case, step) in [("delete", renumbered), ("swap", swapped)] {
        let (mut s, ids) = three();
        step(&mut s, ids[0]);
        let b = add_board(&mut s);
        update(&mut s, b);
        let names: Vec<String> = s.project.boards[b].components.iter().map(|c| c.designator.clone()).collect();
        // Where the first board's parts sit, on the second too.
        for d in names {
            let c = s.project.boards[b].components.iter().find(|c| c.designator == d).unwrap();
            let x = s.project.boards[0].components.iter().find(|o| o.part == c.part).map(|o| o.placement.at.x / 1_000_000).unwrap();
            put(&mut s, b, &[(&d, x)]);
        }
        assert_eq!((off_at(&mut s, 0), off_at(&mut s, b)), (vec![20], vec![20]), "{case}");
        update(&mut s, 0);
        assert_eq!((off_at(&mut s, 0), off_at(&mut s, b)), (vec![20], vec![20]), "{case}");
    }
}

/// R158: taking a deleted part's name takes none of its entries.
#[test]
fn r158_a_deleted_parts_name_brings_no_entry() {
    let mut s = flat();
    let id = id_of(&s, 0, "R1");
    delete(&mut s, 0, id);
    run(&mut s, "sch.back_annotate", json!({"mapping": [{"from": "R2", "to": "R1"}]}));
    // The board is behind: it still has both, and still leaves off the deleted one.
    assert_eq!(off_at(&mut s, 0), [10]);
    update(&mut s, 0);
    assert!(off_at(&mut s, 0).is_empty());
    let check = run(&mut s, "design.check", json!({}));
    let variants = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "variants").unwrap();
    assert!(!variants["ok"].as_bool().unwrap_or(true) && variants.to_string().contains("R1"), "{variants}");
}

#[test]
fn undo_and_redo_keep_the_entry_on_its_part() {
    let mut s = flat();
    rename(&mut s, "R1", "R5");
    update(&mut s, 0);
    assert_eq!(off_at(&mut s, 0), [10], "a renamed part keeps its place");
    put(&mut s, 0, &[("R5", 30)]);
    let after = s.project.clone();
    for _ in 0..3 {
        s.undo();
    }
    assert_eq!(off_at(&mut s, 0), [10]);
    for _ in 0..3 {
        s.redo();
    }
    assert!(after == s.project);
    assert_eq!(off_at(&mut s, 0), [30]);
}

/// Every file of the project saved as `dir/a.ccprj`, by name.
fn save(s: &mut Session, dir: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    std::fs::create_dir_all(dir).unwrap();
    run(s, "project.save", json!({"path": dir.join("a.ccprj")}));
    std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap())).collect()
}

fn open(dir: &std::path::Path) -> (Session, Value) {
    let mut s = coppercraft_engine::session();
    let r = run(&mut s, "project.open", json!({"path": dir.join("a.ccprj")}));
    (s, r)
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("coppercraft-422-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn saving_twice_gives_the_same_bytes() {
    let dir = scratch("twice");
    let mut s = flat();
    let first = save(&mut s, &dir);
    let (mut back, _) = open(&dir);
    assert!(save(&mut back, &dir) == first);
    assert_eq!(off_at(&mut back, 0), [10]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_deleted_parts_id_is_not_used_again_after_a_reload() {
    let dir = scratch("ids");
    let mut s = flat();
    place(&mut s, 0, "R3", 4000);
    leave_off(&mut s, "R3");
    let id = id_of(&s, 0, "R3");
    delete(&mut s, 0, id);
    save(&mut s, &dir);
    let (mut back, _) = open(&dir);
    place(&mut back, 0, "R3", 4000);
    assert_ne!(id_of(&back, 0, "R3"), id);
    let v = run(&mut back, "project.variant.list", json!({}));
    assert!(!v["variants"][0]["not_fitted"].as_array().unwrap().contains(&json!("R3")), "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A project of the beta that wrote designators: each name becomes its part when it is read,
/// and what is no part's name is kept, warned about and failed by design.check.
#[test]
fn a_variant_written_by_name_is_read_onto_its_parts() {
    let dir = scratch("names");
    let mut s = flat();
    s.project.variants[0].not_fitted = ["R1", "R77"].map(|n| coppercraft_model::PartRef::Legacy(n.into())).into();
    save(&mut s, &dir);
    let (mut back, r) = open(&dir);
    assert!(r["warnings"].to_string().contains("R77"), "{r}");
    rename(&mut back, "R1", "R5");
    assert_eq!(off_at(&mut back, 0), [10]);
    let check = run(&mut back, "design.check", json!({}));
    let variants = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "variants").unwrap();
    assert!(variants.to_string().contains("R77"), "{variants}");
    let again = save(&mut back, &dir);
    assert!(again.values().any(|b| String::from_utf8_lossy(b).contains(r#"{"name":"R77"}"#)));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A beta project saved between a rename and Update PCB can name one part twice.
#[test]
fn a_part_written_under_both_names_takes_what_was_set_on_the_new_one() {
    let mut s = flat();
    rename(&mut s, "R1", "R5");
    let value = |name: &str, v: &str| (coppercraft_model::PartRef::Legacy(name.into()), coppercraft_model::Param { name: "Value".into(), value: v.into() });
    s.project.variants[0].not_fitted.clear();
    // The new name first in the file, so that order alone cannot decide it.
    s.project.variants[0].overrides = vec![value("R5", "new"), value("R1", "old")];
    assert!(coppercraft_connect::variants::resolve(&mut s.project, &Default::default()).is_empty());
    let v = coppercraft_connect::variants::view(&s.project, Some("Lite"), None).unwrap();
    assert_eq!(v.overrides.iter().map(|(d, q)| (d.as_str(), q.value.as_str())).collect::<Vec<_>>(), [("R5", "new")]);
    assert_eq!(s.project.variants[0].overrides.len(), 1);
}

/// An Altium variation names a part by its unique id first, then by designator.
#[test]
fn an_altium_variation_is_matched_by_unique_id_then_name() {
    let mut s = flat();
    // As an import leaves it.
    let mut sheet = (*s.project.sheets[0]).clone();
    for item in &mut sheet.items {
        if let sch::Kind::Component(c) = &mut item.kind && c.designator == "R2" {
            c.unique_id = "ABCDEFGH".into();
        }
    }
    s.project.sheets[0] = sheet.into();
    let uid = "ABCDEFGH";
    s.project.variants[0].not_fitted = ["RENAMED", "R1"].map(|n| coppercraft_model::PartRef::Legacy(n.into())).into();
    let unmatched = coppercraft_connect::variants::resolve(&mut s.project, &[("RENAMED".to_string(), format!("\\{uid}"))].into());
    assert!(unmatched.is_empty(), "{unmatched:?}");
    assert_eq!(off_at(&mut s, 0), [10, 20]);
}

/// The entry is on the part's lowest unit, and moves to another when that one is deleted.
#[test]
fn deleting_a_unit_keeps_the_parts_entry() {
    let mut s = flat();
    place(&mut s, 0, "U1", 4000);
    place(&mut s, 0, "U2", 5000);
    let mut unit = 0;
    let mut sheet = (*s.project.sheets[0]).clone();
    for item in &mut sheet.items {
        if let sch::Kind::Component(c) = &mut item.kind && c.designator.starts_with('U') {
            unit += 1;
            (c.designator, c.part, c.part_count) = ("U1".into(), unit, 2);
        }
    }
    s.project.sheets[0] = sheet.into();
    update(&mut s, 0);
    put(&mut s, 0, &[("U1", 30)]);
    leave_off(&mut s, "U1");
    assert_eq!(off_at(&mut s, 0), [10, 30]);
    let first = s.project.sheets[0].items.iter().filter(|i| matches!(&i.kind, sch::Kind::Component(c) if c.designator == "U1")).map(|i| i.id.0).min().unwrap();
    delete(&mut s, 0, first);
    assert_eq!(off_at(&mut s, 0), [10, 30]);
    update(&mut s, 0);
    assert_eq!(off_at(&mut s, 0), [10, 30]);
}

#[test]
fn replacing_and_reloading_a_part_keep_its_entry() {
    let mut s = flat();
    run(&mut s, "sch.tools.swap_parts", json!({"designators": ["R1"], "part": "RES-0805"}));
    assert_eq!(off_at(&mut s, 0), [10]);
    run(&mut s, "library.update_symbols", json!({"designators": ["R1"], "apply": true}));
    update(&mut s, 0);
    assert_eq!(off_at(&mut s, 0), [10]);
}

/// An alternate on a part with a DNP parameter stays out of the variant's BOM, so choosing it says so.
#[test]
fn an_alternate_for_a_dnp_part_says_it_is_not_fitted() {
    let mut s = flat();
    let choose = |s: &mut Session| run(s, "project.variant.alternate", json!({"designator": "R2", "part": "CAP-0603"}))["warning"].to_string();
    assert!(!choose(&mut s).contains("DNP"));
    run(&mut s, "sch.set_param", json!({"designator": "R2", "name": "DNP", "value": "yes"}));
    let w = choose(&mut s);
    assert!(w.contains("R2 is marked DNP") && w.contains("project.variant.set_param"), "{w}");
    run(&mut s, "project.variant.set_param", json!({"designator": "R2", "name": "DNP", "value": "no"}));
    assert!(!choose(&mut s).contains("DNP"));
    let r = run(&mut s, "reports.bill_of_materials", json!({"board": 0, "columns": ["Designator", "Value"], "group": false}));
    assert_eq!(r["rows"], json!([["R2", "100n"]]));
}

/// What only the schematic says about a part is on every copy of it on a panel, in every output.
#[test]
fn panel_copies_have_what_only_the_schematic_says() {
    let mut s = flat();
    run(&mut s, "project.variant.exclude", json!({"designators": ["R1"]}));
    for (d, mpn) in [("R1", "INVENTED-1"), ("R2", "INVENTED-2")] {
        run(&mut s, "sch.set_param", json!({"designator": d, "name": "MPN", "value": mpn}));
    }
    // A board from before the values were on it.
    for c in &mut s.project.boards[0].components {
        c.params.clear();
    }
    let panel = run(&mut s, "pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 2}))["board"].as_u64().unwrap() as usize;
    let flat = coppercraft_model::panel::flatten_project(&s.project, panel).unwrap();
    let ipc = coppercraft_outjob::ipc2581::write(&flat, panel, None, "2026-12-23T00:00:00", &mut vec![]).unwrap();
    assert!(ipc.contains("INVENTED-1") && ipc.contains("INVENTED-2") && ipc.contains("R2_2"));
    let check = run(&mut s, "design.check", json!({"board": panel}));
    let values = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "value").unwrap_or_else(|| panic!("{check}"));
    assert_eq!(values["details"].as_array().map_or(0, Vec::len), 0, "{values}");
}

/// A part whose own name ends like a panel copy's: only its copies are left off, not the other
/// part's copy that would be called the same (#607).
#[test]
fn a_name_like_a_panel_copys_is_not_mistaken_for_one() {
    for keyed in [true, false] {
        let mut s = flat();
        run(&mut s, "project.variant.exclude", json!({"designators": ["R1"]}));
        rename(&mut s, "R2", "R1_2");
        for (d, mpn) in [("R1", "INVENTED-1"), ("R1_2", "INVENTED-2")] {
            run(&mut s, "sch.set_param", json!({"designator": d, "name": "MPN", "value": mpn}));
        }
        update(&mut s, 0);
        leave_off(&mut s, "R1_2");
        for c in &mut s.project.boards[0].components {
            c.params.clear();
            if !keyed {
                c.part.clear();
            }
        }
        let panel = run(&mut s, "pcb.panel.new", json!({"board": 0, "rows": 1, "cols": 2}))["board"].as_u64().unwrap();
        let mut bom = |variant: &str| {
            let r = run(&mut s, "reports.bill_of_materials", json!({"board": panel, "variant": variant, "columns": ["Designator", "MPN"], "group": false}));
            r["rows"].as_array().unwrap().iter().map(|r| format!("{} {}", r[0].as_str().unwrap(), r[1].as_str().unwrap())).collect::<Vec<_>>()
        };
        assert_eq!(bom(""), ["R1_1 INVENTED-1", "R1_2 INVENTED-1", "R1_2_1 INVENTED-2", "R1_2_2 INVENTED-2"], "keyed: {keyed}");
        if keyed {
            assert_eq!(bom("Lite"), ["R1_1 INVENTED-1", "R1_2 INVENTED-1"]);
        }
    }
}
