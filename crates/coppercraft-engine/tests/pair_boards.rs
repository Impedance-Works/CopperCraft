//! Routes differential pairs of real boards again the way a person does with the mouse: the live
//! tool from the first part to the second, then the command that commits it, then DRC against the
//! board without the pair. Widths, gaps and vias are those the board's rules give; the pours stay
//! and are filled again before and after. The pair starts on its pads' layer.
//!
//! Each pair is routed four times, with less and less help from the way it took before (see
//! [`Help`]). The last, without any, is what a person gets who clicks the first and the last pads,
//! and is the score that counts. A pair is clean when both nets are connected and DRC finds nothing
//! new on the board: no open net, no rule error and no length error.
//!
//! `COPPERCRAFT_PAIR_BOARDS` lists the projects with how many pairs to take from each,
//! `path=8:path=12`; without it nothing runs. The pairs are those of two nets with two pads each, in
//! an order made from their names only. `COPPERCRAFT_PAIR_HALF` (`work` or `sealed`) takes them from
//! one half of the names: tune on `work`, and look at `sealed` only for a final score. With
//! `sealed` or `COPPERCRAFT_PAIR_QUIET` only totals are printed. `COPPERCRAFT_PAIR_NAMES` (`a,b@v4`)
//! names the pairs instead (`@`: only on a board with that in its path), `COPPERCRAFT_PAIR_SKIP` (`a,b`) leaves some out before the choice and
//! `COPPERCRAFT_PAIR_ROWS` (`none`) keeps only some of the four rows. `COPPERCRAFT_PAIR_LIST` only
//! prints the choice, `COPPERCRAFT_PAIR_WHY` every step.
//!
//! A board whose rules give most of its pairs a width they were not routed at (or that has no pair
//! rule) says nothing about the router: it is scored, but listed apart.
//!
//! The build server gets files, not variables: the same settings can be lines of `pair_boards.txt` at
//! the top of the worktree (`BOARDS=$C/a.PrjPcb=8`, `$C` being the folder in `COPPERCRAFT_CORPUS`).
//! Do not commit that file. Times are of the thread's own work, so other jobs do not count.

use coppercraft_drc::{ItemRef, Kind};
use coppercraft_model::geom::{Point, pt};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_engine::Session;
use coppercraft_engine::commands::pcb_pair::Steering;
use coppercraft_model::rules::RuleKind;
use coppercraft_route::{InteractivePair, Pair, PairProposal, PairStart, SteerOptions};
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
    let layers = b.stack.copper_count();
    let pads = |c: &pcb::Component, net: NetId| -> Vec<(Point, Layer)> {
        c.footprint.items.iter().filter_map(|i| if let pcb::Kind::Pad(p) = &i.kind && p.net.or(i.net) == Some(net) { Some((c.placement.apply(p.at), c.board_layer(p.layer, layers))) } else { None }).collect()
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

/// Route the pair as a person does, once, at the sizes the rules give.
fn drive(b: &Board, j: &Job, way: &[Step], times: &mut Vec<f64>) -> Result<Routed, String> {
    let say = |t: String| if setting("WHY").is_some() { println!("    {}: {t}", j.pair.name) };
    // A pad through the board is on every layer: the tool chooses.
    let on = Some(j.from[0].1).filter(|l| matches!(l, Layer::Copper(_)));
    let mut r = Steering::new(InteractivePair::start(b, &PairStart::At(j.from[0].0), on, SteerOptions::default())?);
    say(format!("on {:?}, size {:?}, rules {:?}, via {:?} {}, widths {:?}, vias {:?}", r.pair().layer(), r.pair().size(), r.pair().rules(), r.pair().via(), r.pair().via_spacing(), r.pair().width_limits(), r.pair().via_limits()));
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
                found.ok_or_else(|| format!("no vias to {l:?} at step {} of {}: {why}", i + 1, way.len()))?;
            }
        }
        if r.pair().finished() {
            break;
        }
    }
    if way.is_empty() {
        r.finish(j.to[0].0)?;
        say(format!("found {:?}", r.stops()));
    }
    if !r.pair().finished() {
        let last = go(&mut r, j.to[0].0, times);
        r.click(j.to[0].0);
        if !r.pair().finished() {
            return Err(format!("{:.2} mm short of the last pads on {:?}, blocked by {:?}", last.end.distance(j.to[0].0) / 1e6, r.pair().layer(), last.blocked.iter().take(3).collect::<Vec<_>>()));
        }
    }
    let ends = r.pair().ends();
    let sent = json!({"board": 0, "from": [j.from[0].0.x, j.from[0].0.y], "layer": on.map(layer_word), "to_points": r.stops(), "partial": true});
    let near = |e: Point| j.to.iter().any(|p| p.0.distance(e) < 1e6);
    if near(ends[0]) && near(ends[1]) { Ok(Routed { shown: r.pair().placed(), sent }) } else { Err("finished on other pads".into()) }
}

/// How much of the way it took before a pair is routed with.
#[derive(Clone, Copy, PartialEq)]
enum Help {
    Exact,
    Moved,
    Layers,
    Nothing,
}

const ROWS: [(Help, &str, &str); 4] = [
    (Help::Exact, "exact", "exact corners and layer changes"),
    (Help::Moved, "moved", "the same, moved up to 0.3 mm"),
    (Help::Layers, "layers", "layer changes only"),
    (Help::Nothing, "none", "NONE (what a person gets)"),
];

impl Help {
    fn of(self, way: &[Step]) -> Vec<Step> {
        let mut h = 7u64;
        let mut rnd = || {
            h = h.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (h >> 33) as i64 % 600_001 - 300_000
        };
        match self {
            Help::Exact => way.to_vec(),
            Help::Moved => way.iter().map(|s| if let Step::To(p) = s { Step::To(pt(p.x + rnd(), p.y + rnd())) } else { *s }).collect(),
            Help::Layers => way.iter().enumerate().filter(|(i, s)| matches!(s, Step::Via(_)) || matches!(way.get(i + 1), Some(Step::Via(_)))).map(|(_, s)| *s).collect(),
            Help::Nothing => vec![],
        }
    }
}

fn layer_word(l: Layer) -> Value {
    if let Layer::Copper(n) = l { json!(n) } else { Value::Null }
}

type Errors = BTreeMap<(String, String), usize>;

fn is_length(kind: &str) -> bool {
    kind == "MatchedLength" || kind == "NetLength"
}

/// Every DRC error, by its kind and what tells it from the others. The words of an open net and of a
/// length name the pads and lengths of the moment, so there it is the net.
fn errors(b: &Board) -> Errors {
    let nets: HashMap<_, _> = b.items.iter().filter_map(|i| Some((i.id, b.net_name(i.net?)?))).collect();
    let mut out = Errors::new();
    for v in coppercraft_drc::check(b) {
        let kind = format!("{:?}", v.kind);
        let what = match (v.kind, v.items.first()) {
            (Kind::Unrouted, _) => v.message.split_once("net ").and_then(|m| m.1.split_once(": ")).map_or(v.message.clone(), |m| m.0.into()),
            (Kind::MatchedLength | Kind::NetLength, Some(ItemRef::Item(id))) => nets.get(id).map_or(v.message.clone(), |n| n.to_string()),
            _ => format!("{} at {:?}", v.message, v.at),
        };
        *out.entry((kind, what)).or_default() += 1;
    }
    out
}

/// What is in `now` more often than in `was`.
fn added(now: Errors, was: &Errors) -> Vec<(String, String)> {
    now.into_iter().filter(|(k, n)| *n > was.get(k).copied().unwrap_or(0)).map(|(k, _)| k).collect()
}

fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(((v.len() as f64 * p).ceil() as usize).saturating_sub(1)).copied().unwrap_or(0.0)
}

/// What became of the pairs with one amount of help.
#[derive(Default, Clone, Copy)]
struct Row {
    routed: usize,
    clean: usize,
    /// Of the clean pairs: those with a stretch thinner than the rule's width.
    thin: usize,
    /// Of the routed pairs that are not clean: those with nothing but length errors.
    lengths: usize,
}

#[derive(Default)]
struct Sum {
    pairs: usize,
    rows: [Row; 4],
    /// How many of the pairs were clean as they were before.
    before: usize,
    times: Vec<f64>,
}

fn quiet() -> bool {
    setting("QUIET").is_some() || setting("HALF").as_deref() == Some("sealed")
}

/// Repour what changed since `was` until nothing is out of date: a pour that made room lets the one
/// below it in, and the command fills each only once.
fn settle(b: &mut Board, was: &Board) {
    for _ in 0..5 {
        let ids = coppercraft_pour::stale_since(b, was);
        if ids.is_empty() {
            break;
        }
        let settings = coppercraft_pour::Settings::from_board(b);
        coppercraft_pour::repour_many(b, &ids, &settings).unwrap();
    }
}

/// One pair on its own copy of the design; its lines of the table.
fn one(full: &Session, j: &Job, sum: &Mutex<Sum>) {
    let mine = |i: &pcb::Item| (i.net == Some(j.pair.pos) || i.net == Some(j.pair.neg)) && matches!(i.kind, pcb::Kind::Track { .. } | pcb::Kind::Arc { .. } | pcb::Kind::Via(_));
    let had = &full.project.boards[0];
    let way = old_way(had, j);
    let mut b = Board::clone(had);
    b.items.retain(|i| !mine(i));
    settle(&mut b, had);
    let mut bare = full.clone();
    bare.refill_pours = true;
    bare.project.boards[0] = b.into();
    let b = &bare.project.boards[0];
    let before = errors(b);
    let was = added(errors(had), &before);
    let mut times = vec![];
    let rows = ROWS.map(|(help, short, _)| {
        if setting("ROWS").is_some_and(|r| !r.split(',').any(|r| r == short)) {
            return Row::default();
        }
        let t = worked();
        let said = drive(b, j, &help.of(&way), &mut times).and_then(|p| {
            let mut s = bare.clone();
            let laid = s.run("pcb.route.diff_pair", p.sent).map_err(|e| format!("the command refused: {e}"))?;
            assert_eq!(laid["ends"], json!(p.shown.ends.map(|e| [e.x, e.y])), "{}: the board got another pair than was shown", j.pair.name);
            let mut now = Board::clone(&s.project.boards[0]);
            settle(&mut now, b);
            Ok((added(errors(&now), &before), p.shown.numbers, thinned(&now, j)))
        });
        let row = said.as_ref().map_or(Row::default(), |(new, _, thin)| Row { routed: 1, clean: usize::from(new.is_empty()), thin: usize::from(new.is_empty() && *thin), lengths: usize::from(!new.is_empty() && new.iter().all(|(k, _)| is_length(k))) });
        if !quiet() {
            let note = match &said {
                Err(e) => format!("stuck: {e}"),
                Ok((new, n, _)) => format!("{} mismatch {:.2} mm, {:.0?} for {:?} ohm", if new.is_empty() { "CLEAN".into() } else { format!("{:?}", kinds(new)) }, n.difference as f64 / 1e6, n.impedance, n.target),
            };
            println!("  {:<24} {:>6} {:>6} {short:<6} {:5.0} s {note}", j.pair.name, j.parts[0], j.parts[1], (worked() - t) / 1e3);
            if let (Ok((new, _, _)), Some(_)) = (&said, setting("WHY")) {
                new.iter().take(8).for_each(|(k, m)| println!("    {} {short} new {k}: {m}", j.pair.name));
            }
        }
        row
    });
    if !quiet() {
        println!("  {:<24} before: {:?}; {}", j.pair.name, kinds(&was), sizes_said(had, j));
    }
    let mut t = sum.lock().unwrap();
    t.pairs += 1;
    t.before += usize::from(was.is_empty());
    for (all, r) in t.rows.iter_mut().zip(rows) {
        *all = Row { routed: all.routed + r.routed, clean: all.clean + r.clean, thin: all.thin + r.thin, lengths: all.lengths + r.lengths };
    }
    t.times.extend(times);
}

/// How many errors there are of each kind.
fn kinds(new: &[(String, String)]) -> BTreeMap<&str, usize> {
    let mut out = BTreeMap::new();
    new.iter().for_each(|(k, _)| *out.entry(k.as_str()).or_default() += 1);
    out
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
fn sizes_said(b: &Board, j: &Job) -> String {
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

/// Whether the pair has a track or arc thinner than its rule's width on that layer.
fn thinned(b: &Board, j: &Job) -> bool {
    let mut usual = HashMap::new();
    b.items.iter().filter(|i| i.net == Some(j.pair.pos) || i.net == Some(j.pair.neg)).any(|i| match &i.kind {
        pcb::Kind::Track { layer, width, .. } | pcb::Kind::Arc { layer, width, .. } => {
            *usual.entry(*layer).or_insert_with(|| coppercraft_route::pair_rules(b, &j.pair, Some(*layer)).width) > *width
        }
        _ => false,
    })
}

/// Whether the board's rules mean the pair as it was routed: it has a pair rule, and on some layer the
/// width that rule gives is the pair's own, give or take a quarter.
fn has_rule(b: &Board, j: &Job) -> bool {
    b.rules.iter().any(|r| r.enabled() && r.kind() == RuleKind::DiffPairsRouting)
        && sizes(b, j).iter().any(|(l, [w, _])| {
            let want = coppercraft_route::pair_rules(b, &j.pair, Some(*l)).width;
            (want - w).abs() * 4 <= *w
        })
}

/// A number made from a pair's name only, for an order nobody chose.
fn lot(name: &str) -> u64 {
    let h = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    (h ^ h >> 32).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// The pairs asked for by name, or `count` of those in the half asked for.
fn chosen(mut all: Vec<Job>, count: usize, path: &str) -> Vec<Job> {
    let listed = |set: &str| setting(set).map(|s| s.split(',').map(str::to_string).collect::<Vec<_>>());
    if let Some(names) = listed("NAMES") {
        let here: Vec<&str> = names.iter().filter_map(|n| n.split_once('@').map_or(Some(n.as_str()), |(n, on)| path.contains(on).then_some(n))).collect();
        all.retain(|j| here.contains(&j.pair.name.as_str()));
        return all;
    }
    let skip = listed("SKIP").unwrap_or_default();
    let half = setting("HALF").map(|h| match h.as_str() {
        "work" => 0,
        "sealed" => 1,
        _ => panic!("HALF is `work` or `sealed`, not `{h}`"),
    });
    all.retain(|j| !skip.contains(&j.pair.name) && half.is_none_or(|h| lot(&j.pair.name) >> 63 == h));
    all.sort_by_key(|j| lot(&j.pair.name));
    all.truncate(count);
    all
}

/// The board of a project, every pour filled by us, so that what is compared was poured alike.
fn opened(path: &str) -> Session {
    let mut s = coppercraft_engine::session();
    let altium = path.to_lowercase().ends_with(".prjpcb");
    s.run(if altium { "project.import_altium" } else { "project.open" }, json!({"path": path})).unwrap();
    let mut b = Board::clone(&s.project.boards[0]);
    coppercraft_pour::repour_all(&mut b).unwrap();
    s.project.boards[0] = b.into();
    s
}

fn table(name: &str, s: &Sum) {
    println!("{name}: {} pairs, {} clean as they were before", s.pairs, s.before);
    for ((_, _, what), r) in ROWS.iter().zip(s.rows) {
        println!("  {what:<34} {:>3} clean ({} at full width), {:>3} routed ({} with nothing but length errors)", r.clean, r.clean - r.thin, r.routed, r.lengths);
    }
}

#[test]
fn real_boards_route_their_pairs_again() {
    let Some(list) = setting("BOARDS") else {
        return coppercraft_skips::skip("real_boards_route_their_pairs_again", "a list of boards in pair_boards.txt");
    };
    let threads = setting("THREADS").and_then(|n| n.parse().ok()).unwrap_or(4);
    let mut totals = [Sum::default(), Sum::default()];
    for part in list.split(':') {
        let (path, count) = part.rsplit_once('=').map_or((part, usize::MAX), |(p, n)| (p, n.parse().unwrap()));
        let s = opened(path);
        let b = &s.project.boards[0];
        let all = jobs(b);
        let (n, ruled) = (all.len(), all.iter().filter(|j| has_rule(b, j)).count());
        let apart = ruled * 2 < n;
        let jobs = chosen(all, count, path);
        let names: Vec<_> = jobs.iter().map(|j| j.pair.name.as_str()).collect();
        println!("{path}: {} of {n} pairs{}, {ruled} with a usable pair rule{}", jobs.len(), if quiet() { String::new() } else { format!(": {names:?}") }, if apart { " (listed apart)" } else { "" });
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
        table(path, &s);
        println!("  {} moves p50 {:.1} ms, p95 {:.1} ms, worst {:.1} ms", s.times.len(), percentile(&mut s.times, 0.5), percentile(&mut s.times, 0.95), percentile(&mut s.times, 1.0));
        let t = &mut totals[usize::from(apart)];
        t.pairs += s.pairs;
        t.before += s.before;
        for (all, r) in t.rows.iter_mut().zip(s.rows) {
            *all = Row { routed: all.routed + r.routed, clean: all.clean + r.clean, thin: all.thin + r.thin, lengths: all.lengths + r.lengths };
        }
    }
    let [good, apart] = &totals;
    table("Boards with a usable pair rule", good);
    if apart.pairs > 0 {
        table("Apart, boards without one", apart);
    }
}
