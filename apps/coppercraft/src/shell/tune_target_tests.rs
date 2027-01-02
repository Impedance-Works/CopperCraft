//! Where the tuning target comes from: the Properties choice, Manual over a rule, back to From
//! rules on a placed pattern, and a plain refusal when no rule covers the net.

use super::super::tune_suggest::tests::{click_properties, properties_frame};
use super::super::tools::{Click, Tool};
use super::super::{DocKind, Shell};
use super::*;
use super::super::tune_tool::{Mode, Tune};
use coppercraft_engine::Sel;
use coppercraft_model::geom::{mm as nm, pt};
use coppercraft_model::tuning::TargetFrom;
use serde_json::json;

const MM: i64 = 1_000_000;

fn board_shell() -> Shell {
    let mut s = Shell::new(&egui::Context::default(), None);
    s.active = s.docs.iter().position(|d| d.kind == DocKind::Pcb).expect("a board tab");
    s.units_mm = true;
    s
}

fn add_net(s: &mut Shell, name: &str, length_mm: i64, y: i64) {
    let (x0, x1) = (5 * MM, 5 * MM + length_mm * MM);
    for (i, x) in [x0, x1].into_iter().enumerate() {
        s.session.run("pcb.place.pad", json!({"board": 0, "name": format!("{name}{i}"), "at": [x, y], "size": ["0.25mm", "0.25mm"], "shape": "round", "net": name})).unwrap();
    }
    s.session.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[x0, y], [x1, y]], "width": "0.2mm", "net": name})).unwrap();
}

fn add_rule(s: &mut Shell, names: &[&str], tolerance: &str) {
    let scope = names.iter().map(|n| format!("InNet('{n}')")).collect::<Vec<_>>().join(" or ");
    s.session.run("rules.set", json!({"board": 0, "name": "Group", "kind": "MatchedLengths", "scope1": scope, "values": {"TOLERANCE": tolerance}})).unwrap();
}

fn set_mode(s: &mut Shell, mode: Mode) {
    if let Tool::Tune(t) = &mut s.tool {
        **t = Tune { mode, ..t.dropped() };
    }
}

#[test]
fn manual_beats_the_rule_while_placing() {
    let mut s = board_shell();
    add_net(&mut s, "A", 20, 5 * MM);
    add_net(&mut s, "LONG", 24, 15 * MM);
    add_rule(&mut s, &["A", "LONG"], "3mm");
    let b = &s.session.project.boards[0];
    let net = b.net("A").unwrap();
    let default = super::resolve_target(b, net, Mode::Single, None, "", "").unwrap();
    assert_eq!((default.length, default.from), (24 * MM, TargetFrom::Rules), "the default is the rule");
    assert!(s.tune_tool("pcb.route.tune_length"));
    if let Tool::Tune(t) = &mut s.tool {
        t.target_from = Some(TargetFrom::Manual);
        t.target = "26mm".into();
        t.amplitude = "0.6mm".into();
        t.gap = "0.2mm".into();
    }
    let tol = nm(0.5);
    assert!(s.tune_click(pt(6 * MM, 5 * MM), Click::Left, tol), "{:?}", s.messages.last());
    assert!(s.tune_click(pt(24 * MM, 5 * MM), Click::Left, tol), "{:?}", s.messages.last());
    let b = &s.session.project.boards[0];
    let pattern = b.tunings.last().expect("a pattern was placed");
    assert_eq!((pattern.settings.target, pattern.settings.target_from), (Some(26 * MM), TargetFrom::Manual));
    let len = coppercraft_drc::net_length(b, b.net("A").unwrap());
    assert!((len - 26 * MM).abs() <= 1000, "the manual length is reached: {len} ({:?})", s.messages.last());
}

#[test]
fn from_rules_on_a_placed_pattern_gives_the_rule_length_again() {
    let mut s = board_shell();
    add_net(&mut s, "A", 20, 5 * MM);
    add_net(&mut s, "LONG", 24, 15 * MM);
    add_rule(&mut s, &["A", "LONG"], "3mm");
    let r = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "A", "target": "26mm", "amplitude": "1mm", "spacing": "0.2mm"})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.rebuild_docs();
    let member = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].members[0].0;
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: member }]})).unwrap();
    let ctx = egui::Context::default();
    let seen = properties_frame(&ctx, &mut s, vec![]);
    assert!(seen.iter().any(|t| t.0 == "Target from"), "the Target from row is offered: {seen:?}");
    click_properties(&ctx, &mut s, "From rules");
    properties_frame(&ctx, &mut s, vec![]);
    let b = &s.session.project.boards[0];
    let t = b.tuning(Id(id)).unwrap();
    assert_eq!((t.settings.target, t.settings.target_from), (Some(24 * MM), TargetFrom::Rules), "{:?}", s.messages.last());
    let len = coppercraft_drc::net_length(b, b.net("A").unwrap());
    assert!((len - 24 * MM).abs() <= 1000, "the rule length is reached: {len} ({:?})", s.messages.last());
}

#[test]
fn from_rules_without_a_rule_refuses_with_words() {
    let mut s = board_shell();
    add_net(&mut s, "D+", 19, 5 * MM);
    add_net(&mut s, "D-", 20, 5 * MM + 600_000);
    s.session.run("pcb.diff_pair.set", json!({"board": 0, "name": "D", "positive": "D+", "negative": "D-"})).unwrap();
    assert!(s.tune_tool("pcb.route.tune_length"));
    if let Tool::Tune(t) = &mut s.tool {
        t.amplitude = "0.6mm".into();
        t.gap = "0.2mm".into();
    }
    let tol = nm(0.5);
    assert!(s.tune_click(pt(6 * MM, 5 * MM), Click::Left, tol), "{:?}", s.messages.last());
    {
        let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
        let start = t.start.as_ref().expect("a single net of a pair takes its partner by default");
        assert_eq!((start.from, start.target), (TargetFrom::Net, 20 * MM));
    }
    set_mode(&mut s, Mode::Single);
    if let Tool::Tune(t) = &mut s.tool {
        t.target_from = Some(TargetFrom::Rules);
        t.start = None;
        t.refused = None;
    }
    let before = (*s.session.project.boards[0]).clone();
    assert!(s.tune_click(pt(6 * MM, 5 * MM), Click::Left, tol));
    let Tool::Tune(t) = &s.tool else { panic!("tuning tool") };
    assert!(t.start.is_none(), "no run starts without a rule");
    let why = t.refused.clone().expect("the refusal is shown");
    assert!(why.contains("no MatchedLengths rule") && why.contains("D+"), "{why}");
    assert_eq!(*s.session.project.boards[0], before, "nothing was placed");
}

#[test]
fn from_net_uses_the_other_nets_routed_length() {
    let mut s = board_shell();
    add_net(&mut s, "A", 20, 5 * MM);
    add_net(&mut s, "B", 22, 15 * MM);
    assert!(s.tune_tool("pcb.route.tune_length"));
    if let Tool::Tune(t) = &mut s.tool {
        t.target_from = Some(TargetFrom::Net);
        t.match_to = "B".into();
        t.amplitude = "0.6mm".into();
        t.gap = "0.2mm".into();
    }
    let tol = nm(0.5);
    assert!(s.tune_click(pt(6 * MM, 5 * MM), Click::Left, tol), "{:?}", s.messages.last());
    assert!(s.tune_click(pt(11 * MM, 5 * MM), Click::Left, tol), "{:?}", s.messages.last());
    let b = &s.session.project.boards[0];
    let pattern = b.tunings.last().expect("a pattern was placed");
    assert_eq!((pattern.settings.target, pattern.settings.target_from), (Some(22 * MM), TargetFrom::Net));
    let len = coppercraft_drc::net_length(b, b.net("A").unwrap());
    assert!((len - 22 * MM).abs() <= 1000, "the other net's length is reached: {len} ({:?})", s.messages.last());
}

#[test]
fn from_net_on_a_placed_pattern_waits_for_the_net_and_then_names_it() {
    let mut s = board_shell();
    add_net(&mut s, "A", 20, 5 * MM);
    add_net(&mut s, "B", 22, 15 * MM);
    // As long as B: only the net that was picked may be named.
    add_net(&mut s, "ALSO22", 22, 25 * MM);
    let r = s.session.run("pcb.route.tune_length", json!({"board": 0, "net": "A", "target": "24mm", "amplitude": "1mm", "spacing": "0.2mm"})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.rebuild_docs();
    let member = s.session.project.boards[0].tuning(Id(id)).unwrap().lanes[0].members[0].0;
    s.session.run("edit.select", json!({"items": [Sel::Board { board: 0, id: member }]})).unwrap();
    let ctx = egui::Context::default();
    let before = s.session.project.boards[0].clone();
    click_properties(&ctx, &mut s, "From net");
    let seen = properties_frame(&ctx, &mut s, vec![]);
    assert!(seen.iter().any(|t| t.0 == "Choose a net"), "it asks for the net: {seen:?}");
    assert_eq!(s.session.project.boards[0], before, "nothing changes before a net is picked");
    assert!(s.tune.refused.is_none(), "choosing the source alone is not refused");
    let mut edit = s.tune.picked.take().expect("the choice is kept").edit;
    edit.set_match_to(Some("B".into()), Some(&s.session.project.boards[0]));
    s.tune_keep_edit(&edit);
    let seen = properties_frame(&ctx, &mut s, vec![]);
    let t = s.session.project.boards[0].tuning(Id(id)).unwrap();
    assert_eq!((t.settings.target, t.settings.target_from), (Some(22 * MM), TargetFrom::Net), "{:?}", s.messages.last());
    assert!(seen.iter().any(|t| t.0 == "B"), "the picked net is named: {seen:?}");
    assert!(!seen.iter().any(|t| t.0.contains("ALSO22")), "{seen:?}");
}
