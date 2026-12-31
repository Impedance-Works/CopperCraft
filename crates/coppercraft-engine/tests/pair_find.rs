//! `"auto"` in pcb.route.diff_pair: the pair finds its own way, over the layers it needs.

use super::diff_pair::{p, part, session};
use super::pair_copper::{track, wrong};
use coppercraft_engine::Session;
use coppercraft_model::Id;
use coppercraft_model::geom::{Point, mm};
use coppercraft_model::pcb::{Edge, Item, Kind, Layer, NetId, Via};
use serde_json::{Value, json};

fn auto(s: &mut Session, v: Value) -> Result<Value, String> {
    let mut v = v;
    v["from"] = json!("J1");
    s.run("pcb.route.diff_pair", v).map_err(|e| e.to_string())
}

/// Routed to the end by itself, and nothing wrong on the board.
fn done(s: &mut Session, to: &str) -> Value {
    let r = auto(s, json!({"to_points": ["auto", to], "pair": "D"})).unwrap();
    assert!(r["finished"] == json!(true) && r["reached"] == json!(true), "{r}");
    assert!(wrong(s).is_empty(), "{:?}", wrong(s));
    r
}

fn copper(s: &Session) -> Vec<String> {
    s.project.boards[0].items.iter().map(|i| format!("{:?} {:?}", i.net, i.kind)).collect()
}

fn via(s: &mut Session, id: u64, at: Point) {
    let kind = Kind::Via(Via { at, diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() });
    s.project.boards[0].items.push(Item { id: Id(id), origin: None, net: Some(NetId(2)), kind }.into());
}

/// A wall over the whole top layer.
fn walled() -> Session {
    let mut s = session();
    track(&mut s, 0, &[[15.0, 0.4], [15.0, 19.6]], "GND");
    s
}

#[test]
fn a_wall_is_passed_on_the_other_layer() {
    let mut s = walled();
    let r = done(&mut s, "U1");
    assert_eq!(r["vias"], json!(4));
    // The stops it found lay the same copper again.
    let mut again = walled();
    let r = auto(&mut again, json!({"to_points": r["found"], "pair": "D", "partial": true})).unwrap();
    assert_eq!(r["finished"], json!(true));
    assert_eq!(copper(&again), copper(&s));
}

#[test]
fn without_any_way_nothing_changes_and_the_reason_is_given() {
    let mut s = walled();
    track(&mut s, 1, &[[15.0, 0.4], [15.0, 19.6]], "GND");
    let before = copper(&s);
    let e = auto(&mut s, json!({"to_points": ["auto", "U1"], "pair": "D"})).unwrap_err();
    assert!(e.contains("found no way to U1") && e.contains("no room"), "{e}");
    assert_eq!(copper(&s), before);
    let e = auto(&mut s, json!({"to_points": ["auto"], "pair": "D"})).unwrap_err();
    assert!(e.contains("stop after it"), "{e}");
}

/// The slit on the straight way is a hair too narrow for the pair, which a coarse map cannot see.
#[test]
fn a_slit_that_is_a_hair_too_narrow_is_left_for_the_way_around() {
    let mut s = session();
    track(&mut s, 1, &[[15.0, 0.4], [15.0, 19.6]], "GND");
    track(&mut s, 0, &[[15.0, 0.4], [15.0, 9.43]], "GND");
    track(&mut s, 0, &[[15.0, 10.57], [15.0, 16.0]], "GND");
    done(&mut s, "U1");
}

/// The top layer has a slit 1 mm wide, with a wall over the whole bottom layer.
fn slit() -> Session {
    let mut s = session();
    track(&mut s, 1, &[[15.0, 0.4], [15.0, 19.6]], "GND");
    track(&mut s, 0, &[[15.0, 0.4], [15.0, 9.5]], "GND");
    track(&mut s, 0, &[[15.0, 10.5], [15.0, 19.6]], "GND");
    s
}

/// The only way is through a slit for thinner tracks: thin there if the rule allows it, else refused.
#[test]
fn a_pair_gets_thin_only_as_far_as_its_rule_allows() {
    let e = auto(&mut slit(), json!({"to_points": ["auto", "U1"], "pair": "D"})).unwrap_err();
    assert!(e.contains("found no way"), "{e}");
    let mut s = slit();
    s.run("rules.set", json!({"name": "Width", "values": {"MINLIMIT": "0.15mm"}})).unwrap();
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"TOPLAYER_MINWIDTH": "0.15mm"}})).unwrap();
    let r = done(&mut s, "U1");
    assert!(r["found"].as_array().unwrap().contains(&json!("width:0.15mm")), "{r}");
    assert_eq!(r["warnings"], json!([]));
}

/// The same slit and least widths, but an impedance target that cannot be solved on the top layer
/// keeps the pair at full width: refused, says why, and lays no copper.
#[test]
fn a_pair_kept_wide_by_an_impedance_target_says_why() {
    let mut s = slit();
    s.run("rules.set", json!({"name": "Width", "values": {"MINLIMIT": "0.15mm"}})).unwrap();
    s.run("pcb.impedance.profile", json!({"board": 0, "name": "100R", "target": 100, "differential": true, "layer": "top", "off": true})).unwrap();
    s.run("rules.set", json!({"name": "DiffPairsRouting", "values": {"TOPLAYER_MINWIDTH": "0.15mm", "IMPEDANCEPROFILE": "100R"}})).unwrap();
    let before = copper(&s);
    let e = auto(&mut s, json!({"to_points": ["auto", "U1"], "pair": "D"})).unwrap_err();
    assert!(e.contains("found no way") && e.contains("it keeps its width for the 100 ohm impedance target of its rule"), "{e}");
    assert_eq!(copper(&s), before);
}

/// Between the rows on the other layer the pair fits, but no usual via: the smallest the rule allows
/// where it allows one, else refused.
#[test]
fn a_pair_takes_small_vias_only_where_its_rule_allows() {
    let rows = |least: &str| {
        let mut s = walled();
        (0..10).map(|i| 0.5 + 2.0 * f64::from(i)).for_each(|y| track(&mut s, 1, &[[0.4, y], [29.6, y]], "GND"));
        let values = json!({"WIDTH": "1.2mm", "MINWIDTH": least, "HOLEWIDTH": "0.3mm", "MINHOLEWIDTH": "0.2mm"});
        s.run("rules.set", json!({"name": "RoutingVias", "values": values})).unwrap();
        s
    };
    let e = auto(&mut rows("1.2mm"), json!({"to_points": ["auto", "U1"], "pair": "D"})).unwrap_err();
    assert!(e.contains("found no way"), "{e}");
    let mut s = rows("0.5mm");
    let r = done(&mut s, "U1");
    let found = r["found"].as_array().unwrap();
    assert!(found.contains(&json!("via_size:rule")) && r["warnings"] == json!([]), "{r}");
    let mut again = rows("0.5mm");
    auto(&mut again, json!({"to_points": found, "pair": "D", "partial": true})).unwrap();
    assert_eq!(copper(&again), copper(&s));
}

/// A capacitor in each line: two parts with one net of the pair each.
#[test]
fn a_part_in_each_line_is_an_end_too() {
    let mut s = session();
    s.project.boards[0].components.retain(|c| c.designator != "U1");
    part(&mut s, "C1", p(25.0, 9.5), (0.5, 0.5), &[("1", p(0.0, 0.0), "D+"), ("2", p(1.0, 0.0), "CC")]);
    part(&mut s, "C2", p(25.0, 10.5), (0.5, 0.5), &[("1", p(0.0, 0.0), "D-"), ("2", p(1.0, 0.0), "GND")]);
    done(&mut s, "C1");
}

/// From the middle of a ball grid, where only one track fits between two balls, out on the other layer.
#[test]
fn a_pair_gets_out_of_a_ball_grid() {
    let mut s = session();
    s.project.boards[0].components.retain(|c| c.designator != "U1");
    let names: Vec<String> = (0..49).map(|i| i.to_string()).collect();
    let balls: Vec<(&str, Point, &str)> = names.iter().enumerate().map(|(i, n)| (n.as_str(), p((i % 7) as f64, (i / 7) as f64), match i { 23 => "D+", 24 => "D-", _ => "GND" })).collect();
    part(&mut s, "U1", p(20.0, 7.0), (0.4, 0.4), &balls);
    let r = done(&mut s, "U1");
    assert!(r["vias"].as_u64().unwrap() >= 2, "{r}");
}

/// Long legs between many vias, which a single click has not enough time for.
#[test]
fn a_long_way_over_a_busy_board_is_found() {
    for seed in 1..=4_u64 {
        let mut s = session();
        let b = &mut s.project.boards[0];
        let c = [p(0.0, 0.0), p(120.0, 0.0), p(120.0, 80.0), p(0.0, 80.0)];
        b.outline = (0..4).map(|i| Edge::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        for c in &mut b.components {
            c.placement.at = if c.designator == "J1" { p(15.0, 40.0) } else { p(102.0, 40.0) };
        }
        let mut x = seed * 7919;
        let mut next = |n: u64| { x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); (x >> 33) % n };
        let mut at: Vec<Point> = vec![];
        while at.len() < 700 {
            let q = p(1.0 + next(1180) as f64 / 10.0, 1.0 + next(780) as f64 / 10.0);
            let ends = [p(16.0, 40.0), p(100.0, 40.0)];
            if at.iter().all(|o| o.distance(q) > 1.2e6) && ends.iter().all(|e| e.distance(q) > 2.5e6) {
                at.push(q);
            }
        }
        at.into_iter().enumerate().for_each(|(i, q)| via(&mut s, 50_000 + i as u64, q));
        done(&mut s, "U1");
    }
}

/// `finish` with `partial`: stops may fall short, but the pair has to end on its pads.
#[test]
fn finish_refuses_a_pair_that_does_not_reach_its_pads() {
    let mut s = walled();
    track(&mut s, 1, &[[15.0, 0.4], [15.0, 19.6]], "GND");
    let before = copper(&s);
    let way = json!([["12mm", "10mm"], "auto", "U1"]);
    let e = auto(&mut s, json!({"to_points": way, "pair": "D", "partial": true, "finish": true})).unwrap_err();
    assert!(e.contains("could not be finished") && e.contains("found no way"), "{e}");
    assert_eq!(copper(&s), before);
    auto(&mut s, json!({"to_points": way, "pair": "D", "partial": true})).unwrap();
}

/// The command that routes part to part by itself takes the other layer too, unless one is named.
#[test]
fn auto_route_pair_changes_layers_when_one_is_not_enough() {
    let route = json!({"from": "J1", "to": "U1", "pair": "D"});
    let mut s = walled();
    let before = copper(&s);
    let mut one = route.clone();
    one["layer"] = json!("top");
    assert!(s.run("pcb.route.auto_route.pair", one).is_err());
    assert_eq!(copper(&s), before);
    let r = s.run("pcb.route.auto_route.pair", route.clone()).unwrap();
    assert!(wrong(&s).is_empty(), "{:?}", wrong(&s));
    assert_eq!(r["vias"], json!(4), "{r}");
    assert_eq!(r["layers"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["pads"]["to"][0].as_str().unwrap().split('.').next(), Some("U1"));
    let mut all = walled();
    let r = all.run("pcb.route.diff_pairs_all", json!({"routes": [route]})).unwrap();
    assert_eq!(r["routes"][0]["vias"], json!(4), "{r}");
    assert_eq!(copper(&all), copper(&s));
}

#[test]
fn auto_route_pair_reaches_a_part_on_the_other_side() {
    let mut s = session();
    let mut c = (**s.project.boards[0].components.iter().find(|c| c.designator == "U1").unwrap()).clone();
    for i in &mut c.footprint.items {
        if let Kind::Pad(p) = &mut i.kind {
            p.layer = Layer::Copper(1);
        }
    }
    let k = s.project.boards[0].components.iter().position(|c| c.designator == "U1").unwrap();
    s.project.boards[0].components[k] = c.into();
    let r = s.run("pcb.route.auto_route.pair", json!({"from": "J1", "to": "U1", "pair": "D"})).unwrap();
    assert!(wrong(&s).is_empty(), "{:?}", wrong(&s));
    assert_eq!(r["layers"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["vias"], json!(2), "{r}");
}
