//! Read-only length tuning suggestions for MatchedLengths group targets: single nets and
//! inter-pair growth. Intra-pair (skew) suggestions are not part of this command.

use super::nettools::{board_ref, layer_label};
use crate::{Command, Error, Result, Session, params};
use coppercraft_drc::{GroupNet, LengthGroup};
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_route::pattern::NEAR;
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

/// The inter group that gives `pair` its target, or the first rule that leaves it unresolved.
fn pair_group(inter: &[LengthGroup], pair: &PairLimits) -> Option<usize> {
    let nets = [pair.pair.pos, pair.pair.neg];
    let covers = |g: &LengthGroup| nets.iter().any(|&n| g.net(n).is_some());
    let first = inter.iter().position(covers)?;
    match &pair.inter_target {
        Some(Ok(target)) => Some(inter.iter().position(|g| nets.iter().any(|&n| g.net(n).is_some_and(|e| e.target.as_ref().is_ok_and(|t| t == target)))).unwrap_or(first)),
        Some(Err(_)) => Some(inter.iter().position(|g| nets.iter().any(|&n| g.net(n).is_some_and(|e| e.target.is_err()))).unwrap_or(first)),
        None => None,
    }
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

fn single_suggestion(b: &Board, board: usize, rule: &str, entry: &GroupNet) -> Option<Value> {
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
            out["reason"] = json!(format!("rule {rule} cannot resolve a target for {net_name} (net {}): {e}", net.0));
            return Some(out);
        }
    };
    if target <= current || target - current <= NEAR {
        return None;
    }
    out["target"] = json!(target);
    out["amount"] = json!(target - current);
    let run = select_run_directed(b, net, None, None, target, &TuneOptions::default(), None);
    Some(with_run(out, b, run))
}

fn pair_suggestion(b: &Board, board: usize, rule: &str, pair: &PairLimits) -> Option<Value> {
    let (pos, neg) = (pair.pair.pos, pair.pair.neg);
    let current = pair.pos_length.max(pair.neg_length);
    let target = match &pair.inter_target {
        Some(Ok(t)) => Some(*t),
        Some(Err(_)) => None,
        None => return None,
    };
    if let Some(t) = target && (t <= current || t - current <= NEAR) {
        return None;
    }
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
        "target": target,
        "amount": target.map(|t| t - current),
        "track": null,
        "layer": null,
        "range": null,
        "room": null,
        "distance": null,
        "reason": null,
    });
    if let Some(block) = pair.inter_block() {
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
        return Some(out);
    }
    let Some(target) = target else { return Some(out) };
    let run = select_run_directed(b, pos, Some(neg), None, target, &TuneOptions::default(), None);
    Some(with_run(out, b, run))
}

cmd!(PCB_TUNING_SUGGEST, "pcb.tuning.suggest", "Suggest Length Tuning", "Report where to add length to meet a MatchedLengths group target, without changing the board. `mode` is \"inter\" (the default; this first version reports inter-pair and single-net growth, not within-pair skew). Each suggestion gives its `rule`, `pair` name and `net`/`partner` names and ids, the `current` length, `target` and `amount` to add, then the `track` id, `layer`, `range` (two points), `room` and `distance` of the best legal straight run from pcb.tuning.suggest's run selector. A run with no room, a rule target that cannot be resolved, or a pair over its own limit comes back with `reason` instead (and `shorter_net`/`shorter_net_id` when an own limit blocks it). Only nets and pairs in resolved MatchedLengths group rules are listed; give `group` or `rule` to report one group rule, and `board` to pick a board. Nothing is tuned: use pcb.route.tune_length or pcb.tuning.set with the suggested track and target.", edits: false, effect: Reads,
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
        let pair_groups: Vec<Option<usize>> = limits.pairs.iter().map(|p| pair_group(&limits.inter, p)).collect();
        let mut suggestions = vec![];
        for (gi, group) in limits.inter.iter().enumerate() {
            if let Some(want) = filter && group.rule != want {
                continue;
            }
            for (pi, pair) in limits.pairs.iter().enumerate() {
                if pair_groups[pi] == Some(gi) && let Some(s) = pair_suggestion(b, a.board, &group.rule, pair) {
                    suggestions.push(s);
                }
            }
            for entry in &group.nets {
                if limits.pairs.iter().any(|p| p.pair.pos == entry.net || p.pair.neg == entry.net) {
                    continue;
                }
                if let Some(s) = single_suggestion(b, a.board, &group.rule, entry) {
                    suggestions.push(s);
                }
            }
        }
        Ok(json!({"board": a.board, "mode": "inter", "suggestions": suggestions}))
    });
