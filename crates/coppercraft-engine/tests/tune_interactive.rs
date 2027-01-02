//! Interactive length tuning as the app's T,R tool drives it: pcb.route.tune_length on one clicked
//! track (`item`, `from`, `to`), aimed at the longest net under the MatchedLengths rule.

use coppercraft_engine::Session;
use coppercraft_model::pcb;
use serde_json::{Value, json};

fn matched(s: &Session) -> usize {
    coppercraft_drc::check(&s.project.boards[0]).iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count()
}

#[test]
fn the_usb_4layer_pair_tuned_track_by_track_is_drc_clean() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/usb-4layer/design.json")).unwrap();
    let steps = script.as_array().unwrap();
    // The whole board up to its checks, but with the pair left untuned.
    let end = steps.iter().position(|c| c["command"] == "pcb.drc").unwrap();
    let board: Vec<Value> = steps[..end].iter().filter(|c| c["command"] != "pcb.route.tune_length").cloned().collect();
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(board)).unwrap();
    // Routed but not tuned: the 0.1 mm MatchedLengths rule catches the corner's extra length.
    assert_eq!(matched(&s), 1, "the routed pair should start out of tolerance");

    let b = &s.project.boards[0];
    let group = coppercraft_drc::length_groups(b).into_iter().next().expect("the pair is under the USB lengths rule");
    let net = group.nets.iter().min_by_key(|n| n.length).unwrap();
    let (short, target) = (net.net, net.target.clone().unwrap());
    let name = b.net_name(short).unwrap().to_string();

    // A refusal names the fix: a track of another net is not one to tune.
    let other = b.items.iter().find(|i| i.net.is_some_and(|n| n != short) && matches!(i.kind, pcb::Kind::Track { .. })).unwrap().id.0;
    let e = s.run("pcb.route.tune_length", json!({"net": name, "item": other})).unwrap_err().to_string();
    assert!(e.contains("is on"), "{e}");

    // The fixture's own silk-to-mask findings are not the tuner's doing: only new violations count.
    let before: Vec<String> = coppercraft_drc::check(&s.project.boards[0]).into_iter().map(|v| v.message).collect();

    // Click the longest tracks of the shorter net one after another, end to end, as a user would.
    for _ in 0..8 {
        let b = &s.project.boards[0];
        if coppercraft_drc::net_length(b, short) >= target - 1000 {
            break;
        }
        let mut tracks: Vec<(u64, f64)> = b.items.iter().filter(|i| i.net == Some(short)).filter_map(|i| match i.kind { pcb::Kind::Track { a, b, .. } => Some((i.id.0, a.distance(b))), _ => None }).collect();
        tracks.sort_by(|x, y| y.1.total_cmp(&x.1));
        let r = s.run("pcb.route.tune_length", json!({"item": tracks[0].0, "amplitude": "0.6mm"})).unwrap();
        let t = &r["tuned"][0];
        assert_eq!(t["target"], target, "the target is the longest net under the rule: {r}");
        assert!(t["after"].as_i64() > t["before"].as_i64(), "a click on the longest track adds length: {r}");
    }
    let v = coppercraft_drc::check(&s.project.boards[0]);
    let real: Vec<&String> = v.iter().filter(|v| !before.contains(&v.message)).map(|v| &v.message).collect();
    assert!(real.is_empty(), "DRC after tuning: {real:#?}");
    assert_eq!(matched(&s), 0);
}

#[test]
fn the_usb_4layer_pair_lengthened_together_keeps_its_skew_then_skew_tuning_evens_it() {
    let script: Value = serde_json::from_str(include_str!("../../../examples/usb-4layer/design.json")).unwrap();
    let steps = script.as_array().unwrap();
    let end = steps.iter().position(|c| c["command"] == "pcb.drc").unwrap();
    let board: Vec<Value> = steps[..end].iter().filter(|c| c["command"] != "pcb.route.tune_length").cloned().collect();
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(board)).unwrap();
    let before: Vec<String> = coppercraft_drc::check(&s.project.boards[0]).into_iter().map(|v| v.message).collect();
    let b = &s.project.boards[0];
    let pair = coppercraft_route::pairs(b).into_iter().next().expect("the board has a pair");
    let (lp, ln) = (coppercraft_drc::net_length(b, pair.pos), coppercraft_drc::net_length(b, pair.neg));
    let longest = |b: &pcb::Board, net| {
        let mut t: Vec<(u64, f64)> = b.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| match i.kind { pcb::Kind::Track { a, b, .. } => Some((i.id.0, a.distance(b))), _ => None }).collect();
        t.sort_by(|x, y| y.1.total_cmp(&x.1));
        t[0].0
    };
    let track = longest(b, pair.pos);

    // Not longer than both nets: the refusal points at skew tuning.
    let e = s.run("pcb.route.tune_length", json!({"item": track, "pair": pair.name, "target": lp.max(ln)})).unwrap_err().to_string();
    assert!(e.contains("skew tuning"), "{e}");

    // Round bumps add less length than square ones of the same height, so they stand higher.
    let routed = s.project.clone();
    for (corners, amplitude) in [("square", "0.3mm"), ("rounded", "0.6mm")] {
        s.project = routed.clone();
        // Both nets grow together on the clicked track and its partner, keeping their skew.
        let target = lp.max(ln) + 1_000_000;
        let r = s.run("pcb.route.tune_length", json!({"item": track, "pair": pair.name, "target": target, "amplitude": "0.5mm", "corners": corners})).unwrap();
        assert_eq!(r["tuned"].as_array().map(Vec::len), Some(2), "{r}");
        let b = &s.project.boards[0];
        let (np, nn) = (coppercraft_drc::net_length(b, pair.pos), coppercraft_drc::net_length(b, pair.neg));
        assert!((np.max(nn) - target).abs() <= 1000, "the longer net reaches the target: {np} {nn} {target}");
        assert!(((np - nn) - (lp - ln)).abs() <= 2000, "the skew is kept: before {} after {}", lp - ln, np - nn);
        let v = coppercraft_drc::check(b);
        let real: Vec<&String> = v.iter().filter(|v| v.kind != coppercraft_drc::Kind::MatchedLength && !before.contains(&v.message)).map(|v| &v.message).collect();
        assert!(real.is_empty(), "DRC after pair tuning: {real:#?}");

        // Skew tuning: a track of the shorter net matched to its partner.
        let (short, long) = if np < nn { (pair.pos, pair.neg) } else { (pair.neg, pair.pos) };
        let long_name = b.net_name(long).unwrap().to_string();
        for _ in 0..6 {
            let b = &s.project.boards[0];
            if coppercraft_drc::net_length(b, short) >= coppercraft_drc::net_length(b, long) - 1000 {
                break;
            }
            let t = longest(b, short);
            s.run("pcb.route.tune_length", json!({"item": t, "match_to": long_name, "amplitude": amplitude, "corners": corners})).unwrap();
        }
        assert_eq!(matched(&s), 0, "skew tuning evens the pair with {corners} corners");
    }
}

#[test]
fn four_pairs_tune_up_to_the_longest_net_in_the_group() {
    use coppercraft_model::geom::{mm, pt};
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Four downstream pairs"})).unwrap();
    let corners = [pt(0, 0), pt(mm(40.0), 0), pt(mm(40.0), mm(30.0)), pt(0, mm(30.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    for pair in 1..=4 {
        for (i, polarity) in ['+', '-'].into_iter().enumerate() {
            let id = s.project.new_id();
            let board = &mut s.project.boards[0];
            let net = pcb::NetId(board.nets.len() as u32);
            board.nets.push(pcb::Net { name: format!("DN{pair}_D{polarity}") });
            let y = mm(f64::from(pair) * 5.0 + i as f64 * 0.5);
            // A trombone adds three runs or nothing, so the pairs are millimetres apart.
            let length = mm(11.0 + 3.0 * f64::from(pair) + i as f64 * 2.5);
            board.items.push(pcb::Item { id, origin: None, net: Some(net), kind: pcb::Kind::Track {
                layer: pcb::Layer::Copper(0), a: pt(mm(5.0), y), b: pt(mm(5.0) + length, y), width: mm(0.2),
            }}.into());
        }
    }
    let nets: Vec<String> = s.project.boards[0].nets.iter().map(|net| format!("InNet('{}')", net.name)).collect();
    s.run("rules.set", json!({"name": "DN ports", "kind": "MatchedLengths", "scope1": nets.join(" or "), "values": {"TOLERANCE": "0.01mm"}})).unwrap();
    let target = mm(25.5);
    assert!(matched(&s) > 0);
    for pair in 1..=4 {
        // A prior meander can move the longest measured net by a few nanometres.
        let group = coppercraft_drc::length_groups(&s.project.boards[0]).into_iter().find(|group| group.rule == "DN ports").unwrap();
        let measured_target = group.nets[0].target.clone().unwrap();
        assert!((measured_target - target).abs() <= 1000, "unexpected drift in group target");
        let report = s.run("pcb.route.tune_length", json!({"pair": format!("DN{pair}_D"), "amplitude": "2mm", "style": "trombone"})).unwrap();
        let tuned = report["tuned"].as_array().unwrap();
        if pair < 4 {
            assert_eq!(tuned.len(), 2, "{report}");
        } else {
            assert!(!tuned.is_empty(), "{report}");
        }
        assert!(tuned.iter().all(|result| result["target"].as_i64() == Some(measured_target)), "{report}");
    }
    let board = &s.project.boards[0];
    for net in 0..board.nets.len() {
        assert!((coppercraft_drc::net_length(board, pcb::NetId(net as u32)) - target).abs() <= 1000);
    }
    assert_eq!(matched(&s), 0);
}

/// A routed D+/D- pair of coupled top-layer tracks with pads at both ends, with tracks of the
/// given lengths in mm. The tracks are 0.254 mm wide at a 0.254 mm gap (0.508 mm centres), the
/// starter DiffPairsRouting rule's width and gap, and the long side's extra length is uncoupled
/// within its MaxUncoupledLength.
fn pair_with_lengths(pos_mm: f64, neg_mm: f64) -> (Session, pcb::NetId, pcb::NetId, u64, u64) {
    use coppercraft_model::geom::{mm, pt};
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Skew"})).unwrap();
    let corners = [pt(0, 0), pt(mm(60.0), 0), pt(mm(60.0), mm(30.0)), pt(0, mm(30.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let mut tracks = [0u64; 2];
    for (i, (name, length)) in [("D+", pos_mm), ("D-", neg_mm)].into_iter().enumerate() {
        let y = 10.0 + i as f64 * 0.508;
        for x in [5.0, 5.0 + length] {
            s.run("pcb.place.pad", json!({"board": 0, "at": [format!("{x}mm"), format!("{y}mm")], "size": ["0.5mm", "0.1mm"], "shape": "rect", "name": name, "net": name})).unwrap();
        }
        let points = [[format!("5mm"), format!("{y}mm")], [format!("{}mm", 5.0 + length), format!("{y}mm")]];
        let r = s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": points, "width": "0.254mm", "net": name})).unwrap();
        tracks[i] = r["ids"][0].as_u64().unwrap();
    }
    (s, pcb::NetId(0), pcb::NetId(1), tracks[0], tracks[1])
}

/// Interactive skew tuning on an explicit short side: only that net grows to the longer one's length.
fn check_skew_tuning(label: &str, short_is_pos: bool, pos_mm: f64, neg_mm: f64) {
    use coppercraft_model::geom::mm;
    let (mut s, pos, neg, pos_track, neg_track) = pair_with_lengths(pos_mm, neg_mm);
    s.run("rules.set", json!({"name": "Skew", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": {"TOLERANCE": "0.1mm", "CHECKNETSINDIFFPAIR": "true"}})).unwrap();
    let b = &s.project.boards[0];
    let (short, long, short_track, long_track) =
        if short_is_pos { (pos, neg, pos_track, neg_track) } else { (neg, pos, neg_track, pos_track) };
    let short_name = b.net_name(short).unwrap().to_string();
    let long_name = b.net_name(long).unwrap().to_string();
    let (short_before, long_before) = (coppercraft_drc::net_length(b, short), coppercraft_drc::net_length(b, long));
    assert!(short_before < long_before, "{label}: the fixture has the wrong side short ({short_before} vs {long_before})");
    assert!((short_before - mm(if short_is_pos { pos_mm } else { neg_mm })).abs() <= 1000, "{label}: fixture short length");
    assert!((long_before - mm(if short_is_pos { neg_mm } else { pos_mm })).abs() <= 1000, "{label}: fixture long length");
    assert_eq!(matched(&s), 1, "{label}: the shorter net starts out of tolerance");
    let long_item = b.items.iter().find(|i| i.id.0 == long_track).expect("the long track").clone();
    let before_drc = coppercraft_drc::check(b);
    assert!(before_drc.iter().all(|v| v.kind == coppercraft_drc::Kind::MatchedLength), "{label}: fixture DRC before tuning: {before_drc:#?}");

    let r = s.run("pcb.route.tune_length", json!({"item": short_track, "match_to": long_name, "amplitude": "0.5mm"})).unwrap();
    let tuned = r["tuned"].as_array().unwrap();
    assert_eq!(tuned.len(), 1, "{label}: only the short net is tuned: {r}");
    assert_eq!(tuned[0]["net"].as_str(), Some(short_name.as_str()), "{label}: tuned the wrong net: {r}");
    assert_eq!(tuned[0]["before"].as_i64(), Some(short_before), "{label}: {r}");
    assert_eq!(tuned[0]["target"].as_i64(), Some(long_before), "{label}: {r}");

    let b = &s.project.boards[0];
    assert_eq!(coppercraft_drc::net_length(b, long), long_before, "{label}: the longer net moved");
    assert_eq!(b.items.iter().find(|i| i.id.0 == long_track), Some(&long_item), "{label}: the longer net's track changed");
    let short_after = coppercraft_drc::net_length(b, short);
    assert!((short_after - long_before).abs() <= 1000, "{label}: short net is {short_after}, long net is {long_before}");
    assert!(long_before - short_after <= mm(0.1), "{label}: still outside the rule tolerance");
    assert_eq!(matched(&s), 0, "{label}: the pair should be within tolerance");
    let after = coppercraft_drc::check(b);
    assert!(after.is_empty(), "{label}: DRC after skew tuning: {after:#?}");
}

#[test]
fn skew_tuning_lengthens_the_shorter_p_net_and_leaves_n_unchanged() {
    check_skew_tuning("P-short", true, 18.0, 20.0);
}

#[test]
fn skew_tuning_lengthens_the_shorter_n_net_and_leaves_p_unchanged() {
    check_skew_tuning("N-short", false, 20.0, 18.0);
}

/// A pair with D+ on the faster top layer and D- of the same length on an inner layer, 4 layers.
fn pair_on_two_layers() -> Session {
    use coppercraft_model::geom::{mm, pt};
    let mut s = coppercraft_engine::session();
    s.run("pcb.board.add", json!({"name": "Delay"})).unwrap();
    s.run("pcb.stackup.apply", json!({"stackup": "JLC04161H-7628"})).unwrap();
    let corners = [pt(0, 0), pt(mm(60.0), 0), pt(mm(60.0), mm(30.0)), pt(0, mm(30.0))];
    s.project.boards[0].outline = (0..4).map(|i| pcb::Edge::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    for (i, (name, layer)) in [("D+", 0), ("D-", 1)].into_iter().enumerate() {
        let id = s.project.new_id();
        let board = &mut s.project.boards[0];
        board.nets.push(pcb::Net { name: name.into() });
        let y = mm(10.0 + i as f64 * 10.0);
        let kind = pcb::Kind::Track { layer: pcb::Layer::Copper(layer), a: pt(mm(5.0), y), b: pt(mm(35.0), y), width: mm(0.2) };
        board.items.push(pcb::Item { id, origin: None, net: Some(pcb::NetId(i as u32)), kind }.into());
    }
    s
}

#[test]
fn a_rule_given_in_picoseconds_tunes_by_delay() {
    let mut s = pair_on_two_layers();
    let set = |s: &mut Session, values: Value| s.run("rules.set", json!({"name": "Skew", "kind": "MatchedLengths", "scope1": "InAnyDifferentialPair", "values": values}));
    set(&mut s, json!({"TOLERANCE": "0.1mm", "CHECKNETSINDIFFPAIR": "true"})).unwrap();
    assert_eq!(matched(&s), 0, "the two are the same length");
    let e = set(&mut s, json!({"DELAYTOLERANCE": "2mm"})).unwrap_err().to_string();
    assert!(e.contains("is not a time in picoseconds"), "{e}");
    // Giving the delay tolerance is enough to switch the rule to it.
    let r = set(&mut s, json!({"DELAYTOLERANCE": "0.002ns"})).unwrap();
    assert_eq!((&r["rule"]["values"]["USEDELAYUNITS"], &r["rule"]["values"]["DELAYTOLERANCE"]), (&json!("TRUE"), &json!("2")), "{r}");
    assert_eq!(matched(&s), 1, "D+ arrives first");
    let r = s.run("pcb.route.tune_length", json!({"pair": "D"})).unwrap();
    assert_eq!((r["tuned"].as_array().unwrap().len(), &r["pair"]["matched"], &r["pair"]["tolerance_ps"]), (1, &json!(true), &json!(2.0)), "{r}");
    assert!(r["pair"]["mismatch"].as_i64().unwrap() > 1_000_000, "the lengths now differ on purpose: {r}");
    assert_eq!(matched(&s), 0);
    // A length tolerance switches it back.
    set(&mut s, json!({"TOLERANCE": "0.1mm"})).unwrap();
    assert_eq!(matched(&s), 1);
}

#[test]
fn tuning_by_delay_needs_a_dk() {
    let mut s = pair_on_two_layers();
    s.run("rules.set", json!({"name": "Skew", "kind": "MatchedLengths", "values": {"DELAYTOLERANCE": 2}})).unwrap();
    for l in &mut s.project.boards[0].stack.layers {
        l.dielectric_constant = None;
    }
    let e = s.run("pcb.route.tune_length", json!({"net": "D+"})).unwrap_err().to_string();
    assert!(e.contains("has no Dk") && e.contains("pcb.stackup.layer"), "{e}");
}
