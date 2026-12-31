//! Replays recorded cursor paths through the interactive router and measures what it did.
//!
//! `routes/*.json` are the scenes (written by `routes/gen.py`): a script that builds a board, where
//! the route starts, and every cursor position, click and layer change. Each scene runs in
//! Walkaround and Push, and every preview on the way is put on the board and checked with DRC and
//! the ratsnest. A second test strips the nets of the example boards one at a time and routes them
//! again. `routes/baseline.json` holds the results; a scene may get better but not worse.
//!
//! The second test takes long, so it runs only with `COPPERCRAFT_ROUTE_BOARDS=all`: in the run after
//! each merge into staging (`scripts/ci/full-tests.sh`), not for a pull request. The small cases in
//! `coppercraft-route` (`tests/cases.rs`) stand in for it everywhere else.
//!
//! `COPPERCRAFT_ROUTE_BASELINE=write` rewrites the baseline, `COPPERCRAFT_ROUTE_ONLY=push` runs the
//! scenes with that in their name, and `COPPERCRAFT_ROUTE_SHOTS=dir` saves a picture of each
//! scene's furthest point. Times are printed, never compared: they mean something only side by
//! side on one computer.

use crate::spread::spread;
use checks::{breaks, missing};
use coppercraft_drc::ratsnest;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_model::Id;
use coppercraft_route::{InteractiveRoute, Mode, Moved, Options, Proposal, Start};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[path = "../../coppercraft-route/tests/checks/mod.rs"]
mod checks;

const MODES: [(&str, Mode); 2] = [("walkaround", Mode::Walkaround), ("shove", Mode::Shove)];

#[derive(Deserialize)]
struct Scene {
    start: Value,
    path: Vec<Value>,
    /// The move whose preview the last one must match: the path comes back there.
    home: Option<usize>,
    board: Vec<Value>,
}

#[derive(Clone, Copy)]
enum Step {
    To(Point),
    Click,
    Via(Layer),
}

/// What a replay did, compared with the baseline. Counts of bad things may not go up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Score {
    /// Mouse moves, and how many of them got the track to the cursor.
    moves: usize,
    reached: usize,
    /// Previews that broke a rule that was not broken before, or joined or cut another net.
    bad_drc: usize,
    bad_nets: usize,
    /// The furthest route, committed: it arrived, and it broke nothing.
    done: bool,
    clean: bool,
    /// Coming back gave the same preview as before going out (true when the path does not return).
    back: bool,
}

/// What is only printed.
#[derive(Default)]
struct Extra {
    times: Vec<f64>,
    start_ms: f64,
    pushed: usize,
    stretch: f64,
    length: f64,
    kinds: BTreeMap<String, usize>,
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/routes")
}

fn point(v: &Value) -> Point {
    let c = |v: &Value| match v {
        Value::Number(n) => n.as_i64().unwrap(),
        v => {
            let s = v.as_str().unwrap();
            let (n, nm) = s.strip_suffix("mil").map(|n| (n, 25_400.0)).or_else(|| s.strip_suffix("mm").map(|n| (n, 1e6))).unwrap();
            (n.parse::<f64>().unwrap() * nm).round() as i64
        }
    };
    pt(c(&v[0]), c(&v[1]))
}

fn steps(path: &[Value], start: Point) -> Vec<Step> {
    let mut out = vec![];
    let mut last = start;
    for v in path {
        match v {
            Value::String(s) if s == "click" => out.push(Step::Click),
            Value::String(s) => out.push(Step::Via(if s == "via:bottom" { Layer::Copper(1) } else { Layer::Copper(0) })),
            Value::Object(o) => {
                let (to, n) = (point(&o["to"]), o["steps"].as_i64().unwrap());
                out.extend((1..=n).map(|i| Step::To(pt(last.x + (to.x - last.x) * i / n, last.y + (to.y - last.y) * i / n))));
                last = to;
            }
            v => {
                last = point(v);
                out.push(Step::To(last));
            }
        }
    }
    out
}

fn with(b: &Board, p: &Proposal) -> Board {
    let mut b = b.clone();
    p.apply(&mut b, &mut (1u64 << 40..).map(Id));
    b
}

fn dist(a: Point, b: Point) -> f64 {
    ((a.x - b.x) as f64).hypot((a.y - b.y) as f64) / 1e6
}

/// The board before the route, for telling what a route changed.
struct Before<'a> {
    board: &'a Board,
    breaks: BTreeMap<String, usize>,
    missing: BTreeMap<NetId, usize>,
    net: Option<NetId>,
}

impl<'a> Before<'a> {
    fn new(board: &'a Board, net: Option<NetId>) -> Self {
        Before { board, breaks: breaks(board), missing: missing(board, net), net }
    }
    /// New rule breaks by kind, and whether other nets kept their connections.
    fn compare(&self, p: &Proposal) -> (BTreeMap<String, usize>, bool) {
        let b = with(self.board, p);
        let new = breaks(&b).into_iter().filter_map(|(k, n)| Some((k.clone(), n.checked_sub(self.breaks.get(&k).copied().unwrap_or(0)).filter(|n| *n > 0)?))).collect();
        (new, missing(&b, self.net) == self.missing)
    }
}

fn begin(b: &Board, at: Point, layer: Layer, mode: Mode) -> InteractiveRoute {
    InteractiveRoute::start(b, Start::Point(at), Some(layer), Options { mode, ..Default::default() }).unwrap()
}

/// Feed the steps to a new route; `each` sees every preview. Returns the route, uncommitted.
fn drive(b: &Board, at: Point, layer: Layer, mode: Mode, steps: &[Step], x: &mut Extra, mut each: impl FnMut(&Proposal, &mut Extra)) -> InteractiveRoute {
    let t = Instant::now();
    let mut r = begin(b, at, layer, mode);
    x.start_ms = t.elapsed().as_secs_f64() * 1e3;
    for s in steps {
        match s {
            Step::To(p) => {
                let t = Instant::now();
                let prop = r.move_to(*p);
                x.times.push(t.elapsed().as_secs_f64() * 1e3);
                each(&prop, x);
            }
            Step::Click => r.fix(),
            Step::Via(l) => drop(r.switch_to(*l)),
        }
    }
    r
}

fn load(name: &str) -> Scene {
    serde_json::from_slice(&std::fs::read(dir().join(format!("{name}.json"))).unwrap()).unwrap()
}

fn build(name: &str, sc: &Scene) -> Board {
    let mut s = coppercraft_engine::session();
    s.run_script(&Value::Array(sc.board.clone())).unwrap_or_else(|e| panic!("{name}: {e}"));
    let b: Board = (*s.project.boards[0]).clone();
    assert_eq!(breaks(&b), BTreeMap::new(), "the scene {name} breaks rules before anything is routed");
    b
}

fn replay(name: &str, sc: &Scene, mode: Mode) -> (Score, Extra) {
    let b = build(name, sc);
    let at = point(&sc.start);
    let top = Layer::Copper(0);
    let before = Before::new(&b, begin(&b, at, top, mode).net());
    let (mut score, mut x) = (Score { back: true, ..Default::default() }, Extra::default());
    let all = steps(&sc.path, at);
    let mut seen: Vec<Proposal> = vec![];
    drive(&b, at, top, mode, &all, &mut x, |p, x| {
        let (new, nets) = before.compare(p);
        score.moves += 1;
        score.reached += p.reached as usize;
        score.bad_drc += !new.is_empty() as usize;
        score.bad_nets += !nets as usize;
        for (k, n) in new {
            let m = x.kinds.entry(k).or_default();
            *m = n.max(*m);
        }
        x.pushed = x.pushed.max(p.moved.len());
        seen.push(p.clone());
    });
    if let Some(h) = sc.home {
        score.back = seen.last() == seen.get(h);
    }
    // Commit where the path is furthest out: before its last leg when it comes back.
    let out = steps(&sc.path[..sc.path.len() - sc.home.is_some() as usize], at);
    let mut reached = false;
    let r = drive(&b, at, top, mode, &out, &mut Extra::default(), |p, _| reached = p.reached);
    let c = r.commit();
    let (new, nets) = before.compare(&c);
    (score.done, score.clean) = (reached, new.is_empty() && nets);
    x.length = c.tracks.iter().map(|t| dist(t.a, t.b)).sum();
    let len_of = |id: &Id| b.items.iter().find(|i| i.id == *id).map_or(0.0, |i| if let pcb::Kind::Track { a, b, .. } = &i.kind { dist(*a, *b) } else { 0.0 });
    x.stretch = c.moved.iter().map(|m| if let Moved::Line { ids, path, .. } = m { path.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>() - ids.iter().map(len_of).sum::<f64>() } else { 0.0 }).sum();
    if let Some(d) = std::env::var_os("COPPERCRAFT_ROUTE_SHOTS") {
        std::fs::create_dir_all(&d).unwrap();
        let png = coppercraft_render::board_png(&with(&b, &c), None, 1400).unwrap();
        std::fs::write(Path::new(&d).join(format!("{name}-{mode:?}.png").to_lowercase()), png).unwrap();
    }
    (score, x)
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 * p).ceil() as usize).saturating_sub(1)).copied().unwrap_or(0.0)
}

/// Compare with (or write) one section of the baseline, and return what got worse.
fn baseline(section: &str, now: &BTreeMap<String, Value>, worse: impl Fn(&Value, &Value) -> bool) -> Vec<String> {
    let path = dir().join("baseline.json");
    let mut all: BTreeMap<String, BTreeMap<String, Value>> = std::fs::read(&path).ok().map(|t| serde_json::from_slice(&t).unwrap()).unwrap_or_default();
    if std::env::var("COPPERCRAFT_ROUTE_BASELINE").is_ok_and(|v| v == "write") {
        all.entry(section.into()).or_default().extend(now.clone());
        let body: Vec<String> = all.iter().map(|(s, m)| format!(" {s:?}: {{\n{}\n }}", m.iter().map(|(k, v)| format!("  {k:?}: {v}")).collect::<Vec<_>>().join(",\n"))).collect();
        std::fs::write(&path, format!("{{\n{}\n}}\n", body.join(",\n"))).unwrap();
        return vec![];
    }
    let old = all.remove(section).unwrap_or_default();
    now.iter()
        .filter_map(|(k, v)| match old.get(k) {
            None => Some(format!("{k}: not in the baseline (run with COPPERCRAFT_ROUTE_BASELINE=write)")),
            Some(o) => worse(o, v).then(|| format!("{k}: was {o}, now {v}")),
        })
        .collect()
}

/// Ignore mode draws straight through everything, so the checks must object: to the route on top of
/// other tracks, and to a pushed track that lost its pads.
#[test]
fn the_checks_see_a_bad_route() {
    let sc = load("push3");
    let (s, x) = replay("push3", &sc, Mode::Ignore);
    assert!(s.bad_drc > 20 && !s.clean, "{s:?} {:?}", x.kinds);
    let b = build("push3", &sc);
    let id = b.items.iter().find(|i| matches!(i.kind, pcb::Kind::Track { a, .. } if a.x == 4_572_000)).unwrap().id;
    let mut p = begin(&b, point(&sc.start), Layer::Copper(0), Mode::Stop).proposal();
    let before = Before::new(&b, p.net);
    assert!(before.compare(&p).1);
    p.moved.push(Moved::Line { ids: vec![id], layer: Layer::Copper(0), width: 200_000, path: vec![pt(1_000_000, 25_000_000), pt(2_000_000, 25_000_000)] });
    assert!(!before.compare(&p).1);
}

#[test]
fn scenes_route_no_worse_than_the_baseline() {
    let only = std::env::var("COPPERCRAFT_ROUTE_ONLY").unwrap_or_default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir()).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "json") && !p.ends_with("baseline.json")).collect();
    files.sort();
    let mut now = BTreeMap::new();
    println!("{:<24} {:>9} {:>7} {:>8} {:>5} {:>5} {:>5} {:>6} {:>8} {:>7} {:>6} {:>6} {:>6} {:>6}", "scene", "reached", "bad drc", "bad nets", "done", "clean", "back", "pushed", "stretch", "length", "start", "p50", "p95", "max");
    for f in files {
        let name = f.file_stem().unwrap().to_str().unwrap().to_string();
        if !name.contains(&only) {
            continue;
        }
        let sc = load(&name);
        for (label, mode) in MODES {
            let (s, mut x) = replay(&name, &sc, mode);
            let key = format!("{name} {label}");
            println!(
                "{key:<24} {:>4}/{:<4} {:>7} {:>8} {:>5} {:>5} {:>5} {:>6} {:>8.2} {:>7.2} {:>6.1} {:>6.1} {:>6.1} {:>6.1} {}",
                s.reached, s.moves, s.bad_drc, s.bad_nets, s.done, s.clean, s.back, x.pushed, x.stretch, x.length, x.start_ms, percentile(&mut x.times, 0.5), percentile(&mut x.times, 0.95), percentile(&mut x.times, 1.0),
                if x.kinds.is_empty() { String::new() } else { format!("{:?}", x.kinds) }
            );
            now.insert(key, serde_json::to_value(&s).unwrap());
        }
    }
    let worse = baseline("scenes", &now, |o, n| {
        let (o, n): (Score, Score) = (serde_json::from_value(o.clone()).unwrap(), serde_json::from_value(n.clone()).unwrap());
        o.moves != n.moves || n.reached < o.reached || n.bad_drc > o.bad_drc || n.bad_nets > o.bad_nets || (o.done, o.clean, o.back) != (o.done && n.done, o.clean && n.clean, o.back && n.back)
    });
    assert!(worse.is_empty(), "worse than the baseline:\n{}", worse.join("\n"));
}

/// Build an example board, saving into a temporary folder and leaving the fab outputs out.
fn example(name: &str) -> Board {
    let script: Vec<Value> = serde_json::from_slice(&std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../examples/{name}/design.json"))).unwrap()).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let mut s = coppercraft_engine::session();
    for mut c in script {
        match c["command"].as_str().unwrap() {
            "outjob.run" => continue,
            "project.save" => c["params"]["path"] = json!(tmp.path().join("x.ccprj")),
            _ => {}
        }
        s.run_script(&json!([c])).unwrap();
    }
    (*s.project.boards[0]).clone()
}

/// How many connections of an example can be routed again, one at a time.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Sweep {
    cases: usize,
    done: usize,
    /// Arrived, and broke no rule and no other net.
    clean: usize,
}

#[test]
fn examples_route_again_no_worse_than_the_baseline() {
    // Written to stderr itself, so that the line shows although the test passes.
    let all = std::env::var("COPPERCRAFT_ROUTE_BOARDS").is_ok_and(|v| v == "all");
    let only = std::env::var("COPPERCRAFT_ROUTE_ONLY").unwrap_or_default();
    let said = match (all, only.is_empty()) {
        (false, _) => "Example boards re-routed: NONE. examples_route_again_no_worse_than_the_baseline did NOT run; COPPERCRAFT_ROUTE_BOARDS=all runs it.".into(),
        (true, true) => "Example boards re-routed: all.".into(),
        (true, false) => format!("Example boards re-routed: only those with {only:?} in their name."),
    };
    writeln!(std::io::stderr(), "{said}").unwrap();
    if !all {
        coppercraft_skips::skip("examples_route_again_no_worse_than_the_baseline", "COPPERCRAFT_ROUTE_BOARDS=all");
        return;
    }
    let mut now = BTreeMap::new();
    println!("{:<28} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}", "example", "cases", "done", "clean", "start", "p50", "p95", "max");
    let names: Vec<&str> = ["led-board", "rp2040-min", "usb-4layer", "usb-hub"].into_iter().filter(|name| name.contains(&only)).collect();
    let boards = spread(names, |name| {
        let full = example(name);
        let poured: Vec<NetId> = full.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Pour(_))).filter_map(|i| i.net).collect();
        let mut bare = full.clone();
        bare.items.retain(|i| !matches!(i.kind, pcb::Kind::Pour(_)));
        let mut nets: Vec<NetId> = bare.items.iter().filter(|i| matches!(i.kind, pcb::Kind::Track { .. })).filter_map(|i| i.net).filter(|n| !poured.contains(n)).collect();
        nets.sort();
        nets.dedup();
        (name, bare, nets)
    });
    let cases = boards.iter().flat_map(|board| MODES.map(|mode| (board, mode)));
    for (key, t, line) in spread(cases, |((name, bare, nets), (label, mode))| {
        let (mut t, mut x, mut start) = (Sweep::default(), Extra::default(), vec![]);
        for net in nets {
            let mut b = bare.clone();
            b.items.retain(|i| i.net != Some(*net) || !matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_)));
            let before = Before::new(&b, Some(*net));
            for r in ratsnest(&b).into_iter().filter(|r| r.net == *net) {
                for layer in [Layer::Copper(0), Layer::Copper(1)] {
                    // Both ends must be on this layer.
                    let on = |p| InteractiveRoute::start(&b, Start::Point(p), Some(layer), Options::default()).is_ok_and(|q| q.net() == Some(*net));
                    if !on(r.a) || !on(r.b) {
                        continue;
                    }
                    let path = [json!({"to": [r.b.x, r.b.y], "steps": 12})];
                    let mut reached = false;
                    let route = drive(&b, r.a, layer, mode, &steps(&path, r.a), &mut x, |p, _| reached = p.reached);
                    start.push(x.start_ms);
                    let (new, nets) = before.compare(&route.commit());
                    t.cases += 1;
                    for (k, n) in &new {
                        *x.kinds.entry(k.clone()).or_default() += n;
                    }
                    t.done += reached as usize;
                    t.clean += (reached && new.is_empty() && nets) as usize;
                }
            }
        }
        let key = format!("{name} {label}");
        let line = format!("{key:<28} {:>6} {:>6} {:>6} {:>6.1} {:>6.1} {:>6.1} {:>6.1} {:?}", t.cases, t.done, t.clean, percentile(&mut start, 0.5), percentile(&mut x.times, 0.5), percentile(&mut x.times, 0.95), percentile(&mut x.times, 1.0), x.kinds);
        (key, t, line)
    }) {
        println!("{line}");
        now.insert(key, serde_json::to_value(&t).unwrap());
    }
    let worse = baseline("examples", &now, |o, n| {
        let (o, n): (Sweep, Sweep) = (serde_json::from_value(o.clone()).unwrap(), serde_json::from_value(n.clone()).unwrap());
        o.cases != n.cases || n.done < o.done || n.clean < o.clean
    });
    assert!(worse.is_empty(), "worse than the baseline:\n{}", worse.join("\n"));
}
