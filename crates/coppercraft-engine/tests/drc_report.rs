//! The DRC report agrees with pcb.drc: same total, same per-rule counts, every violation listed.

use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb::{self, Item, Layer, Net, NetId};
use serde_json::json;

/// Three parallel tracks 0.1 mm apart (edge to edge) on three nets: clearance violations.
fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let ids: Vec<_> = (0..3).map(|_| s.project.new_id()).collect();
    let b = &mut s.project.boards[0];
    b.nets = ["A", "B", "C"].iter().map(|n| Net { name: (*n).into() }).collect();
    b.items = ids.iter().enumerate().map(|(i, id)| {
        let y = mm(0.3) * i as i64;
        Item { id: *id, origin: None, net: Some(NetId(i as u32)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(0, y), b: pt(mm(5.0), y), width: mm(0.2) } }
    }).map(Into::into).collect();
    s
}

#[test]
fn the_report_counts_match_pcb_drc() {
    let mut s = session();
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let n = drc["count"].as_u64().unwrap();
    assert!(n > 0, "the fixture must have violations");
    let dir = std::env::temp_dir().join(format!("cc-drc-report-{}", std::process::id()));
    let r = s.run("pcb.drc.report", json!({"board": 0, "path": dir})).unwrap();
    assert_eq!(r["count"].as_u64().unwrap(), n);
    let per_rule: u64 = r["rules"].as_array().unwrap().iter().map(|x| x["count"].as_u64().unwrap()).sum();
    assert_eq!(per_rule, n, "the rule rows add up to the total");
    let html = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
    assert!(html.contains("Design Rule Verification Report"));
    assert!(html.contains(&format!("<td><b>Total</b></td><td class=\"n\"><b>{n}</b></td>")));
    assert_eq!(html.matches("<tr class=\"bad\"><td class=\"n\">").count(), n as usize, "every violation has a row");
    for v in drc["violations"].as_array().unwrap() {
        assert!(html.contains(&v["message"].as_str().unwrap().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")), "{v}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_clean_board_lists_the_rules_it_passed_and_a_board_with_every_rule_off_never_passes() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert_eq!(drc["count"], 0);
    let rules = drc["rules"].as_array().unwrap();
    assert!(rules.len() >= 5, "a board with no rules still checks Altium's defaults: {rules:?}");
    let dir = std::env::temp_dir().join(format!("cc-drc-clean-{}", std::process::id()));
    let r = s.run("pcb.drc.report", json!({"board": 0, "path": dir})).unwrap();
    assert_eq!(r["count"], 0);
    let html = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
    assert!(html.contains("DRC passed:") && html.contains("rule(s) checked") && html.contains("0 violations"), "{html}");
    assert!(html.contains("Clearance Constraint"), "clean rules are listed with 0");
    // Every checked rule switched off: nothing was verified, so it must not say passed.
    let off: Vec<_> = coppercraft_drc::effective_rules(&s.project.boards[0]).into_iter().map(|mut r| { r.set_enabled(false); r }).collect();
    s.project.boards[0].rules = off;
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    assert!(drc["rules"].as_array().unwrap().is_empty());
    let r = s.run("pcb.drc.report", json!({"board": 0, "path": dir})).unwrap();
    let html = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
    assert!(html.contains("No rules were checked") && !html.contains("DRC passed"), "{html}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_board_with_no_component_clearance_rule_checks_altiums_default_and_lists_it() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.project.boards[0].rules.retain(|r| r.kind() != coppercraft_model::pcb::RuleKind::ComponentClearance);
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let rules = drc["rules"].as_array().unwrap();
    assert!(rules.iter().any(|r| r["kind"] == "component_clearance"), "{rules:?}");
    let b = &s.project.boards[0];
    let r = coppercraft_drc::effective_rules(b).into_iter().find(|r| r.kind() == coppercraft_model::pcb::RuleKind::ComponentClearance).unwrap();
    assert_eq!(r.length("GAP").map(|l| l.0), Some(mm(0.254)));
    assert!(r.get("VERTICALGAP").is_none(), "vertical clearance is infinite by default");
}

#[test]
fn a_waived_violation_is_set_apart_with_its_reason_until_it_changes() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    s.run("pcb.place.line", json!({"board": 0, "points": [["5mm", "5mm"], ["15mm", "5mm"]], "layer": 0, "width": "0.2mm", "net": "A"})).unwrap();
    let near = s.run("pcb.place.line", json!({"board": 0, "points": [["5mm", "5.25mm"], ["15mm", "5.25mm"]], "layer": 0, "width": "0.2mm", "net": "B"})).unwrap();
    let before = s.run("pcb.drc", json!({"limit": 0})).unwrap();
    let hit = before["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "clearance").unwrap_or_else(|| panic!("{before}")).clone();

    let e = s.run("pcb.drc.waive", json!({"violation": hit, "reason": " "})).unwrap_err().to_string();
    assert!(e.contains("needs a reason"), "{e}");
    s.run("pcb.drc.waive", json!({"violation": hit, "reason": "Checked with the fab"})).unwrap();
    let after = s.run("pcb.drc", json!({"limit": 0})).unwrap();
    assert_eq!(after["count"].as_u64().unwrap() + 1, before["count"].as_u64().unwrap());
    assert_eq!(after["errors"].as_u64().unwrap() + 1, before["errors"].as_u64().unwrap());
    assert_eq!((&after["waived"][0]["message"], &after["waived"][0]["reason"]), (&hit["message"], &json!("Checked with the fab")));
    let (html, _) = coppercraft_engine::commands::drc_report::html("P", "T", "today", &after);
    assert!(html.contains("Waived Violations") && html.contains("Checked with the fab"));

    // Closer than when it was accepted: reported again, and the waiver is listed as lapsed.
    let id = near["ids"][0].as_u64().or_else(|| near["id"].as_u64()).unwrap_or_else(|| panic!("{near}"));
    s.run("edit.move", json!({"items": [{"in": "board", "board": 0, "id": id}], "dx": 0, "dy": "-0.02mm"})).unwrap();
    let closer = s.run("pcb.drc", json!({"limit": 0})).unwrap();
    assert!(closer["waived"].as_array().unwrap().is_empty(), "{closer}");
    assert!(closer["violations"].as_array().unwrap().iter().any(|v| v["kind"] == "clearance"));
    let old = closer["lapsed_waivers"][0].clone();
    assert_eq!(s.run("pcb.drc.unwaive", json!({"violation": old})).unwrap()["removed"], 1);
    assert!(s.run("pcb.drc.unwaive", json!({"violation": old})).unwrap_err().to_string().contains("not waived"));
    let e = s.run("pcb.drc.waive", json!({"violation": {"kind": "pour_out_of_date", "message": "x"}, "reason": "r"})).unwrap_err().to_string();
    assert!(e.contains("repour it"), "{e}");
}

/// Copper on no net counts under the rule the app names for it, in one row with unrouted nets.
#[test]
fn copper_on_no_net_is_under_the_un_routed_net_rule() {
    let mut s = session();
    s.run("pcb.place.drawing_line", json!({"board": 0, "layer": "bottom", "points": [["10mm", "10mm"], ["15mm", "10mm"]]})).unwrap();
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let of = |k: &str| drc["kinds"][k].as_u64().unwrap_or(0);
    assert_eq!(of("no_net"), 1, "{drc}");
    let dir = tempfile::tempdir().unwrap();
    let r = s.run("pcb.drc.report", json!({"board": 0, "path": dir.path()})).unwrap();
    let rows: Vec<_> = r["rules"].as_array().unwrap().iter().filter(|x| x["rule"] == "Un-Routed Net Constraint").collect();
    assert_eq!(rows.len(), 1, "{r}");
    assert_eq!(rows[0]["count"].as_u64().unwrap(), 1 + of("unrouted"));
    assert!(!std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap().contains("No Net Constraint"));
}

/// The result, the report and the message count the same rules: the enabled rules the check ran,
/// including defaults and every matching rule, not the board's whole rule list.
#[test]
fn the_result_the_report_and_the_checked_rule_count_agree() {
    let mut s = session();
    s.run("rules.set", json!({"board": 0, "kind": "Clearance", "name": "Mains", "values": {"GAP": "3mm"}})).unwrap();
    s.run("pcb.place.room", json!({"board": 0, "name": "Away", "a": ["2mm", "2mm"], "b": ["20mm", "15mm"]})).unwrap();
    let board = &s.project.boards[0];
    let checked = coppercraft_drc::checked_rule_count(board);
    assert!(checked > 0 && checked < board.rules.len(), "{checked} of {} rules", board.rules.len());
    let drc = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    assert_eq!(drc["rules_checked"].as_u64(), Some(checked as u64), "{drc}");
    assert_eq!(drc["rules"].as_array().unwrap().len(), checked);
    assert_eq!(coppercraft_engine::commands::drc_report::checked_count(&drc), checked);
    let dir = std::env::temp_dir().join(format!("cc-rule-count-{}.html", std::process::id()));
    let r = s.run("pcb.drc.report", json!({"board": 0, "path": dir})).unwrap();
    assert_eq!(r["rules_checked"].as_u64(), Some(checked as u64), "{r}");
    let html = std::fs::read_to_string(r["path"].as_str().unwrap()).unwrap();
    assert!(html.contains(&format!("in {checked} rule(s)")), "{html}");
    let _ = std::fs::remove_file(r["path"].as_str().unwrap());
}

/// Waiving or lifting a list is one undo step, and one bad entry changes nothing and says which.
#[test]
fn a_list_of_violations_is_waived_or_lifted_together_in_one_step() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["40mm", "30mm"]})).unwrap();
    for y in ["5mm", "8mm", "11mm"] {
        let y2 = y.replace("mm", ".25mm");
        for (y, net) in [(y, "A"), (y2.as_str(), "B")] {
            s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["5mm", y], ["15mm", y]], "width": "0.2mm", "net": net})).unwrap();
        }
    }
    let before = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    let hits: Vec<_> = before["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "clearance").take(2).cloned().collect();
    assert_eq!(hits.len(), 2, "{before}");
    assert_eq!(s.run("pcb.drc.waive", json!({"board": 0, "violations": hits, "reason": "Same signal"})).unwrap()["waivers"], 2);
    let after = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    assert_eq!(after["waived"].as_array().unwrap().len(), 2, "{after}");
    assert_eq!(after["count"].as_u64().unwrap() + 2, before["count"].as_u64().unwrap());
    s.run("edit.undo", json!({})).unwrap();
    assert!(s.project.boards[0].options.as_ref().is_none_or(|o| o.waivers.is_empty()), "one undo takes both back");

    // A list with one that cannot be waived changes nothing and says which.
    let mut bogus = hits[1].clone();
    bogus["kind"] = json!("pour_out_of_date");
    let e = s.run("pcb.drc.waive", json!({"violation": [hits[0].clone(), bogus], "reason": "Same signal"})).unwrap_err().to_string();
    assert!(e.contains("violation 2") && e.contains("cannot be waived"), "{e}");
    assert!(s.project.boards[0].options.as_ref().is_none_or(|o| o.waivers.is_empty()), "the good one was not waived either");

    s.run("pcb.drc.waive", json!({"violations": hits, "reason": "Same signal"})).unwrap();
    let waived = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap()["waived"].as_array().unwrap().to_vec();
    assert_eq!(waived.len(), 2);
    let mut wrong = waived[1].clone();
    wrong["message"] = json!("Clearance: this one is not waived");
    let e = s.run("pcb.drc.unwaive", json!({"violations": [waived[0].clone(), wrong]})).unwrap_err().to_string();
    assert!(e.contains("violation 2") && e.contains("not waived"), "{e}");
    assert_eq!(s.project.boards[0].options.as_ref().unwrap().waivers.len(), 2, "the waived one stays");
    assert_eq!(s.run("pcb.drc.unwaive", json!({"violations": waived})).unwrap()["removed"], 2);
    assert!(s.project.boards[0].options.as_ref().is_none_or(|o| o.waivers.is_empty()));
}
