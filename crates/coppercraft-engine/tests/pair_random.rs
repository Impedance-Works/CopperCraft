//! Differential pairs over random boards with random stops: what goes through is clean by DRC, joins
//! what it says it joins, and is taken back whole. A failure prints the seed of its case.

use super::diff_pair::{corner_session, p, routed, session};
use super::pair_copper::{track, via_at, wrong};
use coppercraft_engine::Session;
use coppercraft_model::geom::mm;
use coppercraft_model::pcb::{Kind, Layer};
use coppercraft_model::rules::RuleKind;
use serde_json::{Value, json};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn f(&mut self, a: f64, b: f64) -> f64 {
        ((a + (b - a) * (self.next() % 10_000) as f64 / 10_000.0) * 100.0).round() / 100.0
    }
    fn n(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A board with random GND and CC copper and keepouts, clean before the pair goes on.
fn random_board(g: &mut Rng, turned: bool, crowded: bool) -> Session {
    let mut s = if turned { corner_session() } else { session() };
    for _ in 0..if crowded { 16 } else { 6 } + g.n(8) {
        let before = s.project.clone();
        let (x, y) = (g.f(6.0, 22.5), g.f(1.0, 19.0));
        match g.n(6) {
            0 | 1 if crowded => {
                let (d, h) = [("0.5mm", "0.2mm"), ("0.8mm", "0.4mm"), ("1.2mm", "0.6mm"), ("1.6mm", "0.3mm")][g.n(4) as usize];
                let net = ["GND", "CC"][g.n(2) as usize];
                s.run("pcb.place.via", json!({"board": 0, "at": [mm(x), mm(y)], "diameter": d, "hole": h, "net": net})).unwrap();
            }
            0 | 1 => via_at(&mut s, [x, y], "GND"),
            2..=4 => {
                let (dx, dy) = (g.f(-3.0, 3.0), g.f(-3.0, 3.0));
                let l = g.n(2) as u8;
                track(&mut s, l, &[[x, y], [(x + dx).clamp(1.0, 23.0), (y + dy).clamp(1.0, 19.0)]], "GND");
            }
            _ => {
                let l = if g.n(2) == 0 { "all" } else { "top" };
                s.run("pcb.place.keepout", json!({"board": 0, "a": [mm(x), mm(y)], "b": [mm(x + 0.8), mm(y + 0.8)], "layer": l})).unwrap();
            }
        }
        if !wrong(&s).is_empty() {
            s.project = before;
        }
    }
    s
}

fn random_stops(g: &mut Rng, settings: bool, crowded: bool) -> Vec<Value> {
    let mut out = vec![];
    for _ in 0..1 + g.n(4) {
        if settings && g.n(3) == 0 {
            let all = ["corner:45", "corner:arc45", "corner:90", "corner:arc90", "corner:any", "arc_radius:0.5mm", "arc_radius:2mm", "arc_radius:rule", "via_size:0.8mm/0.4mm", "via_size:0.5mm/0.3mm", "width:0.2mm", "width:rule", "gap:0.3mm", "gap:rule", "gather:2mm", "via_spacing:1.2mm", "mode:shove", "mode:walkaround", "mode:hug_push", "mode:stop", "ground_vias:on", "ground_vias:off"];
            out.push(json!(all[g.n(all.len() as u64) as usize]));
        }
        if g.n(6) == 0 {
            out.push(json!("flip"));
        }
        out.push(json!([mm(g.f(1.0, 29.0)), mm(g.f(1.0, 19.0))]));
        if g.n(if crowded { 2 } else { 3 }) == 0 {
            out.push(json!("via"));
        }
        if g.n(8) == 0 {
            out.push(json!("back"));
        }
    }
    if g.n(3) > 0 {
        out.push(json!("U1"));
    }
    out
}

/// What is unrouted, but for the ground vias of `laid`: these boards have no ground copper that they
/// could be sure to join. The antenna check is off: a stray via on a loose track is listed there and
/// not here, until a new ground via ends the track.
fn unrouted(s: &Session, laid: &[Value]) -> Vec<String> {
    let new = |i: &coppercraft_drc::ItemRef| matches!(i, coppercraft_drc::ItemRef::Item(id) if laid.contains(&json!(id.0)));
    let mut b = s.project.boards[0].clone();
    b.rules.iter_mut().filter(|r| r.kind() == RuleKind::NetAntennae).for_each(|r| r.set_enabled(false));
    coppercraft_drc::check(&b).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::Unrouted && !v.items.iter().all(new)).map(|v| v.message).collect()
}

/// Which random cases to run.
#[derive(Default, Clone, Copy)]
struct Fuzz {
    /// Settings change on the way.
    settings: bool,
    /// The automatic route.
    auto: bool,
    /// More copper, vias of many sizes, and only the modes that push.
    crowded: bool,
}

/// What DRC finds wrong with what the command laid. A size the stops asked for off the rules is
/// right when the result says so.
fn faults(s: &Session, r: &Value) -> std::collections::BTreeMap<String, Vec<String>> {
    let (mut w, warned) = (wrong(s), r["warnings"].as_array().map_or(0, Vec::len));
    let size = |k: &String| ["Width", "Hole", "AnnularRing", "ViaSize"].contains(&k.as_str());
    if w.keys().filter(|k| size(k)).count() <= warned {
        w.retain(|k, _| !size(k));
    }
    w
}

/// The seed of case `k` of a run.
fn seed_of(k: u64, salt: u64) -> u64 {
    0x9E37_79B9_7F4A_7C15 ^ (k + 1).wrapping_mul(salt)
}

/// One run at a time: each case has a time limit, and a run has four threads already.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn fuzz(how: Fuzz, cases: impl IntoIterator<Item = u64>, salt: u64) {
    let _turn = TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let cases: &Vec<u64> = &cases.into_iter().collect();
    let Fuzz { settings, auto, crowded } = how;
    let threads = 4;
    let out: Vec<(String, u64)> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..threads).map(|t| sc.spawn(move || {
            let mut notes: Vec<(String, u64)> = vec![];
            for &k in cases.iter().skip(t).step_by(threads) {
                let seed = seed_of(k, salt);
                let mut g = Rng(seed);
                (0..5).for_each(|_| { g.next(); });
                let turned = g.n(2) == 0;
                let board_from = g.0;
                let mut s = random_board(&mut g, turned, crowded);
                let before = s.project.clone();
                let was_open = unrouted(&s, &[]).into_iter().filter(|m| !m.contains("net D")).count();
                let mode = if crowded { ["shove", "hug_push"][g.n(2) as usize] } else { ["walkaround", "shove", "hug_push", "stop"][g.n(4) as usize] };
                let corner = ["45", "arc45", "90", "arc90", "any"][g.n(5) as usize];
                let (cmd, v) = if auto {
                    ("pcb.route.auto_route.pair", json!({"from": "J1", "to": "U1"}))
                } else {
                    ("pcb.route.diff_pair", json!({"from": "J1", "to_points": random_stops(&mut g, settings, crowded), "mode": mode, "corner": corner, "partial": g.n(4) > 0, "ground_vias": g.n(4) == 0}))
                };
                let started = std::time::Instant::now();
                let r = s.run(cmd, v.clone());
                let mut ms = started.elapsed().as_millis() as u64;
                if ms > 5000 {
                    // A busy machine can stretch one run: time the case again from the same board.
                    let mut again = random_board(&mut Rng(board_from), turned, crowded);
                    let started = std::time::Instant::now();
                    let _ = again.run(cmd, v.clone());
                    ms = ms.min(started.elapsed().as_millis() as u64);
                }
                if ms > 5000 { notes.push((format!("SLOW {ms} ms"), k)); }
                match r {
                    Err(e) => {
                        notes.push(("refused".into(), k));
                        if s.project != before { notes.push(("FAILED COMMAND CHANGED THE PROJECT".into(), k)); }
                        let e = e.to_string();
                        // The router should have seen it before the last check did.
                        if e.contains("was not laid") { notes.push(("CAUGHT BY THE LAST CHECK".into(), k)); eprintln!("GATE {k} seed {seed:#x} {v} {e}"); }
                        if e.len() < 20 { notes.push((format!("SHORT ERROR {e}"), k)); }
                    }
                    Ok(r) => {
                        let w = faults(&s, &r);
                        notes.push(("ok".into(), k));
                        if !w.is_empty() {
                            let kinds: Vec<String> = w.iter().map(|(a, b)| format!("{a}x{}", b.len())).collect();
                            eprintln!("WRONG {k} seed {seed:#x} {kinds:?} {v} first {:?}", w.values().next().unwrap()[0]);
                            notes.push(("WRONG COPPER".into(), k));
                        }
                        let done = auto || r["finished"] == json!(true);
                        if done { notes.push(("finished".into(), k)); }
                        if done && !(routed(&s, "D+") && routed(&s, "D-")) { notes.push(("FINISHED BUT OPEN".into(), k)); eprintln!("OPEN {k} seed {seed:#x} {v}"); }
                        if !done && routed(&s, "D+") && routed(&s, "D-") { notes.push(("routed, not said".into(), k)); }
                        if !auto && r["reached"] == json!(true) && !done && v["to_points"].as_array().unwrap().last() == Some(&json!("U1")) { notes.push(("REACHED U1 NOT FINISHED".into(), k)); eprintln!("REACHED {k} seed {seed:#x} {v}"); }
                        let open = unrouted(&s, r["ids"].as_array().map_or(&[], Vec::as_slice)).into_iter().filter(|m| !m.contains("net D")).count();
                        if open > was_open { notes.push(("OTHER NET OPENED".into(), k)); eprintln!("OPENED {k} seed {seed:#x} {v}"); }
                        if s.project.boards[0].components != before.boards[0].components { notes.push(("PART MOVED".into(), k)); }
                        if !r["moved"].as_array().is_none_or(Vec::is_empty) { notes.push(("pushed".into(), k)); }
                        if s.project.boards[0] == before.boards[0] { notes.push(("nothing changed".into(), k)); if r["ids"].as_array().is_none_or(|i| !i.is_empty()) { notes.push(("IDS OF NOTHING".into(), k)); } continue; }
                        s.run("edit.undo", json!({})).unwrap();
                        if s.project.boards[0] != before.boards[0] { notes.push(("UNDO NOT EXACT".into(), k)); }
                    }
                }
            }
            notes
        })).collect();
        hs.into_iter().flat_map(|h| h.join().expect("a case panicked")).collect()
    });
    let mut sum = std::collections::BTreeMap::<String, Vec<u64>>::new();
    out.into_iter().for_each(|(a, k)| sum.entry(a).or_default().push(k));
    let seeds = |k: &[u64]| k.iter().take(8).map(|k| format!("{k} (seed {:#x})", seed_of(*k, salt))).collect::<Vec<_>>().join(", ");
    for (a, k) in &sum {
        eprintln!("FUZZ settings {settings} auto {auto} crowded {crowded}: {a}: {} {}", k.len(), seeds(k));
    }
    let bad: Vec<String> = sum.iter().filter(|(a, _)| a.chars().take(5).all(|c| !c.is_lowercase())).map(|(a, k)| format!("{a}: {}", seeds(k))).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn random_pairs_with_the_same_settings_throughout() {
    fuzz(Fuzz::default(), 0..400, 0x1234_5677);
}

#[test]
fn random_pairs_with_settings_changed_on_the_way() {
    fuzz(Fuzz { settings: true, ..Default::default() }, 0..400, 0x7654_3211);
}

#[test]
fn random_pairs_pushing_through_vias_of_other_sizes() {
    fuzz(Fuzz { settings: true, crowded: true, auto: false }, 0..400, 0x3141_5927);
}

/// Cases of longer runs where a pushed via came too near the hole of a new ground via, went over the
/// edge of the board or came off copper that touched it, and only the last check saw it.
#[test]
fn random_pairs_where_a_pushed_via_went_wrong_before() {
    fuzz(Fuzz::default(), FOUND, 0x2234_5679);
    fuzz(Fuzz { settings: true, ..Default::default() }, FOUND, 0x8654_3213);
    fuzz(Fuzz { settings: true, crowded: true, auto: false }, FOUND, 0x4141_5929);
}

/// Cases that took up to 20 seconds each: what a search looks at of the pair's own copper was not
/// counted as work, so it did not stop in time.
#[test]
fn random_pairs_that_were_slow_before() {
    fuzz(Fuzz::default(), [866], 0x2234_5679);
    fuzz(Fuzz { settings: true, ..Default::default() }, [1922], 0x8654_3213);
    fuzz(Fuzz { settings: true, crowded: true, auto: false }, [152, 207, 918], 0x4141_5929);
}

const FOUND: [u64; 11] = [476, 1138, 1212, 1346, 1399, 1733, 1929, 2095, 2413, 2866, 2880];

#[test]
fn random_auto_pairs() {
    fuzz(Fuzz { auto: true, ..Default::default() }, 0..200, 0x0BAD_CAFF);
}

/// The app's session against the command, with the cursor wandering between clicks.
#[test]
fn random_steering_gives_the_commands_copper() {
    use coppercraft_engine::commands::pcb_pair::Steering;
    use coppercraft_route::{InteractivePair, PairStart, SteerOptions};
    let (mut same, mut differ, mut refused, mut empty) = (0, vec![], vec![], 0);
    for k in 0..500u64 {
        let seed = 0xA5A5_1234_9876_0001 ^ (k + 1).wrapping_mul(0x51_7CC1_B727_2203);
        let mut g = Rng(seed);
        (0..5).for_each(|_| { g.next(); });
        let turned = g.n(2) == 0;
        let mut s = random_board(&mut g, turned, false);
        let mode = ["walkaround", "shove", "hug_push", "stop"][g.n(4) as usize];
        let corner = ["45", "arc45", "90", "arc90", "any"][g.n(5) as usize];
        let opts = SteerOptions { mode: serde_json::from_value(json!(mode)).unwrap(), corner: serde_json::from_value(json!(corner)).unwrap(), ..Default::default() };
        let b = &s.project.boards[0];
        let mut r = Steering::new(InteractivePair::start(b, &PairStart::At(p(4.0, 9.75)), None, opts).unwrap());
        for _ in 0..1 + g.n(5) {
            for _ in 0..g.n(4) {
                r.show(p(g.f(1.0, 29.0), g.f(1.0, 19.0)));
            }
            match g.n(8) {
                0 => r.flip(),
                1 => { r.back(); }
                2 => { let _ = r.change_layer(Layer::Copper(g.n(2) as u8)); }
                3 => { let _ = r.set(["corner:arc45", "corner:90", "width:0.2mm", "gap:0.3mm", "mode:shove", "via_size:0.8mm/0.4mm", "arc_radius:2mm"][g.n(7) as usize]); }
                _ => { r.click(p(g.f(1.0, 29.0), g.f(1.0, 19.0))); }
            }
        }
        let shown = r.pair().placed();
        if shown.is_empty() {
            empty += 1;
            continue;
        }
        let kinds = |b: &coppercraft_model::pcb::Board| { let mut v: Vec<String> = b.items.iter().map(|i| format!("{:?} {:?}", i.net, i.kind)).collect(); v.sort(); v };
        let extent = |b: &coppercraft_model::pcb::Board| {
            let mut v = std::collections::BTreeMap::<String, f64>::new();
            for i in &b.items {
                match &i.kind {
                    Kind::Track { layer, a, b, width } => *v.entry(format!("{:?} {layer:?} {width}", i.net)).or_default() += a.distance(*b),
                    k => *v.entry(format!("{:?} {k:?}", i.net)).or_default() += 1.0,
                }
            }
            v
        };
        // Lengths add up to the rounding of the points where two tracks met.
        let alike = |a: &std::collections::BTreeMap<String, f64>, b: &std::collections::BTreeMap<String, f64>| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 5.0);
        let mut want = (*s.project.boards[0]).clone();
        let mut ids = (1_000_000..).map(coppercraft_model::Id);
        shown.apply(&mut want, &mut ids);
        let v = json!({"board": 0, "from": [mm(4.0), mm(9.75)], "mode": mode, "corner": corner, "partial": true, "to_points": r.stops()});
        match s.run("pcb.route.diff_pair", v.clone()) {
            Err(e) => { eprintln!("STEER {k} seed {seed:#x} refused {e} {v}"); refused.push(k); }
            Ok(_) if kinds(&s.project.boards[0]) == kinds(&want) => same += 1,
            // The board joins two tracks in one line into one: the same copper.
            Ok(_) if alike(&extent(&s.project.boards[0]), &extent(&want)) => same += 1,
            Ok(_) => {
                let (a, b) = (kinds(&s.project.boards[0]), kinds(&want));
                eprintln!("STEER {k} seed {seed:#x} differs {v}\n  only the command: {:#?}\n  only the screen: {:#?}", a.iter().filter(|x| !b.contains(x)).collect::<Vec<_>>(), b.iter().filter(|x| !a.contains(x)).collect::<Vec<_>>());
                differ.push(k);
            }
        }
    }
    eprintln!("STEER same {same} empty {empty} differ {differ:?} refused {refused:?}");
    assert!(differ.is_empty() && refused.is_empty());
}
