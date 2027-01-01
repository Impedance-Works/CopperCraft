//! Design > Synchronize Sheet Entries and Ports for one symbol: the preview pairs entries with
//! ports, and the apply makes the chosen updates in either direction as one undo step.

use coppercraft_engine::Session;
use serde_json::{Value, json};

/// The pins of the net `pin` is on, none when the netlist leaves it out as a net of its own.
pub(super) fn listed_net(s: &mut Session, pin: &str) -> Option<Vec<String>> {
    let nl = s.run("design.netlist", json!({})).unwrap();
    let pins = |n: &Value| n["pins"].as_array().unwrap().iter().map(|p| format!("{}.{}", p["designator"].as_str().unwrap(), p["pin"].as_str().unwrap())).collect::<Vec<_>>();
    nl["nets"].as_array().unwrap().iter().map(pins).find(|ps| ps.iter().any(|p| p == pin))
}

/// The pins ("R1.1") on the net that has `pin`.
pub(super) fn net_of(s: &mut Session, pin: &str) -> Vec<String> {
    listed_net(s, pin).unwrap_or_else(|| panic!("no net has pin {pin}"))
}

/// Status of the row for `name` (an entry's name, or a lone port's).
fn status(rows: &Value, name: &str) -> String {
    let row = rows.as_array().unwrap().iter().find(|r| r["entry"] == name || (r["entry"].is_null() && r["port"] == name)).unwrap_or_else(|| panic!("no row {name} in {rows}"));
    row["status"].as_str().unwrap().to_string()
}

/// Main has R2 wired to the entry SIG of a symbol for Child, where R1 is wired to the port SIG.
/// The two sides then disagree in each way the preview reports.
fn mismatched() -> (Session, u64) {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "3000mil"], "name": "SIG", "width": "600mil"})).unwrap();
    s.run("sch.connect", json!({"from": "R1.1", "to": ["1100mil", "3000mil"]})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R2"})).unwrap();
    let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "child_sheet": "Child"})).unwrap()["id"].as_u64().unwrap();
    s.run("sch.connect", json!({"from": "R2.1", "to": ["3000mil", "2800mil"]})).unwrap();
    // SIG: the entry is now an input, the port still unspecified.
    s.run("sch.sheet_entry.set", json!({"sheet": 0, "id": id, "entry": 0, "io": "input"})).unwrap();
    // EN: a port with no entry. CLK: an entry with no port. rdy/RDY: names that differ in case.
    s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "2500mil"], "name": "EN", "io": "output"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "CLK", "side": "left", "offset": "400mil", "io": "input"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "rdy", "side": "left", "offset": "600mil", "io": "output"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "2000mil"], "name": "RDY", "io": "output"})).unwrap();
    (s, id)
}

#[test]
fn preview_reports_each_kind_of_mismatch() {
    let (mut s, id) = mismatched();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(p["child"], 1);
    let rows = &p["rows"];
    assert_eq!(status(rows, "SIG"), "io_mismatch", "{rows}");
    assert_eq!(status(rows, "CLK"), "entry_only", "{rows}");
    assert_eq!(status(rows, "EN"), "port_only", "{rows}");
    assert_eq!(status(rows, "rdy"), "ambiguous", "{rows}");
    assert_eq!(rows.as_array().unwrap().len(), 4, "the case-only pair is one row: {rows}");
    // Ports of one name with different directions are ambiguous too.
    s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "1500mil"], "name": "EN", "io": "input"})).unwrap();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(status(&p["rows"], "EN"), "ambiguous", "{p}");
    assert!(s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": 99999})).is_err());
}

#[test]
fn apply_updates_both_ways_in_one_undo_step_and_keeps_wiring() {
    let (mut s, id) = mismatched();
    let before = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert!(net_of(&mut s, "R1.1").contains(&"R2.1".to_string()));
    let r = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [
        {"action": "port_io_from_entry", "entry": "SIG", "port": "SIG"},
        {"action": "add_entry", "port": "EN"},
        {"action": "add_port", "entry": "CLK"},
        {"action": "rename_entry", "entry": "rdy", "port": "RDY"},
    ]})).unwrap();
    assert_eq!(r["applied"], 4);
    for row in r["rows"].as_array().unwrap() {
        assert_eq!(row["status"], "matched", "{r}");
    }
    let net = net_of(&mut s, "R1.1");
    assert!(net.contains(&"R2.1".to_string()), "SIG keeps its wiring: {net:?}");
    // One undo puts every change back.
    s.run("edit.undo", json!({})).unwrap();
    assert_eq!(s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap(), before);
}

#[test]
fn renames_and_removals_go_either_way() {
    let (mut s, id) = mismatched();
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [
        {"action": "entry_io_from_port", "entry": "SIG", "port": "SIG"},
        {"action": "rename_port", "entry": "rdy", "port": "RDY"},
        {"action": "remove_entry", "entry": "CLK"},
        {"action": "remove_port", "port": "EN"},
    ]})).unwrap();
    let rows = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap()["rows"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 2, "{rows}");
    assert_eq!(status(&rows, "SIG"), "matched", "{rows}");
    assert_eq!(status(&rows, "rdy"), "matched", "the port took the entry's name: {rows}");
}

#[test]
fn a_refused_action_changes_nothing() {
    let (mut s, id) = mismatched();
    let before = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [
        {"action": "add_entry", "port": "EN"},
        {"action": "remove_entry", "entry": "NOPE"},
    ]})).unwrap_err();
    assert!(err.to_string().contains("NOPE"), "{err}");
    assert_eq!(s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap(), before);
    // Adding an entry that is already there is refused, whatever its case.
    assert!(s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_entry", "port": "RDY"}]})).is_err());
    assert!(s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": []})).is_err());
}

/// Main with an empty symbol for Child; returns the session, the symbol id and Child's index.
fn bare() -> (Session, u64, usize) {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
    let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "child_sheet": "Child", "size": ["1000mil", "800mil"]})).unwrap()["id"].as_u64().unwrap();
    (s, id, 1)
}

fn entries(s: &Session, id: u64) -> Vec<coppercraft_model::sch::SheetEntry> {
    s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
        coppercraft_model::sch::Kind::SheetSymbol(ss) if i.id.0 == id => Some(ss.entries.clone()),
        _ => None,
    }).unwrap()
}

#[test]
fn new_ports_and_entries_go_in_free_places() {
    let (mut s, id, child) = bare();
    for (name, offset) in [("A", "200mil"), ("B", "400mil")] {
        s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": name, "side": "left", "offset": offset})).unwrap();
    }
    // A port already at the bottom of the column the new ports would fall into.
    s.run("sch.place.port", json!({"sheet": child, "at": ["1000mil", "200mil"], "name": "LOW"})).unwrap();
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_port", "entry": "A"}, {"action": "add_port", "entry": "B"}]})).unwrap();
    let spots: Vec<_> = s.project.sheets[child].items.iter().filter_map(|i| match &i.kind {
        coppercraft_model::sch::Kind::Port(p) => Some((p.at.x, p.at.y)),
        _ => None,
    }).collect();
    let mut unique = spots.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "every port has its own place: {spots:?}");

    // A bottom entry stays put: the new entry fills a free place on the left, and a full side
    // that would have to grow the symbol is refused.
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "BOT", "side": "bottom", "offset": "500mil"})).unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["3000mil", "3000mil"], "name": "C"})).unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["3000mil", "2600mil"], "name": "D"})).unwrap();
    let r = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_entry", "port": "C"}, {"action": "add_entry", "port": "D"}]}));
    assert!(r.is_err(), "the left side has room for one more entry, at 600 mil: {r:?}");
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_entry", "port": "C"}]})).unwrap();
    let e = entries(&s, id);
    let bot = e.iter().find(|e| e.name == "BOT").unwrap();
    assert_eq!(bot.offset, 500 * 25_400, "{e:?}");
    let offsets: Vec<_> = e.iter().filter(|e| e.name != "BOT").map(|e| e.offset).collect();
    let mut unique = offsets.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "{offsets:?}");
}

#[test]
fn ports_shared_with_another_symbol_keep_their_name() {
    let (mut s, id, child) = bare();
    let other = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["6000mil", "3000mil"], "child_sheet": "Child"})).unwrap()["id"].as_u64().unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "2500mil"], "name": "EN"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": other, "name": "EN", "side": "left", "offset": "200mil"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "en", "side": "left", "offset": "200mil"})).unwrap();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(p["rows"][0]["shared"], json!(["Child on Main"]), "{p}");
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "rename_port", "entry": "en", "port": "EN"}]})).unwrap_err();
    assert!(err.to_string().contains("Child on Main"), "{err}");
    assert!(s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "remove_port", "port": "EN"}]})).is_err());
    // Renaming this symbol's entry instead is fine.
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "rename_entry", "entry": "en", "port": "EN"}]})).unwrap();
}

#[test]
fn duplicate_entries_are_ambiguous_and_never_edited() {
    let (mut s, id, child) = bare();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "2500mil"], "name": "EN", "io": "input"})).unwrap();
    // sch.place.sheet_entry refuses an exact duplicate, so build one the way an import might.
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "EN", "side": "left", "offset": "200mil"})).unwrap();
    for it in &mut s.project.sheets[0].items {
        if let coppercraft_model::sch::Kind::SheetSymbol(ss) = &mut it.kind {
            let mut twin = ss.entries[0].clone();
            twin.offset += 400 * 25_400;
            ss.entries.push(twin);
        }
    }
    let rows = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap()["rows"].clone();
    let statuses: Vec<_> = rows.as_array().unwrap().iter().map(|r| r["status"].as_str().unwrap().to_string()).collect();
    assert_eq!(statuses, ["ambiguous", "ambiguous"], "{rows}");
    for action in [json!({"action": "entry_io_from_port", "entry": "EN", "port": "EN"}), json!({"action": "remove_entry", "entry": "EN"})] {
        assert!(s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [action]})).is_err());
    }
    assert_eq!(entries(&s, id).len(), 2);
}

#[test]
fn an_off_sheet_connector_of_the_name_counts_as_the_port() {
    let (mut s, id, child) = bare();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "2500mil"], "name": "EN", "io": "off_sheet"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "EN", "side": "left", "offset": "200mil", "io": "input"})).unwrap();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(status(&p["rows"], "EN"), "matched", "the entry joins it, as in the netlist: {p}");
}

#[test]
fn new_ports_and_entries_never_land_on_wires() {
    let (mut s, id, child) = bare();
    // On Child, wires end where the first new port's two ends would go (1000 and 1600 mil, 4200 mil up).
    s.run("sch.place.part", json!({"sheet": child, "part": "RES-0603", "at": ["3000mil", "6000mil"], "designator": "R1"})).unwrap();
    s.run("sch.place.part", json!({"sheet": child, "part": "RES-0603", "at": ["5000mil", "6000mil"], "designator": "R3"})).unwrap();
    s.run("sch.connect", json!({"from": "R1.1", "to": ["1000mil", "4200mil"]})).unwrap();
    s.run("sch.connect", json!({"from": "R3.1", "to": ["1600mil", "4200mil"]})).unwrap();
    // On Main, R2 is wired straight to ZED, and R4 straight to where the next left entry would go.
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "ZED", "side": "left", "offset": "200mil"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2800mil"], "designator": "R2"})).unwrap();
    s.run("sch.connect", json!({"from": "R2.2", "to": ["3000mil", "2800mil"]})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2600mil"], "designator": "R4"})).unwrap();
    s.run("sch.connect", json!({"from": "R4.2", "to": ["3000mil", "2600mil"]})).unwrap();
    s.run("sch.place.part", json!({"sheet": child, "part": "RES-0603", "at": ["3000mil", "1000mil"], "designator": "R5"})).unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "1500mil"], "name": "P"})).unwrap();
    s.run("sch.connect", json!({"from": "R5.1", "to": ["500mil", "1500mil"]})).unwrap();
    assert!(listed_net(&mut s, "R1.1").is_none_or(|net| !net.contains(&"R3.1".to_string())));

    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_port", "entry": "ZED"}, {"action": "add_entry", "port": "P"}]})).unwrap();
    let zed = net_of(&mut s, "R2.2");
    for other in ["R1.1", "R3.1", "R4.2"] {
        assert!(!zed.iter().any(|p| p == other), "the new port ZED joined {other}: {zed:?}");
    }
    let p = net_of(&mut s, "R5.1");
    assert!(!p.iter().any(|x| x == "R4.2"), "the new entry P landed on R4's wire: {p:?}");
    assert!(entries(&s, id).iter().any(|e| e.name == "P" && e.offset != 400 * 25_400));
}

#[test]
fn global_ports_keep_their_name_and_entries_stay_local() {
    let (mut s, id, child) = bare();
    s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "2500mil"], "name": "G", "io": "off_sheet"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 2, "at": ["500mil", "2500mil"], "name": "G", "io": "off_sheet"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "g", "side": "left", "offset": "200mil"})).unwrap();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(p["rows"][0]["shared"], json!(["port G on Other"]), "{p}");
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "rename_port", "entry": "g", "port": "G"}]})).unwrap_err();
    assert!(err.to_string().contains("port G on Other"), "{err}");
    assert!(s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "remove_port", "port": "G"}]})).is_err());

    // An entry marked off sheet never makes a port global, by adding one or by its direction.
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "OFF", "side": "left", "offset": "600mil", "io": "off_sheet"})).unwrap();
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_port", "entry": "OFF"}]})).unwrap_err();
    assert!(err.to_string().contains("off sheet"), "{err}");
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "1500mil"], "name": "OFF", "io": "input"})).unwrap();
    assert!(s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "port_io_from_entry", "entry": "OFF", "port": "OFF"}]})).is_err());
}

#[test]
fn automatic_flat_protects_ordinary_ports_shared_across_sheets() {
    // An empty symbol with no entries and ordinary ports: Automatic resolves to Flat.
    let (mut s, id, child) = bare();
    s.run("sch.sheet.add", json!({"name": "Other"})).unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "2500mil"], "name": "IN", "io": "input"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 2, "at": ["500mil", "2500mil"], "name": "IN", "io": "input"})).unwrap();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(p["rows"][0]["port"], "IN", "{p}");
    assert_eq!(p["rows"][0]["shared"], json!(["port IN on Other"]), "{p}");
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "remove_port", "port": "IN"}]})).unwrap_err();
    assert!(err.to_string().contains("port IN on Other"), "{err}");
    assert_eq!(s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap(), p);

    // Explicit Hierarchical keeps ordinary ports local, but off sheet connectors still join.
    s.run("sch.set_net_scope", json!({"scope": "Hierarchical"})).unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "1500mil"], "name": "OS", "io": "off_sheet"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 2, "at": ["500mil", "1500mil"], "name": "OS", "io": "off_sheet"})).unwrap();
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    let row = |name: &str| p["rows"].as_array().unwrap().iter().find(|r| r["port"] == name).unwrap_or_else(|| panic!("no row {name} in {p}"));
    assert!(row("IN").get("shared").is_none(), "{p}");
    assert_eq!(row("OS")["shared"], json!(["port OS on Other"]), "{p}");
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "remove_port", "port": "IN"}]})).unwrap();
}

#[test]
fn a_new_port_never_joins_another_symbols_net_and_stays_on_the_sheet() {
    let (mut s, id, child) = bare();
    let other = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["6000mil", "3000mil"], "child_sheet": "Child"})).unwrap()["id"].as_u64().unwrap();
    for sym in [id, other] {
        s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": "J", "side": "left", "offset": "200mil"})).unwrap();
    }
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(p["rows"][0]["shared"], json!(["Child on Main"]), "{p}");
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_port", "entry": "J"}]})).unwrap_err();
    assert!(err.to_string().contains("Child on Main"), "{err}");

    // On a short custom sheet the new port still lies inside the drawing area.
    s.run("sch.sheet.set", json!({"sheet": child, "width": "3000mil", "height": "1500mil", "template": "Standard"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "K", "side": "left", "offset": "400mil"})).unwrap();
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "add_port", "entry": "K"}]})).unwrap();
    let size = s.project.sheets[child].size;
    let k = s.project.sheets[child].items.iter().find_map(|i| match &i.kind {
        coppercraft_model::sch::Kind::Port(p) if p.name == "K" => Some(p.clone()),
        _ => None,
    }).unwrap();
    assert!(k.at.x >= 0 && k.at.x + k.width <= size.x && k.at.y > 0 && k.at.y < size.y, "{:?} on {size:?}", k.at);
}

#[test]
fn renaming_a_port_never_joins_another_symbols_entry() {
    let (mut s, id, child) = bare();
    let other = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["6000mil", "3000mil"], "child_sheet": "Child"})).unwrap()["id"].as_u64().unwrap();
    s.run("sch.place.port", json!({"sheet": child, "at": ["500mil", "2500mil"], "name": "sig"})).unwrap();
    for sym in [id, other] {
        s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": sym, "name": "SIG", "side": "left", "offset": "200mil"})).unwrap();
    }
    let p = s.run("sch.design.sheet_sync.preview", json!({"sheet": 0, "id": id})).unwrap();
    assert_eq!(p["rows"][0]["shared"], json!(["Child on Main"]), "{p}");
    let err = s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "rename_port", "entry": "SIG", "port": "sig"}]})).unwrap_err();
    assert!(err.to_string().contains("Child on Main"), "{err}");
    s.run("sch.design.sheet_sync.apply", json!({"sheet": 0, "id": id, "actions": [{"action": "rename_entry", "entry": "SIG", "port": "sig"}]})).unwrap();
}
