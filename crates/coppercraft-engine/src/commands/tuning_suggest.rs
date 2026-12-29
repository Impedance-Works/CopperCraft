//! Read-only length tuning suggestions for MatchedLengths group targets: single nets and
//! inter-pair growth. Intra-pair (skew) suggestions are not part of this command. A pair member
//! whose partner is outside the rule's group is refused with a reason naming the pair: growing
//! one member alone can break the pair's skew and gap, and symmetric growth cannot be proved from
//! a one-member group target.

use super::nettools::{board_ref, layer_label};
use crate::{Command, Error, params};
use coppercraft_drc::GroupNet;
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_route::{InterBlock, PairLimits, Run, TuneOptions, group_limits, select_run_directed};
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

fn single_suggestion(b: &Board, board: usize, rule: &str, entry: &GroupNet, pair: Option<&PairLimits>) -> Option<Value> {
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
    let run = select_run_directed(b, net, None, None, target, &TuneOptions::default(), None);
    Some(with_run(out, b, run))
}

fn pair_suggestion(b: &Board, board: usize, rule: &str, pair: &PairLimits, pos_entry: &GroupNet, neg_entry: &GroupNet) -> Option<Value> {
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
    let run = select_run_directed(b, pos, Some(neg), None, target, &TuneOptions::default(), None);
    Some(with_run(out, b, run))
}

cmd!(PCB_TUNING_SUGGEST, "pcb.tuning.suggest", "Suggest Length Tuning", "Report where to add length to meet a MatchedLengths group target, without changing the board. `mode` is \"inter\" (the default; this first version reports inter-pair and single-net growth, not within-pair skew). Each suggestion gives its `rule`, `pair` name and `net`/`partner` names and ids, the `current` length, `target` and `amount` to add, then the `track` id, `layer`, `range` (two points), `room` and `distance` of the best legal straight run from pcb.tuning.suggest's run selector. A run with no room, a rule target that cannot be resolved, a pair over its own limit, or a single net whose pair partner is outside the rule's group comes back with `reason` instead (and `shorter_net`/`shorter_net_id` when an own limit blocks it). A one-member pair suggestion names the pair and adds no run, because growing one member alone could break the pair's skew and gap and symmetric growth cannot safely be proved from that group alone. Only nets and pairs in resolved MatchedLengths group rules are listed; give `group` or `rule` to report one group rule, and `board` to pick a board. Nothing is tuned: use pcb.route.tune_length or pcb.tuning.set with the suggested track and target.", edits: false, effect: Reads,
    example: json!({"board": 0, "mode": "inter"}),
    run: |s, v| {
        let a: Args = params("pcb.tuning.suggest", v)?;
        if let Some(mode) = &a.mode && !mode.trim().eq_ignore_ascii_case("inter") {
            return Err(Error::Refused(format!("mode \"{mode}\" is not available in pcb.tuning.suggest: give \"inter\" for pairs and single nets in MatchedLengths groups (intra-pair suggestions come later)")));
        }
        let filter = match (a.group.as_deref(), a.rule.as_deref()) {
            (Some(g), Some(r)) if g != r => return Err(Error::Refused(format!("give `group` or `rule`, not two different names (\"{g}\" and \"{r}\")"))),
            (Some(g), _) => Some(g),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };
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
                let has = if known.is_empty() { "no MatchedLengths group rule covers routed nets".into() } else { format!("the MatchedLengths group rules are {}", known.join(", ")) };
                return Err(Error::Refused(format!("no MatchedLengths group rule {want} on board {}: {has}", a.board)));
            }
        }
        let mut suggestions = vec![];
        for group in &limits.inter {
            if let Some(want) = filter && group.rule != want {
                continue;
            }
            let pairs_here: Vec<&PairLimits> = limits.pairs.iter().filter(|p| group.net(p.pair.pos).is_some() && group.net(p.pair.neg).is_some()).collect();
            for pair in &pairs_here {
                let (Some(pos_entry), Some(neg_entry)) = (group.net(pair.pair.pos), group.net(pair.pair.neg)) else { continue };
                if let Some(s) = pair_suggestion(b, a.board, &group.rule, pair, pos_entry, neg_entry) {
                    suggestions.push(s);
                }
            }
            for entry in &group.nets {
                if pairs_here.iter().any(|p| p.pair.pos == entry.net || p.pair.neg == entry.net) {
                    continue;
                }
                let pair = limits.pairs.iter().find(|p| p.pair.pos == entry.net || p.pair.neg == entry.net);
                if let Some(s) = single_suggestion(b, a.board, &group.rule, entry, pair) {
                    suggestions.push(s);
                }
            }
        }
        Ok(json!({"board": a.board, "mode": "inter", "suggestions": suggestions}))
    });
