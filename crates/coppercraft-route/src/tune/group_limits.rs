//! Pair grouping and rule limits for length tuning suggestions.
//!
//! Suggestions need two resolved answers: whether a differential pair's own P/N skew is over
//! its within-pair MatchedLengths limit (so fixing that comes first), and what inter-pair target
//! the group rules give it. Pair scope and MatchedLengths groups come from DRC's own resolution,
//! [`scoped_pairs`] and [`length_groups`]; differential pair limits come from the route pair
//! rule lookup. Rule priority, class scopes and overrides are therefore the same ones DRC and the
//! router use.

use super::pattern::NEAR;
use crate::pair::max_uncoupled;
use coppercraft_drc::world::World;
use coppercraft_drc::{LengthGroup, length_groups, net_lengths};
use coppercraft_geom::Coord;
use coppercraft_model::pairs::{Pair, scoped_pairs};
use coppercraft_model::pcb::{self, Board, NetId};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

/// Inter-pair group limits and each scoped pair's own limit.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GroupLimits {
    /// MatchedLengths group rules: a group of several nets, including single nets in the rule's
    /// scope and excluding nets outside it. Each group's target is its longest net. A group rule
    /// whose scope covers only one pair's two nets is that pair's `intra` limit instead.
    pub inter: Vec<LengthGroup>,
    /// One entry for each pair in [`scoped_pairs`] order.
    pub pairs: Vec<PairLimits>,
}

/// Why a pair must not take inter-pair growth yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InterBlock {
    /// The pair is over its own limit; lengthen `net` first.
    OwnLimit { net: NetId },
    /// A rule that decides the pair's own limit or its inter-pair target cannot be resolved;
    /// `reason` names the rule and the missing setting.
    Unresolved { reason: String },
}

/// Resolved length tuning limits for one differential pair.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PairLimits {
    /// The pair as DRC scopes see it.
    pub pair: Pair,
    /// The positive and negative net lengths, as MatchedLengths counts them.
    pub pos_length: Coord,
    pub neg_length: Coord,
    /// The pair's own MatchedLengths groups: a "within each pair" rule, or a group rule whose
    /// scope covers only this pair's two nets.
    pub intra: Vec<LengthGroup>,
    /// The net to lengthen for the pair's own limit when it is over.
    pub intra_net: Option<NetId>,
    /// P/N skew is over the pair's own limit, so an intra-pair suggestion must be done before
    /// inter-pair growth.
    pub over_own_limit: bool,
    /// Named reasons an own rule could not be resolved: an unknown delay target, or no tolerance
    /// for the rule's length or delay units. Non-empty makes [`PairLimits::inter_ready`] false
    /// even when `over_own_limit` is false.
    pub intra_unresolved: Vec<String>,
    /// The longest target among the inter-pair group rules covering either net of this pair;
    /// `None` when no group rule covers it. Delay rules carry their error when the board does
    /// not say how fast signals travel.
    pub inter_target: Option<Result<Coord, String>>,
    /// The DiffPairsRouting MaxUncoupledLength for the pair, least over the layers its tracks
    /// use; `None` when no rule gives one.
    pub max_uncoupled: Option<Coord>,
}

impl GroupLimits {
    /// The pair `net` belongs to, if any.
    pub fn pair(&self, net: NetId) -> Option<&PairLimits> {
        self.pairs.iter().find(|p| p.pair.pos == net || p.pair.neg == net)
    }
}

impl PairLimits {
    /// Whether inter-pair growth may be suggested now: the pair is within a resolved own limit
    /// and any inter-pair rule covering it has a resolved target.
    pub fn inter_ready(&self) -> bool {
        !self.over_own_limit && self.intra_unresolved.is_empty() && !matches!(&self.inter_target, Some(Err(_)))
    }

    /// What blocks inter-pair growth: an over-limit net first, then the first unresolved own
    /// rule, then an unknown inter-pair target. `None` exactly when [`inter_ready`](Self::inter_ready).
    pub fn inter_block(&self) -> Option<InterBlock> {
        if let Some(net) = self.intra_net {
            return Some(InterBlock::OwnLimit { net });
        }
        if let Some(reason) = self.intra_unresolved.first() {
            return Some(InterBlock::Unresolved { reason: reason.clone() });
        }
        match &self.inter_target {
            Some(Err(reason)) => Some(InterBlock::Unresolved { reason: reason.clone() }),
            _ => None,
        }
    }

    /// The inter-pair target when a group rule covers the pair and it is known.
    pub fn inter_target_length(&self) -> Option<Coord> {
        match &self.inter_target {
            Some(Ok(target)) => Some(*target),
            _ => None,
        }
    }
}

/// Resolve the pair scopes and their intra-pair and inter-pair limits for suggestions.
pub fn group_limits(board: &Board) -> GroupLimits {
    let groups = length_groups(board);
    let pairs = scoped_pairs(board);
    let inter: Vec<LengthGroup> = groups.iter().filter(|g| g.pair.is_none() && !pairs.iter().any(|p| pair_local(g, p))).cloned().collect();
    // Everything that takes a walk over the board is worked out here, once for all the pairs.
    let mut lengths = net_lengths(board, pairs.iter().flat_map(|p| [p.pos, p.neg])).into_iter();
    let uncoupled = Uncoupled::of(board);
    let limits = pairs
        .iter()
        .map(|pair| {
            let lengths = [lengths.next().unwrap_or(0), lengths.next().unwrap_or(0)];
            pair_limits(board, pair, lengths, uncoupled.limit(board, pair), &groups, &inter)
        })
        .collect();
    GroupLimits { inter, pairs: limits }
}

/// A group rule whose scope covers only `pair`'s two nets is an intra-pair limit.
fn pair_local(g: &LengthGroup, pair: &Pair) -> bool {
    g.pair.is_none() && g.nets.len() == 2 && g.net(pair.pos).is_some() && g.net(pair.neg).is_some()
}

fn pair_limits(board: &Board, pair: &Pair, [pos_length, neg_length]: [Coord; 2], max_uncoupled: Option<Coord>, groups: &[LengthGroup], inter: &[LengthGroup]) -> PairLimits {
    let intra: Vec<LengthGroup> = groups
        .iter()
        .filter(|g| match g.pair.as_deref() {
            Some(name) => name == pair.name && (g.net(pair.pos).is_some() || g.net(pair.neg).is_some()),
            None => pair_local(g, pair),
        })
        .cloned()
        .collect();
    let (intra_net, intra_unresolved) = own_limits(board, &intra, pair);
    PairLimits {
        pair: pair.clone(),
        pos_length,
        neg_length,
        intra,
        intra_net,
        over_own_limit: intra_net.is_some(),
        intra_unresolved,
        inter_target: inter_target(board, inter, pair),
        max_uncoupled,
    }
}

/// The shorter net that is over its own limit (with the tuning rounding tolerance), and the named
/// reasons any own rule could not be resolved.
fn own_limits(board: &Board, intra: &[LengthGroup], pair: &Pair) -> (Option<NetId>, Vec<String>) {
    let mut worst: Option<(Coord, NetId)> = None;
    let mut unresolved = vec![];
    for g in intra {
        for net in [pair.pos, pair.neg] {
            let Some(entry) = g.net(net) else { continue };
            let name = board.net_name(net).unwrap_or("?");
            match &entry.target {
                Err(e) => unresolved.push(named_error(&g.rule, name, e)),
                Ok(target) => {
                    let Some(tolerance) = entry.tolerance else {
                        unresolved.push(missing_tolerance(&g.rule, name, g.by_delay));
                        continue;
                    };
                    let short = (*target - entry.length).max(0);
                    if short > tolerance.saturating_add(NEAR) && worst.is_none_or(|(most, _)| short > most) {
                        worst = Some((short, net));
                    }
                }
            }
        }
    }
    (worst.map(|(_, net)| net), unresolved)
}

fn named_error(rule: &str, net: &str, error: &str) -> String {
    format!("{rule}: {net}: {error}")
}

fn missing_tolerance(rule: &str, net: &str, by_delay: bool) -> String {
    if by_delay {
        format!("{rule}: {net}: the rule has no delay tolerance; set DELAYTOLERANCE in picoseconds for this rule")
    } else {
        format!("{rule}: {net}: the rule has no tolerance; set TOLERANCE for this rule")
    }
}

/// The longest target among the inter-pair groups covering either net of `pair`.
fn inter_target(board: &Board, inter: &[LengthGroup], pair: &Pair) -> Option<Result<Coord, String>> {
    let mut best: Option<Coord> = None;
    let mut error: Option<String> = None;
    for g in inter {
        for net in [pair.pos, pair.neg] {
            let Some(entry) = g.net(net) else { continue };
            match &entry.target {
                Ok(target) => best = Some(best.map_or(*target, |most| most.max(*target))),
                Err(e) => {
                    let name = board.net_name(net).unwrap_or("?");
                    error.get_or_insert_with(|| named_error(&g.rule, name, e));
                }
            }
        }
    }
    match error {
        Some(e) => Some(Err(e)),
        None => best.map(Ok),
    }
}

/// What [`Uncoupled::limit`] asks of the board, read once.
struct Uncoupled {
    world: World,
    /// The copper layers each net's tracks and arcs use.
    layers: HashMap<NetId, BTreeSet<usize>>,
}

impl Uncoupled {
    fn of(board: &Board) -> Uncoupled {
        let world = World::rules_only(board);
        let mut layers: HashMap<NetId, BTreeSet<usize>> = HashMap::new();
        for i in &board.items {
            if let (Some(net), pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. }) = (i.net, &i.kind)
                && let Some(l) = world.layer_pos(*layer)
            {
                layers.entry(net).or_default().insert(l);
            }
        }
        Uncoupled { world, layers }
    }

    /// The DiffPairsRouting MaxUncoupledLength for `pair`, least over the copper layers its tracks use.
    fn limit(&self, board: &Board, pair: &Pair) -> Option<Coord> {
        let layers: BTreeSet<usize> = [pair.pos, pair.neg].iter().filter_map(|net| self.layers.get(net)).flatten().copied().collect();
        layers.into_iter().filter_map(|l| max_uncoupled(&self.world, board, pair, l)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::Id;
    use coppercraft_model::pcb::{DiffPair, Item, Kind, Layer, LayerStack, Net, NetClass, PairClass, Pad, PadShape, Rule, RuleKind, StackKind, StackLayer, Via};
    use coppercraft_model::rules::RuleValues;
    use coppercraft_model::rules::values::MatchedLengths;

    const NAMES: [&str; 8] = ["A_P", "A_N", "B_P", "B_N", "C_P", "C_N", "S", "U"];

    fn track(b: &mut Board, net: usize, len: f64) {
        let id = Id(b.items.len() as u64 + 1);
        let kind = Kind::Track { layer: Layer::Copper(0), a: pt(0, mm(net as f64)), b: pt(mm(len), mm(net as f64)), width: mm(0.2) };
        b.items.push(Item { id, origin: None, net: Some(NetId(net as u32)), kind }.into());
    }

    /// Pairs A, B and C; class Bus has A, B, C and the single net S; U is unrelated and longer.
    fn board(lengths: [f64; 8]) -> Board {
        let mut b = Board { nets: NAMES.iter().map(|n| Net { name: (*n).into() }).collect(), ..Default::default() };
        b.pairs = [("A", 0usize, 1usize), ("B", 2usize, 3usize), ("C", 4usize, 5usize)].into_iter().map(|(name, pos, neg)| DiffPair { name: name.into(), positive: NAMES[pos].into(), negative: NAMES[neg].into() }).collect();
        b.pair_classes = vec![PairClass { name: "Slow".into(), pairs: vec!["A".into(), "C".into()] }, PairClass { name: "Fast".into(), pairs: vec!["B".into()] }];
        b.classes = vec![NetClass { name: "Bus".into(), nets: NAMES[..7].iter().map(|s| (*s).into()).collect() }];
        for (net, len) in lengths.into_iter().enumerate() {
            track(&mut b, net, len);
        }
        b
    }

    fn matched(name: &str, priority: i64, scope: &str, tolerance: f64, within: bool) -> Rule {
        let values = MatchedLengths { within_pair: Some(within), ..Default::default() };
        let mut r = matched_with(name, priority, scope, values);
        r.set("TOLERANCE", format!("{tolerance}mm"));
        r
    }

    fn matched_with(name: &str, priority: i64, scope: &str, values: MatchedLengths) -> Rule {
        let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
        r.set_scope1(scope);
        r.set_values(&RuleValues::MatchedLengths(values));
        r
    }

    fn delay_rule(name: &str, priority: i64, scope: &str, delay_ps: Option<f64>, within: bool) -> Rule {
        let values = MatchedLengths { use_delay: Some(true), delay_tolerance: delay_ps, within_pair: Some(within), ..Default::default() };
        let mut r = matched_with(name, priority, scope, values);
        r.set("TOLERANCE", "0.1mm");
        r
    }

    fn pair_routing(name: &str, priority: i64, scope: &str, uncoupled: f64) -> Rule {
        let mut r = Rule::new(RuleKind::DiffPairsRouting, name, priority);
        r.set_scope1(scope);
        r.set("MAXUNCOUPLEDLENGTH", format!("{uncoupled}mm"));
        r
    }

    fn delay_stack(dk: Option<f64>) -> LayerStack {
        let copper = |n, kind| StackLayer { layer: Some(Layer::Copper(n)), name: format!("L{n}"), kind, thickness: 35_000, material: String::new(), dielectric_constant: None, ply: None, altium: None };
        let core = StackLayer { layer: None, name: "Core".into(), kind: StackKind::Dielectric, thickness: 200_000, material: String::new(), dielectric_constant: dk, ply: None, altium: None };
        LayerStack { layers: vec![copper(0, StackKind::Signal), core, copper(1, StackKind::Signal)] }
    }

    fn find_pair<'a>(limits: &'a GroupLimits, name: &str) -> &'a PairLimits {
        limits.pairs.iter().find(|p| p.pair.name == name).unwrap_or_else(|| panic!("no pair {name}"))
    }

    #[test]
    fn group_limits_pn_over_own_limit_comes_before_inter_pair_growth() {
        let mut b = board([20.0, 18.0, 20.0, 20.0, 21.0, 21.0, 30.0, 50.0]);
        b.rules = vec![
            matched("Bus", 30, "InNetClass('Bus')", 0.2, false),
            matched("A skew", 10, "InDifferentialPair('A')", 0.1, true),
            matched("B skew", 10, "InDifferentialPair('B')", 0.5, true),
        ];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(a.over_own_limit, "{a:?}");
        assert_eq!(a.intra_net, Some(NetId(1)));
        assert!(!a.inter_ready());
        assert_eq!(a.inter_target_length(), Some(mm(30.0)));
        assert!(a.intra.iter().any(|g| g.rule == "A skew" && g.net(NetId(0)).is_some_and(|n| n.tolerance == Some(mm(0.1)))));
        let bpair = find_pair(&limits, "B");
        assert!(!bpair.over_own_limit, "{bpair:?}");
        assert_eq!(bpair.intra_net, None);
        assert_eq!(bpair.intra.iter().find(|g| g.rule == "B skew").and_then(|g| g.net(NetId(2))).and_then(|n| n.tolerance), Some(mm(0.5)));
        assert!(bpair.inter_ready());
        assert_eq!(bpair.inter_target_length(), Some(mm(30.0)));
        assert_eq!(limits.inter.iter().find(|g| g.rule == "Bus").and_then(|g| g.net(NetId(0))).and_then(|n| n.tolerance), Some(mm(0.2)));
    }

    #[test]
    fn group_limits_longest_inter_target_includes_single_nets_not_unrelated() {
        let mut b = board([20.0, 20.0, 21.0, 21.0, 22.0, 22.0, 30.0, 50.0]);
        b.rules = vec![matched("Bus", 10, "InNetClass('Bus')", 0.2, false)];
        let limits = group_limits(&b);
        assert_eq!(limits.inter.len(), 1, "{:?}", limits.inter);
        let bus = &limits.inter[0];
        assert_eq!(bus.rule, "Bus");
        assert!(bus.net(NetId(6)).is_some(), "single net S is in the group");
        assert!(bus.net(NetId(7)).is_none(), "unrelated U is outside the group");
        assert_eq!(bus.net(NetId(0)).and_then(|n| n.tolerance), Some(mm(0.2)));
        assert_eq!(bus.nets.iter().map(|n| n.net).collect::<Vec<_>>(), (0..7u32).map(NetId).collect::<Vec<_>>());
        let target = bus.net(NetId(0)).and_then(|n| n.target.as_ref().ok()).copied();
        assert_eq!(target, Some(mm(30.0)), "the single net S is longest, not unrelated U at 50mm");
        for name in ["A", "B", "C"] {
            let p = find_pair(&limits, name);
            assert_eq!(p.inter_target_length(), Some(mm(30.0)), "{name}");
        }
    }

    #[test]
    fn group_limits_class_specific_limits_and_overrides() {
        let mut b = board([20.0, 19.9, 20.0, 19.7, 21.0, 21.0, 30.0, 50.0]);
        b.rules = vec![
            matched("Bus", 30, "InNetClass('Bus')", 1.0, false),
            matched("Slow skew", 20, "InDifferentialPairClass('Slow')", 0.2, true),
            matched("Fast skew", 20, "InDifferentialPairClass('Fast')", 0.5, true),
            matched("A skew override", 5, "InDifferentialPair('A')", 0.05, true),
            pair_routing("Pairs", 30, "All", 5.0),
            pair_routing("Slow pairs", 20, "InDifferentialPairClass('Slow')", 3.0),
            pair_routing("Fast pairs", 20, "InDifferentialPairClass('Fast')", 2.0),
            pair_routing("B pair override", 5, "InDifferentialPair('B')", 1.0),
        ];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(a.over_own_limit, "A's 0.1mm skew is over its 0.05mm override, not under Slow's 0.2mm: {a:?}");
        assert_eq!(a.intra.iter().map(|g| g.rule.as_str()).collect::<Vec<_>>(), vec!["A skew override"]);
        assert_eq!(a.intra[0].net(NetId(0)).and_then(|n| n.tolerance), Some(mm(0.05)));
        assert_eq!(a.max_uncoupled, Some(mm(3.0)), "A takes the Slow pair class limit, not the base");
        let bpair = find_pair(&limits, "B");
        assert!(!bpair.over_own_limit, "B's 0.3mm skew is inside Fast's 0.5mm limit: {bpair:?}");
        assert_eq!(bpair.intra.iter().map(|g| g.rule.as_str()).collect::<Vec<_>>(), vec!["Fast skew"]);
        assert_eq!(bpair.intra[0].net(NetId(2)).and_then(|n| n.tolerance), Some(mm(0.5)));
        assert_eq!(bpair.max_uncoupled, Some(mm(1.0)), "B's pair override beats the Fast class limit");
        let c = find_pair(&limits, "C");
        assert!(!c.over_own_limit);
        assert_eq!(c.intra.iter().map(|g| g.rule.as_str()).collect::<Vec<_>>(), vec!["Slow skew"]);
        assert_eq!(c.intra[0].net(NetId(4)).and_then(|n| n.tolerance), Some(mm(0.2)));
        assert_eq!(c.max_uncoupled, Some(mm(3.0)));
        assert_eq!(limits.inter.iter().find(|g| g.rule == "Bus").and_then(|g| g.net(NetId(0))).and_then(|n| n.tolerance), Some(mm(1.0)));
    }

    #[test]
    fn group_limits_pair_scope_follows_drc_scoped_pairs() {
        let mut b = Board { nets: ["A_P", "A_N", "USB_P", "USB_N"].iter().map(|n| Net { name: (*n).into() }).collect(), ..Default::default() };
        b.pairs.push(DiffPair { name: "A".into(), positive: "A_P".into(), negative: "A_N".into() });
        for (net, len) in [20.0, 19.0, 22.0, 21.0].into_iter().enumerate() {
            track(&mut b, net, len);
        }
        b.rules.push(matched("Skew", 1, "All", 0.1, true));
        let limits = group_limits(&b);
        let scoped = coppercraft_model::pairs::scoped_pairs(&b);
        assert_eq!(limits.pairs.iter().map(|p| p.pair.clone()).collect::<Vec<_>>(), scoped);
        assert_eq!(limits.pairs.len(), 1);
        assert_eq!(limits.pairs[0].pair.name, "A");
        assert!(limits.pairs[0].intra.iter().all(|g| g.pair.as_deref() == Some("A")));
        assert_eq!(limits.pairs[0].intra.iter().find(|g| g.rule == "Skew").and_then(|g| g.net(NetId(0))).and_then(|n| n.tolerance), Some(mm(0.1)));
        assert_eq!(coppercraft_drc::length_groups(&b).iter().filter(|g| g.pair.as_deref() == Some("USB")).count(), 0);
    }

    #[test]
    fn group_limits_missing_own_tolerance_blocks_inter_growth_by_name() {
        let mut b = board([20.0, 20.0, 20.0, 20.0, 21.0, 21.0, 30.0, 50.0]);
        b.rules = vec![
            matched("Bus", 30, "InNetClass('Bus')", 1.0, false),
            matched_with("No tolerance", 10, "InDifferentialPair('A')", MatchedLengths { within_pair: Some(true), ..Default::default() }),
        ];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(!a.over_own_limit, "{a:?}");
        assert_eq!(a.intra_net, None);
        assert!(!a.inter_ready(), "{a:?}");
        assert!(!a.intra_unresolved.is_empty(), "{a:?}");
        assert!(a.intra.iter().find(|g| g.rule == "No tolerance").and_then(|g| g.net(NetId(0))).is_some_and(|n| n.tolerance.is_none()), "{a:?}");
        let reason = a.intra_unresolved.iter().find(|r| r.contains("A_P")).unwrap_or_else(|| panic!("{a:?}"));
        assert!(reason.contains("No tolerance") && reason.contains("TOLERANCE"), "{reason}");
        assert_eq!(a.inter_block(), Some(InterBlock::Unresolved { reason: a.intra_unresolved[0].clone() }));
        assert_eq!(a.inter_target_length(), Some(mm(30.0)));
        assert!(find_pair(&limits, "B").inter_ready());
    }

    #[test]
    fn group_limits_unknown_delay_blocks_own_limit_by_name() {
        let mut b = board([20.0, 19.0, 20.0, 20.0, 21.0, 21.0, 30.0, 50.0]);
        b.stack = delay_stack(None);
        b.rules = vec![delay_rule("A delay", 10, "InDifferentialPair('A')", Some(1.0), true)];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(!a.over_own_limit, "{a:?}");
        assert!(!a.inter_ready(), "{a:?}");
        let reason = a.intra_unresolved.iter().find(|r| r.contains("A_P")).unwrap_or_else(|| panic!("{a:?}"));
        assert!(reason.contains("A delay") && reason.contains("has no Dk") && reason.contains("pcb.stackup.layer"), "{reason}");
        assert!(matches!(a.inter_block(), Some(InterBlock::Unresolved { .. })));
    }

    #[test]
    fn group_limits_delay_target_counts_the_time_through_a_via() {
        let mut b = Board {
            nets: vec![Net { name: "A_P".into() }, Net { name: "A_N".into() }],
            pairs: vec![DiffPair { name: "A".into(), positive: "A_P".into(), negative: "A_N".into() }],
            stack: delay_stack(Some(4.2)),
            rules: vec![delay_rule("A delay", 10, "InDifferentialPair('A')", Some(0.1), true)],
            ..Default::default()
        };
        let mut put = |net: u32, kind: Kind| {
            let id = Id(b.items.len() as u64 + 1);
            b.items.push(Item { id, origin: None, net: Some(NetId(net)), kind }.into());
        };
        let y = |net: u32| mm(net as f64 * 5.0);
        let pad = |net: u32, x: f64, layer: Layer| Kind::Pad(Pad { name: "1".into(), at: pt(mm(x), y(net)), angle: 0.0, layer, shape: PadShape::Round, size: pt(mm(1.0), mm(1.0)), bottom: None, mid: None, expansion: Default::default(), hole: None, net: Some(NetId(net)) });
        let track = |net: u32, layer: u8, a: f64, e: f64| Kind::Track { layer: Layer::Copper(layer), a: pt(mm(a), y(net)), b: pt(mm(e), y(net)), width: mm(0.2) };
        put(0, pad(0, 0.0, Layer::Copper(0)));
        put(0, pad(0, 20.0, Layer::Copper(0)));
        put(0, track(0, 0, 0.0, 20.0));
        put(1, pad(1, 0.0, Layer::Copper(0)));
        put(1, pad(1, 20.0, Layer::Copper(1)));
        put(1, track(1, 0, 0.0, 10.0));
        put(1, Kind::Via(Via { at: pt(mm(10.0), y(1)), diameter: mm(0.6), hole: mm(0.3), from: Layer::Copper(0), to: Layer::Copper(1), mask: Default::default() }));
        put(1, track(1, 1, 10.0, 20.0));
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(a.over_own_limit, "{a:?}");
        assert_eq!(a.intra_net, Some(NetId(0)));
        let net = a.intra[0].net(NetId(0)).unwrap();
        let target = net.target.as_ref().unwrap_or_else(|e| panic!("{e}"));
        assert!(*target > net.length + mm(0.2), "{net:?}");
    }

    #[test]
    fn group_limits_missing_delay_tolerance_blocks_inter_growth() {
        let mut b = board([20.0, 19.0, 20.0, 20.0, 21.0, 21.0, 30.0, 50.0]);
        b.stack = delay_stack(Some(4.2));
        b.rules = vec![delay_rule("A delay", 10, "InDifferentialPair('A')", None, true)];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(!a.over_own_limit, "{a:?}");
        assert!(!a.inter_ready(), "{a:?}");
        assert!(a.intra_unresolved.iter().any(|r| r.contains("A delay") && r.contains("A_P") && r.contains("DELAYTOLERANCE")), "{:?}", a.intra_unresolved);
        assert!(matches!(a.inter_block(), Some(InterBlock::Unresolved { .. })));
    }

    #[test]
    fn group_limits_unknown_inter_delay_is_not_ready() {
        let mut b = board([20.0, 20.0, 21.0, 21.0, 22.0, 22.0, 30.0, 50.0]);
        b.stack = delay_stack(None);
        b.rules = vec![delay_rule("Bus delay", 10, "InNetClass('Bus')", Some(1.0), false)];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(a.intra.is_empty());
        assert!(!a.inter_ready(), "{a:?}");
        let reason = a.inter_target.as_ref().and_then(|t| t.as_ref().err()).unwrap_or_else(|| panic!("{a:?}"));
        assert!(reason.contains("Bus delay") && reason.contains("A_P") && reason.contains("has no Dk"), "{reason}");
        assert_eq!(a.inter_block(), Some(InterBlock::Unresolved { reason: reason.clone() }));
    }

    #[test]
    fn group_limits_own_limit_precedes_unresolved_own_rules() {
        let mut b = board([20.0, 19.9, 20.0, 20.0, 21.0, 21.0, 30.0, 50.0]);
        b.rules = vec![
            matched("A skew", 10, "InDifferentialPair('A')", 0.05, true),
            matched_with("A unresolved", 5, "InDifferentialPair('A')", MatchedLengths { tolerance: None, within_pair: Some(false), ..Default::default() }),
        ];
        let limits = group_limits(&b);
        let a = find_pair(&limits, "A");
        assert!(a.over_own_limit, "{a:?}");
        assert_eq!(a.intra_net, Some(NetId(1)));
        assert!(!a.inter_ready(), "{a:?}");
        assert_eq!(a.inter_block(), Some(InterBlock::OwnLimit { net: NetId(1) }));
        assert_eq!(a.intra.iter().find(|g| g.rule == "A skew").and_then(|g| g.net(NetId(0))).and_then(|n| n.tolerance), Some(mm(0.05)));
        assert!(a.intra_unresolved.iter().any(|r| r.contains("A unresolved") && r.contains("TOLERANCE")), "{:?}", a.intra_unresolved);
    }
}
