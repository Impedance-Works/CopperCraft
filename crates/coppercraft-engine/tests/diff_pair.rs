//! pcb.route.diff_pair: USB D+/D- from a connector to a chip, side by side at the rule gap, DRC
//! clean, with the length mismatch in the result and in design.check.

use coppercraft_engine::Session;
use coppercraft_model::geom::{BoardPlacement, Point, mm, pt};
use coppercraft_model::pcb::{Component, Edge, Footprint, Item, Kind, Layer, Net, NetId, Pad, PadShape};
use coppercraft_model::rules::RuleSet;
use serde_json::{Value, json};

fn p(x: f64, y: f64) -> Point {
    pt(mm(x), mm(y))
}

const NETS: [&str; 4] = ["D+", "D-", "GND", "CC"];

fn net(n: &str) -> NetId {
    NetId(NETS.iter().position(|x| *x == n).unwrap() as u32)
}

/// A part at `at` with SMD pads (name, local centre, net), each `size` mm.
fn part(s: &mut Session, des: &str, at: Point, size: (f64, f64), pads: &[(&str, Point, &str)]) {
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
fn session() -> Session {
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
fn corner_session() -> Session {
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

fn routed(s: &Session, n: &str) -> bool {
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
    assert!(e.contains("W1.1"), "{e}");
    let _ = before;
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
    assert!(e.contains("pair D from J1 to U1") && e.contains("W1.1"), "{e}");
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
