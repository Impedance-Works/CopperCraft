//! Multi-channel design: several sheet symbols for one sheet, and `Repeat(Name, First, Last)`,
//! give each channel its own parts (R1.1, R1.2) and local nets, on the board too.

use coppercraft_engine::Session;
use coppercraft_model::pcb;
use serde_json::{Value, json};

fn mil(x: i64) -> String {
    format!("{x}mil")
}

/// A resistor at (x, y) mil, its pins 200 mil to the left (1) and right (2).
fn res(s: &mut Session, sheet: usize, des: &str, x: i64, y: i64) {
    s.run("sch.place.part", json!({"sheet": sheet, "part": "RES-0603", "at": [mil(x), mil(y)], "designator": des, "value": "10k"})).unwrap();
}
fn wire(s: &mut Session, sheet: usize, pts: &[(i64, i64)]) {
    s.run("sch.place.wire", json!({"sheet": sheet, "points": pts.iter().map(|p| json!([mil(p.0), mil(p.1)])).collect::<Vec<_>>()})).unwrap();
}
fn power(s: &mut Session, sheet: usize, x: i64, y: i64) {
    s.run("sch.place.power_port", json!({"sheet": sheet, "at": [mil(x), mil(y)], "net": "GND"})).unwrap();
}

/// Sheet 1, Channel: port SIG - R1 - net MID - R2 - GND. Sheet 0, Main, is empty.
fn channel() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Channel"})).unwrap();
    res(&mut s, 1, "R1", 2000, 2000);
    res(&mut s, 1, "R2", 3000, 2000);
    s.run("sch.place.port", json!({"sheet": 1, "at": ["1000mil", "2000mil"], "name": "SIG", "width": "400mil"})).unwrap();
    wire(&mut s, 1, &[(1400, 2000), (1800, 2000)]);
    wire(&mut s, 1, &[(2200, 2000), (2800, 2000)]);
    s.run("sch.place.net_label", json!({"sheet": 1, "at": ["2500mil", "2000mil"], "text": "MID"})).unwrap();
    wire(&mut s, 1, &[(3200, 2000), (3400, 2000)]);
    power(&mut s, 1, 3400, 2000);
    s
}

/// A symbol for the Channel sheet on Main whose SIG entry (left, 200 mil down) is wired to pin 2 of
/// a resistor `des`, whose pin 1 is on GND. Returns the symbol's id.
fn use_channel(s: &mut Session, des: &str, y: i64) -> u64 {
    let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", mil(y)], "child_sheet": "Channel"})).unwrap()["id"].as_u64().unwrap();
    res(s, 0, des, 3000, y - 200);
    wire(s, 0, &[(3200, y - 200), (4000, y - 200)]);
    power(s, 0, 2800, y - 200);
    id
}

fn two_copies() -> (Session, [u64; 2]) {
    let mut s = channel();
    let ids = [use_channel(&mut s, "R10", 5000), use_channel(&mut s, "R11", 3000)];
    (s, ids)
}

/// The pins on the net that has `pin`.
fn on_net(s: &mut Session, pin: &str) -> Vec<String> {
    let nl = s.run("design.netlist", json!({})).unwrap();
    let pins = |n: &Value| n["pins"].as_array().unwrap().iter().map(|p| format!("{}.{}", p["designator"].as_str().unwrap(), p["pin"].as_str().unwrap())).collect::<Vec<_>>();
    nl["nets"].as_array().unwrap().iter().map(pins).find(|ps| ps.iter().any(|p| p == pin)).unwrap_or_default()
}

fn update(s: &mut Session) -> Value {
    if s.project.boards.is_empty() {
        s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    }
    s.run("pcb.update_from_schematic", json!({})).unwrap()
}

fn on_board(s: &Session) -> Vec<String> {
    let mut d: Vec<String> = s.project.boards[0].components.iter().map(|c| c.designator.clone()).collect();
    d.sort();
    d
}

/// The net of a board pad.
fn pad_net(s: &Session, des: &str, pad: &str) -> String {
    let b = &s.project.boards[0];
    let c = b.components.iter().find(|c| c.designator == des).unwrap_or_else(|| panic!("no {des} on the board"));
    let net = c.footprint.items.iter().find_map(|i| match &i.kind { pcb::Kind::Pad(p) if p.name == pad => p.net, _ => None }).unwrap();
    b.nets[net.0 as usize].name.clone()
}

#[test]
fn two_copies_of_a_symbol_give_two_sets_of_parts() {
    let (mut s, _) = two_copies();
    let r = update(&mut s);
    assert_eq!(on_board(&s), ["R1.1", "R1.2", "R10", "R11", "R2.1", "R2.2"], "{r}");
    assert_eq!(r["warnings"], json!([]));
    // Each symbol's entry reaches its own channel only.
    assert_eq!(on_net(&mut s, "R10.2"), ["R1.1.1", "R10.2"]);
    assert_eq!(on_net(&mut s, "R11.2"), ["R1.2.1", "R11.2"]);
    // The nets inside a channel are its own; power is shared.
    assert_eq!(on_net(&mut s, "R1.1.2"), ["R1.1.2", "R2.1.1"]);
    assert_eq!(on_net(&mut s, "R1.2.2"), ["R1.2.2", "R2.2.1"]);
    assert_eq!(on_net(&mut s, "R10.1"), ["R10.1", "R11.1", "R2.1.2", "R2.2.2"]);
    assert_eq!((pad_net(&s, "R1.1", "2"), pad_net(&s, "R1.2", "2")), ("MID.1".into(), "MID.2".into()));
    assert_eq!((pad_net(&s, "R1.1", "1"), pad_net(&s, "R11", "2")), ("SIG.1".into(), "SIG.2".into()));
    // The drawing still has one R1, and ERC has nothing against it.
    assert_eq!(s.project.sch_components().filter(|(_, c)| c.designator == "R1").count(), 1);
    let erc = s.run("sch.erc", json!({})).unwrap();
    assert_eq!(erc["errors"], 0, "{erc:#}");
}

fn at(s: &Session, des: &str) -> coppercraft_model::geom::Point {
    s.project.boards[0].components.iter().find(|c| c.designator == des).unwrap_or_else(|| panic!("no {des} on the board")).placement.at
}
fn place(s: &mut Session, des: &str, x: i64) {
    s.run("pcb.component.place", json!({"board": 0, "designator": des, "at": [format!("{x}mm"), "77mm"]})).unwrap();
}
fn refusal(s: &mut Session, id: &str, v: Value) -> String {
    s.run(id, v).unwrap_err().to_string()
}
fn drawn(s: &Session, des: &str) -> coppercraft_model::sch::Component {
    s.project.sch_components().find(|(_, c)| c.designator == des).unwrap_or_else(|| panic!("no {des} drawn")).1.clone()
}

#[test]
fn a_second_update_changes_nothing() {
    let (mut s, _) = two_copies();
    update(&mut s);
    let before = s.project.boards[0].clone();
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"], &r["renamed"]), (&json!([]), &json!([]), &Value::Null), "{r}");
    assert!(before == s.project.boards[0], "the board changed");
    assert_eq!(s.run("sch.update_from_pcb", json!({})).unwrap(), json!({"changes": [], "warnings": []}));
    let check = s.run("design.check", json!({})).unwrap();
    let of = |n: &str| check["checks"].as_array().unwrap().iter().find(|c| c["name"] == n).unwrap().clone();
    assert_eq!(of("board_matches_schematic")["ok"], true, "{check:#}");
}

#[test]
fn removing_a_copy_removes_only_its_parts() {
    let mut s = channel();
    let ids = [use_channel(&mut s, "R10", 7000), use_channel(&mut s, "R11", 5000), use_channel(&mut s, "R12", 3000)];
    update(&mut s);
    for (d, x) in [("R1.1", 11), ("R1.2", 12), ("R1.3", 13), ("R2.3", 23)] {
        place(&mut s, d, x);
    }
    let (first, last) = (at(&s, "R1.1"), at(&s, "R1.3"));
    let r2 = at(&s, "R2.3");
    // Without the middle symbol the third becomes channel 2: same parts, same places, new names.
    s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": ids[1]}]})).unwrap();
    let r = update(&mut s);
    assert_eq!(on_board(&s), ["R1.1", "R1.2", "R10", "R11", "R12", "R2.1", "R2.2"], "{r}");
    assert_eq!(r["removed"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!((at(&s, "R1.1"), at(&s, "R1.2"), at(&s, "R2.2")), (first, last, r2));
    // Down to one use: plain names again, still in place, and nothing left over.
    s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": ids[0]}]})).unwrap();
    update(&mut s);
    assert_eq!(on_board(&s), ["R1", "R10", "R11", "R12", "R2"]);
    assert_eq!((at(&s, "R1"), at(&s, "R2")), (last, r2));
}

#[test]
fn a_second_copy_keeps_the_first_ones_layout_and_variants() {
    let mut s = channel();
    let first = use_channel(&mut s, "R10", 5000);
    update(&mut s);
    assert_eq!(on_board(&s), ["R1", "R10", "R2"]);
    assert_eq!(s.project.boards[0].components.iter().filter(|c| !c.unique_id.is_empty()).count(), 0);
    place(&mut s, "R1", 11);
    let was = at(&s, "R1");
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.fit", json!({"designators": ["R1"], "fitted": false})).unwrap();
    use_channel(&mut s, "R11", 3000);
    let r = update(&mut s);
    assert_eq!(r["renamed"], json!([{"from": "R1", "to": "R1.1"}, {"from": "R2", "to": "R2.1"}]), "{r}");
    assert_eq!(on_board(&s), ["R1.1", "R1.2", "R10", "R11", "R2.1", "R2.2"]);
    assert_eq!(at(&s, "R1.1"), was);
    assert_eq!(variant(&s).0, ["R1.1", "R1.2"]);
    // Moving a symbol changes neither names nor links.
    let before = s.project.boards[0].clone();
    s.run("edit.move", json!({"items": [{"in": "sheet", "sheet": 0, "id": first}], "dx": 0, "dy": "-4000mil"})).unwrap();
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"], &r["renamed"]), (&json!([]), &json!([]), &Value::Null), "{r}");
    let links = |b: &pcb::Board| b.components.iter().map(|c| (c.designator.clone(), c.unique_id.clone(), c.placement.at)).collect::<Vec<_>>();
    assert_eq!(links(&before), links(&s.project.boards[0]));
}

#[test]
fn repeat_and_nested_symbols_reach_the_board() {
    let mut s = channel();
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Ch, 1, 3)", "file": "Channel", "entries": []})).unwrap();
    update(&mut s);
    assert_eq!(on_board(&s), ["R1.1", "R1.2", "R1.3", "R2.1", "R2.2", "R2.3"]);

    // Main opens Mid twice; Mid opens Channel twice.
    let mut s = channel();
    s.run("sch.sheet.add", json!({"name": "Mid"})).unwrap();
    for (sheet, child) in [(0, "Mid"), (2, "Channel")] {
        for y in [3000, 5000] {
            s.run("sch.place.sheet_symbol", json!({"sheet": sheet, "at": ["4000mil", mil(y)], "child_sheet": child})).unwrap();
        }
    }
    update(&mut s);
    assert_eq!(on_board(&s), ["R1.1.1", "R1.1.2", "R1.2.1", "R1.2.2", "R2.1.1", "R2.1.2", "R2.2.1", "R2.2.2"]);
    assert_eq!(on_net(&mut s, "R1.2.1.2"), ["R1.2.1.2", "R2.2.1.1"]);
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"]), (&json!([]), &json!([])), "{r}");
}

#[test]
fn bad_repeats_and_loops_are_refused_with_the_fix() {
    let bad = |name: &str| {
        let mut s = channel();
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": name, "file": "Channel", "entries": []})).unwrap();
        s
    };
    let mut s = bad("Repeat(Ch, 4, 1)");
    let erc = s.run("sch.erc", json!({})).unwrap();
    let v: Vec<&Value> = erc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "repeated_sheet").collect();
    assert!(v.len() == 1 && v[0]["severity"] == "error" && v[0]["fix"].as_str().unwrap().contains("Repeat(Channel, 1, 4)"), "{erc:#}");
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    assert!(refusal(&mut s, "pcb.update_from_schematic", json!({})).contains("after the last 1"));
    // Two Repeats that both make channel 2.
    let mut s = bad("Repeat(A, 1, 2)");
    s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "3000mil"], "name": "Repeat(B, 2, 3)", "file": "Channel", "entries": []})).unwrap();
    let erc = s.run("sch.erc", json!({})).unwrap();
    let v: Vec<&Value> = erc["violations"].as_array().unwrap().iter().filter(|v| ["repeated_sheet", "duplicate_sheet_index"].contains(&v["kind"].as_str().unwrap())).collect();
    assert!(v.len() == 1 && v[0]["kind"] == "duplicate_sheet_index" && v[0]["severity"] == "error" && v[0]["message"].as_str().unwrap().contains("both make channel 2"), "{erc:#}");
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    assert!(refusal(&mut s, "pcb.update_from_schematic", json!({})).contains("both make channel 2"));
    // Channel opens Main, which opens Channel.
    let (mut s, _) = two_copies();
    s.run("sch.place.sheet_symbol", json!({"sheet": 1, "at": ["6000mil", "5000mil"], "name": "Main", "file": "Main", "entries": []})).unwrap();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    assert!(refusal(&mut s, "pcb.update_from_schematic", json!({})).contains("would never end"));
}

#[test]
fn pin_references_split_at_the_last_dot() {
    let (mut s, _) = two_copies();
    update(&mut s);
    // On the sheet R1.1 is pin 1 of the drawn R1, and R1.2.1 pin 1 in its second channel.
    s.run("sch.place.no_erc", json!({"pin": "R1.1"})).unwrap();
    s.run("sch.place.no_erc", json!({"pin": "R1.2.1"})).unwrap();
    let marks: Vec<_> = s.project.sheets[1].items.iter().filter_map(|i| match &i.kind { coppercraft_model::sch::Kind::NoErc { at, .. } => Some(*at), _ => None }).collect();
    assert!(marks.len() == 2 && marks[0] == marks[1], "{marks:?}");
    // On the board R1.1 is a part, and plain R1 is two of them.
    let e = refusal(&mut s, "pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]}));
    assert!(e.contains("not a pad: write R1.1.1"), "{e}");
    let e = refusal(&mut s, "pcb.swap_pins", json!({"pins": ["R1.7", "R1.8"]}));
    assert!(e.contains("once for each channel (R1.1, R1.2): write R1.1.7"), "{e}");
    s.run("pcb.swap_pins", json!({"pins": ["R1.1.1", "R1.1.2"]})).unwrap();
    assert_eq!((pad_net(&s, "R1.1", "2"), pad_net(&s, "R1.2", "2")), ("SIG.1".into(), "MID.2".into()));
    // Commands that change the drawn part say where to go.
    let e = refusal(&mut s, "sch.set_param", json!({"designator": "R1.2", "name": "Value", "value": "1k"}));
    assert!(e.contains("one channel of R1"), "{e}");
    let e = refusal(&mut s, "pcb.component.set", json!({"designator": "R1.2", "new_designator": "R9"}));
    assert!(e.contains("rename R1 on the sheet"), "{e}");
    let e = refusal(&mut s, "project.variant.exclude", json!({"designators": ["R1"]}));
    assert!(e.contains("R1.1, R1.2"), "{e}");
}

#[test]
fn board_changes_go_back_only_when_every_channel_agrees() {
    let (mut s, _) = two_copies();
    update(&mut s);
    // One channel swapped: the one drawn part cannot follow.
    s.run("pcb.swap_pins", json!({"pins": ["R1.1.1", "R1.1.2"]})).unwrap();
    s.run("pcb.component.set", json!({"designator": "R1.1", "footprint": "RES-0805"})).unwrap();
    let before = s.project.sheets.clone();
    let r = s.run("sch.update_from_pcb", json!({})).unwrap();
    assert_eq!((&r["changes"], r["warnings"].as_array().unwrap().len()), (&json!([]), 2), "{r}");
    assert!(before == s.project.sheets);
    // Both: one change each on the drawn part.
    s.run("pcb.swap_pins", json!({"pins": ["R1.2.1", "R1.2.2"]})).unwrap();
    s.run("pcb.component.set", json!({"designator": "R1.2", "footprint": "RES-0805"})).unwrap();
    let r = s.run("sch.update_from_pcb", json!({})).unwrap();
    let actions: Vec<&str> = r["changes"].as_array().unwrap().iter().map(|c| c["action"].as_str().unwrap()).collect();
    assert_eq!((actions, &r["warnings"]), (vec!["Change Footprint", "Swap Pins"], &json!([])), "{r}");
    assert!(drawn(&s, "R1").footprints[0].contains("0805"));
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"]), (&json!([]), &json!([])), "{r}");
    assert_eq!(pad_net(&s, "R1.2", "2"), "SIG.2");
}

#[test]
fn a_channels_old_name_is_not_carried_back_to_the_drawn_part() {
    // R3 is between VCC and GND, so its nets are the same in every channel and in none.
    let three = || {
        let mut s = channel();
        res(&mut s, 1, "R3", 3000, 1000);
        s.run("sch.place.power_port", json!({"sheet": 1, "at": ["2800mil", "1000mil"], "net": "VCC"})).unwrap();
        power(&mut s, 1, 3200, 1000);
        let ids = [use_channel(&mut s, "R10", 7000), use_channel(&mut s, "R11", 5000), use_channel(&mut s, "R12", 3000)];
        update(&mut s);
        (s, ids)
    };
    let (mut s, ids) = three();
    // Two symbols left: R3.1 and R3.2 on the sheet, and the board's R3.2 and R3.3 are no new names
    // for them. One left: plain R3 on the sheet, still R3.1 to R3.3 on the board.
    for gone in [&ids[..1], &ids[1..2]] {
        delete(&mut s, gone);
        let before = s.project.sheets.clone();
        let r = s.run("sch.update_from_pcb", json!({})).unwrap();
        assert_eq!(r["changes"], json!([]), "{r}");
        let r = s.run("sch.back_annotate", json!({})).unwrap();
        assert_eq!((&r["renamed"], &r["warnings"]), (&json!(0), &Value::Null), "{r}");
        assert!(before == s.project.sheets, "the drawing changed");
    }
    // The board follows the sheet, not the other way round.
    update(&mut s);
    assert_eq!(on_board(&s), ["R1", "R10", "R11", "R12", "R2", "R3"]);
    // A channel part renamed on the board before its last sibling went is still a rename.
    let (mut s, ids) = three();
    for c in &mut s.project.boards[0].components {
        c.designator = c.designator.replace("R3.", "R7.");
    }
    delete(&mut s, &ids[1..]);
    let r = s.run("sch.update_from_pcb", json!({})).unwrap();
    let c = &r["changes"][0];
    assert_eq!((r["changes"].as_array().unwrap().len(), &c["action"], &c["object"], &c["detail"]), (1, &json!("Change Designator"), &json!("R3"), &json!("R3 to R7")), "{r}");
}

#[test]
fn update_symbols_says_which_part_a_channel_is() {
    let (mut s, _) = two_copies();
    let e = refusal(&mut s, "library.update_symbols", json!({"designators": ["R1.1"]}));
    assert!(e.contains("R1.1 is one channel of R1, which is drawn once for all of them: change R1"), "{e}");
    let e = refusal(&mut s, "library.update_symbols", json!({"designators": ["R99"]}));
    assert!(e.contains("no component R99 in the schematic"), "{e}");
    s.run("library.update_symbols", json!({"designators": ["R1"]})).unwrap();
}

#[test]
fn renaming_the_drawn_part_renames_every_channel() {
    let (mut s, _) = two_copies();
    update(&mut s);
    place(&mut s, "R1.2", 12);
    let was = at(&s, "R1.2");
    s.run("sch.tools.reset_unique_identifiers", json!({})).unwrap();
    s.run("sch.set_param", json!({"designator": "R1", "name": "Designator", "value": "R5"})).unwrap();
    let r = update(&mut s);
    assert_eq!(on_board(&s), ["R10", "R11", "R2.1", "R2.2", "R5.1", "R5.2"], "{r}");
    assert_eq!((&r["removed"], at(&s, "R5.2")), (&json!([]), was), "{r}");
    // Named R7 in every channel on the board: the drawn part follows. In one only: a reason.
    for c in &mut s.project.boards[0].components {
        c.designator = c.designator.replace("R5.", "R7.");
    }
    let r = s.run("sch.back_annotate", json!({})).unwrap();
    assert_eq!(r["renamed"], 1, "{r}");
    assert_eq!(drawn(&s, "R7").designator, "R7");
    s.project.boards[0].components.iter_mut().find(|c| c.designator == "R7.1").unwrap().designator = "R99".into();
    let r = s.run("sch.back_annotate", json!({})).unwrap();
    assert_eq!(r["renamed"], 0, "{r}");
    assert!(r["warnings"][0].as_str().unwrap().contains("rename R7 on the sheet"), "{r}");
}

#[test]
fn lists_and_netlists_have_every_channel() {
    let (mut s, _) = two_copies();
    let nl = s.run("sch.design.generate_netlist", json!({"format": "protel", "sheet": 1})).unwrap();
    assert_eq!(nl["components"], 4, "{nl}");
    assert!(nl["text"].as_str().unwrap().contains("[\nR1.2\n"), "{nl}");
    let nav = s.run("project.navigator", json!({"sheet": 1})).unwrap();
    let parts: Vec<(&str, u64)> = nav["components"].as_array().unwrap().iter().map(|c| (c["designator"].as_str().unwrap(), c["sheet"].as_u64().unwrap())).collect();
    assert_eq!(parts, [("R1.1", 1), ("R1.2", 1), ("R2.1", 1), ("R2.2", 1)]);
    assert_eq!(nav["documents"].as_array().unwrap().iter().map(|d| d["sheet"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 1, 1]);
    // GND passes both channels' power ports, which are one drawn object.
    let gnd = nav["nets"].as_array().unwrap().iter().find(|n| n["name"] == "GND").unwrap();
    let items = gnd["items"].as_array().unwrap();
    assert!(!items.is_empty(), "{gnd}");
    let power_ports = items.iter().filter(|i| {
        let sheet = i["sheet"].as_u64().unwrap() as usize;
        let id = coppercraft_model::Id(i["id"].as_u64().unwrap());
        s.project.sheets[sheet].items.iter().any(|it| it.id == id && matches!(&it.kind, coppercraft_model::sch::Kind::PowerPort(p) if p.net == "GND"))
    }).count();
    assert_eq!(power_ports, 3, "{gnd}");
    assert!(items.iter().all(|i| i["sheet"].as_u64().unwrap() < 2 && items.iter().filter(|j| *j == i).count() == 1), "{gnd}");
    let r = s.run("reports.component_cross_reference", json!({})).unwrap();
    assert_eq!(r["rows"].as_array().unwrap().len(), 6, "{r}");
    // Drawing faults are said once, electrical ones for each channel.
    res(&mut s, 1, "R3", 2000, 1000);
    s.run("sch.erc.set_level", json!({"kind": "unconnected_pin", "level": "Error"})).unwrap();
    let erc = s.run("sch.erc", json!({})).unwrap();
    let pins: Vec<&str> = erc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "unconnected_pin").map(|v| v["items"][0]["pin"].as_str().unwrap()).collect();
    assert_eq!(pins, ["R3.1.1", "R3.1.2", "R3.2.1", "R3.2.2"], "{erc:#}");
    assert!(erc["violations"].as_array().unwrap().iter().all(|v| v["items"].as_array().unwrap().iter().all(|i| i["sheet"].as_u64().unwrap() < 2)));
}

#[test]
fn a_repeat_entry_is_its_port_when_sheets_are_synchronized() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["4000mil", "5000mil"], "name": "Repeat(Channel, 1, 2)", "file": "", "entries": [{"name": "Repeat(SIG)", "side": "left", "offset": "200mil", "io": "input"}]})).unwrap()["id"].clone();
    s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(s.project.sheets[1].name, "Channel");
    let r = s.run("sch.design.synchronize_sheet_entries_and_ports", json!({})).unwrap();
    assert_eq!((&r["entries_added"], &r["ports_added"], &r["unmatched"]), (&json!([]), &json!([]), &json!([])), "{r}");
    let r = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!((&r["rows"][0]["status"], &r["rows"][0]["port"]), (&json!("matched"), &json!("SIG")), "{r}");
    res(&mut s, 1, "R1", 2000, 2000);
    update(&mut s);
    assert_eq!(on_board(&s), ["R1.1", "R1.2"]);
}

#[test]
fn links_and_rooms_go_by_channel() {
    let (mut s, _) = two_copies();
    update(&mut s);
    let r = s.run("pcb.component_links", json!({})).unwrap();
    assert_eq!((&r["linked"], &r["board_only"], &r["schematic_only"]), (&json!(6), &json!(0), &json!(0)), "{r}");
    let id = |s: &Session, d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().id;
    // Linking the other channel's part changes which one it is, and nothing on the sheet.
    let (one, sheets) = (id(&s, "R1.1"), s.project.sheets.clone());
    s.run("pcb.component_link.set", json!({"component": "R1.1", "schematic": "R1.2"})).unwrap();
    assert!(sheets == s.project.sheets);
    update(&mut s);
    assert_eq!((id(&s, "R1.2"), on_board(&s).len()), (one, 6));
    let e = refusal(&mut s, "pcb.component_link.set", json!({"component": "R1.1", "schematic": "R1"}));
    assert!(e.contains("R1.1, R1.2"), "{e}");
    s.run("pcb.outline.rect", json!({"board": 0, "a": ["0mm", "0mm"], "b": ["50mm", "50mm"]})).unwrap();
    s.run("pcb.arrange.by_sheet", json!({"board": 0})).unwrap();
    let mut rooms: Vec<String> = coppercraft_model::rooms::rooms(&s.project.boards[0]).into_iter().map(|r| r.0).collect();
    rooms.sort();
    assert_eq!(rooms, ["Channel.1", "Channel.2", "Main"]);
}

/// The file for the assembler has each channel's own part, by its name on the board and at its own
/// place, and leaves out only the channel's part that is not fitted.
#[test]
fn the_pick_and_place_file_has_every_channels_part_at_its_own_place() {
    let (mut s, _) = two_copies();
    update(&mut s);
    let places = [("R1.1", 10, 5, 0, false), ("R1.2", 20, 6, 90, false), ("R10", 5, 30, 0, false), ("R11", 8, 30, 0, false), ("R2.1", 30, 7, 180, false), ("R2.2", 40, 8, 0, true)];
    for (d, x, y, rotation, bottom) in places {
        s.run("pcb.component.place", json!({"board": 0, "designator": d, "at": [format!("{x}mm"), format!("{y}mm")], "rotation": rotation, "bottom": bottom})).unwrap();
    }
    let dir = std::env::temp_dir().join(format!("cc-channel-pnp-{}", std::process::id()));
    let file = |s: &mut Session| {
        _ = std::fs::remove_dir_all(&dir);
        let r = s.run("export.pick_and_place", json!({"board": 0, "dir": dir})).unwrap();
        let text = std::fs::read_to_string(r["files"][0].as_str().unwrap()).unwrap();
        _ = std::fs::remove_dir_all(&dir);
        let mut rows: Vec<Vec<String>> = text.lines().map(|l| l.split(',').map(|c| c.trim_matches('"').to_string()).collect()).collect();
        let head = rows.iter().position(|r| r[0] == "Designator").unwrap_or_else(|| panic!("{text}"));
        let at = ["Designator", "Layer", "Center-X(mm)", "Center-Y(mm)", "Rotation"].map(|n| rows[head].iter().position(|c| c == n).unwrap_or_else(|| panic!("no {n}: {text}")));
        let mut parts: Vec<_> = rows.split_off(head + 1).iter().map(|r| {
            let mm = |i: usize| r[at[i]].trim_end_matches("mm").parse::<f64>().unwrap().round() as i64;
            (r[at[0]].clone(), mm(2), mm(3), mm(4), r[at[1]].starts_with("Bottom"))
        }).collect();
        parts.sort();
        parts
    };
    let want = |but: &str| places.iter().filter(|p| p.0 != but).map(|p| (p.0.to_string(), p.1, p.2, p.3, p.4)).collect::<Vec<_>>();
    assert_eq!(file(&mut s), want(""));
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.fit", json!({"designators": ["R1.2"], "fitted": false})).unwrap();
    assert_eq!(file(&mut s), want("R1.2"));
}

/// Three uses of Channel on two boards, and an active variant.
fn three_on_two_boards() -> (Session, [u64; 3]) {
    let mut s = channel();
    let ids = [use_channel(&mut s, "R10", 7000), use_channel(&mut s, "R11", 5000), use_channel(&mut s, "R12", 3000)];
    for (b, name) in ["A", "B"].iter().enumerate() {
        s.run("pcb.board.add", json!({"name": name})).unwrap();
        s.run("pcb.update_from_schematic", json!({"board": b})).unwrap();
    }
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    (s, ids)
}
fn update_board(s: &mut Session, board: usize) -> Value {
    s.run("pcb.update_from_schematic", json!({"board": board})).unwrap()
}
fn delete_symbol(s: &mut Session, id: u64) {
    s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 0, "id": id}]})).unwrap();
}
/// The active variant: its parts not fitted, and its overrides as "R1.2=4k7".
fn variant(s: &Session) -> (Vec<String>, Vec<String>) {
    let v = coppercraft_connect::variants::view(&s.project, None, None).expect("an active variant");
    (v.not_fitted, v.overrides.iter().map(|(d, q)| format!("{d}={}", q.value)).collect())
}

#[test]
fn a_deleted_channels_variant_entries_apply_to_no_other_channel() {
    let (mut s, ids) = three_on_two_boards();
    s.run("project.variant.fit", json!({"designators": ["R1.1"], "fitted": false})).unwrap();
    s.run("project.variant.set_param", json!({"designator": "R2.1", "name": "Value", "value": "4k7"})).unwrap();
    delete_symbol(&mut s, ids[0]);
    // The old R1.2 and R2.2 are called R1.1 and R2.1 now: still fitted, still 10k.
    for b in [0, 1] {
        update_board(&mut s, b);
        assert_eq!(variant(&s), (vec![], vec![]), "board {b}");
    }
}

#[test]
fn a_renumbered_channel_keeps_its_variant_entries_on_two_boards() {
    let (mut s, ids) = three_on_two_boards();
    s.run("project.variant.fit", json!({"designators": ["R1.1", "R1.3"], "fitted": false})).unwrap();
    s.run("project.variant.set_param", json!({"designator": "R2.3", "name": "Value", "value": "4k7"})).unwrap();
    delete_symbol(&mut s, ids[0]);
    update_board(&mut s, 0);
    let want = (vec!["R1.2".to_string()], vec!["R2.2=4k7".to_string()]);
    assert_eq!(variant(&s), want);
    // Between the two updates board B calls another part R2.1: the name is refused, the key taken.
    let e = refusal(&mut s, "project.variant.fit", json!({"designators": ["R2.1"], "fitted": false}));
    assert!(e.contains("more than one part") && e.contains("on board B"), "{e}");
    let key = coppercraft_connect::channels::part_keys(&coppercraft_connect::channels::parts(&s.project))["R2.1"].clone();
    s.run("project.variant.fit", json!({"designators": [{"part": key}], "fitted": false})).unwrap();
    let r = update_board(&mut s, 1);
    assert_eq!(variant(&s), (vec!["R1.2".to_string(), "R2.1".to_string()], want.1), "{r}");
    // Board B is updated first this time, and only one channel is left.
    delete_symbol(&mut s, ids[1]);
    for b in [1, 0] {
        update_board(&mut s, b);
        assert_eq!(variant(&s), (vec!["R1".to_string()], vec!["R2=4k7".to_string()]), "board {b}");
    }
}

#[test]
fn boards_updated_at_different_times_need_no_check_of_the_variants() {
    let (mut s, ids) = three_on_two_boards();
    s.run("project.variant.fit", json!({"designators": ["R1.3"], "fitted": false})).unwrap();
    use_channel(&mut s, "R13", 1000);
    delete_symbol(&mut s, ids[0]);
    let r = update_board(&mut s, 0);
    assert!(!r["warnings"].to_string().contains("variant"), "{r}");
    delete_symbol(&mut s, ids[1]);
    // B still has the names from before both changes, and A those from between them.
    let r = update_board(&mut s, 1);
    assert!(!r["warnings"].to_string().contains("check the variants"), "{r}");
    // The third channel, left off, is the first now.
    assert_eq!(variant(&s), (vec!["R1.1".to_string()], vec![]), "{r}");
}

#[test]
fn re_annotate_leaves_channel_parts_alone() {
    let (mut s, _) = two_copies();
    update(&mut s);
    let r = s.run("pcb.tools.reannotate.re_annotate", json!({})).unwrap();
    // R1 and R2 are the channel parts' names on the sheet, so counting goes on after them.
    assert_eq!(on_board(&s), ["R1.1", "R1.2", "R2.1", "R2.2", "R3", "R4"], "{r}");
    assert_eq!(r["renamed"].as_array().unwrap().len(), 2, "{r}");
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"]), (&json!([]), &json!([])), "{r}");
}

#[test]
fn a_board_part_cannot_take_a_channel_parts_name() {
    let (mut s, _) = two_copies();
    update(&mut s);
    let sheets = s.project.sheets.clone();
    let e = refusal(&mut s, "pcb.component.set", json!({"designator": "R10", "new_designator": "R1"}));
    assert!(e.contains("R1.1, R1.2") && e.contains("pick another designator for R10"), "{e}");
    assert!(sheets == s.project.sheets);
    // Nor the name of a part that is on the sheet and not yet on the board.
    res(&mut s, 0, "R20", 9000, 9000);
    let e = refusal(&mut s, "pcb.component.set", json!({"designator": "R10", "new_designator": "R20"}));
    assert!(e.contains("R20 is already on the schematic"), "{e}");
}

/// R1's channels and whether the cross reference says they are fitted.
fn fitted_rows(s: &mut Session) -> Vec<(String, String)> {
    let r = s.run("reports.component_cross_reference", json!({})).unwrap();
    r["rows"].as_array().unwrap().iter().map(|r| (r[0].as_str().unwrap().to_string(), r[6].as_str().unwrap().to_string())).filter(|r| r.0.starts_with("R1.")).collect()
}

#[test]
fn a_not_fitted_part_stays_so_in_new_channels_before_the_board_is_updated() {
    let mut s = channel();
    use_channel(&mut s, "R10", 5000);
    update(&mut s);
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.fit", json!({"designators": ["R1"], "fitted": false})).unwrap();
    s.run("project.variant.set_param", json!({"designator": "R2", "name": "Value", "value": "4k7"})).unwrap();
    use_channel(&mut s, "R11", 3000);
    let is = |a: &str, b: &str| vec![("R1.1".to_string(), a.to_string()), ("R1.2".to_string(), b.to_string())];
    assert_eq!(fitted_rows(&mut s), is("no", "no"));
    let on_board = coppercraft_connect::variants::view(&s.project, None, Some(&s.project.boards[0])).unwrap();
    assert_eq!(on_board.not_fitted, ["R1"], "R1 is still what the board has");
    assert_eq!(on_board.overrides.iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), ["R2"]);
    assert_eq!(variant(&s), (vec!["R1.1".to_string(), "R1.2".to_string()], vec!["R2.1=4k7".to_string(), "R2.2=4k7".to_string()]));
    // Fitting one of them leaves the other out, now and after the update.
    s.run("project.variant.fit", json!({"designators": ["R1.2"], "fitted": true})).unwrap();
    assert_eq!(fitted_rows(&mut s), is("no", "yes"));
    update(&mut s);
    assert_eq!(fitted_rows(&mut s), is("no", "yes"));
    assert_eq!(variant(&s).0, ["R1.1"]);
}

/// A track, a via and a pour on `net`, near x mm. Returns their ids.
fn copper(s: &mut Session, net: &str, x: i64) -> Vec<u64> {
    let mm = |v: i64| format!("{v}mm");
    let track = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(x), "50mm"], [mm(x + 2), "50mm"]], "width": "0.25mm", "net": net})).unwrap()["ids"][0].as_u64().unwrap();
    let via = s.run("pcb.place.via", json!({"board": 0, "at": [mm(x), "55mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": net})).unwrap()["id"].as_u64().unwrap();
    let pour = s.run("pcb.pour.add", json!({"board": 0, "net": net, "layer": "top", "points": [[mm(x), "60mm"], [mm(x + 3), "60mm"], [mm(x + 3), "63mm"], [mm(x), "63mm"]], "settings": {"remove_islands": false}})).unwrap()["id"].as_u64().unwrap();
    vec![track, via, pour]
}

/// The nets those items are on, each once (a pour names its net twice).
fn copper_nets(s: &Session, ids: &[u64]) -> Vec<String> {
    let b = &s.project.boards[0];
    let mut nets: Vec<String> = b.items.iter().chain(&b.shelved).filter(|i| ids.contains(&i.id.0)).flat_map(|i| {
        let own = match &i.kind { pcb::Kind::Pour(p) => p.net, _ => i.net };
        [i.net, own]
    }).map(|n| n.and_then(|n| b.net_name(n)).unwrap_or("none").to_string()).collect();
    nets.sort();
    nets.dedup();
    nets
}

/// R1 to R4 in a row on one sheet: R1.2 to R2.1 on net A, R3.2 to R4.1 on net B. Returns the
/// wires and labels of A, then B.
fn two_nets() -> (Session, [Vec<u64>; 2]) {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let mut row = |a: &str, b: &str, y: i64, net: &str| {
        res(&mut s, 0, a, 2000, y);
        res(&mut s, 0, b, 3000, y);
        let seen: Vec<u64> = s.project.sheets[0].items.iter().map(|i| i.id.0).collect();
        wire(&mut s, 0, &[(2200, y), (2800, y)]);
        label(&mut s, 2500, y, net);
        s.project.sheets[0].items.iter().map(|i| i.id.0).filter(|i| !seen.contains(i)).collect()
    };
    let ids = [row("R1", "R2", 2000, "A"), row("R3", "R4", 3000, "B")];
    (s, ids)
}
fn label(s: &mut Session, x: i64, y: i64, net: &str) {
    s.run("sch.place.net_label", json!({"sheet": 0, "at": [mil(x), mil(y)], "text": net})).unwrap();
}
fn delete(s: &mut Session, ids: &[u64]) {
    let items: Vec<Value> = ids.iter().map(|id| json!({"in": "sheet", "sheet": 0, "id": id})).collect();
    s.run("edit.delete", json!({"items": items})).unwrap();
}
fn warnings(r: &Value) -> Vec<String> {
    r["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

#[test]
fn copper_follows_a_net_the_update_renames() {
    let mut s = channel();
    use_channel(&mut s, "R10", 5000);
    update(&mut s);
    let ids = copper(&mut s, "MID", 10);
    use_channel(&mut s, "R11", 3000);
    let r = update(&mut s);
    assert_eq!(pad_net(&s, "R1.1", "2"), "MID.1");
    assert_eq!(copper_nets(&s, &ids), ["MID.1"], "{r}");
    assert!(r["copper_moved"].as_array().unwrap().contains(&json!({"from": "MID", "to": "MID.1", "items": 3})), "{r}");
    assert_eq!(warnings(&r), [""; 0]);
    s.undo();
    assert_eq!(copper_nets(&s, &ids), ["MID"]);
}

#[test]
fn copper_of_two_nets_that_swap_names_swaps_too() {
    let (mut s, [a, b]) = two_nets();
    update(&mut s);
    let (on_a, on_b) = (copper(&mut s, "A", 10), copper(&mut s, "B", 20));
    s.run("pcb.tools.polygon_pours.shelve_selected", json!({"ids": [on_b[2]]})).unwrap();
    delete(&mut s, &[a[1], b[1]]);
    label(&mut s, 2500, 2000, "B");
    label(&mut s, 2500, 3000, "A");
    let r = update(&mut s);
    assert_eq!((pad_net(&s, "R1", "2"), pad_net(&s, "R3", "2")), ("B".into(), "A".into()));
    assert_eq!((copper_nets(&s, &on_a), copper_nets(&s, &on_b)), (vec!["B".to_string()], vec!["A".to_string()]), "{r}");
}

#[test]
fn copper_of_a_net_that_splits_stays_and_is_named() {
    let (mut s, [a, _]) = two_nets();
    update(&mut s);
    let ids = copper(&mut s, "A", 10);
    delete(&mut s, &a);
    wire(&mut s, 0, &[(2200, 2000), (2400, 2000)]);
    label(&mut s, 2300, 2000, "LEFT");
    wire(&mut s, 0, &[(2600, 2000), (2800, 2000)]);
    label(&mut s, 2700, 2000, "RIGHT");
    let r = update(&mut s);
    assert_eq!(copper_nets(&s, &ids), ["A"], "{r}");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["net A ", "LEFT", "RIGHT", "pcb.set_net"].iter().all(|t| w[0].contains(t)), "{w:?}");
    // Said once: the pads have moved, and the next update has nothing to say.
    assert_eq!(warnings(&update(&mut s)), [""; 0]);
}

#[test]
fn copper_of_a_net_whose_pads_left_it_is_named() {
    // Every pad leaves the net, so the schematic no longer has it.
    let (mut s, [a, _]) = two_nets();
    update(&mut s);
    let ids = copper(&mut s, "A", 10);
    delete(&mut s, &a);
    let r = update(&mut s);
    assert_eq!(copper_nets(&s, &ids), ["A"], "{r}");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["net A are now on no net", "tracks, vias and pours were left on A", "pcb.set_net"].iter().all(|t| w[0].contains(t)) && !w[0].contains("several nets"), "{w:?}");
    assert_eq!(warnings(&update(&mut s)), [""; 0]);

    // One pad stays on the net and another goes to no net.
    let (mut s, [a, _]) = two_nets();
    update(&mut s);
    let ids = copper(&mut s, "A", 10);
    delete(&mut s, &a);
    wire(&mut s, 0, &[(2200, 2000), (2400, 2000)]);
    label(&mut s, 2300, 2000, "A");
    let r = update(&mut s);
    assert_eq!((pad_net(&s, "R1", "2"), copper_nets(&s, &ids)), ("A".into(), vec!["A".to_string()]), "{r}");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["net A ", "no net", "tracks, vias and pours were left on A", "pcb.set_net"].iter().all(|t| w[0].contains(t)), "{w:?}");
}

#[test]
fn copper_of_a_deleted_channel_is_named_when_another_takes_its_net() {
    let (mut s, ids) = two_copies();
    update(&mut s);
    let (first, second) = (copper(&mut s, "MID.1", 10), copper(&mut s, "MID.2", 20));
    use_channel(&mut s, "R12", 1000);
    delete(&mut s, &ids[..1]);
    let r = update(&mut s);
    assert_eq!((copper_nets(&s, &first), copper_nets(&s, &second)), (vec!["MID.1".to_string()], vec!["MID.1".to_string()]), "{r}");
    let w = warnings(&r);
    assert!(w.len() == 1 && w[0].contains("MID.1") && w[0].contains("removed"), "{w:?}");
}

/// The board of [`two_copies`] as Altium's importer gives it: parts called R1A and R1B, linked by
/// the path of unique ids to the part on the sheet.
fn altium_names() -> Session {
    let (mut s, _) = two_copies();
    update(&mut s);
    for item in s.project.sheets[1].items.iter_mut() {
        if let coppercraft_model::sch::Kind::Component(c) = &mut item.kind { c.unique_id = format!("PART{}", c.designator) }
    }
    for c in s.project.boards[0].components.iter_mut() {
        c.unique_id = match c.designator.split_once('.') {
            Some((d, n)) => format!("\\SYMBOL{n}\\PART{d}"),
            None => String::new(),
        };
        c.designator = c.designator.replace(".1", "A").replace(".2", "B");
        // The importer cannot tell which channel's part it is.
        c.part.clear();
    }
    s
}

#[test]
fn an_update_that_would_replace_altium_channel_parts_is_refused() {
    let mut s = altium_names();
    let before = s.project.boards[0].clone();
    let e = refusal(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(["R1A", "R1B", "R2A", "R2B", "R1.1", "pcb.component_link.set"].iter().all(|t| e.contains(t)), "{e}");
    assert!(before == s.project.boards[0], "a refused update changed the board");
    // Names alone are enough when the board has no link.
    for c in s.project.boards[0].components.iter_mut() { c.unique_id.clear() }
    assert!(refusal(&mut s, "pcb.update_from_schematic", json!({})).contains("R1A"));

    // The way out it gives: link each part to its channel. One left over is still refused.
    let mut s = altium_names();
    place(&mut s, "R1A", 11);
    let was = at(&s, "R1A");
    for (c, d) in [("R1A", "R1.1"), ("R1B", "R1.2"), ("R2A", "R2.1")] {
        s.run("pcb.component_link.set", json!({"component": c, "schematic": d})).unwrap();
    }
    let e = refusal(&mut s, "pcb.update_from_schematic", json!({}));
    assert!(e.contains("R2B") && !e.contains("R1A"), "{e}");
    s.run("pcb.component_link.set", json!({"component": "R2B", "schematic": "R2.2"})).unwrap();
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"]), (&json!([]), &json!([])), "{r}");
    assert_eq!((on_board(&s), at(&s, "R1.1")), (["R1.1", "R1.2", "R10", "R11", "R2.1", "R2.2"].map(String::from).to_vec(), was));
}

/// With the Altium project's own format for channel names, Update PCB knows R1A and R1B: it
/// renames, adds and removes nothing, and later changes keep to the format.
#[test]
fn an_altium_format_keeps_the_names_of_channel_parts() {
    let mut s = altium_names();
    s.project.params.push(coppercraft_model::Param { name: "ChannelDesignatorFormatString".into(), value: "$Component$ChannelAlpha".into() });
    let names = ["R10", "R11", "R1A", "R1B", "R2A", "R2B"].map(String::from).to_vec();
    let r = update(&mut s);
    assert_eq!([&r["added"], &r["removed"], &r["renamed"]], [&json!([]), &json!([]), &Value::Null], "{r}");
    assert_eq!(on_board(&s), names);
    assert_eq!(pad_net(&s, "R1B", "2"), "MID.2");
    // A pin of the drawn part says which parts to name.
    let e = refusal(&mut s, "pcb.swap_pins", json!({"pins": ["R1.1", "R1.2"]}));
    assert!(e.contains("R1A") && e.contains("R1B"), "{e}");
    // A name of another channel is the board's to bring in line, not a new name for the sheet.
    s.project.boards[0].components.iter_mut().find(|c| c.designator == "R1B").unwrap().designator = "R1C".into();
    s.run("sch.update_from_pcb", json!({})).unwrap();
    assert!(s.project.sch_components().any(|(_, c)| c.designator == "R1"));
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"], on_board(&s)), (&json!([]), &json!([]), names), "{r}");
    use_channel(&mut s, "R12", 1000);
    let r = update(&mut s);
    assert_eq!((&r["added"], &r["removed"]), (&json!(["R12", "R1C", "R2C"]), &json!([])), "{r}");
}

#[test]
fn a_replaced_part_with_another_footprint_is_named() {
    let (mut s, _) = two_nets();
    update(&mut s);
    let r1 = s.project.sheets[0].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R1")).unwrap().id.0;
    delete(&mut s, &[r1]);
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0805", "at": [mil(2000), mil(2000)], "designator": "R1", "value": "10k"})).unwrap();
    let fp = |s: &Session, part: &str| s.library.get(part).unwrap().footprint.name.clone();
    let (old, new) = (fp(&s, "RES-0603"), fp(&s, "RES-0805"));
    let r = update(&mut s);
    let w = warnings(&r);
    assert!(w.len() == 1 && ["R1 ", old.as_str(), new.as_str(), "pcb.component.set"].iter().all(|t| w[0].contains(t)), "{w:?}");
    s.run("pcb.component.set", json!({"designator": "R1", "footprint": "RES-0805"})).unwrap();
    assert_eq!(warnings(&update(&mut s)), [""; 0]);
    // A footprint changed on the board and taken back to the sheet is not a difference.
    s.run("pcb.component.set", json!({"designator": "R2", "footprint": "RES-0805"})).unwrap();
    assert_eq!(warnings(&update(&mut s)).len(), 1);
    s.run("sch.update_from_pcb", json!({})).unwrap();
    assert_eq!(warnings(&update(&mut s)), [""; 0]);
}

#[test]
fn a_placed_part_whose_library_part_loses_its_footprint_stays() {
    let mut s = channel();
    use_channel(&mut s, "R10", 5000);
    update(&mut s);
    place(&mut s, "R1", 11);
    let was = at(&s, "R1");
    let part = s.library.parts.iter_mut().find(|p| p.id == "RES-0603").unwrap();
    part.footprint = Default::default();
    assert!(part.symbol_only());
    // It stays, and still takes its channel's name and nets; parts not on the board stay off it.
    use_channel(&mut s, "R11", 3000);
    let r = update(&mut s);
    assert_eq!((&r["removed"], &r["added"]), (&json!([]), &json!([])), "{r}");
    assert_eq!((on_board(&s), at(&s, "R1.1")), (["R1.1", "R10", "R2.1"].map(String::from).to_vec(), was));
    assert_eq!(pad_net(&s, "R1.1", "2"), "MID.1");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["R1.1", "R2.1", "R10", "no footprint"].iter().all(|t| w[0].contains(t)) && !w[0].contains("R1.2"), "{w:?}");
    // Taken off the sheet, it goes from the board as any part does.
    let r2 = s.project.sheets[1].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::Component(c) if c.designator == "R2")).unwrap().id.0;
    s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 1, "id": r2}]})).unwrap();
    assert_eq!(update(&mut s)["removed"], json!(["R2.1"]));
}

/// A Width rule on one net that every track of [`copper`] breaks, and how often the DRC says so.
fn width_rule(s: &mut Session, name: &str, scope: &str) {
    s.run("rules.set", json!({"name": name, "kind": "Width", "scope1": scope, "values": {"MINLIMIT": "3mm", "PREFEREDWIDTH": "3mm", "MAXLIMIT": "4mm"}})).unwrap();
}
fn broken(s: &mut Session, rule: &str) -> usize {
    s.run("pcb.drc", json!({"board": 0})).unwrap().to_string().matches(&format!("({rule})")).count()
}
fn scope(s: &Session, rule: &str) -> String {
    s.project.boards[0].rules.iter().find(|r| r.name() == rule).unwrap().scope1().to_string()
}
fn class(s: &Session, name: &str) -> Vec<String> {
    s.project.boards[0].classes.iter().find(|c| c.name == name).unwrap().nets.clone()
}
/// Another name for the wire at y whose label is `old`. Returns the new label.
fn relabel(s: &mut Session, old: u64, y: i64, net: &str) -> u64 {
    delete(s, &[old]);
    label(s, 2500, y, net);
    s.project.sheets[0].items.iter().map(|i| i.id.0).max().unwrap()
}

#[test]
fn classes_pairs_and_rules_follow_a_renamed_net() {
    let (mut s, [a, _]) = two_nets();
    let label = relabel(&mut s, a[1], 2000, "3V3");
    update(&mut s);
    copper(&mut s, "3V3", 10);
    s.run("pcb.class.set", json!({"name": "Power", "nets": ["3V3", "B"]})).unwrap();
    s.run("pcb.diff_pair.set", json!({"name": "PAIR", "positive": "3V3", "negative": "B"})).unwrap();
    // A pair's widths are its pair rule's to check; without one, the Width rule has them.
    s.run("rules.set", json!({"name": "DiffPairsRouting", "enabled": false})).unwrap();
    width_rule(&mut s, "Supply", "InNet('3V3')");
    width_rule(&mut s, "Loose", "not (innet( \"3v3\" ) or InNet('B')) and InNetClass('3V3')");
    let was = broken(&mut s, "Supply");
    assert!(was > 0);
    relabel(&mut s, label, 2000, "+3V3");
    let r = update(&mut s);
    assert_eq!(pad_net(&s, "R1", "2"), "+3V3");
    assert_eq!((scope(&s, "Supply").as_str(), broken(&mut s, "Supply")), ("InNet('+3V3')", was), "{r}");
    assert_eq!(scope(&s, "Loose"), "not (innet( \"+3V3\" ) or InNet('B')) and InNetClass('3V3')");
    assert_eq!(class(&s, "Power"), ["+3V3", "B"]);
    let p = &s.project.boards[0].pairs[0];
    assert_eq!((p.positive.as_str(), p.negative.as_str()), ("+3V3", "B"));
    assert_eq!(r["constraints_renamed"], json!([{"from": "3V3", "to": "+3V3", "in": ["class Power", "differential pair PAIR", "rule Supply", "rule Loose"]}]), "{r}");
    assert_eq!(warnings(&r), [""; 0]);
    let again = update(&mut s);
    assert!(again.get("constraints_renamed").is_none(), "{again}");
}

#[test]
fn classes_and_rules_of_nets_that_swap_names_swap_too() {
    // With no copper: what names the net follows its pads all the same.
    let (mut s, [a, b]) = two_nets();
    update(&mut s);
    s.run("pcb.class.set", json!({"name": "First", "nets": ["A"]})).unwrap();
    s.run("pcb.class.set", json!({"name": "Second", "nets": ["B"]})).unwrap();
    width_rule(&mut s, "One", "InNet('A')");
    width_rule(&mut s, "Both", "InNet('A') or InNet('B') and IsVia");
    relabel(&mut s, a[1], 2000, "B");
    relabel(&mut s, b[1], 3000, "A");
    let r = update(&mut s);
    assert_eq!((class(&s, "First"), class(&s, "Second")), (vec!["B".to_string()], vec!["A".to_string()]), "{r}");
    assert_eq!((scope(&s, "One").as_str(), scope(&s, "Both").as_str()), ("InNet('B')", "InNet('B') or InNet('A') and IsVia"));
    assert_eq!(warnings(&r), [""; 0]);
}

#[test]
fn classes_and_rules_of_a_net_that_splits_or_joins_another_are_named() {
    for with_copper in [true, false] {
        let (mut s, [a, _]) = two_nets();
        update(&mut s);
        if with_copper { copper(&mut s, "A", 10); }
        s.run("pcb.class.set", json!({"name": "Power", "nets": ["A"]})).unwrap();
        width_rule(&mut s, "Supply", "InNet('A')");
        delete(&mut s, &a);
        for (x, net) in [(2200, "LEFT"), (2600, "RIGHT")] {
            wire(&mut s, 0, &[(x, 2000), (x + 200, 2000)]);
            label(&mut s, x + 100, 2000, net);
        }
        let r = update(&mut s);
        assert_eq!((class(&s, "Power"), scope(&s, "Supply").as_str()), (vec!["A".to_string()], "InNet('A')"), "{r}");
        let w = warnings(&r);
        assert!(w.len() == 1 && ["LEFT", "RIGHT", "class Power", "rule Supply"].iter().all(|t| w[0].contains(t)), "{w:?}");
        assert_eq!(w[0].contains("tracks"), with_copper, "{w:?}");
    }
    // A joins B, which keeps its own pads: a rule for A is not made to cover B.
    let (mut s, [a, _]) = two_nets();
    update(&mut s);
    width_rule(&mut s, "Supply", "InNet('A')");
    relabel(&mut s, a[1], 2000, "B");
    let r = update(&mut s);
    assert_eq!(scope(&s, "Supply"), "InNet('A')");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["net A ", "B", "rule Supply"].iter().all(|t| w[0].contains(t)), "{w:?}");
}

#[test]
fn a_class_the_schematic_gives_is_not_renamed_twice() {
    let (mut s, [a, b]) = two_nets();
    // Net A is in class Power by a directive on its wire, and in Mine on the board.
    s.run("sch.place.directives.parameter_set", json!({"sheet": 0, "at": [mil(2400), mil(2000)], "params": {"ClassName": "Power"}})).unwrap();
    update(&mut s);
    assert_eq!(class(&s, "Power"), ["A"]);
    s.run("pcb.class.set", json!({"name": "Mine", "nets": ["A"]})).unwrap();
    relabel(&mut s, a[1], 2000, "B");
    relabel(&mut s, b[1], 3000, "A");
    let r = update(&mut s);
    assert_eq!((class(&s, "Power"), class(&s, "Mine")), (vec!["B".to_string()], vec!["B".to_string()]), "{r}");
    assert_eq!(r["constraints_renamed"], json!([{"from": "A", "to": "B", "in": ["class Mine"]}]), "{r}");
}

#[test]
fn constraints_that_miss_a_new_channel_are_named() {
    // The channel's net by its label, then by the name it gets without one.
    for (labelled, constrained) in [(true, true), (false, true), (true, false)] {
        let mut s = channel();
        if !labelled {
            let id = s.project.sheets[1].items.iter().find(|i| matches!(i.kind, coppercraft_model::sch::Kind::NetLabel(_))).unwrap().id.0;
            s.run("edit.delete", json!({"items": [{"in": "sheet", "sheet": 1, "id": id}]})).unwrap();
        }
        // A class from the schematic reaches every channel by itself.
        s.run("sch.place.directives.parameter_set", json!({"sheet": 1, "at": [mil(2400), mil(2000)], "params": {"ClassName": "Drawn"}})).unwrap();
        use_channel(&mut s, "R10", 5000);
        update(&mut s);
        let mid = pad_net(&s, "R1", "2");
        if constrained {
            s.run("pcb.class.set", json!({"name": "Power", "nets": [mid]})).unwrap();
            width_rule(&mut s, "Supply", &format!("InNet('{mid}')"));
        }
        use_channel(&mut s, "R11", 3000);
        let r = update(&mut s);
        let (first, second) = (pad_net(&s, "R1.1", "2"), pad_net(&s, "R1.2", "2"));
        assert!(first != mid && first != second);
        assert_eq!(class(&s, "Drawn"), [first.clone(), second.clone()], "{r}");
        let w = warnings(&r);
        if constrained {
            assert_eq!((class(&s, "Power"), scope(&s, "Supply")), (vec![first.clone()], format!("InNet('{first}')")), "{r}");
            let says = ["class Power", "rule Supply", &format!("{first} but not {second} of"), "pcb.class.set", "rules.set"].iter().all(|t| w[0].contains(t));
            assert!(w.len() == 1 && says && !w[0].contains("Drawn") && !w[0].contains("pair"), "{w:?}");
        } else {
            assert_eq!(w, [""; 0]);
        }
        // Said once.
        assert_eq!(warnings(&update(&mut s)), [""; 0]);
    }
}

#[test]
fn constraints_that_leave_a_net_still_in_use_are_named() {
    let (mut s, [a, _]) = two_nets();
    update(&mut s);
    s.run("pcb.class.set", json!({"name": "Power", "nets": ["A"]})).unwrap();
    width_rule(&mut s, "Supply", "InNet('A')");
    // R1 and R2 go to VCCA, and new parts take the name A.
    relabel(&mut s, a[1], 2000, "VCCA");
    res(&mut s, 0, "R5", 2000, 4000);
    res(&mut s, 0, "R6", 3000, 4000);
    wire(&mut s, 0, &[(2200, 4000), (2800, 4000)]);
    label(&mut s, 2500, 4000, "A");
    let r = update(&mut s);
    assert_eq!((class(&s, "Power"), scope(&s, "Supply").as_str()), (vec!["VCCA".to_string()], "InNet('VCCA')"), "{r}");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["class Power", "rule Supply", "VCCA but not A, which Pad R5-2 is on", "add A to the class", "rules.set"].iter().all(|t| w[0].contains(t)), "{w:?}");
    assert_eq!(warnings(&update(&mut s)), [""; 0]);
}

#[test]
fn a_rule_whose_pattern_misses_the_new_name_is_named() {
    let (mut s, [a, _]) = two_nets();
    let old = relabel(&mut s, a[1], 2000, "3V3");
    update(&mut s);
    width_rule(&mut s, "Starts", "Net Like '3V3*'");
    width_rule(&mut s, "Ends", "Net Like '*3V3'");
    relabel(&mut s, old, 2000, "+3V3");
    let r = update(&mut s);
    assert_eq!(scope(&s, "Starts"), "Net Like '3V3*'");
    let w = warnings(&r);
    assert!(w.len() == 1 && ["3V3 became +3V3", "rule Starts", "'3V3*'", "rules.set"].iter().all(|t| w[0].contains(t)), "{w:?}");
}

#[test]
fn constraints_on_every_channel_but_a_new_one_are_named() {
    let (mut s, _) = two_copies();
    update(&mut s);
    s.run("pcb.class.set", json!({"name": "Power", "nets": ["MID.1", "MID.2"]})).unwrap();
    s.run("pcb.class.set", json!({"name": "First", "nets": ["MID.1"]})).unwrap();
    width_rule(&mut s, "Supply", "InNet('MID.1') or InNet('MID.2')");
    use_channel(&mut s, "R12", 1000);
    let r = update(&mut s);
    assert_eq!(pad_net(&s, "R1.3", "2"), "MID.3");
    assert_eq!(class(&s, "Power"), ["MID.1", "MID.2"]);
    // First is on one channel only, so nothing says it is meant for the others.
    let w = warnings(&r);
    assert!(w.len() == 1 && ["class Power, rule Supply cover MID.1, MID.2 but not MID.3", "pcb.class.set", "rules.set"].iter().all(|t| w[0].contains(t)) && !w[0].contains("First"), "{w:?}");
    assert_eq!(warnings(&update(&mut s)), [""; 0]);
}

#[test]
fn a_parameter_override_outlives_a_swap_and_the_update_in_new_channels() {
    let mut s = channel();
    use_channel(&mut s, "R10", 5000);
    s.run("sch.set_param", json!({"designator": "R1", "name": "LCSC", "value": "C98220"})).unwrap();
    update(&mut s);
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.set_param", json!({"designator": "R1", "name": "MPN", "value": "LITE-1"})).unwrap();
    use_channel(&mut s, "R11", 3000);
    // The board still has R1 when the part is swapped.
    s.run("sch.tools.swap_parts", json!({"designators": ["R1"], "part": "RES-0805"})).unwrap();
    update(&mut s);
    assert_eq!(variant(&s).1, ["R1.1=LITE-1", "R1.2=LITE-1"]);
    // Both channels lose the old part's number, and only the variant has its own.
    let mut bom = |variant: &str| {
        let r = s.run("reports.bill_of_materials", json!({"variant": variant, "group": false, "columns": ["Designator", "MPN", "LCSC"]})).unwrap();
        r["rows"].as_array().unwrap().iter().filter(|r| r[0].as_str().unwrap().starts_with("R1.")).cloned().collect::<Vec<_>>()
    };
    assert_eq!(bom("Lite"), [json!(["R1.1", "LITE-1", ""]), json!(["R1.2", "LITE-1", ""])]);
    assert_eq!(bom(""), [json!(["R1.1", "", ""]), json!(["R1.2", "", ""])]);
}

#[test]
fn a_swapped_part_drops_the_old_order_numbers_in_every_channel() {
    let (mut s, _) = two_copies();
    s.run("sch.set_param", json!({"designator": "R1", "name": "LCSC", "value": "C98220"})).unwrap();
    update(&mut s);
    let before = serde_json::to_value(&s.project).unwrap();
    s.run("sch.tools.swap_parts", json!({"designators": ["R1"], "part": "RES-0805"})).unwrap();
    let lcsc = |s: &Session, d: &str| {
        let c = s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap();
        coppercraft_model::param(&c.params, "LCSC").unwrap_or_default().to_string()
    };
    for d in ["R1.1", "R1.2"] {
        assert_ne!(lcsc(&s, d), "C98220", "{d}");
    }
    s.undo();
    assert_eq!(serde_json::to_value(&s.project).unwrap(), before, "one undo step");
}

#[test]
fn an_alternate_part_in_a_repeated_sheet_has_no_order_number_of_the_original() {
    let bom = |s: &mut Session| {
        let r = s.run("reports.bill_of_materials", json!({"group": false, "columns": ["Designator", "Value", "MPN", "LCSC"]})).unwrap();
        r["rows"].as_array().unwrap().iter().filter(|r| r[0].as_str().unwrap().starts_with("R1.")).cloned().collect::<Vec<_>>()
    };
    let own = |d: &str| json!([d, "10k", "RC0603FR-0710KL", "C98220"]);
    let alt = |d: &str| json!([d, "100n", "", ""]);
    let start = |s: &mut Session| {
        for (n, v) in [("MPN", "RC0603FR-0710KL"), ("LCSC", "C98220")] {
            s.run("sch.set_param", json!({"designator": "R1", "name": n, "value": v})).unwrap();
        }
        update(s);
        s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    };
    // One channel only, and back.
    let (mut s, _) = two_copies();
    start(&mut s);
    s.run("project.variant.alternate", json!({"designator": "R1.2", "part": "CAP-0603"})).unwrap();
    assert_eq!(bom(&mut s), [own("R1.1"), alt("R1.2")]);
    // Each channel is checked as the part it has.
    let check = s.run("design.check", json!({})).unwrap();
    let said = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "unverified_parts").unwrap()["details"].to_string();
    assert!(said.contains("\"R1.2 (CAP-0603, the alternate in variant Lite) is unverified") && said.contains("R1.1, ") && said.contains("(RES-0603) is"), "{said}");
    let mpn = check["checks"].as_array().unwrap().iter().find(|c| c["name"] == "mpn").unwrap().to_string();
    assert!(mpn.contains("\"R1.2 (CAP-0603, the alternate in variant Lite)\"") && !mpn.contains("R1.1"), "{mpn}");
    s.run("project.variant.alternate", json!({"designator": "R1.2", "part": ""})).unwrap();
    assert_eq!(bom(&mut s), [own("R1.1"), own("R1.2")]);
    // Chosen while the sheet was used once: both channels have it, before the update and after.
    let mut s = channel();
    use_channel(&mut s, "R10", 5000);
    start(&mut s);
    s.run("project.variant.alternate", json!({"designator": "R1", "part": "CAP-0603"})).unwrap();
    use_channel(&mut s, "R11", 3000);
    update(&mut s);
    assert_eq!(bom(&mut s), [alt("R1.1"), alt("R1.2")]);
}

#[test]
fn each_channel_is_compared_with_the_drawn_part() {
    let (mut s, _) = two_copies();
    update(&mut s);
    let said = |s: &mut Session| {
        let v = s.run("design.check", json!({})).unwrap();
        v["checks"].as_array().unwrap().iter().find(|c| c["name"] == "board_matches_schematic").unwrap()["details"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(said(&mut s), Vec::<String>::new());
    s.run("sch.set_param", json!({"designator": "R1", "name": "MPN", "value": "NEW-R1"})).unwrap();
    let d = said(&mut s);
    assert!(d.len() == 2 && d[0].starts_with("R1.1: MPN is ") && d[1].starts_with("R1.2: MPN is "), "{d:?}");
    update(&mut s);
    assert_eq!(said(&mut s), Vec::<String>::new());
}

/// Two channels on a board, and variant Lite with these overrides.
fn lite(overrides: &[(&str, &str, &str)]) -> Session {
    let (mut s, _) = two_copies();
    update(&mut s);
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    give(&mut s, overrides);
    s
}
fn give(s: &mut Session, overrides: &[(&str, &str, &str)]) {
    for (d, n, v) in overrides {
        s.run("project.variant.set_param", json!({"designator": d, "name": n, "value": v})).unwrap();
    }
}
fn rename(s: &mut Session, from: &str, to: &str) {
    s.run("sch.set_param", json!({"designator": from, "name": "Designator", "value": to})).unwrap();
}
/// The overrides of part `d` in Lite as "Value=4k7", sorted.
fn given(s: &Session, d: &str) -> Vec<String> {
    let mut all: Vec<String> = coppercraft_connect::variants::view(&s.project, Some("Lite"), None).unwrap().overrides.iter().filter(|(x, _)| x == d).map(|(_, q)| format!("{}={}", q.name, q.value)).collect();
    all.sort();
    all
}
/// The value of part `d` in Lite's BOM and pick and place.
fn shown(s: &mut Session, d: &str) -> [String; 2] {
    ["reports.bill_of_materials", "reports.pick_place"].map(|id| {
        // The pick and place has its own columns, with the comment next to the designator.
        let mut ask = json!({"variant": "Lite"});
        if id == "reports.bill_of_materials" {
            (ask["group"], ask["columns"]) = (json!(false), json!(["Designator", "Comment"]));
        }
        let r = s.run(id, ask).unwrap();
        let row = r["rows"].as_array().unwrap().iter().find(|r| r[0] == d).unwrap_or_else(|| panic!("no {d}: {r}"));
        row[1].as_str().unwrap().to_string()
    })
}

#[test]
fn an_override_set_on_the_new_name_before_the_update_wins() {
    // What moves from R1.2, what is set on R5.2, what R5.2 has after the update, and the Comment shown.
    type Case = (&'static [(&'static str, &'static str)], (&'static str, &'static str), &'static [&'static str], &'static str);
    const CASES: [Case; 5] = [
        (&[("Value", "4k7")], ("Value", "1k"), &["Value=1k"], "1k"),
        (&[("Value", "4k7")], ("value", "1k"), &["value=1k"], "1k"),
        (&[("Value", "4k7")], ("MPN", "NEW-1"), &["MPN=NEW-1", "Value=4k7"], "4k7"),
        (&[("Value", "4k7"), ("MPN", "OLD-1")], ("Comment", "1k"), &["Comment=1k", "MPN=OLD-1", "Value=4k7"], "1k"),
        (&[("Comment", "4k7")], ("Value", "1k"), &["Comment=4k7", "Value=1k"], "4k7"),
    ];
    for (old, new, want, value) in CASES {
        let old: Vec<_> = old.iter().map(|(n, v)| ("R1.2", *n, *v)).collect();
        let mut s = lite(&old);
        rename(&mut s, "R1", "R5");
        give(&mut s, &[("R5.2", new.0, new.1)]);
        // A second update changes nothing.
        for _ in 0..2 {
            update(&mut s);
            assert_eq!(given(&s, "R5.2"), want, "{old:?} {new:?}");
            assert!(given(&s, "R1.2").is_empty() && given(&s, "R5.1").is_empty());
            assert_eq!(shown(&mut s, "R5.2"), [value, value], "{old:?} {new:?}");
        }
    }
}

#[test]
fn an_alternate_chosen_on_the_new_name_takes_nothing_from_the_old() {
    let mut s = lite(&[("R1.2", "MPN", "OLD-1"), ("R1.2", "Value", "4k7"), ("R1.2", "Tolerance", "1%")]);
    rename(&mut s, "R1", "R5");
    s.run("project.variant.alternate", json!({"designator": "R5.2", "part": "CAP-0603"})).unwrap();
    let want = given(&s, "R5.2");
    assert!(want.contains(&"Tolerance=1%".to_string()) && !want.contains(&"MPN=OLD-1".to_string()) && !want.contains(&"Value=4k7".to_string()), "{want:?}");
    update(&mut s);
    assert_eq!(given(&s, "R5.2"), want);
}

#[test]
fn overrides_of_parts_that_swap_or_shift_names_all_move() {
    let mut s = lite(&[("R1.2", "Value", "4k7"), ("R2.2", "Value", "1k")]);
    // R1 and R2 swap.
    for (from, to) in [("R1", "R9"), ("R2", "R1"), ("R9", "R2")] {
        rename(&mut s, from, to);
    }
    update(&mut s);
    assert_eq!((given(&s, "R1.2"), given(&s, "R2.2")), (vec!["Value=1k".to_string()], vec!["Value=4k7".to_string()]));
    assert_eq!((shown(&mut s, "R1.2")[0].as_str(), shown(&mut s, "R2.2")[1].as_str()), ("1k", "4k7"));
    // R2 becomes R3 and R1 becomes R2.
    rename(&mut s, "R2", "R3");
    rename(&mut s, "R1", "R2");
    update(&mut s);
    assert_eq!((given(&s, "R2.2"), given(&s, "R3.2")), (vec!["Value=1k".to_string()], vec!["Value=4k7".to_string()]));
    assert_eq!(s.project.variants[0].overrides.len(), 2);
}

#[test]
fn overrides_of_renumbered_channels_follow_their_parts() {
    let (mut s, ids) = three_on_two_boards();
    give(&mut s, &[("R1.1", "Value", "9k1"), ("R1.2", "Value", "1k"), ("R1.3", "Value", "4k7")]);
    // R1.1 goes, R1.2 becomes R1.1 and R1.3 becomes R1.2. The second board's update moves nothing again.
    delete_symbol(&mut s, ids[0]);
    for b in [0, 1] {
        update_board(&mut s, b);
        assert_eq!(variant(&s).1, ["R1.1=1k", "R1.2=4k7"], "board {b}");
        assert_eq!((shown(&mut s, "R1.1"), shown(&mut s, "R1.2")), (["1k", "1k"].map(String::from), ["4k7", "4k7"].map(String::from)), "board {b}");
    }
}

/// An alternate for every channel and another for one of them, as earlier versions stored it: that
/// channel has nothing of the first (#596).
#[test]
fn one_channels_alternate_shows_nothing_of_the_one_for_all() {
    use coppercraft_model::{Param, PartRef};
    let (mut s, _) = two_copies();
    update(&mut s);
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    let one = s.project.boards[0].components.iter().find(|c| c.designator == "R1.2").unwrap().part.clone();
    let every = one.rsplit('/').next().unwrap().to_string();
    assert_ne!(one, every);
    let of = |part: &str, name: &str, value: &str| (PartRef::Part { part: part.into(), was: "R1".into() }, Param { name: name.into(), value: value.into() });
    s.project.variants[0].overrides = vec![
        of(&every, "LibReference", "RES-0805"), of(&every, "Value", "47k"), of(&every, "MPN", "FIRST-1"), of(&every, "Digikey PN", "FIRST-2"), of(&every, "Tolerance", "1%"),
        of(&one, "LibReference", "CAP-0603"),
    ];
    let bom = |s: &mut Session| {
        let r = s.run("reports.bill_of_materials", json!({"group": false, "columns": ["Designator", "Value", "MPN", "Digikey PN", "Tolerance"]})).unwrap();
        r["rows"].as_array().unwrap().iter().filter(|r| r[0].as_str().unwrap().starts_with("R1.")).cloned().collect::<Vec<_>>()
    };
    let rows = bom(&mut s);
    assert_eq!(rows[0], json!(["R1.1", "47k", "FIRST-1", "FIRST-2", "1%"]));
    assert!(!rows[1].to_string().contains("FIRST") && rows[1][1] != "47k", "{rows:?}");
    assert_eq!(rows[1][4], "1%", "what is not about ordering still applies to every channel");
    // Chosen again, it says everything itself.
    s.run("project.variant.alternate", json!({"designator": "R1.2", "part": "CAP-0603"})).unwrap();
    assert_eq!(bom(&mut s), [json!(["R1.1", "47k", "FIRST-1", "FIRST-2", "1%"]), json!(["R1.2", "100n", "", "", "1%"])]);
}

/// A directive on a net of a repeated sheet is on that net in every channel, and the answer says so.
#[test]
fn a_net_parameter_says_every_net_it_is_on() {
    let (mut s, _) = two_copies();
    let label = s.project.sheets[1].items.iter().find(|i| matches!(&i.kind, coppercraft_model::sch::Kind::NetLabel(l) if l.text == "MID")).unwrap().id.0;
    for (value, when) in [("Fast", "placed"), ("Faster", "changed"), ("", "removed")] {
        let r = s.run("sch.tools.set_net_parameter", json!({"sheet": 1, "item": label, "name": "ClassName", "value": value})).unwrap();
        assert_eq!(r["nets"].as_array().map(Vec::len), Some(2), "{when}: {r}");
        assert!(r["nets"].as_array().unwrap().contains(&r["net"]), "{when}: {r}");
    }
}

/// R1, not fitted, and R2 on a board, then their sheet used a second time and the board not updated.
fn left_off_then_repeated(letters: bool) -> Session {
    let mut s = channel();
    if letters {
        s.project.params.push(coppercraft_model::Param { name: "ChannelDesignatorFormatString".into(), value: "$Component$ChannelAlpha".into() });
    }
    use_channel(&mut s, "R10", 5000);
    update(&mut s);
    s.run("project.variant.add", json!({"name": "Lite", "active": true})).unwrap();
    s.run("project.variant.fit", json!({"designators": ["R1"], "fitted": false})).unwrap();
    use_channel(&mut s, "R11", 3000);
    s
}

/// The parts in the bill, those in the pick and place, and the bill's warnings.
fn built(s: &mut Session) -> (Vec<String>, Vec<String>, String) {
    let names = |r: &Value| r["rows"].as_array().unwrap().iter().map(|r| r[0].as_str().unwrap().to_string()).collect();
    let bom = s.run("reports.bill_of_materials", json!({"columns": ["Designator"], "group": false})).unwrap();
    let pnp = s.run("reports.pick_place", json!({"board": 0})).unwrap();
    (names(&bom), names(&pnp), bom["warnings"].to_string())
}

#[test]
fn a_file_without_part_keys_leaves_a_part_off_before_the_board_has_its_channels() {
    for letters in [false, true] {
        let mut s = left_off_then_repeated(letters);
        // As files were written before board parts had keys: the variant and the board go by name.
        s.project.variants[0].not_fitted = vec![coppercraft_model::PartRef::Legacy("R1".into())];
        s.project.boards[0].components.iter_mut().for_each(|c| c.part.clear());
        assert_eq!(coppercraft_connect::variants::load(&mut s.project), vec![]);
        let on_board = coppercraft_connect::variants::view(&s.project, None, Some(&s.project.boards[0])).unwrap();
        assert_eq!(on_board.not_fitted, ["R1"], "letters {letters}");
        let (bom, pnp, _) = built(&mut s);
        assert_eq!((bom, pnp), (vec!["R2".to_string(), "R10".into()], vec!["R2".to_string(), "R10".into()]), "letters {letters}");
        // It is the channel Update PCB makes it.
        let keys: Vec<String> = s.project.boards[0].components.iter().map(|c| c.part.clone()).collect();
        update(&mut s);
        let after: Vec<String> = s.project.boards[0].components.iter().take(keys.len()).map(|c| c.part.clone()).collect();
        assert_eq!(keys, after);
        assert_eq!(variant(&s).0, if letters { ["R1A", "R1B"] } else { ["R1.1", "R1.2"] });
    }
}

#[test]
fn an_imported_part_whose_channel_is_not_known_is_said_not_to_follow_the_variant() {
    let mut s = left_off_then_repeated(false);
    for c in s.project.boards[0].components.iter_mut().filter(|c| c.designator == "R1") {
        (c.part, c.unique_id) = (String::new(), "\\SYMBOL\\OTHER".into());
    }
    coppercraft_connect::variants::load(&mut s.project);
    let (bom, _, warnings) = built(&mut s);
    assert_eq!(bom, ["R1", "R2", "R10"]);
    assert!(warnings.contains("variant Lite applies to none of R1"), "{warnings}");
}

#[test]
fn a_channel_left_off_is_not_said_to_be_missing_from_the_bill() {
    let mut s = left_off_then_repeated(false);
    let (bom, pnp, warnings) = built(&mut s);
    assert_eq!((bom, pnp), (vec!["R2".to_string(), "R10".into()], vec!["R2".to_string(), "R10".into()]));
    assert!(warnings.contains("not on the board: R2.2, R11."), "{warnings}");
}

#[test]
fn the_altium_project_leaves_every_channel_off_before_the_board_has_them() {
    let mut s = left_off_then_repeated(false);
    s.project.variants[0].not_fitted = vec![coppercraft_model::PartRef::Legacy("R1".into())];
    s.project.boards[0].components.iter_mut().for_each(|c| c.part.clear());
    coppercraft_connect::variants::load(&mut s.project);
    let off = |s: &mut Session, name: &str| -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("cc-channels-{}-{name}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        s.run("export.altium", json!({"dir": dir, "new_files": true})).unwrap();
        let prj = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|x| x == "PrjPcb")).unwrap();
        let text = std::fs::read_to_string(prj).unwrap();
        _ = std::fs::remove_dir_all(&dir);
        text.lines().filter(|l| l.contains("|Kind=1|")).map(|l| l.split(['=', '|']).nth(2).unwrap().to_string()).collect()
    };
    // The board in the export has R1 still.
    assert_eq!(off(&mut s, "before"), ["R1", "R1.2"]);
    update(&mut s);
    assert_eq!(off(&mut s, "after"), ["R1.1", "R1.2"]);
}
