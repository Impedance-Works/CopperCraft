//! Apply an intra-pair length tuning suggestion, or every suggestion for the pair (Fix All), as
//! normal editable length tuning patterns in one undo step. Inter-pair and single-net suggestions
//! and their MatchedLengths group Fix All reuse the same command and rollback.
//!
//! Suggestions come from `coppercraft_route::suggest_intra` on the board as it is now. An exact
//! identity (net, track, range, amount and position) is checked against those fresh suggestions,
//! so a stale track or a board changed since the suggestion was made is refused rather than
//! applied to the wrong copper. Each edit goes through `pcb.route.tune_length` on the exact track,
//! from/to range, net and target, and is kept only when it adds length, reaches the target
//! without overshooting its tolerance and introduces no new DRC error.

use super::nettools::board_ref;
use super::tuning_drc::{faults, kind_name, new_faults};
use super::tuning::with_unchecked;
use super::tuning_inter_apply;
use super::Len;
use crate::{Command, Error, Result, Session, params};
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, NetId};
use coppercraft_model::progress;
use coppercraft_model::Id;
use coppercraft_route::{IntraSuggestion, Pair, TuneOptions, group_limits, pattern::NEAR, suggest_intra};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn all() -> Vec<&'static Command> {
    vec![&PCB_TUNING_APPLY]
}

pub(super) const MAX_FIX_ALL_STEPS: usize = 64;

/// A point from a suggestion identity: `[x, y]` or `{"x": ..., "y": ...}`.
#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum PtArg {
    List([Len; 2]),
    At { x: Len, y: Len },
}

impl PtArg {
    fn pt(self) -> Point {
        match self {
            PtArg::List([x, y]) | PtArg::At { x, y } => pt(x.0, y.0),
        }
    }
}

#[derive(Deserialize, Clone)]
struct IdentityInput {
    #[serde(default)]
    net_id: Option<u32>,
    #[serde(default)]
    track: Option<u64>,
    #[serde(default)]
    range: Option<[PtArg; 2]>,
    #[serde(default)]
    amount: Option<Len>,
    #[serde(default)]
    position: Option<PtArg>,
    #[serde(default, rename = "board")]
    _board: Option<Value>,
    #[serde(default, rename = "kind")]
    _kind: Option<Value>,
    #[serde(default, rename = "pair")]
    _pair: Option<Value>,
    #[serde(default, rename = "net")]
    _net: Option<Value>,
    #[serde(default, rename = "partner")]
    _partner: Option<Value>,
    #[serde(default, rename = "partner_id")]
    _partner_id: Option<Value>,
    #[serde(default, rename = "current")]
    _current: Option<Value>,
    #[serde(default, rename = "layer")]
    _layer: Option<Value>,
    #[serde(default, rename = "target")]
    _target: Option<Value>,
    #[serde(default, rename = "room")]
    _room: Option<Value>,
    #[serde(default, rename = "distance")]
    _distance: Option<Value>,
    #[serde(default, rename = "reason")]
    _reason: Option<Value>,
}

impl IdentityInput {
    fn resolve(&self, where_: &str) -> Result<Identity> {
        let missing: Vec<&str> = [
            ("net_id", self.net_id.is_none()),
            ("track", self.track.is_none()),
            ("range", self.range.is_none()),
            ("amount", self.amount.is_none()),
            ("position", self.position.is_none()),
        ]
        .into_iter()
        .filter_map(|(name, absent)| absent.then_some(name))
        .collect();
        let (Some(net_id), Some(track), Some(range), Some(amount), Some(position)) = (self.net_id, self.track, self.range, self.amount, self.position) else {
            return Err(Error::Refused(format!(
                "the suggestion identity in {where_} needs all of `net_id`, `track`, `range`, `amount` and `position` (missing {})",
                missing.join(", ")
            )));
        };
        Ok(Identity { net_id, track, range, amount, position })
    }
}

struct Identity {
    net_id: u32,
    track: u64,
    range: [PtArg; 2],
    amount: Len,
    position: PtArg,
}

#[derive(Deserialize)]
struct Args {
    #[serde(default)]
    board: usize,
    mode: Option<String>,
    pair: Option<String>,
    #[serde(default)]
    all: bool,
    net_id: Option<u32>,
    track: Option<u64>,
    range: Option<[PtArg; 2]>,
    amount: Option<Len>,
    position: Option<PtArg>,
    suggestion: Option<Value>,
    rule: Option<Value>,
    group: Option<Value>,
    kind: Option<Value>,
    net: Option<Value>,
    partner: Option<Value>,
    partner_id: Option<Value>,
    current: Option<Value>,
    layer: Option<Value>,
    target: Option<Value>,
    room: Option<Value>,
    distance: Option<Value>,
    reason: Option<Value>,
    shorter_net: Option<Value>,
    shorter_net_id: Option<Value>,
}

impl Args {
    fn identity(&self) -> Result<Option<Identity>> {
        let flat = self.net_id.is_some() || self.track.is_some() || self.range.is_some() || self.amount.is_some() || self.position.is_some();
        if let Some(s) = &self.suggestion {
            if flat {
                return Err(Error::Refused("give the suggestion identity once: either `suggestion` or `net_id`, `track`, `range`, `amount` and `position`, not both".into()));
            }
            let parsed: IdentityInput = serde_json::from_value(s.clone()).map_err(|e| Error::Refused(format!("the `suggestion` is not an intra suggestion object: {e}")))?;
            return parsed.resolve("`suggestion`").map(Some);
        }
        if !flat {
            return Ok(None);
        }
        let flat = IdentityInput {
            net_id: self.net_id,
            track: self.track,
            range: self.range,
            amount: self.amount,
            position: self.position,
            _board: None,
            _kind: None,
            _pair: None,
            _net: None,
            _partner: None,
            _partner_id: None,
            _current: None,
            _layer: None,
            _target: None,
            _room: None,
            _distance: None,
            _reason: None,
        };
        flat.resolve("the flat suggestion fields").map(Some)
    }

    fn inter_suggestion(&self) -> Value {
        if let Some(s) = &self.suggestion {
            return s.clone();
        }
        let mut m = serde_json::Map::new();
        let put = |m: &mut serde_json::Map<String, Value>, key: &str, value: Option<&Value>| {
            if let Some(v) = value {
                m.insert(key.to_string(), v.clone());
            }
        };
        put(&mut m, "rule", self.rule.as_ref());
        put(&mut m, "group", self.group.as_ref());
        put(&mut m, "kind", self.kind.as_ref());
        if let Some(pair) = &self.pair {
            m.insert("pair".into(), json!(pair));
        }
        put(&mut m, "net", self.net.as_ref());
        if let Some(v) = self.net_id {
            m.insert("net_id".into(), json!(v));
        }
        put(&mut m, "partner", self.partner.as_ref());
        put(&mut m, "partner_id", self.partner_id.as_ref());
        put(&mut m, "current", self.current.as_ref());
        if let Some(v) = self.track {
            m.insert("track".into(), json!(v));
        }
        put(&mut m, "layer", self.layer.as_ref());
        put(&mut m, "target", self.target.as_ref());
        if let Some(v) = self.amount {
            m.insert("amount".into(), json!(v.0));
        }
        if let Some(r) = self.range {
            let (a, b) = (r[0].pt(), r[1].pt());
            m.insert("range".into(), json!([[a.x, a.y], [b.x, b.y]]));
        }
        put(&mut m, "room", self.room.as_ref());
        put(&mut m, "distance", self.distance.as_ref());
        put(&mut m, "reason", self.reason.as_ref());
        put(&mut m, "shorter_net", self.shorter_net.as_ref());
        put(&mut m, "shorter_net_id", self.shorter_net_id.as_ref());
        Value::Object(m)
    }

    fn inter_group(&self) -> Result<String> {
        let mut names: Vec<(&str, String)> = vec![];
        for (field, value) in [("group", self.group.as_ref()), ("rule", self.rule.as_ref())] {
            if let Some(v) = value.filter(|v| !v.is_null()) {
                names.push((field, group_text(v, field)?));
            }
        }
        if let Some(s) = &self.suggestion {
            for field in ["group", "rule"] {
                if let Some(v) = s.get(field).filter(|v| !v.is_null()) {
                    names.push((field, group_text(v, field)?));
                }
            }
        }
        let mut first: Option<String> = None;
        for (field, name) in names {
            match &first {
                None => first = Some(name),
                Some(prev) if *prev != name => {
                    return Err(Error::Refused(format!("give `group` or `rule`, not two different group names (\"{prev}\" and \"{name}\" in `{field}`) (nothing was changed)")));
                }
                _ => {}
            }
        }
        first.ok_or_else(|| {
            Error::Refused(
                "`all: true` in mode \"inter\" fixes one MatchedLengths group rule: give `group` or `rule` (nothing was changed; ask for pcb.tuning.suggest to see the rules)".into(),
            )
        })
    }
}

fn mm(v: Coord) -> String {
    format!("{:.3}mm", v as f64 / 1e6)
}

fn group_text(v: &Value, field: &str) -> Result<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| Error::Refused(format!("`{field}` must be a non-empty MatchedLengths group rule name (nothing was changed)")))
}

fn pair_of(b: &Board, want: &str) -> Result<Pair> {
    let want = want.trim();
    if want.is_empty() {
        return Err(Error::Refused("give the `pair` name (or one of its nets) to apply intra-pair suggestions".into()));
    }
    let limits = group_limits(b);
    let found = limits.pairs.iter().find(|p| p.pair.name.as_str() == want || b.net_name(p.pair.pos) == Some(want) || b.net_name(p.pair.neg) == Some(want)).map(|p| p.pair.clone());
    found.ok_or_else(|| {
        let have: Vec<String> = limits
            .pairs
            .iter()
            .map(|p| format!("{} ({}/{})", p.pair.name, b.net_name(p.pair.pos).unwrap_or("?"), b.net_name(p.pair.neg).unwrap_or("?")))
            .collect();
        let list = if have.is_empty() { "has no differential pairs".to_string() } else { format!("has {}", have.join(", ")) };
        Error::Refused(format!("no differential pair {want} on the board: it {list} (define the pair with pcb.diff_pair.set, or name one of its nets)"))
    })
}

fn actionable(s: &IntraSuggestion) -> bool {
    s.track.is_some() && s.range.is_some() && s.reason.is_none()
}

fn suggestions(s: &Session, board: usize, pair: &Pair) -> Result<Vec<IntraSuggestion>> {
    let b = board_ref(s, board)?;
    suggest_intra(b, pair.pos, pair.neg, &TuneOptions::default()).map_err(Error::Refused)
}

fn matches_identity(s: &IntraSuggestion, want: &Identity) -> bool {
    let (Some(track), Some((a, b))) = (s.track, s.range) else { return false };
    s.net.0 == want.net_id
        && track.0 == want.track
        && s.amount == want.amount.0
        && s.position == want.position.pt()
        && a == want.range[0].pt()
        && b == want.range[1].pt()
}

fn stale(pair: &Pair, want: &Identity, fresh: &[IntraSuggestion]) -> Error {
    let count = fresh.iter().filter(|s| actionable(s)).count();
    let have = if count == 0 { "there are no fresh actionable suggestions (the pair may now be within its limit or have no room)".to_string() } else { format!("the {count} fresh suggestion(s) do not have that net, track, range, amount and position") };
    let (a, b) = (want.range[0].pt(), want.range[1].pt());
    let p = want.position.pt();
    Error::Refused(format!(
        "the suggestion for pair {} is stale: {have} (asked for net_id {} on track {}, range [{}, {}] to [{}, {}], amount {} nm at [{}, {}]). The board or pair changed since it was made; ask for suggestions again, or use all: true to fix the pair now (nothing was changed)",
        pair.name, want.net_id, want.track, a.x, a.y, b.x, b.y, want.amount.0, p.x, p.y
    ))
}

fn no_room(pair: &Pair, fresh: &[IntraSuggestion]) -> Error {
    let reasons: Vec<String> = fresh.iter().filter_map(|s| s.reason.clone()).collect();
    let why = if reasons.is_empty() { "no straight track run has room for the suggested bumps".to_string() } else { reasons.join("; ") };
    Error::Refused(format!("no room to apply an intra-pair suggestion for pair {}: {why}. Nothing was changed; route more straight track or clear space for bumps, then ask for suggestions again", pair.name))
}

fn own_tolerance(b: &Board, net: NetId) -> Coord {
    group_limits(b)
        .pairs
        .into_iter()
        .flat_map(|p| p.intra)
        .filter_map(|g| g.net(net).and_then(|n| n.tolerance))
        .min()
        .unwrap_or(0)
}

fn overshoots_target(after: Coord, target: Coord, tolerance: Coord) -> bool {
    after > target.saturating_add(tolerance)
}

/// Where Fix All has come to: the words for this round, rounds done and the most there can be.
pub(super) type At<'a> = (&'a str, usize, usize);

/// [`progress::go_on`], as this command's refusal.
pub(super) fn go_on((step, done, total): At) -> Result<()> {
    progress::go_on(step, done, total).map_err(Error::Refused)
}

/// Whether `e` is the refusal of a cancelled command.
pub(super) fn cancelled(e: &Error) -> bool {
    matches!(e, Error::Refused(msg) if msg == "cancelled")
}

/// `check`, a rule check of `net`, said before and after it: a check takes long and cannot stop
/// half way, so a Cancel pressed during it is heeded as soon as it ends.
pub(super) fn checked<T>((step, done, total): At, when: &str, net: &str, check: impl FnOnce() -> T) -> Result<T> {
    go_on((&format!("{step}: checking design rules {when} tuning {net}"), done, total))?;
    let out = check();
    go_on((&format!("{step}: checked design rules {when} tuning {net}"), done, total))?;
    Ok(out)
}

fn apply_one(s: &mut Session, board: usize, fresh: &IntraSuggestion, at: At) -> Result<Value> {
    let track = fresh.track.ok_or_else(|| Error::Refused(format!("no track to lengthen for the suggestion on net {}: {}", fresh.net.0, fresh.reason.clone().unwrap_or_default())))?;
    let range = fresh.range.ok_or_else(|| Error::Refused(format!("the suggestion on track {} has no run range to tune", track.0)))?;
    let b = board_ref(s, board)?;
    let net_name = b.net_name(fresh.net).ok_or_else(|| Error::Refused(format!("no net {} on board {board}", fresh.net.0)))?.to_string();
    let before_len = coppercraft_drc::net_length(b, fresh.net);
    let before_faults = checked(at, "before", &net_name, || faults(b))?;
    let target = fresh.target;
    let tolerance = own_tolerance(b, fresh.net);
    let params = json!({
        "board": board,
        "net": net_name.as_str(),
        "item": track.0,
        "from": [range.0.x, range.0.y],
        "to": [range.1.x, range.1.y],
        "target": target,
    });
    let r = s.run_within("pcb.route.tune_length", params).map_err(|e| Error::Refused(format!("could not apply the suggestion on track {} for {net_name}: {e} (nothing was changed)", track.0)))?;
    let b = board_ref(s, board)?;
    let after_len = coppercraft_drc::net_length(b, fresh.net);
    if after_len <= before_len {
        return Err(Error::Refused(format!("applying the suggestion on track {} added no length to {net_name} ({} to {}); nothing was changed", track.0, mm(before_len), mm(after_len))));
    }
    if after_len + NEAR < target {
        return Err(Error::Refused(format!(
            "the bumps on track {} leave {net_name} at {}, {} short of the suggested {} target; nothing was changed",
            track.0,
            mm(after_len),
            mm(target - after_len),
            mm(target)
        )));
    }
    if overshoots_target(after_len, target, tolerance) {
        return Err(Error::Refused(format!(
            "applying the suggestion on track {} would overshoot the suggested {} target for {net_name}: it reaches {}, {} past the target (tolerance {}); nothing was changed",
            track.0,
            mm(target),
            mm(after_len),
            mm(after_len - target),
            mm(tolerance)
        )));
    }
    let tuned = r.get("tuned").and_then(Value::as_array).and_then(|a| a.first()).ok_or_else(|| Error::Refused(format!("pcb.route.tune_length reported no tuned net for {net_name}; nothing was changed")))?;
    let patterns: Vec<u64> = tuned.get("patterns").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    if patterns.is_empty() {
        return Err(Error::Refused(format!("the bumps on track {} did not make an editable tuning pattern; nothing was changed", track.0)));
    }
    let changed: Vec<u64> = tuned.get("changed").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    if !changed.contains(&track.0) {
        return Err(Error::Refused(format!("the tuning pattern was not put on track {}; nothing was changed", track.0)));
    }
    for &pid in &patterns {
        let Some(t) = b.tuning(Id(pid)) else {
            return Err(Error::Refused(format!("tuning pattern {pid} is missing after applying the suggestion; nothing was changed")));
        };
        if t.settings.target != Some(target) {
            return Err(Error::Refused(format!("tuning pattern {pid} has target {:?}, not the suggested {} for {net_name}; nothing was changed", t.settings.target, mm(target))));
        }
        if !t.lanes.iter().any(|l| b.lane_on(l).and_then(|x| x.0) == Some(fresh.net)) {
            return Err(Error::Refused(format!("tuning pattern {pid} is not on {net_name}; nothing was changed")));
        }
    }
    let after_faults = checked(at, "after", &net_name, || faults(b))?;
    let added = new_faults(&before_faults, &after_faults);
    if !added.is_empty() {
        let why: Vec<String> = added.iter().take(3).map(|v| format!("{}: {}", kind_name(v.kind), v.message)).collect();
        return Err(Error::Refused(format!(
            "applying the suggestion on track {} for {net_name} would add a DRC fault: {} (nothing was changed; move the nearby copper or choose another suggestion)",
            track.0,
            why.join("; ")
        )));
    }
    let (a, bpt) = range;
    let position = fresh.position;
    Ok(json!({
        "net": net_name,
        "net_id": fresh.net.0,
        "position": [position.x, position.y],
        "track": track.0,
        "range": [[a.x, a.y], [bpt.x, bpt.y]],
        "amount": fresh.amount,
        "target": target,
        "before": before_len,
        "after": after_len,
        "patterns": patterns,
        "bumps": tuned.get("bumps").cloned().unwrap_or(json!(0)),
        "ids": tuned.get("ids").cloned().unwrap_or(json!([])),
        "changed": changed,
        "repoured": tuned.get("repoured").cloned().unwrap_or(json!(0)),
        "stale_pours": tuned.get("stale_pours").cloned().unwrap_or(json!([])),
    }))
}

fn fix_all(s: &mut Session, board: usize, pair: &Pair) -> Result<Vec<Value>> {
    let mut out = vec![];
    loop {
        let fresh = suggestions(s, board, pair)?;
        if fresh.is_empty() {
            break;
        }
        if out.len() >= MAX_FIX_ALL_STEPS {
            return Err(Error::Refused(format!(
                "fixing pair {} took more than {MAX_FIX_ALL_STEPS} edits without reaching its own MatchedLengths limit: nothing was changed; tune it in smaller steps with pcb.route.tune_length or raise the limit",
                pair.name
            )));
        }
        let step = format!("Fixing pair {} (round {} of {MAX_FIX_ALL_STEPS})", pair.name, out.len() + 1);
        go_on((&step, out.len(), MAX_FIX_ALL_STEPS))?;
        let pick = fresh.iter().find(|s| actionable(s)).cloned().ok_or_else(|| no_room(pair, &fresh))?;
        out.push(apply_one(s, board, &pick, (&step, out.len(), MAX_FIX_ALL_STEPS))?);
    }
    let b = board_ref(s, board)?;
    let limits = group_limits(b);
    let now = limits.pairs.iter().find(|p| p.pair.pos == pair.pos && p.pair.neg == pair.neg).ok_or_else(|| Error::Refused(format!("pair {} is no longer on the board; nothing was changed", pair.name)))?;
    if !now.intra_unresolved.is_empty() {
        return Err(Error::Refused(format!("pair {} still has an unresolved own MatchedLengths rule: {}; nothing was changed", pair.name, now.intra_unresolved.join("; "))));
    }
    if now.over_own_limit {
        return Err(Error::Refused(format!("pair {} is still over its own MatchedLengths limit after fixing; nothing was changed (route more straight track or tune the net with pcb.route.tune_length)", pair.name)));
    }
    Ok(out)
}

cmd!(PCB_TUNING_APPLY, "pcb.tuning.apply", "Apply Tuning Suggestion", "Apply a length tuning suggestion as an editable length tuning pattern, in one undo step. `mode` is \"intra\" (the default: within-pair skew) or \"inter\" (inter-pair and single-net growth for a MatchedLengths group rule). In intra mode `pair` is the differential pair (or one of its nets); give the suggestion's exact identity with `net_id`, `track`, `range`, `amount` and `position` (or all five in a `suggestion` object, or the suggestion from pcb.tuning.suggest in intra mode as it came; a partial identity is refused): it is checked against fresh suggestions from the board as it is now, so a stale track or a changed board is refused instead of tuning the wrong copper. Without an identity the first suggestion for the pair is applied. With `all: true` (Fix All) in intra mode suggestions are applied one by one, recomputing each site and target after every edit, until the pair meets its own MatchedLengths limit; each edit must add length and reach its target without overshooting its tolerance, and unresolved rules or no room are refused. In inter mode give the full pair or single-net suggestion from pcb.tuning.suggest (as it came, or in `suggestion`); it is revalidated against fresh inter suggestions for its rule (kind, pair, nets, track, target, range and amount must still match) and refused as stale with no change when the board or rules changed, or refused with no room, a split pair or a pair over its own limit. With `all: true` in inter mode give the MatchedLengths group with `group` or `rule` instead of a suggestion: fresh viable suggestions for that group are applied one by one, recomputing the report after every edit, and the whole Fix All is refused with nothing changed if the suggestion report is malformed, any suggestion has a blocking reason, a step fails, or more than 64 edits are needed (exactly 64 is allowed when the group then matches); the result has `all: true`, `rule`/`group`, `applied` and `patterns`. Each edit reuses pcb.route.tune_length on the exact track, from/to range, net or pair and target, keeping the bumps clear of other copper and refusing any edit that would add a new DRC error; inter pair tuning must grow both lanes equally and keep skew and gap. Nothing is changed when a step is refused, each single apply is one undo step, and Fix All is one undo step. A MatchedLengths rule that could not be checked is named in `unchecked_lengths` with its reason and fix. In intra mode `applied` lists each pattern, net, length and target; with `all: true` in either mode `applied` lists every suggestion's result and `patterns` holds all the new ids; a single inter apply returns the suggestion's `rule`/`group`, `kind`, `pair`, `net`, `before`, `after`, `target` and `tuned`.", edits: true,
    example: json!({"board": 0, "mode": "intra", "pair": "D", "all": true}),
    run: |s, v| {
        let a: Args = params("pcb.tuning.apply", v)?;
        let mode = match a.mode.as_deref().map(str::trim) {
            None => "intra",
            Some(m) if m.eq_ignore_ascii_case("intra") => "intra",
            Some(m) if m.eq_ignore_ascii_case("inter") => "inter",
            Some(m) => {
                return Err(Error::Refused(format!(
                    "mode \"{m}\" is not available in pcb.tuning.apply: give \"intra\" (within-pair skew suggestions) or \"inter\" (inter-pair and single-net MatchedLengths suggestions)"
                )));
            }
        };
        if mode == "inter" {
            if a.all {
                let group = a.inter_group()?;
                return tuning_inter_apply::fix_all(s, a.board, &group);
            }
            let suggestion = a.inter_suggestion();
            let at = ("Applying the inter-pair tuning suggestion (round 1 of 1)", 0, 1);
            go_on(at)?;
            return tuning_inter_apply::apply(s, a.board, &suggestion, at);
        }
        let id = a.identity()?;
        if id.is_some() && a.all {
            return Err(Error::Refused("give either one suggestion's identity or `all: true` to fix the whole pair, not both".into()));
        }
        let b = board_ref(s, a.board)?;
        let pair = pair_of(b, a.pair.as_deref().unwrap_or(""))?;
        let (board, name) = (a.board, pair.name.clone());
        if a.all {
            let applied = fix_all(s, board, &pair)?;
            let patterns: Vec<u64> = applied.iter().flat_map(|x| x["patterns"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()).unwrap_or_default()).collect();
            let b = board_ref(s, board)?;
            return Ok(with_unchecked(json!({"board": board, "mode": "intra", "pair": name, "all": true, "applied": applied, "patterns": patterns}), b, &[pair.pos, pair.neg]));
        }
        let step = format!("Applying the suggestion for pair {} (round 1 of 1)", pair.name);
        go_on((&step, 0, 1))?;
        let fresh = suggestions(s, board, &pair)?;
        let pick = match id {
            Some(want) => fresh.iter().find(|s| matches_identity(s, &want)).cloned().ok_or_else(|| stale(&pair, &want, &fresh))?,
            None => {
                if fresh.is_empty() {
                    return Err(Error::Refused(format!("pair {} is within its own MatchedLengths limit: there is no intra-pair suggestion to apply", pair.name)));
                }
                fresh.iter().find(|s| actionable(s)).cloned().ok_or_else(|| no_room(&pair, &fresh))?
            }
        };
        let done = apply_one(s, board, &pick, (&step, 0, 1))?;
        let patterns: Vec<u64> = done["patterns"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        let b = board_ref(s, board)?;
        Ok(with_unchecked(json!({"board": board, "mode": "intra", "pair": name, "all": false, "applied": [done], "patterns": patterns}), b, &[pair.pos, pair.neg]))
    });

#[cfg(test)]
mod tests {
    use crate::commands::tuning_drc::fault_key;
    use super::*;
    use coppercraft_drc::{ItemRef, Kind, Violation};
    use coppercraft_model::pcb::{Item, Kind as PcbKind, Layer, Net};

    fn two_net_board() -> Board {
        let mut b = Board::default();
        b.nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
        for (id, net) in [(1, 0), (2, 1)] {
            b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: PcbKind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(1_000_000, 0), width: 200_000 } }.into());
        }
        b
    }

    #[test]
    fn swapping_the_same_fault_count_between_nets_is_a_new_fault() {
        let b = two_net_board();
        let a = Violation {
            kind: Kind::NetLength,
            message: "Length (Max): net A is 2.000 mm long, 1.000 mm over the 1.000 mm maximum; shorten it".into(),
            at: pt(500_000, 0),
            items: vec![ItemRef::Item(Id(1))],
        };
        let b_fault = Violation {
            kind: Kind::NetLength,
            message: "Length (Max): net B is 2.000 mm long, 1.000 mm over the 1.000 mm maximum; shorten it".into(),
            at: pt(500_000, 0),
            items: vec![ItemRef::Item(Id(2))],
        };
        assert_ne!(fault_key(&b, &a), fault_key(&b, &b_fault));
        let before = vec![(fault_key(&b, &a), a)];
        let after = vec![(fault_key(&b, &b_fault), b_fault)];
        let added = new_faults(&before, &after);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].items, vec![ItemRef::Item(Id(2))]);

        let other_rule = Violation {
            kind: Kind::MatchedLength,
            message: "MatchedLengths (Pair skew) 0.050mm: pair D: net A is 2.000 mm long, 0.100 mm shorter than B (2.100 mm); lengthen it to within the tolerance".into(),
            at: pt(500_000, 0),
            items: vec![ItemRef::Item(Id(1))],
        };
        let other_rule_later = Violation { message: other_rule.message.replace("0.050mm", "0.100mm"), ..other_rule.clone() };
        assert_ne!(fault_key(&b, &other_rule), fault_key(&b, &other_rule_later));
    }

    #[test]
    fn an_existing_diff_pair_fault_does_not_hide_a_new_fault_elsewhere() {
        let b = two_net_board();
        let pair = Violation {
            kind: Kind::DiffPair,
            message: "DiffPairsRouting: pair D: A and B are 0.100 mm apart; the gap must be at least 0.200 mm".into(),
            at: pt(500_000, 0),
            items: vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))],
        };
        let pair_again = Violation { at: pt(600_000, 0), ..pair.clone() };
        let pair_extra = Violation { at: pt(700_000, 0), ..pair.clone() };
        let pair_elsewhere = Violation { items: vec![ItemRef::Item(Id(2))], ..pair.clone() };
        let net_len = Violation {
            kind: Kind::NetLength,
            message: "Length (Max): net B is 2.000 mm long, 1.000 mm over the 1.000 mm maximum; shorten it".into(),
            at: pt(500_000, 0),
            items: vec![ItemRef::Item(Id(2))],
        };
        let pair_key = fault_key(&b, &pair);
        let elsewhere_key = fault_key(&b, &pair_elsewhere);
        let len_key = fault_key(&b, &net_len);
        assert_ne!(pair_key, elsewhere_key);
        let before = vec![(pair_key.clone(), pair)];
        let after = vec![(pair_key.clone(), pair_again), (pair_key, pair_extra), (elsewhere_key, pair_elsewhere), (len_key, net_len)];
        let added = new_faults(&before, &after);
        let kinds: Vec<Kind> = added.iter().map(|v| v.kind).collect();
        assert_eq!(kinds, vec![Kind::DiffPair, Kind::NetLength]);
        assert_eq!(added[0].items, vec![ItemRef::Item(Id(2))]);
        assert_eq!(added[1].items, vec![ItemRef::Item(Id(2))]);
    }

    #[test]
    fn a_new_diff_pair_fault_away_from_the_existing_one_on_the_same_pair_is_new() {
        let b = two_net_board();
        let pair = Violation {
            kind: Kind::DiffPair,
            message: "DiffPairsRouting: pair D: A and B are 0.100 mm apart; the gap must be at least 0.200 mm".into(),
            at: pt(500_000, 0),
            items: vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))],
        };
        let pair_away = Violation { at: pt(1_500_000, 0), ..pair.clone() };
        let before = vec![(fault_key(&b, &pair), pair)];
        let after = vec![(fault_key(&b, &pair_away), pair_away)];
        let added = new_faults(&before, &after);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].at, pt(1_500_000, 0));
        assert_eq!(added[0].items, vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))]);
    }

    fn moved_partner_board_with(partner_a: Coord, partner_b: Coord, partner_id: u64, layer: Layer, width: Coord) -> Board {
        let mut b = Board::default();
        b.nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
        b.items.push(Item { id: Id(1), origin: None, net: Some(NetId(0)), kind: PcbKind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(10_000_000, 0), width: 200_000 } }.into());
        b.items.push(Item {
            id: Id(partner_id),
            origin: None,
            net: Some(NetId(1)),
            kind: PcbKind::Track { layer, a: pt(partner_a, 300_000), b: pt(partner_b, 300_000), width },
        }
        .into());
        b
    }

    fn moved_partner_board(partner_a: Coord, partner_b: Coord, partner_id: u64) -> Board {
        moved_partner_board_with(partner_a, partner_b, partner_id, Layer::Copper(0), 200_000)
    }

    #[test]
    fn an_unchanged_long_lane_does_not_hide_a_new_fault_with_a_moved_partner() {
        let before_board = moved_partner_board(1_000_000, 2_000_000, 2);
        let after_board = moved_partner_board(8_000_000, 9_000_000, 3);
        let old = Violation {
            kind: Kind::DiffPair,
            message: "DiffPairsRouting: pair D: A and B are 0.100 mm apart; the gap must be at least 0.200 mm".into(),
            at: pt(1_500_000, 0),
            items: vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))],
        };
        let new = Violation {
            kind: Kind::DiffPair,
            message: old.message.clone(),
            at: pt(8_500_000, 0),
            items: vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(3))],
        };
        let old_key = fault_key(&before_board, &old);
        let new_key = fault_key(&after_board, &new);
        assert_ne!(old_key, new_key);
        let before = vec![(old_key, old)];
        let after = vec![(new_key, new)];
        let added = new_faults(&before, &after);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].kind, Kind::DiffPair);
        assert_eq!(added[0].at, pt(8_500_000, 0));
        assert_eq!(added[0].items, vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(3))]);
    }

    #[test]
    fn a_fault_on_different_width_or_layer_copper_is_new() {
        let old_board = moved_partner_board(1_000_000, 2_000_000, 2);
        let old = Violation {
            kind: Kind::DiffPair,
            message: "DiffPairsRouting: pair D: A and B are 0.100 mm apart; the gap must be at least 0.200 mm".into(),
            at: pt(1_500_000, 0),
            items: vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))],
        };
        let before = vec![(fault_key(&old_board, &old), old.clone())];

        let wider = moved_partner_board_with(1_000_000, 2_000_000, 2, Layer::Copper(0), 300_000);
        let added = new_faults(&before, &[(fault_key(&wider, &old), old.clone())]);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].at, pt(1_500_000, 0));

        let other_layer = moved_partner_board_with(1_000_000, 2_000_000, 2, Layer::Copper(1), 200_000);
        let added = new_faults(&before, &[(fault_key(&other_layer, &old), old.clone())]);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].at, pt(1_500_000, 0));
    }

    #[test]
    fn an_old_diff_pair_fault_still_matches_pieces_split_at_the_same_place() {
        let old_board = {
            let mut b = Board::default();
            b.nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
            for (id, net) in [(1, 0), (2, 1)] {
                b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: PcbKind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(10_000_000, 0), width: 200_000 } }.into());
            }
            b
        };
        let new_board = {
            let mut b = Board::default();
            b.nets = vec![Net { name: "A".into() }, Net { name: "B".into() }];
            b.items.push(Item { id: Id(2), origin: None, net: Some(NetId(1)), kind: PcbKind::Track { layer: Layer::Copper(0), a: pt(0, 0), b: pt(10_000_000, 0), width: 200_000 } }.into());
            for (id, a, end) in [(3, 0, 5_000_000), (4, 5_000_000, 10_000_000)] {
                b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(0)), kind: PcbKind::Track { layer: Layer::Copper(0), a: pt(a, 0), b: pt(end, 0), width: 200_000 } }.into());
            }
            b
        };
        let old = Violation {
            kind: Kind::DiffPair,
            message: "DiffPairsRouting: pair D: A and B are 0.100 mm apart; the gap must be at least 0.200 mm".into(),
            at: pt(2_500_000, 0),
            items: vec![ItemRef::Item(Id(1)), ItemRef::Item(Id(2))],
        };
        let first = Violation { at: pt(2_500_000, 0), items: vec![ItemRef::Item(Id(3)), ItemRef::Item(Id(2))], ..old.clone() };
        let second = Violation { at: pt(7_500_000, 0), items: vec![ItemRef::Item(Id(4)), ItemRef::Item(Id(2))], ..old.clone() };
        let before = vec![(fault_key(&old_board, &old), old)];
        let after = vec![(fault_key(&new_board, &first), first), (fault_key(&new_board, &second), second)];
        assert!(new_faults(&before, &after).is_empty());
    }

    #[test]
    fn a_target_cannot_overshoot_beyond_its_tolerance() {
        assert!(!overshoots_target(1_050_000, 1_000_000, 50_000));
        assert!(overshoots_target(1_050_001, 1_000_000, 50_000));
    }
}
