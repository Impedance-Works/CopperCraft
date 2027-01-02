//! pcb.route.diff_pair: USB D+/D- from a connector to a chip, side by side at the rule gap, DRC
//! clean, with the length mismatch in the result and in design.check.

use coppercraft_engine::Session;
use coppercraft_model::geom::{BoardPlacement, Point, mm, pt};
use coppercraft_model::pcb::{Component, Edge, Footprint, Item, Kind, Layer, Net, NetId, Pad, PadShape};
use coppercraft_model::rules::RuleSet;
use serde_json::{Value, json};

pub(crate) fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

const NETS: [&str; 4] = ["D+", "D-", "GND", "CC"];

fn net(n: &str) -> NetId {
    NetId(NETS.iter().position(|x| *x == n).unwrap() as u32)
}

/// A part at `at` with SMD pads (name, local centre, net), each `size` mm.
pub(crate) fn part(s: &mut Session, des: &str, at: Point, size: (f64, f64), pads: &[(&str, Point, &str)]) {
    let cid = s.project.new_id();
    let items = pads
        .iter()
        .map(|(name, c, n)| {
            let pad = Pad { name: (*name).into(), at: *c, angle: 0.0, layer: Layer::Copper(0), shape: PadShape::Rect, size: p(size.0, size.1), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(net(n)) };
            Item { id: s.project.new_id(), origin: None, net: Some(net(n)), kind: Kind::Pad(pad) }
        })
        .collect();
    let footprint = Footprint { name: des.into(), description: String::new(), items, bodies: vec![] };
    s.project.boards[0].components.push(Component { part: Default::default(), id: cid, origin: None, designator: des.into(), placement: BoardPlacement { at, rotation: 0.0, mirror: false }, footprint, params: vec![], unique_id: String::new(), locked: false }.into());
}

/// A 30 x 20 mm board: a USB-C-like J1 on the left (CC, D+, D-, GND at 0.5 mm pitch facing right)
/// and U1 on the right (GND, D+, D-, GND facing left), with a GND pad in between. Rules for
/// 0.5 mm pitch: 0.15 mm clearance, pair at 10 mil wide with a 0.15 mm gap.
pub(crate) fn session() -> Session {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "T"})).unwrap();
    let b = &mut s.project.boards[0];
    let c = [p(0.0, 0.0), p(30.0, 0.0), p(30.0, 20.0), p(0.0, 20.0)];
    b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    b.nets = NETS.iter().map(|n| Net { name: (*n).into() }).collect();
    b.rules = RuleSet::starter().rules;
    s.run("rules.set", json!({"name": "Clearance", "values": {"GAP": "0.15mm", "GENERICCLEARANCE": "0.15mm"}})).unwrap();
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"MINLIMIT": "0.15mm", "MOSTFREQGAP": "0.15mm", "MAXLIMIT": "0.15mm"}})).unwrap();
    let row = |x: f64, nets: [&'static str; 4]| -> Vec<(&'static str, Point, &'static str)> { ["1", "2", "3", "4"].iter().zip(nets).enumerate().map(|(i, (n, net))| (*n, p(x, -0.75 + 0.5 * i as f64), net)).collect() };
    part(&mut s, "J1", p(3.0, 10.0), (1.0, 0.3), &row(1.0, ["CC", "D+", "D-", "GND"]));
    part(&mut s, "U1", p(26.0, 10.0), (1.0, 0.3), &row(-2.0, ["GND", "D+", "D-", "GND"]));
    s
}

/// As [`session`], with U1 above the right half of the board, its pads facing down: the pair
/// turns a corner, so the outside track is longer.
pub(crate) fn corner_session() -> Session {
    let mut s = session();
    s.project.boards[0].components.retain(|c| c.designator != "U1");
    let col = |nets: [&'static str; 4]| -> Vec<(&'static str, Point, &'static str)> { ["1", "2", "3", "4"].iter().zip(nets).enumerate().map(|(i, (n, net))| (*n, p(-0.75 + 0.5 * i as f64, -2.0), net)).collect() };
    part(&mut s, "U1", p(20.0, 17.0), (0.3, 1.0), &col(["GND", "D-", "D+", "GND"]));
    s
}

fn assert_clean(s: &Session) {
    let v = coppercraft_drc::check(&s.project.boards[0]);
    // The router does not tune lengths yet: the pair's MatchedLengths mismatch is reported (and
    // checked here) through the route result and design.check, not held against the route.
    let real: Vec<&String> = v.iter().filter(|v| !matches!(v.kind, coppercraft_drc::Kind::Unrouted | coppercraft_drc::Kind::MatchedLength)).map(|v| &v.message).collect();
    assert!(real.is_empty(), "DRC: {real:#?}");
}

fn track_widths(s: &Session) -> Vec<i64> {
    s.project.boards[0].items.iter().filter_map(|i| if let Kind::Track { width, .. } = i.kind { Some(width) } else { None }).collect()
}

pub(crate) fn routed(s: &Session, n: &str) -> bool {
    let b = &s.project.boards[0];
    !coppercraft_drc::check(b).iter().any(|v| v.kind == coppercraft_drc::Kind::Unrouted && v.message.contains(&format!("net {n}:")))
}

#[test]
fn routes_usb_pair_around_a_pad_with_rule_width_and_gap() {
    let mut s = session();
    part(&mut s, "R1", p(14.0, 10.0), (2.0, 2.0), &[("1", p(0.0, 0.0), "GND")]);
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap();
    assert_eq!(r["pair"], "D", "{r}");
    assert_eq!(r["width"], mm(0.254), "{r}");
    assert_eq!(r["gap"], mm(0.15), "{r}");
    assert!(r["ids"].as_array().unwrap().len() >= 6, "{r}");
    assert!(track_widths(&s).iter().all(|w| *w == mm(0.254)));
    let (lp, ln) = (r["lengths"]["D+"].as_i64().unwrap(), r["lengths"]["D-"].as_i64().unwrap());
    assert!(lp > mm(20.0) && ln > mm(20.0), "{r}");
    assert_eq!(r["mismatch"].as_i64().unwrap(), (lp - ln).abs());
    // Going around R1 bends both ways, so the two sides come out the same length.
    assert_eq!(r["mismatch"], 0, "{r}");
    assert_eq!(r["tolerance"], Value::Null);
    assert!(routed(&s, "D+") && routed(&s, "D-"), "pair still unrouted");
    assert_clean(&s);
    // One undo step takes it all back.
    s.run("edit.undo", json!({})).unwrap();
    assert!(track_widths(&s).is_empty());
}

/// design.check's diff_pair_geometry warnings.
fn geometry(s: &mut Session) -> Vec<String> {
    let c = s.run("design.check", json!({})).unwrap();
    let g = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "diff_pair_geometry").cloned().unwrap();
    assert_eq!(g["blocking"], false, "{g}");
    g["details"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect()
}

/// A pair routed off the DiffPairsRouting width and gap, or changing layer through one via, is
/// warned about in design.check; one routed by the rule is not.
#[test]
fn design_check_warns_about_pair_width_gap_and_lone_vias() {
    let mut s = corner_session();
    s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1", "pair": "D"})).unwrap();
    assert_eq!(geometry(&mut s), Vec::<String>::new());
    s.run("edit.undo", json!({})).unwrap();
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"MAXUNCOUPLEDLENGTH": "1mm"}})).unwrap();
    s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1", "pair": "D", "width": "0.3mm", "gap": "0.25mm"})).unwrap();
    let g = geometry(&mut s);
    assert!(g.iter().any(|x| x.starts_with("D+ has") && x.contains("0.300 mm track") && x.contains("asks")), "{g:?}");
    assert!(g.iter().any(|x| x.contains("D+/D- run") && x.contains("0.250 mm gap") && x.contains("asks 0.150 mm")), "{g:?}");
    // Wider than the gap is uncoupled length, as in Altium: within MaxUncoupledLength it passes.
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"MAXUNCOUPLEDLENGTH": "100mm"}})).unwrap();
    assert!(!geometry(&mut s).iter().any(|x| x.contains("gap")), "{:?}", geometry(&mut s));
    s.run("pcb.place.via", json!({"board": 0, "at": ["12mm", "2mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "D+"})).unwrap();
    let g = geometry(&mut s);
    assert!(g.iter().any(|x| x.starts_with("D+ changes layer at (12.00, 2.00) mm") && x.contains("no D- via")), "{g:?}");
    // A D- via beside it makes a via pair.
    s.run("pcb.place.via", json!({"board": 0, "at": ["12.8mm", "2mm"], "diameter": "0.6mm", "hole": "0.3mm", "net": "D-"})).unwrap();
    assert!(!geometry(&mut s).iter().any(|x| x.contains("changes layer")));
}

#[test]
fn design_check_reports_the_mismatch_against_matched_lengths() {
    let mut s = corner_session();
    s.run("rules.set", json!({"name": "USB lengths", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": {"TOLERANCE": "0.001mm"}})).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1", "pair": "D"})).unwrap();
    assert_eq!(r["tolerance"], mm(0.001), "{r}");
    assert_eq!(r["matched"], false, "{r}");
    assert!(r["mismatch"].as_i64().unwrap() > mm(0.1), "{r}");
    assert_clean(&s);
    let c = s.run("design.check", json!({})).unwrap();
    let pairs = c["diff_pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 1, "{c}");
    assert_eq!(pairs[0]["mismatch"], r["mismatch"]);
    let ml = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "matched_lengths").unwrap();
    assert_eq!(ml["ok"], false, "{ml}");
    assert!(ml["details"][0].as_str().unwrap().contains("MatchedLengths"), "{ml}");
    // A looser tolerance passes.
    s.run("rules.set", json!({"name": "USB lengths", "values": {"TOLERANCE": "5mm"}})).unwrap();
    let c = s.run("design.check", json!({})).unwrap();
    let ml = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "matched_lengths").unwrap();
    assert_eq!(ml["ok"], true, "{ml}");
    assert_eq!(c["diff_pairs"][0]["matched"], true);
}

/// A MatchedLengths rule whose scope CopperCraft cannot evaluate is named by design.check and by
/// the length tuning commands, with its reason and what to do next.
#[test]
fn design_check_and_tuning_name_a_length_rule_they_cannot_check() {
    let mut s = corner_session();
    s.run("rules.set", json!({"name": "USB lengths", "kind": "MatchedLengths", "scope1": "InxSignalClass('Fast')", "values": {"TOLERANCE": "0.001mm"}})).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap();
    assert!(r["mismatch"].as_i64().unwrap() > mm(0.1), "{r}");
    let drc = s.run("pcb.drc", json!({"board": 0, "limit": 0})).unwrap();
    let warning = drc["violations"].as_array().unwrap().iter().find(|v| v["kind"] == "unchecked_scope").expect("unchecked scope warning");
    assert!(warning["message"].as_str().unwrap().contains("MatchedLengths (USB lengths)") && warning["message"].as_str().unwrap().contains("InxSignalClass"), "{warning}");
    let c = s.run("design.check", json!({})).unwrap();
    let ml = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "matched_lengths").unwrap();
    assert_eq!(ml["ok"], true, "the rule was not checked, so no mismatch is claimed: {ml}");
    let drc_check = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "drc").unwrap();
    assert_eq!(drc_check["ok"], true, "the unchecked rule is named by unchecked_lengths, not as a blocking DRC error: {drc_check}");
    let check = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "unchecked_lengths").unwrap();
    assert_eq!(check["blocking"], false, "{check}");
    let said = check["details"][0].as_str().unwrap();
    assert!(said.contains("MatchedLengths (USB lengths)") && said.contains("InxSignalClass") && said.contains("could not be checked") && said.contains("rules.set"), "{said}");
    let t = s.run("pcb.route.tune_length", json!({"pair": "D", "style": "accordion"})).unwrap();
    let notes = t["unchecked_lengths"].as_array().unwrap();
    assert!(notes.iter().any(|x| x.as_str().unwrap().contains("MatchedLengths (USB lengths)") && x.as_str().unwrap().contains("InxSignalClass")), "{t}");
    let e = s.run("pcb.tuning.suggest", json!({"mode": "inter", "rule": "USB lengths"})).unwrap_err().to_string();
    assert!(e.contains("USB lengths") && e.contains("could not be checked") && e.contains("rules.set"), "{e}");
}

#[test]
fn straight_pair_is_matched_and_takes_pads_too() {
    let mut s = session();
    let r = s.run("pcb.route.diff_pair", json!({"from": ["J1.2", "J1.3"], "to": ["U1.2", "U1.3"]})).unwrap();
    assert_eq!(r["mismatch"], 0, "{r}");
    assert_clean(&s);
}

#[test]
fn refusals_name_the_problem_and_change_nothing() {
    let mut s = session();
    let before = s.project.clone();
    // Wrong pad for the net.
    let e = s.run("pcb.route.diff_pair", json!({"from": ["J1.1", "J1.3"], "to": "U1", "nets": ["D+", "D-"]})).unwrap_err().to_string();
    assert!(e.contains("J1.1") && e.contains("CC"), "{e}");
    // The pair would have to cross: swap U1's D+ and D-.
    let b = &mut s.project.boards[0];
    let u1 = b.components.iter_mut().find(|c| c.designator == "U1").unwrap();
    for i in &mut u1.footprint.items {
        if let Kind::Pad(pad) = &mut i.kind {
            pad.net = match pad.name.as_str() {
                "2" => Some(net("D-")),
                "3" => Some(net("D+")),
                _ => pad.net,
            };
            i.net = pad.net;
        }
    }
    let before2 = s.project.clone();
    let e = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap_err().to_string();
    assert!(e.contains("cross"), "{e}");
    assert_eq!(s.project, before2);
    // A wall of GND across the board blocks it, and the error names it.
    let mut s = session();
    part(&mut s, "W1", p(14.0, 10.0), (1.0, 19.6), &[("1", p(0.0, 0.0), "GND")]);
    let e = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap_err().to_string();
    assert!(e.contains("Pad W1-1"), "{e}");
    let _ = before;
}

#[test]
fn a_half_routed_pair_is_finished_at_the_width_and_gap_it_has() {
    let mut s = session();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": [["12mm", "10mm"]], "pair": "D"})).unwrap();
    let end = r["ends"][0].clone();
    let width = track_widths(&s)[0];
    // The rule now asks for a wider gap than the tracks already there have.
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"MINLIMIT": "0.2mm", "MOSTFREQGAP": "0.2mm", "MAXLIMIT": "0.2mm"}})).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": end, "to_points": ["U1"], "pair": "D"})).unwrap();
    assert_eq!(r["finished"], true, "{r}");
    assert!(track_widths(&s).iter().all(|w| *w == width), "{:?}", track_widths(&s));
    assert!(r["warnings"].to_string().contains("the gap must be at least"), "{r}");
    assert!(routed(&s, "D+") && routed(&s, "D-"));
}

#[test]
fn pairs_are_found_from_net_names() {
    let mut s = session();
    let b = &mut s.project.boards[0];
    b.nets.extend(["USB_P", "USB_N", "ETH_TXP", "ETH_TXN", "VBUS"].iter().map(|n| Net { name: (*n).into() }));
    let names: Vec<String> = coppercraft_route::pairs(b).into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["D", "USB", "ETH_TX"]);
}

#[test]
fn tuning_the_shorter_side_matches_the_pair() {
    let mut s = corner_session();
    s.run("rules.set", json!({"name": "USB lengths", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": {"TOLERANCE": "0.01mm"}})).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap();
    assert_eq!(r["matched"], false, "{r}");
    let t = s.run("pcb.route.tune_length", json!({"pair": "D", "style": "accordion"})).unwrap();
    assert_eq!(t["pair"]["matched"], true, "{t}");
    assert!(t["tuned"][0]["bumps"].as_u64().unwrap() >= 1, "{t}");
    assert_clean(&s);
    // The bumps are uncoupled length within the rule's allowance, not a run at the wrong gap.
    assert_eq!(geometry(&mut s), Vec::<String>::new());
    let c = s.run("design.check", json!({})).unwrap();
    let ml = c["checks"].as_array().unwrap().iter().find(|x| x["name"] == "matched_lengths").unwrap();
    assert_eq!(ml["ok"], true, "{ml}");
    // One undo step puts the straight track back.
    s.run("edit.undo", json!({})).unwrap();
    let c = s.run("design.check", json!({})).unwrap();
    assert_eq!(c["diff_pairs"][0]["matched"], false);
}

#[test]
fn tunes_a_net_to_a_target_and_refuses_what_cannot_fit() {
    let mut s = session();
    s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap();
    let before = s.project.clone();
    // Too much for the room there is: refused, nothing changes.
    let e = s.run("pcb.route.tune_length", json!({"net": "D+", "target": "200mm"})).unwrap_err().to_string();
    assert!(e.contains("only room") && e.contains("D+"), "{e}");
    assert_eq!(s.project, before);
    let e = s.run("pcb.route.tune_length", json!({"net": "D+", "target": "5mm"})).unwrap_err().to_string();
    assert!(e.contains("already"), "{e}");
    let e = s.run("pcb.route.tune_length", json!({"pair": "D", "style": "zigzag"})).unwrap_err().to_string();
    assert!(e.contains("accordion"), "{e}");
    // Two millimetres more on D+: bumps go away from D-, and the length lands on the target.
    let lp = s.run("pcb.route.tune_length", json!({"net": "D-", "target": "1mm"})).unwrap_err().to_string();
    assert!(lp.contains("already"), "{lp}");
    let t = s.run("pcb.route.tune_length", json!({"net": "D+", "target": "22mm", "amplitude": "0.5mm"})).unwrap();
    let after = t["tuned"][0]["after"].as_i64().unwrap();
    assert!((after - mm(22.0)).abs() < 100, "{t}");
    assert_clean(&s);
}

/// A USB-C-16P (J1) and a SOIC-8 (U2) with D+/D- between them, at 0.5 mm pitch rules.
fn usb_c_session() -> Session {
    let mut s = coppercraft_engine::session();
    let steps = json!([
        ["sch.sheet.add", {"name": "Main"}],
        ["sch.place.part", {"sheet": 0, "part": "USB-C-16P", "at": ["1500mil", "2000mil"], "designator": "J1"}],
        ["sch.place.part", {"sheet": 0, "part": "SOIC-8", "at": ["4000mil", "2000mil"], "designator": "U2"}],
        ["sch.connect", {"from": "J1.A6", "to": ["2500mil", "2600mil"]}],
        ["sch.connect", {"from": "J1.B6", "to": "J1.A6"}],
        ["sch.place.net_label", {"sheet": 0, "at": ["2500mil", "2600mil"], "text": "D+"}],
        ["sch.connect", {"from": "J1.A7", "to": ["2500mil", "2800mil"]}],
        ["sch.connect", {"from": "J1.B7", "to": "J1.A7"}],
        ["sch.place.net_label", {"sheet": 0, "at": ["2500mil", "2800mil"], "text": "D-"}],
        ["sch.connect", {"from": "U2.3", "to": ["3300mil", "2600mil"]}],
        ["sch.place.net_label", {"sheet": 0, "at": ["3300mil", "2600mil"], "text": "D+"}],
        ["sch.connect", {"from": "U2.2", "to": ["3300mil", "2800mil"]}],
        ["sch.place.net_label", {"sheet": 0, "at": ["3300mil", "2800mil"], "text": "D-"}],
        ["pcb.board.add", {"name": "USB"}],
        ["pcb.outline.polygon", {"board": 0, "points": [[0, 0], ["40mm", 0], ["40mm", "30mm"], [0, "30mm"]]}],
        ["pcb.update_from_schematic", {}],
        ["pcb.component.place", {"board": 0, "designator": "J1", "at": ["14mm", "3.185mm"]}],
        ["pcb.component.place", {"board": 0, "designator": "U2", "at": ["30mm", "22mm"]}],
        ["rules.set", {"name": "Clearance", "values": {"GAP": "0.15mm", "GENERICCLEARANCE": "0.15mm"}}],
        ["rules.set", {"name": "DiffPairsRouting", "values": {"MINLIMIT": "0.15mm", "MOSTFREQGAP": "0.15mm", "MAXLIMIT": "0.15mm"}}],
        ["rules.set", {"name": "USB lengths", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": {"TOLERANCE": "0.05mm"}}]
    ]);
    for st in steps.as_array().unwrap() {
        s.run(st[0].as_str().unwrap(), st[1].clone()).unwrap_or_else(|e| panic!("{}: {e}", st[0]));
    }
    s
}

/// The real USB-C-16P has D+ and D- twice (A6/B6, A7/B7): the pair takes one of each and keeps clear
/// of the other two, ties them in, then tuning matches it.
#[test]
fn usb_c_pair_keeps_clear_of_the_duplicate_pads() {
    let mut s = usb_c_session();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U2"})).unwrap();
    assert_eq!(r["pair"], "D", "{r}");
    assert_clean(&s);
    // The second D+ and D- pads are tied in.
    let ties = r["ties"].as_array().unwrap();
    assert_eq!(ties.len(), 2, "{r}");
    assert!(routed(&s, "D+") && routed(&s, "D-"), "{r}");
    // A tie never doubles back along the pair's track into the pad (an acid trap).
    let acute: Vec<String> = coppercraft_drc::acute_angles(&s.project.boards[0]).into_iter().map(|v| v.message).collect();
    assert!(acute.is_empty(), "{acute:#?}");
    s.run("pcb.route.tune_length", json!({"pair": "D", "amplitude": "0.6mm"})).unwrap();
    assert_clean(&s);
    let c = s.run("design.check", json!({})).unwrap();
    assert_eq!(c["diff_pairs"][0]["matched"], true, "{}", c["diff_pairs"]);
    assert_eq!(geometry(&mut s), Vec::<String>::new());
}

/// With copper behind the connector between its D- pads there is no same-layer way round: a
/// duplicate is tied through a via pair on the bottom layer; join_duplicates: false leaves them.
#[test]
fn usb_c_duplicates_go_through_vias_when_the_back_is_blocked() {
    let mut s = usb_c_session();
    let id = s.project.new_id();
    // On a net of its own: copper on no net is warned about.
    let nets = &mut s.project.boards[0].nets;
    let net = Some(NetId(nets.len() as u32));
    nets.push(Net { name: "BLOCK".into() });
    s.project.boards[0].items.push(Item { id, origin: None, net, kind: Kind::Fill { layer: Layer::Copper(0), a: p(13.6, 0.85), b: p(13.9, 5.95), angle: 0.0 } }.into());
    let off = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U2", "join_duplicates": false})).unwrap();
    assert_eq!(off["ties"], json!([]), "{off}");
    assert!(!routed(&s, "D+"), "{off}");
    s.run("edit.undo", json!({})).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U2"})).unwrap();
    let ties = r["ties"].as_array().unwrap();
    assert_eq!(ties.len(), 2, "{r}");
    assert!(ties.iter().any(|t| t["vias"] == 2), "{r}");
    assert!(routed(&s, "D+") && routed(&s, "D-"), "{r}");
    assert_clean(&s);
    // Tie vias under the connector are not layer changes of the pair.
    assert_eq!(geometry(&mut s), Vec::<String>::new());
}

/// The vias of a tie keep clear of a hole of their own net beside the spot they would take.
#[test]
fn usb_c_tie_vias_keep_clear_of_a_hole_of_their_own_net() {
    let mut s = usb_c_session();
    let id = s.project.new_id();
    s.project.boards[0].items.push(Item { id, origin: None, net: None, kind: Kind::Track { layer: Layer::Copper(0), a: p(13.75, 1.0), b: p(13.75, 5.8), width: mm(0.3) } }.into());
    let start = s.project.clone();
    let pair = json!({"from": "J1", "to": "U2"});
    s.run("pcb.route.diff_pair", pair.clone()).unwrap();
    let spots: Vec<_> = s.project.boards[0].items.iter().filter_map(|i| if let Kind::Via(v) = &i.kind { Some((i.net, v.clone())) } else { None }).collect();
    assert!(!spots.is_empty());
    for (net, mut via) in spots {
        s.project = start.clone();
        let was = via.at;
        (via.at, via.diameter, via.hole) = (was + p(0.0, 0.3), mm(0.4), mm(0.2));
        let id = s.project.new_id();
        s.project.boards[0].items.push(Item { id, origin: None, net, kind: Kind::Via(via) }.into());
        let r = s.run("pcb.route.diff_pair", pair.clone()).unwrap();
        assert!(r["ties"].as_array().unwrap().iter().any(|t| t["vias"] == 2), "{r}");
        let holes: Vec<String> = coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::HoleToHole).map(|v| v.message).collect();
        assert!(holes.is_empty(), "a hole beside {was:?}: {holes:#?}");
    }
}

/// Parts so close that the two tracks cannot both leave their pads: the refusal says to move a part.
#[test]
fn parts_too_close_for_both_escapes_say_move_a_part() {
    let mut seen = vec![];
    for dx in [1.5, 2.0, 2.5] {
        for dy in [2.0, 2.5, 3.0, 3.5] {
            let mut s = session();
            s.project.boards[0].components.retain(|c| c.designator != "U1");
            let row: Vec<(&str, Point, &str)> = ["1", "2", "3", "4"].iter().zip(["GND", "D+", "D-", "GND"]).enumerate().map(|(i, (n, net))| (*n, p(-2.0, -0.75 + 0.5 * i as f64), net)).collect();
            part(&mut s, "U1", p(4.0 + dx + 2.0, 10.0 + dy), (1.0, 0.3), &row);
            if let Err(e) = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})) {
                let e = e.to_string();
                assert!(!e.contains("other track of the pair"), "{e}");
                if e.contains("would touch") {
                    assert!(e.contains("move a part") && e.contains("J1") && e.contains("U1"), "{e}");
                }
                seen.push(e);
            }
        }
    }
    eprintln!("too-close errors: {seen:#?}");
    assert!(seen.iter().any(|e| e.contains("move a part")), "{seen:#?}");
}

/// Several pairs in one go: the order is found, and a pair that fits nowhere is named.
#[test]
fn diff_pairs_all_routes_each_pair_and_names_the_one_that_cannot_fit() {
    let mut s = session();
    let r = s.run("pcb.route.diff_pairs_all", json!({"routes": [{"from": "J1", "to": "U1"}]})).unwrap();
    assert_eq!(r["order"], json!([0]), "{r}");
    assert_eq!(r["routes"][0]["pair"], "D", "{r}");
    assert!(!r["ids"].as_array().unwrap().is_empty(), "{r}");
    assert!(routed(&s, "D+") && routed(&s, "D-"));
    assert_clean(&s);
    let mut s = session();
    part(&mut s, "W1", p(14.0, 10.0), (1.0, 19.6), &[("1", p(0.0, 0.0), "GND")]);
    let before = s.project.clone();
    let e = s.run("pcb.route.diff_pairs_all", json!({"routes": [{"from": "J1", "to": "U1", "pair": "D"}]})).unwrap_err().to_string();
    assert!(e.contains("pair D from J1 to U1") && e.contains("Pad W1-1"), "{e}");
    assert_eq!(s.project, before);
    let e = s.run("pcb.route.diff_pairs_all", json!({"routes": []})).unwrap_err().to_string();
    assert!(e.contains("routes"), "{e}");
}

/// Every part turned over with its SMD pads on its own bottom copper, and no silk: the pads stay where they
/// were, on top of the board.
fn turn_over(s: &mut Session) {
    for k in 0..s.project.boards[0].components.len() {
        let mut c = (*s.project.boards[0].components[k]).clone();
        c.placement.mirror = true;
        c.footprint.items.retain(|i| matches!(i.kind, Kind::Pad(_)));
        for i in &mut c.footprint.items {
            if let Kind::Pad(p) = &mut i.kind {
                p.at.y = -p.at.y;
                if p.layer == Layer::Copper(0) { p.layer = Layer::Copper(1) }
            }
        }
        s.project.boards[0].components[k] = c.into();
    }
}

#[test]
fn a_bottom_parts_own_bottom_pads_are_routed_on_top() {
    let on_top = |s: &Session| s.project.boards[0].items.iter().all(|i| !matches!(&i.kind, Kind::Track { layer, .. } if *layer != Layer::Copper(0)));
    let mut s = session();
    turn_over(&mut s);
    let r = s.run("pcb.route", json!({"from": "J1.4", "to": "U1.4"})).unwrap();
    assert!(on_top(&s) && !track_widths(&s).is_empty(), "{r}");
    assert_clean(&s);

    let mut s = session();
    turn_over(&mut s);
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1"})).unwrap();
    assert!(on_top(&s) && routed(&s, "D+") && routed(&s, "D-"), "{r}");
    assert_clean(&s);

    // The connector's second D+ and D- pads are found on that side too.
    let mut s = usb_c_session();
    turn_over(&mut s);
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U2"})).unwrap();
    assert_eq!(r["ties"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(routed(&s, "D+") && routed(&s, "D-"), "{r}");
    assert_clean(&s);
}

#[test]
fn a_pair_that_turns_straight_back_is_refused() {
    let mut s = session();
    let before = s.project.boards[0].items.len();
    let e = s.run("pcb.route.diff_pair", json!({"from": "J1", "to": "U1", "through": [["20mm", "10mm"], ["12mm", "10mm"]]})).unwrap_err().to_string();
    assert!(e.contains("straight back on itself at (20.000, 10.000) mm") && e.contains("through point"), "{e}");
    assert_eq!(s.project.boards[0].items.len(), before);
}

/// Clearance, shorts, holes, widths and gaps of the pair; not lengths or missing connections.
fn breaks(s: &Session) -> Vec<String> {
    use coppercraft_drc::Kind as K;
    let v = coppercraft_drc::check(&s.project.boards[0]);
    v.into_iter().filter(|v| matches!(v.kind, K::Clearance | K::Short | K::EdgeClearance | K::HoleToHole | K::DiffPair | K::Width)).map(|v| v.message).collect()
}

#[test]
fn a_steered_pair_goes_through_corners_and_two_layer_changes_to_the_pads() {
    let mut s = session();
    let stops = json!([["10mm", "15mm"], "via:bottom", ["15mm", "13mm"], ["18mm", "10mm"], "via:top", "U1"]);
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": stops})).unwrap();
    assert_eq!((&r["reached"], &r["finished"], &r["vias"]), (&json!(true), &json!(true), &json!(4)), "{r}");
    assert_eq!(breaks(&s), Vec::<String>::new());
    assert!(routed(&s, "D+") && routed(&s, "D-"));
    // The numbers are the board's own.
    let b = &s.project.boards[0];
    for n in ["D+", "D-"] {
        let len = coppercraft_drc::net_length(b, b.net(n).unwrap());
        assert!((r["lengths"][n].as_i64().unwrap() - len).abs() < 100, "{r} {len}");
    }
    // DRC finds the same difference and the same length apart.
    let c = s.run("design.check", json!({})).unwrap();
    assert_eq!(c["diff_pairs"][0]["mismatch"], r["mismatch"]);
    let apart = r["apart"].as_i64().unwrap();
    assert!(apart > 0, "{r}");
    for (limit, bad) in [(apart + 5_000, false), (apart - 5_000, true)] {
        s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"MAXUNCOUPLEDLENGTH": format!("{}mm", limit as f64 / 1e6)}})).unwrap();
        assert_eq!(!breaks(&s).is_empty(), bad, "{limit}: {:?}", breaks(&s));
    }
}

/// A paired via transition at a live corner, taken back while routing, leaves the corner before it
/// and nothing of the vias; going again lays both nets with no orphan stub.
#[test]
fn a_paired_via_transition_and_undo_at_a_live_corner_keep_both_nets_and_no_stub() {
    let mut s = session();
    let stops = json!([["10mm", "15mm"], ["14mm", "15mm"], "via:bottom", "back", ["14mm", "15mm"], "via:bottom", ["15mm", "13mm"], ["18mm", "10mm"], "via:top", "U1"]);
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": stops})).unwrap();
    assert_eq!((&r["reached"], &r["finished"], &r["vias"]), (&json!(true), &json!(true), &json!(4)), "{r}");
    assert_eq!(breaks(&s), Vec::<String>::new());
    assert!(routed(&s, "D+") && routed(&s, "D-"));
    let b = &s.project.boards[0];
    for n in ["D+", "D-"] {
        let net = b.net(n).unwrap();
        let mine: Vec<_> = b.items.iter().filter(|i| i.net == Some(net)).collect();
        assert_eq!(mine.iter().filter(|i| matches!(&i.kind, Kind::Via(_))).count(), 2, "{n} changes layer twice");
        for layer in [Layer::Copper(0), Layer::Copper(1)] {
            assert!(mine.iter().any(|i| matches!(&i.kind, Kind::Track { layer: l, .. } if *l == layer)), "{n} on {layer:?}");
        }
    }
    let stubs: Vec<_> = coppercraft_drc::check(b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::NetAntenna).collect();
    assert!(stubs.is_empty(), "no orphan stub: {stubs:?}");
}

#[test]
fn a_steered_pair_stopped_half_way_carries_on_after_saving() {
    let mut s = session();
    let r = s.run("pcb.route.diff_pair", json!({"from": ["J1.2", "J1.3"], "to_points": [["12mm", "13mm"]]})).unwrap();
    assert_eq!((&r["reached"], &r["finished"]), (&json!(true), &json!(false)));
    let dir = std::env::temp_dir().join(format!("pair-steer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("half.ccprj");
    s.run("project.save", json!({"path": path.to_str().unwrap()})).unwrap();
    let mut s = coppercraft_engine::session();
    s.run("project.open", json!({"path": path.to_str().unwrap()})).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": r["ends"][0], "to_points": ["U1.3"]})).unwrap();
    assert_eq!(r["finished"], json!(true));
    assert_eq!(breaks(&s), Vec::<String>::new());
    assert!(routed(&s, "D+") && routed(&s, "D-"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_blocked_pair_says_what_is_in_the_way_and_changes_nothing() {
    let mut s = session();
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["15mm", "0.5mm"], ["15mm", "19.5mm"]], "width": "0.2mm", "net": "GND"})).unwrap();
    let before = s.project.boards[0].items.len();
    let e = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": ["U1"]})).unwrap_err().to_string();
    assert!(e.contains("could not reach U1") && e.contains("track") && e.contains("\"via\" stop"), "{e}");
    assert_eq!(s.project.boards[0].items.len(), before);
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": ["U1"], "partial": true})).unwrap();
    assert_eq!(r["reached"], json!(false));
    assert!(r["blocked"][0].as_str().unwrap().contains("track"), "{r}");
    assert_eq!(breaks(&s), Vec::<String>::new());
    assert!(!track_widths(&s).is_empty());
    let e = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": ["sideways:2"]})).unwrap_err().to_string();
    assert!(!e.is_empty());
}

#[test]
fn a_steered_pair_blocked_by_an_immovable_pad_refuses_and_lays_no_copper() {
    let mut s = session();
    part(&mut s, "W1", p(15.0, 10.0), (1.0, 19.3), &[("1", p(0.0, 0.0), "GND")]);
    let before = s.project.clone();
    let e = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": ["U1"], "mode": "shove"})).unwrap_err().to_string();
    assert!(e.contains("could not reach U1") && e.contains("Pad W1-1") && e.contains("\"via\" stop"), "{e}");
    assert_eq!(s.project, before);
    assert!(track_widths(&s).is_empty());
}

#[test]
fn a_steered_pair_goes_around_an_immovable_pad_with_rule_gap_and_clearance() {
    let mut s = session();
    part(&mut s, "W1", p(15.0, 10.0), (1.0, 4.0), &[("1", p(0.0, 0.0), "GND")]);
    let pad_at = |s: &Session| s.project.boards[0].components.iter().find(|c| c.designator == "W1").and_then(|c| c.footprint.items.iter().find_map(|i| if let Kind::Pad(pad) = &i.kind { Some(coppercraft_shapes::Place::of(c).p(pad.at)) } else { None })).unwrap();
    let r = s.run("pcb.route.diff_pair", json!({"from": "J1", "to_points": ["U1"], "mode": "shove"})).unwrap();
    assert_eq!((&r["reached"], &r["finished"]), (&json!(true), &json!(true)), "{r}");
    assert_eq!(r["gap"], mm(0.15), "{r}");
    assert_eq!(r["width"], mm(0.254), "{r}");
    assert_eq!(pad_at(&s), p(15.0, 10.0));
    assert!(routed(&s, "D+") && routed(&s, "D-"));
    assert!(track_widths(&s).iter().all(|w| *w == mm(0.254)));
    assert_eq!(breaks(&s), Vec::<String>::new());
}

/// The pair as it would be with nothing in the way, sent as finished copper onto a board with a GND
/// track across it. The command takes the way, not the copper: it routes by the rules or refuses.
#[test]
fn a_pair_is_not_taken_as_finished_copper_over_another_nets_track() {
    let mut s = session();
    let b = &s.project.boards[0];
    let mut r = coppercraft_route::InteractivePair::start(b, &coppercraft_route::PairStart::At(p(4.0, 9.75)), None, Default::default()).unwrap();
    r.move_to(p(15.0, 10.0));
    r.fix();
    let copper = r.commit();
    assert!(copper.reached && !copper.is_empty());
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [["10mm", "0.5mm"], ["10mm", "19.5mm"]], "width": "0.2mm", "net": "GND"})).unwrap();
    let before = s.project.clone();
    let done = s.run("pcb.route.diff_pair", json!({"board": 0, "copper": copper}));
    let shorts: Vec<String> = coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::Short).map(|v| v.message).collect();
    assert_eq!(shorts, Vec::<String>::new());
    assert!(done.is_err() && s.project == before, "{done:?}");
}

/// The app sends the stops of a pair it steered: the board gets just the copper that was on screen,
/// wherever the cursor went between the clicks.
#[test]
fn the_stops_of_a_steered_pair_lay_the_same_copper_again() {
    use coppercraft_engine::commands::pcb_pair::Steering;
    use coppercraft_route::{InteractivePair, PairStart};
    let mut s = session();
    for (x, y0, y1) in [(9.0, 0.5, 11.0), (14.0, 9.0, 19.5)] {
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[mm(x), mm(y0)], [mm(x), mm(y1)]], "width": "0.2mm", "net": "GND"})).unwrap();
    }
    let from = p(4.0, 9.75);
    let r = InteractivePair::start(&s.project.boards[0], &PairStart::At(from), None, Default::default()).unwrap();
    let mut t = Steering::new(r);
    let wander = |t: &mut Steering| (0..30).for_each(|i| drop(t.show(p(5.0 + 0.7 * f64::from(i), 3.0 + f64::from(i * 7 % 15)))));
    wander(&mut t);
    assert!(t.click(p(7.0, 13.0)));
    wander(&mut t);
    assert!(t.click(p(11.0, 13.0)));
    t.flip();
    assert!(t.click(p(12.0, 5.0)));
    wander(&mut t);
    assert!(t.back());
    t.set("width:0.2mm").unwrap();
    assert!(t.set("width:wide").is_err());
    wander(&mut t);
    t.show(p(12.0, 12.0));
    t.change_layer(Layer::Copper(1)).unwrap();
    t.set("mode:shove").unwrap();
    wander(&mut t);
    assert!(t.click(p(18.0, 12.0)));
    t.show(p(20.0, 10.0));
    t.change_layer(Layer::Copper(0)).unwrap();
    assert!(t.click(p(24.0, 9.75)));
    let want = t.pair().placed();
    assert_eq!(want.pos.vias.len(), 2);
    let out = s.run("pcb.route.diff_pair", json!({"from": [from.x, from.y], "to_points": t.stops(), "partial": true})).unwrap();
    assert_eq!(out["ends"], json!(want.ends.map(|e| [e.x, e.y])));
    let mut got = vec![];
    for side in [&want.pos, &want.neg] {
        got.extend(side.tracks.iter().map(|t| format!("{:?} {:?} {:?} {}", t.layer, t.a, t.b, t.width)).chain(side.vias.iter().map(|v| format!("via {:?}", v.at))));
    }
    let on_board = s.project.boards[0].items.iter().filter(|i| i.net == Some(net("D+")) || i.net == Some(net("D-"))).filter_map(|i| match &i.kind {
        Kind::Track { layer, a, b, width } => Some(format!("{layer:?} {a:?} {b:?} {width}")),
        Kind::Via(v) => Some(format!("via {:?}", v.at)),
        _ => None,
    });
    let mut on_board: Vec<String> = on_board.collect();
    got.sort();
    on_board.sort();
    assert_eq!(on_board, got);
    // The typed width is not the rule's, and that is all DRC finds.
    let other: Vec<String> = breaks(&s).into_iter().filter(|m| !m.contains("is 0.200 mm wide")).collect();
    assert_eq!(other, Vec::<String>::new());
}

/// Preview and commit of a live pair both use the rule's width and gap on each trace, and do not
/// thin where the rule allows thinner, when the way is clear.
#[test]
fn live_pair_preview_and_commit_keep_rule_width_and_gap_without_thinning() {
    use coppercraft_engine::commands::pcb_pair::Steering;
    use coppercraft_route::{InteractivePair, PairStart};
    let mut s = session();
    let (width, gap) = (mm(0.2), mm(0.3));
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"MINLIMIT": "0.3mm", "MOSTFREQGAP": "0.3mm", "MAXLIMIT": "0.3mm", "TOPLAYER_MINWIDTH": "0.15mm", "TOPLAYER_PREFWIDTH": "0.2mm", "TOPLAYER_MAXWIDTH": "0.25mm"}})).unwrap();
    let from = p(4.0, 9.75);
    let r = InteractivePair::start(&s.project.boards[0], &PairStart::At(from), None, Default::default()).unwrap();
    let mut t = Steering::new(r);
    t.finish(p(24.0, 9.75)).unwrap();
    let shown = t.pair().placed();
    assert!(shown.finished, "{shown:?}");
    assert_eq!((shown.numbers.width, shown.numbers.gap), (width, gap), "{shown:?}");
    assert!(!t.stops().iter().any(|s| s.as_str().is_some_and(|s| s.starts_with("width:"))), "{:?}", t.stops());
    let segs = |tracks: &[coppercraft_route::Seg]| tracks.iter().map(|t| (t.layer, t.a, t.b, t.width)).collect::<Vec<_>>();
    let gap_of = |side: &[(Layer, Point, Point, i64)], other: &[(Layer, Point, Point, i64)]| {
        assert!(!side.is_empty(), "no trace on one side of the pair");
        let (layer, a, b, w) = *side.iter().max_by_key(|t| (t.2 - t.1).dot(t.2 - t.1)).expect("a trace");
        let mid = pt(i64::midpoint(a.x, b.x), i64::midpoint(a.y, b.y));
        let d = other.iter().filter(|t| t.0 == layer).map(|t| coppercraft_model::geom::segment_distance(mid, mid, t.1, t.2) - (w + t.3) as f64 / 2.0).reduce(f64::min).expect("a trace on the same layer on the other side");
        d.round() as i64
    };
    for side in [&shown.pos, &shown.neg] {
        assert!(!side.tracks.is_empty(), "{side:?}");
        assert!(side.tracks.iter().all(|t| t.width == width) && side.arcs.iter().all(|a| a.width == width), "{side:?}");
    }
    let (shown_pos, shown_neg) = (segs(&shown.pos.tracks), segs(&shown.neg.tracks));
    for (side, other) in [(&shown_pos, &shown_neg), (&shown_neg, &shown_pos)] {
        let got = gap_of(side, other);
        assert!((got - gap).abs() <= 1_000, "preview gap {got}, rule gap {gap}");
    }
    let out = s.run("pcb.route.diff_pair", json!({"from": [from.x, from.y], "to_points": t.stops(), "partial": true})).unwrap();
    assert_eq!(out["ends"], json!(shown.ends.map(|e| [e.x, e.y])), "{out}");
    assert_eq!((out["width"].as_i64(), out["gap"].as_i64()), (Some(width), Some(gap)), "{out}");
    assert_eq!(out["thin"], json!([]), "{out}");
    assert_eq!(out["warnings"], json!([]), "{out}");
    assert_clean(&s);
    let board = |name: &str| -> Vec<(Layer, Point, Point, i64)> {
        let id = s.project.boards[0].net(name).unwrap();
        s.project.boards[0].items.iter().filter_map(|i| match (&i.kind, i.net == Some(id)) {
            (Kind::Track { layer, a, b, width }, true) => Some((*layer, *a, *b, *width)),
            _ => None,
        }).collect()
    };
    let (pos, neg) = (board("D+"), board("D-"));
    for side in [&pos, &neg] {
        assert!(!side.is_empty(), "{side:?}");
        assert!(side.iter().all(|t| t.3 == width), "{side:?}");
    }
    for (side, other) in [(&pos, &neg), (&neg, &pos)] {
        let got = gap_of(side, other);
        assert!((got - gap).abs() <= 1_000, "commit gap {got}, rule gap {gap}");
    }
}
