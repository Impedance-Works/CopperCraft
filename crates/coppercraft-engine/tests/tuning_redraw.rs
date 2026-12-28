//! Changing a length tuning pattern that came in from another tool: round a bend, short of its
//! target, or closer to other copper than ours would be drawn.

use super::tuning_patterns::{MM, board, faults, joined, line, pad, session};
use coppercraft_engine::Session;
use coppercraft_model::geom::pt;
use coppercraft_model::tuning::{Lane, Straight, Tuning, TuningCorners, TuningSettings};
use coppercraft_model::{Id, Origin};
use serde_json::json;

type At = (f64, f64);

/// Tracks of `net` through `path` between two pads, as a pattern's lane whose straight run was `base`.
fn lane(s: &mut Session, net: &str, path: &[At], base: &[At]) -> Lane {
    for (n, p) in [("a", path[0]), ("b", path[path.len() - 1])] {
        pad(s, n, net, p.0, p.1);
    }
    let members = path.windows(2).map(|w| Id(line(s, net, w[0], w[1]))).collect();
    let p = |p: At| pt((p.0 * 1e6).round() as i64, (p.1 * 1e6).round() as i64);
    Lane { base: base.windows(2).map(|w| Straight { a: p(w[0]), b: p(w[1]), width: 200_000 }).collect(), members }
}

/// Keep the lanes as an imported pattern with bumps of 1 mm that stand `space` apart.
fn import(s: &mut Session, lanes: Vec<Lane>, target: i64, space: i64) -> u64 {
    let id = s.project.new_id();
    let settings = TuningSettings { amplitude: MM, space, target: Some(target), corners: TuningCorners::Square, single_side: false, tolerance: 12_700_000, ..Default::default() };
    let origin = Some(Origin { file: "B.PcbDoc".into(), stream: "SmartUnions".into(), index: 0 });
    s.project.boards[0].tunings.push(Tuning { id, origin, settings, lanes });
    id.0
}

/// 20 mm round a corner, with one bump that makes it 22 mm.
fn bent(target: i64) -> (Session, u64) {
    let mut s = session();
    let l = lane(&mut s, "A", &[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (4.0, 1.0), (4.0, 0.0), (10.0, 0.0), (10.0, 10.0)], &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
    let id = import(&mut s, vec![l], target, 400_000);
    (s, id)
}

/// Run `pcb.tuning.set` and give the new length and what is missing.
fn set(s: &mut Session, id: u64, mut ask: serde_json::Value) -> (i64, i64) {
    ask["id"] = json!(id);
    let r = s.run("pcb.tuning.set", ask).unwrap();
    joined(board(s), id);
    (r["pattern"]["length"].as_i64().unwrap(), r["short"].as_i64().unwrap())
}

fn near(a: i64, b: i64) -> bool {
    (a - b).abs() < 1000
}

#[test]
fn a_pattern_round_a_bend_gets_bumps_on_each_part() {
    let (mut s, id) = bent(22 * MM);
    let (len, _) = set(&mut s, id, json!({"target": "34mm", "corners": "rounded"}));
    assert!(near(len, 34 * MM), "{len}");
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    let b = board(&s);
    let t = b.tuning(Id(id)).unwrap();
    assert_eq!(t.lanes[0].base.len(), 2);
    let off = |f: fn(i64, i64) -> bool| t.members().filter_map(|m| b.items.iter().find(|i| i.id == m)).filter_map(|i| coppercraft_model::tuning::ends(&i.kind)).any(|(p, _)| f(p.x, p.y));
    assert!(off(|x, y| x < 9 * MM && y.abs() > 100_000), "bumps before the bend");
    assert!(off(|x, y| y > 2 * MM && (x - 10 * MM).abs() > 100_000), "bumps after the bend");
    let e = s.run("pcb.tuning.set", json!({"id": id, "from": ["1mm", 0]})).unwrap_err().to_string();
    assert!(e.contains("round a bend"), "{e}");
}

#[test]
fn a_pair_round_a_bend_stays_a_pair() {
    let mut s = session();
    let lanes = [("D+", 0.0), ("D-", 0.4)].map(|(n, d)| {
        let run = [(0.0, -d), (10.0 + d, -d), (10.0 + d, 10.0)];
        lane(&mut s, n, &run, &run)
    });
    s.run("pcb.diff_pair.set", json!({"name": "D", "positive": "D+", "negative": "D-"})).unwrap();
    let id = import(&mut s, lanes.into(), 20 * MM, 400_000);
    let (len, _) = set(&mut s, id, json!({"target": "26mm"}));
    assert!(near(len, 26 * MM), "{len}");
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    let nets: Vec<i64> = board(&s).tunings[0].lanes.iter().map(|l| coppercraft_drc::net_length(board(&s), board(&s).lane_on(l).unwrap().0.unwrap())).collect();
    assert!(nets[1] - nets[0] <= 801_000, "the skew of the corner and no more: {nets:?}");
}

#[test]
fn a_pattern_short_of_its_target_keeps_its_length() {
    let (mut s, id) = bent(60 * MM);
    for ask in [json!({"corners": "45"}), json!({"style": "sawtooth"}), json!({"style": "accordion", "corners": "rounded"})] {
        let (len, short) = set(&mut s, id, ask.clone());
        assert!(near(len, 22 * MM) && near(short, 38 * MM), "{ask}: {len}, {short} short");
    }
    // A new size goes for the target, as far as it gets.
    let (len, short) = set(&mut s, id, json!({"amplitude": "0.8mm"}));
    assert!(len > 24 * MM && near(short, 60 * MM - len), "{len}, {short} short");
    assert!(faults(&mut s).is_empty(), "{:?}", faults(&mut s));
    // A new target must be reached.
    let e = s.run("pcb.tuning.set", json!({"id": id, "target": "200mm"})).unwrap_err().to_string();
    assert!(e.contains("short of the 200.000mm target"), "{e}");
}

#[test]
fn a_pattern_that_fills_its_run_keeps_its_length() {
    let (mut s, id) = bent(60 * MM);
    s.project.boards[0].tunings[0].settings.clip = false;
    for ask in [json!({"corners": "rounded"}), json!({"style": "sawtooth"})] {
        let (len, _) = set(&mut s, id, ask.clone());
        assert!(near(len, 22 * MM), "{ask}: {len}");
    }
    let (len, _) = set(&mut s, id, json!({"amplitude": "0.8mm"}));
    assert!(len > 24 * MM, "a new size fills the run: {len}");
}

/// The bump is nearer to the track over it than the clearance rule lets.
fn tight(space: i64) -> (Session, u64) {
    let mut s = session();
    let l = lane(&mut s, "A", &[(0.0, 0.0), (3.0, 0.0), (3.0, 1.0), (4.0, 1.0), (4.0, 0.0), (10.0, 0.0)], &[(0.0, 0.0), (10.0, 0.0)]);
    for (a, b) in [((0.0, 0.45), (2.4, 0.45)), ((4.6, 0.45), (10.0, 0.45)), ((0.0, -0.45), (10.0, -0.45)), ((2.4, 1.25), (4.6, 1.25))] {
        line(&mut s, "B", a, b);
    }
    let id = import(&mut s, vec![l], 12 * MM, space);
    (s, id)
}

fn too_close(s: &mut Session) -> usize {
    faults(s).iter().filter(|v| v["kind"] == "clearance").count()
}

#[test]
fn what_the_old_bumps_were_close_to_refuses_nothing() {
    let (mut s, id) = tight(800_000);
    let was = too_close(&mut s);
    assert!(was > 0);
    let (len, _) = set(&mut s, id, json!({"single_side": true}));
    assert!(near(len, 12 * MM), "{len}");
    assert!(too_close(&mut s) <= was);
}

/// With legs further apart than the old ones no new bump has room; the old one is no higher than
/// asked, so it stays.
#[test]
fn old_bumps_that_do_what_is_asked_stay() {
    let (mut s, id) = tight(1_200_000);
    let was = board(&s).items.clone();
    let r = s.run("pcb.tuning.set", json!({"id": id, "amplitude": "1.2mm"})).unwrap();
    assert_eq!((r["redrawn"].as_bool(), r["pattern"]["amplitude"].as_i64()), (Some(false), Some(1_200_000)), "{r}");
    assert!(board(&s).items == was);
    // Lower ones were asked for: the old one does not do.
    s.run("pcb.tuning.set", json!({"id": id, "amplitude": "0.9mm"})).unwrap_err();
}
