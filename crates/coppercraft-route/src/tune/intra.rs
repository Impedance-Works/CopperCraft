//! Read-only bump placement suggestions for a differential pair's own skew.
//!
//! A suggestion starts from each non-cancelling skew site on the lane that needs length for an
//! authoritative pair that is over its own MatchedLengths limit, asks [`RunSelector`] for a legal
//! run after the site on the site's layer, and never adds so much that the lane passes its
//! resolved own-rule target. Suggestions are independent: the board is never changed, so each
//! `target` is the lane's current length plus that suggestion's own `amount`, not a total
//! accumulated with earlier suggestions. Nothing on the board is changed.

use std::cell::OnceCell;
use super::TuneOptions;
use super::group_limits::{PairLimits, group_limits};
use super::runs::{RouteDirection, Run, RunSelector};
use crate::skew_sites::{SkewSite, skew_sites};
use coppercraft_geom::{Coord, Point};
use coppercraft_model::Id;
use coppercraft_model::pcb::{Board, Layer, NetId};
use serde::Serialize;

/// One deterministic intra-pair bump suggestion for a site, or why no run can take it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IntraSuggestion {
    /// The skew site the suggestion is for.
    pub position: Point,
    /// The copper layer of the site and chosen run.
    pub layer: Layer,
    /// The lane to lengthen at this site.
    pub net: NetId,
    /// The extra length suggested at this site, capped by the pair's remaining own-rule mismatch.
    pub amount: Coord,
    /// The absolute length `net` would reach from the unchanged board if only this suggestion's
    /// `amount` were added: its current length plus `amount`. Earlier suggestions do not advance
    /// it, because the board is unchanged until one is applied.
    pub target: Coord,
    /// The chosen straight track, when a run has room.
    pub track: Option<Id>,
    /// The chosen run's usable range on `track`.
    pub range: Option<(Point, Point)>,
    /// How much extra length the chosen run can legally add.
    pub room: Option<Coord>,
    /// Why no run could take the suggestion, when `track` is absent.
    pub reason: Option<String>,
    /// Distance from the site to the chosen run.
    pub distance: Option<Coord>,
}

/// Suggest where to add bumps for a differential pair's own skew without changing the board.
///
/// `pos` and `neg` must name one pair DRC scopes ([`group_limits`]). An unresolved own rule is an
/// error; a pair within its own limit gives no suggestions. Each eligible site's actionable
/// amount is capped by the remaining mismatch to the resolved own-rule target, so several sites or
/// opposite bends together do not lengthen past it; failed picks do not consume that remaining
/// amount and zero additions are omitted. A delay rule may require lengthening the physically
/// longer lane, so the target is the rule's resolved net target, not the partner's length. Each
/// pick is directed through the site's layer and downstream track. Because the board is unchanged,
/// every suggestion's `target` is `net`'s current length plus its own `amount`.
pub fn suggest_intra(board: &Board, pos: NetId, neg: NetId, opts: &TuneOptions) -> Result<Vec<IntraSuggestion>, String> {
    if pos == neg {
        return Err("the positive and negative nets are the same: give the two nets of the pair".into());
    }
    let limits = group_limits(board);
    let pair = limits
        .pairs
        .iter()
        .find(|p| (p.pair.pos == pos && p.pair.neg == neg) || (p.pair.pos == neg && p.pair.neg == pos))
        .ok_or_else(|| {
            let (p, n) = (board.net_name(pos).unwrap_or("?"), board.net_name(neg).unwrap_or("?"));
            format!("{p} and {n} are not a differential pair on the board (define the pair in the Differential Pairs Editor first)")
        })?;
    suggest_intra_for(board, pair, &OnceCell::new(), opts)
}

/// [`suggest_intra`] for `pair` of limits the caller has worked out, which are those of `board`.
/// `selector` is built when a pair first needs it and shared by the caller's later pairs.
pub fn suggest_intra_for<'a>(board: &'a Board, pair: &PairLimits, selector: &OnceCell<RunSelector<'a>>, opts: &TuneOptions) -> Result<Vec<IntraSuggestion>, String> {
    if !pair.intra_unresolved.is_empty() {
        return Err(format!("cannot suggest bumps for pair {}: the pair's own length limit cannot be resolved: {}", pair.pair.name, pair.intra_unresolved.join("; ")));
    }
    if !pair.over_own_limit {
        return Ok(vec![]);
    }
    let Some(net) = pair.intra_net else { return Ok(vec![]) };
    let (current, partner_len) = if net == pair.pair.pos { (pair.pos_length, pair.neg_length) } else { (pair.neg_length, pair.pos_length) };
    let goal = own_target(board, pair, net)?;
    if goal <= current {
        let name = board.net_name(net).unwrap_or("?");
        return Err(format!(
            "cannot suggest bumps for {name} in pair {}: its own target {} is not longer than its current {} length (bump suggestions only add length; shorten the route or fix the rule target)",
            pair.pair.name,
            mm(goal),
            mm(current)
        ));
    }
    let sites = skew_sites(board, pair.pair.pos, pair.pair.neg)?;
    let selector = selector.get_or_init(|| RunSelector::new(board));
    let out = place_sites(net, current, goal, sites, current >= partner_len, |net, at, layer, target, direction| {
        selector.select_directed(net, None, Some((at, layer)), target, opts, direction)
    });
    if out.is_empty() {
        let name = board.net_name(net).unwrap_or("?");
        return Err(format!(
            "cannot suggest bumps for {name} in pair {}: the pair has no non-cancelling skew site to lengthen {name} (fix the pair's route or tune {name} directly)",
            pair.pair.name
        ));
    }
    Ok(out)
}

/// Turn sites into suggestions, capping successful amounts by the remaining mismatch. A failed
/// pick is reported but does not consume the remaining amount for later sites.
fn place_sites<F>(
    net: NetId,
    current: Coord,
    goal: Coord,
    sites: impl IntoIterator<Item = SkewSite>,
    accept_other_lane: bool,
    mut pick: F,
) -> Vec<IntraSuggestion>
where
    F: FnMut(NetId, Point, Layer, Coord, Option<RouteDirection>) -> Result<Run, String>,
{
    let mut remaining = goal - current;
    let mut out = vec![];
    for site in sites {
        if site.shorter != net && !accept_other_lane {
            continue;
        }
        let Some(amount) = site_amount(&site, remaining) else { continue };
        let target = current.saturating_add(amount);
        let direction = site.downstream.map(|(track, from, to)| RouteDirection::downstream(track, from, to));
        match pick(net, site.at, site.layer, target, direction) {
            Ok(run) => {
                remaining -= amount;
                out.push(IntraSuggestion {
                    position: site.at,
                    layer: site.layer,
                    net,
                    amount,
                    target,
                    track: Some(run.track),
                    range: Some(run.range),
                    room: Some(run.room),
                    reason: None,
                    distance: Some(run.distance),
                });
                if remaining <= 0 {
                    break;
                }
            }
            Err(reason) => out.push(IntraSuggestion {
                position: site.at,
                layer: site.layer,
                net,
                amount,
                target,
                track: None,
                range: None,
                room: None,
                reason: Some(reason),
                distance: None,
            }),
        }
    }
    out
}

/// The resolved own-rule length target for `net`, the longest target its own rules demand.
fn own_target(board: &Board, pair: &PairLimits, net: NetId) -> Result<Coord, String> {
    let name = board.net_name(net).unwrap_or("?");
    let mut target: Option<Coord> = None;
    for group in &pair.intra {
        let Some(entry) = group.net(net) else { continue };
        match &entry.target {
            Ok(length) => target = Some(target.map_or(*length, |best| best.max(*length))),
            Err(reason) => {
                return Err(format!(
                    "cannot suggest bumps for {name} in pair {}: rule {} has no resolved target for {name}: {reason} (fix the stack or rule before tuning)",
                    pair.pair.name, group.rule
                ));
            }
        }
    }
    target.ok_or_else(|| {
        format!(
            "cannot suggest bumps for {name} in pair {}: its own MatchedLengths rule gives no target for {name} (set the rule target or scope it to the pair)",
            pair.pair.name
        )
    })
}

/// What a site may add, capped by the pair's remaining own-rule mismatch.
fn site_amount(site: &SkewSite, remaining: Coord) -> Option<Coord> {
    if remaining <= 0 {
        return None;
    }
    let amount = site.amount.min(remaining);
    (amount > 0).then_some(amount)
}

fn mm(v: Coord) -> String {
    format!("{:.3}mm", v as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_drc::{GroupNet, LengthGroup, net_length};
    use coppercraft_geom::{mm, pt};
    use coppercraft_model::pairs::Pair;
    use coppercraft_model::pcb::{DiffPair, Item, Kind, Net, Rule, RuleKind};
    use coppercraft_model::rules::RuleValues;
    use coppercraft_model::rules::values::MatchedLengths;

    fn board() -> Board {
        Board {
            nets: vec![Net { name: "D+".into() }, Net { name: "D-".into() }],
            pairs: vec![DiffPair { name: "D".into(), positive: "D+".into(), negative: "D-".into() }],
            ..Default::default()
        }
    }

    fn add_track(b: &mut Board, id: u64, net: u32, a: Point, e: Point) {
        b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: Kind::Track { layer: Layer::Copper(0), a, b: e, width: mm(0.25) } }.into());
    }

    fn skew_rule(tolerance: Option<f64>) -> Rule {
        let mut r = Rule::new(RuleKind::MatchedLengths, "Pair skew", 10);
        r.set_scope1("InDifferentialPair('D')");
        r.set_values(&RuleValues::MatchedLengths(MatchedLengths { within_pair: Some(true), ..Default::default() }));
        if let Some(t) = tolerance {
            r.set("TOLERANCE", format!("{t}mm"));
        }
        r
    }

    fn opts() -> TuneOptions {
        TuneOptions { amplitude: Some(mm(0.5)), spacing: Some(mm(0.3)), ..Default::default() }
    }

    fn bend_board(tolerance: Option<f64>) -> (Board, f64, Point, Point) {
        let mut b = board();
        b.rules.push(skew_rule(tolerance));
        let w = mm(0.25) as f64;
        let gap = mm(0.2) as f64;
        let d = (w + gap) / 2.0 + 2.0;
        let t = (22.5_f64).to_radians().tan();
        let s = d / 2.0_f64.sqrt();
        let (i1, i2) = (pt(mm(6.0) - (d * t).round() as Coord, mm(0.0) + d.round() as Coord), pt(mm(10.0) - s.round() as Coord, mm(4.0) + s.round() as Coord));
        let (o1, o2) = (pt(mm(6.0) + (d * t).round() as Coord, -(d.round() as Coord)), pt(mm(10.0) + s.round() as Coord, mm(4.0) - s.round() as Coord));
        let inner = [pt(0, d.round() as Coord), i1, i2];
        let outer = [pt(0, -(d.round() as Coord)), o1, o2];
        for (k, seg) in inner.windows(2).enumerate() {
            add_track(&mut b, 1 + k as u64, 0, seg[0], seg[1]);
        }
        for (k, seg) in outer.windows(2).enumerate() {
            add_track(&mut b, 11 + k as u64, 1, seg[0], seg[1]);
        }
        let expect = 2.0 * (w + gap) * t;
        (b, expect, i1, i2)
    }

    #[test]
    fn inner_bend_at_45_degrees_suggests_the_track_right_after_it() {
        let (b, expect, i1, i2) = bend_board(Some(0.05));
        let before = b.clone();
        let out = suggest_intra(&b, NetId(0), NetId(1), &opts()).unwrap();
        assert_eq!(b, before, "suggestions must not change the board");
        assert_eq!(out.len(), 1, "{out:?}");
        let s = &out[0];
        assert_eq!(s.position, i1);
        assert_eq!(s.layer, Layer::Copper(0));
        assert_eq!(s.net, NetId(0));
        assert!((s.amount as f64 - expect).abs() <= 1_000.0, "{} vs {expect}", s.amount);
        assert_eq!(s.target, net_length(&b, NetId(0)) + s.amount);
        assert!(s.target <= net_length(&b, NetId(1)), "must not lengthen past the partner");
        assert_eq!(s.track, Some(Id(2)));
        assert_eq!(s.range, Some((i1, i2)));
        assert!(s.room.is_some_and(|room| room >= s.amount), "{:?}", s.room);
        assert_eq!(s.reason, None);
        assert_eq!(s.distance, Some(0));
    }

    #[test]
    fn reversed_turn_direction_still_suggests_the_track_after_the_bend() {
        let (mut b, expect, i1, i2) = bend_board(Some(0.05));
        for it in b.items.iter_mut() {
            if let Kind::Track { a, b, .. } = &mut it.kind {
                a.y = -a.y;
                b.y = -b.y;
            }
        }
        let out = suggest_intra(&b, NetId(0), NetId(1), &opts()).unwrap();
        assert_eq!(out.len(), 1, "{out:?}");
        let s = &out[0];
        assert_eq!(s.position, pt(i1.x, -i1.y));
        assert_eq!(s.net, NetId(0));
        assert!((s.amount as f64 - expect).abs() <= 1_000.0, "{} vs {expect}", s.amount);
        assert_eq!(s.track, Some(Id(2)));
        assert_eq!(s.range, Some((pt(i1.x, -i1.y), pt(i2.x, -i2.y))));
    }

    #[test]
    fn suggestions_do_not_depend_on_pair_order_or_track_storage() {
        let (b, ..) = bend_board(Some(0.05));
        let base = suggest_intra(&b, NetId(0), NetId(1), &opts()).unwrap();
        assert!(!base.is_empty());
        assert_eq!(suggest_intra(&b, NetId(1), NetId(0), &opts()).unwrap(), base);
        let mut rev = b.clone();
        for it in rev.items.iter_mut() {
            if let Kind::Track { a, b, .. } = &mut it.kind {
                std::mem::swap(a, b);
            }
        }
        rev.items.reverse();
        rev.items.rotate_left(1);
        assert_eq!(suggest_intra(&rev, NetId(0), NetId(1), &opts()).unwrap(), base);
        assert_eq!(suggest_intra(&rev, NetId(1), NetId(0), &opts()).unwrap(), base);
    }

    #[test]
    fn close_opposite_bends_cancel_without_suggestions() {
        let mut b = board();
        b.rules.push(skew_rule(Some(0.01)));
        let w = mm(0.25) as f64;
        let gap = mm(0.2) as f64;
        let d = (w + gap) / 2.0 + 2.0;
        let dt = (d * (22.5_f64).to_radians().tan()).round() as Coord;
        let dr = d.round() as Coord;
        let left = [pt(0, dr), pt(mm(4.0) - dt, dr), pt(mm(6.0) - dt, mm(2.0) + dr), pt(mm(10.0), mm(2.0) + dr)];
        let right = [pt(0, -dr), pt(mm(4.0) + dt, -dr), pt(mm(6.0) + dt, mm(2.0) - dr), pt(mm(10.0), mm(2.0) - dr)];
        for (k, seg) in left.windows(2).enumerate() {
            add_track(&mut b, 1 + k as u64, 0, seg[0], seg[1]);
        }
        for (k, seg) in right.windows(2).enumerate() {
            add_track(&mut b, 11 + k as u64, 1, seg[0], seg[1]);
        }
        assert!(skew_sites(&b, NetId(0), NetId(1)).unwrap().is_empty());
        assert!(suggest_intra(&b, NetId(0), NetId(1), &opts()).unwrap().is_empty());
    }

    #[test]
    fn pairs_sharing_a_selector_build_one_index() {
        let (b, ..) = bend_board(Some(0.05));
        let limits = group_limits(&b);
        let selector = OnceCell::new();
        let built = crate::index::BUILT.get();
        let first = suggest_intra_for(&b, &limits.pairs[0], &selector, &opts()).unwrap();
        let second = suggest_intra_for(&b, &limits.pairs[0], &selector, &opts()).unwrap();
        assert!(!first.is_empty());
        assert_eq!(first, second);
        assert_eq!(crate::index::BUILT.get() - built, 1);
    }

    #[test]
    fn no_room_returns_a_reason_and_changes_nothing() {
        let (b, ..) = bend_board(Some(0.05));
        let before = b.clone();
        let tight = TuneOptions { amplitude: Some(mm(10.0)), spacing: Some(mm(2.0)), ..Default::default() };
        let out = suggest_intra(&b, NetId(0), NetId(1), &tight).unwrap();
        assert_eq!(b, before);
        assert_eq!(out.len(), 1, "{out:?}");
        let s = &out[0];
        assert_eq!(s.net, NetId(0));
        assert!(s.reason.as_deref().is_some_and(|r| r.contains("no room")), "{:?}", s.reason);
        assert_eq!(s.track, None);
        assert_eq!(s.range, None);
        assert_eq!(s.room, None);
        assert_eq!(s.distance, None);
    }

    #[test]
    fn within_limit_gives_nothing_and_unresolved_or_unknown_pairs_refuse() {
        let (loose, ..) = bend_board(Some(1.0));
        assert!(suggest_intra(&loose, NetId(0), NetId(1), &opts()).unwrap().is_empty());
        let (open, ..) = bend_board(None);
        let e = suggest_intra(&open, NetId(0), NetId(1), &opts()).unwrap_err();
        assert!(e.contains("Pair skew") && e.contains("TOLERANCE"), "{e}");
        let other = Board { nets: vec![Net { name: "A".into() }, Net { name: "B".into() }], ..Default::default() };
        let e = suggest_intra(&other, NetId(0), NetId(1), &opts()).unwrap_err();
        assert!(e.contains("not a differential pair"), "{e}");
    }

    #[test]
    fn residual_limit_caps_the_amount_and_suppresses_zero_additions() {
        let site = |amount: Coord| SkewSite { at: pt(0, 0), layer: Layer::Copper(0), shorter: NetId(0), amount, downstream: None };
        assert_eq!(site_amount(&site(mm(0.8)), mm(0.3)), Some(mm(0.3)));
        assert_eq!(site_amount(&site(0), mm(0.3)), None);
        assert_eq!(site_amount(&site(mm(0.8)), 0), None);
    }

    #[test]
    fn multi_site_cap_consumes_residual_only_on_successful_picks() {
        let net = NetId(0);
        let current = mm(10.0);
        let goal = current + mm(2.0);
        let site = |x: Coord, layer: Layer, shorter: NetId, amount: Coord| SkewSite { at: pt(x, 0), layer, shorter, amount, downstream: None };
        let sites = vec![
            site(mm(1.0), Layer::Copper(1), net, mm(1.2)),
            site(mm(2.0), Layer::Copper(0), net, mm(1.2)),
            site(mm(3.0), Layer::Copper(0), net, mm(1.2)),
            site(mm(4.0), Layer::Copper(0), net, mm(1.2)),
            site(mm(5.0), Layer::Copper(0), NetId(1), mm(1.2)),
        ];
        let pick = |_net: NetId, _at: Point, layer: Layer, _target: Coord, _direction: Option<RouteDirection>| {
            if layer == Layer::Copper(1) {
                Err("wrong layer".to_string())
            } else {
                Ok(Run { track: Id(7), layer, range: (Point::ZERO, Point::ZERO), room: 0, distance: 0, fallback_distance: None, no_room: vec![] })
            }
        };
        let out = place_sites(net, current, goal, sites, false, pick);
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[0].amount, mm(1.2));
        assert_eq!(out[0].track, None);
        assert_eq!(out[0].target, current + mm(1.2));
        assert_eq!(out[1].amount, mm(1.2));
        assert_eq!(out[1].track, Some(Id(7)));
        assert_eq!(out[1].target, current + mm(1.2));
        assert_eq!(out[2].amount, mm(0.8));
        assert_eq!(out[2].target, current + mm(0.8));
        assert_eq!(out.iter().filter(|s| s.track.is_some()).map(|s| s.amount).sum::<Coord>(), goal - current);

        let other_lane = vec![site(mm(6.0), Layer::Copper(0), NetId(1), mm(1.2))];
        assert!(place_sites(net, current, goal, other_lane.clone(), false, pick).is_empty());
        let longer = place_sites(net, current, current + mm(1.0), other_lane, true, pick);
        assert_eq!(longer.len(), 1, "{longer:?}");
        assert_eq!(longer[0].net, net);
        assert_eq!(longer[0].amount, mm(1.0));
    }

    #[test]
    fn own_target_uses_a_resolved_delay_target_even_for_the_longer_lane() {
        let board = board();
        let pair = PairLimits {
            pair: Pair { name: "D".into(), pos: NetId(0), neg: NetId(1) },
            pos_length: mm(20.0),
            neg_length: mm(18.0),
            intra: vec![LengthGroup {
                rule: "Delay".into(),
                pair: Some("D".into()),
                by_delay: true,
                nets: vec![GroupNet { net: NetId(0), length: mm(20.0), target: Ok(mm(22.0)), tolerance: Some(mm(0.1)) }],
            }],
            intra_net: Some(NetId(0)),
            over_own_limit: true,
            intra_unresolved: vec![],
            inter_target: None,
            max_uncoupled: None,
        };
        assert_eq!(own_target(&board, &pair, NetId(0)), Ok(mm(22.0)));
        let mut unresolved = pair.clone();
        unresolved.intra[0].nets[0].target = Err("no Dk on the stack".into());
        let error = own_target(&board, &unresolved, NetId(0)).unwrap_err();
        assert!(error.contains("Delay") && error.contains("no Dk"), "{error}");
        let mut missing = pair;
        missing.intra.clear();
        let error = own_target(&board, &missing, NetId(0)).unwrap_err();
        assert!(error.contains("gives no target"), "{error}");
    }
}
