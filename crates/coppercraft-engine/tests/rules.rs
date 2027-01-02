//! Rules drive the checker: scoped rules change DRC results, and rules come in from .RUL and
//! .ccrules files.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{self, Item, Layer, Net, NetClass, NetId};
use serde_json::{Value, json};
use std::path::PathBuf;

/// A board with Altium's default rules and three parallel tracks 0.3 mm apart (edge to edge):
/// PWR, SIG and VBAT, with PWR and VBAT in net class Power.
fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let ids: Vec<_> = (0..3).map(|_| s.project.new_id()).collect();
    let b = &mut s.project.boards[0];
    b.nets = ["PWR", "SIG", "VBAT"].iter().map(|n| Net { name: (*n).into() }).collect();
    b.classes = vec![NetClass { name: "Power".into(), nets: vec!["PWR".into(), "VBAT".into()] }];
    b.items = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let y = mm(0.5) * i as i64;
            Item { id: *id, origin: None, net: Some(NetId(i as u32)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(0, y), b: pt(mm(5.0), y), width: mm(0.2) } }
        })
        .map(Into::into).collect();
    s
}

fn clearances(s: &mut Session) -> Vec<String> {
    let v = s.run("pcb.drc", json!({"board": 0})).unwrap();
    v["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "clearance").map(|v| v["message"].as_str().unwrap().to_string()).collect()
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("coppercraft-engine-rules-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn new_board_gets_altium_defaults_and_is_clean() {
    let mut s = session();
    let list = s.run("rules.list", json!({"board": 0})).unwrap();
    assert!(list["rules"].as_array().unwrap().len() > 30);
    assert!(clearances(&mut s).is_empty(), "0.3 mm gaps pass the 10 mil default");
}

#[test]
fn net_class_clearance_tighter_and_looser() {
    let mut s = session();
    // Tighter for Power: PWR-SIG and SIG-VBAT (0.3 mm) break it; PWR-VBAT (0.8 mm) does not.
    let r = s.run("rules.set", json!({"name": "Power", "kind": "Clearance", "scope1": "InNetClass('Power')", "scope2": "All", "values": {"GAP": "0.4mm"}})).unwrap();
    assert_eq!(r["rule"]["priority"], 1);
    let v = clearances(&mut s);
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v.iter().all(|m| m.starts_with("Clearance (Power) 0.4mm: ")), "{v:?}");

    // Looser for Power under a strict default: every pair here has a Power net, so all pass.
    s.run("rules.set", json!({"name": "Clearance", "values": {"GAP": "0.5mm"}})).unwrap();
    s.run("rules.set", json!({"name": "Power", "values": {"GAP": "0.2mm"}})).unwrap();
    assert!(clearances(&mut s).is_empty());

    // Scoping Power to Power-to-Power pairs leaves the SIG pairs to the 0.5 mm default.
    s.run("rules.set", json!({"name": "Power", "scope2": "InNetClass('Power')"})).unwrap();
    let v = clearances(&mut s);
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v.iter().all(|m| m.starts_with("Clearance (Clearance) 0.5mm: ")), "{v:?}");

    // Deleting the rule brings the default back for every pair.
    s.run("rules.delete", json!({"name": "Power"})).unwrap();
    assert_eq!(clearances(&mut s).len(), 2);
}

#[test]
fn bad_query_is_refused_with_its_position() {
    let mut s = session();
    let e = s.run("rules.set", json!({"name": "X", "kind": "Clearance", "scope1": "InNetClass('Power'"})).unwrap_err().to_string();
    assert!(e.contains("scope1") && e.contains("character"), "{e}");
    assert!(s.project.boards[0].rules.iter().all(|r| r.name() != "X"), "a refused command changes nothing");
    let e = s.run("rules.set", json!({"name": "Y"})).unwrap_err().to_string();
    assert!(e.contains("kind"), "{e}");
}

#[test]
fn a_length_outside_64_bit_nanometres_is_refused() {
    let mut s = session();
    for values in [json!({"GAP": "999999999999999mm"}), json!({"GAP": 1e30})] {
        let e = s.run("rules.set", json!({"name": "Huge", "kind": "Clearance", "values": values})).unwrap_err().to_string();
        assert!(e.contains("GAP"), "{values}: {e}");
        assert!(s.project.boards[0].rules.iter().all(|r| r.name() != "Huge"), "a refused command changes nothing");
    }
}

/// Whichever name a parallel segment rule's layer setting is given by, one is stored, so a later change counts.
#[test]
fn the_layer_setting_of_a_parallel_rule_is_stored_once() {
    let mut s = session();
    let r = s.run("rules.set", json!({"name": "Parallel", "kind": "ParallelSegment", "values": {"PARALLELGAP": "0.2mm", "PARALLELLIMIT": "10mm", "LAYERCHECKING": "AdjacentLayers"}})).unwrap();
    assert_eq!(r["rule"]["values"]["LAYERKIND"], "AdjacentLayers", "{r}");
    assert!(r["rule"]["values"].get("LAYERCHECKING").is_none(), "{r}");
    let r = s.run("rules.set", json!({"name": "Parallel", "values": {"LAYERKIND": "SameLayer"}})).unwrap();
    assert_eq!(r["rule"]["values"]["LAYERKIND"], "SameLayer", "{r}");
}

/// A rule from an Altium file may carry LAYERCHECKING, which the checker reads first.
#[test]
fn an_imported_layer_checking_key_is_kept_and_changed() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("rules.set", json!({"name": "Parallel", "kind": "ParallelSegment", "values": {"GAP": "0.2mm", "LIMIT": "10mm"}})).unwrap();
    s.project.boards[0].rules.iter_mut().find(|r| r.name() == "Parallel").unwrap().set("LAYERCHECKING", "AdjacentLayers");
    for (key, val) in [("LAYERKIND", "SameLayer"), ("LAYERCHECKING", "AdjacentLayers")] {
        let r = s.run("rules.set", json!({"name": "Parallel", "values": {key: val}})).unwrap();
        assert_eq!((&r["rule"]["values"]["LAYERCHECKING"], &r["rule"]["values"]["LAYERKIND"]), (&json!(val), &json!(val)), "{r}");
    }
}

/// A new minimum clearance is for every pair of objects, as in Altium's simple table.
#[test]
fn a_new_gap_replaces_altiums_clearances_per_pair_of_objects() {
    let mut s = session();
    let table = "ClearanceObj_Via-ClearanceObj_Via:72835";
    let r = s.run("rules.set", json!({"name": "Clearance", "values": {"OBJECTCLEARANCES": table}})).unwrap();
    assert_eq!(r["rule"]["values"]["OBJECTCLEARANCES"], table);
    let r = s.run("rules.set", json!({"name": "Clearance", "values": {"GAP": "0.5mm"}})).unwrap();
    assert_eq!(r["rule"]["values"]["OBJECTCLEARANCES"], "", "{r}");
}

#[test]
fn a_rule_that_would_check_nothing_is_refused() {
    let mut s = session();
    s.run("rules.set", json!({"name": "Clearance", "values": {"gap": "0.5mm"}})).unwrap();
    assert_eq!(clearances(&mut s).len(), 2);
    let mut refused = |v: Value| {
        let e = s.run("rules.set", v).unwrap_err().to_string();
        assert_eq!(clearances(&mut s).len(), 2, "{e}");
        e
    };
    let scoped = |values: Value| json!({"name": "Power", "kind": "Clearance", "scope1": "InNetClass('Power')", "values": values});
    let e = refused(scoped(json!({"GAPP": "0.4mm"})));
    assert!(e.contains("`GAPP`") && e.contains("GENERICCLEARANCE"), "{e}");
    let e = refused(scoped(json!({})));
    assert!(e.contains("needs GAP"), "{e}");
    let e = refused(scoped(json!({"GAP": "0.4"})));
    assert!(e.contains("no unit"), "{e}");
    let e = refused(scoped(json!({"GAP": 0.4})));
    assert!(e.contains("too small"), "{e}");
    let e = refused(scoped(json!({"GAP": "wide"})));
    assert!(e.contains("not a length"), "{e}");
    let e = refused(json!({"name": "Clearance", "values": {"NAME": "x"}}));
    assert!(e.contains("`NAME`"), "{e}");
    let e = refused(json!({"name": "Width", "values": {"TOPLYER_PREFWIDTH": "0.2mm"}}));
    assert!(e.contains("_PREFWIDTH"), "{e}");
}

#[test]
fn rule_keys_that_are_allowed() {
    let mut s = session();
    let mut ok = |v: Value| s.run("rules.set", v).unwrap();
    ok(json!({"name": "Width", "values": {"TOPLAYER_PREFWIDTH": "0.2mm", "midlayer1_minwidth": 150_000}}));
    ok(json!({"name": "RoutingLayers", "values": {"TOP LAYER_V5": false}}));
    // A count, not a length, though its key is LIMIT.
    let r = ok(json!({"name": "Vias", "kind": "MaximumViaCount", "values": {"LIMIT": 4}}));
    assert_eq!(r["rule"]["values"]["LIMIT"], "4");
    // Small values go in with their unit; the refusal of a bare number says how.
    for v in ["0.005mm", "5um"] {
        let r = ok(json!({"name": "SolderMaskExpansion", "values": {"EXPANSION": v}}));
        assert_eq!(r["rule"]["values"]["EXPANSION"], "0.1969mil", "{v}");
    }
    // Zero needs no unit.
    ok(json!({"name": "PasteMaskExpansion", "values": {"EXPANSION": 0}}));
    ok(json!({"name": "PasteMaskExpansion", "values": {"EXPANSION": "0"}}));
    ok(json!({"name": "Direct", "kind": "PolygonConnect", "values": {"CONNECTSTYLE": "Direct"}}));
    let e = s.run("rules.set", json!({"name": "SolderMaskExpansion", "values": {"EXPANSION": 5000}})).unwrap_err().to_string();
    assert!(e.contains("\"5um\""), "{e}");
    // A key an imported design brought with it can still be changed.
    s.project.boards[0].rules.iter_mut().find(|r| r.name() == "Clearance").unwrap().set("SOMETHINGNEW", "1");
    s.run("rules.set", json!({"name": "Clearance", "values": {"SOMETHINGNEW": "2"}})).unwrap();
}

/// Every rule of both presets can be given its own values again.
#[test]
fn preset_values_are_accepted() {
    for preset in ["starter", "altium"] {
        let mut s = session();
        let reset = s.run("rules.reset", json!({"preset": preset})).unwrap();
        let list = s.run("rules.list", json!({})).unwrap();
        let rules = list["rules"].as_array().unwrap();
        assert_eq!(rules.len() as u64, reset["rules"].as_u64().unwrap(), "{preset}: {list}");
        assert!(rules.len() > 30, "{preset}: {list}");
        for r in rules {
            s.run("rules.set", json!({"name": r["name"], "values": r["values"]})).unwrap();
            let mut new = r.clone();
            new["name"] = json!(format!("{} copy", r["name"].as_str().unwrap()));
            // Rules Altium ships with no values are exempt.
            if r["values"].as_object().is_some_and(|v| !v.is_empty()) {
                s.run("rules.set", new).unwrap();
            }
        }
    }
}

#[test]
fn rul_import_then_drc() {
    let dir = scratch("rul");
    let path = dir.join("wide.RUL");
    let line = "|SELECTION=FALSE|LAYER=UNKNOWN|LOCKED=FALSE|POLYGONOUTLINE=FALSE|USERROUTED=TRUE|UNIONINDEX=0|RULEKIND=Clearance|NETSCOPE=DifferentNets|LAYERKIND=SameLayer|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|NAME=Wide|ENABLED=TRUE|PRIORITY=1|COMMENT=|UNIQUEID=ABCDEFGH|DEFINEDBYLOGICALDOCUMENT=FALSE|GAP=20mil|GENERICCLEARANCE=20mil|OBJECTCLEARANCES=|IGNOREPADTOPADCLEARANCEINFOOTPRINT=FALSE\r\n";
    std::fs::write(&path, line).unwrap();
    let mut s = session();
    let r = s.run("rules.import", json!({"path": path, "replace": true})).unwrap();
    assert_eq!(r["added"], 1);
    let v = clearances(&mut s);
    assert_eq!(v.len(), 2, "{v:?}");
    assert!(v.iter().all(|m| m.starts_with("Clearance (Wide) 0.508mm: ")), "{v:?}");

    // Export as .RUL and .ccrules, import each into a fresh board: same rules.
    for name in ["out.RUL", "out.ccrules"] {
        let out = dir.join(name);
        s.run("rules.export", json!({"path": out})).unwrap();
        let mut t = session();
        t.run("rules.import", json!({"path": out, "replace": true})).unwrap();
        assert_eq!(t.project.boards[0].rules, s.project.boards[0].rules, "{name}");
    }
    // A rule for one object has no second scope here; Altium's files say `All`.
    s.run("rules.set", json!({"name": "Mask", "kind": "SolderMaskExpansion", "values": {"EXPANSION": "0.05mm"}})).unwrap();
    s.run("rules.export", json!({"path": dir.join("mask.RUL")})).unwrap();
    let mask = std::fs::read_to_string(dir.join("mask.RUL")).unwrap();
    assert!(mask.lines().count() == 2 && mask.lines().all(|l| l.contains("|SCOPE1EXPRESSION=All|SCOPE2EXPRESSION=All|")), "{mask}");
    assert_eq!(s.project.boards[0].rules.last().unwrap().scope2(), "", "the board's own rule stays as it is");
    let text = std::fs::read_to_string(dir.join("out.ccrules")).unwrap();
    assert_eq!(text.lines().next(), Some(r#"{"format":"ccrules 1"}"#));
    assert_eq!(text.lines().count(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_rul_export_refuses_values_its_lines_cannot_hold() {
    let dir = scratch("rul-bars");
    let mut s = session();
    for (i, text) in ["a|b", "a\nb"].into_iter().enumerate() {
        s.run("rules.set", json!({"name": "C", "kind": "Clearance", "comment": text, "values": {"GAP": "0.2mm"}})).unwrap();
        let rul = dir.join(format!("c{i}.RUL"));
        let e = s.run("rules.export", json!({"path": rul})).unwrap_err().to_string();
        assert!(e.contains("C") && e.contains("COMMENT") && e.contains(".ccrules"), "{text:?}: {e}");
        assert!(!rul.exists(), "nothing is half-written");
        let cc = dir.join(format!("c{i}.ccrules"));
        s.run("rules.export", json!({"path": cc})).unwrap();
        let mut t = session();
        t.run("rules.import", json!({"path": cc, "replace": true})).unwrap();
        let rule = |s: &Session| s.project.boards[0].rules.iter().find(|r| r.name() == "C").cloned();
        assert_eq!(rule(&t), rule(&s), "{text:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ccrules_error_counts_blank_lines() {
    let dir = scratch("lines");
    let path = dir.join("bad.ccrules");
    std::fs::write(&path, "{\"format\":\"ccrules 1\"}\n\nnot json\n").unwrap();
    let mut s = session();
    let e = s.run("rules.import", json!({"path": path})).unwrap_err().to_string();
    assert!(e.contains("line 3"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rules_save_with_the_board() {
    let mut s = session();
    s.run("rules.set", json!({"name": "Power", "kind": "Clearance", "scope1": "InNetClass('Power')", "values": {"GAP": "0.4mm"}})).unwrap();
    let dir = scratch("save");
    let path = dir.join("T.ccprj");
    s.run("project.save", json!({"path": path})).unwrap();
    let mut t = coppercraft_engine::session();
    t.run("project.open", json!({"path": path})).unwrap();
    assert_eq!(t.project.boards[0].rules, s.project.boards[0].rules);
    let _: Value = t.run("rules.list", json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A room holds the parts its scope names: pcb.drc reports the one outside with where it is, a
/// room scoped to a component class (no `parts`) is a warning that it checks nothing, and a part
/// in no room is never reported.
#[test]
fn a_room_checks_the_parts_it_names() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/led-board/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap();
    let of = |s: &mut Session, kind: &str| -> Vec<Value> {
        let v = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
        v["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == kind).cloned().collect()
    };
    let before = s.run("pcb.drc", json!({"limit": 0})).unwrap();
    let (name, at) = { let c = &s.project.boards[0].components[0]; (c.designator.clone(), c.placement.at) };
    let far = mm(500.0);
    // A room well around the part: nothing to report.
    let r = s.run("pcb.place.room", json!({"name": "Home", "a": [at.x - mm(20.0), at.y - mm(20.0)], "b": [at.x + mm(20.0), at.y + mm(20.0)], "parts": [name.to_lowercase()]})).unwrap();
    assert_eq!(r["scope"], format!("InComponent('{name}')"));
    assert!(of(&mut s, "room").is_empty() && of(&mut s, "unchecked_scope").is_empty());
    // The same part cannot also be in a room far away.
    s.run("pcb.place.room", json!({"name": "Away", "a": [far, far], "b": [far + mm(5.0), far + mm(5.0)], "parts": [name]})).unwrap();
    let v = of(&mut s, "room");
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0]["message"].as_str().unwrap().starts_with(&format!("RoomDefinition (Away): {name} is not inside room Away; move it in (pcb.component.place)")), "{}", v[0]);
    assert_eq!((v[0]["severity"].as_str(), v[0]["at"]["x"].as_i64(), v[0]["at"]["y"].as_i64()), (Some("error"), Some(at.x), Some(at.y)), "{}", v[0]);
    assert!(v[0]["objects"][0].as_str().is_some_and(|o| o.contains(&name)), "{}", v[0]);
    // Keeping it out of that far room instead is satisfied.
    s.run("rules.set", json!({"name": "Away", "values": {"CONFINEMENTSTYLE": "ConfineOut"}})).unwrap();
    assert!(of(&mut s, "room").is_empty());
    // No parts: Altium's component class scope, which nothing can be checked against yet.
    s.run("pcb.place.room", json!({"name": "Empty", "a": [far, far], "b": [far + mm(5.0), far + mm(5.0)]})).unwrap();
    let w = of(&mut s, "unchecked_scope");
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0]["message"].as_str().unwrap().contains("RoomDefinition (Empty): the scope names component class Empty") && w[0]["severity"] == "warning", "{}", w[0]);
    let after = s.run("pcb.drc", json!({"limit": 0})).unwrap();
    assert_eq!(after["errors"], before["errors"], "rooms that hold their parts add no errors");
    let e = s.run("pcb.place.room", json!({"name": "X", "a": [0, 0], "b": ["5mm", "5mm"], "parts": ["ZZ9"]})).unwrap_err().to_string();
    assert!(e.contains("no component ZZ9 on the board for room X"), "{e}");
}

/// pcb.drc says when it cannot evaluate a rule's scope, and when copper is not on the board.
#[test]
fn drc_reports_an_unsupported_scope_and_copper_off_the_board() {
    let mut s = session();
    let of = |s: &mut Session, kind: &str| -> Vec<Value> {
        let v = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
        v["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == kind).cloned().collect()
    };
    assert!(of(&mut s, "unchecked_scope").is_empty(), "the default rules have scopes DRC can evaluate");
    s.run("rules.set", json!({"name": "Bga", "kind": "Clearance", "scope1": "IsBGA", "scope2": "All", "values": {"GAP": "0.4mm"}})).unwrap();
    let w = of(&mut s, "unchecked_scope");
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0]["message"].as_str().unwrap().starts_with("Clearance (Bga): the scope uses IsBGA, which CopperCraft cannot evaluate") && w[0]["severity"] == "warning", "{}", w[0]);
    s.run("rules.set", json!({"name": "Bga", "scope1": "InNet('PWR')"})).unwrap();
    assert!(of(&mut s, "unchecked_scope").is_empty());
    // The guide's scoped mask rule is one rules.set makes.
    let r = s.run("rules.set", json!({"name": "U1Mask", "kind": "SolderMaskExpansion", "scope1": "InComponent('U1')", "values": {"EXPANSION": "0.02mm"}})).unwrap();
    assert_eq!(r["rule"]["scope1"], "InComponent('U1')", "{r}");
    // An outline that leaves the three tracks (x 0 to 5 mm) outside, well clear of its edge.
    assert!(of(&mut s, "edge_clearance").is_empty());
    let c = [pt(mm(20.0), 0), pt(mm(40.0), 0), pt(mm(40.0), mm(20.0)), pt(mm(20.0), mm(20.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let v = of(&mut s, "edge_clearance");
    assert_eq!(v.len(), 3, "{v:?}");
    assert!(v.iter().all(|v| v["message"].as_str().unwrap().contains("is off the board") && v["severity"] == "error"), "{v:?}");
}

#[test]
fn a_new_gap_says_when_it_replaces_altiums_table() {
    let mut s = session();
    let set = |s: &mut Session, values: Value| s.run("rules.set", json!({"name": "C", "kind": "Clearance", "values": values})).unwrap();
    assert!(set(&mut s, json!({"GAP": "0.2mm"})).get("warnings").is_none());
    set(&mut s, json!({"OBJECTCLEARANCES": "ClearanceObj_Track-ClearanceObj_Track:59055"}));
    let r = set(&mut s, json!({"GAP": "0.5mm"}));
    assert!(r["warnings"][0].as_str().unwrap().contains("OBJECTCLEARANCES"), "{r}");
    assert_eq!(r["rule"]["values"]["OBJECTCLEARANCES"], "", "{r}");
    assert!(set(&mut s, json!({"GAP": "0.6mm"})).get("warnings").is_none());
    let both = set(&mut s, json!({"GAP": "0.5mm", "OBJECTCLEARANCES": "ClearanceObj_Track-ClearanceObj_Track:59055"}));
    assert!(both.get("warnings").is_none() && both["rule"]["values"]["OBJECTCLEARANCES"].is_string(), "{both}");
}

/// The layers' own widths count in the check, so new overall limits must reach them.
#[test]
fn a_width_rules_overall_limits_are_for_every_layer() {
    let mut s = session();
    let widths = |s: &mut Session| {
        let v = s.run("pcb.drc", json!({"board": 0})).unwrap();
        v["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "width").count()
    };
    s.run("rules.reset", json!({"board": 0, "preset": "altium"})).unwrap();
    assert_eq!(widths(&mut s), 3, "0.2 mm tracks against Altium's default 10 mil");
    s.run("rules.set", json!({"name": "Width", "values": {"MINLIMIT": "0.1mm", "PREFEREDWIDTH": "0.2mm", "MAXLIMIT": "1mm"}})).unwrap();
    assert_eq!(widths(&mut s), 0);
    // A layer's own width that the overall limit replaces is named; one given with it is kept.
    let mut set = |values: Value| s.run("rules.set", json!({"name": "Width", "values": values})).unwrap();
    assert!(set(json!({"TOPLAYER_MINWIDTH": "0.12mm"})).get("warnings").is_none());
    let lost = set(json!({"MINLIMIT": "0.11mm"}));
    let w = lost["warnings"][0].as_str().unwrap();
    assert!(w.contains("TOPLAYER_MINWIDTH 4.72") && !w.contains("BOTTOMLAYER") && w.contains("edit.undo"), "{w}");
    assert!(set(json!({"MINLIMIT": "0.1mm"})).get("warnings").is_none(), "every layer had the overall limit");
    // One layer's own value, given with the limit for the rest.
    s.run("rules.set", json!({"name": "Width", "values": {"TOPLAYER_MINWIDTH": "0.3mm", "MINLIMIT": "0.15mm"}})).unwrap();
    let rule = s.project.boards[0].rules.iter().find(|r| r.name() == "Width").unwrap();
    let nm = |key: &str| rule.length(key).unwrap().0;
    assert!((nm("TOPLAYER_MINWIDTH") - mm(0.3)).abs() < 100 && (nm("BOTTOMLAYER_MINWIDTH") - mm(0.15)).abs() < 100);
    assert_eq!(widths(&mut s), 3);
}

#[test]
fn a_clearance_keeps_altiums_two_copies_of_the_gap_equal() {
    let mut s = session();
    let mut set = |values: Value| s.run("rules.set", json!({"name": "C", "kind": "Clearance", "values": values}));
    let gaps = |r: &Value| (r["rule"]["values"]["GAP"].clone(), r["rule"]["values"]["GENERICCLEARANCE"].clone());
    for values in [json!({"GAP": "0.2mm"}), json!({"GAP": "0.3mm"}), json!({"GENERICCLEARANCE": "0.4mm"}), json!({"GAP": "0.5mm", "GENERICCLEARANCE": "0.5mm"})] {
        let (gap, generic) = gaps(&set(values.clone()).unwrap());
        assert!(gap.is_string() && gap == generic, "{values}: {gap} {generic}");
    }
    let e = set(json!({"GAP": "0.2mm", "GENERICCLEARANCE": "0.3mm"})).unwrap_err().to_string();
    assert!(e.contains("GENERICCLEARANCE") && e.contains("GAP"), "{e}");
}

const ALTIUM_ID: &str = "{BDEF7C71-D2E7-4D47-A912-49F6A8C457FD}";

/// A four layer board with profile 50R and a rule `Z` that follows it at the 0.1 mm Altium worked
/// out, as an import leaves it (`known`), or as one did before what the sizes are for was kept.
fn altium_impedance(known: bool) -> Session {
    use coppercraft_model::impedance::{BASIS, basis_of};
    let mut s = session();
    s.run("pcb.stackup", json!({"board": 0, "layers": 4})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "50R", "target": 50})).unwrap();
    s.run("rules.set", json!({"name": "Z", "kind": "Width", "scope1": "All", "priority": 1, "values": {"MINLIMIT": "0.1mm", "MAXLIMIT": "0.1mm", "PREFEREDWIDTH": "0.1mm"}})).unwrap();
    let b = &mut *s.project.boards[0];
    let r = b.rules.iter_mut().find(|r| r.name() == "Z").unwrap();
    for (k, v) in [("IMPEDANCEPROFILE", "50R"), ("IMPEDANCEPROFILEDRIVEN", "TRUE"), ("IMPEDANCEPROFILEID", ALTIUM_ID), ("IMPEDANCEPROFILEVALUE", "50.000000")] {
        r.set(k, v);
    }
    if known {
        let basis = basis_of(r, &b.stack, &b.impedance).unwrap();
        r.set(BASIS, basis);
    }
    s
}

/// Where rule Z's size comes from on each signal layer: Altium, ours, or stale.
fn from(s: &Session) -> Vec<char> {
    use coppercraft_model::impedance::{Source, sources};
    let b = &s.project.boards[0];
    let r = b.rules.iter().find(|r| r.name() == "Z").unwrap();
    assert_eq!(r.get("IMPEDANCEPROFILEID"), Some(ALTIUM_ID), "Altium's id is never touched");
    sources(r, &b.stack, &b.impedance).iter().map(|(_, s)| match s { Source::Altium => 'A', Source::Ours(..) => 'o', Source::Stale(_) => '!' }).collect()
}

fn said(r: &Value) -> String {
    r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|w| w.contains("rule `Z`")).collect::<Vec<_>>().join("\n")
}

/// Sizes Altium worked out stand until the stack or the profile changes what they are for on a
/// layer, and the command that does it names the rule.
#[test]
fn altiums_impedance_sizes_go_where_the_stack_or_profile_changes() {
    let layer = |v: Value| ("pcb.stackup.layer", v);
    let profile = |v: Value| ("pcb.impedance.profile", v);
    for known in [true, false] {
        for ((command, params), want, words) in [
            (("pcb.stackup", json!({"board": 0, "mask": "blue"})), "AAAA", ""),
            (layer(json!({"board": 0, "layer": 0, "name": "Front"})), "AAAA", ""),
            // The dielectric under the top layer is also over the first inner one.
            (layer(json!({"board": 0, "layer": "Prepreg 1", "thickness": "0.5mm"})), "ooAA", "run pcb.drc"),
            (profile(json!({"board": 0, "name": "50R", "target": 60})), "oooo", "run pcb.drc"),
            (profile(json!({"board": 0, "name": "50R", "layer": 0, "off": true})), "!AAA", "off"),
            (profile(json!({"board": 0, "name": "50R", "rename": "Other"})), "!!!!", "no impedance profile 50R"),
            (("pcb.impedance.delete", json!({"board": 0, "name": "50R"})), "!!!!", "no impedance profile 50R"),
            // Out of reach of the solver: the check falls back to the same old limits.
            (profile(json!({"board": 0, "name": "50R", "target": 500})), "!!!!", "out of reach"),
        ] {
            let mut s = altium_impedance(known);
            assert_eq!(from(&s), ['A'; 4]);
            let r = s.run(command, params.clone()).unwrap();
            assert_eq!(from(&s).iter().collect::<String>(), want, "{command} {params} {known}");
            let said = said(&r);
            assert_eq!(said.is_empty(), words.is_empty(), "{command} {params}: {r}");
            assert!(said.contains(words) && said.contains("run pcb.drc") == want.contains('o'), "{command} {params}: {said}");
            s.undo();
            assert_eq!(from(&s), ['A'; 4]);
        }
    }
}

/// What a rule asks for depends on the board as it is, not on the way there.
#[test]
fn an_impedance_rule_that_leaves_its_profile_and_comes_back_sees_a_new_stack() {
    let thick = ("pcb.stackup.layer", json!({"board": 0, "layer": "Prepreg 1", "thickness": "0.5mm"}));
    let rename = |a: &str, b: &str| ("pcb.impedance.profile", json!({"board": 0, "name": a, "rename": b}));
    let make = |n: &str| ("pcb.impedance.profile", json!({"board": 0, "name": n, "target": 50}));
    let follow = |n: &str| ("rules.set", json!({"name": "Z", "values": {"IMPEDANCEPROFILE": n}}));
    let ways = [
        (vec![("pcb.impedance.delete", json!({"board": 0, "name": "50R"}))], vec![make("50R")]),
        (vec![rename("50R", "Other")], vec![rename("Other", "50R")]),
        (vec![make("Second"), ("pcb.impedance.profile", json!({"board": 0, "name": "Second", "target": 75})), follow("Second")], vec![follow("50R")]),
    ];
    for known in [true, false] {
        for (away, home) in &ways {
            for change in [false, true] {
                let mut s = altium_impedance(known);
                let mut last = Value::Null;
                for (c, p) in away.iter().chain(change.then_some(&thick)).chain(home) {
                    last = s.run(c, p.clone()).unwrap();
                }
                assert_eq!(from(&s), if change { ['o', 'o', 'A', 'A'] } else { ['A'; 4] }, "{away:?}");
                assert!(said(&last).contains("worked out again") && said(&last).contains("run pcb.drc") == change, "{last}");
            }
        }
    }
}

/// The checker follows: a track at Altium's width is wrong once the stack asks for another.
#[test]
fn drc_checks_the_new_stacks_width() {
    let mut s = altium_impedance(true);
    for i in &mut s.project.boards[0].items {
        if let pcb::Kind::Track { width, .. } = &mut i.kind {
            *width = mm(0.1);
        }
    }
    let wrong = |s: &mut Session| s.run("pcb.drc", json!({"board": 0})).unwrap()["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "width").count();
    assert_eq!(wrong(&mut s), 0);
    s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Prepreg 1", "thickness": "0.5mm"})).unwrap();
    assert_eq!(wrong(&mut s), 3);
}

/// With no geometry to solve, any change of the stack may matter.
#[test]
fn a_profile_nothing_could_solve_is_stale_once_the_stack_changes() {
    let mut s = altium_impedance(false);
    s.project.boards[0].stack.layers.iter_mut().for_each(|l| l.dielectric_constant = None);
    assert_eq!(from(&s), ['A'; 4]);
    let r = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Prepreg 1", "thickness": "0.5mm"})).unwrap();
    assert_eq!(from(&s), ['!'; 4], "{r}");
    assert!(said(&r).contains("cannot tell") && !said(&r).contains("run pcb.drc"), "{r}");
}

/// Rules copied in Altium share one unique id: each is compared with itself, not with its copy.
#[test]
fn impedance_rules_with_one_altium_id_are_told_apart() {
    for known in [true, false] {
        let mut s = altium_impedance(known);
        let rules = &mut s.project.boards[0].rules;
        let z = rules.iter().position(|r| r.name() == "Z").unwrap();
        rules[z].set("UNIQUEID", "IOSVPPNS");
        let mut copy = rules[z].clone();
        for (k, v) in [("NAME", "Copy"), ("IMPEDANCEPROFILE", ""), ("IMPEDANCEPROFILEDRIVEN", "FALSE")] {
            copy.set(k, v);
        }
        rules.insert(0, copy);
        let r = s.run("pcb.stackup.layer", json!({"board": 0, "layer": "Prepreg 1", "thickness": "0.5mm"})).unwrap();
        assert_eq!(from(&s), ['o', 'o', 'A', 'A'], "{known}");
        assert!(said(&r).contains("run pcb.drc") && !said(&r).contains("again"), "{r}");
    }
}

/// A rule scoped to a pad class still checks the pad after the pad is renamed and its footprint
/// updated, after undo puts the old pad name and class member back, and deleting the pad takes it
/// out of both the class and the rule until undo brings it back.
#[test]
fn a_pad_class_rule_survives_a_renamed_pad_and_its_undo() {
    let dir = std::env::temp_dir().join(format!("cc-pad-rule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.place.footprint", json!({"board": 0, "part": "RES-0603", "at": ["10mm", "10mm"], "designator": "R1"})).unwrap();
    s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
    let (pad_at, pad_size) = {
        let b = &s.project.boards[0];
        let c = &b.components[0];
        c.footprint.items.iter().find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.name == "1" => Some((c.placement.apply(p.at), p.size)),
            _ => None,
        }).unwrap()
    };
    let free = pt(pad_at.x, pad_at.y + pad_size.y / 2 + mm(0.3) + mm(0.25));
    s.run("pcb.place.pad", json!({"board": 0, "at": [free.x, free.y], "size": [mm(0.5), mm(0.5)], "shape": "rect", "name": "TP1", "net": "B"})).unwrap();
    s.run("rules.set", json!({"board": 0, "name": "HotGap", "kind": "Clearance", "scope1": "InPadClass('Hot')", "scope2": "All", "values": {"GAP": "0.4mm"}})).unwrap();
    s.project.boards[0].pad_classes = vec![pcb::PadClass { name: "Hot".into(), pads: vec!["R1-1".into()] }];
    let hot = |s: &mut Session| -> Vec<String> {
        let r = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
        r["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "clearance" && v["message"].as_str().unwrap().contains("Clearance (HotGap)")).map(|v| v["message"].as_str().unwrap().to_string()).collect()
    };
    let before = hot(&mut s);
    assert_eq!(before.len(), 1, "{before:?}");
    assert!(before[0].contains("Pad R1-1"), "{before:?}");

    let id = s.run("part.open", json!({"part": "RES-0603"})).unwrap()["part"].as_str().unwrap().to_string();
    s.run("part.pad.set", json!({"part": id, "pad": "1", "name": "A"})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1"], "part": id})).unwrap();
    let renamed = hot(&mut s);
    assert_eq!(renamed.len(), 1, "{renamed:?}");
    assert!(renamed[0].contains("Pad R1-A"), "{renamed:?}");

    s.undo();
    let back = hot(&mut s);
    assert_eq!(back.len(), 1, "{back:?}");
    assert!(back[0].contains("Pad R1-1"), "{back:?}");

    s.redo();
    s.run("part.pad.remove", json!({"part": id, "pad": "A"})).unwrap();
    s.run("part.save", json!({"part": id})).unwrap();
    s.run("pcb.tools.update_footprint_from_library", json!({"board": 0, "designators": ["R1"], "part": id})).unwrap();
    assert!(s.project.boards[0].pad_classes[0].pads.is_empty(), "{:?}", s.project.boards[0].pad_classes[0].pads);
    assert!(hot(&mut s).is_empty());
    s.undo();
    let back = hot(&mut s);
    assert_eq!(back.len(), 1, "{back:?}");
    assert!(back[0].contains("Pad R1-A"), "{back:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A net class scoped clearance on the top layer wins over a lower-priority top layer rule; a
/// class rename follows the scope so the same rule still wins, and undo puts the old name back. A
/// bottom-layer pair does not see either top-layer rule.
#[test]
fn a_class_rename_moves_rule_scopes_and_undo_puts_them_back() {
    let mut s = session();
    let ids: Vec<_> = (0..2).map(|_| s.project.new_id()).collect();
    {
        let b = &mut s.project.boards[0];
        b.items.extend(ids.iter().enumerate().map(|(i, id)| {
            let y = mm(3.0) + mm(0.5) * i as i64;
            Item { id: *id, origin: None, net: Some(NetId(i as u32)), kind: pcb::Kind::Track { layer: Layer::Copper(1), a: pt(0, y), b: pt(mm(5.0), y), width: mm(0.2) } }
        }).map(Into::into));
    }
    let top_power = s.run("rules.set", json!({"board": 0, "name": "TopPower", "kind": "Clearance", "scope1": "InNetClass('Power') and OnLayer('Top Layer')", "scope2": "All", "priority": 1, "values": {"GAP": "0.4mm"}})).unwrap();
    assert_eq!(top_power["rule"]["priority"], 1);
    let top_all = s.run("rules.set", json!({"board": 0, "name": "TopAll", "kind": "Clearance", "scope1": "OnLayer('Top Layer')", "scope2": "All", "priority": 2, "values": {"GAP": "0.9mm"}})).unwrap();
    assert_eq!(top_all["rule"]["priority"], 2);

    let before = clearances(&mut s);
    assert_eq!(before.len(), 2, "{before:?}");
    assert!(before.iter().all(|m| m.starts_with("Clearance (TopPower) 0.4mm: ")), "{before:?}");

    let renamed = s.run("pcb.class.set", json!({"board": 0, "name": "Power", "rename": "Supplies"})).unwrap();
    assert_eq!(renamed["name"], "Supplies");
    let after = clearances(&mut s);
    assert_eq!(after.len(), 2, "{after:?}");
    assert!(after.iter().all(|m| m.starts_with("Clearance (TopPower) 0.4mm: ")), "{after:?}");
    let scope = s.project.boards[0].rules.iter().find(|r| r.name() == "TopPower").unwrap().scope1().to_string();
    assert_eq!(scope, "InNetClass('Supplies') and OnLayer('Top Layer')");

    s.undo();
    let back = clearances(&mut s);
    assert_eq!(back.len(), 2, "{back:?}");
    assert!(back.iter().all(|m| m.starts_with("Clearance (TopPower) 0.4mm: ")), "{back:?}");
    let scope = s.project.boards[0].rules.iter().find(|r| r.name() == "TopPower").unwrap().scope1().to_string();
    assert_eq!(scope, "InNetClass('Power') and OnLayer('Top Layer')");
    assert_eq!(s.project.boards[0].classes[0].name, "Power");
}

#[test]
fn rules_set_refuses_empty_names_bad_types_and_bad_priorities() {
    let mut s = session();
    let before = s.project.clone();
    for (v, want) in [
        (json!({"name": "  ", "kind": "Clearance", "values": {"GAP": "0.2mm"}}), "name"),
        (json!({"name": "BadBool", "kind": "SolderMaskExpansion", "values": {"EXPANSION": true}}), "EXPANSION"),
        (json!({"name": "Low", "kind": "Width", "priority": 0, "values": {"MINLIMIT": "0.1mm"}}), "priority"),
    ] {
        let e = s.run("rules.set", v).unwrap_err().to_string();
        assert!(e.contains(want), "{e}");
        assert!(s.project == before, "a refused rule changed the board");
    }
    let n = s.project.boards[0].rules.len();
    s.run("rules.set", json!({"name": " Clearance ", "values": {"GAP": "0.6mm"}})).unwrap();
    assert_eq!(s.project.boards[0].rules.len(), n);
}

#[test]
fn rules_set_survives_a_huge_priority() {
    let mut s = session();
    let huge = i64::MAX;
    let values = json!({"MINLIMIT": "0.1mm", "MAXLIMIT": "1mm"});
    let r = s.run("rules.set", json!({"name": "Huge", "kind": "Width", "priority": huge, "values": values.clone()})).unwrap();
    assert_eq!(r["rule"]["priority"], json!(huge));
    let r = s.run("rules.set", json!({"name": "Next", "kind": "Width", "values": values})).unwrap();
    assert_eq!(r["rule"]["priority"], json!(huge));
}

#[test]
fn rules_replace_requires_a_rule_kind() {
    let mut s = session();
    let before = s.project.boards[0].rules.len();
    let e = s.run("rules.replace", json!({"rules": [["NAME=NoKind", "SCOPE1EXPRESSION=All", "SCOPE2EXPRESSION=All"]]})).unwrap_err().to_string();
    assert!(e.contains("RULEKIND"), "{e}");
    assert_eq!(s.project.boards[0].rules.len(), before);
}
