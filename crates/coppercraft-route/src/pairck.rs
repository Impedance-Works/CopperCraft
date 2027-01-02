//! Impedance basics of a routed differential pair, for design.check: tracks at the
//! DiffPairsRouting width, coupled runs at its gap, and layer changes through a via pair.

use crate::pair::{Pair, limits, max_uncoupled};
use coppercraft_drc::world::World;
use coppercraft_geom::{Coord, Point, mm, to_mm};
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use std::collections::BTreeMap;

/// A little slack for rounding: widths and gaps within 5 um of the rule pass.
const SLACK: Coord = 5_000;

/// A straight track: its ends and width.
type Seg = (Point, Point, Coord);

struct PadSpot {
    net: NetId,
    at: Point,
    reach: f64,
    /// Another pad of the same part is on the same net (USB-C's A6/B6): ties sit near it.
    dup: bool,
}

fn pads(board: &Board, nets: [NetId; 2]) -> Vec<PadSpot> {
    let mut out = vec![];
    for c in &board.components {
        let mine: Vec<(&pcb::Pad, NetId)> = c.footprint.items.iter().filter_map(|i| match &i.kind {
            pcb::Kind::Pad(p) => p.net.or(i.net).filter(|n| nets.contains(n)).map(|n| (p, n)),
            _ => None,
        }).collect();
        for (p, n) in &mine {
            let dup = mine.iter().filter(|(_, m)| m == n).count() > 1;
            out.push(PadSpot { net: *n, at: c.placement.apply(p.at), reach: p.size.x.max(p.size.y) as f64 / 2.0, dup });
        }
    }
    for i in &board.items {
        if let pcb::Kind::Pad(p) = &i.kind
            && let Some(n) = p.net.or(i.net).filter(|n| nets.contains(n))
        {
            out.push(PadSpot { net: n, at: p.at, reach: p.size.x.max(p.size.y) as f64 / 2.0, dup: false });
        }
    }
    out
}

fn layer_name(board: &Board, l: Layer) -> String {
    board.stack.layers.iter().find(|s| s.layer == Some(l)).map(|s| s.name.clone()).unwrap_or_else(|| format!("{l:?}"))
}

/// Signed distance from `p` to the line through `a`, `b` and where it falls along it (0 at `a`).
fn across(a: Point, b: Point, p: Point) -> (f64, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len = dx.hypot(dy).max(1.0);
    let (px, py) = ((p.x - a.x) as f64, (p.y - a.y) as f64);
    ((dx * py - dy * px) / len, (dx * px + dy * py) / len)
}

/// The pair's straight tracks by net and layer, and how much copper of each width and layer is
/// off the rule's width.
type PairTracks = (BTreeMap<(usize, Layer), Vec<Seg>>, BTreeMap<(NetId, Layer, Coord), f64>);

fn tracks_of_pair(w: &World, board: &Board, pair: &Pair) -> PairTracks {
    let mut segs: BTreeMap<(usize, Layer), Vec<Seg>> = BTreeMap::new();
    let mut off_width: BTreeMap<(NetId, Layer, Coord), f64> = BTreeMap::new();
    for it in board.items.iter() {
        let Some(n) = it.net.filter(|n| *n == pair.pos || *n == pair.neg) else { continue };
        let (layer, width, len, seg) = match &it.kind {
            pcb::Kind::Track { layer, a, b, width } => (*layer, *width, a.distance(*b), Some((*a, *b))),
            pcb::Kind::Arc { layer, arc, width } => (*layer, *width, arc.radius as f64 * arc.sweep.abs().to_radians(), None),
            _ => continue,
        };
        let Some(l) = w.layer_pos(layer) else { continue };
        let ((wlo, whi), _) = limits(w, board, pair, l);
        if width < wlo - SLACK || width > whi + SLACK {
            *off_width.entry((n, layer, width)).or_default() += len;
        }
        if let Some((a, b)) = seg {
            segs.entry((if n == pair.pos { 0 } else { 1 }, layer)).or_default().push((a, b, width));
        }
    }
    (segs, off_width)
}

/// Whether `a`-`b` is a short stub into a pad of `net`: its fan-in is not a coupled run.
fn pad_stub(spots: &[PadSpot], net: NetId, a: Point, b: Point, width: Coord, gap: Coord) -> bool {
    let reach = spots.iter().filter(|s| s.net == net && (s.at.distance(a) <= s.reach || s.at.distance(b) <= s.reach)).map(|s| s.reach).fold(0.0, f64::max);
    reach > 0.0 && a.distance(b) <= 1.5 * reach + (width + gap) as f64
}

/// The nearest parallel piece of the other net and their overlap, where they overlap.
fn best_neighbour(a: Point, b: Point, wa: Coord, len: f64, ns: &[Seg], neg: NetId, spots: &[PadSpot], gap: Coord) -> Option<(f64, f64)> {
    let mut best: Option<(f64, f64)> = None;
    for &(c, d, wc) in ns {
        if pad_stub(spots, neg, c, d, wc, gap) {
            continue;
        }
        let ((sc, tc), (sd, td)) = (across(a, b, c), across(a, b, d));
        if sc * sd < 0.0 || (sc - sd).abs() > 0.02 * c.distance(d).max(1.0) {
            continue; // crosses, or not parallel
        }
        let overlap = (tc.max(td).min(len) - tc.min(td).max(0.0)).max(0.0);
        if overlap < 1.0 {
            continue;
        }
        let gap = (sc.abs() + sd.abs()) / 2.0 - (wa + wc) as f64 / 2.0;
        if best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, overlap));
        }
    }
    best
}

struct Coupled {
    off_gap: BTreeMap<(Layer, Coord), f64>,
    wide: BTreeMap<(Layer, Coord), f64>,
    uncoupled: f64,
    limit: Option<Coord>,
}

/// Coupled runs: each straight piece of the positive net against the nearest parallel piece
/// of the negative net on its layer, where the two overlap.
fn coupled_runs(w: &World, board: &Board, pair: &Pair, segs: &BTreeMap<(usize, Layer), Vec<Seg>>, spots: &[PadSpot]) -> Coupled {
    let mut out = Coupled { off_gap: BTreeMap::new(), wide: BTreeMap::new(), uncoupled: 0.0, limit: None };
    for (&(_, layer), ps) in segs.iter().filter(|((k, _), _)| *k == 0) {
        let Some(ns) = segs.get(&(1, layer)) else { continue };
        let l = w.layer_pos(layer).unwrap_or(0);
        let (_, (glo, ghi)) = limits(w, board, pair, l);
        let cap = max_uncoupled(w, board, pair, l);
        out.limit = match (out.limit, cap) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        for &(a, b, wa) in ps {
            let len = a.distance(b);
            if len < 1.0 || pad_stub(spots, pair.pos, a, b, wa, ghi) {
                continue;
            }
            let Some((gap, overlap)) = best_neighbour(a, b, wa, len, ns, pair.neg, spots, ghi) else { continue };
            // Far apart is a meander bump or two separate runs, not a coupled run at the wrong gap.
            if gap > 2.5 * ghi.max(mm(0.1)) as f64 {
                continue;
            }
            let g = gap.round() as Coord;
            if g > ghi + SLACK && cap.is_some() {
                out.uncoupled += overlap;
                *out.wide.entry((layer, (g + 5_000) / 10_000 * 10_000)).or_default() += overlap;
            } else if g < glo - SLACK || g > ghi + SLACK {
                *out.off_gap.entry((layer, (g + 5_000) / 10_000 * 10_000)).or_default() += overlap;
            }
        }
    }
    out
}

/// Layer changes: every via of one net wants a via of the other beside it.
fn via_warnings(board: &Board, pair: &Pair, spots: &[PadSpot], np: &str, nn: &str) -> Vec<String> {
    let mut out = vec![];
    let vias = |n: NetId| -> Vec<(Point, Coord)> { board.items.iter().filter(|i| i.net == Some(n)).filter_map(|i| match &i.kind { pcb::Kind::Via(v) => Some((v.at, v.diameter)), _ => None }).collect() };
    let (vp, vn) = (vias(pair.pos), vias(pair.neg));
    let tie = |n: NetId, p: Point| spots.iter().any(|s| s.net == n && s.dup && s.at.distance(p) <= mm(4.0) as f64);
    for (mine, other, n, mine_name, o) in [(&vp, &vn, pair.pos, np, nn), (&vn, &vp, pair.neg, nn, np)] {
        for &(at, dia) in mine.iter() {
            if tie(n, at) {
                continue;
            }
            let near = (3 * dia).max(mm(1.5)) as f64;
            if !other.iter().any(|(q, _)| q.distance(at) <= near) {
                out.push(format!("{mine_name} changes layer at ({:.2}, {:.2}) mm through a via with no {o} via beside it; take the pair through a via pair (pcb.route.diff_pair with `layer`)", to_mm(at.x), to_mm(at.y)));
            }
        }
    }
    out
}

/// Warnings for one pair: tracks off the DiffPairsRouting width, coupled runs off its gap, and
/// vias of one net with no via of the other beside them. Ties under a connector with two pads on
/// a pair net (USB-C) are not layer changes, and the short stubs into pads are left out.
///
/// Of `w` it asks only the rules, so [`World::rules_only`] will do: make one for all the pairs.
pub fn pair_geometry(w: &World, board: &Board, pair: &Pair) -> Vec<String> {
    let name = |n: NetId| board.net_name(n).unwrap_or("?").to_string();
    let (np, nn) = (name(pair.pos), name(pair.neg));
    let spots = pads(board, [pair.pos, pair.neg]);
    let mut out = vec![];

    // Tracks per net and layer.
    let (segs, off_width) = tracks_of_pair(w, board, pair);
    for ((n, layer, width), len) in off_width {
        let ((wlo, whi), _) = limits(w, board, pair, w.layer_pos(layer).unwrap_or(0));
        let want = if wlo == whi { format!("{:.3} mm", to_mm(wlo)) } else { format!("{:.3} to {:.3} mm", to_mm(wlo), to_mm(whi)) };
        out.push(format!("{} has {:.2} mm of {:.3} mm track on {}; DiffPairsRouting asks {want}", name(n), len / 1e6, to_mm(width), layer_name(board, layer)));
    }

    // Runs wider than the rule's gap (length-tuning bumps) are uncoupled length, as in Altium:
    // they count against MaxUncoupledLength, not as a coupled run at the wrong gap.
    let Coupled { mut off_gap, wide, uncoupled, limit } = coupled_runs(w, board, pair, &segs, &spots);
    if limit.is_some_and(|m| uncoupled > (m + SLACK) as f64) {
        off_gap.extend(wide);
    }
    for ((layer, g), len) in off_gap {
        let (_, (glo, ghi)) = limits(w, board, pair, w.layer_pos(layer).unwrap_or(0));
        let want = if glo == ghi { format!("{:.3} mm", to_mm(glo)) } else { format!("{:.3} to {:.3} mm", to_mm(glo), to_mm(ghi)) };
        out.push(format!("{np}/{nn} run {:.2} mm side by side at a {:.3} mm gap on {}; DiffPairsRouting asks {want}", len / 1e6, to_mm(g), layer_name(board, layer)));
    }

    out.extend(via_warnings(board, pair, &spots, &np, &nn));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::pt;

    fn track(id: u64, net: u32, a: (f64, f64), b: (f64, f64)) -> pcb::Item {
        pcb::Item { id: coppercraft_model::Id(id), origin: None, net: Some(NetId(net)), kind: pcb::Kind::Track { layer: Layer::Copper(0), a: pt(mm(a.0), mm(a.1)), b: pt(mm(b.0), mm(b.1)), width: mm(0.25) } }
    }

    #[test]
    fn crossing_tracks_are_not_reported_as_a_coupled_run() {
        let board = Board {
            nets: vec![pcb::Net { name: "D+".into() }, pcb::Net { name: "D-".into() }],
            items: vec![track(1, 0, (0.0, 0.0), (10.0, 0.0)).into(), track(2, 1, (2.0, -0.1), (8.0, 0.1)).into()],
            rules: coppercraft_model::rules::RuleSet::starter().rules,
            ..Default::default()
        };
        let w = World::rules_only(&board);
        let pair = Pair { name: "D".into(), pos: NetId(0), neg: NetId(1) };
        let warnings = pair_geometry(&w, &board, &pair);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    fn pad(id: u64, net: u32, at: (f64, f64)) -> pcb::Item {
        pcb::Item {
            id: coppercraft_model::Id(id),
            origin: None,
            net: Some(NetId(net)),
            kind: pcb::Kind::Pad(pcb::Pad { name: "1".into(), at: pt(mm(at.0), mm(at.1)), angle: 0.0, layer: Layer::Copper(0), shape: pcb::PadShape::Rect, size: pt(mm(0.4), mm(0.4)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) }),
        }
    }

    #[test]
    fn a_straight_run_between_pads_is_checked_for_its_gap() {
        let mut board = Board {
            nets: vec![pcb::Net { name: "D+".into() }, pcb::Net { name: "D-".into() }],
            items: vec![pad(1, 0, (0.0, 0.0)), pad(2, 0, (10.0, 0.0)), pad(3, 1, (0.0, -0.5)), pad(4, 1, (10.0, -0.5)), track(5, 0, (0.0, 0.0), (10.0, 0.0)), track(6, 1, (0.0, -0.5), (10.0, -0.5))],
            rules: coppercraft_model::rules::RuleSet::starter().rules,
            ..Default::default()
        };
        let rule = board.rules.iter_mut().find(|r| matches!(r.kind(), coppercraft_model::rules::RuleKind::DiffPairsRouting)).unwrap();
        for (k, v) in [("MINLIMIT", "0.15mm"), ("MAXLIMIT", "0.15mm"), ("MOSTFREQGAP", "0.15mm")] {
            rule.set(k, v);
        }
        let w = World::rules_only(&board);
        let pair = Pair { name: "D".into(), pos: NetId(0), neg: NetId(1) };
        let warnings = pair_geometry(&w, &board, &pair);
        assert!(warnings.iter().any(|x| x.contains("0.250 mm gap") && x.contains("asks 0.150 mm")), "{warnings:?}");
    }
}
