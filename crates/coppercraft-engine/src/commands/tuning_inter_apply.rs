//! Apply an inter-pair or single-net length tuning suggestion after checking it against the board
//! as it is now, as editable tuning patterns in one undo step, or Fix All every suggestion for one
//! MatchedLengths group rule atomically.
//!
//! The helper recomputes `pcb.tuning.suggest` in inter mode for the suggestion's MatchedLengths
//! group rule and compares the fresh actionable pair or net, track, target, range, amount and
//! group with the one given. Missing room, a split pair, a pair over its own limit or a changed
//! board is refused before any copper moves. The edit goes through `pcb.route.tune_length` on the
//! exact fresh track and range; both pair lanes must grow equally, keeping skew, gap and target
//! without adding a DRC error. Fix All repeats the report and apply loop until the group matches,
//! and any refusal returns an error so the enclosing `Session::run` rolls back every edit in the
//! group.

use super::Len;
use super::nettools::board_ref;
use super::tuning_apply::MAX_FIX_ALL_STEPS;
use super::tuning_drc::{FaultKey, faults, kind_name, new_faults};
use crate::{Error, Result, Session};
use coppercraft_drc::Violation;
use coppercraft_drc::world::{Shape, distance_within};
use coppercraft_model::Id;
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb::{Board, Kind as PcbKind, Layer, NetId};
use coppercraft_model::progress;
use coppercraft_model::tuning::{Lane, Tuning};
use coppercraft_route::group_limits;
use coppercraft_route::pattern::NEAR;
use serde::Deserialize;
use serde_json::{Value, json};

/// Rounding and bump geometry slack between two pair lanes, in nanometres.
const PAIR_SLACK: Coord = 2_000;
/// How far the measured pair gap may narrow after tuning, in nanometres.
const GAP_NARROW: f64 = 1_000.0;
/// How far the measured pair gap may change after tuning, in nanometres.
const GAP_SLACK: f64 = 2_000.0;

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

fn parse_len(v: &Value, field: &str) -> Result<Coord> {
    serde_json::from_value::<Len>(v.clone()).map(|x| x.0).map_err(|e| Error::Refused(format!("suggestion `{field}` is not a length: {e}")))
}

fn parse_point(v: &Value, field: &str) -> Result<Point> {
    serde_json::from_value::<PtArg>(v.clone()).map(PtArg::pt).map_err(|e| Error::Refused(format!("suggestion `{field}` is not a point [x, y]: {e}")))
}

fn parse_range(v: &Value) -> Result<(Point, Point)> {
    let pair = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| Error::Refused("suggestion `range` must be two points [[x, y], [x, y]]".into()))?;
    Ok((parse_point(&pair[0], "range")?, parse_point(&pair[1], "range")?))
}

fn opt_id(v: &Value, field: &str) -> Result<Option<u32>> {
    match v.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x.as_u64().and_then(|n| u32::try_from(n).ok()).map(Some).ok_or_else(|| Error::Refused(format!("suggestion `{field}` is not a net id (nothing was changed)"))),
    }
}

fn optional_len(v: &Value, field: &str) -> Result<Option<Coord>> {
    match v.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => parse_len(x, field).map(Some),
    }
}

struct Want {
    rule: String,
    kind: &'static str,
    pair: Option<String>,
    net: String,
    net_id: Option<u32>,
    partner: Option<String>,
    partner_id: Option<u32>,
    track: Option<u64>,
    target: Option<Coord>,
    amount: Option<Coord>,
    range: Option<(Point, Point)>,
}

impl Want {
    fn parse(v: &Value) -> Result<Want> {
        let rule = match (v.get("rule").and_then(Value::as_str), v.get("group").and_then(Value::as_str)) {
            (Some(r), Some(g)) if r != g => {
                return Err(Error::Refused(format!(
                    "the inter-pair suggestion is stale: it names rule \"{r}\" and group \"{g}\", which must agree (nothing was changed; ask for pcb.tuning.suggest again)"
                )));
            }
            (Some(r), _) => r.trim().to_string(),
            (None, Some(g)) => g.trim().to_string(),
            (None, None) => {
                return Err(Error::Refused(
                    "the inter-pair suggestion is missing its `rule` (or `group`): pass the full suggestion from pcb.tuning.suggest, or all of its group/rule, kind, net, track, target, range and amount (nothing was changed)".into(),
                ));
            }
        };
        if rule.is_empty() {
            return Err(Error::Refused("the inter-pair suggestion has an empty `rule` (or `group`) (nothing was changed)".into()));
        }
        let pair_field = v.get("pair").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
        let kind = match v.get("kind").and_then(Value::as_str) {
            Some(k) if k.eq_ignore_ascii_case("pair") => "pair",
            Some(k) if k.eq_ignore_ascii_case("net") => "net",
            Some(k) => {
                return Err(Error::Refused(format!(
                    "the inter-pair suggestion kind \"{k}\" is not \"pair\" or \"net\": mode inter applies pair and single-net MatchedLengths suggestions (nothing was changed)"
                )));
            }
            None if pair_field.is_some() => "pair",
            None => "net",
        };
        let net = v
            .get("net")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .ok_or_else(|| Error::Refused("the inter-pair suggestion is missing its `net` name (nothing was changed)".into()))?;
        let pair = if kind == "pair" {
            Some(
                pair_field
                    .ok_or_else(|| Error::Refused("the inter-pair pair suggestion is missing its `pair` name (nothing was changed)".into()))?,
            )
        } else {
            pair_field
        };
        let partner = v.get("partner").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let net_id = opt_id(v, "net_id")?;
        let partner_id = opt_id(v, "partner_id")?;
        let track = match v.get("track") {
            None | Some(Value::Null) => None,
            Some(x) => Some(x.as_u64().ok_or_else(|| Error::Refused(format!("suggestion `track` is not a track id for rule {rule} (nothing was changed)")))?),
        };
        let target = optional_len(v, "target")?;
        let amount = optional_len(v, "amount")?;
        let range = match v.get("range") {
            None | Some(Value::Null) => None,
            Some(x) => Some(parse_range(x)?),
        };
        Ok(Want { rule, kind, pair, net, net_id, partner, partner_id, track, target, amount, range })
    }
}

fn label(want: &Want) -> String {
    match (want.kind, &want.pair) {
        ("pair", Some(pair)) => format!("pair {pair} / net {}", want.net),
        _ => format!("net {}", want.net),
    }
}

fn fresh_label(fresh: &Value) -> String {
    let net = fresh.get("net").and_then(Value::as_str).unwrap_or("?");
    match (fresh.get("kind").and_then(Value::as_str), fresh.get("pair").and_then(Value::as_str)) {
        (Some("pair"), Some(pair)) => format!("pair {pair} / net {net}"),
        _ => format!("net {net}"),
    }
}

fn stale_detail(want: &Want, detail: &str) -> Error {
    Error::Refused(format!(
        "the inter-pair suggestion for rule {} ({}) is stale: {detail}. The board or rules changed since it was made; ask for pcb.tuning.suggest again (nothing was changed)",
        want.rule,
        label(want)
    ))
}

fn no_fresh(want: &Want) -> Error {
    Error::Refused(format!(
        "the inter-pair suggestion for rule {} ({}) is stale: pcb.tuning.suggest no longer reports a suggestion for it (the group may now be matched, or the pair already at the target: use within-pair skew tuning if only skew remains). The board changed since it was made; ask for pcb.tuning.suggest again (nothing was changed)",
        want.rule,
        label(want)
    ))
}

fn blocked(want: &Want, fresh: &Value, reason: &str) -> Error {
    let prefix = format!("the inter-pair suggestion for rule {} ({}) is stale", want.rule, fresh_label(fresh));
    if reason.contains("own MatchedLengths limit") {
        let pair = fresh.get("pair").and_then(Value::as_str).unwrap_or("?");
        let shorter = fresh.get("shorter_net").and_then(Value::as_str).unwrap_or("the shorter net");
        return Error::Refused(format!(
            "{prefix}: pair {pair} is over its own MatchedLengths limit: lengthen {shorter} first, then tune the pair to the inter-pair target: {reason} (nothing was changed; fix the own limit first and ask for suggestions again)"
        ));
    }
    if reason.contains("without its partner") {
        return Error::Refused(format!(
            "{prefix}: split pair: {reason} (nothing was changed; put both nets of the pair in one MatchedLengths group or tune the pair together, then ask for suggestions again)"
        ));
    }
    if reason.contains("no room") {
        return Error::Refused(format!(
            "{prefix}: no room: {reason} (nothing was changed; route more straight track or clear space for bumps, then ask for suggestions again)"
        ));
    }
    Error::Refused(format!("{prefix}: {reason} (nothing was changed; resolve the rule or pair and ask for suggestions again)"))
}

fn find_candidate<'a>(list: &'a [Value], want: &Want) -> Option<&'a Value> {
    let exact = list.iter().find(|f| {
        let f_kind = f.get("kind").and_then(Value::as_str);
        if f.get("net").and_then(Value::as_str) != Some(want.net.as_str()) {
            return false;
        }
        if want.kind == "pair" {
            f_kind == Some("pair") && want.pair.as_ref().is_none_or(|p| f.get("pair").and_then(Value::as_str) == Some(p.as_str()))
        } else {
            f_kind == Some("net")
        }
    });
    exact
        .or_else(|| list.iter().find(|f| f.get("net").and_then(Value::as_str) == Some(want.net.as_str())))
        .or_else(|| if want.kind == "pair" { want.pair.as_ref().and_then(|p| list.iter().find(|f| f.get("pair").and_then(Value::as_str) == Some(p.as_str()))) } else { None })
}

struct Fresh {
    kind: &'static str,
    rule: String,
    pair: Option<String>,
    net: String,
    net_id: Option<u32>,
    partner: Option<String>,
    partner_id: Option<u32>,
    layer: Value,
    current: Option<Coord>,
    track: u64,
    target: Coord,
    amount: Coord,
    range: (Point, Point),
}

impl Fresh {
    fn parse(v: &Value, want: &Want) -> Result<Fresh> {
        let kind = match v.get("kind").and_then(Value::as_str) {
            Some("pair") => "pair",
            Some("net") => "net",
            _ => "",
        };
        let rule = v.get("rule").and_then(Value::as_str).unwrap_or("").to_string();
        let pair = v.get("pair").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let net = v
            .get("net")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| stale_detail(want, "the fresh suggestion has no net"))?
            .to_string();
        let net_id = v.get("net_id").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
        let partner = v.get("partner").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let partner_id = v.get("partner_id").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
        let layer = v.get("layer").cloned().unwrap_or(Value::Null);
        let current = v.get("current").and_then(Value::as_i64);
        let track = v
            .get("track")
            .and_then(Value::as_u64)
            .ok_or_else(|| stale_detail(want, "the fresh suggestion has no track to lengthen (it may have no room or need skew tuning)"))?;
        let target_v = v.get("target").filter(|x| !x.is_null()).ok_or_else(|| stale_detail(want, "the fresh suggestion has no target"))?;
        let target = parse_len(target_v, "target").map_err(|e| stale_detail(want, &e.to_string()))?;
        let amount_v = v.get("amount").filter(|x| !x.is_null()).ok_or_else(|| stale_detail(want, "the fresh suggestion has no amount"))?;
        let amount = parse_len(amount_v, "amount").map_err(|e| stale_detail(want, &e.to_string()))?;
        let range_v = v.get("range").filter(|x| !x.is_null()).ok_or_else(|| stale_detail(want, "the fresh suggestion has no range"))?;
        let range = parse_range(range_v).map_err(|e| stale_detail(want, &e.to_string()))?;
        Ok(Fresh { kind, rule, pair, net, net_id, partner, partner_id, layer, current, track, target, amount, range })
    }
}

fn compare(want: &Want, fresh: &Fresh) -> Result<()> {
    let mut bad: Vec<String> = vec![];
    if fresh.kind != want.kind {
        bad.push(format!("kind (was {}, fresh is {})", want.kind, fresh.kind));
    }
    if fresh.rule != want.rule {
        bad.push(format!("group/rule (was {}, fresh is {})", want.rule, fresh.rule));
    }
    if fresh.net != want.net {
        bad.push(format!("net (was {}, fresh is {})", want.net, fresh.net));
    }
    if want.kind == "pair" {
        if want.pair.as_deref() != fresh.pair.as_deref() {
            bad.push(format!("pair (was {}, fresh is {})", want.pair.as_deref().unwrap_or("?"), fresh.pair.as_deref().unwrap_or("?")));
        }
        if let Some(partner) = &want.partner && fresh.partner.as_deref() != Some(partner.as_str()) {
            bad.push(format!("partner (was {partner}, fresh is {})", fresh.partner.as_deref().unwrap_or("?")));
        }
        if let Some(id) = want.partner_id && fresh.partner_id != Some(id) {
            bad.push(format!("partner_id (was {id}, fresh is {})", fresh.partner_id.map_or_else(|| "none".into(), |x| x.to_string())));
        }
    } else if let Some(partner) = &want.partner && fresh.partner.as_deref() != Some(partner.as_str()) {
        bad.push(format!("partner (was {partner}, fresh is {})", fresh.partner.as_deref().unwrap_or("none")));
    }
    if let Some(id) = want.net_id && fresh.net_id != Some(id) {
        bad.push(format!("net_id (was {id}, fresh is {})", fresh.net_id.map_or_else(|| "none".into(), |x| x.to_string())));
    }
    if want.track != Some(fresh.track) {
        bad.push(format!("track (was {}, fresh is {})", want.track.map_or_else(|| "none".into(), |x| x.to_string()), fresh.track));
    }
    if want.target != Some(fresh.target) {
        bad.push(format!("target (was {}, fresh is {} nm)", want.target.map_or_else(|| "none".into(), |x| format!("{x} nm")), fresh.target));
    }
    if want.amount != Some(fresh.amount) {
        bad.push(format!("amount (was {}, fresh is {} nm)", want.amount.map_or_else(|| "none".into(), |x| format!("{x} nm")), fresh.amount));
    }
    if want.range != Some(fresh.range) {
        let (c, d) = fresh.range;
        let was = want.range.map_or_else(|| "none".into(), |(a, b)| format!("[{}, {}] to [{}, {}]", a.x, a.y, b.x, b.y));
        bad.push(format!("range (was {was}, fresh is [{}, {}] to [{}, {}])", c.x, c.y, d.x, d.y));
    }
    if bad.is_empty() {
        return Ok(());
    }
    Err(Error::Refused(format!(
        "the inter-pair suggestion for rule {} ({}) is stale: {} do not match the fresh suggestion. The board changed since it was made; ask for pcb.tuning.suggest again (nothing was changed)",
        want.rule,
        label(want),
        bad.join("; ")
    )))
}

fn copper_shapes(kind: &PcbKind) -> Vec<(Layer, Shape)> {
    match kind {
        PcbKind::Track { layer, a, b, width } if layer.is_copper() => vec![(*layer, Shape::capsule(*a, *b, *width))],
        PcbKind::Arc { layer, arc, width } if layer.is_copper() => arc
            .flatten(coppercraft_drc::ARC_TOLERANCE)
            .windows(2)
            .map(|w| (*layer, Shape::capsule(w[0], w[1], *width)))
            .collect(),
        _ => vec![],
    }
}

/// The straight run a pattern lane replaced, with its width and copper layer.
fn lane_run(b: &Board, lane: &Lane, net: NetId) -> Vec<(Layer, Shape)> {
    let Some((Some(on), layer)) = b.lane_on(lane) else { return vec![] };
    if on != net || !layer.is_copper() {
        return vec![];
    }
    lane.base.iter().map(|s| (layer, Shape::capsule(s.a, s.b, s.width))).collect()
}

/// The copper a pattern lane now holds, with its width and copper layer; arcs are flattened the
/// same way DRC measures them.
fn lane_copper(b: &Board, lane: &Lane, net: NetId) -> Vec<(Layer, Shape)> {
    b.lane_items(lane).filter(|i| i.net == Some(net)).flat_map(|i| copper_shapes(&i.kind)).collect()
}

/// The closest edge-to-edge distance between copper on the same layers, in nanometres.
fn shapes_gap(a: &[(Layer, Shape)], b: &[(Layer, Shape)]) -> Option<f64> {
    let mut best = f64::INFINITY;
    for (la, sa) in a {
        for (lb, sb) in b {
            if la != lb {
                continue;
            }
            if let Some((d, _)) = distance_within(sa, sb, best) {
                best = d;
            }
        }
    }
    best.is_finite().then_some(best)
}

fn lane_of<'a>(b: &Board, t: &'a Tuning, net: NetId) -> Option<&'a Lane> {
    t.lanes.iter().find(|l| matches!(b.lane_on(l), Some((Some(on), _)) if on == net))
}

/// The pair gap of one tuned area before and after tuning: the pattern's base straight runs are
/// the original run, and its lane copper is the newly tuned area. Only same-layer copper with its
/// width counts, and copper elsewhere on the board is left out.
struct PatternGaps {
    before: Option<f64>,
    after: Option<f64>,
}

fn pattern_gaps(b: &Board, t: &Tuning, pos: NetId, neg: NetId) -> PatternGaps {
    let (Some(p), Some(n)) = (lane_of(b, t, pos), lane_of(b, t, neg)) else {
        return PatternGaps { before: None, after: None };
    };
    PatternGaps {
        before: shapes_gap(&lane_run(b, p, pos), &lane_run(b, n, neg)),
        after: shapes_gap(&lane_copper(b, p, pos), &lane_copper(b, n, neg)),
    }
}

fn rule_tolerance(b: &Board, rule: &str, nets: &[NetId]) -> Option<Coord> {
    let limits = group_limits(b);
    let group = limits.inter.iter().find(|g| g.rule == rule)?;
    let mut out: Option<Coord> = None;
    for &net in nets {
        let t = group.net(net)?.tolerance?;
        out = Some(out.map_or(t, |x| x.min(t)));
    }
    out
}

struct Before {
    pos: Coord,
    neg: Option<Coord>,
    tolerance: Option<Coord>,
    faults: Vec<(FaultKey, Violation)>,
}

/// Revalidate `suggestion` against the board as it is now, apply it with
/// `pcb.route.tune_length` from the exact fresh range, and check the copper that resulted.
pub(super) fn apply(s: &mut Session, board: usize, suggestion: &Value) -> Result<Value> {
    apply_at(s, board, suggestion, None)
}

/// [`apply`], reporting its rule checks under `at` and stopping when the person cancels.
pub(super) fn apply_at(s: &mut Session, board: usize, suggestion: &Value, at: Option<(&str, usize, usize)>) -> Result<Value> {
    let want = Want::parse(suggestion)?;
    let suggestion_value = s
        .run_within("pcb.tuning.suggest", json!({"board": board, "mode": "inter", "rule": want.rule.as_str()}))
        .map_err(|e| {
            Error::Refused(format!(
                "the inter-pair suggestion for rule {} ({}) is stale: cannot recompute pcb.tuning.suggest: {e}. The board or rules changed since it was made; ask for suggestions again (nothing was changed)",
                want.rule,
                label(&want)
            ))
        })?;
    let list = suggestion_value
        .get("suggestions")
        .and_then(Value::as_array)
        .ok_or_else(|| stale_detail(&want, "pcb.tuning.suggest returned no suggestion list"))?;
    let candidate = find_candidate(list, &want).ok_or_else(|| no_fresh(&want))?;
    if let Some(reason) = candidate.get("reason").and_then(Value::as_str).filter(|r| !r.is_empty()) {
        return Err(blocked(&want, candidate, reason));
    }
    let fresh = Fresh::parse(candidate, &want)?;
    compare(&want, &fresh)?;

    let (net_id, partner_id, before) = {
        let b = board_ref(s, board)?;
        let net_id = b.net(&fresh.net).ok_or_else(|| stale_detail(&want, &format!("no net {} is on board {board} now", fresh.net)))?;
        let partner_id = if want.kind == "pair" {
            let partner_name = fresh.partner.as_deref().or(want.partner.as_deref()).ok_or_else(|| stale_detail(&want, "the fresh pair suggestion has no partner net"))?;
            Some(b.net(partner_name).ok_or_else(|| stale_detail(&want, &format!("no partner net {partner_name} is on board {board} now")))?)
        } else {
            None
        };
        let pos = coppercraft_drc::net_length(b, net_id);
        let neg = partner_id.map(|p| coppercraft_drc::net_length(b, p));
        let tolerance = if want.kind == "pair" {
            let mut nets = vec![net_id];
            if let Some(p) = partner_id {
                nets.push(p);
            }
            rule_tolerance(b, &want.rule, &nets)
        } else {
            None
        };
        if let Some((step, done, total)) = at
            && !progress::report(&format!("{step}: checking design rules before tuning {}", fresh.net), done, total)
        {
            return Err(Error::Refused("cancelled".into()));
        }
        let before = Before { pos, neg, tolerance, faults: faults(b) };
        if let Some((step, done, total)) = at
            && !progress::report(&format!("{step}: checked design rules before tuning {}", fresh.net), done, total)
        {
            return Err(Error::Refused("cancelled".into()));
        }
        (net_id, partner_id, before)
    };
    let snapshot = s.project.clone();
    let params = if want.kind == "pair" {
        json!({
            "board": board,
            "item": fresh.track,
            "pair": fresh.pair.as_deref().or(want.pair.as_deref()).unwrap_or(""),
            "from": [fresh.range.0.x, fresh.range.0.y],
            "to": [fresh.range.1.x, fresh.range.1.y],
            "target": fresh.target,
        })
    } else {
        json!({
            "board": board,
            "item": fresh.track,
            "net": fresh.net.as_str(),
            "from": [fresh.range.0.x, fresh.range.0.y],
            "to": [fresh.range.1.x, fresh.range.1.y],
            "target": fresh.target,
        })
    };
    let tuned_result = match s.run_within("pcb.route.tune_length", params) {
        Ok(v) => v,
        Err(e) => {
            s.project = snapshot;
            return Err(Error::Refused(format!(
                "could not apply the inter-pair suggestion for rule {} ({}): {e} (nothing was changed)",
                want.rule,
                label(&want)
            )));
        }
    };
    if let Some((step, done, total)) = at
        && !progress::report(&format!("{step}: checking design rules after tuning {}", fresh.net), done, total)
    {
        s.project = snapshot;
        return Err(Error::Refused("cancelled".into()));
    }
    let result = finish(s, board, &want, &fresh, &tuned_result, &before, net_id, partner_id);
    if let Some((step, done, total)) = at
        && !progress::report(&format!("{step}: checked design rules after tuning {}", fresh.net), done, total)
    {
        s.project = snapshot;
        return Err(Error::Refused("cancelled".into()));
    }
    if result.is_err() {
        s.project = snapshot;
    }
    result
}

/// Whether a fresh inter suggestion can be applied now: no blocking reason, a valid net identity,
/// track, range and target, and a pair suggestion naming its partner. Matches the app preview's
/// viable test so Fix All and Enter pick the same suggestion.
fn fixable(v: &Value) -> bool {
    let kind = v.get("kind").and_then(Value::as_str);
    if !matches!(kind, Some("pair") | Some("net")) {
        return false;
    }
    if v.get("reason").and_then(Value::as_str).is_some_and(|r| !r.is_empty()) {
        return false;
    }
    if v.get("net").and_then(Value::as_str).is_none_or(|s| s.is_empty()) {
        return false;
    }
    if v.get("net_id").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).is_none() {
        return false;
    }
    if kind == Some("pair") && v.get("partner_id").and_then(Value::as_u64).is_none() {
        return false;
    }
    if v.get("track").and_then(Value::as_u64).is_none() || v.get("target").and_then(Value::as_i64).is_none() {
        return false;
    }
    v.get("range").and_then(Value::as_array).is_some_and(|range| {
        range.len() == 2 && range.iter().all(|p| p.as_array().is_some_and(|p| p.len() == 2 && p.iter().all(|c| c.as_i64().is_some())))
    })
}

fn malformed_report(group: &str, detail: &str) -> Error {
    Error::Refused(format!(
        "could not fix group {group}: pcb.tuning.suggest returned a malformed suggestion report: {detail} (nothing was changed; ask for pcb.tuning.suggest again, then try Fix All again)"
    ))
}

enum ReportEntry<'a> {
    Viable,
    Blocked(&'a str),
    Malformed,
}

fn report_entry(v: &Value) -> ReportEntry<'_> {
    if !v.is_object() {
        return ReportEntry::Malformed;
    }
    match v.get("reason") {
        None | Some(Value::Null) => {}
        Some(Value::String(r)) if !r.is_empty() => return ReportEntry::Blocked(r),
        Some(Value::String(_)) => {}
        Some(_) => return ReportEntry::Malformed,
    }
    if fixable(v) { ReportEntry::Viable } else { ReportEntry::Malformed }
}

/// The next fresh suggestion Fix All should apply, or `None` when the group is already matched.
/// The whole list is checked before picking: any malformed entry makes the report malformed, and
/// any blocking reason refuses before a viable sibling is applied. An empty list means matched.
fn next_fixable<'a>(group: &str, report: &'a Value) -> Result<Option<&'a Value>> {
    let list = report
        .get("suggestions")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed_report(group, "no `suggestions` list"))?;
    let mut picked = None;
    let mut blocked = None;
    let mut malformed: Vec<usize> = vec![];
    for (i, v) in list.iter().enumerate() {
        match report_entry(v) {
            ReportEntry::Viable => {
                if picked.is_none() {
                    picked = Some(v);
                }
            }
            ReportEntry::Blocked(reason) => {
                if blocked.is_none() {
                    blocked = Some(reason);
                }
            }
            ReportEntry::Malformed => malformed.push(i + 1),
        }
    }
    if !malformed.is_empty() {
        let what = if malformed.len() == 1 {
            format!("suggestion {} is", malformed[0])
        } else {
            format!("suggestions {} are", malformed.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))
        };
        return Err(malformed_report(group, &format!("{what} not actionable and none gives a reason")));
    }
    if let Some(reason) = blocked {
        return Err(Error::Refused(format!(
            "could not fix group {group}: {reason} (nothing was changed; resolve it or tune in smaller steps with pcb.route.tune_length, then try Fix All again)"
        )));
    }
    if picked.is_some() {
        return Ok(picked);
    }
    if list.is_empty() {
        return Ok(None);
    }
    Err(malformed_report(group, &format!("{} suggestion(s) are not actionable and none gives a reason", list.len())))
}

/// Fix All for one inter MatchedLengths group rule: recompute `pcb.tuning.suggest` after every
/// edit and apply the first fresh viable suggestion with [`apply`] until none remain or a blocking
/// reason is left. On any error the board is restored to how it was before the group was started.
/// Production always runs with [`MAX_FIX_ALL_STEPS`]; the shared loop takes its cap so small-board
/// tests can exercise the exact boundary without the slow 64-net fixture.
pub(super) fn fix_all(s: &mut Session, board: usize, group: &str) -> Result<Value> {
    fix_all_with_limit(s, board, group, MAX_FIX_ALL_STEPS)
}

fn fix_all_with_limit(s: &mut Session, board: usize, group: &str, max_edits: usize) -> Result<Value> {
    let group = group.trim();
    if group.is_empty() {
        return Err(Error::Refused(
            "`all: true` in mode \"inter\" fixes one MatchedLengths group rule: give `group` or `rule` (nothing was changed)".into(),
        ));
    }
    let snapshot = s.project.clone();
    let result: Result<Value> = (|| {
        let mut applied: Vec<Value> = vec![];
        let mut patterns: Vec<u64> = vec![];
        loop {
            let report = s
                .run_within("pcb.tuning.suggest", json!({"board": board, "mode": "inter", "group": group}))
                .map_err(|e| Error::Refused(format!("could not fix group {group}: {e} (nothing was changed)")))?;
            let Some(suggestion) = next_fixable(group, &report)?.cloned() else {
                break;
            };
            if applied.len() >= max_edits {
                return Err(Error::Refused(format!(
                    "fixing group {group} took more than {max_edits} edits without matching it: nothing was changed; tune it in smaller steps with pcb.route.tune_length or raise the tolerance"
                )));
            }
            let step = format!("Fixing group {group} (round {} of {max_edits})", applied.len() + 1);
            if !progress::report(&step, applied.len(), max_edits) {
                return Err(Error::Refused("cancelled".into()));
            }
            let done = apply_at(s, board, &suggestion, Some((&step, applied.len(), max_edits)))?;
            patterns.extend(done.get("patterns").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64));
            applied.push(done);
        }
        Ok(json!({
            "board": board,
            "mode": "inter",
            "rule": group,
            "group": group,
            "all": true,
            "applied": applied,
            "patterns": patterns,
        }))
    })();
    if result.is_err() {
        s.project = snapshot;
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn finish(s: &Session, board: usize, want: &Want, fresh: &Fresh, tuned_result: &Value, before: &Before, net_id: NetId, partner_id: Option<NetId>) -> Result<Value> {
    let tuned = tuned_result
        .get("tuned")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| Error::Refused(format!("pcb.route.tune_length reported no tuned nets for rule {} ({}); nothing was changed", want.rule, label(want))))?;
    let expected = if want.kind == "pair" { 2 } else { 1 };
    if tuned.len() != expected {
        return Err(Error::Refused(format!(
            "pcb.route.tune_length tuned {} net(s) for rule {} ({}), expected {expected}; nothing was changed",
            tuned.len(),
            want.rule,
            label(want)
        )));
    }
    let mut expected_names = vec![fresh.net.clone()];
    if want.kind == "pair" && let Some(partner) = &fresh.partner {
        expected_names.push(partner.clone());
    }
    for name in &expected_names {
        if !tuned.iter().any(|t| t.get("net").and_then(Value::as_str) == Some(name.as_str())) {
            return Err(Error::Refused(format!("pcb.route.tune_length did not tune net {name} for rule {} ({}); nothing was changed", want.rule, label(want))));
        }
    }
    let mut patterns: Vec<u64> = vec![];
    let mut ids: Vec<u64> = vec![];
    let mut changed_ids: Vec<u64> = vec![];
    let mut bumps = 0u64;
    let mut repoured = 0u64;
    let mut stale_pours: Vec<Value> = vec![];
    for t in &tuned {
        let ps: Vec<u64> = t.get("patterns").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        if ps.is_empty() {
            return Err(Error::Refused(format!(
                "the bumps on track {} did not make an editable tuning pattern for rule {} ({}); nothing was changed",
                fresh.track,
                want.rule,
                label(want)
            )));
        }
        for p in ps {
            if !patterns.contains(&p) {
                patterns.push(p);
            }
        }
        ids.extend(t.get("ids").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64));
        changed_ids.extend(t.get("changed").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64));
        bumps += t.get("bumps").and_then(Value::as_u64).unwrap_or(0);
        repoured += t.get("repoured").and_then(Value::as_u64).unwrap_or(0);
        if let Some(arr) = t.get("stale_pours").and_then(Value::as_array) {
            stale_pours.extend(arr.iter().cloned());
        }
    }
    if !changed_ids.contains(&fresh.track) {
        return Err(Error::Refused(format!(
            "the tuning pattern was not put on track {} for rule {} ({}); nothing was changed",
            fresh.track,
            want.rule,
            label(want)
        )));
    }
    if want.kind == "pair" {
        let shared = patterns.iter().copied().find(|pid| {
            tuned.iter().all(|t| {
                t.get("patterns")
                    .and_then(Value::as_array)
                    .is_some_and(|a| a.iter().any(|x| x.as_u64() == Some(*pid)))
            })
        });
        if shared.is_none() {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) did not make one editable pattern shared by both lanes; nothing was changed",
                want.rule,
                label(want)
            )));
        }
    }

    let b = board_ref(s, board)?;
    let mut gaps: Vec<PatternGaps> = vec![];
    for &pid in &patterns {
        let Some(t) = b.tuning(Id(pid)) else {
            return Err(Error::Refused(format!("tuning pattern {pid} is missing after applying rule {} ({}); nothing was changed", want.rule, label(want))));
        };
        if t.settings.target != Some(fresh.target) {
            return Err(Error::Refused(format!(
                "tuning pattern {pid} has target {:?}, not the fresh {} nm target for rule {} ({}); nothing was changed",
                t.settings.target,
                fresh.target,
                want.rule,
                label(want)
            )));
        }
        let nets: Vec<NetId> = t.lanes.iter().filter_map(|l| b.lane_on(l).and_then(|x| x.0)).collect();
        if !nets.contains(&net_id) {
            return Err(Error::Refused(format!(
                "tuning pattern {pid} is not on {} for rule {} ({}); nothing was changed",
                fresh.net,
                want.rule,
                label(want)
            )));
        }
        if let Some(partner) = partner_id && !nets.contains(&partner) {
            return Err(Error::Refused(format!(
                "tuning pattern {pid} is not on both lanes of pair {} for rule {} ({}); nothing was changed",
                fresh.pair.as_deref().unwrap_or("?"),
                want.rule,
                label(want)
            )));
        }
        if let Some(partner) = partner_id {
            gaps.push(pattern_gaps(b, t, net_id, partner));
        }
    }

    let after_pos = coppercraft_drc::net_length(b, net_id);
    let after_neg = partner_id.map(|p| coppercraft_drc::net_length(b, p));

    if want.kind == "net" {
        if after_pos <= before.pos {
            return Err(Error::Refused(format!(
                "applying the suggestion on track {} added no length to {} ({} to {}); nothing was changed",
                fresh.track,
                fresh.net,
                mm(before.pos),
                mm(after_pos)
            )));
        }
        if after_pos + NEAR < fresh.target {
            return Err(Error::Refused(format!(
                "the bumps on track {} leave {} at {}, {} short of the suggested {} target; nothing was changed",
                fresh.track,
                fresh.net,
                mm(after_pos),
                mm(fresh.target - after_pos),
                mm(fresh.target)
            )));
        }
        if after_pos > fresh.target + NEAR {
            return Err(Error::Refused(format!(
                "applying the suggestion on track {} overshoots the suggested {} target for {}: it reaches {}, {} past the target; nothing was changed",
                fresh.track,
                mm(fresh.target),
                fresh.net,
                mm(after_pos),
                mm(after_pos - fresh.target)
            )));
        }
    } else {
        let before_neg = before.neg.ok_or_else(|| Error::Refused(format!("pair {} has no second lane to check; nothing was changed", fresh.pair.as_deref().unwrap_or("?"))))?;
        let after_neg = after_neg.ok_or_else(|| Error::Refused(format!("pair {} has no second lane after tuning; nothing was changed", fresh.pair.as_deref().unwrap_or("?"))))?;
        let grow_pos = after_pos - before.pos;
        let grow_neg = after_neg - before_neg;
        if grow_pos <= 0 || grow_neg <= 0 {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) did not grow both lanes: {} grew {} nm and {} grew {} nm; nothing was changed",
                want.rule,
                label(want),
                fresh.net,
                grow_pos,
                fresh.partner.as_deref().unwrap_or("?"),
                grow_neg
            )));
        }
        if (grow_pos - grow_neg).abs() > PAIR_SLACK {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) grew the lanes unequally: {} grew {} nm and {} grew {} nm; nothing was changed",
                want.rule,
                label(want),
                fresh.net,
                grow_pos,
                fresh.partner.as_deref().unwrap_or("?"),
                grow_neg
            )));
        }
        let before_skew = (before.pos - before_neg).abs();
        let after_skew = (after_pos - after_neg).abs();
        if (after_skew - before_skew).abs() > PAIR_SLACK {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) changed the pair skew from {} nm to {} nm; nothing was changed",
                want.rule,
                label(want),
                before_skew,
                after_skew
            )));
        }
        if let Some(tolerance) = before.tolerance && after_skew > tolerance + PAIR_SLACK {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) left skew {} nm beyond its own tolerance {} nm; nothing was changed",
                want.rule,
                label(want),
                after_skew,
                tolerance
            )));
        }
        let pair_name = fresh.pair.as_deref().unwrap_or("?");
        if gaps.is_empty() {
            return Err(Error::Refused(format!("pair {pair_name} has no routed copper to measure its gap before tuning; nothing was changed")));
        }
        for g in &gaps {
            let before_gap = g.before.ok_or_else(|| Error::Refused(format!("pair {pair_name} has no routed copper to measure its gap before tuning; nothing was changed")))?;
            let after_gap = g.after.ok_or_else(|| Error::Refused(format!("pair {pair_name} has no routed copper to measure its gap after tuning; nothing was changed")))?;
            if after_gap < before_gap - GAP_NARROW {
                return Err(Error::Refused(format!(
                    "pair tuning for rule {} ({}) narrowed the pair gap from {} nm to {} nm; nothing was changed",
                    want.rule,
                    label(want),
                    before_gap.round() as Coord,
                    after_gap.round() as Coord
                )));
            }
            if (after_gap - before_gap).abs() > GAP_SLACK {
                return Err(Error::Refused(format!(
                    "pair tuning for rule {} ({}) changed the pair gap from {} nm to {} nm; nothing was changed",
                    want.rule,
                    label(want),
                    before_gap.round() as Coord,
                    after_gap.round() as Coord
                )));
            }
        }
        let longest = after_pos.max(after_neg);
        if longest + NEAR < fresh.target {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) leaves {} at {}, {} short of the suggested {} target; nothing was changed",
                want.rule,
                label(want),
                fresh.net,
                mm(longest),
                mm(fresh.target - longest),
                mm(fresh.target)
            )));
        }
        if longest > fresh.target + NEAR {
            return Err(Error::Refused(format!(
                "pair tuning for rule {} ({}) overshoots the suggested {} target: it reaches {}, {} past the target; nothing was changed",
                want.rule,
                label(want),
                mm(fresh.target),
                mm(longest),
                mm(longest - fresh.target)
            )));
        }
    }

    let after_faults = faults(b);
    let added = new_faults(&before.faults, &after_faults);
    if !added.is_empty() {
        let why: Vec<String> = added.iter().take(3).map(|v| format!("{}: {}", kind_name(v.kind), v.message)).collect();
        return Err(Error::Refused(format!(
            "applying the inter-pair suggestion for rule {} ({}) would add a DRC fault: {} (nothing was changed; move the nearby copper or choose another suggestion)",
            want.rule,
            label(want),
            why.join("; ")
        )));
    }

    let (before_lengths, after_lengths, before_value, after_value) = if want.kind == "pair" {
        let before_neg = before.neg.unwrap_or(0);
        let after_neg = after_neg.unwrap_or(0);
        (json!([before.pos, before_neg]), json!([after_pos, after_neg]), before.pos.max(before_neg), after_pos.max(after_neg))
    } else {
        (json!([before.pos]), json!([after_pos]), before.pos, after_pos)
    };
    Ok(json!({
        "board": board,
        "mode": "inter",
        "rule": fresh.rule.clone(),
        "group": fresh.rule.clone(),
        "kind": want.kind,
        "pair": fresh.pair.clone(),
        "net": fresh.net.clone(),
        "net_id": net_id.0,
        "partner": fresh.partner.clone(),
        "partner_id": partner_id.map(|p| p.0),
        "track": fresh.track,
        "layer": fresh.layer.clone(),
        "range": [[fresh.range.0.x, fresh.range.0.y], [fresh.range.1.x, fresh.range.1.y]],
        "current": fresh.current,
        "before": before_value,
        "after": after_value,
        "before_lengths": before_lengths,
        "after_lengths": after_lengths,
        "amount": fresh.amount,
        "target": fresh.target,
        "patterns": patterns,
        "tuned": tuned,
        "bumps": bumps,
        "ids": ids,
        "changed": changed_ids,
        "repoured": repoured,
        "stale_pours": stale_pours,
        "pair_skew": tuned_result.get("pair").cloned().unwrap_or(Value::Null),
    }))
}

fn mm(v: Coord) -> String {
    format!("{:.3}mm", v as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::geom::{Arc, mm as nm};
    use coppercraft_model::pcb::Item;
    use coppercraft_model::tuning::{Straight, TuningSettings};
    use serde_json::json;

    fn push_track(b: &mut Board, id: u64, net: u32, layer: Layer, a: Point, c: Point, width: Coord) {
        b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: PcbKind::Track { layer, a, b: c, width } }.into());
    }

    fn push_arc(b: &mut Board, id: u64, net: u32, layer: Layer, centre: Point, radius: Coord, start: f64, sweep: f64, width: Coord) {
        b.items.push(Item { id: Id(id), origin: None, net: Some(NetId(net)), kind: PcbKind::Arc { layer, arc: Arc { centre, radius, start, sweep }, width } }.into());
    }

    fn add_pattern(b: &mut Board, pos: Vec<u64>, neg: Vec<u64>, p: (Point, Point, Coord), n: (Point, Point, Coord)) -> Id {
        let id = Id(100);
        let lane = |members: Vec<u64>, (a, b, width): (Point, Point, Coord)| Lane { base: vec![Straight { a, b, width }], members: members.into_iter().map(Id).collect() };
        b.tunings.push(Tuning { id, origin: None, settings: TuningSettings::default(), lanes: vec![lane(pos, p), lane(neg, n)] });
        id
    }

    fn near(got: Option<f64>, want: Coord, what: &str) {
        let got = got.unwrap_or_else(|| panic!("{what}: no gap measured"));
        assert!((got - want as f64).abs() < 1.0, "{what}: got {got} nm, want {want} nm");
    }

    #[test]
    fn pattern_gap_ignores_copper_on_another_layer_including_arcs() {
        let mut b = Board::default();
        let (top, inner) = (Layer::Copper(0), Layer::Copper(1));
        push_track(&mut b, 1, 0, top, pt(0, 0), pt(nm(10.0), 0), nm(0.2));
        push_track(&mut b, 2, 1, top, pt(0, nm(1.0)), pt(nm(10.0), nm(1.0)), nm(0.2));
        push_arc(&mut b, 3, 1, inner, pt(nm(5.0), nm(0.5)), nm(0.5), 180.0, 180.0, nm(0.2));
        add_pattern(&mut b, vec![1], vec![2, 3], (pt(0, 0), pt(nm(10.0), 0), nm(0.2)), (pt(0, nm(1.0)), pt(nm(10.0), nm(1.0)), nm(0.2)));
        let g = pattern_gaps(&b, b.tuning(Id(100)).unwrap(), NetId(0), NetId(1));
        let want = nm(1.0) - nm(0.2);
        near(g.before, want, "before gap");
        near(g.after, want, "arc crossing on another layer must not count");
    }

    #[test]
    fn pattern_gap_measures_edge_to_edge_across_different_widths() {
        let mut b = Board::default();
        let top = Layer::Copper(0);
        push_track(&mut b, 1, 0, top, pt(0, 0), pt(nm(10.0), 0), nm(0.2));
        push_track(&mut b, 2, 1, top, pt(0, nm(1.0)), pt(nm(10.0), nm(1.0)), nm(0.8));
        add_pattern(&mut b, vec![1], vec![2], (pt(0, 0), pt(nm(10.0), 0), nm(0.2)), (pt(0, nm(1.0)), pt(nm(10.0), nm(1.0)), nm(0.8)));
        let g = pattern_gaps(&b, b.tuning(Id(100)).unwrap(), NetId(0), NetId(1));
        let want = nm(1.0) - (nm(0.2) + nm(0.8)) / 2;
        near(g.before, want, "before gap");
        near(g.after, want, "after gap");
    }

    #[test]
    fn pattern_gap_ignores_a_tighter_site_outside_the_tuned_area() {
        let mut b = Board::default();
        let top = Layer::Copper(0);
        push_track(&mut b, 1, 0, top, pt(0, 0), pt(nm(10.0), 0), nm(0.2));
        push_track(&mut b, 2, 1, top, pt(0, nm(1.0)), pt(nm(10.0), nm(1.0)), nm(0.2));
        push_track(&mut b, 3, 0, top, pt(0, 0), pt(nm(10.0), 0), nm(0.2));
        push_track(&mut b, 4, 1, top, pt(0, nm(0.6)), pt(nm(10.0), nm(0.6)), nm(0.2));
        push_track(&mut b, 5, 0, top, pt(0, nm(10.0)), pt(nm(10.0), nm(10.0)), nm(0.2));
        push_track(&mut b, 6, 1, top, pt(0, nm(10.3)), pt(nm(10.0), nm(10.3)), nm(0.2));
        add_pattern(&mut b, vec![3], vec![4], (pt(0, 0), pt(nm(10.0), 0), nm(0.2)), (pt(0, nm(1.0)), pt(nm(10.0), nm(1.0)), nm(0.2)));
        let g = pattern_gaps(&b, b.tuning(Id(100)).unwrap(), NetId(0), NetId(1));
        near(g.before, nm(0.8), "before gap");
        near(g.after, nm(0.4), "the tighter distant site must not hide the tuned area gap");
    }

    fn place_straight(s: &mut Session, net: &str, len: Coord, y: Coord) {
        for x in [5_000_000, 5_000_000 + len] {
            s.run("pcb.place.pad", json!({"board": 0, "at": [x, y], "size": ["0.5mm", "0.2mm"], "shape": "rect", "name": net, "net": net})).unwrap();
        }
        s.run("pcb.place.line", json!({"board": 0, "layer": 0, "points": [[5_000_000, y], [5_000_000 + len, y]], "width": "0.254mm", "net": net})).unwrap();
    }

    fn board_with_pair() -> (Session, Value) {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Inter apply"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": ["-5mm", "-10mm"], "b": ["45mm", "45mm"]})).unwrap();
        place_straight(&mut s, "A_P", nm(20.0), nm(5.0));
        place_straight(&mut s, "A_N", nm(20.0) - 150_000, nm(5.0) + 508_000);
        place_straight(&mut s, "B_P", nm(22.0), nm(14.0));
        place_straight(&mut s, "B_N", nm(22.0), nm(14.0) + 508_000);
        s.run("pcb.diff_pair.set", json!({"board": 0, "name": "A", "positive": "A_P", "negative": "A_N"})).unwrap();
        s.run("pcb.diff_pair.set", json!({"board": 0, "name": "B", "positive": "B_P", "negative": "B_N"})).unwrap();
        s.run("rules.set", json!({
            "board": 0,
            "name": "Bus",
            "kind": "MatchedLengths",
            "scope1": "InNet('A_P') or InNet('A_N') or InNet('B_P') or InNet('B_N')",
            "values": {"TOLERANCE": "0.3mm"}
        }))
        .unwrap();
        let r = s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "rule": "Bus"})).unwrap();
        let suggestion = r["suggestions"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["pair"] == "A"))
            .cloned()
            .unwrap_or_else(|| panic!("no pair A suggestion: {r}"));
        (s, suggestion)
    }

    fn board_for_fix_all() -> Session {
        let mut s = crate::session();
        s.run("pcb.board.add", json!({"name": "Inter fix all"})).unwrap();
        s.run("pcb.outline.rect", json!({"board": 0, "a": ["-5mm", "-10mm"], "b": ["45mm", "45mm"]})).unwrap();
        for (name, pos, neg, y) in [("A", "A_P", "A_N", nm(5.0)), ("B", "B_P", "B_N", nm(9.0))] {
            place_straight(&mut s, pos, nm(20.0), y);
            place_straight(&mut s, neg, nm(20.0) - 150_000, y + 508_000);
            s.run("pcb.diff_pair.set", json!({"board": 0, "name": name, "positive": pos, "negative": neg})).unwrap();
        }
        place_straight(&mut s, "C_P", nm(22.0), nm(14.0));
        place_straight(&mut s, "C_N", nm(22.0), nm(14.0) + 508_000);
        s.run("pcb.diff_pair.set", json!({"board": 0, "name": "C", "positive": "C_P", "negative": "C_N"})).unwrap();
        s.run("rules.set", json!({
            "board": 0,
            "name": "Bus",
            "kind": "MatchedLengths",
            "scope1": "InNet('A_P') or InNet('A_N') or InNet('B_P') or InNet('B_N') or InNet('C_P') or InNet('C_N')",
            "values": {"TOLERANCE": "0.3mm"}
        }))
        .unwrap();
        s
    }

    #[test]
    fn stale_mismatched_suggestion_is_refused_without_changing_copper() {
        let (mut s, suggestion) = board_with_pair();
        let before = s.project.clone();
        let edits = s.edits;

        let mut wrong = suggestion.clone();
        let next = wrong["target"].as_i64().unwrap() + 1;
        wrong["target"] = json!(next);
        let e = apply(&mut s, 0, &wrong).unwrap_err().to_string();
        assert!(e.contains("stale") && e.contains("target") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before);

        let mut wrong = suggestion.clone();
        wrong["range"] = json!([[0, 0], [1, 1]]);
        let e = apply(&mut s, 0, &wrong).unwrap_err().to_string();
        assert!(e.contains("stale") && e.contains("range") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before);

        let mut wrong = suggestion.clone();
        let next = wrong["amount"].as_i64().unwrap() + 1;
        wrong["amount"] = json!(next);
        let e = apply(&mut s, 0, &wrong).unwrap_err().to_string();
        assert!(e.contains("stale") && e.contains("amount") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before);

        let mut wrong = suggestion.clone();
        let next = wrong["track"].as_u64().unwrap() + 1;
        wrong["track"] = json!(next);
        let e = apply(&mut s, 0, &wrong).unwrap_err().to_string();
        assert!(e.contains("stale") && e.contains("track") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before);

        let mut wrong = suggestion.clone();
        wrong["rule"] = json!("Other");
        let e = apply(&mut s, 0, &wrong).unwrap_err().to_string();
        assert!(e.contains("stale") && e.contains("Other") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before);
        assert_eq!(s.edits, edits, "refused stale suggestions add no edits");

        let ok = apply(&mut s, 0, &suggestion).unwrap();
        assert!(!ok["patterns"].as_array().unwrap().is_empty(), "{ok}");
    }

    #[test]
    fn fix_all_next_suggestion_fails_closed_on_malformed_reports() {
        let e = next_fixable("Bus", &json!({})).unwrap_err().to_string();
        assert!(e.contains("Bus") && e.contains("suggestions") && e.contains("nothing was changed"), "{e}");

        let e = next_fixable("Bus", &json!({"suggestions": "none"})).unwrap_err().to_string();
        assert!(e.contains("Bus") && e.contains("malformed") && e.contains("nothing was changed"), "{e}");

        let e = next_fixable("Bus", &json!({"suggestions": [{"kind": "pair", "net": "A_P", "net_id": "bad"}]})).unwrap_err().to_string();
        assert!(e.contains("Bus") && e.contains("not actionable") && e.contains("none gives a reason") && e.contains("nothing was changed"), "{e}");

        let e = next_fixable("Bus", &json!({"suggestions": [42]})).unwrap_err().to_string();
        assert!(e.contains("Bus") && e.contains("not actionable") && e.contains("nothing was changed"), "{e}");

        let e = next_fixable("Bus", &json!({"suggestions": [{"kind": "pair", "reason": "pair A is over its own MatchedLengths limit"}]})).unwrap_err().to_string();
        assert!(e.contains("Bus") && e.contains("own MatchedLengths limit") && e.contains("nothing was changed"), "{e}");

        assert!(next_fixable("Bus", &json!({"suggestions": []})).unwrap().is_none(), "an empty report means the group is matched");
        let report = json!({"suggestions": [{"kind": "net", "net": "A", "net_id": 1, "track": 2, "target": 3, "range": [[0, 0], [1, 1]]}]});
        let picked = next_fixable("Bus", &report).unwrap().expect("an actionable suggestion is still picked");
        assert_eq!(picked["net"], json!("A"));
    }

    #[test]
    fn fix_all_next_suggestion_refuses_mixed_reports_in_either_order() {
        let viable = json!({"kind": "net", "net": "A", "net_id": 1, "track": 2, "target": 3, "range": [[0, 0], [1, 1]]});
        let blocked = json!({"kind": "pair", "reason": "pair A is over its own MatchedLengths limit"});
        let malformed = json!(42);

        for report in [json!({"suggestions": [viable.clone(), blocked.clone()]}), json!({"suggestions": [blocked.clone(), viable.clone()]})] {
            let e = next_fixable("Bus", &report).unwrap_err().to_string();
            assert!(e.contains("Bus") && e.contains("own MatchedLengths limit") && e.contains("nothing was changed"), "{e}");
        }
        for report in [json!({"suggestions": [viable.clone(), malformed.clone()]}), json!({"suggestions": [malformed.clone(), viable.clone()]})] {
            let e = next_fixable("Bus", &report).unwrap_err().to_string();
            assert!(e.contains("Bus") && e.contains("malformed") && e.contains("not actionable") && e.contains("nothing was changed"), "{e}");
        }
        for report in [json!({"suggestions": [blocked.clone(), malformed.clone()]}), json!({"suggestions": [malformed, blocked]})] {
            let e = next_fixable("Bus", &report).unwrap_err().to_string();
            assert!(e.contains("Bus") && e.contains("malformed") && e.contains("not actionable") && e.contains("nothing was changed"), "{e}");
        }

        assert!(next_fixable("Bus", &json!({"suggestions": []})).unwrap().is_none(), "an empty report still means the group is matched");
    }

    fn group_report(s: &mut Session) -> Value {
        s.run("pcb.tuning.suggest", json!({"board": 0, "mode": "inter", "group": "Bus"})).unwrap()
    }

    fn no_viable_suggestions(report: &Value) -> bool {
        report["suggestions"].as_array().is_some_and(|list| list.iter().all(|v| !fixable(v)))
    }

    #[test]
    fn fix_all_with_limit_completes_at_the_boundary_and_keeps_drc_clean() {
        assert_eq!(MAX_FIX_ALL_STEPS, 64, "production Fix All keeps its 64-edit cap");
        let mut s = board_for_fix_all();
        let r = fix_all_with_limit(&mut s, 0, "Bus", 2).unwrap();
        assert_eq!(r["mode"], json!("inter"));
        assert_eq!(r["all"], json!(true));
        assert_eq!(r["applied"].as_array().unwrap().len(), 2, "{r}");
        assert_eq!(r["patterns"].as_array().unwrap().len(), 2, "{r}");
        assert_eq!(
            coppercraft_drc::check(&s.project.boards[0]).into_iter().filter(|v| v.kind == coppercraft_drc::Kind::MatchedLength).count(),
            0
        );
        let fresh = group_report(&mut s);
        assert!(no_viable_suggestions(&fresh), "the exact-limit fix leaves no stale viable suggestion: {fresh}");
    }

    #[test]
    fn production_fix_all_uses_the_64_cap_and_leaves_fresh_suggestion_state() {
        assert_eq!(MAX_FIX_ALL_STEPS, 64, "production Fix All keeps its 64-edit cap");
        let mut s = board_for_fix_all();
        let r = fix_all(&mut s, 0, "Bus").unwrap();
        assert_eq!(r["applied"].as_array().unwrap().len(), 2, "{r}");
        let fresh = group_report(&mut s);
        assert!(no_viable_suggestions(&fresh), "production Fix All leaves no stale viable suggestion: {fresh}");
    }

    #[test]
    fn fix_all_with_limit_refuses_past_the_boundary_and_restores_the_board() {
        let mut s = board_for_fix_all();
        let first = s.project.boards[0].items.first().map(|i| i.id.0).unwrap();
        s.selection = vec![crate::Sel::Board { board: 0, id: first }];
        s.run(
            "rules.set",
            json!({
                "board": 0,
                "name": "Dummy",
                "kind": "Length",
                "scope1": "InNet('C_P')",
                "values": {"MAXLIMIT": "50mm"}
            }),
        )
        .unwrap();
        s.undo();
        let report = group_report(&mut s);
        let before = s.project.clone();
        let edits = s.edits;
        let undo: Vec<String> = s.undo.iter().map(|(name, ..)| name.clone()).collect();
        let redo: Vec<_> = s.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect();
        let selection = s.selection.clone();
        let dirty = s.dirty;
        assert!(!redo.is_empty(), "the test has redo history to lose");
        assert!(!selection.is_empty(), "the test has a selection to keep");

        let e = fix_all_with_limit(&mut s, 0, "Bus", 1).unwrap_err().to_string();
        assert!(e.contains("more than 1 edits") && e.contains("nothing was changed"), "{e}");
        assert_eq!(s.project, before, "a refused limited Fix All restores the board");
        assert_eq!(s.edits, edits, "a refused limited Fix All adds no edit");
        assert_eq!(s.undo.iter().map(|(name, ..)| name.clone()).collect::<Vec<_>>(), undo, "undo history unchanged");
        assert_eq!(s.redo.iter().map(|(name, project, ..)| (name.clone(), project.clone())).collect::<Vec<_>>(), redo, "existing redo history unchanged");
        assert_eq!(s.selection, selection, "selection unchanged");
        assert_eq!(s.dirty, dirty, "dirty state unchanged");
        assert_eq!(group_report(&mut s), report, "a refused limited Fix All leaves fresh suggestion state unchanged");
    }
}
