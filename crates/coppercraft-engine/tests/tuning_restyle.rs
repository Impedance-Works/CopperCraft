//! Another style for a placed pattern: sizes that suit it, the same side and net length.

use super::tuning_patterns::{board, faults, joined, line, pad, session};
use coppercraft_engine::{Sel, Session};
use coppercraft_model::Id;
use coppercraft_model::pcb::Kind;
use serde_json::json;

/// 60 mm of straight track with small sawtooth bumps of a typed size that make it 64 mm.
fn placed() -> (Session, u64) {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 60.0, 0.0);
    line(&mut s, "A", (0.0, 0.0), (60.0, 0.0));
    let r = s.run("pcb.route.tune_length", json!({"net": "A", "target": "64mm", "from": ["5mm", 0], "to": ["30mm", 0]})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    s.run("pcb.tuning.set", json!({"id": id, "style": "sawtooth", "amplitude": "0.6mm", "space": "0.3mm"})).unwrap();
    s.undo.clear();
    (s, id)
}

fn length(s: &Session) -> i64 {
    coppercraft_drc::net_length(board(s), board(s).net("A").unwrap())
}

/// Whether the bumps stand above the track, and below it.
fn sides(s: &Session, id: u64) -> (bool, bool) {
    let b = board(s);
    let ys: Vec<i64> = b.lane_items(&b.tuning(Id(id)).unwrap().lanes[0]).filter_map(|i| if let Kind::Track { a, .. } = i.kind { Some(a.y) } else { None }).collect();
    (ys.iter().any(|y| *y > 100_000), ys.iter().any(|y| *y < -100_000))
}

#[test]
fn another_style_gets_its_own_sizes_and_keeps_the_side_and_the_length() {
    let (mut s, id) = placed();
    let (was, side, copper) = (length(&s), sides(&s, id), board(&s).items.clone());
    for style in ["trombone", "accordion", "sawtooth"] {
        s.run("pcb.tuning.set", json!({"id": id, "style": style})).unwrap_or_else(|e| panic!("{style}: {e}"));
        assert!((length(&s) - was).abs() < 30_000, "{style}: {} was {was}", length(&s));
        let now = sides(&s, id);
        assert!(now.0 == side.0 && now.1 == side.1, "{style}: sides {now:?} were {side:?}");
        let t = board(&s).tuning(Id(id)).unwrap();
        assert_eq!(t.settings.target, Some(64_000_000), "the target stays");
        joined(board(&s), id);
        assert!(faults(&mut s).is_empty(), "{style}: {:?}", faults(&mut s));
    }
    for _ in 0..3 {
        s.run("edit.undo", json!({})).unwrap();
    }
    assert_eq!(board(&s).items, copper);
}

#[test]
fn a_style_with_no_room_keeps_the_old_bumps_and_says_how_much_is_missing() {
    let (mut s, id) = placed();
    // Copper just beyond the sawtooth, but for a short window with a little more height: a
    // trombone of three short runs fits there, and no longer one anywhere.
    let up = if sides(&s, id).0 { 1.0 } else { -1.0 };
    line(&mut s, "B", (0.5, 0.9 * up), (28.0, 0.9 * up));
    line(&mut s, "B", (28.0, 1.25 * up), (30.0, 1.25 * up));
    line(&mut s, "B", (30.0, 0.9 * up), (59.5, 0.9 * up));
    let copper = board(&s).items.clone();
    let b = board(&s);
    s.selection = b.tuning(Id(id)).unwrap().lanes[0].members.iter().map(|m| Sel::Board { board: 0, id: m.0 }).collect();
    let picked = s.selection.clone();
    let e = s.run("pcb.tuning.set", json!({"id": id, "style": "trombone"})).unwrap_err().to_string();
    assert_eq!(s.selection, picked, "the pattern stays picked");
    assert!(e.contains("No room for a trombone that reaches 64 mm. The longest that fits is ") && e.ends_with(" mm short. Nothing was changed."), "{e}");
    assert_eq!(board(&s).items, copper);
}

/// Square corners leave the inner lane of a coupled sawtooth shorter than the outer one.
#[test]
fn a_pair_is_never_left_further_apart_in_length_than_its_rule_allows() {
    let mut s = session();
    let mut first = 0;
    for (net, y) in [("D+", 0.0), ("D-", -0.4)] {
        pad(&mut s, "a", net, 0.0, y);
        pad(&mut s, "b", net, 30.0, y);
        let id = line(&mut s, net, (0.0, y), (30.0, y));
        first = if first == 0 { id } else { first };
    }
    s.run("rules.set", json!({"board": 0, "kind": "MatchedLengths", "name": "intra", "scope1": "InDifferentialPair('D')", "scope2": "All", "values": {"TOLERANCE": "0.02mm"}})).unwrap();
    let tune = |corners: &str| json!({"item": first, "pair": "D", "target": "34mm", "style": "sawtooth", "corners": corners});
    let copper = board(&s).items.clone();
    let e = s.run("pcb.route.tune_length", tune("square")).unwrap_err().to_string();
    assert!(e.contains("D+") && e.contains("D-") && e.contains("over the pair's 0.02 mm tolerance"), "{e}");
    assert_eq!(board(&s).items, copper, "nothing is laid");
    let r = s.run("pcb.route.tune_length", tune("rounded")).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    let copper = board(&s).items.clone();
    let e = s.run("pcb.tuning.set", json!({"id": id, "corners": "square"})).unwrap_err().to_string();
    assert!(e.contains("over the pair's 0.02 mm tolerance") && !e.contains("No room"), "{e}");
    assert_eq!(board(&s).items, copper);
}

#[test]
fn a_trombone_put_by_hand_grows_as_high_as_its_target_needs() {
    for pair in [false, true] {
        let mut s = session();
        let mut first = 0;
        for (net, y) in [("D+", 0.0), ("D-", -0.4)] {
            pad(&mut s, "a", net, 0.0, y);
            pad(&mut s, "b", net, 30.0, y);
            let id = line(&mut s, net, (0.0, y), (30.0, y));
            first = if first == 0 { id } else { first };
        }
        let mut params = json!({"item": first, "style": "trombone", "target": "36mm"});
        if pair {
            params["pair"] = json!("D");
        }
        let r = s.run("pcb.route.tune_length", params).unwrap();
        let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
        let got = s.run("pcb.tuning.list", json!({})).unwrap()["patterns"][0].clone();
        assert_eq!(got["size"], "auto", "{got}");
        assert_eq!(got["short"], 0, "pair {pair}: {got}");
        // The height kept with the pattern is one that draws it again.
        assert!(got["amplitude"].as_i64().unwrap() > 500_000, "{got}");
        s.run("pcb.tuning.set", json!({"id": id, "target": "35mm"})).unwrap();
        let got = s.run("pcb.tuning.list", json!({})).unwrap()["patterns"][0].clone();
        assert!(got["difference"].as_i64().unwrap().abs() < 1_000, "pair {pair}: {got}");
        assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    }
}

#[test]
fn a_new_height_keeps_the_corner_radius_of_an_accordion() {
    let mut s = session();
    pad(&mut s, "a", "A", 0.0, 0.0);
    pad(&mut s, "b", "A", 60.0, 0.0);
    let track = line(&mut s, "A", (0.0, 0.0), (60.0, 0.0));
    let r = s.run("pcb.route.tune_length", json!({"net": "A", "target": "150mm", "item": track, "from": ["5mm", 0], "to": ["30mm", 0], "amplitude": "1mm", "spacing": "0.6mm", "corners": "mitered_arcs", "miter": 50})).unwrap();
    let id = r["tuned"][0]["patterns"][0].as_u64().unwrap();
    let radii = |s: &Session| {
        let mut all: Vec<i64> = board(s).items.iter().filter_map(|i| if let Kind::Arc { arc, .. } = i.kind { Some(arc.radius) } else { None }).collect();
        all.sort_unstable();
        (all[all.len() / 2], length(s))
    };
    let was = radii(&s);
    s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.4mm", "keep_run": true})).unwrap();
    let now = radii(&s);
    assert_eq!(now.0, was.0, "the usual corner radius");
    assert!(now.1 > was.1, "higher bumps are longer");
    joined(board(&s), id);
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
}
