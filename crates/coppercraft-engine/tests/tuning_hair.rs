//! Tuning beside a pair partner that is a hair nearer than the clearance rule asks.

use crate::tuning_patterns::{board, faults, line, session};
use coppercraft_engine::Session;
use serde_json::{Value, json};

/// Two 20 mm tracks of a pair, `gap` mm apart, where the rules ask for 0.15 mm.
fn pair(gap: f64) -> Session {
    let mut s = session();
    s.run("rules.set", json!({"board": 0, "name": "Clearance", "kind": "Clearance", "scope1": "All", "scope2": "All", "values": {"GAP": "0.15mm"}})).unwrap();
    for (net, y) in [("D_P", 0.0), ("D_N", -(0.2 + gap))] {
        line(&mut s, net, (0.0, y), (20.0, y));
    }
    s
}

/// What the rule check says of the gap: the tracks here have no pads to end at.
fn clashes(s: &mut Session) -> Vec<Value> {
    faults(s).into_iter().filter(|v| v["kind"] == "clearance").collect()
}

#[test]
fn a_gap_the_rule_check_passes_does_not_stop_tuning() {
    // The rule check lets a micron pass; tuning keeps a little of that for drawing its arcs.
    for gap in [0.15, 0.1499, 0.14912] {
        let mut s = pair(gap);
        assert_eq!(clashes(&mut s), Vec::<Value>::new(), "{gap}");
        s.run("pcb.route.tune_length", json!({"net": "D_P", "target": "26mm"})).unwrap_or_else(|e| panic!("{gap}: {e}"));
        assert_eq!(clashes(&mut s), Vec::<Value>::new(), "{gap}");
    }
}

#[test]
fn a_gap_the_rule_check_reports_is_refused_naming_the_partner() {
    // Well short, and only just past what is let pass.
    for (gap, said) in [(0.148, "0.1480mm"), (0.14893, "0.1489mm")] {
        let mut s = pair(gap);
        assert!(!clashes(&mut s).is_empty(), "{gap}");
        let was = board(&s).clone();
        let e = s.run("pcb.route.tune_length", json!({"net": "D_P", "target": "26mm"})).unwrap_err().to_string();
        assert!(e.contains(&format!("D_P runs {said}")) && e.contains("from D_N") && e.contains("asks for 0.1500mm"), "{e}");
        assert_eq!(*board(&s), was);
    }
}

#[test]
fn a_short_close_spot_is_not_blamed_for_a_target_out_of_reach() {
    let mut s = session();
    s.run("rules.set", json!({"board": 0, "name": "Clearance", "kind": "Clearance", "scope1": "All", "scope2": "All", "values": {"GAP": "0.15mm"}})).unwrap();
    // D_N is too close over the first millimetre only; the long piece of D_P is clear of it.
    for (a, b) in [((0.0, 0.0), (2.0, 0.0)), ((2.0, 0.0), (20.0, 0.0))] {
        line(&mut s, "D_P", a, b);
    }
    for (a, b) in [((0.0, -0.348), (1.0, -0.348)), ((1.0, -0.348), (1.1, -0.35)), ((1.1, -0.35), (20.0, -0.35))] {
        line(&mut s, "D_N", a, b);
    }
    assert!(!clashes(&mut s).is_empty());
    let e = s.run("pcb.route.tune_length", json!({"net": "D_P", "target": "900mm"})).unwrap_err().to_string();
    assert!(e.contains("only room for") && !e.contains("pair partner"), "{e}");
}
