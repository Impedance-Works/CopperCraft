//! Read-only length tuning suggestions: inter-pair and single-net MatchedLengths group growth, or
//! within-pair skew sites on authoritative pairs. A pair member whose partner is outside the
//! rule's group is refused with a reason naming the pair: growing one member alone can break the
//! pair's skew and gap, and symmetric growth cannot be proved from a one-member group target.

use super::nettools::{board_ref, layer_label};
use super::tuning::with_unchecked;
use crate::{Command, Error, params};
use coppercraft_drc::GroupNet;
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_model::progress;
use coppercraft_route::{InterBlock, IntraSuggestion, PairLimits, Run, RunSelector, TuneOptions, group_limits, suggest_intra_for};
use std::cell::OnceCell;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_TUNING_SUGGEST]
}

#[derive(Deserialize)]
struct Args {
    #[serde(default)]
    board: usize,
    mode: Option<String>,
    group: Option<String>,
    rule: Option<String>,
    pair: Option<String>,
}

fn name(b: &Board, net: NetId) -> String {
    b.net_name(net).unwrap_or("?").to_string()
}

fn with_run(mut out: Value, b: &Board, run: std::result::Result<Run, String>) -> Value {
    let o = out.as_object_mut().expect("suggestion object");
    match run {
        Ok(r) => {
            o.insert("track".into(), json!(r.track.0));
            o.insert("layer".into(), json!(layer_label(b, r.layer)));
            o.insert("range".into(), json!([[r.range.0.x, r.range.0.y], [r.range.1.x, r.range.1.y]]));
            o.insert("room".into(), json!(r.room));
            o.insert("distance".into(), json!(r.distance));
        }
        Err(reason) => {
            o.insert("reason".into(), json!(reason));
        }
    }
    out
}

fn pair_block(out: &mut Value, b: &Board, pair: &PairLimits) -> bool {
    let Some(block) = pair.inter_block() else { return false };
    match block {
        InterBlock::OwnLimit { net } => {
            out["reason"] = json!(format!("pair {} is over its own MatchedLengths limit: lengthen {} (net {}) first, then tune the pair to the inter-pair target", pair.pair.name, name(b, net), net.0));
            out["shorter_net"] = json!(name(b, net));
            out["shorter_net_id"] = json!(net.0);
        }
        InterBlock::Unresolved { reason } => {
            out["reason"] = json!(format!("pair {} cannot take inter-pair growth yet: {reason}", pair.pair.name));
        }
    }
    true
}

fn single_suggestion(b: &Board, selector: &RunSelector<'_>, board: usize, rule: &str, entry: &GroupNet, pair: Option<&PairLimits>) -> Option<Value> {
    let net = entry.net;
    let net_name = name(b, net);
    let current = entry.length;
    let mut out = json!({
        "board": board,
        "rule": rule,
        "kind": "net",
        "pair": null,
        "net": net_name,
        "net_id": net.0,
        "partner": null,
        "partner_id": null,
        "current": current,
        "target": null,
        "amount": null,
        "track": null,
        "layer": null,
        "range": null,
        "room": null,
        "distance": null,
        "reason": null,
    });
    let target = match &entry.target {
        Ok(t) => *t,
        Err(e) => {
            if let Some(p) = pair && pair_block(&mut out, b, p) {
                return Some(out);
            }
            out["reason"] = json!(format!("rule {rule} cannot resolve a target for {net_name} (net {}): {e}", net.0));
            return Some(out);
        }
    };
    let Some(tolerance) = entry.tolerance else {
        if let Some(p) = pair && pair_block(&mut out, b, p) {
            return Some(out);
        }
        return None;
    };
    let short = target - current;
    if short <= tolerance {
        return None;
    }
    out["target"] = json!(target);
    out["amount"] = json!(short);
    if let Some(p) = pair {
        if pair_block(&mut out, b, p) {
            return Some(out);
        }
        let other = if net == p.pair.pos { p.pair.neg } else { p.pair.pos };
        let other_name = name(b, other);
        out["reason"] = json!(format!(
            "pair {}: {net_name} (net {}) is in rule {rule} without its partner {other_name} (net {}), so symmetric growth cannot safely be proved: growing {net_name} alone could break the pair's skew and gap; put both pair nets in one MatchedLengths group or tune the pair together",
            p.pair.name,
            net.0,
            other.0
        ));
        return Some(out);
    }
    let run = selector.select(net, None, None, target, &TuneOptions::default());
    Some(with_run(out, b, run))
}

fn pair_suggestion(b: &Board, selector: &RunSelector<'_>, board: usize, rule: &str, pair: &PairLimits, pos_entry: &GroupNet, neg_entry: &GroupNet) -> Option<Value> {
    let (pos, neg) = (pair.pair.pos, pair.pair.neg);
    let (pos_len, neg_len) = (pair.pos_length, pair.neg_length);
    let current = pos_len.max(neg_len);
    let mut out = json!({
        "board": board,
        "rule": rule,
        "kind": "pair",
        "pair": pair.pair.name,
        "net": name(b, pos),
        "net_id": pos.0,
        "partner": name(b, neg),
        "partner_id": neg.0,
        "current": current,
        "target": null,
        "amount": null,
        "track": null,
        "layer": null,
        "range": null,
        "room": null,
        "distance": null,
        "reason": null,
    });
    let targets = match (&pos_entry.target, &neg_entry.target) {
        (Ok(p), Ok(n)) => Ok((*p, *n)),
        (Err(e), _) => Err(format!("{rule}: {}: {e}", name(b, pos))),
        (_, Err(e)) => Err(format!("{rule}: {}: {e}", name(b, neg))),
    };
    let (pos_target, neg_target) = match targets {
        Ok(t) => t,
        Err(e) => {
            if !pair_block(&mut out, b, pair) {
                out["reason"] = json!(format!("pair {} cannot take inter-pair growth yet: {e}", pair.pair.name));
            }
            return Some(out);
        }
    };
    let (Some(pos_tol), Some(neg_tol)) = (pos_entry.tolerance, neg_entry.tolerance) else {
        if pair_block(&mut out, b, pair) {
            return Some(out);
        }
        return None;
    };
    let pos_short = pos_target - pos_len;
    let neg_short = neg_target - neg_len;
    let pos_need = pos_short - pos_tol;
    let neg_need = neg_short - neg_tol;
    if pos_need <= 0 && neg_need <= 0 {
        return None;
    }
    let low = 0.max(pos_need).max(neg_need);
    let high = pos_short.min(neg_short);
    let delta = high.max(0);
    out["target"] = json!(current + delta);
    out["amount"] = json!(delta);
    if pair_block(&mut out, b, pair) {
        return Some(out);
    }
    if high < low {
        let pos_rem = (pos_target - pos_tol) - (pos_len + delta);
        let neg_rem = (neg_target - neg_tol) - (neg_len + delta);
        let (net, other, remaining) = if pos_rem >= neg_rem { (pos, neg, pos_rem) } else { (neg, pos, neg_rem) };
        let (net_name, other_name) = (name(b, net), name(b, other));
        let reason = if high <= 0 {
            format!(
                "pair {}: its longer member {other_name} is already at the target for rule {rule}, but {net_name} (net {}) is outside tolerance; equal growth cannot fix it and keeps the skew, so lengthen {net_name} alone (within-pair skew tuning) first",
                pair.pair.name,
                net.0
            )
        } else {
            format!(
                "pair {}: equal growth cannot fix {net_name} (net {}): after reaching the target for rule {rule} it would still be {} nm outside tolerance; lengthen {net_name} alone (within-pair skew tuning) first",
                pair.pair.name,
                net.0,
                remaining.max(0)
            )
        };
        out["reason"] = json!(reason);
        out["shorter_net"] = json!(net_name);
        out["shorter_net_id"] = json!(net.0);
        return Some(out);
    }
    let target = current + high;
    let run = selector.select(pos, Some(neg), None, target, &TuneOptions::default());
    Some(with_run(out, b, run))
}

fn intra_suggestion(b: &Board, board: usize, pair: &PairLimits, s: IntraSuggestion) -> Value {
    let partner = if s.net == pair.pair.pos { pair.pair.neg } else { pair.pair.pos };
    let current = if s.net == pair.pair.pos { pair.pos_length } else { pair.neg_length };
    json!({
        "board": board,
        "kind": "intra",
        "pair": pair.pair.name,
        "net": name(b, s.net),
        "net_id": s.net.0,
        "partner": name(b, partner),
        "partner_id": partner.0,
        "current": current,
        "position": [s.position.x, s.position.y],
        "layer": layer_label(b, s.layer),
        "target": s.target,
        "amount": s.amount,
        "track": s.track.map(|t| t.0),
        "range": s.range.map(|(a, c)| json!([[a.x, a.y], [c.x, c.y]])),
        "room": s.room,
        "distance": s.distance,
        "reason": s.reason,
    })
}

fn intra_pair_error(b: &Board, board: usize, pair: &PairLimits, reason: String) -> Value {
    let net = pair.intra_net.unwrap_or(pair.pair.pos);
    let partner = if net == pair.pair.pos { pair.pair.neg } else { pair.pair.pos };
    json!({
        "board": board,
        "kind": "intra",
        "pair": pair.pair.name,
        "net": name(b, net),
        "net_id": net.0,
        "partner": name(b, partner),
        "partner_id": partner.0,
        "current": null,
        "position": null,
        "layer": null,
        "target": null,
        "amount": null,
        "track": null,
        "range": null,
        "room": null,
        "distance": null,
        "reason": reason,
    })
}

cmd!(PCB_TUNING_SUGGEST, "pcb.tuning.suggest", "Suggest Tuning", "Report where to add length without changing the board. `mode` is \"inter\" (the default: inter-pair and single-net growth for resolved MatchedLengths group rules) or \"intra\" (within-pair skew on the board's authoritative differential pairs). In inter mode each suggestion gives its `rule`, `pair` and `net`/`partner` names and ids, the `current` length, `target` and `amount` to add, then the `track` id, `layer`, `range` (two points), `room` and `distance` of the best legal straight run from one read-only selector. A run with no room, a rule target that cannot be resolved, a pair over its own limit, or a single net whose pair partner is outside the rule's group comes back with `reason` instead (and `shorter_net`/`shorter_net_id` when an own limit blocks it). Give `group` or `rule` to report one group rule. In intra mode each suggestion for a pair over its own limit gives the lane's `net`/`net_id` and `partner`, the deterministic skew site `position`, its `layer`, the `track`, `range` (two points), `target`, `amount`, `room` and `distance` of the legal run after it, or `reason` when there is no room; give `pair` to report one authoritative pair, otherwise every pair is reported. A pair that cannot be resolved, or has no non-cancelling skew site, refuses with the fix. Only `board` picks the board; nothing is tuned: use pcb.route.tune_length or pcb.tuning.set with the suggested track and target. When a MatchedLengths rule could not be checked (its scope cannot be evaluated, or a delay rule lacks a Dk), `unchecked_lengths` names it with the reason and fix; asking for a rule by name that could not be checked refuses with the same words.", edits: false, effect: Reads,
    example: json!({"board": 0, "mode": "inter"}),
    run: |s, v| {
        let a: Args = params("pcb.tuning.suggest", v)?;
        let mode = match a.mode.as_deref().map(str::trim) {
            None => "inter",
            Some(m) if m.eq_ignore_ascii_case("inter") => "inter",
            Some(m) if m.eq_ignore_ascii_case("intra") => "intra",
            Some(m) => return Err(Error::Refused(format!("mode \"{m}\" is not available in pcb.tuning.suggest: give \"inter\" (the default: pairs and single nets in MatchedLengths groups) or \"intra\" (within-pair skew on a differential pair)"))),
        };
        if mode == "intra" {
            if a.group.is_some() || a.rule.is_some() {
                return Err(Error::Refused("`group` and `rule` select MatchedLengths group rules for mode \"inter\"; for mode \"intra\" give `pair` or leave it out for every differential pair".into()));
            }
            let b = board_ref(s, a.board)?;
            let limits = group_limits(b);
            let pairs: Vec<&PairLimits> = match a.pair.as_deref() {
                Some(want) => match limits.pairs.iter().find(|p| p.pair.name.eq_ignore_ascii_case(want)) {
                    Some(p) => vec![p],
                    None => {
                        let known: Vec<&str> = limits.pairs.iter().map(|p| p.pair.name.as_str()).collect();
                        let has = if known.is_empty() { "the board has no differential pairs (define one in the Differential Pairs Editor first)".into() } else { format!("the differential pairs are {} (define a pair in the Differential Pairs Editor first)", known.join(", ")) };
                        return Err(Error::Refused(format!("no pair {want} on board {}: {has}", a.board)));
                    }
                },
                None => limits.pairs.iter().collect(),
            };
            let mut suggestions = vec![];
            let nets: Vec<NetId> = pairs.iter().flat_map(|p| [p.pair.pos, p.pair.neg]).collect();
            let total = pairs.len();
            let selector = OnceCell::new();
            if total == 0 && !progress::report("Suggesting skew tuning (0 of 0 pairs done)", 0, 0) {
                return Err(Error::Refused("cancelled".into()));
            }
            for (i, pair) in pairs.into_iter().enumerate() {
                let step = format!("Suggesting skew tuning for pair {} ({} of {} pairs done)", pair.pair.name, i, total);
                if !progress::report(&step, i, total) {
                    return Err(Error::Refused("cancelled".into()));
                }
                match suggest_intra_for(b, pair, &selector, &TuneOptions::default()) {
                    Ok(list) => suggestions.extend(list.into_iter().map(|s| intra_suggestion(b, a.board, pair, s))),
                    Err(reason) if a.pair.is_some() => return Err(Error::Refused(reason)),
                    Err(reason) => suggestions.push(intra_pair_error(b, a.board, pair, reason)),
                }
            }
            return Ok(with_unchecked(json!({"board": a.board, "mode": "intra", "suggestions": suggestions}), b, &nets));
        }
        let filter = match (a.group.as_deref(), a.rule.as_deref()) {
            (Some(g), Some(r)) if g != r => return Err(Error::Refused(format!("give `group` or `rule`, not two different names (\"{g}\" and \"{r}\")"))),
            (Some(g), _) => Some(g),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };
        if let Some(pair) = a.pair.as_deref() {
            return Err(Error::Refused(format!("`pair` ({pair}) selects a differential pair for mode \"intra\"; for mode \"inter\" give `group` or `rule`")));
        }
        let b = board_ref(s, a.board)?;
        let limits = group_limits(b);
        if let Some(want) = filter {
            let mut known: Vec<&str> = vec![];
            for g in &limits.inter {
                if !known.contains(&g.rule.as_str()) {
                    known.push(&g.rule);
                }
            }
            if !known.contains(&want) {
                if let Some(u) = coppercraft_drc::unchecked_lengths(b).into_iter().find(|u| u.rule == want) {
                    return Err(Error::Refused(format!("{} (nothing can be suggested for it until it is checked)", u.not_checked())));
                }
                let has = if known.is_empty() { "no MatchedLengths group rule covers routed nets".into() } else { format!("the MatchedLengths group rules are {}", known.join(", ")) };
                return Err(Error::Refused(format!("no MatchedLengths group rule {want} on board {}: {has}", a.board)));
            }
        }
        let selector = RunSelector::new(b);
        let mut suggestions = vec![];
        let total: usize = limits
            .inter
            .iter()
            .filter(|group| filter.is_none_or(|want| group.rule == want))
            .map(|group| {
                let pairs_here = limits.pairs.iter().filter(|p| group.net(p.pair.pos).is_some() && group.net(p.pair.neg).is_some()).count();
                group.nets.len().saturating_sub(pairs_here)
            })
            .sum();
        if total == 0 && !progress::report("Suggesting length tuning (0 of 0 nets done)", 0, 0) {
            return Err(Error::Refused("cancelled".into()));
        }
        let mut done = 0usize;
        let mut nets = vec![];
        for group in &limits.inter {
            if let Some(want) = filter && group.rule != want {
                continue;
            }
            nets.extend(group.nets.iter().map(|n| n.net));
            let pairs_here: Vec<&PairLimits> = limits.pairs.iter().filter(|p| group.net(p.pair.pos).is_some() && group.net(p.pair.neg).is_some()).collect();
            for pair in &pairs_here {
                let step = format!("Suggesting length tuning for pair {} ({} of {} nets done)", pair.pair.name, done, total);
                if !progress::report(&step, done, total) {
                    return Err(Error::Refused("cancelled".into()));
                }
                done += 1;
                let (Some(pos_entry), Some(neg_entry)) = (group.net(pair.pair.pos), group.net(pair.pair.neg)) else { continue };
                if let Some(s) = pair_suggestion(b, &selector, a.board, &group.rule, pair, pos_entry, neg_entry) {
                    suggestions.push(s);
                }
            }
            for entry in &group.nets {
                if pairs_here.iter().any(|p| p.pair.pos == entry.net || p.pair.neg == entry.net) {
                    continue;
                }
                let step = format!("Suggesting length tuning for {} ({} of {} nets done)", name(b, entry.net), done, total);
                if !progress::report(&step, done, total) {
                    return Err(Error::Refused("cancelled".into()));
                }
                done += 1;
                let pair = limits.pairs.iter().find(|p| p.pair.pos == entry.net || p.pair.neg == entry.net);
                if let Some(s) = single_suggestion(b, &selector, a.board, &group.rule, entry, pair) {
                    suggestions.push(s);
                }
            }
        }
        Ok(with_unchecked(json!({"board": a.board, "mode": "inter", "suggestions": suggestions}), b, &nets))
    });
