//! What `board_matches_schematic` calls a difference, and what is only another name (#602).

use coppercraft_engine::Session;
use coppercraft_model::{pcb, sch};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}
fn mil(x: i64) -> String {
    format!("{x}mil")
}
fn res(s: &mut Session, sheet: usize, d: &str, x: i64, y: i64) {
    run(s, "sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [mil(x), mil(y)], "designator": d, "value": "10k"}));
}
fn wire(s: &mut Session, sheet: usize, x: [i64; 2], y: i64) {
    run(s, "sch.place.wire", json!({"sheet": sheet, "points": [[mil(x[0]), mil(y)], [mil(x[1]), mil(y)]]}));
}

/// R1 to R4 in a row: IN, R1, A, R2, a net with no label, R3, B, R4, OUT. On the board too.
fn row() -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for (d, x) in [("R1", 2000), ("R2", 3000), ("R3", 4000), ("R4", 5000)] {
        res(&mut s, 0, d, x, 2000);
    }
    for (net, x) in [("IN", [1400, 1800]), ("A", [2200, 2800]), ("", [3200, 3800]), ("B", [4200, 4800]), ("OUT", [5200, 5600])] {
        wire(&mut s, 0, x, 2000);
        if !net.is_empty() {
            run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": [mil(x[0] + 100), "2000mil"], "text": net}));
        }
    }
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(said(&mut s), (vec![], vec![]));
    s
}

/// What the two checks list: the differences, which block, and the other names, which do not.
fn said(s: &mut Session) -> (Vec<String>, Vec<String>) {
    let v = run(s, "design.check", json!({}));
    let of = |name: &str, blocking: bool| {
        let c = v["checks"].as_array().unwrap().iter().find(|c| c["name"] == name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(c["blocking"], blocking);
        c["details"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect()
    };
    (of("board_matches_schematic", true), of("net_names", false))
}

fn rename_net(s: &mut Session, from: &str, to: &str) {
    s.project.boards[0].nets.iter_mut().find(|n| n.name == from).unwrap_or_else(|| panic!("no net {from}")).name = to.into();
}
/// Put a pad of the board on another net.
fn put(s: &mut Session, d: &str, pad: &str, net: &str) {
    let b = &mut s.project.boards[0];
    let id = b.net(net).unwrap_or_else(|| { b.nets.push(pcb::Net { name: net.into() }); pcb::NetId(b.nets.len() as u32 - 1) });
    let c = b.components.iter_mut().find(|c| c.designator == d).unwrap();
    for i in &mut c.footprint.items {
        if let pcb::Kind::Pad(p) = &mut i.kind && p.name == pad { (p.net, i.net) = (Some(id), Some(id)) }
    }
}

#[test]
fn capitals_and_automatic_names_are_no_difference() {
    let mut s = row();
    rename_net(&mut s, "A", "a");
    rename_net(&mut s, "NetR2_2", "NetR3_1");
    assert_eq!(said(&mut s), (vec![], vec![]));
}

#[test]
fn another_typed_name_for_the_same_pins_only_warns() {
    let mut s = row();
    rename_net(&mut s, "A", "OLD");
    let (wrong, names) = said(&mut s);
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(names, ["OLD on the board is called A in the schematic"]);
    run(&mut s, "pcb.update_from_schematic", json!({}));
    assert_eq!(said(&mut s), (vec![], vec![]));
}

#[test]
fn two_names_the_other_way_round_say_what_that_does_to_the_rules() {
    let mut s = row();
    rename_net(&mut s, "A", "X");
    rename_net(&mut s, "B", "A");
    rename_net(&mut s, "X", "B");
    let (wrong, names) = said(&mut s);
    assert_eq!(wrong, Vec::<String>::new());
    assert!(names.len() == 2 && names.iter().all(|n| n.contains("rules and net classes go by name")), "{names:?}");
    assert!(names.iter().any(|n| n.starts_with("B on the board is called A in the schematic, and the board has another net called A")), "{names:?}");
}

#[test]
fn a_wrong_net_a_split_a_joined_net_and_a_missing_part_block_beside_renamed_nets() {
    let renamed = || {
        let mut s = row();
        rename_net(&mut s, "IN", "OLD_IN");
        rename_net(&mut s, "A", "OLD_A");
        rename_net(&mut s, "NetR2_2", "NetR3_1");
        s
    };
    // A pin on the wrong net.
    let mut s = renamed();
    put(&mut s, "R4", "1", "OLD_A");
    assert_eq!(said(&mut s).0, ["Pad R4-1 is on OLD_A on the board but B in the schematic"]);
    // A renamed net in two parts.
    let mut s = renamed();
    put(&mut s, "R2", "1", "NEW");
    let (wrong, _) = said(&mut s);
    assert!(wrong.len() == 1 && wrong[0].ends_with("but A in the schematic"), "{wrong:?}");
    // Two nets made one: neither of B's pins is on a net of its own.
    let mut s = renamed();
    for (d, p) in [("R3", "2"), ("R4", "1")] { put(&mut s, d, p, "OLD_A") }
    let (wrong, _) = said(&mut s);
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    // An automatic name does not hide a pin that is on another net.
    let mut s = renamed();
    put(&mut s, "R3", "1", "OUT");
    let (wrong, _) = said(&mut s);
    assert!(wrong.len() == 1 && wrong[0].starts_with("Pad R3-1 is on OUT on the board but NetR2_2 in"), "{wrong:?}");
    // A part that is not on the board, and one that is only there.
    let mut s = renamed();
    s.project.boards[0].components.retain(|c| c.designator != "R4");
    assert_eq!(said(&mut s).0, ["R4 is in the schematic but not on the board"]);
    let mut s = renamed();
    let sheet = &mut s.project.sheets[0];
    sheet.items.retain(|i| !matches!(&i.kind, sch::Kind::Component(c) if c.designator == "R4"));
    let (wrong, _) = said(&mut s);
    assert_eq!(wrong, ["R4 is on the board but not in the schematic"]);
}

/// R1 and R2 on a sheet used twice, on the board under the names Altium would leave them.
fn channels(name: impl Fn(&str) -> String) -> Session {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    run(&mut s, "sch.sheet.add", json!({"name": "Channel"}));
    res(&mut s, 1, "R1", 2000, 2000);
    res(&mut s, 1, "R2", 3000, 2000);
    wire(&mut s, 1, [2200, 2800], 2000);
    for y in ["5000mil", "3000mil"] {
        run(&mut s, "sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", y], "child_sheet": "Channel"}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for c in s.project.boards[0].components.iter_mut() {
        c.designator = name(&c.designator);
        c.unique_id = String::new();
    }
    s
}

#[test]
fn a_channels_part_is_known_by_its_link_whatever_it_is_called() {
    for name in [(|d: &str| d[..2].to_string()) as fn(&str) -> String, |d| format!("{}{}", &d[..2], if d.ends_with('1') { "A" } else { "B" })] {
        let mut s = channels(name);
        assert_eq!(said(&mut s), (vec![], vec![]));
        // One channel's part gone: that one is missing, not its twin.
        let b = &mut s.project.boards[0];
        let first = b.components.iter().position(|c| c.designator.starts_with("R1")).unwrap();
        b.components.remove(first);
        let (wrong, _) = said(&mut s);
        assert_eq!(wrong, ["R1.1 is in the schematic but not on the board"]);
    }
}

#[test]
fn a_linked_part_with_another_name_is_still_out_of_step() {
    let mut s = row();
    run(&mut s, "sch.set_param", json!({"designator": "R4", "name": "Designator", "value": "R9"}));
    assert_eq!(said(&mut s).0, ["R4 on the board is called R9 in the schematic"]);
    // The name goes to another part: R4 on the board is not the new R4.
    res(&mut s, 0, "R4", 5000, 4000);
    let (wrong, _) = said(&mut s);
    assert!(wrong.contains(&"R4 is in the schematic but not on the board".to_string()) && wrong.contains(&"R4 on the board is called R9 in the schematic".to_string()), "{wrong:?}");
}

#[test]
fn a_part_from_no_sheet_says_so() {
    let mut s = row();
    // As imported: the board part names a schematic part that no sheet has, and the sheet's R4 is
    // another part.
    let b = &mut s.project.boards[0];
    let c = b.components.iter_mut().find(|c| c.designator == "R4").unwrap();
    (c.part, c.unique_id) = (String::new(), "\\ABCDEFGH".into());
    for i in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut i.kind && c.designator == "R4" { c.unique_id = "QRSTUVWX".into() }
    }
    assert_eq!(said(&mut s).0, Vec::<String>::new(), "the same wiring is no difference");
    put(&mut s, "R4", "2", "IN");
    let (wrong, _) = said(&mut s);
    assert!(wrong.iter().any(|w| w.starts_with("Pad R4-2 is on IN")) && wrong.iter().any(|w| w.starts_with("R4 on the board was made from a schematic part that is on no sheet of this project")), "{wrong:?}");
    // With nothing of that name either, it is only on the board.
    s.project.boards[0].components.iter_mut().find(|c| c.designator == "R4").unwrap().designator = "R40".into();
    let (wrong, _) = said(&mut s);
    assert!(wrong.iter().any(|w| w.starts_with("R40 is on the board but not in the schematic: its schematic part is on no sheet of this project")), "{wrong:?}");
}

#[test]
fn many_other_names_are_one_line() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for k in 0..15 {
        let y = 2000 + 500 * k;
        res(&mut s, 0, &format!("R{}", 2 * k + 1), 2000, y);
        res(&mut s, 0, &format!("R{}", 2 * k + 2), 3000, y);
        wire(&mut s, 0, [2200, 2800], y);
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": ["2300mil", mil(y)], "text": format!("N{k}")}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for k in 0..15 { rename_net(&mut s, &format!("N{k}"), &format!("OLD{k}")) }
    let (wrong, names) = said(&mut s);
    assert_eq!(wrong, Vec::<String>::new());
    assert!(names.len() == 1 && names[0].starts_with("15 nets have another name on the board than in the schematic") && names[0].ends_with("and 5 more"), "{names:?}");
}

#[test]
fn a_net_of_one_pin_that_altium_named_is_no_net() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    res(&mut s, 0, "R1", 2000, 2000);
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    put(&mut s, "R1", "1", "NetR1_1");
    assert_eq!(said(&mut s).0, Vec::<String>::new());
    // On a net somebody named, or with another pin on it, it is a difference.
    put(&mut s, "R1", "1", "VCC");
    assert_eq!(said(&mut s).0, ["Pad R1-1 is on VCC on the board but no net in the schematic"]);
    put(&mut s, "R1", "1", "NetR1_1");
    put(&mut s, "R1", "2", "NetR1_1");
    assert_eq!(said(&mut s).0.len(), 2);
}

#[test]
fn an_unnumbered_pad_is_named_in_words_in_the_board_check() {
    let mut s = row();
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R1").unwrap();
    for i in &mut c.footprint.items {
        if let pcb::Kind::Pad(p) = &mut i.kind && p.name == "1" {
            p.name.clear();
        }
    }
    put(&mut s, "R1", "", "VCC");
    let (wrong, _) = said(&mut s);
    assert!(wrong.iter().any(|w| w.starts_with("A pad of R1 that has no number is on VCC")), "{wrong:?}");
    // The pad in the design file keeps its empty number.
    let c = s.project.boards[0].components.iter().find(|c| c.designator == "R1").unwrap();
    assert!(c.footprint.items.iter().any(|i| matches!(&i.kind, pcb::Kind::Pad(p) if p.name.is_empty())));
}

#[test]
fn a_part_a_variant_fits_in_place_of_another_is_that_part() {
    let mut s = row();
    let c = s.project.boards[0].components.iter_mut().find(|c| c.designator == "R4").unwrap();
    (c.part, c.unique_id) = (String::new(), "\\ABCDEFGH@Lite".into());
    for i in &mut s.project.sheets[0].items {
        if let sch::Kind::Component(c) = &mut i.kind && c.designator == "R4" { c.unique_id = "ABCDEFGH".into() }
    }
    put(&mut s, "R4", "2", "IN");
    assert_eq!(said(&mut s).0, ["Pad R4-2 is on IN on the board but OUT in the schematic"]);
}

#[test]
fn nets_that_share_few_pins_are_not_one_net_with_two_names() {
    // Two nets of four pins, and on the board every pin is on a net of its own.
    let mut s = coppercraft_engine::session();
    run(&mut s, "sch.sheet.add", json!({"name": "Main"}));
    for k in 0..8 {
        let y = 2000 + 500 * k;
        res(&mut s, 0, &format!("R{}", k + 1), 2000, y);
        wire(&mut s, 0, [2200, 2800], y);
        run(&mut s, "sch.place.net_label", json!({"sheet": 0, "at": ["2300mil", mil(y)], "text": if k < 4 { "BUS" } else { "REST" }}));
    }
    run(&mut s, "pcb.board.add", json!({"name": "PCB1"}));
    run(&mut s, "pcb.update_from_schematic", json!({}));
    for k in 1..=8 { put(&mut s, &format!("R{k}"), "2", ["OTHER", "X2", "X3", "X4", "X5", "X6", "X7", "X8"][k - 1]) }
    let (wrong, names) = said(&mut s);
    assert_eq!((wrong.len(), names), (8, vec![]), "{wrong:?}");
}
