//! The scripted agent (each spec's golden.json through the MCP server) scores 100 on every spec,
//! and the scorer takes points off for what is wrong: a wrong net, unrouted copper, no fab zip.

use coppercraft_bench::{Spec, score, scripted_agent, specs};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn temp(name: &str) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("coppercraft-bench-{name}-{}-{t}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("specs")
}

#[test]
fn golden_boards_score_full_marks() {
    let all = specs(&root()).unwrap();
    assert!(all.len() >= 3, "expected at least 3 specs, found {}", all.len());
    for spec in &all {
        let dir = temp(&spec.id);
        let project = dir.join("board").join("board.ccprj");
        scripted_agent(&spec.golden().unwrap(), &project).unwrap_or_else(|e| panic!("{}: {e}", spec.id));
        let sc = score(spec, &project);
        assert_eq!(sc.points, 100.0, "{}: {}", spec.id, sc.json());
        assert!(spec.text.split_whitespace().count() > 30, "{}: the spec should be a paragraph", spec.id);
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// The guide an agent reads first is under 10 KB (the MCP tests hold it to that), and the script in
/// it builds the `led` spec's board: full marks with no other reading. It does not show that an agent
/// writes such a script for another board from that guide alone.
#[test]
fn the_script_in_the_first_guide_scores_full_marks() {
    let guide = coppercraft_mcp::guide("workflow").unwrap();
    let script = guide.split("```json").nth(1).and_then(|rest| rest.split("```").next()).unwrap();
    let dir = temp("guide");
    let project = dir.join("board").join("board.ccprj");
    scripted_agent(&serde_json::from_str(script).unwrap(), &project).unwrap();
    let sc = score(&Spec::load(&root().join("led")).unwrap(), &project);
    assert_eq!(sc.points, 100.0, "{}", sc.json());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_scorer_takes_points_off() {
    let spec = Spec::load(&root().join("led")).unwrap();
    let golden = spec.golden().unwrap();

    // No routing: DRC finds the unrouted nets and design.check is not ready; the nets still match.
    let dir = temp("unrouted");
    let project = dir.join("board").join("board.ccprj");
    let steps: Vec<Value> = golden.as_array().unwrap().iter().filter(|s| !s["command"].as_str().unwrap().starts_with("pcb.route") && s["command"] != "pcb.place.line" && s["command"] != "pcb.place.via").cloned().collect();
    let error = scripted_agent(&Value::Array(steps), &project).unwrap_err();
    assert!(error.contains("validation failed"), "{error}");
    let sc = score(&spec, &project);
    assert_eq!(sc.nets_matched, sc.nets_total, "{}", sc.json());
    assert!(sc.drc_violations.unwrap() > 0 && !sc.ready, "{}", sc.json());
    assert!(sc.fab_zip.is_none(), "{}", sc.json());
    assert_eq!(sc.points, 40.0, "{}", sc.json());

    // A reference net the board does not have (one pin moved to another net) costs its share.
    let mut wrong = Spec::load(&root().join("led")).unwrap();
    let pin = wrong.nets[0].1.pop_first().unwrap();
    wrong.nets[1].1.insert(pin);
    let sc = score(&wrong, &project);
    assert_eq!(sc.nets_matched, sc.nets_total - 2, "{}", sc.json());
    assert!(sc.net_misses[0]["found"].to_string().contains(':'), "{}", sc.json());
    assert!(!sc.net_misses[0]["found"].to_string().contains("missing"), "{}", sc.json());
    let mut session = coppercraft_engine::session();
    session.run("project.open", serde_json::json!({"path": &project})).unwrap();
    let netlist = coppercraft_connect::netlist(&session.project);
    for pin in sc.net_misses[0]["pins"].as_array().unwrap() {
        let pin = pin.as_str().unwrap();
        let (designator, number) = pin.split_once('.').unwrap();
        let net = netlist.net_of(designator, number).unwrap_or_else(|| panic!("{pin} is on no board net: {}", sc.json()));
        assert!(sc.net_misses[0]["found"].to_string().contains(&format!("{pin}: {net}")), "{}", sc.json());
    }
    std::fs::remove_dir_all(&dir).ok();

    // Nothing saved: zero, with the reason.
    let sc = score(&spec, &dir.join("missing.ccprj"));
    assert_eq!(sc.points, 0.0);
    assert!(sc.notes[0].contains("could not open"), "{:?}", sc.notes);
}
