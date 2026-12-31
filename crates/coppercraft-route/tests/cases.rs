//! Small routing cases cut out of the example boards: one connection and the copper, pads and rules near it.
//!
//! `cases/<name>.json` holds the connection, what the router did with it when the case was made, and the components
//! and copper around it; `cases/<board>.board.json` holds what the cases of one example board share. They stand in
//! for routing the whole boards again, which `coppercraft-engine` does only when asked (see its `route_replay.rs`).
//! A case passes when the route still arrives, breaks no rule, leaves every other net as it was and is no longer
//! than it was. A better route passes: then the numbers in the case may be lowered.

mod checks;

use checks::{breaks, missing};
use coppercraft_model::Id;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{Board, Layer, NetId};
use coppercraft_route::{InteractiveRoute, Mode, Options, Start};
use serde_json::Value;
use std::path::Path;

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Route one case in each of its modes and say what is wrong with it.
fn route(dir: &Path, name: &str) -> Vec<String> {
    let case = read(&dir.join(format!("{name}.json")));
    let mut board = read(&dir.join(format!("{}.board.json", case["board"].as_str().unwrap())));
    for k in ["components", "items"] {
        board[k] = case[k].clone();
    }
    let board: Board = serde_json::from_value(board).unwrap_or_else(|e| panic!("{name}: {e}"));
    let n = |v: &Value| v.as_i64().unwrap();
    let at = |v: &Value| -> Point { pt(n(&v[0]), n(&v[1])) };
    let (from, to, layer, net) = (at(&case["from"]), at(&case["to"]), Layer::Copper(n(&case["layer"]) as u8), NetId(n(&case["net"]) as u32));
    let (broken, connected) = (breaks(&board), missing(&board, Some(net)));
    let mut wrong = vec![];
    for (label, mode) in [("walkaround", Mode::Walkaround), ("shove", Mode::Shove)] {
        // A case names the modes it runs in.
        let Some(expected) = case.get(label) else { continue };
        let mut route = InteractiveRoute::start(&board, Start::Point(from), Some(layer), Options { mode, ..Default::default() }).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(route.net(), Some(net), "{name}");
        let mut reached = false;
        for i in 1..=12 {
            reached = route.move_to(pt(from.x + (to.x - from.x) * i / 12, from.y + (to.y - from.y) * i / 12)).reached;
        }
        let proposal = route.commit();
        let mut after = board.clone();
        proposal.apply(&mut after, &mut (1u64 << 40..).map(Id));
        let (arrived, longest) = (expected[0].as_bool().unwrap(), n(&expected[1]));
        let length = proposal.tracks.iter().map(|t| ((t.a.x - t.b.x) as f64).hypot((t.a.y - t.b.y) as f64)).sum::<f64>() as i64 / 1000;
        let mut say = |what: String| wrong.push(format!("{name} {label}: {what}"));
        if arrived && !reached {
            say("no longer arrives".into());
        }
        for (kind, count) in breaks(&after) {
            if count > broken.get(&kind).copied().unwrap_or(0) {
                say(format!("breaks the {kind} rule"));
            }
        }
        if missing(&after, Some(net)) != connected {
            say("changes what another net connects".into());
        }
        if arrived && length > longest + longest / 1000 {
            say(format!("is {length} um long, was {longest}"));
        }
    }
    wrong
}

#[test]
fn every_case_routes_no_worse_than_when_it_was_cut_out() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).filter(|f| f.ends_with(".json") && !f.ends_with(".board.json")).map(|f| f[..f.len() - 5].to_string()).collect();
    names.sort();
    assert!(names.len() >= 14, "cases are missing from {}: {names:?}", dir.display());
    let wrong: Vec<String> = std::thread::scope(|s| {
        let runs: Vec<_> = names.iter().map(|name| s.spawn(|| route(&dir, name))).collect();
        runs.into_iter().flat_map(|r| r.join().unwrap()).collect()
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
