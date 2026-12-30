//! The last look at a steered pair before it stays on the board: all it lays and moves against the
//! board as it is then, by DRC's own checks. Whatever the router took for granted, what fails here
//! is not laid.

use crate::room::{around, extent};
use crate::{Pair, PairProposal, PairRoute};
use coppercraft_drc::{ItemRef, Kind, Violation, names};
use coppercraft_geom::{Coord, Point, Rect};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Layer, NetId};
use coppercraft_model::rules::{Clearances, RuleKind};
use std::collections::HashSet;

/// What is wrong with a pair on the board.
#[derive(Debug, Default)]
pub struct Checked {
    /// Copper too near other copper, a hole, a keepout or the edge, or on it.
    pub faults: Vec<Violation>,
    /// Copper that does not join what it has to, in words.
    pub open: Option<String>,
    /// Sizes the rules do not allow, in words.
    pub sizes: Vec<String>,
}

/// Whether a finding of `kind` makes the copper wrong (true), or only its size is not the rules' (false).
fn wrong(kind: Kind) -> Option<bool> {
    match kind {
        Kind::Clearance | Kind::Short | Kind::EdgeClearance | Kind::HoleToHole | Kind::KeepOut | Kind::ViaUnderSmd => Some(true),
        Kind::Width | Kind::Hole | Kind::AnnularRing | Kind::ViaSize | Kind::RoutingLayer | Kind::DiffPair => Some(false),
        _ => None,
    }
}

/// What DRC finds on `now` about the items `changed`, and did not find on `was`.
fn found(was: &Board, now: &Board, changed: &HashSet<Id>) -> Vec<Violation> {
    let mut rules = coppercraft_drc::effective_rules(now);
    let hole = rules.iter().filter(|r| r.kind() == RuleKind::HoleToHoleClearance || r.kind() == RuleKind::BoardOutlineClearance).filter_map(|r| r.length("GAP")).map(|l| l.0);
    let reach = hole.fold(Clearances::of(&rules).reach(), Coord::max) + 1_000;
    // The clearances hold for what is laid even where DRC is told to keep quiet about them. An
    // open net is not looked for here: most of the board is left out.
    rules.retain(|r| match r.kind() {
        RuleKind::Clearance | RuleKind::ShortCircuit | RuleKind::BoardOutlineClearance | RuleKind::HoleToHoleClearance | RuleKind::ViasUnderSmd | RuleKind::DiffPairsRouting => true,
        RuleKind::Width | RuleKind::HoleSize | RuleKind::MinimumAnnularRing | RuleKind::RoutingVias | RuleKind::RoutingLayers => r.get("DRCCHECK") != Some("FALSE"),
        _ => false,
    });
    let boxes: Option<Vec<Rect>> = now.items.iter().filter(|i| changed.contains(&i.id)).map(|i| Some(extent(&i.kind)?.inflate(reach))).collect();
    let look = |r: Rect| boxes.as_ref().is_none_or(|b| b.iter().any(|x| x.intersects(&r)));
    let on = |l: Layer| l.is_copper() || l == Layer::KeepOut;
    let near = |b: &Board| coppercraft_drc::check_rules(&around(b, &on, &on, &look), &rules);
    let mine = |v: &Violation| wrong(v.kind).is_some() && v.items.iter().any(|i| matches!(i, ItemRef::Item(id) if changed.contains(id)));
    let mut out: Vec<Violation> = near(now).into_iter().filter(mine).collect();
    if !out.is_empty() {
        let before: HashSet<_> = near(was).into_iter().map(|v| (v.kind, v.items)).collect();
        out.retain(|v| !before.contains(&(v.kind, v.items.clone())));
    }
    out
}

/// Where the two tracks start and end, positive first, and whether they end on copper of theirs.
struct Way {
    from: ([Point; 2], Layer),
    to: ([Point; 2], Layer),
    finished: bool,
}

/// What the pair, or something it pushed, does not join, in words.
fn open(was: &Board, now: &Board, pair: &Pair, way: &Way, changed: &HashSet<Id>) -> Option<String> {
    let name = |n: NetId| now.net_name(n).unwrap_or("?").to_string();
    for (k, net) in [pair.pos, pair.neg].into_iter().enumerate() {
        let [start, end] = [way.from, way.to].map(|(ends, layer)| (ends[k], layer));
        let held = coppercraft_drc::joins(was, net, &[start]) && (!way.finished || coppercraft_drc::joins(was, net, &[end]));
        if !held || !coppercraft_drc::joins(now, net, &[start, end]) {
            return Some(format!("{} would stay open between its ends", name(net)));
        }
    }
    let nets = now.items.iter().filter(|i| changed.contains(&i.id)).filter_map(|i| i.net).collect();
    let [a, b] = coppercraft_drc::parted(was, now, &nets)?;
    Some(format!("{} would come off {}", names::describe(now, &b), names::describe(now, &a)))
}

/// Look at `out` of `pair` on the board `now`, where its new items are `new`; `was` is the board without it.
pub fn check_pair(was: &Board, now: &Board, pair: &Pair, out: &PairProposal, new: &[Id]) -> Checked {
    let moved = out.pos.moved.iter().flat_map(|m| m.ids());
    let way = Way { from: (out.starts, out.start_layer), to: (out.ends, out.layer), finished: out.finished };
    check(was, now, pair, &way, &new.iter().copied().chain(moved).collect())
}

/// The same for a pair that found its way from pad to pad by itself, with all that was laid for it.
pub fn check_route(was: &Board, now: &Board, r: &PairRoute, new: &[Id]) -> Checked {
    let ends = |f: fn(&[Point]) -> Option<&Point>| ([&r.pos, &r.neg].map(|p| f(p).copied().unwrap_or_default()), r.layer);
    check(was, now, &r.pair, &Way { from: ends(<[Point]>::first), to: ends(<[Point]>::last), finished: true }, &new.iter().copied().collect())
}

fn check(was: &Board, now: &Board, pair: &Pair, way: &Way, changed: &HashSet<Id>) -> Checked {
    if changed.is_empty() {
        return Checked::default();
    }
    let (faults, sizes): (Vec<_>, Vec<_>) = found(was, now, changed).into_iter().partition(|v| wrong(v.kind) == Some(true));
    // One line for each kind: a wide track is off its rule in every piece.
    let mut kinds: Vec<(Kind, String, usize)> = vec![];
    for v in sizes {
        match kinds.iter_mut().find(|k| k.0 == v.kind) {
            Some(k) => k.2 += 1,
            None => kinds.push((v.kind, v.message, 0)),
        }
    }
    let sizes = kinds.into_iter().map(|(_, m, more)| if more > 0 { format!("{m}, and {more} more like it") } else { m }).collect();
    Checked { faults, open: open(was, now, pair, way, changed), sizes }
}
