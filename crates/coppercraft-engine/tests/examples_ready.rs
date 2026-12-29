//! Every example that ends with a board is ready to order: ERC and DRC find nothing, nothing is
//! unrouted and design.check says ready. rp2040-min, rp2040-hierarchy, usb-4layer and usb-hub have
//! their own tests (rp2040_min.rs, usb_4layer.rs, usb_hub.rs); the two small boards are checked here.

use serde_json::{Value, json};

#[test]
fn the_small_example_boards_are_clean_and_ready() {
    let examples = [("led-board", include_str!("../../../examples/led-board/design.json")), ("usb_led_board", include_str!("../../../examples/usb_led_board.json"))];
    for (name, script) in examples {
        let script: Value = serde_json::from_str(script).unwrap();
        // Up to the save: the steps after it write fab files into the working folder.
        let steps: Vec<Value> = script.as_array().unwrap().iter().take_while(|c| c["command"] != "project.save").cloned().collect();
        let mut s = coppercraft_engine::session();
        let results = s.run_script(&Value::Array(steps.clone())).unwrap_or_else(|e| panic!("{name}: {e}"));
        // The script's own check steps found no error either.
        let found = coppercraft_engine::script_checks(&Value::Array(steps), &results);
        assert!(!found.iter().any(coppercraft_engine::check_fails), "{name}: {found:?}");
        let erc = s.run("sch.erc", json!({})).unwrap();
        assert_eq!(erc["errors"], 0, "{name}: {erc:#}");
        let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
        assert_eq!(drc["violations"].as_array().map(|v| v.len()), Some(0), "{name}: {drc:#}");
        let r = s.run("design.check", json!({"board": 0})).unwrap();
        assert_eq!(r["ready"], true, "{name}: {r:#}");
        let unrouted = r["checks"].as_array().unwrap().iter().find(|c| c["name"] == "unrouted").unwrap();
        assert_eq!(unrouted["count"], 0, "{name}: {unrouted:#}");
    }
}

#[test]
fn the_bent_tuning_example_places_one_editable_pattern_by_a_45_degree_bend() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/bent-tuning/design.json")).unwrap();
    let mut s = coppercraft_engine::session();
    s.run_script(&script).unwrap_or_else(|e| panic!("bent-tuning: {e}"));
    let listed = |s: &coppercraft_engine::Session| -> Vec<Value> {
        s.run("pcb.tuning.list", json!({"board": 0})).unwrap()["patterns"].as_array().unwrap().clone()
    };
    let l = listed(&s);
    assert_eq!(l.len(), 1, "{l:?}");
    let p = &l[0];
    assert_eq!((&p["style"], &p["corners"], &p["single_side"], &p["miter"]), (&json!("sawtooth"), &json!("mitered_lines"), &json!(true), &json!(30.0)), "{p}");
    // The pattern copper starts at (-1000mil, 0mil) and exits at the bend at (0mil, 0mil).
    assert_eq!((&p["from"], &p["to"]), (&json!([-25_400_000, 0]), &json!([0, 0])), "{p}");
    assert_eq!((&p["target"], &p["on_target"]), (&json!(47_700_000), &json!(true)), "{p}");
    let bend = |b: &coppercraft_model::pcb::Board| {
        b.items.iter().any(|i| matches!(&i.kind, coppercraft_model::pcb::Kind::Track { a, b, .. } if *a == coppercraft_model::geom::pt(0, 0) && *b == coppercraft_model::geom::pt(12_700_000, 12_700_000)))
    };
    assert!(bend(&s.project.boards[0]), "the route should turn 45 degrees from (0,0) to (500mil,500mil)");
    let before = (*s.project.boards[0]).clone();
    let id = p["id"].as_u64().unwrap();
    let r = s.run("pcb.tuning.set", json!({"board": 0, "id": id, "amplitude": "1.4mm"})).unwrap_or_else(|e| panic!("amplitude edit: {e}"));
    assert_eq!(r["redrawn"], json!(true), "{r}");
    assert_eq!(r["pattern"]["on_target"], json!(true), "{r}");
    let l = listed(&s);
    assert_eq!(l.len(), 1, "{l:?}");
    let p = &l[0];
    assert_eq!((&p["style"], &p["corners"], &p["single_side"], &p["amplitude"], &p["miter"]), (&json!("sawtooth"), &json!("mitered_lines"), &json!(true), &json!(1_400_000), &json!(30.0)), "{p}");
    assert_eq!(p["from"], json!([-25_400_000, 0]), "the pattern still starts on its known point: {p}");
    assert!(bend(&s.project.boards[0]), "the 45 degree bend stays in place");
    assert!(s.undo().is_some(), "one undo step");
    assert_eq!(*s.project.boards[0], before);
}
