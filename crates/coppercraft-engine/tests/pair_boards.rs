//! Routes differential pairs of real boards again the way a person does with the mouse: the live
//! tool from the first part to the second with the corners and layer changes the pair had before,
//! at the default sizes (then, when that does not work, at the width and gap it had, typed in, and
//! last pushing things aside: try 1, 2 and 3), then the command that commits it, then DRC against the board without it.
//!
//! `COPPERCRAFT_PAIR_BOARDS` lists the projects with how many pairs to take from each,
//! `path=8:path=12`; without it nothing runs. The pairs are those of two nets with two pads each,
//! in name order and evenly spaced; `COPPERCRAFT_PAIR_SHIFT` (0 to 1, default 0) moves the choice on by
//! that part of a step. `COPPERCRAFT_PAIR_NAMES` (`a,b`) names them instead. It is made before
//! anything is routed. `COPPERCRAFT_PAIR_SKIP` (`a,b`) leaves some out before the choice.
//! `COPPERCRAFT_PAIR_LIST` only prints the choice, `COPPERCRAFT_PAIR_WHY` every step.
//!
//! The build server gets files, not variables: the same settings can be lines of `pair_boards.txt` at
//! the top of the worktree (`BOARDS=$C/a.PrjPcb=8`, `$C` being the folder in `COPPERCRAFT_CORPUS`).
//! Do not commit that file. Times are of the thread's own work, so other jobs do not count.

use coppercraft_drc::Kind;
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_engine::Session;
use coppercraft_engine::commands::pcb_pair::Steering;
use coppercraft_route::{InteractivePair, Mode, Pair, PairProposal, PairStart, SteerOptions};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug)]
enum Step {
    To(Point),
    Via(Layer),
}

/// A pair to route: where its pads are on two parts, positive first.
struct Job {
    pair: Pair,
    from: [(Point, Layer); 2],
    to: [(Point, Layer); 2],
    parts: [String; 2],
}

fn mid(a: Point, b: Point) -> Point {
    pt((a.x + b.x) / 2, (a.y + b.y) / 2)
}

fn jobs(b: &Board) -> Vec<Job> {
    let pads = |c: &pcb::Component, net: NetId| -> Vec<(Point, Layer)> {
        c.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind && p.net.or(i.net) == Some(net) { Some((c.placement.apply(p.at), if c.placement.mirror && p.layer == Layer::Copper(0) { Layer::Copper(b.stack.copper_count() as u8 - 1) } else { p.layer })) } else { None }).collect()
    };
    let routed = |net| b.items.iter().any(|i| i.net == Some(net) && matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. }));
    let mut out = vec![];
    for pair in coppercraft_route::pairs(b) {
        let of = |net| -> Vec<(&str, (Point, Layer))> { b.components.iter().flat_map(|c| pads(c, net).into_iter().map(|p| (c.designator.as_str(), p))).collect() };
        let ([p0, p1], [n0, n1]) = (&of(pair.pos)[..], &of(pair.neg)[..]) else { continue };
        if !routed(pair.pos) || !routed(pair.neg) {
            continue;
        }
        let far = |a: &(&str, (Point, Layer)), b: &(&str, (Point, Layer))| a.1.0.distance(b.1.0);
        let (n0, n1) = if far(p0, n0) + far(p1, n1) <= far(p0, n1) + far(p1, n0) { (n0, n1) } else { (n1, n0) };
        out.push(Job { from: [p0.1, n0.1], to: [p1.1, n1.1], parts: [p0.0.into(), p1.0.into()], pair: pair.clone() });
    }
    out.sort_by(|a, b| a.pair.name.cmp(&b.pair.name));
    out
}

/// The way the pair took before: its corners half way between the two tracks, and its vias.
fn old_way(b: &Board, j: &Job) -> Vec<Step> {
    type Node = (Point, Layer);
    let mut next: HashMap<Node, Vec<Node>> = HashMap::new();
    let mut vias: Vec<(Point, f64)> = vec![];
    let own = |net| b.items.iter().filter(move |i| i.net == Some(net));
    for i in own(j.pair.pos) {
        let (layer, p, q) = match &i.kind {
            pcb::Kind::Track { layer, a, b, .. } => (*layer, *a, *b),
            pcb::Kind::Arc { layer, arc, .. } => {
                let f = arc.flatten(5_000);
                (*layer, f[0], f[f.len() - 1])
            }
            pcb::Kind::Via(v) => {
                vias.push((v.at, v.diameter as f64 / 2.0));
                continue;
            }
            _ => continue,
        };
        next.entry((p, layer)).or_default().push((q, layer));
        next.entry((q, layer)).or_default().push((p, layer));
    }
    let nodes: Vec<Node> = next.keys().copied().collect();
    let near = |a: Point, b: Point| a.distance(b) < 60_000.0;
    let start: Vec<Node> = nodes.iter().filter(|n| near(n.0, j.from[0].0)).copied().collect();
    let mut back: HashMap<Node, Node> = start.iter().map(|n| (*n, *n)).collect();
    let mut todo: VecDeque<Node> = start.into();
    let mut end = None;
    while let Some(n) = todo.pop_front() {
        if near(n.0, j.to[0].0) {
            end = Some(n);
            break;
        }
        // A track may end anywhere on a via.
        let through = |m: Point| vias.iter().any(|(at, r)| at.distance(n.0) < *r && at.distance(m) < *r);
        let hops = nodes.iter().filter(|m| through(m.0) || near(m.0, n.0) && m.1 == n.1).chain(&next[&n]);
        for m in hops.copied().collect::<Vec<_>>() {
            if let std::collections::hash_map::Entry::Vacant(e) = back.entry(m) {
                e.insert(n);
                todo.push_back(m);
            }
        }
    }
    let Some(mut n) = end else { return vec![] };
    let mut way = vec![n];
    while back[&n] != n {
        n = back[&n];
        way.push(n);
    }
    way.reverse();
    // Half way to the other net's copper there.
    let centre = |(p, l): Node| {
        own(j.pair.neg)
            .filter_map(|i| match &i.kind {
                pcb::Kind::Track { layer, a, b, .. } if *layer == l => Some(closest(p, *a, *b)),
                pcb::Kind::Via(v) if vias.iter().any(|(at, r)| at.distance(p) < *r) => Some(v.at),
                _ => None,
            })
            .min_by(|a, b| a.distance(p).total_cmp(&b.distance(p)))
            .filter(|q| q.distance(p) < 2_000_000.0)
            .map_or(p, |q| mid(p, q))
    };
    let mut out = vec![];
    for w in way.windows(2) {
        if w[0].1 != w[1].1 {
            out.push(Step::To(centre(w[0])));
            out.push(Step::Via(w[1].1));
        } else if w[0].0.distance(w[1].0) > 300_000.0 {
            out.push(Step::To(centre(w[1])));
        }
    }
    out
}

fn closest(p: Point, a: Point, b: Point) -> Point {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let t = (((p.x - a.x) as f64 * dx + (p.y - a.y) as f64 * dy) / (dx * dx + dy * dy).max(1.0)).clamp(0.0, 1.0);
    pt(a.x + (dx * t) as i64, a.y + (dy * t) as i64)
}

/// The spots a person tries for a layer change when the first is refused.
fn around(at: Point) -> impl Iterator<Item = Point> {
    let ring = move |r: f64| (0..8).map(move |k| {
        let a = f64::from(k) * std::f64::consts::FRAC_PI_4;
        pt(at.x + (r * a.cos()) as i64, at.y + (r * a.sin()) as i64)
    });
    std::iter::once(at).chain([0.4e6, 0.8e6].into_iter().flat_map(ring))
}

/// The pointer on the 0.05 mm grid.
fn snapped(p: Point) -> Point {
    let on = |v: i64| (v + 25_000).div_euclid(50_000) * 50_000;
    pt(on(p.x), on(p.y))
}

/// How long this thread has worked, in ms.
#[cfg(unix)]
fn worked() -> f64 {
    nix::time::clock_gettime(nix::time::ClockId::CLOCK_THREAD_CPUTIME_ID).map_or(0.0, |t| std::time::Duration::from(t).as_secs_f64() * 1e3)
}

#[cfg(not(unix))]
fn worked() -> f64 {
    0.0
}

/// A setting by its name without `COPPERCRAFT_PAIR_`: the variable, else the line in `pair_boards.txt`.
fn setting(name: &str) -> Option<String> {
    std::env::var(format!("COPPERCRAFT_PAIR_{name}")).ok().or_else(|| {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../pair_boards.txt")).ok()?;
        let folder = std::env::var("COPPERCRAFT_CORPUS").unwrap_or_default();
        text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('=').map(|v| v.replace("$C", &folder)))
    })
}

/// Move the pointer to `to` over ten places, noting how long each took in ms.
fn go(r: &mut Steering, to: Point, times: &mut Vec<f64>) -> PairProposal {
    let from = r.pair().anchor();
    let mut step = |i: i64| {
        let at = if i == 10 { to } else { snapped(pt(from.x + (to.x - from.x) * i / 10, from.y + (to.y - from.y) * i / 10)) };
        let t = worked();
        let p = r.show(at);
        times.push(worked() - t);
        p
    };
    (1..10).for_each(|i| drop(step(i)));
    step(10)
}

/// A pair that was steered to the end: what the tool shows, and what it gives the command.
struct Routed {
    shown: PairProposal,
    sent: Value,
}

/// Route the pair as a person does, one way and once. `typed`:
/// the width and gap to type on a layer, where they are not the default there.
fn drive(b: &Board, j: &Job, way: &[Step], mode: Mode, typed: &HashMap<Layer, [i64; 2]>, via: Option<(i64, i64)>, times: &mut Vec<f64>) -> Result<Routed, String> {
    let say = |t: String| if setting("WHY").is_some() { println!("    {} {mode:?}: {t}", j.pair.name) };
    let first = way.iter().find_map(|s| if let Step::Via(l) = s { Some(*l) } else { None });
    let on = if let l @ Layer::Copper(_) = j.from[0].1 { l } else { first.unwrap_or(if let l @ Layer::Copper(_) = j.to[0].1 { l } else { Layer::Copper(0) }) };
    let mut r = Steering::new(InteractivePair::start(b, &PairStart::At(j.from[0].0), Some(on), SteerOptions { mode, via, ..Default::default() })?);
    let size = |r: &mut Steering| {
        let _ = r.set("width:rule").and_then(|()| r.set("gap:rule"));
        if let Some([w, g]) = typed.get(&r.pair().layer()).filter(|s| (s[0] - r.pair().size().0).abs() > 2_000) {
            let _ = r.set(&format!("width:{w}")).and_then(|()| r.set(&format!("gap:{g}")));
        }
    };
    size(&mut r);
    say(format!("on {on:?}, size {:?}, rules {:?}, via {:?} {}", r.pair().size(), r.pair().rules(), r.pair().via(), r.pair().via_spacing()));
    for (i, s) in way.iter().enumerate() {
        match *s {
            Step::To(_) if matches!(way.get(i + 1), Some(Step::Via(_))) => {}
            Step::To(p) => {
                let q = go(&mut r, snapped(p), times);
                say(format!("corner {p:?}: reached {}, end {:?}, blocked {:?}", q.reached, q.end, q.blocked.iter().take(3).collect::<Vec<_>>()));
                r.click(snapped(p));
            }
            Step::Via(l) if l == r.pair().layer() => {}
            Step::Via(l) => {
                let at = if let Some(Step::To(p)) = i.checked_sub(1).map(|k| way[k]) { p } else { r.pair().anchor() };
                let mut why = String::new();
                let found = around(at).position(|p| {
                    go(&mut r, snapped(p), times);
                    r.change_layer(l).map_err(|e| why = e).is_ok()
                });
                say(format!("vias {at:?} to {l:?}: spot {found:?}, last at {:?} {why}", r.pair().anchor()));
                size(&mut r);
                found.ok_or_else(|| format!("no vias to {l:?} at step {} of {}: {why}", i + 1, way.len()))?;
            }
        }
        if r.pair().finished() {
            break;
        }
    }
    if !r.pair().finished() {
        let last = go(&mut r, j.to[0].0, times);
        r.click(j.to[0].0);
        if !r.pair().finished() {
            return Err(format!("{:.2} mm short of the last pads on {:?}, blocked by {:?}", last.end.distance(j.to[0].0) / 1e6, r.pair().layer(), last.blocked.iter().take(3).collect::<Vec<_>>()));
        }
    }
    let ends = r.pair().ends();
    let mut sent = json!({"board": 0, "from": [j.from[0].0.x, j.from[0].0.y], "layer": layer_word(on), "to_points": r.stops(), "mode": mode, "partial": true});
    if let Some((d, h)) = via {
        sent["via_size"] = json!(format!("{d}/{h}"));
    }
    let near = |e: Point| j.to.iter().any(|p| p.0.distance(e) < 1e6);
    if near(ends[0]) && near(ends[1]) { Ok(Routed { shown: r.pair().placed(), sent }) } else { Err("finished on other pads".into()) }
}

/// Every DRC error but those of nets that are not routed or tuned yet.
fn errors(b: &Board) -> Vec<(Kind, String)> {
    let later = |k: Kind| matches!(k, Kind::Unrouted | Kind::NetAntenna | Kind::UnconnectedPin | Kind::MatchedLength | Kind::NetLength | Kind::UnpouredPolygon | Kind::PolygonConnect);
    coppercraft_drc::check(b).into_iter().filter(|v| !later(v.kind)).map(|v| (v.kind, format!("{} at {:?}", v.message, v.at))).collect()
}

fn layer_word(l: Layer) -> Value {
    if let Layer::Copper(n) = l { json!(n) } else { Value::Null }
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 * p).ceil() as usize).saturating_sub(1)).copied().unwrap_or(0.0)
}

#[derive(Default)]
struct Sum {
    pairs: usize,
    done: usize,
    clean: usize,
    times: Vec<f64>,
}

/// One pair on its own copy of the design; the line of the table for it.
fn one(full: &Session, j: &Job, sum: &Mutex<Sum>) {
    let mine = |i: &pcb::Item| (i.net == Some(j.pair.pos) || i.net == Some(j.pair.neg)) && matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_));
    let way = old_way(&full.project.boards[0], j);
    if setting("WHY").is_some() {
        println!("    {} before: {}", j.pair.name, was(&full.project.boards[0], j));
    }
    let mut s = full.clone();
    let mut b = Board::clone(&s.project.boards[0]);
    b.items.retain(|i| !mine(i));
    s.project.boards[0] = b.clone().into();
    let before = errors(&b);
    let vias: Vec<_> = full.project.boards[0].items.iter().filter(|i| mine(i) && matches!(i.kind, pcb::Kind::Via(_))).map(|i| i.id).collect();
    let new = |b: &Board| errors(b).into_iter().filter(|e| !before.contains(e)).count();
    let mut whole = Board::clone(&full.project.boards[0]);
    whole.stripped.retain(|s| !vias.contains(&s.id));
    let bare = full.project.boards[0].stripped.len() - whole.stripped.len();
    let was_new = format!("the original: {} vias, {bare} without some inner pads, {} errors, {} if they had them all", vias.len(), new(&full.project.boards[0]), new(&whole));
    let mut times = vec![];
    let mut tries = vec![];
    let had = sizes(&full.project.boards[0], j);
    // The via size as well, from the list in the app.
    let via = full.project.boards[0].items.iter().filter(|i| mine(i)).find_map(|i| if let pcb::Kind::Via(v) = &i.kind { Some((v.diameter, v.hole)) } else { None });
    for (mode, typed, via) in [(Mode::Walkaround, &HashMap::new(), None), (Mode::Walkaround, &had, via), (Mode::HugPush, &had, via)] {
        tries.push(drive(&b, j, &way, mode, typed, via, &mut times));
        if tries.last().is_some_and(Result::is_ok) {
            break;
        }
    }
    let (n, last) = (tries.len(), tries.pop().unwrap());
    let done = last.is_ok();
    let said = last.and_then(|p| s.run("pcb.route.diff_pair", p.sent.clone()).map(|v| (p, v)).map_err(|e| format!("the command refused: {e}"))).map(|(p, laid)| {
        assert_eq!(laid["ends"], json!(p.shown.ends.map(|e| [e.x, e.y])), "{}: the board got another pair than was shown", j.pair.name);
        let new: Vec<_> = errors(&s.project.boards[0]).into_iter().filter(|e| !before.contains(e)).collect();
        let old = errors(&full.project.boards[0]);
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        new.iter().for_each(|(k, _)| *kinds.entry(format!("{k:?}")).or_default() += 1);
        if setting("WHY").is_some() {
            new.iter().take(8).for_each(|(_, m)| println!("    {} new: {m}", j.pair.name));
        }
        let also: Vec<_> = kinds.keys().filter(|k| old.iter().any(|(o, m)| format!("{o:?}") == **k && !before.contains(&(*o, m.clone())))).collect();
        let nums = p.shown.numbers;
        let note = format!("{kinds:?}{} mismatch {:.2} mm, {:.0?} for {:?} ohm", if also.is_empty() { String::new() } else { format!(" (the original had {also:?} too)") }, nums.difference as f64 / 1e6, nums.impedance, nums.target);
        (new.is_empty(), note)
    });
    let (clean, note) = said.unwrap_or_else(|e| (false, e));
    println!("  {:<24} {:>6} {:>6} {:<7} try {n} {:<5} worst {:6.1} ms: {note}", j.pair.name, j.parts[0], j.parts[1], if done { "routed" } else { "stuck" }, if clean { "clean" } else { "" }, percentile(&mut times, 1.0));
    println!("    {} {was_new}", j.pair.name);
    let mut t = sum.lock().unwrap();
    t.pairs += 1;
    t.done += usize::from(done);
    t.clean += usize::from(clean);
    t.times.extend(times);
}

/// The width and gap most of the pair had on each layer.
fn sizes(b: &Board, j: &Job) -> HashMap<Layer, [i64; 2]> {
    let tracks = |net| b.items.iter().filter(move |i| i.net == Some(net)).filter_map(|i| if let pcb::Kind::Track { layer, a, b, width } = &i.kind { Some((*layer, *a, *b, *width)) } else { None });
    let mut long: HashMap<Layer, (f64, [i64; 2])> = HashMap::new();
    for (l, p, q, w) in tracks(j.pair.pos) {
        let at = mid(p, q);
        let Some(off) = tracks(j.pair.neg).filter(|t| t.0 == l).map(|t| closest(at, t.1, t.2).distance(at) as i64).min() else { continue };
        if off - w < 500_000 && long.get(&l).is_none_or(|b| b.0 < p.distance(q)) {
            long.insert(l, (p.distance(q), [w, (off - w + 2_500) / 5_000 * 5_000]));
        }
    }
    long.into_iter().map(|(l, (_, s))| (l, s)).collect()
}

/// The sizes the pair had: how much track of each width on each layer, and its vias.
fn was(b: &Board, j: &Job) -> String {
    let mut m: BTreeMap<String, f64> = BTreeMap::new();
    for i in b.items.iter().filter(|i| i.net == Some(j.pair.pos)) {
        match &i.kind {
            pcb::Kind::Track { layer, a, b, width } => *m.entry(format!("{layer:?} {:.3}", *width as f64 / 1e6)).or_default() += a.distance(*b) / 1e6,
            pcb::Kind::Via(v) => *m.entry(format!("via {:.2}/{:.2}", v.diameter as f64 / 1e6, v.hole as f64 / 1e6)).or_default() += 1.0,
            _ => {}
        }
    }
    m.iter().map(|(k, v)| format!("{k}: {v:.1}")).collect::<Vec<_>>().join(", ")
}

/// The pairs asked for by name, or `count` of them evenly spaced.
fn chosen(mut all: Vec<Job>, count: usize) -> Vec<Job> {
    if let Some(names) = setting("NAMES") {
        let names: Vec<&str> = names.split(',').collect();
        return all.into_iter().filter(|j| names.contains(&j.pair.name.as_str())).collect();
    }
    let skip = setting("SKIP").unwrap_or_default();
    all.retain(|j| skip.split(',').all(|s| s != j.pair.name));
    let count = count.min(all.len());
    let shift: f64 = setting("SHIFT").and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let n = all.len();
    let picks: Vec<usize> = (0..count).map(|k| ((k as f64 + shift) * n as f64 / count as f64) as usize).collect();
    all.into_iter().enumerate().filter(|(i, _)| picks.contains(i)).map(|(_, j)| j).collect()
}

#[test]
fn real_boards_route_their_pairs_again() {
    let Some(list) = setting("BOARDS") else {
        return coppercraft_skips::skip("real_boards_route_their_pairs_again", "a list of boards in pair_boards.txt");
    };
    let threads = setting("THREADS").and_then(|n| n.parse().ok()).unwrap_or(4);
    for part in list.split(':') {
        let (path, count) = part.rsplit_once('=').map_or((part, usize::MAX), |(p, n)| (p, n.parse().unwrap()));
        let mut s = coppercraft_engine::session();
        let altium = path.to_lowercase().ends_with(".prjpcb");
        s.run(if altium { "project.import_altium" } else { "project.open" }, json!({"path": path})).unwrap();
        let mut b = Board::clone(&s.project.boards[0]);
        b.items.retain(|i| !matches!(i.kind, pcb::Kind::Pour(_)));
        let all = jobs(&b);
        s.project.boards[0] = b.into();
        let n = all.len();
        let jobs = chosen(all, count);
        println!("{path}: {} of {n} pairs: {:?}", jobs.len(), jobs.iter().map(|j| j.pair.name.as_str()).collect::<Vec<_>>());
        if setting("LIST").is_some() {
            continue;
        }
        let (sum, next) = (Mutex::new(Sum::default()), AtomicUsize::new(0));
        std::thread::scope(|sc| {
            for _ in 0..threads {
                let s = s.clone();
                let (jobs, sum, next) = (&jobs, &sum, &next);
                sc.spawn(move || while let Some(j) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) { one(&s, j, sum) });
            }
        });
        let mut s = sum.into_inner().unwrap();
        println!("{path}: {} of {} pairs routed, {} clean; {} moves p50 {:.1} ms, p95 {:.1} ms, worst {:.1} ms", s.done, s.pairs, s.clean, s.times.len(), percentile(&mut s.times, 0.5), percentile(&mut s.times, 0.95), percentile(&mut s.times, 1.0));
    }
}
