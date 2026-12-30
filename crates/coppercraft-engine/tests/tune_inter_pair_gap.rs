//! Four coupled differential pairs matched across the group: tuning brings every net up to the
//! longest pair's length and keeps each pair's gap and the clearance between pairs.

use coppercraft_drc::world::{World, distance};
use coppercraft_engine::Session;
use coppercraft_model::geom::{mm, pt};
use coppercraft_model::pcb;
use serde_json::json;

const PAIR_GAP: f64 = 254_000.0;
const CLEARANCE: f64 = 150_000.0;
const SLACK: f64 = 1_000.0;

fn matched(s: &Session) -> usize {
    coppercraft_drc::check(&s.project.boards[0]).iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count()
}

/// Least edge to edge distance between copper of two nets on a shared layer.
fn gap(world: &World, a: pcb::NetId, b: pcb::NetId) -> f64 {
    let mut best = f64::INFINITY;
    for x in world.objs.iter().filter(|o| o.net == Some(a)) {
        for y in world.objs.iter().filter(|o| o.net == Some(b) && o.layer == x.layer) {
            best = best.min(distance(&x.shape, &y.shape).0);
        }
    }
    best
}

fn lane_separation(world: &World, lower: pcb::NetId, upper: pcb::NetId, from: i64, to: i64) -> f64 {
    let mut least = f64::INFINITY;
    let mut x = from;
    while x <= to {
        let top = world.objs.iter().filter(|o| o.net == Some(lower) && o.shape.bbox.min.x <= x && x <= o.shape.bbox.max.x).map(|o| o.shape.bbox.max.y).max();
        let bottom = world.objs.iter().filter(|o| o.net == Some(upper) && o.shape.bbox.min.x <= x && x <= o.shape.bbox.max.x).map(|o| o.shape.bbox.min.y).min();
        let (Some(top), Some(bottom)) = (top, bottom) else { panic!("no copper of both lanes at x = {x} nm") };
        least = least.min((bottom - top) as f64);
        x += 100_000;
    }
    least
}

#[test]
fn four_coupled_pairs_match_without_losing_their_gap_or_clearance() {
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Four coupled pairs"})).unwrap();
    let corners = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(30.0)), pt(0, mm(30.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let lengths = [(17_000_000_i64, 17_000_000_i64), (17_200_000, 17_200_000), (17_400_000, 17_400_000), (17_600_000, 17_400_000)];
    let mut spans = Vec::new();
    let mut pairs = Vec::new();
    for pair in 1_i64..=4 {
        let (pos_len, neg_len) = lengths[(pair - 1) as usize];
        spans.push((5_000_000, 5_000_000 + pos_len.min(neg_len)));
        let mut nets = [pcb::NetId(0); 2];
        for (i, (polarity, length)) in [('+', pos_len), ('-', neg_len)].into_iter().enumerate() {
            let name = format!("DN{pair}_D{polarity}");
            let y = 4_000_000 + (pair - 1) * 3_000_000 + i as i64 * 508_000;
            for x in [5_000_000, 5_000_000 + length] {
                s.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.1mm"], "shape": "rect", "name": name, "net": name})).unwrap();
            }
            let points = [[5_000_000, y], [5_000_000 + length, y]];
            s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": points, "width": "0.254mm", "net": name})).unwrap();
            nets[i] = s.project.boards[0].net(&name).unwrap();
        }
        pairs.push(nets);
    }
    let names: Vec<String> = s.project.boards[0].nets.iter().map(|net| format!("InNet('{}')", net.name)).collect();
    s.run("rules.set", json!({"name": "DN ports", "kind": "MatchedLengths", "scope1": names.join(" or "), "values": {"TOLERANCE": "0.01mm"}})).unwrap();
    let target = 17_600_000_i64;
    assert!(matched(&s) > 0);
    let before = coppercraft_drc::check(&s.project.boards[0]);
    assert!(before.iter().all(|v| v.kind == coppercraft_drc::Kind::MatchedLength), "fixture DRC before tuning: {before:#?}");
    for (i, pair) in pairs.iter().enumerate() {
        let pair_no = i + 1;
        let group = coppercraft_drc::length_groups(&s.project.boards[0]).into_iter().find(|group| group.rule == "DN ports").unwrap();
        let measured_target = group.nets[0].target.clone().unwrap();
        assert!((measured_target - target).abs() <= 1000, "unexpected drift in group target");
        let before: Vec<(String, i64)> = {
            let b = &s.project.boards[0];
            pair.iter().map(|&net| (b.net_name(net).unwrap().to_string(), coppercraft_drc::net_length(b, net))).collect()
        };
        let short: Vec<&str> = before.iter().filter(|(_, len)| measured_target - *len > coppercraft_route::pattern::NEAR).map(|(name, _)| name.as_str()).collect();
        let report = s.run("pcb.route.tune_length", json!({"pair": format!("DN{pair_no}_D"), "style": "accordion"})).unwrap();
        let tuned = report["tuned"].as_array().unwrap();
        let reported: Vec<&str> = tuned.iter().map(|result| result["net"].as_str().unwrap()).collect();
        assert_eq!(reported.len(), short.len(), "pair DN{pair_no}: expected short nets {short:?}, tuned {reported:?}: {report}");
        assert!(short.iter().all(|name| reported.contains(name)), "pair DN{pair_no}: short nets {short:?} not all corrected, tuned {reported:?}: {report}");
        assert!(tuned.iter().all(|result| result["target"].as_i64() == Some(measured_target)), "{report}");
        let b = &s.project.boards[0];
        for (name, _) in &before {
            let len = coppercraft_drc::net_length(b, b.net(name).unwrap());
            assert!((len - measured_target).abs() <= 1000, "pair DN{pair_no} net {name} is {len} nm, not the measured target {measured_target} nm: {report}");
        }
    }
    let b = &s.project.boards[0];
    for net in 0..b.nets.len() {
        let id = pcb::NetId(net as u32);
        let len = coppercraft_drc::net_length(b, id);
        assert!((len - target).abs() <= 1000, "net {} is {len} nm, not {target} nm", b.net_name(id).unwrap_or("?"));
    }
    assert_eq!(matched(&s), 0);
    let world = World::new(b);
    for (i, pair) in pairs.iter().enumerate() {
        let (pos, neg) = (pair[0], pair[1]);
        let g = gap(&world, pos, neg);
        assert!((g - PAIR_GAP).abs() <= SLACK, "pair DN{} gap is {g} nm, not {PAIR_GAP} nm", i + 1);
        let (lo, hi) = spans[i];
        let local = lane_separation(&world, pos, neg, lo + 200_000, hi - 200_000);
        assert!(local + SLACK >= PAIR_GAP, "pair DN{} lanes come within {local} nm along the run, not {PAIR_GAP} nm", i + 1);
    }
    for i in 0..pairs.len() {
        for j in i + 1..pairs.len() {
            for &a in &pairs[i] {
                for &c in &pairs[j] {
                    let g = gap(&world, a, c);
                    assert!(g + SLACK >= CLEARANCE, "clearance from {} to {} is {g} nm", b.net_name(a).unwrap_or("?"), b.net_name(c).unwrap_or("?"));
                }
            }
        }
    }
    let after = coppercraft_drc::check(b);
    assert!(after.is_empty(), "DRC after tuning: {after:#?}");
}
