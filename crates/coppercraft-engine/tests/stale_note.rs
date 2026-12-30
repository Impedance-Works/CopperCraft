//! A pour whose outline changed keeps its old copper until Repour, and the rule check counts it as a
//! connection: the result says so, whatever the rules say (#1309).

use coppercraft_model::pcb::RuleKind;
use serde_json::{Value, json};

fn run(s: &mut coppercraft_engine::Session, id: &str, v: Value) -> Value {
    s.run(id, v.clone()).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

#[test]
fn an_out_of_date_pour_is_said_even_when_its_rule_is_off() {
    let mut s = coppercraft_engine::session();
    run(&mut s, "pcb.board.add", json!({"name": "B"}));
    run(&mut s, "pcb.outline.rect", json!({"a": [0, 0], "b": ["40mm", "20mm"]}));
    for (name, x) in [("TP1", "5mm"), ("TP2", "35mm")] {
        run(&mut s, "pcb.place.pad", json!({"at": [x, "10mm"], "size": ["1.6mm", "1.6mm"], "shape": "round", "name": name, "net": "GND", "layer": "top"}));
    }
    let area = |to: &str| json!([["2mm", "2mm"], [to, "2mm"], [to, "18mm"], ["2mm", "18mm"]]);
    let id = run(&mut s, "pcb.pour.add", json!({"net": "GND", "layer": "top", "points": area("38mm")}))["id"].clone();
    let drc = run(&mut s, "pcb.drc", json!({}));
    assert!(drc["count"] == 0 && drc.get("stale_note").is_none(), "{drc}");

    // As in the app: the outline changes and the fill waits for a repour.
    s.refill_pours = false;
    run(&mut s, "pcb.pour.set", json!({"id": id, "points": area("20mm")}));
    let drc = run(&mut s, "pcb.drc", json!({}));
    assert_eq!(drc["kinds"]["unpoured_polygon"], 1, "{drc}");
    assert!(drc["stale_note"].as_str().is_some_and(|n| n.starts_with("1 pour is out of date") && n.contains("until Repour")), "{drc}");

    // The rule that reports it off, or letting modified pours be: no violation, still said.
    let rules = s.project.boards[0].rules.clone();
    for (key, value) in [("ENABLED", "FALSE"), ("DRCCHECK", "FALSE"), ("ALLOWMODIFIED", "TRUE")] {
        s.project.boards[0].rules.clone_from(&rules);
        let rule = s.project.boards[0].rules.iter_mut().find(|r| r.kind() == RuleKind::ModifiedPolygon).expect("a new board has the rule");
        match key {
            "ENABLED" => rule.set_enabled(false),
            _ => rule.set(key, value),
        }
        let drc = run(&mut s, "pcb.drc", json!({}));
        assert!(drc["count"] == 0 && drc["stale_note"].is_string(), "{key}: {drc}");
        let report = coppercraft_engine::commands::drc_report::html("P", "B", "today", &drc).0;
        assert!(report.contains("1 pour is out of date"), "{report}");
    }

    // The repour shows what the old copper hid.
    run(&mut s, "pcb.pour.repour", json!({}));
    let drc = run(&mut s, "pcb.drc", json!({}));
    assert!(drc.get("stale_note").is_none() && drc["kinds"]["unrouted"] == 1, "{drc}");
}
