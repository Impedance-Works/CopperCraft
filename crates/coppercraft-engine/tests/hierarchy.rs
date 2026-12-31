//! Hierarchical schematics built through commands: a sheet symbol's entries join the ports on its
//! sheet in the netlist, Synchronize Sheet Entries and Ports fills in what is missing, and Break
//! Wire cuts a net in two.

use coppercraft_engine::Session;
use serde_json::json;

use super::sheet_sync::{listed_net, net_of};

/// Main holds R2, the Child sheet holds R1 wired to a port SIG.
fn two_sheets() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.sheet.add", json!({"name": "Child"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 1, "part": "RES-0603", "at": ["2000mil", "2000mil"], "designator": "R1"})).unwrap();
    s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "3000mil"], "name": "SIG", "width": "600mil"})).unwrap();
    s.run("sch.connect", json!({"from": "R1.1", "to": ["1100mil", "3000mil"]})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R2"})).unwrap();
    s
}

#[test]
fn a_sheet_symbol_joins_its_sheet_in_the_netlist() {
    let mut s = two_sheets();
    assert!(listed_net(&mut s, "R1.1").is_none_or(|n| !n.contains(&"R2.1".to_string())), "nothing joins the sheets yet");
    let r = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "child_sheet": "Child"})).unwrap();
    assert_eq!(r["entries"], 1);
    // SIG is an unspecified port, so its entry is on the left, 200 mil down from the top.
    s.run("sch.connect", json!({"from": "R2.1", "to": ["3000mil", "2800mil"]})).unwrap();
    let net = net_of(&mut s, "R1.1");
    assert!(net.contains(&"R2.1".to_string()), "{net:?}");
}

#[test]
fn synchronize_adds_missing_entries_and_ports() {
    let mut s = two_sheets();
    let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["3000mil", "3000mil"], "child_sheet": "Child"})).unwrap()["id"].as_u64().unwrap();
    s.run("sch.place.port", json!({"sheet": 1, "at": ["500mil", "2500mil"], "name": "EN", "io": "output"})).unwrap();
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "CLK", "side": "left", "offset": "400mil", "io": "input"})).unwrap();

    let rep = s.run("sch.design.synchronize_sheet_entries_and_ports", json!({"report_only": true})).unwrap();
    assert_eq!(rep["unmatched"].as_array().unwrap().len(), 2, "{rep}");
    let r = s.run("sch.design.synchronize_sheet_entries_and_ports", json!({})).unwrap();
    assert_eq!(r["entries_added"][0]["name"], "EN", "{r}");
    assert_eq!(r["ports_added"][0]["name"], "CLK", "{r}");
    assert_eq!(r["unmatched"].as_array().unwrap().len(), 0);
    // A second run has nothing to do.
    let r = s.run("sch.design.synchronize_sheet_entries_and_ports", json!({"report_only": true})).unwrap();
    assert!(r["unmatched"].as_array().unwrap().is_empty(), "{r}");

    // Only one way: an entry with no port stays unmatched when only entries are added.
    s.run("sch.place.sheet_entry", json!({"sheet": 0, "id": id, "name": "RST", "side": "left", "offset": "800mil"})).unwrap();
    let r = s.run("sch.design.synchronize_sheet_entries_and_ports", json!({"direction": "entries"})).unwrap();
    assert_eq!(r["unmatched"][0]["name"], "RST", "{r}");
    assert!(s.run("sch.design.synchronize_sheet_entries_and_ports", json!({"direction": "sideways"})).is_err());
}

#[test]
fn synchronize_updates_every_symbol_for_a_shared_child_in_one_run() {
    let mut s = coppercraft_engine::session();
    for name in ["Main", "Child"] {
        s.run("sch.sheet.add", json!({"name": name})).unwrap();
    }
    let ids: Vec<_> = [("1000mil", "CLK", "input"), ("4000mil", "READY", "output")].into_iter().map(|(x, name, io)| {
        s.run("sch.place.sheet_symbol", json!({
            "sheet": 0, "at": [x, "3000mil"], "child_sheet": "Child",
            "entries": [{"name": name, "offset": "200mil", "io": io}],
        })).unwrap()["id"].clone()
    }).collect();

    let command = "sch.design.synchronize_sheet_entries_and_ports";
    let result = s.run(command, json!({})).unwrap();
    assert_eq!(result["ports_added"].as_array().unwrap().len(), 2, "{result}");
    assert_eq!(result["entries_added"], json!([
        {"sheet": 0, "id": ids[0], "name": "READY"},
        {"sheet": 0, "id": ids[1], "name": "CLK"},
    ]));
    let report = s.run(command, json!({"report_only": true})).unwrap();
    assert_eq!(report["unmatched"], json!([]), "{report}");
    let repeat = s.run(command, json!({})).unwrap();
    assert_eq!(repeat, json!({"ports_added": [], "entries_added": [], "unmatched": []}));
}

#[test]
fn break_wire_cuts_a_net_in_two() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "2000mil"], "designator": "R1"})).unwrap();
    s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["3000mil", "2000mil"], "designator": "R2"})).unwrap();
    s.run("sch.connect", json!({"from": "R1.2", "to": "R2.1"})).unwrap();
    assert!(net_of(&mut s, "R1.2").contains(&"R2.1".to_string()));
    // The wire's points, to break it in the middle of its longest segment.
    let pts = s.project.sheets[0].items.iter().find_map(|i| if let coppercraft_model::sch::Kind::Wire { points, .. } = &i.kind { Some(points.clone()) } else { None }).unwrap();
    let (a, b) = pts.windows(2).map(|w| (w[0], w[1])).max_by_key(|(a, b)| (a.x - b.x).abs() + (a.y - b.y).abs()).unwrap();
    let mid = json!([(a.x + b.x) / 2, (a.y + b.y) / 2]);
    let r = s.run("edit.break_wire", json!({"sheet": 0, "at": mid, "gap": "100mil"})).unwrap();
    assert_eq!(r["ids"].as_array().unwrap().len(), 2, "{r}");
    assert!(listed_net(&mut s, "R1.2").is_none_or(|n| !n.contains(&"R2.1".to_string())), "the gap splits the net");
    let e = s.run("edit.break_wire", json!({"sheet": 0, "at": ["9000mil", "9000mil"]})).unwrap_err().to_string();
    assert!(e.contains("no wire"), "{e}");
}

#[test]
fn break_wire_snaps_to_a_segment_and_shrinks_a_long_gap() {
    use coppercraft_model::sch::Kind;
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let wires = |s: &Session| s.project.sheets[0].items.iter().filter_map(|i| if let Kind::Wire { points, .. } = &i.kind { Some(points.iter().map(|p| [p.x / 25_400, p.y / 25_400]).collect::<Vec<_>>()) } else { None }).collect::<Vec<_>>();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["0mil", "0mil"], ["1000mil", "0mil"], ["1000mil", "1000mil"]]})).unwrap();
    // A 300 mil gap near the end of the first segment stays inside it, 300 mil long.
    s.run("edit.break_wire", json!({"sheet": 0, "at": ["950mil", "0mil"], "gap": "300mil"})).unwrap();
    assert_eq!(wires(&s), [vec![[0, 0], [700, 0]], vec![[1000, 0], [1000, 1000]]]);
    // Snap To Segment takes the whole segment; a one-segment wire goes.
    s.run("edit.break_wire", json!({"sheet": 0, "at": ["1000mil", "500mil"], "segment": true})).unwrap();
    assert_eq!(wires(&s), [vec![[0, 0], [700, 0]]]);
    let e = s.run("edit.break_wire", json!({"sheet": 0, "at": ["300mil", "0mil"], "gap": "2000mil"})).unwrap_err().to_string();
    assert!(e.contains("segment: true"), "{e}");
    s.run("edit.break_wire", json!({"sheet": 0, "at": ["300mil", "0mil"], "segment": true})).unwrap();
    assert!(wires(&s).is_empty());
}

#[test]
fn break_wire_never_ends_a_wire_on_a_crossing_or_a_pin() {
    use coppercraft_model::sch::Kind;
    use std::collections::BTreeSet;
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let pin = |s: &Session, des: &str, n: &str| {
        s.project.sheets[0].items.iter().find_map(|i| match &i.kind {
            Kind::Component(c) if c.designator == des => Some(c.placement.apply(c.symbol.pins.iter().find(|p| p.number == n).unwrap().hot())),
            _ => None,
        }).unwrap()
    };
    for (des, at) in [("R1", ["2400mil", "2000mil"]), ("R2", ["0mil", "2000mil"]), ("R3", ["4000mil", "0mil"])] {
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": at, "designator": des})).unwrap();
    }
    let (r1, o, r3) = (pin(&s, "R1", "1"), pin(&s, "R2", "2"), pin(&s, "R3", "1"));
    let m = |v: i64| format!("{}mil", v / 25_400);
    let at = |x: i64, y: i64| json!([m(o.x + x * 25_400), m(o.y + y * 25_400)]);
    // R2.2's wire along y=0 passes over R1.1 at x=2000 without joining it, and R3.1's wire crosses
    // it at x=500 with no junction: R2.2 and R3.1 are on two nets.
    assert_eq!((r1.x - o.x, r1.y), (2000 * 25_400, o.y), "R1.1 lies on R2's wire");
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[m(o.x), m(o.y)], at(3000, 0)]})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [[m(r3.x), m(r3.y)], [m(o.x + 500 * 25_400), m(r3.y)], at(500, 500)]})).unwrap();
    // Labels on the pins name both nets: a net of one pin and no name is left out of the netlist.
    for (t, p) in [("A", o), ("B", r3)] {
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [m(p.x), m(p.y)], "text": t})).unwrap();
    }
    // Each compiled net as its set of pins and wires: a cut may split nets but never join two.
    let nets = |s: &Session| -> Vec<BTreeSet<String>> {
        let n = coppercraft_connect::netlist(&s.project);
        let mut by: std::collections::BTreeMap<&str, BTreeSet<String>> = Default::default();
        for net in &n.nets {
            by.entry(&net.name).or_default().extend(net.pins.iter().map(|p| format!("{}.{}", p.designator, p.pin)));
        }
        for ((_, id), name) in &n.items {
            by.entry(name).or_default().insert(format!("#{}", id.0));
        }
        by.into_values().collect()
    };
    let apart = |s: &Session| {
        let n = nets(s);
        let net = |p: &str| n.iter().position(|x| x.contains(p)).unwrap_or_else(|| panic!("{p} is on no net"));
        assert_ne!(net("R2.2"), net("R3.1"), "R2.2 and R3.1 stay apart");
    };
    let joins_nothing = |before: &[BTreeSet<String>], after: &[BTreeSet<String>]| after.iter().all(|a| before.iter().any(|b| a.iter().filter(|x| !x.starts_with('#') || b.contains(*x)).all(|x| b.contains(x))));
    apart(&s);
    let before = nets(&s);
    let items = s.project.sheets[0].items.clone();
    // A 100 mil gap centred at x=450 would end R2's wire on R3's crossing.
    let e = s.run("edit.break_wire", json!({"sheet": 0, "at": at(450, 0), "gap": "100mil"})).unwrap_err().to_string();
    assert!(e.contains("a crossing wire") && e.contains("move the cut"), "{e}");
    let e = s.run("edit.break_wire", json!({"sheet": 0, "at": at(1950, 0), "gap": "100mil"})).unwrap_err().to_string();
    assert!(e.contains("R1.1"), "{e}");
    assert!(s.project.sheets[0].items == items, "refused cuts change nothing");
    // A cut clear of both splits the wire and joins nothing new.
    s.run("edit.break_wire", json!({"sheet": 0, "at": at(250, 0), "gap": "100mil"})).unwrap();
    assert!(joins_nothing(&before, &nets(&s)), "a cut only splits nets");
    apart(&s);
    // A junction on the crossing already joins it, so a cut ending there is allowed.
    s.run("sch.place.manual_junction", json!({"sheet": 0, "at": at(500, 0)})).unwrap();
    s.run("edit.break_wire", json!({"sheet": 0, "at": at(550, 0), "gap": "100mil"})).unwrap();
}

#[test]
fn break_wire_checks_a_corner_the_cut_turns_into_an_end() {
    use coppercraft_model::sch::Kind;
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    // The diagonal's cut leaves the corner at (500, 0) an end, on a wire that crossed it unjoined.
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["0mil", "0mil"], ["500mil", "0mil"], ["750mil", "250mil"], ["1000mil", "250mil"]]})).unwrap();
    s.run("sch.place.wire", json!({"sheet": 0, "points": [["500mil", "-500mil"], ["500mil", "500mil"]]})).unwrap();
    let e = s.run("edit.break_wire", json!({"sheet": 0, "at": ["625mil", "125mil"], "segment": true})).unwrap_err().to_string();
    assert!(e.contains("a crossing wire"), "{e}");
    // The same with buses, where a wire junction joins nothing.
    let mut b = coppercraft_engine::session();
    b.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    b.run("sch.place.bus", json!({"sheet": 0, "points": [["0mil", "0mil"], ["1000mil", "0mil"]]})).unwrap();
    b.run("sch.place.bus", json!({"sheet": 0, "points": [["500mil", "-500mil"], ["500mil", "500mil"]]})).unwrap();
    b.run("sch.place.manual_junction", json!({"sheet": 0, "at": ["500mil", "0mil"]})).unwrap();
    let e = b.run("edit.break_wire", json!({"sheet": 0, "at": ["550mil", "0mil"], "gap": "100mil"})).unwrap_err().to_string();
    assert!(e.contains("a crossing bus"), "{e}");
    assert!(b.project.sheets[0].items.iter().filter(|i| matches!(i.kind, Kind::Bus { .. })).count() == 2);
}

#[test]
fn a_whole_segment_cut_drops_the_deleted_wire_from_the_selection() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let id = s.run("sch.place.wire", json!({"sheet": 0, "points": [["0mil", "0mil"], ["1000mil", "0mil"]]})).unwrap()["id"].as_u64().unwrap();
    s.selection = vec![coppercraft_engine::Sel::Sheet { sheet: 0, id }];
    s.run("edit.break_wire", json!({"sheet": 0, "at": ["500mil", "0mil"], "segment": true})).unwrap();
    assert!(s.selection.is_empty());
}

#[test]
fn bring_to_front_and_send_to_back_reorder_the_sheet() {
    let mut s = coppercraft_engine::session();
    s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
    let a = s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "1000mil"], "text": "A"})).unwrap()["id"].as_u64().unwrap();
    let b = s.run("sch.place.text", json!({"sheet": 0, "at": ["1000mil", "1200mil"], "text": "B"})).unwrap()["id"].as_u64().unwrap();
    let order = |s: &Session| s.project.sheets[0].items.iter().map(|i| i.id.0).collect::<Vec<_>>();
    assert_eq!(order(&s), [a, b]);
    s.run("edit.move.bring_to_front", json!({"items": [{"in": "sheet", "sheet": 0, "id": a}]})).unwrap();
    assert_eq!(order(&s), [b, a]);
    s.run("edit.move.send_to_back", json!({"items": [{"in": "sheet", "sheet": 0, "id": a}]})).unwrap();
    assert_eq!(order(&s), [a, b]);
    assert!(s.run("edit.move.send_to_back", json!({})).is_err(), "nothing selected");
}

/// A new sheet is named as the design is stored: `.ccsch`, or `.SchDoc` in one that came from
/// Altium and goes back there.
#[test]
fn a_new_sheet_has_the_ending_of_its_project() {
    for (altium, ext) in [(None, "ccsch"), (Some(coppercraft_model::AltiumLink::default()), "SchDoc")] {
        let mut s = coppercraft_engine::session();
        s.project.altium = altium;
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["1000mil", "3000mil"], "name": "Power", "create_child": true})).unwrap();
        let id = s.run("sch.place.sheet_symbol", json!({"sheet": 0, "at": ["5000mil", "3000mil"], "name": "Logic"})).unwrap()["id"].clone();
        s.run("sch.design.create_sheet_from_symbol", json!({"sheet": 0, "id": id})).unwrap();
        let files: Vec<&str> = s.project.sheets.iter().map(|x| x.file.as_str()).collect();
        assert_eq!(files, ["Main", "Power", "Logic"].map(|n| format!("{n}.{ext}")));
        // Saved and opened again, both sheet symbols still open their sheet.
        let dir = std::env::temp_dir().join(format!("coppercraft-engine-sheet-names-{ext}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        let mut s = coppercraft_engine::session();
        s.run("project.open", json!({"path": dir.join("t.ccprj")})).unwrap();
        let children: Vec<Option<&str>> = s.project.sheets.iter().find(|x| x.name == "Main").unwrap().items.iter().filter_map(|i| match &i.kind {
            coppercraft_model::sch::Kind::SheetSymbol(x) => Some(coppercraft_connect::child_sheet(&s.project, x).map(|k| s.project.sheets[k].name.as_str())),
            _ => None,
        }).collect();
        assert_eq!(children, [Some("Power"), Some("Logic")], "{ext}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
