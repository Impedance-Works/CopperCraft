//! Component Clearance in 3D: pcb.drc checks the bodies the 3D view shows against each other and
//! the board edge. The example boards stay clean; parts pushed together or over the edge do not.

use coppercraft_engine::Session;
use coppercraft_model::Param;
use coppercraft_model::geom::{BoardPlacement, mm, pt};
use coppercraft_model::pcb::{self, Component, Item, Layer};
use coppercraft_model::rules::{Rule, RuleKind};
use serde_json::{Value, json};

fn built(script: &str) -> Session {
    let steps: Value = serde_json::from_str(script).unwrap();
    let steps = steps.as_array().unwrap();
    let end = steps.iter().position(|c| c["command"] == "project.save").unwrap_or(steps.len());
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(steps[..end].to_vec())).unwrap();
    s
}

fn bodies(s: &mut Session) -> Vec<(String, String)> {
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    drc["violations"].as_array().unwrap().iter().filter(|v| v["message"].as_str().unwrap_or("").contains("3D bod")).map(|v| (v["kind"].as_str().unwrap_or("").to_string(), v["message"].as_str().unwrap().to_string())).collect()
}

#[test]
fn the_example_boards_have_no_body_clashes() {
    for script in [include_str!("../../../examples/usb_led_board.json"), include_str!("../../../examples/usb-4layer/design.json")] {
        let mut s = built(script);
        assert_eq!(bodies(&mut s), vec![]);
    }
}

#[test]
fn bodies_that_clash_are_reported_once() {
    let mut s = built(include_str!("../../../examples/usb_led_board.json"));
    let at = |s: &Session, d: &str| s.project.boards[0].components.iter().find(|c| c.designator == d).unwrap().placement.at;
    // R2 on the bottom under the middle of the tact switch, between its legs: nothing touches.
    let sw = s.project.boards[0].components.iter().find(|c| c.designator == "SW1").unwrap();
    let leg = sw.footprint.items.iter().find_map(|i| match &i.kind {
        coppercraft_model::pcb::Kind::Pad(p) if p.hole.is_some() => Some(sw.placement.xf().apply(p.at)),
        _ => None,
    }).unwrap();
    let mid = at(&s, "SW1");
    s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": [mid.x, mid.y], "rotation": 0, "bottom": true})).unwrap();
    assert_eq!(bodies(&mut s), vec![]);
    // Under one of its legs: no courtyard check sees it (they are on opposite sides), but the
    // leg pokes through the board into R2's body.
    s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": [leg.x, leg.y], "rotation": 0, "bottom": true})).unwrap();
    let found = bodies(&mut s);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "component_clearance");
    assert!(found[0].1.contains("SW1") && found[0].1.contains("R2"), "{}", found[0].1);
    // R2 back on top, half on R1: the courtyard check reports that pair, and the bodies are not
    // reported again.
    let r1 = at(&s, "R1");
    s.run("pcb.component.place", json!({"board": 0, "designator": "R2", "at": [r1.x + 600_000, r1.y], "rotation": 0, "bottom": false})).unwrap();
    assert_eq!(bodies(&mut s), vec![]);
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let pairs = drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "component_clearance").count();
    assert_eq!(pairs, 1, "{drc:#}");
}

/// A part at `x` mm with 1 mm round pads at `pads` (mm from its middle), through holes or not.
fn part(s: &mut Session, designator: &str, x: f64, pads: &[(f64, f64)], drilled: bool) -> Component {
    let items = pads.iter().map(|p| {
        let hole = drilled.then_some(pcb::Hole { diameter: mm(0.5), slot: None, plated: true });
        let layer = if drilled { Layer::MultiLayer } else { Layer::Copper(0) };
        let pad = pcb::Pad { name: "1".into(), at: pt(mm(p.0), mm(p.1)), angle: 0.0, layer, shape: pcb::PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole, net: None };
        Item { id: s.project.new_id(), origin: None, net: None, kind: pcb::Kind::Pad(pad) }
    }).collect();
    let placement = BoardPlacement { at: pt(mm(x), mm(25.0)), rotation: 0.0, mirror: false };
    let footprint = pcb::Footprint { name: "X".into(), items, ..Default::default() };
    Component { part: String::new(), id: s.project.new_id(), origin: None, designator: designator.into(), placement, footprint, params: vec![], unique_id: String::new(), locked: false }
}

fn height(mut c: Component, h: &str) -> Component {
    c.params.push(Param { name: pcb::COMPONENT_HEIGHT.into(), value: h.into() });
    c
}

/// With a 1 mm tall square body, 1 mm wide, `x` mm from its middle.
fn body(mut c: Component, x: f64) -> Component {
    let outline = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|p| pt(mm(x + p.0), mm(p.1))).to_vec();
    c.footprint.bodies.push(pcb::Body { height: mm(1.0), ..pcb::Body::for_model(outline, None) });
    c
}

/// What pcb.drc says of these parts under a rule that tests 3D bodies, or one that does not.
fn said(s: Session, parts: Vec<Component>, by_body: bool) -> Vec<(String, String, String)> {
    said_in(s, parts, by_body, "All")
}

/// [`said`], with the rule for the parts of one scope against all others.
fn said_in(mut s: Session, parts: Vec<Component>, by_body: bool, scope: &str) -> Vec<(String, String, String)> {
    let mut rule = Rule::new(RuleKind::ComponentClearance, "Bodies", 1);
    rule.set("GAP", "0.01mm");
    rule.set("VERTICALGAP", "10mil");
    rule.set("COLLISIONCHECKMODE", if by_body { "3" } else { "0" });
    rule.set("SCOPE1EXPRESSION", scope);
    let b = &mut s.project.boards[0];
    b.rules = vec![rule];
    b.components = parts.into_iter().map(Into::into).collect();
    let drc = s.run("pcb.drc", json!({"board": 0})).unwrap();
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    drc["violations"].as_array().unwrap().iter().filter(|v| v["kind"] == "component_clearance" || v["kind"] == "unchecked_part").map(|v| (text(v, "kind"), text(v, "severity"), text(v, "message"))).collect()
}

fn board() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    s
}

#[test]
fn the_leads_of_a_part_with_only_a_height_are_still_checked_under_the_board() {
    for h in ["0mil", "100mil"] {
        for (x, clash) in [(27.0, true), (25.0, false)] {
            let mut s = board();
            let u1 = height(part(&mut s, "U1", 25.0, &[(-2.0, 0.0), (2.0, 0.0)], true), h);
            let mut u2 = body(part(&mut s, "U2", x, &[], false), 0.0);
            u2.placement.mirror = true;
            let found: Vec<_> = said(s, vec![u1, u2], true).into_iter().filter(|v| v.0 == "component_clearance").collect();
            assert_eq!(found.len(), usize::from(clash), "{h} at {x}: {found:?}");
            assert!(found.iter().all(|v| v.2.contains("U1") && v.2.contains("U2")), "{found:?}");
        }
    }
}

#[test]
fn a_body_overhang_finding_is_waived_like_any_other() {
    let mut s = board();
    s.run("pcb.outline.rect", json!({"board": 0, "a": [0, 0], "b": ["30mm", "30mm"]})).unwrap();
    let c = body(part(&mut s, "U1", 30.0, &[], false), 0.0);
    s.project.boards[0].components = vec![c.into()];
    let drc = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    let hit = drc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "component_off_board" && v["message"].as_str().is_some_and(|m| m.contains("3D body of U1"))).expect("a body overhang").clone();
    s.run("pcb.drc.waive", json!({"board": 0, "violation": hit, "reason": "Edge module"})).unwrap();
    let after = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    assert!(after["violations"].as_array().unwrap().iter().all(|v| v["kind"] != "component_off_board"), "{after:#}");
    assert!(after["waived"].as_array().unwrap().iter().any(|v| v["kind"] == "component_off_board" && v["reason"] == "Edge module"), "{after:#}");
}

#[test]
fn parts_that_cannot_be_judged_by_their_bodies_get_one_warning() {
    let run = |by_body| {
        let mut s = board();
        let pad = [(0.0, 0.0)];
        // Two flat parts and one whose body is 20 mm away from it, all on a part with a body.
        let parts = vec![
            height(part(&mut s, "FID1", 25.0, &pad, false), "0mil"),
            height(part(&mut s, "FID2", 25.2, &pad, false), "0mil"),
            body(part(&mut s, "J1", 25.4, &pad, false), 20.0),
            body(part(&mut s, "U1", 25.0, &pad, false), 0.0),
        ];
        said(s, parts, by_body)
    };
    let found = run(true);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].0.as_str(), found[0].1.as_str()), ("unchecked_part", "warning"));
    assert!(["not checked for 3 parts", "FID1", "FID2", "J1"].iter().all(|w| found[0].2.contains(w)) && !found[0].2.contains("U1"), "{found:?}");
    // Courtyards judge every part of another rule.
    let found = run(false);
    assert!(found.len() == 6 && found.iter().all(|v| v.0 == "component_clearance"), "{found:?}");
}

#[test]
fn parts_with_a_height_and_no_body_are_said_to_be_judged_by_a_box() {
    let drc = |mode: &str, scope: &str, gap: &str| {
        let mut s = board();
        let pad = [(0.0, 0.0)];
        let mut rule = Rule::new(RuleKind::ComponentClearance, "Bodies", 1);
        rule.set("GAP", gap);
        rule.set("COLLISIONCHECKMODE", mode);
        rule.set("SCOPE1EXPRESSION", scope);
        rule.set("SCOPE2EXPRESSION", scope);
        // Far apart: one with only a height, one with a body, and a flat one.
        let parts = [height(part(&mut s, "C1", 10.0, &pad, false), "100mil"), body(part(&mut s, "U1", 25.0, &pad, false), 0.0), height(part(&mut s, "FID1", 40.0, &pad, false), "0mil")];
        let b = &mut s.project.boards[0];
        b.rules = vec![rule];
        b.components = parts.map(Into::into).to_vec();
        s.run("pcb.drc", json!({"board": 0})).unwrap()
    };
    let r = drc("3", "All", "0.01mm");
    assert_eq!(r["judged_by_box"]["count"], 1, "{r:#}");
    assert_eq!(r["judged_by_box"]["parts"], json!(["C1"]));
    assert!(r["judged_by_box"]["message"].as_str().unwrap().contains("3D body"));
    assert!(!r["violations"].to_string().contains("C1"), "it is not a violation: {r:#}");
    // Not where the rule tests courtyards, tests other parts, or is turned off by its gap.
    for (mode, scope, gap) in [("0", "All", "0.01mm"), ("3", "InComponent('U1')", "0.01mm"), ("3", "All", "-1mm")] {
        assert!(drc(mode, scope, gap)["judged_by_box"].is_null(), "{mode} {scope} {gap}");
    }
}

#[test]
fn a_part_that_cannot_be_judged_is_named_whichever_side_of_the_rule_it_is_on() {
    let run = |x| {
        let mut s = board();
        let pad = [(0.0, 0.0)];
        let parts = vec![body(part(&mut s, "U1", 25.0, &pad, false), 0.0), height(part(&mut s, "U2", x, &pad, false), "0mil")];
        said_in(s, parts, true, "InComponent('U1')")
    };
    let found = run(25.2);
    assert!(found.len() == 1 && found[0].0 == "unchecked_part" && found[0].2.contains("U2") && !found[0].2.contains("U1"), "{found:?}");
    // Nothing near it went unchecked.
    assert!(run(35.0).is_empty(), "{:?}", run(35.0));
}

/// Models whose precise mesh is a 1 mm cube, counted by file; `fast` also gives rough cubes
/// without reading precisely, while slow rough reads the precise mesh instead.
struct CountModels {
    fast: bool,
    meshed: std::cell::RefCell<Vec<String>>,
}

impl CountModels {
    fn path(m: &coppercraft_3d::ModelRef) -> String {
        match m {
            coppercraft_3d::ModelRef::Path(p) => p.clone(),
            coppercraft_3d::ModelRef::Embedded(id) => format!("id{}", id.0),
        }
    }
    fn cube(path: &str) -> std::sync::Arc<coppercraft_3d::Mesh> {
        let z = if path == "high.step" { 100.0 } else { 0.0 };
        let mut b = coppercraft_3d::geo::Builder::default();
        b.cuboid(coppercraft_3d::Vec3::new(0.0, 0.0, z), coppercraft_3d::Vec3::new(1.0, 1.0, z + 1.0));
        std::sync::Arc::new(b.mesh)
    }
}

impl coppercraft_3d::Models for CountModels {
    fn mesh(&self, m: &coppercraft_3d::ModelRef) -> Option<std::sync::Arc<coppercraft_3d::Mesh>> {
        let p = Self::path(m);
        self.meshed.borrow_mut().push(p.clone());
        Some(Self::cube(&p))
    }
    fn rough(&self, m: &coppercraft_3d::ModelRef) -> Option<std::sync::Arc<coppercraft_3d::Mesh>> {
        let p = Self::path(m);
        if self.fast { Some(Self::cube(&p)) } else { self.mesh(m) }
    }
}

fn model_part(s: &mut Session, designator: &str, x: f64, file: &str) -> Component {
    let mut c = part(s, designator, x, &[(0.0, 0.0)], false);
    c.footprint.bodies = vec![pcb::Body { file: file.into(), height: mm(1.0), ..pcb::Body::for_model(vec![], None) }];
    c
}

fn body_violations(b: &pcb::Board, models: &dyn coppercraft_3d::Models) -> Vec<coppercraft_drc::Violation> {
    use coppercraft_3d::clearance::{Exact, SlabKind, slabs};
    use coppercraft_drc::{BodyKind, BodyShape, body_clearance};
    let slab_kind = |k: SlabKind| match k {
        SlabKind::Body => BodyKind::Body,
        SlabKind::MadeUp => BodyKind::MadeUp,
        SlabKind::Leads => BodyKind::Leads,
        SlabKind::Box => BodyKind::Box,
    };
    let bodies: Vec<BodyShape> = slabs(b, models).into_iter().map(|x| BodyShape { component: x.component, hull: x.hull, z: x.z, kind: slab_kind(x.kind) }).collect();
    let exact = Exact::new(b, models);
    let which = |(c, k): (usize, BodyKind)| (c, match k {
        BodyKind::Body => SlabKind::Body,
        BodyKind::MadeUp => SlabKind::MadeUp,
        BodyKind::Leads => SlabKind::Leads,
        BodyKind::Box => SlabKind::Box,
    });
    let mut found = vec![];
    body_clearance(b, &bodies, &|i, j, reach, up| exact.distance(which(i), which(j), reach, up), &mut found);
    found
}

#[test]
fn far_bodies_are_not_meshed_precisely_and_the_same_violations_are_found() {
    let mut s = board();
    let mut rule = Rule::new(RuleKind::ComponentClearance, "Bodies", 1);
    rule.set("GAP", "0.01mm");
    rule.set("VERTICALGAP", "10mil");
    rule.set("COLLISIONCHECKMODE", "3");
    let parts = vec![
        model_part(&mut s, "U1", 25.0, "u1.step"),
        model_part(&mut s, "U2", 25.0, "u2.step"),
        model_part(&mut s, "U3", 45.0, "far.step"),
        model_part(&mut s, "U4", 25.0, "high.step"),
    ];
    let b: &mut pcb::Board = &mut s.project.boards[0];
    b.rules = vec![rule];
    b.components = parts.into_iter().map(Into::into).collect();

    let fast = CountModels { fast: true, meshed: Default::default() };
    let found = body_violations(b, &fast);
    let meshed = fast.meshed.borrow();
    assert!(meshed.iter().any(|m| m == "u1.step") && meshed.iter().any(|m| m == "u2.step"), "{meshed:?}");
    assert!(meshed.iter().all(|m| m != "far.step"), "a body far from everything was meshed precisely: {meshed:?}");
    assert!(meshed.iter().all(|m| m != "high.step"), "a body far above everything was meshed precisely: {meshed:?}");

    let precise = CountModels { fast: false, meshed: Default::default() };
    let same = body_violations(b, &precise);
    let said = |v: &[coppercraft_drc::Violation]| v.iter().map(|v| (v.kind, v.message.clone(), v.at)).collect::<Vec<_>>();
    assert_eq!(said(&found), said(&same));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, coppercraft_drc::Kind::ComponentClearance);
    assert!(found[0].message.contains("U1") && found[0].message.contains("U2"), "{}", found[0].message);
}
