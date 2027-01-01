//! Random drags of a few tracks on a tiny board with one differential pair and four pads: a drag
//! never leaves a net disconnected without refusing, never takes the pair below its gap rule, and
//! gives the same board when the same tracks are picked in another order.

use coppercraft_engine::{Session, session, session_with};
use coppercraft_model::Project;
use coppercraft_model::geom::{mm, pt, segment_distance};
use coppercraft_model::pcb::{self, Board, Kind, Layer, NetId};
use serde_json::{Value, json};
use std::collections::HashSet;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn n(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct Small {
    project: Project,
    p: [u64; 2],
    n: [u64; 2],
    x: u64,
}

fn line(s: &mut Session, net: &str, a: (i64, i64), b: (i64, i64)) -> u64 {
    s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[a.0, a.1], [b.0, b.1]], "width": "10mil", "net": net})).unwrap()["ids"][0].as_u64().unwrap()
}

fn pad(s: &mut Session, net: &str, at: (i64, i64)) -> u64 {
    s.run("pcb.place.pad", json!({"board": 0, "at": [at.0, at.1], "size": ["0.2mm", "0.2mm"], "shape": "rect", "name": "1", "net": net})).unwrap()["id"].as_u64().unwrap()
}

/// Four pads at the ends of a pair, each half split in two tracks, and one track of another net
/// above or below it. Five tracks and four pads in all.
fn small_board(seed: u64) -> Small {
    let mut g = Rng(seed);
    let mut s = session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": ["-12mm", "-12mm"], "b": ["12mm", "12mm"]})).unwrap();
    let far = mm(5.0);
    let gap = mm(0.6);
    let split = [-mm(1.0), 0, mm(1.0)][g.n(3) as usize];
    for (net, y) in [("USB_P", 0), ("USB_N", -gap)] {
        pad(&mut s, net, (-far, y));
        pad(&mut s, net, (far, y));
    }
    let p = [line(&mut s, "USB_P", (-far, 0), (split, 0)), line(&mut s, "USB_P", (split, 0), (far, 0))];
    let n = [line(&mut s, "USB_N", (-far, -gap), (split, -gap)), line(&mut s, "USB_N", (split, -gap), (far, -gap))];
    let y = if g.n(2) == 0 { gap + mm(0.7 + 0.1 * g.n(3) as f64) } else { -gap - mm(0.7 + 0.1 * g.n(3) as f64) };
    let x = line(&mut s, "X", (-mm(4.0), y), (mm(4.0), y));
    Small { project: s.project.clone(), p, n, x }
}

/// Counts of the DRC faults a drag must not add: clearance, short, pair gap and unrouted.
fn faults(b: &Board) -> [usize; 4] {
    let mut out = [0; 4];
    for v in coppercraft_drc::check(b) {
        match v.kind {
            coppercraft_drc::Kind::Clearance => out[0] += 1,
            coppercraft_drc::Kind::Short => out[1] += 1,
            coppercraft_drc::Kind::DiffPair => out[2] += 1,
            coppercraft_drc::Kind::Unrouted => out[3] += 1,
            _ => {}
        }
    }
    out
}

/// The least room between the edges of the two halves.
fn pair_gap(b: &Board) -> f64 {
    let (Some(p), Some(n)) = (b.net("USB_P"), b.net("USB_N")) else { return f64::INFINITY };
    let tracks = |net: NetId| b.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| if let Kind::Track { a, b, width, .. } = i.kind { Some(((a, b), width)) } else { None }).collect::<Vec<_>>();
    let (p, n) = (tracks(p), tracks(n));
    let mut least = f64::INFINITY;
    for &((a, b), width) in &p {
        for &((c, d), other) in &n {
            least = least.min(segment_distance(a, b, c, d) - (width + other) as f64 / 2.0);
        }
    }
    least
}

fn check_drag(s: &mut Session, picks: &[u64], d: (i64, i64), mode: Option<&str>, tag: &str) {
    let project = s.project.clone();
    let before = project.boards[0].clone();
    let was = faults(&before);
    let strict = mode == Some("shove");
    let nets: HashSet<NetId> = (0..before.nets.len()).map(|i| NetId(i as u32)).collect();
    let items: Vec<Value> = picks.iter().map(|id| json!({"in": "board", "board": 0, "id": id})).collect();
    let mut params = json!({"items": items, "dx": d.0, "dy": d.1});
    if let Some(m) = mode {
        params["mode"] = json!(m);
    }
    let r = s.run("pcb.drag", params.clone());
    match &r {
        Ok(out) => {
            let after = &s.project.boards[0];
            if let Some(pair) = coppercraft_drc::parted(&before, after, &nets) {
                panic!("{tag}: the drag pulled {pair:?} apart: {out}");
            }
            let dot = after.items.iter().find(|i| matches!(i.kind, Kind::Track { a, b, .. } if a == b));
            assert!(dot.is_none(), "{tag}: the drag left a track with no length: {dot:?}");
            if strict && let Some(pair) = coppercraft_drc::diff_pairs(after).into_iter().next() {
                let rule = coppercraft_route::pair_rules(after, &pair, Some(Layer::Copper(0))).gap as f64;
                let gap = pair_gap(after);
                assert!(gap + 2_000.0 >= rule, "{tag}: pair gap {gap} is below the rule {rule}: {out}");
            }
            let now = faults(after);
            for (k, what) in ["clearance", "short", "diff pair gap", "unrouted"].iter().enumerate() {
                // A wider pair is the designer's choice; a narrower one is caught above.
                assert!(now[k] <= was[k] || k == 2 || !strict && k != 3, "{tag}: {what} went from {} to {}: {out}", was[k], now[k]);
            }
        }
        Err(e) => {
            assert!(!e.to_string().is_empty(), "{tag}: refused without saying why");
            assert_eq!(s.project.boards[0], before, "{tag}: a refusal must change nothing");
        }
    }
    if picks.len() > 1 {
        let mut rev = session_with(project);
        let mut backwards = params;
        backwards["items"] = json!(picks.iter().rev().map(|id| json!({"in": "board", "board": 0, "id": id})).collect::<Vec<_>>());
        let rr = rev.run("pcb.drag", backwards);
        assert_eq!(r.is_ok(), rr.is_ok(), "{tag}: pick order changed whether it was accepted");
        if let (Ok(_), Ok(_)) = (&r, &rr) {
            assert_eq!(s.project.boards, rev.project.boards, "{tag}: pick order changed the board");
        }
    }
}

/// USB_P above USB_N, 0.6 mm apart, a track X away from both, in a board `top` high.
fn fixed_pair_board(top: i64, x_y: i64) -> (Session, u64, u64, u64) {
    let mut s = session();
    s.run("pcb.board.add", json!({"name": "B"})).unwrap();
    s.run("pcb.outline.rect", json!({"a": [-mm(12.0), -mm(12.0)], "b": [mm(12.0), top]})).unwrap();
    let p = line(&mut s, "USB_P", (-mm(4.0), 0), (mm(4.0), 0));
    let n = line(&mut s, "USB_N", (-mm(6.0), -mm(0.6)), (mm(6.0), -mm(0.6)));
    let x = line(&mut s, "X", (-mm(3.0), x_y), (mm(3.0), x_y));
    (s, p, x, n)
}

/// A track that cannot move because it belongs to a locked part.
fn fixed_track(s: &mut Session, net: &str, y: i64) {
    let net = s.project.boards[0].net(net);
    let (cid, tid) = (s.project.new_id(), s.project.new_id());
    let kind = Kind::Track { layer: Layer::Copper(0), a: pt(-mm(11.5), y), b: pt(mm(11.5), y), width: mm(0.254) };
    let footprint = pcb::Footprint { name: "FIX".into(), description: String::new(), items: vec![pcb::Item { id: tid, origin: None, net, kind }], bodies: vec![] };
    let part = pcb::Component { id: cid, origin: None, designator: "FIX1".into(), placement: Default::default(), footprint, params: vec![], unique_id: String::new(), locked: true, part: String::new() };
    s.project.boards[0].components.push(part.into());
}

#[test]
fn shoving_with_x_picked_pushes_the_pair_partner_to_the_gap_rule() {
    let (mut s, p, x, n) = fixed_pair_board(mm(12.0), mm(1.5));
    let before = s.project.boards[0].clone();
    let items = [p, x].map(|id| json!({"in": "board", "board": 0, "id": id}));
    let r = s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": -mm(0.25), "mode": "shove"})).unwrap();
    let after = &s.project.boards[0];
    assert_eq!(r["pushed"], 1, "{r}");
    let moved = |b: &Board| b.items.iter().find(|i| i.id.0 == n).map(|i| i.kind.clone());
    assert_ne!(moved(after), moved(&before), "the partner is pushed: {r}");
    let rule = mm(0.254) as f64;
    assert!(pair_gap(after) + 100.0 >= rule, "pair gap {} is below {rule}: {r}", pair_gap(after));
}

#[test]
fn a_fixed_track_behind_the_partner_refuses_the_shove() {
    let (mut s, p, x, _) = fixed_pair_board(mm(0.5), -mm(3.0));
    fixed_track(&mut s, "X", -mm(1.1));
    let before = s.project.boards[0].clone();
    let items = [p, x].map(|id| json!({"in": "board", "board": 0, "id": id}));
    let e = s.run("pcb.drag", json!({"items": items, "dx": 0, "dy": -mm(0.25), "mode": "shove"})).expect_err("no room for the pair gap").to_string();
    assert!(e.contains("in the way"), "{e}");
    assert_eq!(s.project.boards[0], before, "a refused drag changes nothing");
}

#[test]
fn a_pair_gap_does_not_refuse_a_drag_near_the_other_halfs_pad() {
    let (mut s, p, _, _) = fixed_pair_board(mm(12.0), mm(3.0));
    pad(&mut s, "USB_N", (0, mm(0.5)));
    let items = [json!({"in": "board", "board": 0, "id": p})];
    let r = s
        .run("pcb.drag", json!({"items": items, "dx": 0, "dy": mm(0.05), "mode": "shove"}))
        .expect("0.223 mm from the other half's pad clears the 0.15 mm rule, and the pair gap is between tracks");
    assert_eq!(r["moved"], 2, "{r}");
}

#[test]
fn random_small_drags_keep_nets_gap_and_pick_order() {
    let mut bad: Vec<String> = vec![];
    for k in 0..25_u64 {
        let seed = 0x9E37_79B9_7F4A_7C15 ^ k.wrapping_mul(0x2545_F491_4F6C_DD1D);
        let board = small_board(seed);
        let mut g = Rng(seed ^ 0xABCD);
        let gap = mm(0.6);
        let toward = (g.n(41) as i64 - 20) * mm(0.1);
        let along = (g.n(21) as i64 - 10) * mm(0.1);
        let (both, other) = ([board.p[0], board.n[0]], [board.p[0], board.x]);
        let cases: Vec<(&[u64], (i64, i64), Option<&str>)> = vec![
            (&board.p, (along, toward), None),
            (&board.p, (along, toward), Some("shove")),
            (&board.p[..1], (along, toward), None),
            (&board.p[..1], (0, if toward > 0 { gap + mm(0.4) } else { -gap - mm(0.4) }), Some("shove")),
            (&both, (along, toward), None),
            (&board.n, (along, toward), Some("shove")),
            (&both, (along, toward), Some("shove")),
            (&other, (along, toward), None),
            (&other, (along, toward), Some("shove")),
        ];
        for (i, (picks, d, mode)) in cases.iter().enumerate() {
            let mut s = session_with(board.project.clone());
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check_drag(&mut s, picks, *d, *mode, &format!("seed {seed:#x} case {i}"))));
            if let Err(e) = r { bad.push(e.downcast_ref::<String>().cloned().unwrap_or_default()); }
        }
    }
    assert!(bad.is_empty(), "{} bad:\n{}", bad.len(), bad.join("\n"));
}
