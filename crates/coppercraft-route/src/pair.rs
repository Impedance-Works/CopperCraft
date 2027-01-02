//! Differential pairs: two nets routed side by side at a fixed gap. The pair is found as one fat
//! centreline (two widths and the gap) walking around everything, then offset to each side, with a
//! short stub from each pad onto its line. Pairs are found from net names (`D+`/`D-`,
//! `USB_P`/`USB_N`, `DP`/`DN`); widths, gap and length tolerance come from the DiffPairsRouting and
//! MatchedLengths rules.

use crate::index::{Field, Index, Key, Ob, Wall};
use crate::pair_shape::along;
use crate::shove::length;
use crate::{Corner, search};
use coppercraft_drc::Info;
use coppercraft_drc::world::{Shape, World};
use coppercraft_geom::{Coord, Point, mm, pt};
use coppercraft_model::Id;
use coppercraft_model::pcb::{self, Board, Layer, NetId};
use coppercraft_model::rules::values::RuleValues;
use coppercraft_model::rules::{ObjectInfo, ObjectKind, Rule, RuleKind, applicable};
use serde::Serialize;

/// A differential pair, found from its net names (DRC finds them the same way).
pub use coppercraft_drc::Pair;

/// The pairs defined in the Differential Pairs Editor (`board.pairs`), then every other pair of
/// nets named like a differential pair: `D+`/`D-`, `USB_P`/`USB_N`, `DP`/`DN`.
pub fn pairs(board: &Board) -> Vec<Pair> {
    coppercraft_drc::diff_pairs(board)
}

/// What the rules see of a track in a pair: the track, plus the pair's name.
struct InPair<'a> {
    info: &'a Info,
    pair: &'a str,
}

impl ObjectInfo for InPair<'_> {
    fn kind(&self) -> ObjectKind {
        self.info.kind()
    }
    fn net(&self) -> Option<&str> {
        self.info.net()
    }
    fn net_classes(&self) -> &[String] {
        self.info.net_classes()
    }
    fn component(&self) -> Option<&str> {
        self.info.component()
    }
    fn component_classes(&self) -> &[String] {
        self.info.component_classes()
    }
    fn layer(&self) -> Option<&str> {
        self.info.layer()
    }
    fn footprint(&self) -> Option<&str> {
        self.info.footprint()
    }
    fn polygon(&self) -> Option<&str> {
        self.info.polygon()
    }
    fn diff_pair_classes(&self) -> &[String] {
        self.info.diff_pair_classes()
    }
    fn diff_pair(&self) -> Option<&str> {
        Some(self.pair)
    }
    fn name(&self) -> Option<&str> {
        self.info.name()
    }
    fn has_hole(&self) -> bool {
        self.info.has_hole()
    }
    fn number(&self, property: &str) -> Option<f64> {
        self.info.number(property)
    }
}

/// What the rules ask of a pair on one layer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PairRules {
    pub width: Coord,
    /// Edge to edge gap between the two tracks.
    pub gap: Coord,
    /// The most the two lengths may differ (MatchedLengths); `None` when no rule applies.
    /// A rule in delay units gives the length a signal covers in its time on this layer.
    pub tolerance: Option<Coord>,
    /// The tolerance of a rule in delay units, ps.
    pub tolerance_ps: Option<f64>,
    /// The impedance target (ohms) of the profile the DiffPairsRouting rule names.
    pub target: Option<f64>,
    /// Whether that profile solved on this layer (else the width and gap are the rule's own).
    pub solved: bool,
}

fn round10(c: Coord) -> Coord {
    (c + 5).div_euclid(10) * 10
}

/// The other net of the pair `net` is in, and the least gap its DiffPairsRouting rule allows
/// between the two on copper layer `l`.
pub(crate) fn least_gap(w: &World, board: &Board, net: NetId, l: usize) -> Option<(NetId, Coord)> {
    gap_rule(w, board, net, l).map(|(_, mate, gap)| (mate, gap))
}

/// As [`least_gap`], where DRC reports a smaller one.
pub(crate) fn checked_gap(w: &World, board: &Board, net: NetId, l: usize) -> Option<(NetId, Coord)> {
    gap_rule(w, board, net, l).filter(|(rule, ..)| !coppercraft_drc::silent(rule)).map(|(_, mate, gap)| (mate, gap))
}

fn gap_rule<'a>(w: &'a World, board: &Board, net: NetId, l: usize) -> Option<(&'a Rule, NetId, Coord)> {
    let pair = coppercraft_model::pairs::scoped_pairs(board).into_iter().find(|p| p.pos == net || p.neg == net)?;
    let info = w.info(board, ObjectKind::Track, Some(net), Some(l), None);
    let rule = applicable(&w.rules, &RuleKind::DiffPairsRouting, &InPair { info: &info, pair: &pair.name }, None)?;
    let RuleValues::DiffPairsRouting(d) = rule.values() else { return None };
    let solved = coppercraft_model::impedance::asked(rule, &board.stack, &board.impedance).into_iter().find(|s| w.layers.get(l) == Some(&s.layer));
    let gap = solved.and_then(|s| s.gap).or(d.gaps.min_gap.map(|x| x.0))?;
    Some((rule, if pair.pos == net { pair.neg } else { pair.pos }, gap))
}

/// The width, gap and length tolerance for a pair on a layer (default the top layer).
pub fn pair_rules(board: &Board, pair: &Pair, layer: Option<Layer>) -> PairRules {
    let w = World::rules_only(board);
    let l = layer.and_then(|l| w.layer_pos(l)).unwrap_or(0);
    rules_with(&w, board, pair, l)
}

pub(crate) fn rules_with(w: &World, board: &Board, pair: &Pair, l: usize) -> PairRules {
    let ip = w.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    let inn = w.info(board, ObjectKind::Track, Some(pair.neg), Some(l), None);
    let q = InPair { info: &ip, pair: &pair.name };
    let (mut width, mut gap, mut target, mut solved) = (None, None, None, false);
    if let Some(r) = applicable(&w.rules, &RuleKind::DiffPairsRouting, &q, None)
        && let RuleValues::DiffPairsRouting(d) = r.values()
    {
        // Rounding, and a preferred width the rule's own range leaves out, may not break the rule.
        width = w.pair_widths(&d, l).and_then(|x| Some(round10(x.preferred.or(x.min)?.0).min(x.max.map_or(Coord::MAX, |m| m.0)).max(x.min.map_or(0, |m| m.0))));
        gap = d.gaps.preferred_gap.or(d.gaps.min_gap).map(|x| x.0);
        // A rule that names an impedance profile routes at the width and gap the profile solves
        // to on this layer. An unknown or unsolvable profile falls back to the rule's own values,
        // and a rule from Altium keeps the ones Altium solved.
        if let Some(name) = r.get("IMPEDANCEPROFILE") {
            target = board.impedance.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.target);
            if let Some(&layer) = w.layers.get(l)
                && let Some(s) = coppercraft_model::impedance::asked(r, &board.stack, &board.impedance).into_iter().find(|s| s.layer == layer)
            {
                (width, gap, solved) = (Some(round10(s.width)), s.gap.or(gap), true);
            }
        }
    }
    let width = width.or_else(|| w.width_on(&ip, l).map(round10)).unwrap_or(mm(0.25));
    let gap = round10(gap.unwrap_or(0)).max(w.clearance(&ip, &inn));
    // A "within each pair" MatchedLengths rule is the pair's skew limit; else the group rule's.
    let ml = coppercraft_model::rules::of_kind(&w.rules, &RuleKind::MatchedLengths);
    let rule = ml.iter().find(|r| coppercraft_drc::within_pair(r) && r.applies(&q, None)).or_else(|| ml.iter().find(|r| r.applies(&q, None)));
    let (tolerance, tolerance_ps) = match rule.map(|r| r.values()) {
        Some(RuleValues::MatchedLengths(m)) if m.use_delay == Some(true) => {
            let speed = w.layers.get(l).and_then(|&layer| coppercraft_model::impedance::ps_per_mm(&board.stack, layer, width).ok());
            (m.delay_tolerance.zip(speed).map(|(ps, speed)| (ps / speed * 1e6).round() as Coord), m.delay_tolerance)
        }
        Some(RuleValues::MatchedLengths(m)) => (m.tolerance.map(|t| t.0), None),
        _ => (None, None),
    };
    PairRules { width, gap, tolerance, tolerance_ps, target, solved }
}

/// How far apart a routed pair's two nets are, and whether its MatchedLengths rule allows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skew {
    pub mismatch: Coord,
    pub tolerance: Option<Coord>,
    /// For a rule in delay units: the difference in time, which is what the rule limits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatch_ps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance_ps: Option<f64>,
    /// `None` without a rule, and when the stack does not say how fast signals travel.
    pub matched: Option<bool>,
}

pub fn skew(board: &Board, pair: &Pair) -> Skew {
    let PairRules { tolerance, tolerance_ps, .. } = pair_rules(board, pair, None);
    let mismatch = (coppercraft_drc::net_length(board, pair.pos) - coppercraft_drc::net_length(board, pair.neg)).abs();
    let Some(most) = tolerance_ps else {
        return Skew { mismatch, tolerance, mismatch_ps: None, tolerance_ps, matched: tolerance.map(|t| mismatch <= t) };
    };
    let ps = coppercraft_drc::net_delays(board, [pair.pos, pair.neg]).ok().map(|d| ((d[0].ps - d[1].ps).abs() * 1e3).round() / 1e3);
    Skew { mismatch, tolerance, mismatch_ps: ps, tolerance_ps, matched: ps.map(|d| d <= most) }
}

/// The track widths a pair rule allows `net` on `layer`, when `net` is in a differential pair
/// and its DiffPairsRouting rule gives widths there: (min, preferred, max). None otherwise.
pub fn pair_width_limits(w: &World, pairs: &[Pair], board: &Board, net: NetId, layer: Layer) -> Option<(Coord, Coord, Coord)> {
    let l = w.layer_pos(layer)?;
    let pair = pairs.iter().find(|p| p.pos == net || p.neg == net)?;
    let ip = w.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    let rule = applicable(&w.rules, &RuleKind::DiffPairsRouting, &InPair { info: &ip, pair: &pair.name }, None)?;
    let RuleValues::DiffPairsRouting(d) = rule.values() else { return None };
    let solved = coppercraft_model::impedance::asked(rule, &board.stack, &board.impedance).into_iter().any(|s| w.layers.get(l) == Some(&s.layer));
    let has = solved || w.pair_widths(&d, l).is_some_and(|x| x.min.is_some() || x.preferred.is_some() || x.max.is_some());
    if !has {
        return None;
    }
    let ((min, max), _) = limits(w, board, pair, l);
    Some((min, rules_with(w, board, pair, l).width, max))
}

/// The width and gap ranges DiffPairsRouting allows on layer position `l`: (min, max) each,
/// an unset end falling back to the preferred value [`pair_rules`] routes with.
pub(crate) fn limits(w: &World, board: &Board, pair: &Pair, l: usize) -> ((Coord, Coord), (Coord, Coord)) {
    let pr = rules_with(w, board, pair, l);
    let ip = w.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    let q = InPair { info: &ip, pair: &pair.name };
    let (mut wr, mut gr) = ((pr.width, pr.width), (pr.gap, pr.gap));
    // A solved impedance profile fixes the width; its gap is the least the pair may run at.
    if pr.solved {
        return (wr, (gr.0, gr.1.max(max_gap_of(w, &q).unwrap_or(gr.1))));
    }
    if let Some(r) = applicable(&w.rules, &RuleKind::DiffPairsRouting, &q, None)
        && let RuleValues::DiffPairsRouting(d) = r.values()
    {
        if let Some(x) = w.pair_widths(&d, l) {
            wr = (x.min.map(|v| v.0).unwrap_or(wr.0).min(pr.width), x.max.map(|v| v.0).unwrap_or(wr.1).max(pr.width));
        }
        gr = (d.gaps.min_gap.map(|v| v.0).unwrap_or(gr.0).min(pr.gap), d.gaps.max_gap.map(|v| v.0).unwrap_or(gr.1).max(pr.gap));
    }
    (wr, gr)
}

/// The DiffPairsRouting rule's own max gap for what `q` sees of a pair.
fn max_gap_of(w: &World, q: &InPair) -> Option<Coord> {
    match applicable(&w.rules, &RuleKind::DiffPairsRouting, q, None).map(|r| r.values()) {
        Some(RuleValues::DiffPairsRouting(d)) => d.gaps.max_gap.map(|v| v.0),
        _ => None,
    }
}

/// The impedance profile the pair's DiffPairsRouting rule names on copper layer `l`.
pub(crate) fn profile_of<'a>(w: &World, board: &'a Board, pair: &Pair, l: usize) -> Option<&'a coppercraft_model::impedance::ImpedanceProfile> {
    let ip = w.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    let name = applicable(&w.rules, &RuleKind::DiffPairsRouting, &InPair { info: &ip, pair: &pair.name }, None)?.get("IMPEDANCEPROFILE")?;
    board.impedance.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// The widest gap at which DRC still counts the pair as running together on copper layer `l`.
pub(crate) fn coupled_gap(w: &World, board: &Board, pair: &Pair, l: usize) -> Coord {
    let rules = rules_with(w, board, pair, l);
    let ip = w.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    max_gap_of(w, &InPair { info: &ip, pair: &pair.name }).unwrap_or(rules.gap).max(rules.gap)
}

/// The DiffPairsRouting rule's MaxUncoupledLength for the pair on copper layer `l`: how far the
/// two may run wider than the gap (tuning bumps, separate runs) before the pair counts as split.
/// The unavoidable fan-in from a pad to where the sides run coupled is not counted against it.
pub(crate) fn max_uncoupled(w: &World, board: &Board, pair: &Pair, l: usize) -> Option<Coord> {
    let ip = w.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    let q = InPair { info: &ip, pair: &pair.name };
    match applicable(&w.rules, &RuleKind::DiffPairsRouting, &q, None).map(|r| r.values()) {
        Some(RuleValues::DiffPairsRouting(d)) => d.gaps.max_uncoupled_length.map(|v| v.0),
        _ => None,
    }
}

/// One end of a pair: the pad refs of its two nets, `"J1.A6"`.
#[derive(Debug, Clone, PartialEq)]
pub struct PairEnd {
    pub pos: String,
    pub neg: String,
}

/// The two pads of a pair on one component that sit closest together.
pub fn pair_end(board: &Board, pair: &Pair, designator: &str) -> Result<PairEnd, String> {
    let c = board.components.iter().find(|c| c.designator == designator).ok_or_else(|| format!("no component {designator} on the board (update the PCB first)"))?;
    let pads = |net: NetId| -> Vec<(String, Point)> {
        c.footprint
            .items
            .iter()
            .filter_map(|i| match &i.kind {
                pcb::Kind::Pad(p) if p.net.or(i.net) == Some(net) => Some((p.name.clone(), c.placement.apply(p.at))),
                _ => None,
            })
            .collect()
    };
    let (ps, ns) = (pads(pair.pos), pads(pair.neg));
    let name = |n: NetId| board.net_name(n).unwrap_or("?").to_string();
    let best = ps.iter().flat_map(|p| ns.iter().map(move |n| (p, n))).min_by(|a, b| a.0.1.distance(a.1.1).total_cmp(&b.0.1.distance(b.1.1)));
    let Some((p, n)) = best else {
        let missing = if ps.is_empty() { name(pair.pos) } else { name(pair.neg) };
        return Err(format!("{designator} has no pad on {missing} (assign the pads' nets: update the PCB from the schematic)"));
    };
    Ok(PairEnd { pos: format!("{designator}.{}", p.0), neg: format!("{designator}.{}", n.0) })
}

#[derive(Debug, Clone, Default)]
pub struct PairOptions {
    /// Track width; default from DiffPairsRouting.
    pub width: Option<Coord>,
    /// Gap between the tracks; default from DiffPairsRouting.
    pub gap: Option<Coord>,
    /// Default: the pads' layer, else the top.
    pub layer: Option<Layer>,
    /// Points the pair's centreline passes through, in order.
    pub through: Vec<Point>,
}

/// A routed pair, ready for [`PairRoute::apply`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairRoute {
    pub pair: Pair,
    pub layer: Layer,
    pub width: Coord,
    pub gap: Coord,
    pub tolerance: Option<Coord>,
    /// Each net's track, pad to pad.
    pub pos: Vec<Point>,
    pub neg: Vec<Point>,
    pub pos_length: Coord,
    pub neg_length: Coord,
    pub mismatch: Coord,
}

impl PairRoute {
    pub fn ids_needed(&self) -> usize {
        self.pos.len() + self.neg.len() - 2
    }

    /// Add both tracks to a board; returns the new item ids.
    pub fn apply(&self, board: &mut Board, ids: &mut impl Iterator<Item = Id>) -> Vec<Id> {
        let mut out = vec![];
        for (path, net) in [(&self.pos, self.pair.pos), (&self.neg, self.pair.neg)] {
            for w in path.windows(2) {
                let id = ids.next().unwrap_or_default();
                out.push(id);
                board.items.push(pcb::Item { id, origin: None, net: Some(net), kind: pcb::Kind::Track { layer: self.layer, a: w[0], b: w[1], width: self.width } }.into());
            }
        }
        out
    }
}

struct PadAt {
    at: Point,
    layer: Option<Layer>,
    net: Option<NetId>,
    centre: Point,
    /// How far the pad reaches from its centre, any direction.
    reach: f64,
}

fn pad_at(board: &Board, layers: &[Layer], r: &str) -> Result<PadAt, String> {
    let (des, num) = r.rsplit_once('.').ok_or_else(|| format!("`{r}` is not a pad reference like \"J1.A6\""))?;
    let c = board.components.iter().find(|c| c.designator == des).ok_or_else(|| format!("no component {des} on the board (update the PCB first)"))?;
    let (item, pad) = c
        .footprint
        .items
        .iter()
        .find_map(|i| match &i.kind {
            pcb::Kind::Pad(p) if p.name == num => Some((i, p)),
            _ => None,
        })
        .ok_or_else(|| format!("{des} has no pad {num}"))?;
    let layer = Some(c.board_layer(pad.layer, layers.len())).filter(|l| *l != Layer::MultiLayer);
    Ok(PadAt { at: c.placement.apply(pad.at), layer, net: pad.net.or(item.net), centre: c.placement.at, reach: pad.size.x.max(pad.size.y) as f64 / 2.0 })
}

/// One end of the pair as the centreline sees it.
struct End {
    /// Midpoint of the two pads.
    m: Point,
    /// Unit direction out of the part.
    d: (f64, f64),
    /// Where the centreline leaves the pads (clear of everything for the fat track).
    e: Point,
    /// Half the pad spacing.
    h: f64,
}

fn end(f: &Field, p: &PadAt, n: &PadAt, run: f64, what: &str) -> Result<End, String> {
    let v = n.at - p.at;
    let l = v.length();
    if l < 1.0 {
        return Err(format!("the pads of {what} are on top of each other"));
    }
    let m = pt((p.at.x + n.at.x) / 2, (p.at.y + n.at.y) / 2);
    let mut d = (-(v.y as f64) / l, v.x as f64 / l);
    let out = m - p.centre;
    if d.0 * (out.x as f64) + d.1 * (out.y as f64) < 0.0 {
        d = (-d.0, -d.1);
    }
    // Far enough out that the tracks can leave the pads straight before they bend onto the pair.
    let first = ((run / 250_000.0).ceil() as i32).max(1);
    for k in first..first + 24 {
        let e = along(m, d, k as f64 * 250_000.0);
        if f.clear(e, e) {
            return Ok(End { m, d, e, h: l / 2.0 });
        }
    }
    Err(format!("no room to bring the pair out of {what} (move the copper or parts in front of those pads)"))
}

/// Offset a polyline sideways by `s` (positive: left), with mitred corners.
pub(crate) fn offset(p: &[Point], s: f64) -> Vec<Point> {
    let n = p.len();
    let left = |a: Point, b: Point| {
        let v = b - a;
        let l = v.length();
        (-(v.y as f64) / l, v.x as f64 / l)
    };
    let mut out: Vec<Point> = (0..n)
        .map(|i| {
            let (nx, ny) = if i == 0 {
                left(p[0], p[1])
            } else if i == n - 1 {
                left(p[n - 2], p[n - 1])
            } else {
                let (a, b) = (left(p[i - 1], p[i]), left(p[i], p[i + 1]));
                let k = 1.0 + a.0 * b.0 + a.1 * b.1;
                ((a.0 + b.0) / k, (a.1 + b.1) / k)
            };
            pt(p[i].x + (nx * s).round() as Coord, p[i].y + (ny * s).round() as Coord)
        })
        .collect();
    // On the inside of a tight bend a short segment turns back on itself: meet its neighbours.
    let mut orig: Vec<Point> = p.to_vec();
    let mut j = 1;
    while j + 2 < out.len() {
        if (out[j + 1] - out[j]).dot(orig[j + 1] - orig[j]) <= 0
            && let Some(x) = meet(out[j - 1], out[j], out[j + 1], out[j + 2])
        {
            out.splice(j..j + 2, [x]);
            orig.splice(j..j + 2, [orig[j]]);
            j = j.saturating_sub(1).max(1);
            continue;
        }
        j += 1;
    }
    out
}

/// Where the lines a-b and c-d cross.
fn meet(a: Point, b: Point, c: Point, d: Point) -> Option<Point> {
    let (r, s) = (b - a, d - c);
    let den = r.cross(s) as f64;
    if den.abs() < 1.0 {
        return None;
    }
    let t = (c - a).cross(s) as f64 / den;
    Some(pt(a.x + (r.x as f64 * t).round() as Coord, a.y + (r.y as f64 * t).round() as Coord))
}

fn describe(board: &Board, ix: &Index, k: Key) -> String {
    match k {
        Key::Ob(i) => ix.obs[i].key.as_ref().map_or_else(|| "the board edge".to_string(), |k| coppercraft_drc::names::describe(board, k)),
        Key::Wall(_) => "the other track of the pair".into(),
    }
}

/// Route a pair from one pad pair to another on one layer.
pub fn route_pair(board: &Board, pair: &Pair, a: &PairEnd, b: &PairEnd, opts: &PairOptions) -> Result<PairRoute, String> {
    let ix = Index::new(board);
    let layers = ix.world.layers.clone();
    let net = |n: NetId| board.net_name(n).unwrap_or("?").to_string();
    let mut pads = vec![];
    for (r, want) in [(&a.pos, pair.pos), (&a.neg, pair.neg), (&b.pos, pair.pos), (&b.neg, pair.neg)] {
        let p = pad_at(board, &layers, r)?;
        if p.net != Some(want) {
            let on = p.net.map_or("no net".to_string(), |n| format!("net {}", net(n)));
            return Err(format!("{r} is on {on}, not {} (pick the pad of {} or update the PCB from the schematic)", net(want), net(want)));
        }
        pads.push(p);
    }
    let layer = opts.layer.or_else(|| pads.iter().find_map(|p| p.layer)).unwrap_or(layers[0]);
    let l = ix.world.layer_pos(layer).ok_or_else(|| format!("{} is not a copper layer of this board", layer.word()))?;
    let layer = layers[l];
    for (p, r) in pads.iter().zip([&a.pos, &a.neg, &b.pos, &b.neg]) {
        if p.layer.is_some_and(|x| ix.world.layer_pos(x) != Some(l)) {
            return Err(format!("{r} is not on {layer:?}; a pair is routed on one layer (pass the pads' layer, or move the part to the same side)"));
        }
    }
    let rules = rules_with(&ix.world, board, pair, l);
    let ip = ix.world.info(board, ObjectKind::Track, Some(pair.pos), Some(l), None);
    let inn = ix.world.info(board, ObjectKind::Track, Some(pair.neg), Some(l), None);
    let width = opts.width.unwrap_or(rules.width).max(1);
    let min_gap = ix.world.clearance(&ip, &inn);
    let gap = opts.gap.unwrap_or(rules.gap);
    if gap < min_gap {
        return Err(format!("a gap of {}mm is below the {}mm clearance between {} and {} (use a wider gap)", gap as f64 / 1e6, min_gap as f64 / 1e6, net(pair.pos), net(pair.neg)));
    }
    let s = (width + gap) as f64 / 2.0;
    let neg = pair.neg;
    let skip = move |o: &Ob| o.info.is_some() && o.net == Some(neg);
    // Other pads on the pair's nets (USB-C has D+ and D- twice) are in the way; only the four end pads are not.
    let ends: Vec<Point> = pads.iter().map(|p| p.at).collect();
    let (pos, own_nets) = (pair.pos, [pair.pos, neg]);
    let own = move |o: &Ob| {
        o.net.is_some_and(|n| own_nets.contains(&n)) && matches!(o.key, Some(coppercraft_drc::ItemRef::Pad { .. })) && !ends.iter().any(|&e| o.shape.bbox.contains(e))
    };
    let mut fat = Field::new(&ix, l, 2 * width + gap, &ip, Some(pos), &skip, &[]);
    fat.own = Some(&own);
    let (pa, na, pb, nb) = (&pads[0], &pads[1], &pads[2], &pads[3]);
    // Each track leaves its pad straight until clear of the other pad, then bends 45 degrees onto the pair line.
    let clear_of = |p: &PadAt, n: &PadAt| p.reach.max(n.reach) + min_gap as f64 + width as f64 / 2.0;
    let (run_a, run_b) = (clear_of(pa, na), clear_of(pb, nb));
    let bend = |p: &PadAt, n: &PadAt| ((n.at - p.at).length() / 2.0 - s).abs();
    // Plus a pitch, so the inside track still has its stub when the pair turns at the escape point.
    let ea = end(&fat, pa, na, run_a + bend(pa, na) + 2.0 * s, &format!("{}/{}", a.pos, a.neg))?;
    let eb = end(&fat, pb, nb, run_b + bend(pb, nb) + 2.0 * s, &format!("{}/{}", b.pos, b.neg))?;
    // Which side each net is on, looking along the route: it must be the same at both ends.
    let side = |d: (f64, f64), p: Point, m: Point| d.0 * (p.y - m.y) as f64 - d.1 * (p.x - m.x) as f64 > 0.0;
    let pos_left = side(ea.d, pa.at, ea.m);
    if side((-eb.d.0, -eb.d.1), pb.at, eb.m) != pos_left {
        return Err(format!(
            "the pair would have to cross: {} is on the {} of {} leaving {} but on the other side arriving at {} (rotate or flip one part, or swap the pins in the schematic)",
            net(pair.pos),
            if pos_left { "left" } else { "right" },
            net(pair.neg),
            a.pos.split('.').next().unwrap_or(""),
            b.pos.split('.').next().unwrap_or("")
        ));
    }
    let mut centre = vec![ea.m, ea.e];
    for &t in opts.through.iter().chain([&eb.e]) {
        let from = *centre.last().unwrap_or(&ea.e);
        let found = search::walkaround(&fat, from, t, Corner::D45);
        if !found.reached {
            let mut names: Vec<String> = found.blockers.iter().map(|k| describe(board, &ix, *k)).collect();
            names.dedup();
            names.truncate(4);
            return Err(format!(
                "no room for the {} pair ({}mm wide) from {} to {} on {}: blocked by {} (move them, give through points, or try another layer)",
                pair.name,
                (2 * width + gap) as f64 / 1e6,
                a.pos.split('.').next().unwrap_or(""),
                b.pos.split('.').next().unwrap_or(""),
                layer.title(board.stack.copper_count().max(2)),
                if names.is_empty() { "copper".into() } else { names.join(", ") }
            ));
        }
        centre.extend(search::gloss(&fat, &found.path, Corner::D45).into_iter().skip(1));
    }
    centre.push(eb.m);
    let centre = search::dedup(centre);
    // Two tracks side by side have no way round a point where the line turns straight back.
    if let Some(w) = centre.windows(3).find(|w| (w[1] - w[0]).cross(w[2] - w[1]) == 0 && (w[1] - w[0]).dot(w[2] - w[1]) < 0) {
        let (x, y) = (w[1].x as f64 / 1e6, w[1].y as f64 / 1e6);
        return Err(if opts.through.is_empty() {
            let (from, to) = (a.pos.split('.').next().unwrap_or_default(), b.pos.split('.').next().unwrap_or_default());
            format!("the {} pair would turn straight back on itself at ({x:.3}, {y:.3}) mm: {from} and {to} are too close for the pair to leave its pads (move a part further away, or give through points)", pair.name)
        } else {
            format!("the {} pair would turn straight back on itself at ({x:.3}, {y:.3}) mm (move or leave out the through point there)", pair.name)
        });
    }
    // Two nanometres over half the pitch, so rounding never brings the tracks inside the gap.
    let sp = if pos_left { s + 2.0 } else { -s - 2.0 };
    let mut paths = [offset(&centre, sp), offset(&centre, -sp)];
    for (path, (p0, p1)) in paths.iter_mut().zip([(pa.at, pb.at), (na.at, nb.at)]) {
        // Stubs: pads to their lines at 45 degrees.
        for (e, pad, run, first) in [(&ea, p0, run_a, true), (&eb, p1, run_b, false)] {
            let k = if first { 0 } else { path.len() - 1 };
            let nb = if first { 1 } else { path.len() - 2 };
            let o = path[k];
            let dl = (e.h - s).abs();
            path[k] = pad;
            if dl > 1000.0 && run + dl + 1000.0 < o.distance(path[nb]) {
                let (p1, q) = (along(pad, e.d, run), along(o, e.d, run + dl));
                let at = if first { 1 } else { k };
                path.splice(at..at, if first { [p1, q] } else { [q, p1] });
            }
        }
        *path = search::dedup(std::mem::take(path));
    }
    let [pos, negp] = paths;
    let walls = |path: &[Point], info: &Info, n: NetId| -> Vec<Wall> { path.windows(2).map(|w| Wall { layer: Some(l), shape: Shape::capsule(w[0], w[1], width), info: info.clone(), net: Some(n) }).collect() };
    let none = |_: &Ob| false;
    for (path, info, n, other) in [(&pos, &ip, pair.pos, walls(&negp, &inn, pair.neg)), (&negp, &inn, pair.neg, walls(&pos, &ip, pair.pos))] {
        let f = Field::new(&ix, l, width, info, Some(n), &none, &other);
        for w in path.windows(2) {
            if let Some(k) = f.hits(w[0], w[1]).first() {
                if matches!(k, Key::Wall(_)) {
                    return Err(format!(
                        "the {} and {} tracks would touch near ({:.3}, {:.3}) mm: {} and {} are too close for both tracks to leave their pads (move a part further away, or give through points)",
                        net(pair.pos),
                        net(pair.neg),
                        w[0].x as f64 / 1e6,
                        w[0].y as f64 / 1e6,
                        a.pos.split('.').next().unwrap_or(""),
                        b.pos.split('.').next().unwrap_or("")
                    ));
                }
                return Err(format!(
                    "the {} track would come too close to {} near ({:.3}, {:.3}) mm (give the pair more room, a narrower width or gap, or through points)",
                    net(n),
                    describe(board, &ix, *k),
                    w[0].x as f64 / 1e6,
                    w[0].y as f64 / 1e6
                ));
            }
        }
    }
    let (pl, nl) = (length(&pos).round() as Coord, length(&negp).round() as Coord);
    Ok(PairRoute { pair: pair.clone(), layer, width, gap, tolerance: rules.tolerance, pos, neg: negp, pos_length: pl, neg_length: nl, mismatch: (pl - nl).abs() })
}
