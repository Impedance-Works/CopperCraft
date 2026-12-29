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
use coppercraft_drc::{LengthGroup, length_groups, net_length};
use coppercraft_geom::Coord;
use coppercraft_model::pairs::{Pair, scoped_pairs};
use coppercraft_model::pcb::{self, Board, NetId};
use serde::Serialize;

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
    /// Whether inter-pair growth may be suggested now: the pair is within its own limit.
    pub fn inter_ready(&self) -> bool {
        !self.over_own_limit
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
    let limits = pairs.iter().map(|pair| pair_limits(board, pair, &groups, &inter)).collect();
    GroupLimits { inter, pairs: limits }
}

/// A group rule whose scope covers only `pair`'s two nets is an intra-pair limit.
fn pair_local(g: &LengthGroup, pair: &Pair) -> bool {
    g.pair.is_none() && g.nets.len() == 2 && g.net(pair.pos).is_some() && g.net(pair.neg).is_some()
}

fn pair_limits(board: &Board, pair: &Pair, groups: &[LengthGroup], inter: &[LengthGroup]) -> PairLimits {
    let intra: Vec<LengthGroup> = groups
        .iter()
        .filter(|g| match g.pair.as_deref() {
            Some(name) => name == pair.name && (g.net(pair.pos).is_some() || g.net(pair.neg).is_some()),
            None => pair_local(g, pair),
        })
        .cloned()
        .collect();
    let intra_net = intra.iter().find_map(|g| own_limit_short(g, pair));
    PairLimits {
        pair: pair.clone(),
        pos_length: net_length(board, pair.pos),
        neg_length: net_length(board, pair.neg),
        intra,
        intra_net,
        over_own_limit: intra_net.is_some(),
        inter_target: inter_target(inter, pair),
        max_uncoupled: uncoupled_limit(board, pair),
    }
}

/// The shorter net under `g`, when its own limit is exceeded (with the tuning rounding tolerance).
fn own_limit_short(g: &LengthGroup, pair: &Pair) -> Option<NetId> {
    let mut worst: Option<(Coord, NetId)> = None;
    for net in [pair.pos, pair.neg] {
        let Some(entry) = g.net(net) else { continue };
        let Ok(target) = &entry.target else { continue };
        let Some(tolerance) = entry.tolerance else { continue };
        let short = (*target - entry.length).max(0);
        if short > tolerance.saturating_add(NEAR) && worst.is_none_or(|(most, _)| short > most) {
            worst = Some((short, net));
        }
    }
    worst.map(|(_, net)| net)
}

/// The longest target among the inter-pair groups covering either net of `pair`.
fn inter_target(inter: &[LengthGroup], pair: &Pair) -> Option<Result<Coord, String>> {
    let mut best: Option<Coord> = None;
    let mut error: Option<String> = None;
    for g in inter {
        for net in [pair.pos, pair.neg] {
            let Some(entry) = g.net(net) else { continue };
            match &entry.target {
                Ok(target) => best = Some(best.map_or(*target, |most| most.max(*target))),
                Err(e) => {
                    error.get_or_insert_with(|| e.clone());
                }
            }
        }
    }
    match error {
        Some(e) => Some(Err(e)),
        None => best.map(Ok),
    }
}

/// The DiffPairsRouting MaxUncoupledLength for `pair`, least over the copper layers its tracks use.
fn uncoupled_limit(board: &Board, pair: &Pair) -> Option<Coord> {
    let world = World::rules_only(board);
    let mut layers: Vec<usize> = board
        .items
        .iter()
        .filter(|i| i.net == Some(pair.pos) || i.net == Some(pair.neg))
        .filter_map(|i| match &i.kind {
            pcb::Kind::Track { layer, .. } | pcb::Kind::Arc { layer, .. } => world.layer_pos(*layer),
            _ => None,
        })
        .collect();
    layers.sort_unstable();
    layers.dedup();
    layers.into_iter().filter_map(|l| max_uncoupled(&world, board, pair, l)).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::Id;
    use coppercraft_model::pcb::{DiffPair, Item, Kind, Layer, Net, NetClass, PairClass, Rule, RuleKind};
    use coppercraft_model::rules::values::{DiffPairGaps, DiffPairsRouting, MatchedLengths};
    use coppercraft_model::rules::{Length, RuleValues};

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
        let mut r = Rule::new(RuleKind::MatchedLengths, name, priority);
        r.set_scope1(scope);
        let values = MatchedLengths { tolerance: Some(Length(mm(tolerance))), within_pair: Some(within), ..Default::default() };
        r.set_values(&RuleValues::MatchedLengths(values));
        r
    }

    fn pair_routing(name: &str, priority: i64, scope: &str, uncoupled: f64) -> Rule {
        let mut r = Rule::new(RuleKind::DiffPairsRouting, name, priority);
        r.set_scope1(scope);
        let gaps = DiffPairGaps { max_uncoupled_length: Some(Length(mm(uncoupled))), ..Default::default() };
        r.set_values(&RuleValues::DiffPairsRouting(DiffPairsRouting { gaps, layers: vec![] }));
        r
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
        assert!(bpair.inter_ready());
        assert_eq!(bpair.inter_target_length(), Some(mm(30.0)));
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
        assert_eq!(coppercraft_drc::length_groups(&b).iter().filter(|g| g.pair.as_deref() == Some("USB")).count(), 0);
    }
}
